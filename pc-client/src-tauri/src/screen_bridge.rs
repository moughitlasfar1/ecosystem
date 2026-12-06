use image::ImageFormat;
use serde::Serialize;
use std::io::{Cursor, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

/// Distinguishes an explicit user refusal of the XDG ScreenCast dialog from
/// an unavailable portal backend. A user refusal MUST NEVER fall back to
/// unprompted screen capture (`spectacle`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalError {
    Cancelled,
    Unavailable(String),
}

pub fn should_fallback_to_spectacle(err: &PortalError) -> bool {
    matches!(err, PortalError::Unavailable(_))
}
/// Maximum Sidecar JPEG frame size (512 KiB) so binary AEAD frames stay well under 1 MiB.
const MAX_SIDECAR_JPEG_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct DisplayStreamStatus {
    pub active: bool,
    pub fps: u32,
    pub quality: u32,
    pub backend: String,
    pub codec: String,
    pub hw_encoder: Option<String>,
}

/// Probes GStreamer for hardware-accelerated H.264 encoders (NVENC -> VA-API -> x264).
pub fn detect_h264_encoder() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        for enc in ["nvh264enc", "vaapih264enc", "vah264enc", "x264enc"] {
            if Command::new("gst-inspect-1.0")
                .arg(enc)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
            {
                return Some(enc.to_string());
            }
        }
    }
    None
}

