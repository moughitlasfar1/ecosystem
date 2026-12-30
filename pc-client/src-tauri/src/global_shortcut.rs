use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchAction {
    ShowMain,
    Background,
    TogglePopover,
    ToggleTvMouse,
    ToggleWidget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcCommand {
    ShowMain,
    Ping,
    TogglePopover,
    ToggleTvMouse,
    ToggleWidget,
    CastImage(String),
    CastStop,
    CopyImage(String),
    GetTheme,
    GetPixelMediaEndpoint,
    TvStatus,
    TvWake,
}

pub const TV_MOUSE_DESKTOP_ID: &str = "ecosystem-tv-mouse.desktop";
pub const TV_MOUSE_COMPONENT_FRIENDLY: &str = "Toggle Android TV Mouse (Ecosystem)";
/// Qt::CTRL (0x04000000) | Qt::SHIFT (0x02000000) | Qt::Key_M (0x4d)
pub const CTRL_SHIFT_M_QT_KEY: i32 = 0x0400_0000 | 0x0200_0000 | 0x4d;

pub const WIDGET_DESKTOP_ID: &str = "ecosystem-desktop-widget.desktop";
pub const WIDGET_COMPONENT_FRIENDLY: &str = "Toggle Ecosystem Desktop Widget";
/// Qt::CTRL (0x04000000) | Qt::SHIFT (0x02000000) | Qt::Key_E (0x45)
pub const CTRL_SHIFT_E_QT_KEY: i32 = 0x0400_0000 | 0x0200_0000 | 0x45;

pub const POPOVER_DESKTOP_ID: &str = "ecosystem-popover.desktop";
pub const POPOVER_COMPONENT_FRIENDLY: &str = "Toggle Ecosystem Control Center";
/// Qt::META (0x10000000) | Qt::Key_E (0x45)
pub const META_E_QT_KEY: i32 = 0x1000_0000 | 0x45;
/// Qt::META (0x10000000) | Qt::SHIFT (0x02000000) | Qt::Key_E (0x45)
pub const META_SHIFT_E_QT_KEY: i32 = 0x1000_0000 | 0x0200_0000 | 0x45;

static ACTIVE_POPOVER_SHORTCUT: OnceLock<RwLock<String>> = OnceLock::new();

fn set_active_popover_shortcut_label(label: &str) {
    let lock = ACTIVE_POPOVER_SHORTCUT.get_or_init(|| RwLock::new("Super+E".to_string()));
    if let Ok(mut guard) = lock.write() {
        *guard = label.to_string();
    }
}

pub fn active_popover_shortcut_label() -> String {
    let lock = ACTIVE_POPOVER_SHORTCUT.get_or_init(|| RwLock::new("Super+E".to_string()));
    lock.read()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "Super+E".to_string())
}

pub const KDE_LAUNCH_ACTION_ID: &str = "_launch";

#[cfg(target_os = "linux")]
struct KdeShortcutSpec {
    desktop_id: &'static str,
    name: &'static str,
    comment: &'static str,
    cli_flag: &'static str,
    icon: &'static str,
    qt_key: i32,
    shortcut_label: &'static str,
    fallback_qt_key: Option<i32>,
    fallback_label: Option<&'static str>,
}

#[cfg(target_os = "linux")]
const KDE_SHORTCUTS: [KdeShortcutSpec; 3] = [
    KdeShortcutSpec {
        desktop_id: POPOVER_DESKTOP_ID,
        name: POPOVER_COMPONENT_FRIENDLY,
        comment: "Toggle the Ecosystem Control Center popover (Super+E or Super+Shift+E)",
        cli_flag: "--toggle-popover",
        icon: "ecosystem-pc",
        qt_key: META_E_QT_KEY,
        shortcut_label: "Super+E",
        fallback_qt_key: Some(META_SHIFT_E_QT_KEY),
        fallback_label: Some("Super+Shift+E"),
    },
    KdeShortcutSpec {
        desktop_id: TV_MOUSE_DESKTOP_ID,
        name: TV_MOUSE_COMPONENT_FRIENDLY,
        comment: "Control your Android TV cursor with your PC mouse (Ctrl+Shift+M)",
        cli_flag: "--toggle-tv-mouse",
        icon: "input-mouse",
        qt_key: CTRL_SHIFT_M_QT_KEY,
        shortcut_label: "Ctrl+Shift+M",
        fallback_qt_key: None,
        fallback_label: None,
    },
    KdeShortcutSpec {
        desktop_id: WIDGET_DESKTOP_ID,
        name: WIDGET_COMPONENT_FRIENDLY,
        comment: "Toggle the Ecosystem Desktop Companion Widget (Ctrl+Shift+E)",
        cli_flag: "--toggle-widget",
        icon: "ecosystem-pc",
        qt_key: CTRL_SHIFT_E_QT_KEY,
        shortcut_label: "Ctrl+Shift+E",
        fallback_qt_key: None,
        fallback_label: None,
    },
];

