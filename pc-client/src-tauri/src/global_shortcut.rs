use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchAction {
    ShowMain,
    Background,
    ToggleTvMouse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpcCommand {
    ShowMain,
    Ping,
    ToggleTvMouse,
}

pub const TV_MOUSE_DESKTOP_ID: &str = "ecosystem-tv-mouse.desktop";
pub const TV_MOUSE_ACTION_ID: &str = "_launch";
pub const TV_MOUSE_COMPONENT_FRIENDLY: &str = "Toggle Android TV Mouse (Ecosystem)";
pub const TV_MOUSE_ACTION_FRIENDLY: &str = "Toggle Android TV Mouse (Ecosystem)";
/// Qt::CTRL (0x04000000) | Qt::SHIFT (0x02000000) | Qt::Key_M (0x4d)
pub const CTRL_SHIFT_M_QT_KEY: i32 = 0x0400_0000 | 0x0200_0000 | 0x4d;

pub fn parse_launch_args<I, S>(args: I) -> LaunchAction
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut background = false;
    for arg in args.into_iter().skip(1) {
        match arg.as_ref().trim() {
            "--toggle-tv-mouse" => return LaunchAction::ToggleTvMouse,
            "--background" | "--minimized" | "--hidden" => background = true,
            _ => {}
        }
    }
    if background {
        LaunchAction::Background
    } else {
        LaunchAction::ShowMain
    }
}

pub fn parse_ipc_command(line: &str) -> Option<IpcCommand> {
    match line.trim() {
        "toggle_tv_mouse" => Some(IpcCommand::ToggleTvMouse),
        "show_main" => Some(IpcCommand::ShowMain),
        "ping" => Some(IpcCommand::Ping),
        _ => None,
    }
}

pub fn ipc_socket_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|h| h.join(".config"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("ecosystem-pc").join("ipc.sock")
}

#[cfg(unix)]
pub fn try_forward_to_running_instance(action: LaunchAction) -> bool {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let path = ipc_socket_path();
    if !path.exists() {
        return false;
    }

    let cmd_str = match action {
        LaunchAction::ToggleTvMouse => "toggle_tv_mouse\n",
        LaunchAction::Background => "ping\n",
        LaunchAction::ShowMain => "show_main\n",
    };

    match UnixStream::connect(&path) {
        Ok(mut stream) => {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(600)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
            if stream.write_all(cmd_str.as_bytes()).is_ok() && stream.flush().is_ok() {
                let mut reader = BufReader::new(stream);
                let mut ack = String::new();
                if reader.read_line(&mut ack).is_ok() && !ack.is_empty() {
                    return true;
                }
            }
            false
        }
        Err(err) => {
            if matches!(
                err.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::ConnectionReset
            ) {
                let _ = std::fs::remove_file(&path);
            }
            false
        }
    }
}

#[cfg(not(unix))]
pub fn try_forward_to_running_instance(_action: LaunchAction) -> bool {
    false
}

#[cfg(unix)]
pub fn start_ipc_listener(app: tauri::AppHandle) {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    tauri::async_runtime::spawn(async move {
        let path = ipc_socket_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::remove_file(&path);

        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(err) => {
                eprintln!("[Ecosystem][IPC] Failed to bind {:?}: {}", path, err);
                return;
            }
        };

        if let Ok(meta) = std::fs::metadata(&path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o600);
            let _ = std::fs::set_permissions(&path, perms);
        }

        println!("[Ecosystem][IPC] Single-instance socket listening at {:?}", path);

        loop {
            let Ok((stream, _)) = listener.accept().await else {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let app_clone = app.clone();
            tauri::async_runtime::spawn(async move {
                let (reader_half, mut writer_half) = stream.into_split();
                let mut reader = BufReader::new(reader_half);
                let mut line = String::new();
                if reader.read_line(&mut line).await.is_ok() {
                    match parse_ipc_command(&line) {
                        Some(IpcCommand::ToggleTvMouse) => {
                            crate::toggle_tv_mouse_overlay_internal(&app_clone);
                        }
                        Some(IpcCommand::ShowMain) => {
                            crate::show_main_window_internal(&app_clone);
                        }
                        Some(IpcCommand::Ping) | None => {}
                    }
                    let _ = writer_half.write_all(b"ok\n").await;
                    let _ = writer_half.flush().await;
                }
            });
        }
    });
}

#[cfg(not(unix))]
pub fn start_ipc_listener(_app: tauri::AppHandle) {}

#[cfg(target_os = "linux")]
pub fn desktop_file_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| h.join(".local/share/applications"))
}

