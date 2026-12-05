use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::Serialize;
use std::io::Write;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct CameraStatus {
    pub active: bool,
    pub facing: String,
    pub rotation: u32,
    pub mirror: bool,
    pub v4l2_device: Option<String>,
    pub v4l2_ready: bool,
    pub frames_received: u64,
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

/// Receives AEAD-decrypted MJPEG frames from Continuity Camera (Phone) and feeds them
/// into a Linux `v4l2loopback` virtual webcam via `ffmpeg`, while keeping the latest frame
/// for live preview in the PC Hub UI.
pub struct CameraBridgeManager {
    active: AtomicBool,
    stream_gen: AtomicU64,
    facing: Mutex<String>,
    rotation: std::sync::atomic::AtomicU32,
    mirror: AtomicBool,
    v4l2_device: Mutex<Option<String>>,
    frames_received: AtomicU64,
    ffmpeg_stdin: Mutex<Option<ChildStdin>>,
    ffmpeg_child: Mutex<Option<Child>>,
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
            stream_gen: AtomicU64::new(0),
            facing: Mutex::new("back".to_string()),
            rotation: std::sync::atomic::AtomicU32::new(90),
            mirror: AtomicBool::new(false),
            v4l2_device: Mutex::new(detect_v4l2loopback_device()),
            frames_received: AtomicU64::new(0),
            ffmpeg_stdin: Mutex::new(None),
            ffmpeg_child: Mutex::new(None),
            latest_jpeg: Mutex::new(None),
        }
    }

    pub fn set_facing(&self, facing: String) {
        if let Ok(mut g) = self.facing.lock() {
            *g = facing;
        }
    }

    pub fn current_facing(&self) -> String {
        self.facing
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "back".to_string())
    }

    pub fn status(&self) -> CameraStatus {
        let dev = detect_v4l2loopback_device().or_else(|| {
            self.v4l2_device.lock().ok().and_then(|g| g.clone())
        });
        if let Ok(mut g) = self.v4l2_device.lock() {
            *g = dev.clone();
        }
        CameraStatus {
            active: self.active.load(Ordering::SeqCst),
            facing: self.current_facing(),
            rotation: self.rotation.load(Ordering::SeqCst),
            mirror: self.mirror.load(Ordering::SeqCst),
            v4l2_ready: dev.is_some(),
            v4l2_device: dev,
            frames_received: self.frames_received.load(Ordering::SeqCst),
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
        self.rotation.store(rot, Ordering::SeqCst);
        self.mirror.store(mirror, Ordering::SeqCst);
        self.frames_received.store(0, Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);

        let dev = detect_v4l2loopback_device();
        if let Ok(mut g) = self.v4l2_device.lock() {
            *g = dev.clone();
        }

        #[cfg(target_os = "linux")]
        if let Some(v4l2_dev) = dev {
            let mut vf_parts: Vec<&str> = Vec::new();
            match rot {
                90 => vf_parts.push("transpose=1"),
                180 => {
                    vf_parts.push("transpose=1");
                    vf_parts.push("transpose=1");
                }
                270 => vf_parts.push("transpose=2"),
                _ => {}
            }
            if mirror {
                vf_parts.push("hflip");
            }
            vf_parts.push("format=yuv420p");
            let vf_arg = vf_parts.join(",");
            let fps_arg = fps.clamp(5, 60).to_string();
            let _ = (width, height);
            match Command::new("ffmpeg")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "mjpeg",
                    "-r",
                    &fps_arg,
                    "-i",
                    "pipe:0",
                    "-vf",
                    &vf_arg,
                    "-f",
                    "v4l2",
                    &v4l2_dev,
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    let stdin = child.stdin.take();
                    if let Ok(mut g) = self.ffmpeg_stdin.lock() {
                        *g = stdin;
                    }
                    if let Ok(mut g) = self.ffmpeg_child.lock() {
                        *g = Some(child);
                    }
                    println!(
                        "[Ecosystem][Camera] Streaming upright Continuity Camera into {} (rot={}°, mirror={}, {}fps)",
                        v4l2_dev, rot, mirror, fps_arg
                    );
                }
                Err(err) => {
                    eprintln!("[Ecosystem][Camera] Failed to spawn ffmpeg v4l2 bridge: {}", err);
                }
            }
        } else {
            println!(
                "[Ecosystem][Camera] Preview mode active (rot={}°, mirror={}; load v4l2loopback for /dev/video10)",
                rot, mirror
            );
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (width, height, fps);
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
        self.frames_received.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut g) = self.latest_jpeg.lock() {
            *g = Some(jpeg.to_vec());
        }
        if let Ok(mut g) = self.ffmpeg_stdin.lock() {
            if let Some(ref mut stdin) = *g {
                if stdin.write_all(jpeg).is_err() {
                    *g = None;
                }
            }
        }
    }

    pub fn end_incoming_stream(&self) {
        self.active.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.ffmpeg_stdin.lock() {
            g.take();
        }
        if let Ok(mut g) = self.ffmpeg_child.lock() {
            if let Some(mut child) = g.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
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
}
