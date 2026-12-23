//! Modular low-latency input engine for Ecosystem (inspired by WinDock's `windock-input` model,
//! adapted directly inside Tauri/Rust with zero extra processes or WebViews).
//!
//! Safety guarantees:
//! - ~240 msg/s rate-limit budget (coalescing relative `MouseMove` deltas while preserving clicks/keys)
//! - 500 ms client heartbeat support + **2 s idle auto-release** watchdog for any held buttons/keys
//! - French AZERTY & full UTF-8 text injection via echo-suppressed clipboard paste (`Ctrl+V`)
//!   with generation-guarded clipboard snapshot restore (handles empty/non-text/image safely)

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arboard::Clipboard;
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use tokio::sync::mpsc;

use crate::clipboard_watcher::{self, ClipboardSnapshot};
#[cfg(target_os = "linux")]
use crate::wayland_ei::{self, WaylandEiDriver};

pub const MAX_INPUT_RATE_PER_SEC: u32 = 240;
pub const IDLE_AUTO_RELEASE: Duration = Duration::from_secs(2);
pub const CLIPBOARD_RESTORE_DELAY: Duration = Duration::from_millis(240);

#[derive(Debug, Clone)]
pub enum InputCommand {
    MouseMove { dx: f32, dy: f32 },
    MouseClick { button: String, state: String },
    MouseScroll { dx: f32, dy: f32 },
    TextInput { text: String },
    KeyAction { key: String },
    KeyCombo { modifiers: Vec<u32>, code: u32 },
    Heartbeat,
    ReleaseAll,
}

/// Shared clipboard handles used for AZERTY-safe UTF-8 paste injection & signature restore.
#[derive(Clone)]
pub struct ClipboardPasteContext {
    pub clipboard: Arc<Mutex<Option<Clipboard>>>,
    pub last_remote_clipboard: Arc<Mutex<Option<String>>>,
    generation: Arc<AtomicU64>,
    pending_restore: Arc<Mutex<Option<ClipboardSnapshot>>>,
}

impl ClipboardPasteContext {
    pub fn new(
        clipboard: Arc<Mutex<Option<Clipboard>>>,
        last_remote_clipboard: Arc<Mutex<Option<String>>>,
    ) -> Self {
        Self {
            clipboard,
            last_remote_clipboard,
            generation: Arc::new(AtomicU64::new(0)),
            pending_restore: Arc::new(Mutex::new(None)),
        }
    }

    /// Snapshots the prior clipboard once per burst so rapid consecutive pastes restore the true
    /// original clipboard instead of an intermediate pasted payload.
    pub fn begin_temp_paste(&self) -> u64 {
        let g = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut pending) = self.pending_restore.lock() {
            if pending.is_none() {
                *pending = Some(clipboard_watcher::snapshot_clipboard(&self.clipboard));
            }
        }
        g
    }

    /// Schedules delayed restoration of the saved clipboard snapshot if no newer paste superseded it.
    pub fn schedule_restore(&self, gen_id: u64, delay: Duration) {
        let ctx = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            if ctx.generation.load(Ordering::SeqCst) != gen_id {
                return;
            }
            let snap = ctx
                .pending_restore
                .lock()
                .ok()
                .and_then(|mut g| g.take());
            if let Some(s) = snap {
                clipboard_watcher::restore_clipboard_snapshot(
                    &ctx.clipboard,
                    &ctx.last_remote_clipboard,
                    &s,
                );
            }
        });
    }
}

/// Simple token-bucket rate limiter enforcing ~240 input messages/sec.
#[derive(Debug)]
pub struct RateLimiter {
    interval: Duration,
    last_emit: Option<Instant>,
}

impl RateLimiter {
    pub fn new(max_per_sec: u32) -> Self {
        let per = max_per_sec.max(1) as f64;
        Self {
            interval: Duration::from_secs_f64(1.0 / per),
            last_emit: None,
        }
    }