pub fn parse_launch_args<I, S>(args: I) -> LaunchAction
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut background = false;
    for arg in args.into_iter().skip(1) {
        match arg.as_ref().trim() {
            "--toggle-popover" => return LaunchAction::TogglePopover,
            "--toggle-tv-mouse" => return LaunchAction::ToggleTvMouse,
            "--toggle-widget" => return LaunchAction::ToggleWidget,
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
    let trimmed = line.trim();
    if let Some(path) = trimmed.strip_prefix("cast_image:") {
        let p = path.trim();
        if !p.is_empty() {
            return Some(IpcCommand::CastImage(p.to_string()));
        }
        return None;
    }
    if let Some(path) = trimmed.strip_prefix("copy_image:") {
        let p = path.trim();
        if !p.is_empty() {
            return Some(IpcCommand::CopyImage(p.to_string()));
        }
        return None;
    }
    match trimmed {
        "toggle_popover" => Some(IpcCommand::TogglePopover),
        "toggle_tv_mouse" => Some(IpcCommand::ToggleTvMouse),
        "toggle_widget" => Some(IpcCommand::ToggleWidget),
        "show_main" => Some(IpcCommand::ShowMain),
        "get_theme" => Some(IpcCommand::GetTheme),
        "get_pixel_media_endpoint" => Some(IpcCommand::GetPixelMediaEndpoint),
        "tv_status" => Some(IpcCommand::TvStatus),
        "tv_wake" => Some(IpcCommand::TvWake),
        "cast_stop" => Some(IpcCommand::CastStop),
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
        LaunchAction::TogglePopover => "toggle_popover\n",
        LaunchAction::ToggleTvMouse => "toggle_tv_mouse\n",
        LaunchAction::ToggleWidget => "toggle_widget\n",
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
const MAX_IPC_LINE_BYTES: usize = 64 * 1024;
#[cfg(unix)]
const IPC_IO_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(unix)]
async fn read_bounded_ipc_line<R>(
    reader: R,
    max_bytes: usize,
    timeout: Duration,
) -> Result<String, &'static str>
where
    R: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

    let mut limited = BufReader::new(reader.take((max_bytes + 1) as u64));
    let mut line = String::new();
    match tokio::time::timeout(timeout, limited.read_line(&mut line)).await {
        Err(_) => Err("timeout"),
        Ok(Err(_)) => Err("read_error"),
        Ok(Ok(0)) => Err("eof"),
        Ok(Ok(_)) => {
            if line.len() > max_bytes {
                Err("line_too_large")
            } else {
                Ok(line)
            }
        }
    }
}

#[cfg(unix)]
pub fn start_ipc_listener(app: tauri::AppHandle) {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::AsyncWriteExt;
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
                let line = match read_bounded_ipc_line(
                    reader_half,
                    MAX_IPC_LINE_BYTES,
                    IPC_IO_TIMEOUT,
                )
                .await
                {
                    Ok(l) => l,
                    Err("line_too_large") => {
                        let _ = tokio::time::timeout(
                            IPC_IO_TIMEOUT,
                            writer_half.write_all(b"error:ipc_line_too_large\n"),
                        )
                        .await;
                        let _ = tokio::time::timeout(IPC_IO_TIMEOUT, writer_half.flush()).await;
                        return;
                    }
                    Err(_) => return,
                };
                let reply = match parse_ipc_command(&line) {
                    Some(IpcCommand::TogglePopover) => {
                        crate::toggle_main_popover_internal(&app_clone);
                        "ok\n".to_string()
                    }
                    Some(IpcCommand::ToggleTvMouse) => {
                        crate::toggle_tv_mouse_overlay_internal(&app_clone);
                        "ok\n".to_string()
                    }
                    Some(IpcCommand::ToggleWidget) => {
                        crate::toggle_desktop_widget_internal(&app_clone);
                        "ok\n".to_string()
                    }
                    Some(IpcCommand::ShowMain) => {
                        crate::show_main_window_internal(&app_clone);
                        "ok\n".to_string()
                    }
                    Some(IpcCommand::CastImage(path)) => {
                        match crate::cast_image_internal_async(&app_clone, path).await {
                            Ok(url) => format!("{}\n", url),
                            Err(err) => format!("error:{}\n", err),
                        }
                    }
                    Some(IpcCommand::CastStop) => {
                        match crate::cast_stop_internal(&app_clone) {
                            Ok(()) => "ok\n".to_string(),
                            Err(err) => format!("error:{}\n", err),
                        }
                    }
                    Some(IpcCommand::CopyImage(path)) => {
                        match crate::copy_image_internal(&app_clone, path) {
                            Ok(()) => "ok\n".to_string(),
                            Err(err) => format!("error:{}\n", err),
                        }
                    }
                    Some(IpcCommand::GetTheme) => {
                        format!("{}\n", crate::get_theme_json_internal(&app_clone))
                    }
                    Some(IpcCommand::GetPixelMediaEndpoint) => {
                        format!("{}\n", crate::get_pixel_media_endpoint_json_internal(&app_clone).await)
                    }
                    Some(IpcCommand::TvStatus) => {
                        format!("{{\"tv_connected\":{}}}\n", crate::has_tv_connected_internal(&app_clone))
                    }
                    Some(IpcCommand::TvWake) => {
                        match crate::ensure_tv_connected_internal(&app_clone, true).await {
                            Ok(()) => "{\"tv_connected\":true}\n".to_string(),
                            Err(err) => format!("error:{}\n", err),
                        }
                    }
                    Some(IpcCommand::Ping) | None => "ok\n".to_string(),
                };
                let _ = tokio::time::timeout(IPC_IO_TIMEOUT, writer_half.write_all(reply.as_bytes())).await;
                let _ = tokio::time::timeout(IPC_IO_TIMEOUT, writer_half.flush()).await;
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
fn write_kde_shortcut_desktop(
    spec: &KdeShortcutSpec,
    exe_path: &str,
) -> Result<PathBuf, String> {
    let apps_dir = desktop_file_dir().ok_or_else(|| "HOME not set".to_string())?;
    std::fs::create_dir_all(&apps_dir).map_err(|e| e.to_string())?;
    let desktop_path = apps_dir.join(spec.desktop_id);
    let content = format!(
        "[Desktop Entry]\n\
Type=Application\n\
Name={name}\n\
Comment={comment}\n\
Exec={exe} {flag}\n\
Icon={icon}\n\
NoDisplay=true\n\
Terminal=false\n\
StartupNotify=false\n\
X-KDE-GlobalAccel-CommandShortcut=true\n",
        name = spec.name,
        comment = spec.comment,
        exe = exe_path,
        flag = spec.cli_flag,
        icon = spec.icon,
    );
    std::fs::write(&desktop_path, content).map_err(|e| e.to_string())?;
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
fn bind_kde_shortcut_spec(spec: &KdeShortcutSpec, exe_path: &str) -> bool {
    use std::process::Command;

    if let Err(err) = write_kde_shortcut_desktop(spec, exe_path) {
        eprintln!(
            "[Ecosystem][Shortcut] Failed to write {}: {}",
            spec.desktop_id, err
        );
        return false;
    }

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
            spec.desktop_id,
            KDE_LAUNCH_ACTION_ID,
            spec.name,
            spec.name,
        ])
        .status();
    if !matches!(reg, Ok(s) if s.success()) {
        return false;
    }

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
            spec.desktop_id,
            KDE_LAUNCH_ACTION_ID,
            spec.name,
            spec.name,
        ])
        .output();

    if let Ok(out) = &current {
        let stdout = String::from_utf8_lossy(&out.stdout);
        if out.status.success() && parse_busctl_int_array_nonempty(&stdout) {
            if spec.desktop_id == POPOVER_DESKTOP_ID {
                if let (Some(fb_key), Some(fb_label)) = (spec.fallback_qt_key, spec.fallback_label) {
                    if stdout.contains(&fb_key.to_string()) {
                        set_active_popover_shortcut_label(fb_label);
                    } else {
                        set_active_popover_shortcut_label(spec.shortcut_label);
                    }
                }
            }
            return true;
        }
    }

    let is_key_taken = |qt_key: i32| -> bool {
        Command::new("busctl")
            .args([
                "--user",
                "call",
                "org.kde.kglobalaccel",
                "/kglobalaccel",
                "org.kde.KGlobalAccel",
                "getGlobalShortcutsByKey",
                "i",
                &qt_key.to_string(),
            ])
            .output()
            .ok()
            .map(|o| {
                let s = String::from_utf8_lossy(&o.stdout);
                !s.trim().ends_with(" 0") && !s.contains(spec.desktop_id)
            })
            .unwrap_or(false)
    };

    let (chosen_key, chosen_label) = if is_key_taken(spec.qt_key) {
        if let (Some(fb_key), Some(fb_label)) = (spec.fallback_qt_key, spec.fallback_label) {
            if !is_key_taken(fb_key) {
                eprintln!(
                    "[Ecosystem][Shortcut] {} is already bound by another KDE app; binding {} instead",
                    spec.shortcut_label, fb_label
                );
                (fb_key, fb_label)
            } else {
                eprintln!(
                    "[Ecosystem][Shortcut] Both {} and {} are already bound; set shortcut in System Settings under '{}'",
                    spec.shortcut_label, fb_label, spec.name
                );
                if spec.desktop_id == POPOVER_DESKTOP_ID {
                    set_active_popover_shortcut_label("Unbound");
                }
                return true;
            }
        } else {
            eprintln!(
                "[Ecosystem][Shortcut] {} is already bound by another KDE app; set shortcut in System Settings under '{}'",
                spec.shortcut_label, spec.name
            );
            return true;
        }
    } else {
        (spec.qt_key, spec.shortcut_label)
    };

    if spec.desktop_id == POPOVER_DESKTOP_ID {
        set_active_popover_shortcut_label(chosen_label);
    }

    let key_str = chosen_key.to_string();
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
            spec.desktop_id,
            KDE_LAUNCH_ACTION_ID,
            spec.name,
            spec.name,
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
            spec.desktop_id,
            KDE_LAUNCH_ACTION_ID,
            spec.name,
            spec.name,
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
            spec.desktop_id,
            KDE_LAUNCH_ACTION_ID,
            spec.name,
            spec.name,
        ])
        .output()
        .map(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            o.status.success() && parse_busctl_int_array_nonempty(&s)
        })
        .unwrap_or(false)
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

    let mut bound_count = 0usize;
    for spec in &KDE_SHORTCUTS {
        if bind_kde_shortcut_spec(spec, exe_path) {
            bound_count += 1;
        }
    }
    if let Some(apps_dir) = desktop_file_dir() {
        let _ = Command::new("update-desktop-database")
            .arg(&apps_dir)
            .status();
    }
    let _ = Command::new("kbuildsycoca6").status();
    bound_count == KDE_SHORTCUTS.len()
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
                "[Ecosystem][Shortcut] Global popover ({}), Ctrl+Shift+M & Ctrl+Shift+E bound via KDE KGlobalAccel",
                active_popover_shortcut_label()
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

        let mut to_bind = Vec::new();
        if !existing.iter().any(|s| s.id() == "toggle_popover") {
            to_bind.push(
                NewShortcut::new("toggle_popover", "Toggle Ecosystem Control Center")
                    .preferred_trigger(Some("LOGO+e")),
            );
        }
        if !existing.iter().any(|s| s.id() == "toggle_tv_mouse") {
            to_bind.push(
                NewShortcut::new("toggle_tv_mouse", "Toggle Android TV Mouse Control")
                    .preferred_trigger(Some("CTRL+SHIFT+m")),
            );
        }
        if !existing.iter().any(|s| s.id() == "toggle_widget") {
            to_bind.push(
                NewShortcut::new("toggle_widget", "Toggle Ecosystem Desktop Widget")
                    .preferred_trigger(Some("CTRL+SHIFT+e")),
            );
        }
        if !to_bind.is_empty() {
            if let Err(err) = proxy.bind_shortcuts(&session, &to_bind, None).await {
                eprintln!("[Ecosystem][Shortcut] Portal bind_shortcuts failed: {}", err);
            }
        }

        match proxy.receive_activated().await {
            Ok(mut stream) => {
                println!("[Ecosystem][Shortcut] Global Ctrl+Shift+M & Ctrl+Shift+E bound via XDG Portal");
                while let Some(ev) = stream.next().await {
                    match ev.shortcut_id() {
                        "toggle_popover" => {
                            crate::toggle_main_popover_internal(&app);
                        }
                        "toggle_tv_mouse" => {
                            crate::toggle_tv_mouse_overlay_internal(&app);
                        }
                        "toggle_widget" => {
                            crate::toggle_desktop_widget_internal(&app);
                        }
                        _ => {}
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
            parse_launch_args(["ecosystem-pc", "--toggle-widget"]),
            LaunchAction::ToggleWidget
        );
        assert_eq!(
            parse_launch_args(["ecosystem-pc", "--toggle-popover"]),
            LaunchAction::TogglePopover
        );
        assert_eq!(
            parse_launch_args(["ecosystem-pc", "--background", "--toggle-tv-mouse"]),
            LaunchAction::ToggleTvMouse
        );
    }

    #[test]
    fn parses_ipc_commands_strictly() {
        assert_eq!(
            parse_ipc_command("toggle_popover\n"),
            Some(IpcCommand::TogglePopover)
        );
        assert_eq!(
            parse_ipc_command("toggle_tv_mouse\n"),
            Some(IpcCommand::ToggleTvMouse)
        );
        assert_eq!(
            parse_ipc_command("cast_image:/tmp/a.png\n"),
            Some(IpcCommand::CastImage("/tmp/a.png".to_string()))
        );
        assert_eq!(
            parse_ipc_command("copy_image:/tmp/b.jpg"),
            Some(IpcCommand::CopyImage("/tmp/b.jpg".to_string()))
        );
        assert_eq!(parse_ipc_command("get_theme"), Some(IpcCommand::GetTheme));
        assert_eq!(parse_ipc_command("tv_status"), Some(IpcCommand::TvStatus));
        assert_eq!(parse_ipc_command("cast_stop"), Some(IpcCommand::CastStop));
        assert_eq!(parse_ipc_command("cast_image:  "), None);
        assert_eq!(
            parse_ipc_command("toggle_widget\n"),
            Some(IpcCommand::ToggleWidget)
        );
        assert_eq!(parse_ipc_command("  show_main\r\n"), Some(IpcCommand::ShowMain));
        assert_eq!(parse_ipc_command("ping"), Some(IpcCommand::Ping));
        assert_eq!(parse_ipc_command("rm -rf"), None);
        assert_eq!(parse_ipc_command(""), None);
    }

    #[test]
    fn qt_shortcut_keycodes_match_kglobalaccel_encoding() {
        assert_eq!(CTRL_SHIFT_M_QT_KEY, 0x0600_004d);
        assert_eq!(CTRL_SHIFT_M_QT_KEY, 100_663_373);
        assert_eq!(CTRL_SHIFT_E_QT_KEY, 0x0600_0045);
        assert_eq!(CTRL_SHIFT_E_QT_KEY, 100_663_365);
        assert_eq!(META_E_QT_KEY, 0x1000_0045);
        assert_eq!(META_E_QT_KEY, 268_435_525);
        assert_eq!(META_SHIFT_E_QT_KEY, 0x1200_0045);
        assert_eq!(META_SHIFT_E_QT_KEY, 301_989_957);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn busctl_shortcut_array_parser_handles_empty_and_nonempty() {
        assert!(!parse_busctl_int_array_nonempty("ai 0"));
        assert!(parse_busctl_int_array_nonempty("ai 1 100663373"));
        assert!(!parse_busctl_int_array_nonempty(""));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bounded_ipc_reader_accepts_normal_rejects_oversized_and_times_out() {
        let ok = read_bounded_ipc_line(
            &b"tv_status\n"[..],
            MAX_IPC_LINE_BYTES,
            Duration::from_secs(1),
        )
        .await;
        assert_eq!(ok, Ok("tv_status\n".to_string()));

        let big = vec![b'x'; MAX_IPC_LINE_BYTES + 256];
        let err = read_bounded_ipc_line(
            big.as_slice(),
            MAX_IPC_LINE_BYTES,
            Duration::from_secs(1),
        )
        .await;
        assert_eq!(err, Err("line_too_large"));

        let (mut _writer, reader) = tokio::io::duplex(64);
        let timed_out = read_bounded_ipc_line(
            reader,
            MAX_IPC_LINE_BYTES,
            Duration::from_millis(80),
        )
        .await;
        assert_eq!(timed_out, Err("timeout"));
    }
}
