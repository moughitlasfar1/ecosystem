//! Desk Companion backend for CachyOS / KDE Plasma 6.8.4 (KWin Wayland):
//! - Enumerates installed `.desktop` apps with **strict PNG-only** resized icons and bounded frame size
//! - Launches allowlisted `.desktop` apps via KDE `kioclient exec` / `gio launch` / `gtk-launch`
//! - Captures screenshots & screen recordings via `spectacle` into `~/Pictures/Ecosystem` and `~/Videos/Ecosystem`
//!   with guaranteed graceful `SIGINT` termination on peer disconnect or app exit
//! - Dispatches KDE power actions (`lock`, `sleep`, `shutdown`, `reboot`)
//! - Validates and injects PNG/SVG signatures with clipboard snapshot restore in `paste` mode

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use image::imageops::FilterType;
use image::ImageFormat;
use serde::Serialize;
use tokio::sync::mpsc;

use crate::clipboard_watcher;
use crate::input_engine::{ClipboardPasteContext, InputCommand, CLIPBOARD_RESTORE_DELAY};
#[cfg(target_os = "linux")]
use crate::wayland_ei;

const MAX_ICON_PX: u32 = 48;
const MAX_SINGLE_ICON_B64_BYTES: usize = 12_000;
const MAX_TOTAL_ICONS_B64_BYTES: usize = 256 * 1024;
const MAX_APPS_RESPONSE_BYTES: usize = 384 * 1024;
const MAX_SIGNATURE_PNG_BYTES: usize = 2 * 1024 * 1024;
const MAX_SIGNATURE_SVG_BYTES: usize = 512 * 1024;
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Clone, Serialize)]
pub struct DeskAppEntry {
    pub desktop_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_b64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub categories: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeskCaptureResultPayload {
    pub action: String,
    pub ok: bool,
    pub recording: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

struct ActiveRecording {
    child: Child,
    path: PathBuf,
    _started_at: Instant,
}

#[derive(Default)]
struct ParsedDesktop {
    name: String,
    exec_hint: Option<String>,
    icon_name: Option<String>,
    categories: Option<String>,
}

pub struct DeskCompanionManager {
    app_paths: Mutex<HashMap<String, PathBuf>>,
    active_recording: Mutex<Option<ActiveRecording>>,
}

impl Default for DeskCompanionManager {
    fn default() -> Self {
        Self {
            app_paths: Mutex::new(HashMap::new()),
            active_recording: Mutex::new(None),
        }
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn pictures_dir() -> PathBuf {
    let dir = home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Pictures")
        .join("Ecosystem");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn videos_dir() -> PathBuf {
    let dir = home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Videos")
        .join("Ecosystem");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn signatures_dir() -> PathBuf {
    let dir = pictures_dir().join("Signatures");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn parse_desktop_file(raw: &str) -> Option<ParsedDesktop> {
    let mut in_main = false;
    let mut is_app = false;
    let mut hidden = false;
    let mut name: Option<String> = None;
    let mut exec_hint: Option<String> = None;
    let mut icon_name: Option<String> = None;
    let mut categories: Option<String> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_main = trimmed == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "Type" => is_app = val == "Application",
            "NoDisplay" | "Hidden" => {
                if val.eq_ignore_ascii_case("true") {
                    hidden = true;
                }
            }
            "Name" if name.is_none() && !val.is_empty() => {
                name = Some(val.to_string());
            }
            "Exec" if exec_hint.is_none() && !val.is_empty() => {
                let first_tok = val.split_whitespace().next().unwrap_or("");
                let short = Path::new(first_tok)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string());
                exec_hint = short;
            }
            "Icon" if icon_name.is_none() && !val.is_empty() => {
                icon_name = Some(val.to_string());
            }
            "Categories" if categories.is_none() && !val.is_empty() => {
                categories = Some(val.to_string());
            }
            _ => {}
        }
    }

    if !is_app || hidden {
        return None;
    }
    Some(ParsedDesktop {
        name: name?,
        exec_hint,
        icon_name,
        categories,
    })
}

/// Resolves a **PNG-only** icon path for a `.desktop` `Icon=` value (strictly skips `.svg`/non-PNG).
fn find_png_icon_path(icon_name: &str) -> Option<PathBuf> {
    let trimmed = icon_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    if lower.ends_with(".svg") || lower.ends_with(".svgz") || lower.ends_with(".xpm") {
        return None;
    }
    let direct = PathBuf::from(trimmed);
    if direct.is_absolute() {
        let ext_ok = direct
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("png"))
            .unwrap_or(false);
        return if ext_ok && direct.is_file() {
            Some(direct)
        } else {
            None
        };
    }

    let base_name = if lower.ends_with(".png") {
        trimmed.to_string()
    } else {
        format!("{}.png", trimmed)
    };

    let mut search_dirs: Vec<PathBuf> = Vec::new();
    if let Some(h) = home_dir() {
        for sz in ["48x48", "64x64", "128x128", "32x32"] {
            search_dirs.push(h.join(".local/share/icons/hicolor").join(sz).join("apps"));
        }
        search_dirs.push(h.join(".local/share/icons"));
    }
    for sz in ["48x48", "64x64", "128x128", "32x32", "256x256"] {
        search_dirs.push(PathBuf::from(format!("/usr/share/icons/hicolor/{}/apps", sz)));
    }
    search_dirs.push(PathBuf::from("/usr/share/pixmaps"));

    for dir in search_dirs {
        let candidate = dir.join(&base_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Loads a PNG icon, resizes it to <= 48x48, and returns base64 only if within the single-icon cap.
pub fn encode_png_icon_bounded(path: &Path) -> Option<String> {
    let ext_is_png = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("png"))
        .unwrap_or(false);
    if !ext_is_png {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > 2 * 1024 * 1024 {
        return None;
    }
    let raw = std::fs::read(path).ok()?;
    if raw.len() < 8 || &raw[..8] != PNG_MAGIC {
        return None;
    }
    let img = image::load_from_memory_with_format(&raw, ImageFormat::Png).ok()?;
    let resized = if img.width() > MAX_ICON_PX || img.height() > MAX_ICON_PX {
        img.resize(MAX_ICON_PX, MAX_ICON_PX, FilterType::Triangle)
    } else {
        img
    };
    let mut out = Vec::new();
    resized
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .ok()?;
    let b64 = BASE64.encode(&out);
    if b64.len() <= MAX_SINGLE_ICON_B64_BYTES {
        Some(b64)
    } else {
        None
    }
}

/// Packs app entries into a response bounded by `MAX_TOTAL_ICONS_B64_BYTES` and
/// `MAX_APPS_RESPONSE_BYTES` so `desk_apps_response` never blows up a single WS frame on `:8900`.
pub fn apply_response_size_budget(mut apps: Vec<DeskAppEntry>) -> Vec<DeskAppEntry> {
    let mut icon_bytes_used = 0usize;
    let mut total_bytes = 256usize; // envelope overhead
    let mut out = Vec::with_capacity(apps.len());
    for mut entry in apps.drain(..) {
        if let Some(ref b64) = entry.icon_b64 {
            if b64.len() > MAX_SINGLE_ICON_B64_BYTES
                || icon_bytes_used + b64.len() > MAX_TOTAL_ICONS_B64_BYTES
                || total_bytes + b64.len() + 256 > MAX_APPS_RESPONSE_BYTES
            {
                entry.icon_b64 = None;
            } else {
                icon_bytes_used += b64.len();
            }
        }
        let est = entry.desktop_id.len()
            + entry.name.len()
            + entry.exec_hint.as_ref().map(|s| s.len()).unwrap_or(0)
            + entry.categories.as_ref().map(|s| s.len()).unwrap_or(0)
            + entry.icon_b64.as_ref().map(|s| s.len()).unwrap_or(0)
            + 96;
        if total_bytes + est > MAX_APPS_RESPONSE_BYTES {
            break;
        }
        total_bytes += est;
        out.push(entry);
    }
    out
}

pub fn validate_signature_bytes(format: &str, data_b64: &str) -> Result<Vec<u8>, String> {
    let bytes = BASE64
        .decode(data_b64.trim())
        .map_err(|e| format!("Invalid base64 signature payload: {}", e))?;
    match format {
        "png" => {
            if bytes.is_empty() || bytes.len() > MAX_SIGNATURE_PNG_BYTES {
                return Err("PNG signature exceeds 2 MiB cap or is empty".to_string());
            }
            if bytes.len() < 8 || &bytes[..8] != PNG_MAGIC {
                return Err("Invalid PNG magic bytes".to_string());
            }
            Ok(bytes)
        }
        "svg" => {
            if bytes.is_empty() || bytes.len() > MAX_SIGNATURE_SVG_BYTES {
                return Err("SVG signature exceeds 512 KiB cap or is empty".to_string());
            }
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| "SVG payload must be valid UTF-8".to_string())?;
            let trimmed = text.trim_start();
            if !(trimmed.starts_with("<svg") || trimmed.starts_with("<?xml")) {
                return Err("SVG payload must start with <svg or <?xml".to_string());
            }
            let lower = text.to_lowercase();
            if lower.contains("<script") || lower.contains("javascript:") {
                return Err("SVG payload contains disallowed script content".to_string());
            }
            Ok(bytes)
        }
        other => Err(format!("Unsupported signature format: {}", other)),
    }
}

fn send_sigint(pid: u32) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-INT", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
    }
}

impl DeskCompanionManager {
    pub fn enumerate_apps(&self, include_icons: bool, limit: usize) -> Vec<DeskAppEntry> {
        let cap = limit.clamp(1, 200);
        let mut dirs = vec![
            PathBuf::from("/usr/share/applications"),
            PathBuf::from("/usr/local/share/applications"),
        ];
        if let Some(h) = home_dir() {
            dirs.push(h.join(".local/share/applications"));
        }

        // Map desktop_id -> (path, parsed) so user dir overrides system dir.
        let mut discovered: HashMap<String, (PathBuf, ParsedDesktop)> = HashMap::new();
        for dir in dirs {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for ent in rd.flatten() {
                let path = ent.path();
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") || !path.is_file() {
                    continue;
                }
                let Some(desktop_id) = path.file_name().and_then(|n| n.to_str()).map(String::from)
                else {
                    continue;
                };
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Some(parsed) = parse_desktop_file(&raw) {
                        discovered.insert(desktop_id, (path, parsed));
                    }
                }
            }
        }

        if let Ok(mut cache) = self.app_paths.lock() {
            cache.clear();
            for (id, (path, _)) in &discovered {
                cache.insert(id.clone(), path.clone());
            }
        }

        let mut items: Vec<(String, ParsedDesktop)> = discovered
            .into_iter()
            .map(|(id, (_, parsed))| (id, parsed))
            .collect();
        items.sort_by(|a, b| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()));
        items.truncate(cap);

        let mut entries = Vec::with_capacity(items.len());
        let mut icon_bytes_used = 0usize;
        for (desktop_id, parsed) in items {
            let icon_b64 = if include_icons && icon_bytes_used < MAX_TOTAL_ICONS_B64_BYTES {
                parsed
                    .icon_name
                    .as_deref()
                    .and_then(find_png_icon_path)
                    .and_then(|p| encode_png_icon_bounded(&p))
                    .and_then(|b64| {
                        if icon_bytes_used + b64.len() <= MAX_TOTAL_ICONS_B64_BYTES {
                            icon_bytes_used += b64.len();
                            Some(b64)
                        } else {
                            None
                        }
                    })
            } else {
                None
            };
            entries.push(DeskAppEntry {
                desktop_id,
                name: parsed.name,
                exec_hint: parsed.exec_hint,
                icon_b64,
                categories: parsed.categories,
            });
        }

        apply_response_size_budget(entries)
    }