#[cfg(target_os = "linux")]
pub fn install_kde_tv_mouse_shortcut_desktop(exe_path: &str) -> Result<PathBuf, String> {
    let apps_dir = desktop_file_dir().ok_or_else(|| "HOME not set".to_string())?;
    std::fs::create_dir_all(&apps_dir).map_err(|e| e.to_string())?;
    let desktop_path = apps_dir.join(TV_MOUSE_DESKTOP_ID);
    let content = format!(
        "[Desktop Entry]\n\
Type=Application\n\
Name={name}\n\
Comment=Control your Android TV cursor with your PC mouse (Ctrl+Shift+M)\n\
Exec={exe} --toggle-tv-mouse\n\
Icon=input-mouse\n\
NoDisplay=true\n\
Terminal=false\n\
StartupNotify=false\n\
X-KDE-GlobalAccel-CommandShortcut=true\n",
        name = TV_MOUSE_COMPONENT_FRIENDLY,
        exe = exe_path,
    );
    std::fs::write(&desktop_path, content).map_err(|e| e.to_string())?;
    let _ = std::process::Command::new("update-desktop-database")
        .arg(&apps_dir)
        .status();
    let _ = std::process::Command::new("kbuildsycoca6").status();
    Ok(desktop_path)
}

#[cfg(target_os = "linux")]
fn resolve_launch_exe() -> String {
    if let Ok(home) = std::env::var("HOME") {
        let preferred = PathBuf::from(home).join(".local/bin/ecosystem-pc");
        if preferred.exists() {
            if let Ok(curr) = std::env::current_exe() {
                if curr == preferred {
                    return preferred.to_string_lossy().to_string();
                }
            }
        }
    }
    std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "ecosystem-pc".to_string())
}

#[cfg(target_os = "linux")]
fn kglobalaccel_action_args() -> [&'static str; 4] {
    [
        TV_MOUSE_DESKTOP_ID,
        TV_MOUSE_ACTION_ID,
        TV_MOUSE_COMPONENT_FRIENDLY,
        TV_MOUSE_ACTION_FRIENDLY,
    ]
}

#[cfg(target_os = "linux")]
fn parse_busctl_int_array_nonempty(stdout: &str) -> bool {
    let mut parts = stdout.split_whitespace();
    if let (Some(sig), Some(count)) = (parts.next(), parts.next()) {
        if sig == "ai" {
            return count.parse::<usize>().unwrap_or(0) > 0;
        }
    }
    false
}

