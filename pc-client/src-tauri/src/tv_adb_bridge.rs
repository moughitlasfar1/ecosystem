use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;
use tokio::sync::mpsc;

const FAST_INPUT_DEX: &[u8] = include_bytes!("../../../tools/fast-input/fast_input.dex");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceTarget {
    Tv,
    Phone,
}

impl DeviceTarget {
    pub fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "phone" | "mobile" => Self::Phone,
            _ => Self::Tv,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AdbDeviceInfo {
    pub target: String,
    pub serial: String,
    pub model: String,
    pub width: u32,
    pub height: u32,
}

pub enum DeviceCommand {
    KeyCode { target: DeviceTarget, code: u16 },
    LaunchApp { target: DeviceTarget, package_name: String },
    Text { target: DeviceTarget, text: String },
    Tap { target: DeviceTarget, x: i32, y: i32 },
    Swipe {
        target: DeviceTarget,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u32,
    },
    ExpandNotifications { target: DeviceTarget },
}

pub type TvCommand = DeviceCommand;

static CACHED_DEVICES: OnceLock<Arc<RwLock<Vec<AdbDeviceInfo>>>> = OnceLock::new();

fn device_cache() -> &'static Arc<RwLock<Vec<AdbDeviceInfo>>> {
    CACHED_DEVICES.get_or_init(|| {
        let initial = query_adb_devices_blocking();
        let cache = Arc::new(RwLock::new(initial));
        let bg = Arc::clone(&cache);
        let _ = std::thread::Builder::new()
            .name("ecosystem-adb-poller".to_string())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_secs(6));
                let next = query_adb_devices_blocking();
                if let Ok(mut guard) = bg.write() {
                    *guard = next;
                }
            });
        cache
    })
}

/// Maps Ecosystem remote action names to Android `KEYCODE_*` integers.
pub fn tv_key_to_android_keycode(key: &str) -> Option<u16> {
    match key {
        "DpadUp" => Some(19),
        "DpadDown" => Some(20),
        "DpadLeft" => Some(21),
        "DpadRight" => Some(22),
        "DpadCenter" => Some(23),
        "Back" => Some(4),
        "Home" => Some(3),
        "Recents" | "AppSwitch" => Some(187),
        "Menu" => Some(82),
        "Voice" => Some(231),
        "Search" => Some(84),
        "VolumeUp" => Some(24),
        "VolumeDown" => Some(25),
        "VolumeMute" => Some(164),
        "ChannelUp" => Some(166),
        "ChannelDown" => Some(167),
        "MediaPlayPause" => Some(85),
        "MediaPlay" => Some(126),
        "MediaPause" => Some(127),
        "MediaStop" => Some(86),
        "MediaRewind" => Some(89),
        "MediaFastForward" => Some(90),
        "MediaNext" => Some(87),
        "MediaPrev" => Some(88),
        "Info" => Some(165),
        "TvInput" => Some(178),
        "Power" => Some(26),
        "WakeUp" => Some(224),
        "Camera" => Some(27),
        "Return" => Some(66),
        "Backspace" => Some(67),
        "Num0" => Some(7),
        "Num1" => Some(8),
        "Num2" => Some(9),
        "Num3" => Some(10),
        "Num4" => Some(11),
        "Num5" => Some(12),
        "Num6" => Some(13),
        "Num7" => Some(14),
        "Num8" => Some(15),
        "Num9" => Some(16),
        _ => None,
    }
}

/// Returns true for key actions that belong to Android TV remote control (not PC desktop typing).
pub fn is_tv_remote_key(key: &str) -> bool {
    matches!(
        key,
        "DpadUp"
            | "DpadDown"
            | "DpadLeft"
            | "DpadRight"
            | "DpadCenter"
            | "Back"
            | "Home"
            | "Menu"
            | "Voice"
            | "Search"
            | "VolumeUp"
            | "VolumeDown"
            | "VolumeMute"
            | "ChannelUp"
            | "ChannelDown"
            | "MediaPlayPause"
            | "MediaPlay"
            | "MediaPause"
            | "MediaStop"
            | "MediaRewind"
            | "MediaFastForward"
            | "MediaNext"
            | "MediaPrev"
            | "Info"
            | "TvInput"
            | "Power"
            | "Num0"
            | "Num1"
            | "Num2"
            | "Num3"
            | "Num4"
            | "Num5"
            | "Num6"
            | "Num7"
            | "Num8"
            | "Num9"
    )
}