    pub fn launch_app(&self, desktop_id: &str) -> Result<(), String> {
        let clean = desktop_id.trim();
        if clean.is_empty()
            || clean.contains('/')
            || clean.contains('\\')
            || clean.contains("..")
            || !clean.ends_with(".desktop")
        {
            return Err("Invalid desktop_id".to_string());
        }

        let cached_path = self
            .app_paths
            .lock()
            .ok()
            .and_then(|m| m.get(clean).cloned());
        let path = match cached_path {
            Some(p) => p,
            None => {
                // Re-enumerate once in case the phone used a pinned app before requesting the list.
                let _ = self.enumerate_apps(false, 200);
                self.app_paths
                    .lock()
                    .ok()
                    .and_then(|m| m.get(clean).cloned())
                    .ok_or_else(|| format!("Application not found in allowlist: {}", clean))?
            }
        };

        let path_str = path.to_string_lossy().to_string();
        if Command::new("kioclient")
            .args(["exec", &path_str])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
        if Command::new("gio")
            .args(["launch", &path_str])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
        Command::new("gtk-launch")
            .arg(clean)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to launch {}: {}", clean, e))
    }

    pub fn is_recording(&self) -> (bool, Option<String>) {
        if let Ok(mut guard) = self.active_recording.lock() {
            if let Some(ref mut rec) = *guard {
                match rec.child.try_wait() {
                    Ok(None) => {
                        return (true, Some(rec.path.to_string_lossy().to_string()));
                    }
                    Ok(Some(_)) | Err(_) => {
                        *guard = None;
                    }
                }
            }
        }
        (false, None)
    }