    pub fn allow_at(&mut self, now: Instant) -> bool {
        match self.last_emit {
            None => {
                self.last_emit = Some(now);
                true
            }
            Some(prev) if now.duration_since(prev) >= self.interval => {
                self.last_emit = Some(now);
                true
            }
            Some(_) => false,
        }
    }

    pub fn mark_sent(&mut self, now: Instant) {
        self.last_emit = Some(now);
    }
}

/// Tracks currently held mouse buttons and evdev keys for 2s idle auto-release safety.
#[derive(Debug, Default)]
pub struct HeldInputTracker {
    pub buttons: HashSet<u32>,
    pub keys: HashSet<u32>,
    pub last_activity: Option<Instant>,
}

impl HeldInputTracker {
    pub fn touch(&mut self, now: Instant) {
        self.last_activity = Some(now);
    }

    pub fn set_button(&mut self, code: u32, down: bool, now: Instant) {
        self.last_activity = Some(now);
        if down {
            self.buttons.insert(code);
        } else {
            self.buttons.remove(&code);
        }
    }

    pub fn set_key(&mut self, code: u32, down: bool, now: Instant) {
        self.last_activity = Some(now);
        if down {
            self.keys.insert(code);
        } else {
            self.keys.remove(&code);
        }
    }

    pub fn has_held(&self) -> bool {
        !self.buttons.is_empty() || !self.keys.is_empty()
    }

    pub fn should_auto_release(&self, now: Instant, idle_limit: Duration) -> bool {
        self.has_held()
            && self
                .last_activity
                .map(|t| now.duration_since(t) >= idle_limit)
                .unwrap_or(false)
    }

    pub fn drain_all(&mut self) -> (Vec<u32>, Vec<u32>) {
        let buttons = self.buttons.drain().collect();
        let keys = self.keys.drain().collect();
        (buttons, keys)
    }
}

enum InputBackend {
    #[cfg(target_os = "linux")]
    WaylandEi(WaylandEiDriver),
    Enigo(Enigo),
    DryRun,
}

fn init_input_backend(display_backend: &str) -> InputBackend {
    #[cfg(target_os = "linux")]
    if display_backend == "wayland" {
        match WaylandEiDriver::connect() {
            Ok(driver) => {
                println!(
                    "[Ecosystem][InputEngine] Native XDG RemoteDesktop + libei backend ready (AZERTY-safe, 240Hz cap, 2s auto-release)"
                );
                return InputBackend::WaylandEi(driver);
            }
            Err(err) => {
                eprintln!(
                    "[Ecosystem][InputEngine] Wayland libei unavailable ({}); trying Enigo fallback",
                    err
                );
            }
        }
    }

    match Enigo::new(&Settings::default()) {
        Ok(e) => {
            println!(
                "[Ecosystem][InputEngine] Enigo input backend initialized ({})",
                display_backend
            );
            InputBackend::Enigo(e)
        }
        Err(err) => {
            eprintln!(
                "[Ecosystem][InputEngine] No OS input backend available ({:?}); running dry-run",
                err
            );
            InputBackend::DryRun
        }
    }
}

fn release_all_held(backend: &mut InputBackend, tracker: &mut HeldInputTracker) {
    let (buttons, keys) = tracker.drain_all();
    if buttons.is_empty() && keys.is_empty() {
        return;
    }
    match backend {
        #[cfg(target_os = "linux")]
        InputBackend::WaylandEi(ei) => {
            for b in buttons {
                ei.button(b, false, true);
            }
            for k in keys {
                ei.key_state(k, false);
            }
        }
        InputBackend::Enigo(enigo) => {
            for b in buttons {
                let target_btn = match b {
                    0x111 => Button::Right,
                    0x112 => Button::Middle,
                    _ => Button::Left,
                };
                let _ = enigo.button(target_btn, Direction::Release);
            }
        }
        InputBackend::DryRun => {}
    }
}