/// Spawns a dedicated worker thread holding persistent `FastInputDaemon` (`app_process`) pipes
/// for BOTH Android TV and Android Phone (~2ms per key/tap/swipe instead of ~2000ms for `input keyevent`).
pub fn spawn_tv_adb_bridge() -> mpsc::UnboundedSender<DeviceCommand> {
    // Initialize background device cache immediately
    let _ = device_cache();
    let (tx, mut rx) = mpsc::unbounded_channel::<DeviceCommand>();

    std::thread::Builder::new()
        .name("ecosystem-fast-adb-controller".to_string())
        .spawn(move || {
            let mut sessions: HashMap<DeviceTarget, (String, Child, ChildStdin)> = HashMap::new();

            // Pre-warm both TV and Phone FastInputDaemon sessions at startup so even the first press is instant
            for target in [DeviceTarget::Tv, DeviceTarget::Phone] {
                if let Some(sess) = open_fast_input_session(target) {
                    sessions.insert(target, sess);
                }
            }

            while let Some(cmd) = rx.blocking_recv() {
                match cmd {
                    DeviceCommand::LaunchApp {
                        target,
                        package_name,
                    } => {
                        if !is_safe_package_name(&package_name) {
                            eprintln!("[Ecosystem][ADB] Rejected invalid package: {}", package_name);
                            continue;
                        }
                        spawn_oneshot_shell(
                            target,
                            if target == DeviceTarget::Tv {
                                format!(
                                    "monkey -p {0} -c android.intent.category.LEANBACK_LAUNCHER 1 >/dev/null 2>&1 || monkey -p {0} 1 >/dev/null 2>&1",
                                    package_name
                                )
                            } else {
                                format!(
                                    "monkey -p {0} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || monkey -p {0} 1 >/dev/null 2>&1",
                                    package_name
                                )
                            },
                        );
                        continue;
                    }
                    DeviceCommand::ExpandNotifications { target } => {
                        spawn_oneshot_shell(target, "cmd statusbar expand-notifications".to_string());
                        continue;
                    }
                    other => {
                        let (target, line) = match other {
                            DeviceCommand::KeyCode { target, code } => {
                                (target, format!("key {}\n", code))
                            }
                            DeviceCommand::Tap { target, x, y } => {
                                (target, format!("tap {} {}\n", x, y))
                            }
                            DeviceCommand::Swipe {
                                target,
                                x1,
                                y1,
                                x2,
                                y2,
                                duration_ms,
                            } => (
                                target,
                                format!("swipe {} {} {} {} {}\n", x1, y1, x2, y2, duration_ms),
                            ),
                            DeviceCommand::Text { target, text } => {
                                let clean = text.replace(['\r', '\n'], " ");
                                if clean.is_empty() {
                                    continue;
                                }
                                (target, format!("text {}\n", clean))
                            }
                            DeviceCommand::LaunchApp { .. }
                            | DeviceCommand::ExpandNotifications { .. } => unreachable!(),
                        };

                        if !sessions.contains_key(&target) {
                            if let Some(sess) = open_fast_input_session(target) {
                                sessions.insert(target, sess);
                            }
                        }

                        let mut sent = false;
                        if let Some((_, _, ref mut stdin)) = sessions.get_mut(&target) {
                            if stdin.write_all(line.as_bytes()).is_ok() && stdin.flush().is_ok() {
                                sent = true;
                            }
                        }

                        if !sent {
                            if let Some((_, mut child, _)) = sessions.remove(&target) {
                                let _ = child.kill();
                                let _ = child.wait();
                            }
                            if let Some(mut sess) = open_fast_input_session(target) {
                                let _ = sess.2.write_all(line.as_bytes());
                                let _ = sess.2.flush();
                                sessions.insert(target, sess);
                            }
                        }
                    }
                }
            }

            for (_, (_, mut child, _)) in sessions {
                let _ = child.kill();
                let _ = child.wait();
            }
        })
        .expect("Failed to spawn fast ADB controller thread");

    tx
}

