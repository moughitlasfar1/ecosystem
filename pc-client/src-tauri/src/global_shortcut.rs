use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchAction {
    ShowMain,
    Background,
    ToggleTvMouse,
    ToggleWidget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcCommand {
    ShowMain,
    Ping,
    ToggleTvMouse,
    ToggleWidget,
    CastImage(String),
    CopyImage(String),
    GetTheme,
}

pub const TV_MOUSE_DESKTOP_ID: &str = "ecosystem-tv-mouse.desktop";
pub const TV_MOUSE_COMPONENT_FRIENDLY: &str = "Toggle Android TV Mouse (Ecosystem)";
/// Qt::CTRL (0x04000000) | Qt::SHIFT (0x02000000) | Qt::Key_M (0x4d)
pub const CTRL_SHIFT_M_QT_KEY: i32 = 0x0400_0000 | 0x0200_0000 | 0x4d;

pub const WIDGET_DESKTOP_ID: &str = "ecosystem-desktop-widget.desktop";
pub const WIDGET_COMPONENT_FRIENDLY: &str = "Toggle Ecosystem Desktop Widget";
/// Qt::CTRL (0x04000000) | Qt::SHIFT (0x02000000) | Qt::Key_E (0x45)
pub const CTRL_SHIFT_E_QT_KEY: i32 = 0x0400_0000 | 0x0200_0000 | 0x45;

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
}

#[cfg(target_os = "linux")]
const KDE_SHORTCUTS: [KdeShortcutSpec; 2] = [
    KdeShortcutSpec {
        desktop_id: TV_MOUSE_DESKTOP_ID,
        name: TV_MOUSE_COMPONENT_FRIENDLY,
        comment: "Control your Android TV cursor with your PC mouse (Ctrl+Shift+M)",
        cli_flag: "--toggle-tv-mouse",
        icon: "input-mouse",
        qt_key: CTRL_SHIFT_M_QT_KEY,
        shortcut_label: "Ctrl+Shift+M",
    },
    KdeShortcutSpec {
        desktop_id: WIDGET_DESKTOP_ID,
        name: WIDGET_COMPONENT_FRIENDLY,
        comment: "Toggle the Ecosystem Desktop Companion Widget (Ctrl+Shift+E)",
        cli_flag: "--toggle-widget",
        icon: "network-wireless",
        qt_key: CTRL_SHIFT_E_QT_KEY,
        shortcut_label: "Ctrl+Shift+E",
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
        "toggle_tv_mouse" => Some(IpcCommand::ToggleTvMouse),
        "toggle_widget" => Some(IpcCommand::ToggleWidget),
        "show_main" => Some(IpcCommand::ShowMain),
        "get_theme" => Some(IpcCommand::GetTheme),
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
                    let reply = match parse_ipc_command(&line) {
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
                            match crate::cast_image_internal(&app_clone, path) {
                                Ok(url) => format!("{}\n", url),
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
                        Some(IpcCommand::Ping) | None => "ok\n".to_string(),
                    };
                    let _ = writer_half.write_all(reply.as_bytes()).await;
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
            return true;
        }
    }

    let conflict = Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.kde.kglobalaccel",
            "/kglobalaccel",
            "org.kde.KGlobalAccel",
            "getGlobalShortcutsByKey",
            "i",
            &spec.qt_key.to_string(),
        ])
        .output();

    let key_taken_by_other = conflict
        .ok()
        .map(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            !s.trim().ends_with(" 0") && !s.contains(spec.desktop_id)
        })
        .unwrap_or(false);

    if key_taken_by_other {
        eprintln!(
            "[Ecosystem][Shortcut] {} is already bound by another KDE app; set shortcut in System Settings under '{}'",
            spec.shortcut_label, spec.name
        );
        return true;
    }

    let key_str = spec.qt_key.to_string();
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
                "[Ecosystem][Shortcut] Global Ctrl+Shift+M & Ctrl+Shift+E bound via KDE KGlobalAccel ({}, {})",
                TV_MOUSE_DESKTOP_ID, WIDGET_DESKTOP_ID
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
        assert_eq!(
            parse_ipc_command("cast_image:/tmp/a.png\n"),
            Some(IpcCommand::CastImage("/tmp/a.png".to_string()))
        );
        assert_eq!(
            parse_ipc_command("copy_image:/tmp/b.jpg"),
            Some(IpcCommand::CopyImage("/tmp/b.jpg".to_string()))
        );
        assert_eq!(parse_ipc_command("get_theme"), Some(IpcCommand::GetTheme));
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
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn busctl_shortcut_array_parser_handles_empty_and_nonempty() {
        assert!(!parse_busctl_int_array_nonempty("ai 0"));
        assert!(parse_busctl_int_array_nonempty("ai 1 100663373"));
        assert!(!parse_busctl_int_array_nonempty(""));
    }
}
