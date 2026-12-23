#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ashpd::desktop::remote_desktop::{DeviceType, RemoteDesktop};
use ashpd::desktop::PersistMode;
use reis::ei;
use reis::handshake::HandshakeResp;
use reis::PendingRequestResult;

const RESTORE_TOKEN_FILE: &str = "wayland_restore_token";

fn restore_token_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("ecosystem-pc").join(RESTORE_TOKEN_FILE))
}

fn load_restore_token_from(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn save_restore_token_to(path: &Path, token: &str) -> Result<(), String> {
    let clean = token.trim();
    if clean.is_empty() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create portal config dir: {}", e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    std::fs::write(path, format!("{}\n", clean))
        .map_err(|e| format!("Failed to persist Wayland restore token: {}", e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to tighten permissions on restore token: {}", e))?;
    }
    Ok(())
}

// Linux evdev button codes (/usr/include/linux/input-event-codes.h)
pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;

#[derive(Default)]
struct SeatState {
    capabilities: HashMap<String, u64>,
}

#[derive(Default)]
struct DeviceState {
    name: String,
    interfaces: HashMap<String, reis::Object>,
    resumed: bool,
    emulating: bool,
    max_x: f32,
    max_y: f32,
}

impl DeviceState {
    fn interface<T: reis::Interface>(&self) -> Option<T> {
        self.interfaces.get(T::NAME)?.clone().downcast()
    }
}

/// Native Wayland input injector using XDG RemoteDesktop Portal (`ashpd`) + `libei` (`reis`).
/// Works reliably on KDE Plasma (`kwin_wayland`), GNOME (`mutter`), and Hyprland,
/// properly waiting for asynchronous `ei_device.resumed` events and flushing without artificial sleep.
pub struct WaylandEiDriver {
    context: ei::Context,
    _connection: ei::Connection,
    seats: HashMap<ei::Seat, SeatState>,
    devices: HashMap<ei::Device, DeviceState>,
    last_serial: u32,
    sequence: u32,
    started_at: Instant,
    last_poll_at: Instant,
    abs_x: f32,
    abs_y: f32,
}

impl WaylandEiDriver {
    pub fn connect() -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("Failed to build tokio runtime for libei: {}", e))?;

        let stream = rt.block_on(Self::open_portal_eis_stream())?;
        stream
            .set_nonblocking(true)
            .map_err(|e| format!("Failed to set EIS socket nonblocking: {}", e))?;

        let context = ei::Context::new(stream)
            .map_err(|e| format!("Failed to create libei context: {:?}", e))?;

        let HandshakeResp {
            connection,
            serial,
            ..
        } = reis::handshake::ei_handshake_blocking(
            &context,
            "ecosystem-pc",
            ei::handshake::ContextType::Sender,
        )
        .map_err(|e| format!("libei handshake failed: {:?}", e))?;

        let _ = context.flush();

        let mut driver = Self {
            context,
            _connection: connection,
            seats: HashMap::new(),
            devices: HashMap::new(),
            last_serial: serial,
            sequence: serial.wrapping_add(1),
            started_at: Instant::now(),
            last_poll_at: Instant::now(),
            abs_x: 960.0,
            abs_y: 540.0,
        };

        // Wait up to 3 seconds for seat capabilities + resumed virtual pointer/keyboard devices.
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            driver.poll_events();
            let has_pointer = driver.devices.values().any(|d| {
                d.emulating
                    && (d.interface::<ei::Pointer>().is_some()
                        || d.interface::<ei::PointerAbsolute>().is_some())
            });
            if has_pointer {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        let summary: Vec<String> = driver
            .devices
            .values()
            .map(|d| {
                let mut ifaces: Vec<&str> = d.interfaces.keys().map(|s| s.as_str()).collect();
                ifaces.sort();
                format!("{}[emulating={}]({})", d.name, d.emulating, ifaces.join(","))
            })
            .collect();
        println!(
            "[Ecosystem][WaylandEI] Connected devices ({}): {}",
            summary.len(),
            summary.join(" | ")
        );

        if driver.devices.is_empty() {
            return Err("libei connected but compositor exposed 0 input devices".to_string());
        }

        Ok(driver)
    }

    async fn open_portal_eis_stream() -> Result<UnixStream, String> {
        let token_path = restore_token_path();
        let saved_token = token_path.as_deref().and_then(load_restore_token_from);

        match Self::open_portal_eis_stream_once(saved_token.as_deref(), token_path.as_deref()).await {
            Ok(stream) => Ok(stream),
            Err(first_err) if saved_token.is_some() => {
                if let Some(ref p) = token_path {
                    let _ = std::fs::remove_file(p);
                }
                eprintln!(
                    "[Ecosystem][WaylandEI] Saved portal restore token failed ({}); requesting fresh approval",
                    first_err
                );
                Self::open_portal_eis_stream_once(None, token_path.as_deref()).await
            }
            Err(err) => Err(err),
        }
    }

    async fn open_portal_eis_stream_once(
        restore_token: Option<&str>,
        token_path: Option<&Path>,
    ) -> Result<UnixStream, String> {
        let proxy = RemoteDesktop::new()
            .await
            .map_err(|e| format!("RemoteDesktop portal unavailable: {}", e))?;
        let session = proxy
            .create_session()
            .await
            .map_err(|e| format!("create_session failed: {}", e))?;
        proxy
            .select_devices(
                &session,
                DeviceType::Pointer | DeviceType::Keyboard,
                restore_token,
                PersistMode::ExplicitlyRevoked,
            )
            .await
            .map_err(|e| format!("select_devices failed: {}", e))?;
        let response = proxy
            .start(&session, None)
            .await
            .map_err(|e| format!("portal start/approval failed: {}", e))?;
        let selected = response
            .response()
            .map_err(|e| format!("portal start response failed: {}", e))?;
        if let Some(new_token) = selected.restore_token().map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(p) = token_path {
                if let Err(err) = save_restore_token_to(p, new_token) {
                    eprintln!("[Ecosystem][WaylandEI] {}", err);
                } else {
                    println!(
                        "[Ecosystem][WaylandEI] Saved persistent KDE/Wayland remote-control restore token"
                    );
                }
            }
        } else {
            println!(
                "[Ecosystem][WaylandEI] Portal approved session without a restore_token (enable 'Allow restoring on future sessions' in KDE dialog to persist across restarts)"
            );
        }
        let fd = proxy
            .connect_to_eis(&session)
            .await
            .map_err(|e| format!("connect_to_eis failed: {}", e))?;
        Ok(UnixStream::from(fd))
    }

    pub fn poll_events(&mut self) {
        match self.context.read() {
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => return,
        }

        let mut to_start: Vec<ei::Device> = Vec::new();

        while let Some(result) = self.context.pending_event() {
            let PendingRequestResult::Request(event) = result else {
                continue;
            };

            match event {
                ei::Event::Connection(_, ei::connection::Event::Seat { seat }) => {
                    self.seats.insert(seat, SeatState::default());
                }
                ei::Event::Connection(_, ei::connection::Event::Ping { ping }) => {
                    if ping.is_alive() {
                        ping.done(0);
                    }
                }
                ei::Event::Seat(seat, req) => {
                    let seat_state = self.seats.entry(seat.clone()).or_default();
                    match req {
                        ei::seat::Event::Capability { mask, interface } => {
                            seat_state.capabilities.insert(interface, mask);
                        }
                        ei::seat::Event::Done => {
                            let mut mask = 0u64;
                            for cap in [
                                "ei_pointer",
                                "ei_pointer_absolute",
                                "ei_button",
                                "ei_scroll",
                                "ei_keyboard",
                            ] {
                                if let Some(bits) = seat_state.capabilities.get(cap) {
                                    mask |= *bits;
                                }
                            }
                            seat.bind(mask);
                        }
                        ei::seat::Event::Device { device } => {
                            self.devices.insert(device, DeviceState::default());
                        }
                        _ => {}
                    }
                }
                ei::Event::Device(device, req) => {
                    let dev = self.devices.entry(device.clone()).or_default();
                    match req {
                        ei::device::Event::Name { name } => dev.name = name,
                        ei::device::Event::Interface { object } => {
                            dev.interfaces.insert(object.interface().to_string(), object);
                        }
                        ei::device::Event::Region {
                            offset_x,
                            offset_y,
                            width,
                            hight,
                            ..
                        } => {
                            dev.max_x = dev.max_x.max((offset_x + width) as f32);
                            dev.max_y = dev.max_y.max((offset_y + hight) as f32);
                        }
                        ei::device::Event::Resumed { serial } => {
                            self.last_serial = serial;
                            dev.resumed = true;
                            if !dev.emulating {
                                to_start.push(device.clone());
                            }
                        }
                        ei::device::Event::Paused { serial } => {
                            self.last_serial = serial;
                            dev.resumed = false;
                            dev.emulating = false;
                        }
                        ei::device::Event::Destroyed { .. } => {
                            self.devices.remove(&device);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        for device in to_start {
            if device.is_alive() {
                device.start_emulating(self.last_serial, self.sequence);
                self.sequence = self.sequence.wrapping_add(1);
                if let Some(dev) = self.devices.get_mut(&device) {
                    dev.emulating = true;
                }
            }
        }

        let _ = self.context.flush();
    }

    fn timestamp_us(&self) -> u64 {
        self.started_at.elapsed().as_micros() as u64
    }

    fn next_frame(&mut self, device: &ei::Device) {
        let ts = self.timestamp_us();
        device.frame(self.sequence, ts);
        self.sequence = self.sequence.wrapping_add(1);
        let _ = self.context.flush();
    }

    fn maybe_poll_events(&mut self) {
        if self.last_poll_at.elapsed() >= Duration::from_millis(250) {
            self.last_poll_at = Instant::now();
            self.poll_events();
        }
    }

    pub fn move_rel(&mut self, dx: f32, dy: f32) {
        self.maybe_poll_events();

        // Preferred: relative pointer motion (`ei_pointer`)
        let rel_target = self.devices.iter().find_map(|(dev, data)| {
            if data.emulating {
                data.interface::<ei::Pointer>().map(|p| (dev.clone(), p))
            } else {
                None
            }
        });

        if let Some((device, pointer)) = rel_target {
            if pointer.is_alive() {
                pointer.motion_relative(dx, dy);
                self.next_frame(&device);
                return;
            }
        }

        // Fallback: absolute pointer (`ei_pointer_absolute`) if compositor only exposes absolute
        let abs_target = self.devices.iter().find_map(|(dev, data)| {
            if data.emulating {
                data.interface::<ei::PointerAbsolute>()
                    .map(|p| (dev.clone(), p, data.max_x, data.max_y))
            } else {
                None
            }
        });

        if let Some((device, pointer_abs, max_x, max_y)) = abs_target {
            if pointer_abs.is_alive() {
                let bound_x = if max_x > 1.0 { max_x } else { 1920.0 };
                let bound_y = if max_y > 1.0 { max_y } else { 1080.0 };
                self.abs_x = (self.abs_x + dx).clamp(0.0, bound_x);
                self.abs_y = (self.abs_y + dy).clamp(0.0, bound_y);
                pointer_abs.motion_absolute(self.abs_x, self.abs_y);
                self.next_frame(&device);
            }
        }
    }

    pub fn button(&mut self, btn_code: u32, press: bool, release: bool) {
        self.poll_events();
        let target = self.devices.iter().find_map(|(dev, data)| {
            if data.emulating {
                data.interface::<ei::Button>().map(|b| (dev.clone(), b))
            } else {
                None
            }
        });

        if let Some((device, button)) = target {
            if !button.is_alive() {
                return;
            }
            if press {
                button.button(btn_code, ei::button::ButtonState::Press);
                self.next_frame(&device);
            }
            if release {
                button.button(btn_code, ei::button::ButtonState::Released);
                self.next_frame(&device);
            }
        }
    }

    pub fn scroll(&mut self, dx: f32, dy: f32) {
        self.maybe_poll_events();
        let target = self.devices.iter().find_map(|(dev, data)| {
            if data.emulating {
                data.interface::<ei::Scroll>().map(|s| (dev.clone(), s))
            } else {
                None
            }
        });

        if let Some((device, scroll)) = target {
            if scroll.is_alive() {
                // EIS scroll units are logical pixels (~15px per wheel notch)
                scroll.scroll(dx * 15.0, dy * 15.0);
                self.next_frame(&device);
            }
        }
    }

    pub fn key_state(&mut self, evdev_code: u32, pressed: bool) {
        self.poll_events();
        let target = self.devices.iter().find_map(|(dev, data)| {
            if data.emulating {
                data.interface::<ei::Keyboard>().map(|k| (dev.clone(), k))
            } else {
                None
            }
        });
        if let Some((device, kb)) = target {
            if !kb.is_alive() {
                return;
            }
            let state = if pressed {
                ei::keyboard::KeyState::Press
            } else {
                ei::keyboard::KeyState::Released
            };
            kb.key(evdev_code, state);
            self.next_frame(&device);
        }
    }

    pub fn key_combo(&mut self, modifiers: &[u32], evdev_code: u32) {
        self.poll_events();
        let target = self.devices.iter().find_map(|(dev, data)| {
            if data.emulating {
                data.interface::<ei::Keyboard>().map(|k| (dev.clone(), k))
            } else {
                None
            }
        });
        if let Some((device, kb)) = target {
            if !kb.is_alive() {
                return;
            }
            for &m in modifiers {
                kb.key(m, ei::keyboard::KeyState::Press);
                self.next_frame(&device);
            }
            kb.key(evdev_code, ei::keyboard::KeyState::Press);
            self.next_frame(&device);
            kb.key(evdev_code, ei::keyboard::KeyState::Released);
            self.next_frame(&device);
            for &m in modifiers.iter().rev() {
                kb.key(m, ei::keyboard::KeyState::Released);
                self.next_frame(&device);
            }
        }
    }

    pub fn key_click(&mut self, evdev_code: u32, with_shift: bool) {
        if with_shift {
            self.key_combo(&[42], evdev_code); // KEY_LEFTSHIFT
        } else {
            self.key_combo(&[], evdev_code);
        }
    }

    pub fn type_text(&mut self, text: &str) {
        let azerty = is_french_azerty_layout();
        for ch in text.chars() {
            let mapping = if azerty {
                char_to_evdev_azerty(ch)
            } else {
                char_to_evdev(ch)
            };
            if let Some((code, shift)) = mapping {
                self.key_click(code, shift);
            }
        }
    }
}

pub const KEY_LEFTCTRL: u32 = 29;
pub const KEY_LEFTSHIFT: u32 = 42;
pub const KEY_LEFTALT: u32 = 56;
pub const KEY_LEFTMETA: u32 = 125;
pub const KEY_V: u32 = 47;

/// Detects whether the active KDE Plasma / XKB session uses a French AZERTY layout.
pub fn is_french_azerty_layout() -> bool {
    static IS_AZERTY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS_AZERTY.get_or_init(|| {
        if let Ok(out) = std::process::Command::new("qdbus6")
            .args([
                "org.kde.keyboard",
                "/Layouts",
                "org.kde.KeyboardLayouts.getLayoutsList",
            ])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).to_lowercase();
                if s.contains("\"fr\"") || s.contains("french") || s.contains("azerty") {
                    return true;
                }
            }
        }
        if let Ok(out) = std::process::Command::new("localectl")
            .arg("status")
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).to_lowercase();
                if s.contains("x11 layout: fr")
                    || s.contains("vc keymap: fr")
                    || s.contains("azerty")
                {
                    return true;
                }
            }
        }
        std::env::var("LANG")
            .map(|l| l.to_lowercase().starts_with("fr_"))
            .unwrap_or(false)
    })
}