fn spawn_oneshot_shell(target: DeviceTarget, script: String) {
    let Some(serial) = find_serial_for_target(target) else {
        return;
    };
    let _ = Command::new("adb")
        .args(["-s", &serial, "shell", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn is_safe_package_name(pkg: &str) -> bool {
    !pkg.is_empty()
        && pkg.len() <= 160
        && pkg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
}

/// Fast non-blocking read from the background-refreshed ADB device cache (<0.1ms).
pub fn list_connected_adb_devices() -> Vec<AdbDeviceInfo> {
    device_cache()
        .read()
        .map(|v| v.clone())
        .unwrap_or_default()
}

fn query_adb_devices_blocking() -> Vec<AdbDeviceInfo> {
    let Ok(output) = Command::new("adb").args(["devices", "-l"]).output() else {
        return Vec::new();
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut devices = Vec::new();

    for line in stdout.lines().skip(1) {
        let mut parts = line.split_whitespace();
        let Some(serial) = parts.next() else {
            continue;
        };
        let Some(state) = parts.next() else {
            continue;
        };
        if state != "device" {
            continue;
        }

        let model = parts
            .find_map(|tok| tok.strip_prefix("model:"))
            .unwrap_or("Android Device")
            .replace('_', " ");

        let is_tv = serial.ends_with(":5555") || model.to_lowercase().contains("tv");
        let (width, height) = if is_tv { (1920, 1080) } else { (1008, 2244) };

        devices.push(AdbDeviceInfo {
            target: if is_tv { "tv" } else { "phone" }.to_string(),
            serial: serial.to_string(),
            model,
            width,
            height,
        });
    }

    devices
}

pub fn find_serial_for_target(target: DeviceTarget) -> Option<String> {
    let want = match target {
        DeviceTarget::Tv => "tv",
        DeviceTarget::Phone => "phone",
    };
    list_connected_adb_devices()
        .into_iter()
        .find(|d| d.target == want)
        .map(|d| d.serial)
}

fn ensure_dex_on_device(serial: &str) -> bool {
    let tmp_path = std::env::temp_dir().join("ecosystem_fast_input.dex");
    if std::fs::write(&tmp_path, FAST_INPUT_DEX).is_err() {
        return false;
    }
    Command::new("adb")
        .args([
            "-s",
            serial,
            "push",
            tmp_path.to_str().unwrap_or("/tmp/ecosystem_fast_input.dex"),
            "/data/local/tmp/fast_input.dex",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn open_fast_input_session(target: DeviceTarget) -> Option<(String, Child, ChildStdin)> {
    let serial = find_serial_for_target(target)?;
    if !ensure_dex_on_device(&serial) {
        return None;
    }

    let mut child = Command::new("adb")
        .args([
            "-s",
            &serial,
            "shell",
            "CLASSPATH=/data/local/tmp/fast_input.dex",
            "app_process",
            "/",
            "FastInputDaemon",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let stdout = child.stdout.take()?;
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    let _ = reader.read_line(&mut ready_line);
    if !ready_line.trim().contains("READY") {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }

    let stdin = child.stdin.take()?;
    println!(
        "[Ecosystem][FastInput] Persistent ~2ms {:?} injector READY on {}",
        target, serial
    );
    Some((serial, child, stdin))
}

/// Launches a native 60fps `scrcpy` mirror + mouse/keyboard control window for Phone or Android TV.
pub fn launch_scrcpy_mirror(target: DeviceTarget) -> Result<String, String> {
    let serial = find_serial_for_target(target)
        .ok_or_else(|| format!("No connected {:?} ADB device found", target))?;
    let title = match target {
        DeviceTarget::Phone => "Ecosystem • Pixel Phone Live Control",
        DeviceTarget::Tv => "Ecosystem • Android TV Live Control",
    };

    Command::new("scrcpy")
        .args([
            "-s",
            &serial,
            "--window-title",
            title,
            "--max-size",
            "1080",
            "--video-bit-rate",
            "8M",
            "--max-fps",
            "60",
            "--no-audio",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to start scrcpy: {}", e))?;

    Ok(format!("Opened 60fps live mirror for {}", serial))
}

/// Captures an on-demand PNG snapshot (`data:image/png;base64,...`) from Phone or Android TV.
pub fn capture_screen_data_url(target: DeviceTarget) -> Result<String, String> {
    let serial = find_serial_for_target(target)
        .ok_or_else(|| format!("No connected {:?} ADB device found", target))?;
    let output = Command::new("adb")
        .args(["-s", &serial, "exec-out", "screencap", "-p"])
        .output()
        .map_err(|e| format!("screencap failed: {}", e))?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err("Empty screencap output".to_string());
    }
    Ok(format!(
        "data:image/png;base64,{}",
        BASE64.encode(&output.stdout)
    ))
}

/// Pushes a local PC file straight to `/sdcard/Download/Ecosystem/<filename>` on Phone or Android TV
/// at full LAN ADB speed (30-65 MB/s) and refreshes Android MediaStore so it appears immediately.
pub fn push_file_to_device(target: DeviceTarget, local_path: &str) -> Result<String, String> {
    let path = std::path::Path::new(local_path);
    if !path.is_file() {
        return Err(format!("File not found: {}", local_path));
    }
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid filename".to_string())?;
    let serial = find_serial_for_target(target)
        .ok_or_else(|| format!("No connected {:?} ADB device found", target))?;

    let remote_dir = "/sdcard/Download/Ecosystem";
    let remote_path = format!("{}/{}", remote_dir, filename);

    let _ = Command::new("adb")
        .args(["-s", &serial, "shell", "mkdir", "-p", remote_dir])
        .status();

    let output = Command::new("adb")
        .args(["-s", &serial, "push", local_path, &remote_path])
        .output()
        .map_err(|e| format!("adb push failed: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("adb push error: {}", stderr.trim()));
    }

    // Trigger Android MediaStore scan so images/videos appear right away in Gallery/Files
    let _ = Command::new("adb")
        .args([
            "-s",
            &serial,
            "shell",
            "am",
            "broadcast",
            "-a",
            "android.intent.action.MEDIA_SCANNER_SCAN_FILE",
            "-d",
            &format!("file://{}", remote_path),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    println!(
        "[Ecosystem][Files] Sent '{}' -> {:?} ({})",
        filename, target, remote_path
    );
    Ok(format!("Sent '{}' to {:?} ({})", filename, target, remote_path))
}
