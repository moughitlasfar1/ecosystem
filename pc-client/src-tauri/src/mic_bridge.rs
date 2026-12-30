use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const MIC_SAMPLE_RATE: u32 = 48_000;
pub const MIC_CHANNELS: u16 = 1;
pub const PIXEL_MIC_SINK: &str = "PixelMicSink";
pub const PIXEL_MIC_SOURCE: &str = "PixelMic";
pub const PIXEL_MIC_SINK_DESC: &str = "Pixel_Mic_Internal";
pub const PIXEL_MIC_SOURCE_DESC: &str = "Pixel_Mic";

#[derive(Debug, Clone, Serialize)]
pub struct MicStatus {
    pub active: bool,
    pub muted: bool,
    /// "off" | "waiting_for_phone" | "streaming" | "muted" | "error"
    pub state: String,
    pub source_name: String,
    pub source_label: String,
    pub source_visible: bool,
    pub level_pct: u32,
    pub sample_rate: u32,
    pub channels: u16,
    pub chunks_received: u64,
    pub last_error: Option<String>,
}

/// Computes normalized RMS audio level (`0..=100`) from little-endian 16-bit PCM samples.
pub fn compute_pcm_level_pct(pcm: &[u8]) -> u32 {
    if pcm.len() < 2 {
        return 0;
    }
    let samples = pcm.len() / 2;
    let mut sum_sq: f64 = 0.0;
    for chunk in pcm.chunks_exact(2) {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f64 / 32768.0;
        sum_sq += s * s;
    }
    let rms = (sum_sq / samples as f64).sqrt();
    // Boost conversational speech slightly for a responsive level meter.
    ((rms * 260.0).round() as u32).min(100)
}

/// Finds stale `pactl list short modules` IDs for our virtual mic sink/source so
/// restarts never leave duplicate `Pixel_Mic` entries.
pub fn parse_pactl_modules_for_cleanup(stdout: &str) -> Vec<String> {
    let markers = [
        "PixelMicSink",
        "PixelMic",
        "ecosystem_mic_sink",
        "ecosystem_mic",
    ];
    let mut ids = Vec::new();
    for line in stdout.lines() {
        let mut cols = line.split_whitespace();
        let Some(id) = cols.next() else { continue };
        if !id.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if markers.iter().any(|m| line.contains(m)) {
            ids.push(id.to_string());
        }
    }
    ids
}

pub fn parse_pactl_source_visible(stdout: &str, source_name: &str) -> bool {
    let needle = source_name.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return false;
    }
    stdout
        .lines()
        .any(|line| line.to_ascii_lowercase().contains(&needle))
}

