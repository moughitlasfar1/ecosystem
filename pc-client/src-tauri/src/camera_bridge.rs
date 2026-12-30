use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_WS_PORT: u16 = 8900;
pub const V4L2_RELOAD_CMD: &str =
    "sudo modprobe -r v4l2loopback && sudo modprobe v4l2loopback exclusive_caps=1 card_label=\"Pixel Webcam\"";
pub const V4L2_PERSIST_CMD: &str =
    "printf \"v4l2loopback\\n\" | sudo tee /etc/modules-load.d/v4l2loopback.conf && printf 'options v4l2loopback exclusive_caps=1 card_label=\"Pixel Webcam\"\\n' | sudo tee /etc/modprobe.d/v4l2loopback.conf";

#[derive(Debug, Clone, Serialize)]
pub struct CameraStatus {
    pub active: bool,
    pub facing: String,
    pub width: u32,
    pub height: u32,
    pub target_fps: u32,
    pub fps_actual: f32,
    pub encoding: String,
    pub rotation: u32,
    pub mirror: bool,
    pub v4l2_device: Option<String>,
    pub v4l2_card_label: Option<String>,
    pub v4l2_ready: bool,
    pub v4l2_exclusive_caps: bool,
    pub v4l2_module_installed: bool,
    pub pipewire_camera_visible: bool,
    pub ffmpeg_available: bool,
    pub ffplay_available: bool,
    pub preview_running: bool,
    pub lan_port_reachable: bool,
    pub stream_state: String,
    pub last_error: Option<String>,
    pub setup_hint: Option<String>,
    pub persist_hint: Option<String>,
    pub frames_received: u64,
}

#[derive(Debug, Clone)]
struct FpsTracker {
    window_start: Option<Instant>,
    window_frames: u64,
    fps_actual: f32,
}

impl Default for FpsTracker {
    fn default() -> Self {
        Self {
            window_start: None,
            window_frames: 0,
            fps_actual: 0.0,
        }
    }
}

impl FpsTracker {
    fn reset(&mut self) {
        self.window_start = None;
        self.window_frames = 0;
        self.fps_actual = 0.0;
    }

    fn record_frame(&mut self, now: Instant) -> f32 {
        let start = *self.window_start.get_or_insert(now);
        self.window_frames += 1;
        let elapsed = now.saturating_duration_since(start).as_secs_f32();
        if elapsed >= 0.5 {
            self.fps_actual = ((self.window_frames as f32 / elapsed) * 10.0).round() / 10.0;
            self.window_start = Some(now);
            self.window_frames = 0;
        }
        self.fps_actual
    }
}

/// Detects an existing Linux `v4l2loopback` virtual video device under `/sys/devices/virtual/video4linux`.
pub fn detect_v4l2loopback_device() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let root = Path::new("/sys/devices/virtual/video4linux");
        if let Ok(entries) = std::fs::read_dir(root) {
            let mut found: Vec<String> = entries
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|name| name.starts_with("video"))
                .collect();
            found.sort();
            for name in found {
                let dev = format!("/dev/{}", name);
                if Path::new(&dev).exists() {
                    return Some(dev);
                }
            }
        }
    }
    None
}

/// Reads `/sys/devices/virtual/video4linux/<videoX>/name` for the virtual camera label.
pub fn detect_v4l2_card_label(dev: &str) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let name = Path::new(dev).file_name()?.to_str()?;
        let sys_name = Path::new("/sys/devices/virtual/video4linux")
            .join(name)
            .join("name");
        let label = std::fs::read_to_string(sys_name).ok()?.trim().to_string();
        if label.is_empty() {
            None
        } else {
            Some(label)
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = dev;
        None
    }
}