#[cfg(target_os = "linux")]
pub fn register_kde_kglobalaccel_shortcut(exe_path: &str) -> bool {
    use std::process::Command;

    let has_kglobalaccel = Command::new("busctl")
        .args(["--user", "status", "org.kde.kglobalaccel"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !has_kglobalaccel {
        return false;
    }

    if let Err(err) = install_kde_tv_mouse_shortcut_desktop(exe_path) {
        eprintln!("[Ecosystem][Shortcut] Failed to write desktop shortcut file: {}", err);
        return false;
    }

    let action = kglobalaccel_action_args();

    let reg = Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.kde.kglobalaccel",
            "/kglobalaccel",
            "org.kde.KGlobalAccel",
            "doRegister",
            "as",
            "4",
            action[0],
            action[1],
            action[2],
            action[3],
        ])
        .status();
    if !matches!(reg, Ok(s) if s.success()) {
        return false;
    }

    // Check existing binding so user customizations in KDE System Settings are respected
    let current = Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.kde.kglobalaccel",
            "/kglobalaccel",
            "org.kde.KGlobalAccel",
            "shortcut",
            "as",
            "4",
            action[0],
            action[1],
            action[2],
            action[3],
        ])
        .output();

    if let Ok(out) = &current {
        let stdout = String::from_utf8_lossy(&out.stdout);
        if out.status.success() && parse_busctl_int_array_nonempty(&stdout) {
            return true;
        }
    }

    // Check if another component already holds Ctrl+Shift+M
    let conflict = Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.kde.kglobalaccel",
            "/kglobalaccel",
            "org.kde.KGlobalAccel",
            "getGlobalShortcutsByKey",
            "i",
            &CTRL_SHIFT_M_QT_KEY.to_string(),
        ])
        .output();

    let key_taken_by_other = conflict
        .ok()
        .map(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            !s.trim().ends_with(" 0") && !s.contains(TV_MOUSE_DESKTOP_ID)
        })
        .unwrap_or(false);

    if key_taken_by_other {
        eprintln!(
            "[Ecosystem][Shortcut] Ctrl+Shift+M is already bound by another KDE app; set shortcut in System Settings under '{}'",
            TV_MOUSE_COMPONENT_FRIENDLY
        );
        return true;
    }

    let key_str = CTRL_SHIFT_M_QT_KEY.to_string();
    // SetPresent (0x2) | NoAutoloading (0x4) => 2 pushes immediate active grab on KWin
    let set_res = Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.kde.kglobalaccel",
            "/kglobalaccel",
            "org.kde.KGlobalAccel",
            "setShortcut",
            "asaiu",
            "4",
            action[0],
            action[1],
            action[2],
            action[3],
            "1",
            &key_str,
            "2",
        ])
        .output();

    let set_ok = set_res
        .ok()
        .map(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            o.status.success() && parse_busctl_int_array_nonempty(&s)
        })
        .unwrap_or(false);

    if set_ok {
        return true;
    }

    // Check once more after setShortcut / setForeignShortcut
    let _ = Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.kde.kglobalaccel",
            "/kglobalaccel",
            "org.kde.KGlobalAccel",
            "setForeignShortcut",
            "asai",
            "4",
            action[0],
            action[1],
            action[2],
            action[3],
            "1",
            &key_str,
        ])
        .status();

    Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.kde.kglobalaccel",
            "/kglobalaccel",
            "org.kde.KGlobalAccel",
            "shortcut",
            "as",
            "4",
            action[0],
            action[1],
            action[2],
            action[3],
        ])
        .output()
        .map(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            o.status.success() && parse_busctl_int_array_nonempty(&s)
        })
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
pub fn start_global_shortcut_listener(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let exe = resolve_launch_exe();
        let bound_kde = tauri::async_runtime::spawn_blocking(move || {
            register_kde_kglobalaccel_shortcut(&exe)
        })
        .await
        .unwrap_or(false);

        if bound_kde {
            println!(
                "[Ecosystem][Shortcut] Global Ctrl+Shift+M bound via KDE KGlobalAccel ({})",
                TV_MOUSE_DESKTOP_ID
            );
            return;
        }

        // Non-KDE Wayland fallback via XDG Desktop Portal GlobalShortcuts
        use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
        use futures_util::StreamExt;

        let Ok(proxy) = GlobalShortcuts::new().await else {
            eprintln!("[Ecosystem][Shortcut] XDG GlobalShortcuts portal unavailable");
            return;
        };
        let Ok(session) = proxy.create_session().await else {
            eprintln!("[Ecosystem][Shortcut] Failed to create portal GlobalShortcuts session");
            return;
        };

        let existing = match proxy.list_shortcuts(&session).await {
            Ok(req) => req
                .response()
                .map(|r| r.shortcuts().to_vec())
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };

        if !existing.iter().any(|s| s.id() == "toggle_tv_mouse") {
            let sc = NewShortcut::new("toggle_tv_mouse", "Toggle Android TV Mouse Control")
                .preferred_trigger(Some("CTRL+SHIFT+m"));
            if let Err(err) = proxy.bind_shortcuts(&session, &[sc], None).await {
                eprintln!("[Ecosystem][Shortcut] Portal bind_shortcuts failed: {}", err);
            }
        }

        match proxy.receive_activated().await {
            Ok(mut stream) => {
                println!("[Ecosystem][Shortcut] Global Ctrl+Shift+M bound via XDG Portal");
                while let Some(ev) = stream.next().await {
                    if ev.shortcut_id() == "toggle_tv_mouse" {
                        crate::toggle_tv_mouse_overlay_internal(&app);
                    }
                }
            }
            Err(err) => {
                eprintln!("[Ecosystem][Shortcut] Portal receive_activated failed: {}", err);
            }
        }
    });
}

#[cfg(not(target_os = "linux"))]
pub fn start_global_shortcut_listener(_app: tauri::AppHandle) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_launch_args_cleanly() {
        assert_eq!(
            parse_launch_args(["ecosystem-pc"]),
            LaunchAction::ShowMain
        );
        assert_eq!(
            parse_launch_args(["ecosystem-pc", "--background"]),
            LaunchAction::Background
        );
        assert_eq!(
            parse_launch_args(["ecosystem-pc", "--minimized"]),
            LaunchAction::Background
        );
        assert_eq!(
            parse_launch_args(["ecosystem-pc", "--toggle-tv-mouse"]),
            LaunchAction::ToggleTvMouse
        );
        assert_eq!(
            parse_launch_args(["ecosystem-pc", "--background", "--toggle-tv-mouse"]),
            LaunchAction::ToggleTvMouse
        );
    }

    #[test]
    fn parses_ipc_commands_strictly() {
        assert_eq!(
            parse_ipc_command("toggle_tv_mouse\n"),
            Some(IpcCommand::ToggleTvMouse)
        );
        assert_eq!(parse_ipc_command("  show_main\r\n"), Some(IpcCommand::ShowMain));
        assert_eq!(parse_ipc_command("ping"), Some(IpcCommand::Ping));
        assert_eq!(parse_ipc_command("rm -rf"), None);
        assert_eq!(parse_ipc_command(""), None);
    }

    #[test]
    fn qt_ctrl_shift_m_keycode_matches_kglobalaccel_encoding() {
        assert_eq!(CTRL_SHIFT_M_QT_KEY, 0x0600_004d);
        assert_eq!(CTRL_SHIFT_M_QT_KEY, 100_663_373);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn busctl_shortcut_array_parser_handles_empty_and_nonempty() {
        assert!(!parse_busctl_int_array_nonempty("ai 0"));
        assert!(parse_busctl_int_array_nonempty("ai 1 100663373"));
        assert!(!parse_busctl_int_array_nonempty(""));
    }
}