/// Parses shortcut strings like `"Ctrl+V"`, `"Ctrl+Shift+T"`, `"Alt+Tab"`, `"Super"` into
/// `(modifier_evdev_codes, main_key_evdev_code)`, respecting French AZERTY letter positions.
pub fn parse_shortcut_combo(name: &str, azerty: bool) -> Option<(Vec<u32>, u32)> {
    let trimmed = name.trim();
    if !trimmed.contains('+') {
        return None;
    }
    let parts: Vec<&str> = trimmed.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 {
        return None;
    }
    let mut mods = Vec::new();
    for &m in &parts[..parts.len() - 1] {
        match m.to_lowercase().as_str() {
            "ctrl" | "control" => mods.push(KEY_LEFTCTRL),
            "shift" => mods.push(KEY_LEFTSHIFT),
            "alt" => mods.push(KEY_LEFTALT),
            "meta" | "super" | "win" => mods.push(KEY_LEFTMETA),
            _ => return None,
        }
    }
    let last = parts[parts.len() - 1];
    let code = named_key_to_evdev(last).or_else(|| {
        let mut chars = last.chars();
        let ch = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        let lower = ch.to_ascii_lowercase();
        if azerty {
            char_to_evdev_azerty(lower).map(|(c, _)| c)
        } else {
            char_to_evdev(lower).map(|(c, _)| c)
        }
    })?;
    Some((mods, code))
}