    /// Gracefully stops any active `spectacle` recording via `SIGINT`, waiting up to 3s for clean
    /// `.mp4` finalization before force-killing. Safe to call on peer disconnect and app exit.
    pub fn stop_recording_graceful(&self) -> Option<String> {
        let mut rec = self.active_recording.lock().ok()?.take()?;
        let path_str = rec.path.to_string_lossy().to_string();
        if matches!(rec.child.try_wait(), Ok(None)) {
            let pid = rec.child.id();
            send_sigint(pid);
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if !matches!(rec.child.try_wait(), Ok(None)) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if matches!(rec.child.try_wait(), Ok(None)) {
                let _ = rec.child.kill();
                let _ = rec.child.wait();
            }
        }
        println!("[Ecosystem][DeskCompanion] Stopped screen recording: {}", path_str);
        Some(path_str)
    }

    pub fn handle_capture(
        &self,
        action: &str,
        mode: &str,
        copy_to_clipboard: bool,
        paste_ctx: &ClipboardPasteContext,
    ) -> DeskCaptureResultPayload {
        match action {
            "record_status" => {
                let (recording, path) = self.is_recording();
                DeskCaptureResultPayload {
                    action: action.to_string(),
                    ok: true,
                    recording,
                    saved_path: path,
                    message: None,
                }
            }
            "screenshot" => {
                let flag = match mode {
                    "active_window" => "-a",
                    "current_monitor" => "-m",
                    _ => "-f",
                };
                let out_path = pictures_dir().join(format!("screenshot_{}.png", epoch_secs()));
                let out_str = out_path.to_string_lossy().to_string();
                let res = Command::new("spectacle")
                    .args([flag, "-b", "-n", "-o", &out_str])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .output();
                match res {
                    Ok(o) if o.status.success() && out_path.is_file() => {
                        if copy_to_clipboard {
                            if let Ok(bytes) = std::fs::read(&out_path) {
                                let _ = clipboard_watcher::apply_remote_image_bytes(
                                    &paste_ctx.clipboard,
                                    &paste_ctx.last_remote_clipboard,
                                    &bytes,
                                );
                            }
                        }
                        DeskCaptureResultPayload {
                            action: action.to_string(),
                            ok: true,
                            recording: self.is_recording().0,
                            saved_path: Some(out_str),
                            message: Some("Screenshot saved".to_string()),
                        }
                    }
                    Ok(o) => {
                        let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                        DeskCaptureResultPayload {
                            action: action.to_string(),
                            ok: false,
                            recording: self.is_recording().0,
                            saved_path: None,
                            message: Some(if err.is_empty() {
                                "Spectacle screenshot failed".to_string()
                            } else {
                                err
                            }),
                        }
                    }
                    Err(e) => DeskCaptureResultPayload {
                        action: action.to_string(),
                        ok: false,
                        recording: self.is_recording().0,
                        saved_path: None,
                        message: Some(format!("spectacle unavailable: {}", e)),
                    },
                }
            }
            "record_start" => {
                let (already, existing_path) = self.is_recording();
                if already {
                    return DeskCaptureResultPayload {
                        action: action.to_string(),
                        ok: true,
                        recording: true,
                        saved_path: existing_path,
                        message: Some("Recording already active".to_string()),
                    };
                }
                let rec_mode = match mode {
                    "active_window" => "w",
                    _ => "s",
                };
                let out_path = videos_dir().join(format!("recording_{}.mp4", epoch_secs()));
                let out_str = out_path.to_string_lossy().to_string();
                match Command::new("spectacle")
                    .args(["-R", rec_mode, "-b", "-n", "-o", &out_str])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    Ok(mut child) => {
                        std::thread::sleep(Duration::from_millis(350));
                        if matches!(child.try_wait(), Ok(Some(_))) {
                            return DeskCaptureResultPayload {
                                action: action.to_string(),
                                ok: false,
                                recording: false,
                                saved_path: None,
                                message: Some(
                                    "Screen recording exited early (check KDE encoder/portal support)"
                                        .to_string(),
                                ),
                            };
                        }
                        if let Ok(mut guard) = self.active_recording.lock() {
                            *guard = Some(ActiveRecording {
                                child,
                                path: out_path,
                                _started_at: Instant::now(),
                            });
                        }
                        DeskCaptureResultPayload {
                            action: action.to_string(),
                            ok: true,
                            recording: true,
                            saved_path: Some(out_str),
                            message: Some("Recording started".to_string()),
                        }
                    }
                    Err(e) => DeskCaptureResultPayload {
                        action: action.to_string(),
                        ok: false,
                        recording: false,
                        saved_path: None,
                        message: Some(format!("spectacle recording failed: {}", e)),
                    },
                }
            }
            "record_stop" => {
                if let Some(path) = self.stop_recording_graceful() {
                    DeskCaptureResultPayload {
                        action: action.to_string(),
                        ok: true,
                        recording: false,
                        saved_path: Some(path),
                        message: Some("Recording saved".to_string()),
                    }
                } else {
                    DeskCaptureResultPayload {
                        action: action.to_string(),
                        ok: true,
                        recording: false,
                        saved_path: None,
                        message: Some("No active recording".to_string()),
                    }
                }
            }
            other => DeskCaptureResultPayload {
                action: other.to_string(),
                ok: false,
                recording: self.is_recording().0,
                saved_path: None,
                message: Some(format!("Unsupported capture action: {}", other)),
            },
        }
    }

    pub fn handle_power(&self, action: &str) -> Result<(), String> {
        let candidates: Vec<(&str, Vec<&str>)> = match action {
            "lock" => vec![
                (
                    "qdbus6",
                    vec!["org.freedesktop.ScreenSaver", "/ScreenSaver", "Lock"],
                ),
                ("loginctl", vec!["lock-session"]),
            ],
            "sleep" => vec![
                ("loginctl", vec!["suspend"]),
                ("systemctl", vec!["suspend"]),
            ],
            "reboot" => vec![
                (
                    "qdbus6",
                    vec!["org.kde.Shutdown", "/Shutdown", "logoutAndReboot"],
                ),
                ("systemctl", vec!["reboot"]),
            ],
            "shutdown" => vec![
                (
                    "qdbus6",
                    vec!["org.kde.Shutdown", "/Shutdown", "logoutAndShutdown"],
                ),
                ("systemctl", vec!["poweroff"]),
            ],
            other => return Err(format!("Unsupported power action: {}", other)),
        };

        for (bin, args) in candidates {
            if let Ok(status) = Command::new(bin)
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
            {
                if status.success() {
                    return Ok(());
                }
            }
        }
        Err(format!("Failed to execute power action '{}'", action))
    }

    pub fn handle_signature(
        &self,
        format: &str,
        data_b64: &str,
        mode: &str,
        paste_ctx: &ClipboardPasteContext,
        input_tx: &mpsc::UnboundedSender<InputCommand>,
    ) -> Result<Option<String>, String> {
        let raw = validate_signature_bytes(format, data_b64)?;
        let saved_path = if mode == "save" {
            let p = signatures_dir().join(format!("signature_{}.{}", epoch_secs(), format));
            std::fs::write(&p, &raw)
                .map_err(|e| format!("Failed to save signature file: {}", e))?;
            return Ok(Some(p.to_string_lossy().to_string()));
        } else {
            None
        };

        let is_paste = mode != "clipboard";
        let gen_id = if is_paste {
            Some(paste_ctx.begin_temp_paste())
        } else {
            None
        };

        let copied = if format == "png" {
            clipboard_watcher::apply_remote_image_bytes(
                &paste_ctx.clipboard,
                &paste_ctx.last_remote_clipboard,
                &raw,
            )
        } else {
            clipboard_watcher::set_clipboard_svg_bytes(&paste_ctx.last_remote_clipboard, &raw)
        };
        if !copied {
            return Err("Failed to copy signature to clipboard".to_string());
        }

        if is_paste {
            std::thread::sleep(Duration::from_millis(30));
            #[cfg(target_os = "linux")]
            let _ = input_tx.send(InputCommand::KeyCombo {
                modifiers: vec![wayland_ei::KEY_LEFTCTRL],
                code: wayland_ei::KEY_V,
            });
            #[cfg(not(target_os = "linux"))]
            let _ = input_tx.send(InputCommand::KeyAction {
                key: "Ctrl+V".to_string(),
            });
            if let Some(g) = gen_id {
                paste_ctx.schedule_restore(g, CLIPBOARD_RESTORE_DELAY);
            }
        }

        Ok(saved_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_desktop_entry_and_filters_hidden() {
        let valid = "[Desktop Entry]\nType=Application\nName=Dolphin\nExec=/usr/bin/dolphin %u\nIcon=system-file-manager\nCategories=System;FileTools;\n";
        let parsed = parse_desktop_file(valid).expect("valid app");
        assert_eq!(parsed.name, "Dolphin");
        assert_eq!(parsed.exec_hint.as_deref(), Some("dolphin"));
        assert_eq!(parsed.icon_name.as_deref(), Some("system-file-manager"));

        let hidden = "[Desktop Entry]\nType=Application\nName=HiddenApp\nNoDisplay=true\nExec=hidden\n";
        assert!(parse_desktop_file(hidden).is_none());
    }

    #[test]
    fn enforces_png_only_icon_and_total_response_budget() {
        assert!(find_png_icon_path("/tmp/foo.svg").is_none());
        assert!(encode_png_icon_bounded(Path::new("/tmp/foo.svg")).is_none());

        let big_icon = "A".repeat(MAX_SINGLE_ICON_B64_BYTES + 100);
        let ok_icon = "A".repeat(8_000);
        let mut apps = vec![DeskAppEntry {
            desktop_id: "oversized.desktop".to_string(),
            name: "Big".to_string(),
            exec_hint: None,
            icon_b64: Some(big_icon),
            categories: None,
        }];
        for i in 0..40 {
            apps.push(DeskAppEntry {
                desktop_id: format!("app{}.desktop", i),
                name: format!("App {}", i),
                exec_hint: None,
                icon_b64: Some(ok_icon.clone()),
                categories: None,
            });
        }
        let packed = apply_response_size_budget(apps);
        assert!(packed[0].icon_b64.is_none());
        let total_icons: usize = packed
            .iter()
            .filter_map(|a| a.icon_b64.as_ref().map(|s| s.len()))
            .sum();
        assert!(total_icons <= MAX_TOTAL_ICONS_B64_BYTES);
        let json_len = serde_json::to_string(&packed).unwrap().len();
        assert!(json_len <= MAX_APPS_RESPONSE_BYTES);
    }

    #[test]
    fn validates_signature_png_and_rejects_svg_scripts() {
        let mut png = Vec::from(*PNG_MAGIC);
        png.extend_from_slice(&[0u8; 16]);
        assert!(validate_signature_bytes("png", &BASE64.encode(&png)).is_ok());
        assert!(validate_signature_bytes("png", &BASE64.encode(b"not-a-png")).is_err());

        let good_svg = b"<svg xmlns='http://www.w3.org/2000/svg'><path d='M0 0 L1 1'/></svg>";
        assert!(validate_signature_bytes("svg", &BASE64.encode(good_svg)).is_ok());
        let evil_svg = b"<svg><script>alert(1)</script></svg>";
        assert!(validate_signature_bytes("svg", &BASE64.encode(evil_svg)).is_err());
    }

    #[test]
    fn rejects_path_traversal_in_desktop_launch() {
        let mgr = DeskCompanionManager::default();
        assert!(mgr.launch_app("../evil.desktop").is_err());
        assert!(mgr.launch_app("/bin/sh").is_err());
        assert!(mgr.launch_app("not-an-app").is_err());
    }
}
