use image::ImageFormat;
use serde::Serialize;
use std::io::Cursor;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

/// Maximum Sidecar JPEG frame size (512 KiB) so binary AEAD frames stay comfortably under 1 MiB.
const MAX_SIDECAR_JPEG_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct DisplayStreamStatus {
    pub active: bool,
    pub fps: u32,
    pub quality: u32,
}

/// Sidecar / Second Screen capture loop for KDE Plasma Wayland (`spectacle`) with automatic
/// downscaling and JPEG compression, feeding encrypted `screen_out` AEAD streams to Phone/Tablet.
pub struct ScreenStreamManager {
    active: Arc<AtomicBool>,
    fps: Arc<AtomicU32>,
    quality: Arc<AtomicU32>,
    frame_tx: broadcast::Sender<Vec<u8>>,
}

impl Default for ScreenStreamManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenStreamManager {
    pub fn new() -> Self {
        let (frame_tx, _) = broadcast::channel(4);
        Self {
            active: Arc::new(AtomicBool::new(false)),
            fps: Arc::new(AtomicU32::new(8)),
            quality: Arc::new(AtomicU32::new(72)),
            frame_tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Vec<u8>> {
        self.frame_tx.subscribe()
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn status(&self) -> DisplayStreamStatus {
        DisplayStreamStatus {
            active: self.is_active(),
            fps: self.fps.load(Ordering::SeqCst),
            quality: self.quality.load(Ordering::SeqCst),
        }
    }

    pub fn start(&self, fps: u32, quality: u32) -> DisplayStreamStatus {
        let clamped_fps = fps.clamp(1, 30);
        let clamped_q = quality.clamp(30, 95);
        self.fps.store(clamped_fps, Ordering::SeqCst);
        self.quality.store(clamped_q, Ordering::SeqCst);

        if self.active.swap(true, Ordering::SeqCst) {
            return self.status();
        }

        let active = Arc::clone(&self.active);
        let fps_ref = Arc::clone(&self.fps);
        let tx = self.frame_tx.clone();

        std::thread::Builder::new()
            .name("ecosystem-sidecar-capture".to_string())
            .spawn(move || {
                let tmp_path = std::env::temp_dir()
                    .join(format!("ecosystem-sidecar-{}.jpg", std::process::id()));
                while active.load(Ordering::SeqCst) {
                    let started = std::time::Instant::now();
                    if let Some(jpeg) = capture_frame_jpeg(&tmp_path) {
                        let _ = tx.send(jpeg);
                    }
                    let target_ms = 1000 / fps_ref.load(Ordering::SeqCst).max(1) as u64;
                    let elapsed = started.elapsed();
                    if let Some(rem) = Duration::from_millis(target_ms).checked_sub(elapsed) {
                        std::thread::sleep(rem);
                    }
                }
                let _ = std::fs::remove_file(&tmp_path);
            })
            .ok();

        println!(
            "[Ecosystem][Sidecar] Display mirror stream started ({} fps)",
            clamped_fps
        );
        self.status()
    }

    pub fn stop(&self) {
        self.active.store(false, Ordering::SeqCst);
    }
}

fn capture_frame_jpeg(tmp_path: &std::path::Path) -> Option<Vec<u8>> {
    #[cfg(target_os = "linux")]
    {
        let status = Command::new("spectacle")
            .args([
                "-b",
                "-n",
                "-f",
                "-o",
                tmp_path.to_string_lossy().as_ref(),
            ])
            .status()
            .ok()?;
        if !status.success() {
            return None;
        }
        let raw = std::fs::read(tmp_path).ok()?;
        if raw.len() <= MAX_SIDECAR_JPEG_BYTES {
            return Some(raw);
        }
        // Downscale if screen capture exceeds 512 KiB
        let dyn_img = image::load_from_memory(&raw).ok()?;
        let thumb = dyn_img.thumbnail(1280, 720).to_rgb8();
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(thumb)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Jpeg)
            .ok()?;
        if out.len() <= MAX_SIDECAR_JPEG_BYTES {
            return Some(out);
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = tmp_path;
    }
    None
}