pub fn named_key_to_evdev(name: &str) -> Option<u32> {
    match name {
        "Return" | "Enter" | "DpadCenter" => Some(28),
        "Backspace" | "Back" => Some(14),
        "Delete" | "ForwardDelete" => Some(111),
        "Escape" | "Esc" => Some(1),
        "Space" => Some(57),
        "Tab" => Some(15),
        "LeftArrow" | "Left" | "DpadLeft" => Some(105),
        "RightArrow" | "Right" | "DpadRight" => Some(106),
        "UpArrow" | "Up" | "DpadUp" => Some(103),
        "DownArrow" | "Down" | "DpadDown" => Some(108),
        "Home" => Some(102),
        "End" => Some(107),
        "PageUp" => Some(104),
        "PageDown" => Some(109),
        "F1" => Some(59),
        "F2" => Some(60),
        "F3" => Some(61),
        "F4" => Some(62),
        "F5" => Some(63),
        "F6" => Some(64),
        "F7" => Some(65),
        "F8" => Some(66),
        "F9" => Some(67),
        "F10" => Some(68),
        "F11" => Some(87),
        "F12" => Some(88),
        "LeftCtrl" | "Ctrl" => Some(KEY_LEFTCTRL),
        "LeftShift" | "Shift" => Some(KEY_LEFTSHIFT),
        "LeftAlt" | "Alt" => Some(KEY_LEFTALT),
        "Super" | "Meta" | "LeftMeta" => Some(KEY_LEFTMETA),
        "VolumeMute" | "Mute" => Some(113),
        "VolumeDown" => Some(114),
        "VolumeUp" => Some(115),
        "MediaPlayPause" | "MediaPlay" => Some(164),
        "MediaNext" => Some(163),
        "MediaPrev" | "MediaPrevious" => Some(165),
        "MediaStop" => Some(166),
        _ => None,
    }
}