#[cfg(target_os = "linux")]
pub fn cleanup_stale_mic_modules() {
    if let Ok(out) = Command::new("pactl")
        .args(["list", "short", "modules"])
        .output()
    {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for id in parse_pactl_modules_for_cleanup(&stdout) {
                let _ = Command::new("pactl").args(["unload-module", &id]).status();
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn cleanup_stale_mic_modules() {}

#[cfg(target_os = "linux")]
fn check_source_visible(source_name: &str) -> bool {
    Command::new("pactl")
        .args(["list", "short", "sources"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_pactl_source_visible(&String::from_utf8_lossy(&o.stdout), source_name))
        .unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn check_source_visible(_source_name: &str) -> bool {
    false
}

/// Manages a PipeWire/PulseAudio virtual microphone (`Pixel_Mic`) fed by encrypted
/// PCM frames from the paired Android Phone (`stream_open { stream_kind: "mic_in" }`).
pub struct MicBridgeManager {
    active: AtomicBool,
    waiting_for_phone: AtomicBool,
    muted: AtomicBool,
    stream_gen: AtomicU64,
    chunks_received: AtomicU64,
    level_pct: AtomicU32,
    sample_rate: AtomicU32,
    channels: AtomicU32,
    last_error: Arc<Mutex<Option<String>>>,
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
            waiting_for_phone: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            stream_gen: AtomicU64::new(0),
            chunks_received: AtomicU64::new(0),
            level_pct: AtomicU32::new(0),
            sample_rate: AtomicU32::new(MIC_SAMPLE_RATE),
            channels: AtomicU32::new(MIC_CHANNELS as u32),
            last_error: Arc::new(Mutex::new(None)),
            sink_module_id: Mutex::new(None),
            source_module_id: Mutex::new(None),
            pacat_stdin: Mutex::new(None),
            pacat_child: Mutex::new(None),
        }
    }

    pub fn mark_waiting_for_phone(&self) {
        self.waiting_for_phone.store(true, Ordering::SeqCst);
        self.chunks_received.store(0, Ordering::SeqCst);
        self.level_pct.store(0, Ordering::SeqCst);
        self.set_last_error(None);
    }

    pub fn set_muted(&self, muted: bool) -> MicStatus {
        self.muted.store(muted, Ordering::SeqCst);
        if muted {
            self.level_pct.store(0, Ordering::SeqCst);
        }
        self.status()
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::SeqCst)
    }

    fn set_last_error(&self, err: Option<String>) {
        if let Ok(mut g) = self.last_error.lock() {
            *g = err;
        }
    }

    fn compute_state(
        active: bool,
        waiting: bool,
        muted: bool,
        chunks: u64,
        last_error: &Option<String>,
    ) -> String {
        if last_error.is_some() {
            "error".to_string()
        } else if active && muted {
            "muted".to_string()
        } else if active && chunks > 0 {
            "streaming".to_string()
        } else if active || waiting {
            "waiting_for_phone".to_string()
        } else {
            "off".to_string()
        }
    }

    pub fn status(&self) -> MicStatus {
        let active = self.active.load(Ordering::SeqCst);
        let waiting = self.waiting_for_phone.load(Ordering::SeqCst);
        let muted = self.muted.load(Ordering::SeqCst);
        let chunks_received = self.chunks_received.load(Ordering::SeqCst);
        let last_error = self.last_error.lock().ok().and_then(|g| g.clone());
        let state = Self::compute_state(active, waiting, muted, chunks_received, &last_error);
        let source_visible = if active {
            check_source_visible(PIXEL_MIC_SOURCE)
        } else {
            false
        };

        MicStatus {
            active,
            muted,
            state,
            source_name: PIXEL_MIC_SOURCE.to_string(),
            source_label: PIXEL_MIC_SOURCE_DESC.to_string(),
            source_visible,
            level_pct: if active && !muted {
                self.level_pct.load(Ordering::SeqCst)
            } else {
                0
            },
            sample_rate: self.sample_rate.load(Ordering::SeqCst),
            channels: self.channels.load(Ordering::SeqCst) as u16,
            chunks_received,
            last_error,
        }
    }

    pub fn begin_incoming_stream(&self, sample_rate: u32, channels: u16) -> u64 {
        self.end_incoming_stream();
        let gen_id = self.stream_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let rate = sample_rate.clamp(8000, 96000);
        let chs = channels.clamp(1, 2);
        self.sample_rate.store(rate, Ordering::SeqCst);
        self.channels.store(chs as u32, Ordering::SeqCst);
        self.chunks_received.store(0, Ordering::SeqCst);
        self.level_pct.store(0, Ordering::SeqCst);
        self.set_last_error(None);
        self.waiting_for_phone.store(false, Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);

        #[cfg(target_os = "linux")]
        {
            cleanup_stale_mic_modules();

            match Command::new("pactl")
                .args([
                    "load-module",
                    "module-null-sink",
                    &format!("sink_name={}", PIXEL_MIC_SINK),
                    &format!("sink_properties=device.description={}", PIXEL_MIC_SINK_DESC),
                ])
                .output()
            {
                Ok(out) if out.status.success() => {
                    let sink_mod = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if let Ok(mut g) = self.sink_module_id.lock() {
                        *g = Some(sink_mod);
                    }
                }
                Ok(out) => {
                    let msg = format!(
                        "Failed to create {}: {}",
                        PIXEL_MIC_SINK,
                        String::from_utf8_lossy(&out.stderr).trim()
                    );
                    eprintln!("[Ecosystem][Mic] {}", msg);
                    self.set_last_error(Some(msg));
                }
                Err(err) => {
                    let msg = format!("pactl unavailable: {}", err);
                    eprintln!("[Ecosystem][Mic] {}", msg);
                    self.set_last_error(Some(msg));
                }
            }

            match Command::new("pactl")
                .args([
                    "load-module",
                    "module-remap-source",
                    &format!("master={}.monitor", PIXEL_MIC_SINK),
                    &format!("source_name={}", PIXEL_MIC_SOURCE),
                    &format!(
                        "source_properties=device.description={}",
                        PIXEL_MIC_SOURCE_DESC
                    ),
                ])
                .output()
            {
                Ok(out) if out.status.success() => {
                    let src_mod = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if let Ok(mut g) = self.source_module_id.lock() {
                        *g = Some(src_mod);
                    }
                }
                Ok(out) => {
                    let msg = format!(
                        "Failed to create {}: {}",
                        PIXEL_MIC_SOURCE_DESC,
                        String::from_utf8_lossy(&out.stderr).trim()
                    );
                    eprintln!("[Ecosystem][Mic] {}", msg);
                    self.set_last_error(Some(msg));
                }
                Err(err) => {
                    let msg = format!("pactl unavailable: {}", err);
                    eprintln!("[Ecosystem][Mic] {}", msg);
                    self.set_last_error(Some(msg));
                }
            }

            match Command::new("pacat")
                .args([
                    "--playback",
                    &format!("--device={}", PIXEL_MIC_SINK),
                    "--format=s16le",
                    &format!("--rate={}", rate),
                    &format!("--channels={}", chs),
                    "--latency-msec=20",
                ])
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
                            .name("eco-mic-pacat-err".to_string())
                            .spawn(move || {
                                let reader = BufReader::new(stderr);
                                for line in reader.lines().map_while(Result::ok) {
                                    let trimmed = line.trim();
                                    if trimmed.is_empty() {
                                        continue;
                                    }
                                    eprintln!("[Ecosystem][Mic][pacat] {}", trimmed);
                                    if let Ok(mut g) = err_slot.lock() {
                                        *g = Some(trimmed.to_string());
                                    }
                                }
                            });
                    }
                    if let Ok(mut g) = self.pacat_stdin.lock() {
                        *g = stdin;
                    }
                    if let Ok(mut g) = self.pacat_child.lock() {
                        *g = Some(child);
                    }
                    println!(
                        "[Ecosystem][Mic] Virtual PipeWire microphone '{}' ({}) active ({}Hz {}ch PCM)",
                        PIXEL_MIC_SOURCE_DESC, PIXEL_MIC_SOURCE, rate, chs
                    );
                }
                Err(err) => {
                    let msg = format!("Failed to spawn pacat mic bridge: {}", err);
                    eprintln!("[Ecosystem][Mic] {}", msg);
                    self.set_last_error(Some(msg));
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (rate, chs);
        }

        gen_id
    }

    pub fn push_pcm_chunk(&self, pcm: &[u8]) {
        if pcm.is_empty() || !self.active.load(Ordering::SeqCst) {
            return;
        }
        self.waiting_for_phone.store(false, Ordering::SeqCst);
        self.chunks_received.fetch_add(1, Ordering::SeqCst);
        let muted = self.muted.load(Ordering::SeqCst);
        if muted {
            self.level_pct.store(0, Ordering::SeqCst);
        } else {
            self.level_pct
                .store(compute_pcm_level_pct(pcm), Ordering::SeqCst);
        }
        if let Ok(mut g) = self.pacat_stdin.lock() {
            if let Some(ref mut stdin) = *g {
                let res = if muted {
                    let silence = vec![0u8; pcm.len()];
                    stdin.write_all(&silence)
                } else {
                    stdin.write_all(pcm)
                };
                if let Err(err) = res {
                    let msg = format!("pacat pipe closed: {}", err);
                    eprintln!("[Ecosystem][Mic] {}", msg);
                    self.set_last_error(Some(msg));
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
        self.waiting_for_phone.store(false, Ordering::SeqCst);
        self.level_pct.store(0, Ordering::SeqCst);
        if let Ok(mut g) = self.pacat_stdin.lock() {
            g.take();
        }
        if let Ok(mut g) = self.pacat_child.lock() {
            if let Some(mut c) = g.take() {
                let mut exited = false;
                for _ in 0..5 {
                    if let Ok(Some(_)) = c.try_wait() {
                        exited = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                if !exited {
                    let _ = c.kill();
                    let _ = c.wait();
                }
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
            cleanup_stale_mic_modules();
        }
    }
}

impl Drop for MicBridgeManager {
    fn drop(&mut self) {
        self.end_incoming_stream();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_pcm_level_pct_measures_silence_and_signal() {
        let silence = vec![0u8; 320];
        assert_eq!(compute_pcm_level_pct(&silence), 0);
        assert_eq!(compute_pcm_level_pct(&[]), 0);

        let mut loud = Vec::with_capacity(64);
        for _ in 0..32 {
            loud.extend_from_slice(&12_000i16.to_le_bytes());
        }
        let lvl = compute_pcm_level_pct(&loud);
        assert!(lvl >= 80 && lvl <= 100, "unexpected level={}", lvl);
    }

    #[test]
    fn parse_pactl_modules_for_cleanup_finds_duplicates_only() {
        let sample = "\
1\tlibpipewire-module-protocol-native\n\
536870912\tmodule-null-sink\tsink_name=PixelMicSink sink_properties=device.description=Pixel_Mic_Internal\n\
536870913\tmodule-remap-source\tmaster=PixelMicSink.monitor source_name=PixelMic\n\
536870914\tmodule-remap-source\tmaster=ecosystem_mic_sink.monitor source_name=ecosystem_mic\n\
536870915\tmodule-null-sink\tsink_name=UnrelatedSink\n";
        assert_eq!(
            parse_pactl_modules_for_cleanup(sample),
            vec!["536870912", "536870913", "536870914"]
        );
        assert!(parse_pactl_source_visible(
            "77\tPixelMic\tPipeWire\ts16le 1ch 48000Hz\tIDLE\n",
            "PixelMic"
        ));
        assert!(!parse_pactl_source_visible(
            "54\talsa_input.pci\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED\n",
            "PixelMic"
        ));
    }

    #[test]
    fn mic_state_transitions_and_mute_behavior() {
        let mgr = MicBridgeManager::new();
        assert_eq!(mgr.status().state, "off");

        mgr.mark_waiting_for_phone();
        assert_eq!(mgr.status().state, "waiting_for_phone");

        mgr.active.store(true, Ordering::SeqCst);
        let mut loud = Vec::with_capacity(64);
        for _ in 0..32 {
            loud.extend_from_slice(&10_000i16.to_le_bytes());
        }
        mgr.push_pcm_chunk(&loud);
        let st = mgr.status();
        assert_eq!(st.state, "streaming");
        assert!(st.level_pct > 0);
        assert_eq!(st.source_label, "Pixel_Mic");

        let muted = mgr.set_muted(true);
        assert_eq!(muted.state, "muted");
        assert_eq!(muted.level_pct, 0);

        mgr.push_pcm_chunk(&loud);
        assert_eq!(mgr.status().level_pct, 0);

        let unmuted = mgr.set_muted(false);
        assert_eq!(unmuted.state, "streaming");

        mgr.end_incoming_stream();
        assert_eq!(mgr.status().state, "off");
    }
}