fn dispatch_move(backend: &mut InputBackend, dx: f32, dy: f32) {
    match backend {
        #[cfg(target_os = "linux")]
        InputBackend::WaylandEi(ei) => ei.move_rel(dx, dy),
        InputBackend::Enigo(enigo) => {
            let _ = enigo.move_mouse(dx.round() as i32, dy.round() as i32, Coordinate::Rel);
        }
        InputBackend::DryRun => {}
    }
}

fn dispatch_text_input(
    backend: &mut InputBackend,
    text: &str,
    paste_ctx: &ClipboardPasteContext,
) {
    match backend {
        #[cfg(target_os = "linux")]
        InputBackend::WaylandEi(ei) => {
            // AZERTY & full UTF-8 safe injection: snapshot clipboard -> wl-copy -> Ctrl+V -> restore.
            let gen_id = paste_ctx.begin_temp_paste();
            if clipboard_watcher::set_clipboard_text_suppressed(
                &paste_ctx.clipboard,
                &paste_ctx.last_remote_clipboard,
                text,
            ) {
                std::thread::sleep(Duration::from_millis(25));
                ei.key_combo(&[wayland_ei::KEY_LEFTCTRL], wayland_ei::KEY_V);
                paste_ctx.schedule_restore(gen_id, CLIPBOARD_RESTORE_DELAY);
                return;
            }
            // Fallback: physical evdev typing with AZERTY-aware mapping.
            ei.type_text(text);
        }
        InputBackend::Enigo(enigo) => {
            let _ = enigo.text(text);
        }
        InputBackend::DryRun => {
            let _ = paste_ctx;
        }
    }
}