/// French AZERTY physical evdev scancode mapping (fallback when clipboard paste is unavailable).
pub fn char_to_evdev_azerty(c: char) -> Option<(u32, bool)> {
    Some(match c {
        'a' => (16, false), 'A' => (16, true),
        'z' => (17, false), 'Z' => (17, true),
        'e' => (18, false), 'E' => (18, true),
        'r' => (19, false), 'R' => (19, true),
        't' => (20, false), 'T' => (20, true),
        'y' => (21, false), 'Y' => (21, true),
        'u' => (22, false), 'U' => (22, true),
        'i' => (23, false), 'I' => (23, true),
        'o' => (24, false), 'O' => (24, true),
        'p' => (25, false), 'P' => (25, true),
        'q' => (30, false), 'Q' => (30, true),
        's' => (31, false), 'S' => (31, true),
        'd' => (32, false), 'D' => (32, true),
        'f' => (33, false), 'F' => (33, true),
        'g' => (34, false), 'G' => (34, true),
        'h' => (35, false), 'H' => (35, true),
        'j' => (36, false), 'J' => (36, true),
        'k' => (37, false), 'K' => (37, true),
        'l' => (38, false), 'L' => (38, true),
        'm' => (39, false), 'M' => (39, true),
        'w' => (44, false), 'W' => (44, true),
        'x' => (45, false), 'X' => (45, true),
        'c' => (46, false), 'C' => (46, true),
        'v' => (47, false), 'V' => (47, true),
        'b' => (48, false), 'B' => (48, true),
        'n' => (49, false), 'N' => (49, true),
        '&' => (2, false),  '1' => (2, true),
        'é' => (3, false),  '2' => (3, true),
        '"' => (4, false),  '3' => (4, true),
        '\'' => (5, false), '4' => (5, true),
        '(' => (6, false),  '5' => (6, true),
        '-' => (7, false),  '6' => (7, true),
        'è' => (8, false),  '7' => (8, true),
        '_' => (9, false),  '8' => (9, true),
        'ç' => (10, false), '9' => (10, true),
        'à' => (11, false), '0' => (11, true),
        ')' => (12, false), '°' => (12, true),
        '=' => (13, false), '+' => (13, true),
        ' ' => (57, false),
        '\n' => (28, false),
        '\t' => (15, false),
        ',' => (50, false), '?' => (50, true),
        ';' => (51, false), '.' => (51, true),
        ':' => (52, false), '/' => (52, true),
        '!' => (53, false), '§' => (53, true),
        'ù' => (40, false), '%' => (40, true),
        '*' => (43, false), 'µ' => (43, true),
        '$' => (27, false), '£' => (27, true),
        _ => return None,
    })
}