/// High-FPS Sidecar / Second Screen capture manager for Linux KDE Wayland.
///
/// Primary path: XDG Desktop Portal ScreenCast (`ashpd`) -> PipeWire node -> GStreamer
/// `pipewiresrc ! videoconvert ! videoscale ! jpegenc ! fdsink` at 30-60 fps.
/// Fallback path: KDE `spectacle` snapshot loop if portal is cancelled or GStreamer unavailable.
pub struct ScreenStreamManager {
    active: Arc<AtomicBool>,
    fps: Arc<AtomicU32>,
    quality: Arc<AtomicU32>,
    backend: Arc<Mutex<String>>,
    codec: Arc<Mutex<String>>,
    hw_encoder: Option<String>,
    gst_child: Arc<Mutex<Option<Child>>>,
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
        let hw_encoder = detect_h264_encoder();
        Self {
            active: Arc::new(AtomicBool::new(false)),
            fps: Arc::new(AtomicU32::new(60)),
            quality: Arc::new(AtomicU32::new(76)),
            backend: Arc::new(Mutex::new("idle".to_string())),
            codec: Arc::new(Mutex::new("mjpeg".to_string())),
            hw_encoder,
            gst_child: Arc::new(Mutex::new(None)),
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
            backend: self
                .backend
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| "idle".to_string()),
            codec: self
                .codec
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| "mjpeg".to_string()),
            hw_encoder: self.hw_encoder.clone(),
        }
    }

    pub fn start(&self, fps: u32, quality: u32) -> DisplayStreamStatus {
        let clamped_fps = fps.clamp(1, 60);
        let clamped_q = quality.clamp(30, 95);
        self.fps.store(clamped_fps, Ordering::SeqCst);
        self.quality.store(clamped_q, Ordering::SeqCst);

        if self.active.swap(true, Ordering::SeqCst) {
            return self.status();
        }

        let active = Arc::clone(&self.active);
        let fps_ref = Arc::clone(&self.fps);
        let q_ref = Arc::clone(&self.quality);
        let backend_ref = Arc::clone(&self.backend);
        let gst_child_ref = Arc::clone(&self.gst_child);
        let tx = self.frame_tx.clone();

        std::thread::Builder::new()
            .name("ecosystem-sidecar-capture".to_string())
            .spawn(move || {
                #[cfg(target_os = "linux")]
                {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build();
                    if let Ok(rt) = rt {
                        match rt.block_on(open_screencast_pipewire_node()) {
                            Ok((_session, node_id)) => {
                                if let Ok(mut b) = backend_ref.lock() {
                                    *b = "pipewire-screencast".to_string();
                                }
                                let target_fps = fps_ref.load(Ordering::SeqCst).clamp(10, 60);
                                let q = q_ref.load(Ordering::SeqCst).clamp(40, 90);
                                println!(
                                    "[Ecosystem][Sidecar] PipeWire XDG ScreenCast active (node={}, {} fps)",
                                    node_id, target_fps
                                );
                                run_gstreamer_mjpeg_loop(
                                    node_id,
                                    target_fps,
                                    q,
                                    &active,
                                    &gst_child_ref,
                                    &tx,
                                );
                                if !active.load(Ordering::SeqCst) {
                                    if let Ok(mut b) = backend_ref.lock() {
                                        *b = "idle".to_string();
                                    }
                                    return;
                                }
                            }
                            Err(PortalError::Cancelled) => {
                                eprintln!(
                                    "[Ecosystem][Sidecar] User declined XDG ScreenCast dialog — aborting capture (no fallback)"
                                );
                                active.store(false, Ordering::SeqCst);
                                if let Ok(mut b) = backend_ref.lock() {
                                    *b = "declined".to_string();
                                }
                                return;
                            }
                            Err(ref err) if should_fallback_to_spectacle(err) => {
                                eprintln!(
                                    "[Ecosystem][Sidecar] XDG ScreenCast portal unavailable ({:?}); falling back to spectacle",
                                    err
                                );
                            }
                            Err(_) => {
                                active.store(false, Ordering::SeqCst);
                                return;
                            }
                        }
                    }
                }

                if let Ok(mut b) = backend_ref.lock() {
                    *b = "spectacle".to_string();
                }
                let tmp_path = std::env::temp_dir()
                    .join(format!("ecosystem-sidecar-{}.jpg", std::process::id()));
                while active.load(Ordering::SeqCst) {
                    let started = std::time::Instant::now();
                    if let Some(jpeg) = capture_spectacle_jpeg(&tmp_path) {
                        let _ = tx.send(jpeg);
                    }
                    let target_ms = 1000 / fps_ref.load(Ordering::SeqCst).clamp(1, 12) as u64;
                    let elapsed = started.elapsed();
                    if let Some(rem) = Duration::from_millis(target_ms).checked_sub(elapsed) {
                        std::thread::sleep(rem);
                    }
                }
                let _ = std::fs::remove_file(&tmp_path);
                if let Ok(mut b) = backend_ref.lock() {
                    *b = "idle".to_string();
                }
            })
            .ok();

        self.status()
    }

    pub fn stop(&self) {
        self.active.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.gst_child.lock() {
            if let Some(mut child) = g.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        if let Ok(mut b) = self.backend.lock() {
            *b = "idle".to_string();
        }
    }

    #[cfg(test)]
    pub fn set_active_for_test(&self, active: bool) {
        self.active.store(active, Ordering::SeqCst);
    }
}

#[cfg(target_os = "linux")]
fn classify_ashpd_error(err: ashpd::Error) -> PortalError {
    match err {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => PortalError::Cancelled,
        other => PortalError::Unavailable(other.to_string()),
    }
}

#[cfg(target_os = "linux")]
async fn open_screencast_pipewire_node() -> Result<
    (
        ashpd::desktop::Session<'static, ashpd::desktop::screencast::Screencast<'static>>,
        u32,
    ),
    PortalError,
> {
    use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
    use ashpd::desktop::PersistMode;

    let proxy = Screencast::new().await.map_err(classify_ashpd_error)?;
    let session = proxy.create_session().await.map_err(classify_ashpd_error)?;
    proxy
        .select_sources(
            &session,
            CursorMode::Embedded,
            SourceType::Monitor.into(),
            false,
            None,
            PersistMode::Application,
        )
        .await
        .map_err(classify_ashpd_error)?;
    let response = proxy
        .start(&session, None)
        .await
        .map_err(classify_ashpd_error)?
        .response()
        .map_err(classify_ashpd_error)?;
    let stream = response
        .streams()
        .first()
        .ok_or_else(|| PortalError::Unavailable("No screencast stream returned".to_string()))?;
    Ok((session, stream.pipe_wire_node_id()))
}