fn dispatch_command(
    backend: &mut InputBackend,
    tracker: &mut HeldInputTracker,
    paste_ctx: &ClipboardPasteContext,
    cmd: InputCommand,
    now: Instant,
) {
    match cmd {
        InputCommand::Heartbeat => {
            tracker.touch(now);
        }
        InputCommand::ReleaseAll => {
            release_all_held(backend, tracker);
        }
        InputCommand::MouseMove { dx, dy } => {
            tracker.touch(now);
            dispatch_move(backend, dx, dy);
        }
        InputCommand::MouseClick { button, state } => {
            let btn_code = match button.as_str() {
                "right" => 0x111,
                "middle" => 0x112,
                _ => 0x110,
            };
            match state.as_str() {
                "down" => tracker.set_button(btn_code, true, now),
                "up" => tracker.set_button(btn_code, false, now),
                _ => tracker.touch(now),
            }
            match backend {
                #[cfg(target_os = "linux")]
                InputBackend::WaylandEi(ei) => match state.as_str() {
                    "down" => ei.button(btn_code, true, false),
                    "up" => ei.button(btn_code, false, true),
                    _ => ei.button(btn_code, true, true),
                },
                InputBackend::Enigo(enigo) => {
                    let target_btn = match button.as_str() {
                        "right" => Button::Right,
                        "middle" => Button::Middle,
                        _ => Button::Left,
                    };
                    let direction = match state.as_str() {
                        "down" => Direction::Press,
                        "up" => Direction::Release,
                        _ => Direction::Click,
                    };
                    let _ = enigo.button(target_btn, direction);
                }
                InputBackend::DryRun => {}
            }
        }
        InputCommand::MouseScroll { dx, dy } => {
            tracker.touch(now);
            match backend {
                #[cfg(target_os = "linux")]
                InputBackend::WaylandEi(ei) => ei.scroll(dx, dy),
                InputBackend::Enigo(enigo) => {
                    if dy.abs() > f32::EPSILON {
                        let _ = enigo.scroll(dy.round() as i32, Axis::Vertical);
                    }
                    if dx.abs() > f32::EPSILON {
                        let _ = enigo.scroll(dx.round() as i32, Axis::Horizontal);
                    }
                }
                InputBackend::DryRun => {}
            }
        }
        InputCommand::TextInput { text } => {
            tracker.touch(now);
            if !text.is_empty() {
                dispatch_text_input(backend, &text, paste_ctx);
            }
        }
        InputCommand::KeyCombo { modifiers, code } => {
            tracker.touch(now);
            match backend {
                #[cfg(target_os = "linux")]
                InputBackend::WaylandEi(ei) => ei.key_combo(&modifiers, code),
                InputBackend::Enigo(_) | InputBackend::DryRun => {}
            }
        }
        InputCommand::KeyAction { key } => {
            tracker.touch(now);
            match backend {
                #[cfg(target_os = "linux")]
                InputBackend::WaylandEi(ei) => {
                    let azerty = wayland_ei::is_french_azerty_layout();
                    if let Some((mods, code)) = wayland_ei::parse_shortcut_combo(&key, azerty) {
                        ei.key_combo(&mods, code);
                    } else if let Some(code) = wayland_ei::named_key_to_evdev(&key) {
                        ei.key_click(code, false);
                    }
                }
                InputBackend::Enigo(enigo) => {
                    let key_target = match key.as_str() {
                        "Return" | "Enter" | "DpadCenter" => Some(Key::Return),
                        "Backspace" | "Back" => Some(Key::Backspace),
                        "Delete" | "ForwardDelete" => Some(Key::Delete),
                        "Escape" | "Esc" => Some(Key::Escape),
                        "Space" => Some(Key::Space),
                        "Tab" => Some(Key::Tab),
                        "LeftArrow" | "Left" | "DpadLeft" => Some(Key::LeftArrow),
                        "RightArrow" | "Right" | "DpadRight" => Some(Key::RightArrow),
                        "UpArrow" | "Up" | "DpadUp" => Some(Key::UpArrow),
                        "DownArrow" | "Down" | "DpadDown" => Some(Key::DownArrow),
                        "Home" => Some(Key::Home),
                        "End" => Some(Key::End),
                        "PageUp" => Some(Key::PageUp),
                        "PageDown" => Some(Key::PageDown),
                        "F11" => Some(Key::F11),
                        "MediaPlayPause" | "MediaPlay" => Some(Key::MediaPlayPause),
                        _ => None,
                    };
                    if let Some(k) = key_target {
                        let _ = enigo.key(k, Direction::Click);
                    }
                }
                InputBackend::DryRun => {}
            }
        }
    }
}

