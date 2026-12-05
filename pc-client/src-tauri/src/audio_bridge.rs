use serde::Serialize;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
pub const AUDIO_CHANNELS: u16 = 2;
/// 20 ms of 48 kHz 16-bit stereo PCM = 960 frames * 4 bytes = 3,840 bytes.
pub const AUDIO_FRAME_BYTES: usize = 3840;
pub const ECOSYSTEM_SINK_NAME: &str = "ecosystem_audio";

#[derive(Debug, Clone, Serialize)]
pub struct AudioSinkStatus {
    pub active: bool,
    pub sink_name: String,
    pub target: Option<String>,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Manages a virtual PipeWire/PulseAudio sink (`ecosystem_audio`) and broadcasts
/// 20 ms PCM s16le chunks over an in-process channel for encrypted AEAD streaming to Phone/TV.
pub struct AudioSinkManager {
    active: Arc<AtomicBool>,
    target: Mutex<Option<String>>,
    module_id: Mutex<Option<String>>,
    child: Mutex<Option<Child>>,
    pcm_tx: broadcast::Sender<Vec<u8>>,
}

impl Default for AudioSinkManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioSinkManager {
    pub fn new() -> Self {
        let (pcm_tx, _) = broadcast::channel(64);
        Self {
            active: Arc::new(AtomicBool::new(false)),
            target: Mutex::new(None),
            module_id: Mutex::new(None),
            child: Mutex::new(None),
            pcm_tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Vec<u8>> {
        self.pcm_tx.subscribe()
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn status(&self) -> AudioSinkStatus {
        AudioSinkStatus {
            active: self.is_active(),
            sink_name: ECOSYSTEM_SINK_NAME.to_string(),
            target: self.target.lock().ok().and_then(|g| g.clone()),
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: AUDIO_CHANNELS,
        }
    }

    pub fn start(&self, target: Option<String>) -> Result<AudioSinkStatus, String> {
        self.stop();

        #[cfg(target_os = "linux")]
        {
            let load_out = Command::new("pactl")
                .args([
                    "load-module",
                    "module-null-sink",
                    &format!("sink_name={}", ECOSYSTEM_SINK_NAME),
                    "sink_properties=device.description=Ecosystem_Audio",
                ])
                .output()
                .map_err(|e| format!("Failed to invoke pactl: {}", e))?;

            if !load_out.status.success() {
                let stderr = String::from_utf8_lossy(&load_out.stderr);
                return Err(format!("Failed to create PipeWire audio sink: {}", stderr.trim()));
            }
            let mod_id = String::from_utf8_lossy(&load_out.stdout).trim().to_string();
            if let Ok(mut g) = self.module_id.lock() {
                *g = Some(mod_id);
            }

            let monitor = format!("{}.monitor", ECOSYSTEM_SINK_NAME);
            let mut child = Command::new("parec")
                .args([
                    &format!("--device={}", monitor),
                    "--format=s16le",
                    &format!("--rate={}", AUDIO_SAMPLE_RATE),
                    &format!("--channels={}", AUDIO_CHANNELS),
                    "--latency-msec=20",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| {
                    self.stop();
                    format!("Failed to start parec capture: {}", e)
                })?;

            let mut stdout = child.stdout.take().ok_or("Missing parec stdout")?;
            if let Ok(mut g) = self.child.lock() {
                *g = Some(child);
            }
            if let Ok(mut g) = self.target.lock() {
                *g = target;
            }
            self.active.store(true, Ordering::SeqCst);

            let active_flag = Arc::clone(&self.active);
            let tx = self.pcm_tx.clone();
            std::thread::Builder::new()
                .name("ecosystem-audio-capture".to_string())
                .spawn(move || {
                    let mut buf = vec![0u8; AUDIO_FRAME_BYTES];
                    while active_flag.load(Ordering::SeqCst) {
                        match stdout.read_exact(&mut buf) {
                            Ok(()) => {
                                let _ = tx.send(buf.clone());
                            }
                            Err(_) => break,
                        }
                    }
                    active_flag.store(false, Ordering::SeqCst);
                })
                .map_err(|e| format!("Failed to spawn audio thread: {}", e))?;

            println!(
                "[Ecosystem][Audio] Virtual PipeWire sink '{}' active (48kHz stereo PCM)",
                ECOSYSTEM_SINK_NAME
            );
            Ok(self.status())
        }

        #[cfg(not(target_os = "linux"))]
        {
            let _ = target;
            Err("PipeWire virtual audio sink is only supported on Linux".to_string())
        }
    }

    pub fn stop(&self) {
        self.active.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.child.lock() {
            if let Some(mut c) = g.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        #[cfg(target_os = "linux")]
        if let Ok(mut g) = self.module_id.lock() {
            if let Some(id) = g.take() {
                let _ = Command::new("pactl").args(["unload-module", &id]).status();
            }
        }
        if let Ok(mut g) = self.target.lock() {
            *g = None;
        }
    }
}

impl Drop for AudioSinkManager {
    fn drop(&mut self) {
        self.stop();
    }
}
