use serde::Serialize;
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

pub const MIC_SAMPLE_RATE: u32 = 48_000;
pub const MIC_CHANNELS: u16 = 1;
pub const ECOSYSTEM_MIC_SINK: &str = "ecosystem_mic_sink";
pub const ECOSYSTEM_MIC_SOURCE: &str = "ecosystem_mic";

#[derive(Debug, Clone, Serialize)]
pub struct MicStatus {
    pub active: bool,
    pub source_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub chunks_received: u64,
}

/// Manages a PipeWire virtual microphone (`Ecosystem_Mic`) fed by encrypted PCM frames
/// from the paired Android Phone (`stream_open { stream_kind: "mic_in" }`).
pub struct MicBridgeManager {
    active: AtomicBool,
    stream_gen: AtomicU64,
    chunks_received: AtomicU64,
    sink_module_id: Mutex<Option<String>>,
    source_module_id: Mutex<Option<String>>,
    pacat_stdin: Mutex<Option<ChildStdin>>,
    pacat_child: Mutex<Option<Child>>,
}

impl Default for MicBridgeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl MicBridgeManager {
    pub fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            stream_gen: AtomicU64::new(0),
            chunks_received: AtomicU64::new(0),
            sink_module_id: Mutex::new(None),
            source_module_id: Mutex::new(None),
            pacat_stdin: Mutex::new(None),
            pacat_child: Mutex::new(None),
        }
    }

    pub fn status(&self) -> MicStatus {
        MicStatus {
            active: self.active.load(Ordering::SeqCst),
            source_name: ECOSYSTEM_MIC_SOURCE.to_string(),
            sample_rate: MIC_SAMPLE_RATE,
            channels: MIC_CHANNELS,
            chunks_received: self.chunks_received.load(Ordering::SeqCst),
        }
    }

    pub fn begin_incoming_stream(&self, sample_rate: u32, channels: u16) -> u64 {
        self.end_incoming_stream();
        let gen_id = self.stream_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.chunks_received.store(0, Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);

        #[cfg(target_os = "linux")]
        {
            let rate = sample_rate.clamp(8000, 96000);
            let chs = channels.clamp(1, 2);

            if let Ok(out) = Command::new("pactl")
                .args([
                    "load-module",
                    "module-null-sink",
                    &format!("sink_name={}", ECOSYSTEM_MIC_SINK),
                    "sink_properties=device.description=Ecosystem_Mic_Bus",
                ])
                .output()
            {
                if out.status.success() {
                    let sink_mod = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if let Ok(mut g) = self.sink_module_id.lock() {
                        *g = Some(sink_mod);
                    }
                }
            }

            if let Ok(out) = Command::new("pactl")
                .args([
                    "load-module",
                    "module-remap-source",
                    &format!("master={}.monitor", ECOSYSTEM_MIC_SINK),
                    &format!("source_name={}", ECOSYSTEM_MIC_SOURCE),
                    "source_properties=device.description=Ecosystem_Mic",
                ])
                .output()
            {
                if out.status.success() {
                    let src_mod = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if let Ok(mut g) = self.source_module_id.lock() {
                        *g = Some(src_mod);
                    }
                }
            }

            match Command::new("pacat")
                .args([
                    "--playback",
                    &format!("--device={}", ECOSYSTEM_MIC_SINK),
                    "--format=s16le",
                    &format!("--rate={}", rate),
                    &format!("--channels={}", chs),
                    "--latency-msec=20",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    let stdin = child.stdin.take();
                    if let Ok(mut g) = self.pacat_stdin.lock() {
                        *g = stdin;
                    }
                    if let Ok(mut g) = self.pacat_child.lock() {
                        *g = Some(child);
                    }
                    println!(
                        "[Ecosystem][Mic] Virtual PipeWire microphone '{}' active ({}Hz {}ch PCM)",
                        ECOSYSTEM_MIC_SOURCE, rate, chs
                    );
                }
                Err(err) => {
                    eprintln!("[Ecosystem][Mic] Failed to spawn pacat mic bridge: {}", err);
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (sample_rate, channels);
        }

        gen_id
    }

    pub fn push_pcm_chunk(&self, pcm: &[u8]) {
        if pcm.is_empty() || !self.active.load(Ordering::SeqCst) {
            return;
        }
        self.chunks_received.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut g) = self.pacat_stdin.lock() {
            if let Some(ref mut stdin) = *g {
                if stdin.write_all(pcm).is_err() {
                    *g = None;
                }
            }
        }
    }

    pub fn end_incoming_stream_if_gen(&self, gen_id: u64) {
        if self.stream_gen.load(Ordering::SeqCst) == gen_id {
            self.end_incoming_stream();
        }
    }

    pub fn end_incoming_stream(&self) {
        self.active.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.pacat_stdin.lock() {
            g.take();
        }
        if let Ok(mut g) = self.pacat_child.lock() {
            if let Some(mut c) = g.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        #[cfg(target_os = "linux")]
        {
            if let Ok(mut g) = self.source_module_id.lock() {
                if let Some(id) = g.take() {
                    let _ = Command::new("pactl").args(["unload-module", &id]).status();
                }
            }
            if let Ok(mut g) = self.sink_module_id.lock() {
                if let Some(id) = g.take() {
                    let _ = Command::new("pactl").args(["unload-module", &id]).status();
                }
            }
        }
    }
}

impl Drop for MicBridgeManager {
    fn drop(&mut self) {
        self.end_incoming_stream();
    }
}