/// Checks whether a camera label appears under PipeWire `wpctl status` `Video -> Sources`.
pub fn parse_wpctl_video_source_visible(wpctl_stdout: &str, label: &str) -> bool {
    let needle = label.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return false;
    }
    let mut in_video = false;
    let mut in_sources = false;
    for line in wpctl_stdout.lines() {
        let trimmed = line.trim();
        if trimmed == "Video" {
            in_video = true;
            in_sources = false;
            continue;
        }
        if trimmed == "Settings" || trimmed == "Audio" {
            in_video = false;
            in_sources = false;
            continue;
        }
        if in_video {
            if trimmed.contains("Sources:") {
                in_sources = true;
                continue;
            }
            if trimmed.contains("Sinks:") || trimmed.contains("Filters:") || trimmed.contains("Streams:") {
                in_sources = false;
                continue;
            }
            if in_sources && trimmed.to_ascii_lowercase().contains(&needle) {
                return true;
            }
        }
    }
    false
}

pub fn check_pipewire_camera_visible(label: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        Command::new("wpctl")
            .arg("status")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| parse_wpctl_video_source_visible(&String::from_utf8_lossy(&o.stdout), label))
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = label;
        false
    }
}

pub fn has_persistent_v4l2_config() -> bool {
    #[cfg(target_os = "linux")]
    {
        let load_ok = Path::new("/etc/modules-load.d/v4l2loopback.conf").is_file();
        let mod_ok = std::fs::read_to_string("/etc/modprobe.d/v4l2loopback.conf")
            .map(|s| s.contains("exclusive_caps=1"))
            .unwrap_or(false);
        load_ok && mod_ok
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Parses `/sys/module/v4l2loopback/parameters/exclusive_caps` content (e.g. `"1"`, `"Y"`, `"1,0"`).
pub fn parse_exclusive_caps_param(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let first = trimmed.split(',').next().unwrap_or("").trim();
    matches!(first.to_ascii_lowercase().as_str(), "1" | "y" | "yes" | "true")
}

pub fn check_v4l2_exclusive_caps() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/sys/module/v4l2loopback/parameters/exclusive_caps")
            .map(|s| parse_exclusive_caps_param(&s))
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub fn is_ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn is_ffplay_available() -> bool {
    Command::new("ffplay")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn check_lan_port_reachable(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(120)).is_ok()
}

pub fn is_v4l2loopback_module_installed() -> bool {
    #[cfg(target_os = "linux")]
    {
        Command::new("modinfo")
            .arg("v4l2loopback")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub fn build_setup_hint(
    v4l2_ready: bool,
    v4l2_exclusive_caps: bool,
    v4l2_installed: bool,
    ffmpeg_ok: bool,
) -> Option<String> {
    if !ffmpeg_ok {
        Some("Install ffmpeg: sudo pacman -S ffmpeg".to_string())
    } else if !v4l2_ready && !v4l2_installed {
        Some(format!(
            "sudo pacman -S v4l2loopback-dkms && {}",
            V4L2_RELOAD_CMD
        ))
    } else if !v4l2_ready || !v4l2_exclusive_caps {
        Some(V4L2_RELOAD_CMD.to_string())
    } else {
        None
    }
}

/// Builds explicit WebRTC-safe low-latency `ffmpeg` args outputting CFR `yuv420p`
/// at the target resolution/fps into `v4l2loopback` for Mozilla Firefox / Google Meet.
pub fn build_ffmpeg_v4l2_args(
    width: u32,
    height: u32,
    fps: u32,
    rotation: u32,
    mirror: bool,
    v4l2_dev: &str,
) -> Vec<String> {
    let mut vf_parts: Vec<String> = Vec::new();
    match rotation {
        90 => vf_parts.push("transpose=1".to_string()),
        180 => {
            vf_parts.push("transpose=1".to_string());
            vf_parts.push("transpose=1".to_string());
        }
        270 => vf_parts.push("transpose=2".to_string()),
        _ => {}
    }
    if mirror {
        vf_parts.push("hflip".to_string());
    }
    vf_parts.push(format!(
        "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,format=yuv420p",
        w = width,
        h = height
    ));
    let vf_arg = vf_parts.join(",");
    let fps_arg = fps.to_string();
    let size_arg = format!("{}x{}", width, height);

    vec![
        "-hide_banner",
        "-loglevel",
        "warning",
        "-fflags",
        "nobuffer",
        "-flags",
        "low_delay",
        "-threads",
        "2",
        "-use_wallclock_as_timestamps",
        "1",
        "-f",
        "mjpeg",
        "-i",
        "pipe:0",
        "-vf",
        &vf_arg,
        "-fps_mode",
        "cfr",
        "-f",
        "v4l2",
        "-pix_fmt",
        "yuv420p",
        "-s",
        &size_arg,
        "-r",
        &fps_arg,
        v4l2_dev,
    ]
    .into_iter()
    .map(|s| s.to_string())
    .collect()
}

/// Receives AEAD-decrypted MJPEG frames from Continuity Camera (Phone) and feeds them
/// into a Linux `v4l2loopback` virtual webcam via lightweight `ffmpeg`, while keeping
/// the latest frame for inline preview and tracking live FPS + diagnostics.
pub struct CameraBridgeManager {
    active: AtomicBool,
    waiting_for_phone: AtomicBool,
    stream_gen: AtomicU64,
    ws_port: AtomicU32,
    facing: Mutex<String>,
    width: AtomicU32,
    height: AtomicU32,
    target_fps: AtomicU32,
    rotation: AtomicU32,
    mirror: AtomicBool,
    v4l2_device: Mutex<Option<String>>,
    frames_received: AtomicU64,
    fps_tracker: Mutex<FpsTracker>,
    last_error: Arc<Mutex<Option<String>>>,
    ffmpeg_stdin: Mutex<Option<ChildStdin>>,
    ffmpeg_child: Mutex<Option<Child>>,
    preview_child: Mutex<Option<Child>>,
    latest_jpeg: Mutex<Option<Vec<u8>>>,
}

impl Default for CameraBridgeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl CameraBridgeManager {
    pub fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            waiting_for_phone: AtomicBool::new(false),
            stream_gen: AtomicU64::new(0),
            ws_port: AtomicU32::new(DEFAULT_WS_PORT as u32),
            facing: Mutex::new("back".to_string()),
            width: AtomicU32::new(1280),
            height: AtomicU32::new(720),
            target_fps: AtomicU32::new(30),
            rotation: AtomicU32::new(90),
            mirror: AtomicBool::new(false),
            v4l2_device: Mutex::new(detect_v4l2loopback_device()),
            frames_received: AtomicU64::new(0),
            fps_tracker: Mutex::new(FpsTracker::default()),
            last_error: Arc::new(Mutex::new(None)),
            ffmpeg_stdin: Mutex::new(None),
            ffmpeg_child: Mutex::new(None),
            preview_child: Mutex::new(None),
            latest_jpeg: Mutex::new(None),
        }
    }

    pub fn set_facing(&self, facing: String) {
        if let Ok(mut g) = self.facing.lock() {
            *g = if facing == "front" {
                "front".to_string()
            } else {
                "back".to_string()
            };
        }
    }

    pub fn set_profile(&self, width: u32, height: u32, fps: u32) {
        self.width.store(width.clamp(640, 1920), Ordering::SeqCst);
        self.height.store(height.clamp(480, 1080), Ordering::SeqCst);
        self.target_fps.store(fps.clamp(10, 30), Ordering::SeqCst);
    }

    pub fn mark_waiting_for_phone(&self) {
        self.waiting_for_phone.store(true, Ordering::SeqCst);
        self.frames_received.store(0, Ordering::SeqCst);
        if let Ok(mut tracker) = self.fps_tracker.lock() {
            tracker.reset();
        }
        self.set_last_error(None);
    }

    pub fn set_last_error(&self, err: Option<String>) {
        if let Ok(mut g) = self.last_error.lock() {
            *g = err;
        }
    }

    pub fn current_facing(&self) -> String {
        self.facing
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "back".to_string())
    }

    fn is_preview_running(&self) -> bool {
        if let Ok(mut g) = self.preview_child.lock() {
            if let Some(ref mut child) = *g {
                match child.try_wait() {
                    Ok(None) => return true,
                    _ => {
                        *g = None;
                    }
                }
            }
        }
        false
    }

    fn compute_stream_state(
        &self,
        active: bool,
        waiting: bool,
        frames: u64,
        last_error: &Option<String>,
    ) -> String {
        if last_error.is_some() {
            "error".to_string()
        } else if active && frames > 0 {
            "receiving".to_string()
        } else if active || waiting {
            "waiting_for_phone".to_string()
        } else {
            "off".to_string()
        }
    }

    pub fn status(&self) -> CameraStatus {
        let dev = detect_v4l2loopback_device()
            .or_else(|| self.v4l2_device.lock().ok().and_then(|g| g.clone()));
        if let Ok(mut g) = self.v4l2_device.lock() {
            *g = dev.clone();
        }
        let v4l2_card_label = dev.as_deref().and_then(detect_v4l2_card_label);
        let v4l2_ready = dev.is_some();
        let v4l2_exclusive_caps = v4l2_ready && check_v4l2_exclusive_caps();
        let v4l2_module_installed = is_v4l2loopback_module_installed();
        let pipewire_camera_visible = v4l2_card_label
            .as_deref()
            .map(check_pipewire_camera_visible)
            .unwrap_or(false);
        let ffmpeg_available = is_ffmpeg_available();
        let ffplay_available = is_ffplay_available();
        let preview_running = self.is_preview_running();
        let lan_port_reachable =
            check_lan_port_reachable(self.ws_port.load(Ordering::SeqCst) as u16);
        let setup_hint = build_setup_hint(
            v4l2_ready,
            v4l2_exclusive_caps,
            v4l2_module_installed,
            ffmpeg_available,
        );
        let persist_hint = if !has_persistent_v4l2_config() && cfg!(target_os = "linux") {
            Some(V4L2_PERSIST_CMD.to_string())
        } else {
            None
        };
        let active = self.active.load(Ordering::SeqCst);
        let waiting = self.waiting_for_phone.load(Ordering::SeqCst);
        let frames_received = self.frames_received.load(Ordering::SeqCst);
        let fps_actual = if active {
            self.fps_tracker.lock().map(|g| g.fps_actual).unwrap_or(0.0)
        } else {
            0.0
        };
        let last_error = self.last_error.lock().ok().and_then(|g| g.clone());
        let stream_state = self.compute_stream_state(active, waiting, frames_received, &last_error);

        CameraStatus {
            active,
            facing: self.current_facing(),
            width: self.width.load(Ordering::SeqCst),
            height: self.height.load(Ordering::SeqCst),
            target_fps: self.target_fps.load(Ordering::SeqCst),
            fps_actual,
            encoding: "mjpeg".to_string(),
            rotation: self.rotation.load(Ordering::SeqCst),
            mirror: self.mirror.load(Ordering::SeqCst),
            v4l2_device: dev,
            v4l2_card_label,
            v4l2_ready,
            v4l2_exclusive_caps,
            v4l2_module_installed,
            pipewire_camera_visible,
            ffmpeg_available,
            ffplay_available,
            preview_running,
            lan_port_reachable,
            stream_state,
            last_error,
            setup_hint,
            persist_hint,
            frames_received,
        }
    }

    pub fn begin_incoming_stream(
        &self,
        width: u32,
        height: u32,
        fps: u32,
        rotation: u32,
        mirror: bool,
    ) -> u64 {
        self.end_incoming_stream();
        let gen_id = self.stream_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let rot = match rotation {
            90 | 180 | 270 => rotation,
            _ => 0,
        };
        let clamped_w = width.clamp(640, 1920);
        let clamped_h = height.clamp(480, 1080);
        let clamped_fps = fps.clamp(10, 30);
        self.width.store(clamped_w, Ordering::SeqCst);
        self.height.store(clamped_h, Ordering::SeqCst);
        self.target_fps.store(clamped_fps, Ordering::SeqCst);
        self.rotation.store(rot, Ordering::SeqCst);
        self.mirror.store(mirror, Ordering::SeqCst);
        self.frames_received.store(0, Ordering::SeqCst);
        if let Ok(mut tracker) = self.fps_tracker.lock() {
            tracker.reset();
        }
        self.set_last_error(None);
        self.waiting_for_phone.store(false, Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);

        let dev = detect_v4l2loopback_device();
        if let Ok(mut g) = self.v4l2_device.lock() {
            *g = dev.clone();
        }

        #[cfg(target_os = "linux")]
        if let Some(v4l2_dev) = dev {
            let exclusive_ok = check_v4l2_exclusive_caps();
            if !exclusive_ok {
                eprintln!(
                    "[Ecosystem][Camera] v4l2loopback at {} missing exclusive_caps=1 (required by Firefox/WebRTC)",
                    v4l2_dev
                );
            }
            let args =
                build_ffmpeg_v4l2_args(clamped_w, clamped_h, clamped_fps, rot, mirror, &v4l2_dev);
            match Command::new("ffmpeg")
                .args(&args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
            {
                Ok(mut child) => {
                    let stdin = child.stdin.take();
                    if let Some(stderr) = child.stderr.take() {
                        let err_slot = Arc::clone(&self.last_error);
                        let _ = std::thread::Builder::new()
                            .name("eco-cam-ffmpeg-err".to_string())
                            .spawn(move || {
                                let reader = BufReader::new(stderr);
                                for line in reader.lines().map_while(Result::ok) {
                                    let trimmed = line.trim();
                                    if trimmed.is_empty() {
                                        continue;
                                    }
                                    eprintln!("[Ecosystem][Camera][ffmpeg] {}", trimmed);
                                    let lower = trimmed.to_ascii_lowercase();
                                    if lower.contains("error")
                                        || lower.contains("failed")
                                        || lower.contains("invalid")
                                        || lower.contains("busy")
                                        || lower.contains("permission denied")
                                        || lower.contains("no such file")
                                    {
                                        if let Ok(mut g) = err_slot.lock() {
                                            *g = Some(trimmed.to_string());
                                        }
                                    }
                                }
                            });
                    }
                    if let Ok(mut g) = self.ffmpeg_stdin.lock() {
                        *g = stdin;
                    }
                    if let Ok(mut g) = self.ffmpeg_child.lock() {
                        *g = Some(child);
                    }
                    println!(
                        "[Ecosystem][Camera] Streaming CFR Continuity Camera into {} ({}x{}@{}fps, rot={}°, mirror={}, exclusive_caps={})",
                        v4l2_dev, clamped_w, clamped_h, clamped_fps, rot, mirror, exclusive_ok
                    );
                }
                Err(err) => {
                    let msg = format!("Failed to spawn ffmpeg v4l2 bridge: {}", err);
                    eprintln!("[Ecosystem][Camera] {}", msg);
                    self.set_last_error(Some(msg));
                }
            }
        } else {
            println!(
                "[Ecosystem][Camera] Preview mode active ({}x{}@{}fps, rot={}°, mirror={}; load v4l2loopback with exclusive_caps=1)",
                clamped_w, clamped_h, clamped_fps, rot, mirror
            );
        }
        gen_id
    }

    pub fn end_incoming_stream_if_gen(&self, gen: u64) {
        if self.stream_gen.load(Ordering::SeqCst) == gen {
            self.end_incoming_stream();
        }
    }

    pub fn push_jpeg_frame(&self, jpeg: &[u8]) {
        // Basic JPEG SOI check (0xFF 0xD8)
        if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
            return;
        }
        self.waiting_for_phone.store(false, Ordering::SeqCst);
        self.frames_received.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut tracker) = self.fps_tracker.lock() {
            tracker.record_frame(Instant::now());
        }
        if let Ok(mut g) = self.latest_jpeg.lock() {
            *g = Some(jpeg.to_vec());
        }
        if let Ok(mut g) = self.ffmpeg_stdin.lock() {
            if let Some(ref mut stdin) = *g {
                if let Err(err) = stdin.write_all(jpeg) {
                    let msg = format!("ffmpeg pipe closed: {}", err);
                    eprintln!("[Ecosystem][Camera] {}", msg);
                    self.set_last_error(Some(msg));
                    *g = None;
                }
            }
        }
    }

    fn reap_child(slot: &Mutex<Option<Child>>) {
        if let Ok(mut g) = slot.lock() {
            if let Some(mut child) = g.take() {
                let mut exited = false;
                for _ in 0..6 {
                    if let Ok(Some(_)) = child.try_wait() {
                        exited = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                if !exited {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
    }

    pub fn launch_test_preview(&self) -> Result<String, String> {
        let dev = detect_v4l2loopback_device()
            .ok_or_else(|| format!("No v4l2loopback device found. Run: {}", V4L2_RELOAD_CMD))?;
        if !is_ffplay_available() {
            return Err("ffplay not found. Install ffmpeg: sudo pacman -S ffmpeg".to_string());
        }
        Self::reap_child(&self.preview_child);
        let child = Command::new("ffplay")
            .args([
                "-window_title",
                "Pixel Webcam Test",
                "-fflags",
                "nobuffer",
                "-flags",
                "low_delay",
                &dev,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to launch ffplay: {}", e))?;
        if let Ok(mut g) = self.preview_child.lock() {
            *g = Some(child);
        }
        Ok(format!(
            "Opened ffplay preview for {} — close preview before joining Google Meet",
            dev
        ))
    }

    pub fn close_test_preview(&self) {
        Self::reap_child(&self.preview_child);
    }

    pub fn end_incoming_stream(&self) {
        self.active.store(false, Ordering::SeqCst);
        self.waiting_for_phone.store(false, Ordering::SeqCst);
        if let Ok(mut tracker) = self.fps_tracker.lock() {
            tracker.reset();
        }
        // Drop stdin first so ffmpeg flushes and exits cleanly on EOF.
        if let Ok(mut g) = self.ffmpeg_stdin.lock() {
            g.take();
        }
        Self::reap_child(&self.ffmpeg_child);
        Self::reap_child(&self.preview_child);
    }

    pub fn latest_preview_data_url(&self) -> Option<String> {
        let bytes = self.latest_jpeg.lock().ok()?.clone()?;
        Some(format!("data:image/jpeg;base64,{}", BASE64.encode(bytes)))
    }
}

impl Drop for CameraBridgeManager {
    fn drop(&mut self) {
        self.end_incoming_stream();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_jpeg_and_caches_valid_jpeg_preview() {
        let mgr = CameraBridgeManager::new();
        mgr.push_jpeg_frame(b"not a jpeg");
        assert_eq!(mgr.status().frames_received, 0);
        assert!(mgr.latest_preview_data_url().is_none());

        mgr.push_jpeg_frame(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]);
        assert_eq!(mgr.status().frames_received, 1);
        let url = mgr.latest_preview_data_url().expect("preview url");
        assert!(url.starts_with("data:image/jpeg;base64,"));
    }

    #[test]
    fn fps_tracker_and_profile_updates_work() {
        let mut tracker = FpsTracker::default();
        let t0 = Instant::now();
        for i in 0..15 {
            tracker.record_frame(t0 + Duration::from_millis(i * 33));
        }
        let fps = tracker.record_frame(t0 + Duration::from_millis(500));
        assert!(fps >= 28.0 && fps <= 34.0, "unexpected fps={}", fps);
        tracker.reset();
        assert_eq!(tracker.fps_actual, 0.0);

        let mgr = CameraBridgeManager::new();
        mgr.set_profile(1920, 1080, 30);
        let st = mgr.status();
        assert_eq!(st.width, 1920);
        assert_eq!(st.height, 1080);
        assert_eq!(st.target_fps, 30);
    }

    #[test]
    fn parse_exclusive_caps_handles_common_kernel_formats() {
        assert!(parse_exclusive_caps_param("1\n"));
        assert!(parse_exclusive_caps_param("Y"));
        assert!(parse_exclusive_caps_param("1,0"));
        assert!(parse_exclusive_caps_param("true"));
        assert!(!parse_exclusive_caps_param("0\n"));
        assert!(!parse_exclusive_caps_param("N"));
        assert!(!parse_exclusive_caps_param(""));
    }

    #[test]
    fn parse_wpctl_video_source_visibility() {
        let sample = r#"
Audio
 ├─ Sources:
 │  *   54. Built-in Audio Analog Stereo
Video
 ├─ Devices:
 │      48. HP HD Webcam                        [v4l2]
 ├─ Sinks:
 ├─ Sources:
 │  *   64. HP HD Webcam (V4L2)
 │      71. Pixel Webcam (V4L2)
 ├─ Filters:
Settings
"#;
        assert!(parse_wpctl_video_source_visible(sample, "Pixel Webcam"));
        assert!(parse_wpctl_video_source_visible(sample, "pixel webcam"));
        assert!(!parse_wpctl_video_source_visible(sample, "Missing Camera"));
    }

    #[test]
    fn setup_hint_covers_all_states_with_firefox_reload_cmd() {
        assert!(build_setup_hint(false, false, false, false)
            .unwrap()
            .contains("pacman -S ffmpeg"));
        assert!(build_setup_hint(false, false, false, true)
            .unwrap()
            .contains("v4l2loopback-dkms"));
        assert_eq!(
            build_setup_hint(false, false, true, true).as_deref(),
            Some(V4L2_RELOAD_CMD)
        );
        assert_eq!(
            build_setup_hint(true, false, true, true).as_deref(),
            Some(V4L2_RELOAD_CMD)
        );
        assert!(build_setup_hint(true, true, true, true).is_none());
    }

    #[test]
    fn ffmpeg_args_enforce_firefox_v4l2_cfr_yuv420p_and_size() {
        let args = build_ffmpeg_v4l2_args(1280, 720, 30, 270, true, "/dev/video10");
        assert!(args.windows(2).any(|w| w == ["-use_wallclock_as_timestamps", "1"]));
        assert!(args.windows(2).any(|w| w == ["-fps_mode", "cfr"]));
        assert!(args.windows(2).any(|w| w == ["-f", "v4l2"]));
        assert!(args.windows(2).any(|w| w == ["-pix_fmt", "yuv420p"]));
        assert!(args.windows(2).any(|w| w == ["-s", "1280x720"]));
        assert!(args.windows(2).any(|w| w == ["-r", "30"]));
        assert_eq!(args.last().map(String::as_str), Some("/dev/video10"));
        let vf_idx = args.iter().position(|a| a == "-vf").unwrap();
        let vf = &args[vf_idx + 1];
        assert!(vf.contains("transpose=2"));
        assert!(vf.contains("hflip"));
        assert!(vf.contains("scale=1280:720"));
        assert!(vf.contains("format=yuv420p"));
    }

    #[test]
    fn stream_state_transitions_waiting_receiving_error_off() {
        let mgr = CameraBridgeManager::new();
        assert_eq!(mgr.status().stream_state, "off");

        mgr.mark_waiting_for_phone();
        assert_eq!(mgr.status().stream_state, "waiting_for_phone");

        mgr.active.store(true, Ordering::SeqCst);
        mgr.push_jpeg_frame(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]);
        assert_eq!(mgr.status().stream_state, "receiving");

        mgr.set_last_error(Some("device busy".to_string()));
        assert_eq!(mgr.status().stream_state, "error");
        assert_eq!(mgr.status().last_error.as_deref(), Some("device busy"));

        mgr.end_incoming_stream();
        mgr.set_last_error(None);
        assert_eq!(mgr.status().stream_state, "off");
    }

    #[cfg(unix)]
    #[test]
    fn end_incoming_stream_reaps_child_cleanly() {
        let mgr = CameraBridgeManager::new();
        let mut child = Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn cat");
        let stdin = child.stdin.take();
        *mgr.ffmpeg_stdin.lock().unwrap() = stdin;
        *mgr.ffmpeg_child.lock().unwrap() = Some(child);
        mgr.active.store(true, Ordering::SeqCst);

        mgr.end_incoming_stream();
        assert!(!mgr.status().active);
        assert!(mgr.ffmpeg_stdin.lock().unwrap().is_none());
        assert!(mgr.ffmpeg_child.lock().unwrap().is_none());
    }
}