/// Spawns the dedicated input engine worker thread with 240 msg/s rate limiting,
/// relative move coalescing, and a 2-second idle auto-release watchdog.
pub fn spawn_input_engine(
    display_backend: String,
    input_ready: Arc<AtomicBool>,
    paste_ctx: ClipboardPasteContext,
) -> mpsc::UnboundedSender<InputCommand> {
    let (tx, mut rx) = mpsc::unbounded_channel::<InputCommand>();

    std::thread::Builder::new()
        .name("ecosystem-input-engine".to_string())
        .spawn(move || {
            let mut backend = init_input_backend(&display_backend);
            if !matches!(backend, InputBackend::DryRun) {
                input_ready.store(true, Ordering::SeqCst);
            }

            let mut tracker = HeldInputTracker::default();
            let mut move_limiter = RateLimiter::new(MAX_INPUT_RATE_PER_SEC);
            let mut pending_dx = 0.0_f32;
            let mut pending_dy = 0.0_f32;

            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .expect("input engine timer runtime");

            rt.block_on(async move {
                let mut watchdog = tokio::time::interval(Duration::from_millis(250));
                loop {
                    tokio::select! {
                        maybe_cmd = rx.recv() => {
                            let Some(first) = maybe_cmd else {
                                break;
                            };
                            let mut non_moves = Vec::new();
                            match first {
                                InputCommand::MouseMove { dx, dy } => {
                                    pending_dx += dx;
                                    pending_dy += dy;
                                }
                                other => non_moves.push(other),
                            }
                            while let Ok(next) = rx.try_recv() {
                                match next {
                                    InputCommand::MouseMove { dx, dy } => {
                                        pending_dx += dx;
                                        pending_dy += dy;
                                    }
                                    other => non_moves.push(other),
                                }
                            }
                            let now = Instant::now();
                            if (pending_dx.abs() > 0.01 || pending_dy.abs() > 0.01)
                                && move_limiter.allow_at(now)
                            {
                                tracker.touch(now);
                                dispatch_move(&mut backend, pending_dx, pending_dy);
                                pending_dx = 0.0;
                                pending_dy = 0.0;
                            }
                            for cmd in non_moves {
                                dispatch_command(&mut backend, &mut tracker, &paste_ctx, cmd, now);
                            }
                        }
                        _ = watchdog.tick() => {
                            let now = Instant::now();
                            if (pending_dx.abs() > 0.01 || pending_dy.abs() > 0.01)
                                && move_limiter.allow_at(now)
                            {
                                tracker.touch(now);
                                dispatch_move(&mut backend, pending_dx, pending_dy);
                                pending_dx = 0.0;
                                pending_dy = 0.0;
                            }
                            if tracker.should_auto_release(now, IDLE_AUTO_RELEASE) {
                                println!("[Ecosystem][InputEngine] 2s idle watchdog auto-released held inputs");
                                release_all_held(&mut backend, &mut tracker);
                            }
                        }
                    }
                }
                release_all_held(&mut backend, &mut tracker);
            });
        })
        .expect("Failed to spawn ecosystem input engine thread");

    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_caps_burst_near_240_hz() {
        let mut rl = RateLimiter::new(240);
        let t0 = Instant::now();
        assert!(rl.allow_at(t0));
        assert!(!rl.allow_at(t0 + Duration::from_millis(1)));
        assert!(!rl.allow_at(t0 + Duration::from_millis(3)));
        assert!(rl.allow_at(t0 + Duration::from_millis(5)));
    }

    #[test]
    fn held_input_tracker_auto_releases_after_two_seconds() {
        let mut tracker = HeldInputTracker::default();
        let t0 = Instant::now();
        tracker.set_button(0x110, true, t0);
        tracker.set_key(29, true, t0);
        assert!(tracker.has_held());
        assert!(!tracker.should_auto_release(t0 + Duration::from_millis(500), IDLE_AUTO_RELEASE));
        tracker.touch(t0 + Duration::from_millis(1500));
        assert!(!tracker.should_auto_release(t0 + Duration::from_millis(3000), IDLE_AUTO_RELEASE));
        assert!(tracker.should_auto_release(t0 + Duration::from_millis(3600), IDLE_AUTO_RELEASE));
        let (btns, keys) = tracker.drain_all();
        assert_eq!(btns, vec![0x110]);
        assert_eq!(keys, vec![29]);
        assert!(!tracker.has_held());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn azerty_shortcut_and_char_mappings_are_correct() {
        // On French AZERTY, physical scancode 16 is 'a' and 17 is 'z'.
        assert_eq!(wayland_ei::char_to_evdev_azerty('a'), Some((16, false)));
        assert_eq!(wayland_ei::char_to_evdev_azerty('z'), Some((17, false)));
        assert_eq!(wayland_ei::char_to_evdev_azerty('é'), Some((3, false)));
        assert_eq!(
            wayland_ei::parse_shortcut_combo("Ctrl+V", true),
            Some((vec![wayland_ei::KEY_LEFTCTRL], 47))
        );
        assert_eq!(
            wayland_ei::parse_shortcut_combo("Ctrl+A", true),
            Some((vec![wayland_ei::KEY_LEFTCTRL], 16))
        );
        assert_eq!(
            wayland_ei::parse_shortcut_combo("Ctrl+Z", true),
            Some((vec![wayland_ei::KEY_LEFTCTRL], 17))
        );
        assert_eq!(wayland_ei::named_key_to_evdev("F11"), Some(87));
    }
}