fn char_to_evdev(c: char) -> Option<(u32, bool)> {
    Some(match c {
        'a' => (30, false), 'A' => (30, true),
        'b' => (48, false), 'B' => (48, true),
        'c' => (46, false), 'C' => (46, true),
        'd' => (32, false), 'D' => (32, true),
        'e' => (18, false), 'E' => (18, true),
        'f' => (33, false), 'F' => (33, true),
        'g' => (34, false), 'G' => (34, true),
        'h' => (35, false), 'H' => (35, true),
        'i' => (23, false), 'I' => (23, true),
        'j' => (36, false), 'J' => (36, true),
        'k' => (37, false), 'K' => (37, true),
        'l' => (38, false), 'L' => (38, true),
        'm' => (50, false), 'M' => (50, true),
        'n' => (49, false), 'N' => (49, true),
        'o' => (24, false), 'O' => (24, true),
        'p' => (25, false), 'P' => (25, true),
        'q' => (16, false), 'Q' => (16, true),
        'r' => (19, false), 'R' => (19, true),
        's' => (31, false), 'S' => (31, true),
        't' => (20, false), 'T' => (20, true),
        'u' => (22, false), 'U' => (22, true),
        'v' => (47, false), 'V' => (47, true),
        'w' => (17, false), 'W' => (17, true),
        'x' => (45, false), 'X' => (45, true),
        'y' => (21, false), 'Y' => (21, true),
        'z' => (44, false), 'Z' => (44, true),
        '1' => (2, false),  '!' => (2, true),
        '2' => (3, false),  '@' => (3, true),
        '3' => (4, false),  '#' => (4, true),
        '4' => (5, false),  '$' => (5, true),
        '5' => (6, false),  '%' => (6, true),
        '6' => (7, false),  '^' => (7, true),
        '7' => (8, false),  '&' => (8, true),
        '8' => (9, false),  '*' => (9, true),
        '9' => (10, false), '(' => (10, true),
        '0' => (11, false), ')' => (11, true),
        ' ' => (57, false),
        '\n' => (28, false),
        '\t' => (15, false),
        '-' => (12, false), '_' => (12, true),
        '=' => (13, false), '+' => (13, true),
        '[' => (26, false), '{' => (26, true),
        ']' => (27, false), '}' => (27, true),
        ';' => (39, false), ':' => (39, true),
        '\'' => (40, false), '"' => (40, true),
        ',' => (51, false), '<' => (51, true),
        '.' => (52, false), '>' => (52, true),
        '/' => (53, false), '?' => (53, true),
        '\\' => (43, false), '|' => (43, true),
        '`' => (41, false), '~' => (41, true),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn restore_token_roundtrip_and_permissions() {
        let dir = std::env::temp_dir().join(format!(
            "ecosystem_wayland_token_test_{}",
            uuid::Uuid::new_v4()
        ));
        let token_path = dir.join("ecosystem-pc").join(RESTORE_TOKEN_FILE);
        assert_eq!(load_restore_token_from(&token_path), None);

        save_restore_token_to(&token_path, "  kde-token-abc123  ").expect("save token");
        assert_eq!(
            load_restore_token_from(&token_path).as_deref(),
            Some("kde-token-abc123")
        );

        let mode = std::fs::metadata(&token_path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