#[cfg(target_os = "linux")]
fn run_gstreamer_mjpeg_loop(
    node_id: u32,
    fps: u32,
    quality: u32,
    active: &AtomicBool,
    gst_child: &Mutex<Option<Child>>,
    tx: &broadcast::Sender<Vec<u8>>,
) {
    let caps = format!(
        "video/x-raw,width=1280,height=720,framerate={}/1",
        fps.clamp(5, 60)
    );
    let mut child = match Command::new("gst-launch-1.0")
        .args([
            "-q",
            "pipewiresrc",
            &format!("path={}", node_id),
            "do-timestamp=true",
            "!",
            "videorate",
            "!",
            "videoconvert",
            "!",
            "videoscale",
            "!",
            &caps,
            "!",
            "jpegenc",
            &format!("quality={}", quality),
            "!",
            "fdsink",
            "fd=1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[Ecosystem][Sidecar] Failed to spawn gst-launch-1.0: {}", e);
            return;
        }
    };

    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        return;
    };
    if let Ok(mut g) = gst_child.lock() {
        *g = Some(child);
    }

    let mut read_buf = [0u8; 32 * 1024];
    let mut acc = Vec::with_capacity(256 * 1024);

    while active.load(Ordering::SeqCst) {
        let n = match stdout.read(&mut read_buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        acc.extend_from_slice(&read_buf[..n]);
        for frame in extract_jpeg_frames(&mut acc) {
            if frame.len() <= MAX_SIDECAR_JPEG_BYTES {
                let _ = tx.send(frame);
            }
        }
        if acc.len() > 2 * 1024 * 1024 {
            acc.clear();
        }
    }

    if let Ok(mut g) = gst_child.lock() {
        if let Some(mut c) = g.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Extracts complete JPEG frames delimited by SOI (`FF D8`) and EOI (`FF D9`) from a byte accumulator.
pub fn extract_jpeg_frames(acc: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    loop {
        let Some(soi) = acc.windows(2).position(|w| w == [0xFF, 0xD8]) else {
            acc.clear();
            break;
        };
        if soi > 0 {
            acc.drain(..soi);
        }
        let Some(eoi_rel) = acc[2..].windows(2).position(|w| w == [0xFF, 0xD9]) else {
            break;
        };
        let end = 2 + eoi_rel + 2;
        frames.push(acc[..end].to_vec());
        acc.drain(..end);
    }
    frames
}

fn capture_spectacle_jpeg(tmp_path: &std::path::Path) -> Option<Vec<u8>> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_multiple_jpegs_from_stream_buffer() {
        let mut acc = vec![0x00, 0x11, 0xFF, 0xD8, 0xAA, 0xBB, 0xFF, 0xD9, 0xFF, 0xD8, 0xCC];
        let frames = extract_jpeg_frames(&mut acc);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0], vec![0xFF, 0xD8, 0xAA, 0xBB, 0xFF, 0xD9]);
        assert_eq!(acc, vec![0xFF, 0xD8, 0xCC]);

        acc.extend_from_slice(&[0xDD, 0xFF, 0xD9]);
        let frames2 = extract_jpeg_frames(&mut acc);
        assert_eq!(frames2.len(), 1);
        assert_eq!(frames2[0], vec![0xFF, 0xD8, 0xCC, 0xDD, 0xFF, 0xD9]);
        assert!(acc.is_empty());
    }

    #[test]
    fn portal_cancel_never_falls_back_to_spectacle() {
        assert!(!should_fallback_to_spectacle(&PortalError::Cancelled));
        assert!(should_fallback_to_spectacle(&PortalError::Unavailable(
            "portal dbus service missing".to_string()
        )));
    }
}
