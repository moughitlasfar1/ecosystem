use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::Serialize;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc};
use uuid::Uuid;

use crate::protocol::{EcosystemEvent, WireEnvelope};
use crate::tv_adb_bridge::{self, DeviceCommand};

fn spawn_voice_task<F>(fut: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(fut);
    } else {
        tauri::async_runtime::spawn(fut);
    }
}

/// 8 seconds of 16 kHz mono s16le PCM (~341 KiB base64, comfortably below 1 MiB WS cap).
pub const MAX_VOICE_PCM_BYTES: usize = 256_000;
pub const VOICE_SAMPLE_RATE: u32 = 16_000;
const AUTO_DETECT_COOLDOWN_SECS: u64 = 10;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TvVoiceStatus {
    pub state: String,
    pub mic_mode: String,
    pub active_mic: Option<String>,
    pub auto_detect_tv: bool,
    pub pc_mic_consent: bool,
    pub pc_mic_recording: bool,
    pub language: String,
    pub session_id: Option<String>,
    pub partial_transcript: String,
    pub last_query: Option<String>,
    pub last_error: Option<String>,
    pub pc_rms_db: Option<f32>,
    pub phone_rms_db: Option<f32>,
    pub pc_mic_available: bool,
    pub local_stt_engine: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TvSearchAction {
    FastInputTypeAndEnter(String),
    ViewUrl { url: String, package: String },
    KatnissGlobalSearch(String),
    ClipboardPasteAndEnter(String),
}

struct ActiveVoiceSession {
    session_id: String,
    mode: String,
    language: String,
    pc_peak_dbfs: Option<f32>,
    phone_peak_dbfs: Option<f32>,
    phone_query: Option<String>,
    phone_finished: bool,
    phone_unavailable: bool,
    pc_pcm: Option<Vec<u8>>,
    pc_finished: bool,
    pc_error: Option<String>,
    completed: bool,
    cancel_pc: Arc<AtomicBool>,
    stop_pc: Arc<AtomicBool>,
}

struct TvVoiceInner {
    state: String,
    mic_mode: String,
    active_mic: Option<String>,
    auto_detect_tv: bool,
    pc_mic_consent: bool,
    pc_mic_recording: bool,
    language: String,
    partial_transcript: String,
    last_query: Option<String>,
    last_error: Option<String>,
    pc_rms_db: Option<f32>,
    phone_rms_db: Option<f32>,
    last_submit_at: Option<Instant>,
    active: Option<ActiveVoiceSession>,
}

pub struct TvVoiceManager {
    pc_mic_available: bool,
    local_stt_engine: Option<String>,
    native_notify: bool,
    inner: Mutex<TvVoiceInner>,
}

/// Pure security gate deciding whether PC microphone capture (`parec` / `pw-record`)
/// may start for the given mode, local consent setting, and caller `mic` permission.
pub fn can_use_pc_mic(
    mode: &str,
    pc_mic_available: bool,
    pc_mic_consent: bool,
    caller_mic_authorized: bool,
) -> bool {
    matches!(mode, "pc" | "auto") && pc_mic_available && pc_mic_consent && caller_mic_authorized
}

impl Default for TvVoiceManager {
    fn default() -> Self {
        Self::new()
    }
}

fn find_binary_in_path(name: &str) -> Option<String> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(name.to_string());
        }
    }
    None
}

fn detect_pc_mic_tool() -> Option<&'static str> {
    if find_binary_in_path("parec").is_some() {
        Some("parec")
    } else if find_binary_in_path("pw-record").is_some() {
        Some("pw-record")
    } else {
        None
    }
}

fn detect_local_stt_engine() -> Option<String> {
    for bin in ["whisper-cli", "whisper", "faster-whisper", "vosk-transcriber"] {
        if find_binary_in_path(bin).is_some() {
            return Some(bin.to_string());
        }
    }
    None
}

/// Computes RMS level in dBFS (`-90.0..=0.0`) from little-endian 16-bit signed mono PCM bytes.
pub fn compute_pcm_s16le_dbfs(pcm: &[u8]) -> f32 {
    let mut sum_sq = 0.0_f64;
    let mut count = 0_usize;
    for chunk in pcm.chunks_exact(2) {
        let sample = i16::from_le_bytes([chunk[0], chunk[1]]) as f64 / 32768.0;
        sum_sq += sample * sample;
        count += 1;
    }
    if count == 0 {
        return -90.0;
    }
    let rms = (sum_sq / count as f64).sqrt();
    if rms <= 1e-5 {
        return -90.0;
    }
    (20.0 * rms.log10() as f32).clamp(-90.0, 0.0)
}

/// Chooses whether `"phone"` or `"pc"` microphone captured the user closer/more reliably.
pub fn pick_closest_mic(
    pc_peak_dbfs: Option<f32>,
    phone_peak_dbfs: Option<f32>,
    phone_has_transcript: bool,
    mode: &str,
) -> &'static str {
    match mode {
        "phone" => return "phone",
        "pc" => return "pc",
        _ => {}
    }

    let pc = pc_peak_dbfs.unwrap_or(-90.0);
    let phone = phone_peak_dbfs.unwrap_or(-90.0);

    if !phone_has_transcript && pc > -34.0 {
        return "pc";
    }
    if phone_has_transcript {
        if pc > -30.0 && pc >= phone + 5.0 {
            return "pc";
        }
        return "phone";
    }
    if phone >= pc {
        "phone"
    } else {
        "pc"
    }
}

/// Strict RFC 3986 UTF-8 byte percent-encoding for Android TV search deep links.
pub fn percent_encode_query(q: &str) -> String {
    let mut out = String::with_capacity(q.len() * 2);
    for &b in q.as_bytes() {
        let unreserved = matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Safely wraps untrusted spoken text in POSIX single quotes after stripping control chars.
pub fn shell_single_quote(s: &str) -> String {
    let clean: String = s
        .chars()
        .filter(|&c| c != '\r' && c != '\n' && c != '\0')
        .collect();
    let escaped = clean.replace('\'', "'\"'\"'");
    format!("'{}'", escaped)
}

fn sanitize_query(query: &str) -> String {
    query
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Plans how to run a spoken search query on Android TV without relying on the TV's broken mic.
pub fn build_tv_search_plan(focused_pkg: &str, input_shown: bool, query: &str) -> TvSearchAction {
    let clean = sanitize_query(query);
    if input_shown && clean.is_ascii() {
        return TvSearchAction::FastInputTypeAndEnter(clean);
    }

    let pkg = focused_pkg.to_lowercase();
    let encoded = percent_encode_query(&clean);

    if pkg.contains("youtube") {
        return TvSearchAction::ViewUrl {
            url: format!("https://www.youtube.com/results?search_query={}", encoded),
            package: "com.google.android.youtube.tv".to_string(),
        };
    }
    if pkg.contains("vending") || pkg.contains("play") || pkg.contains("store") {
        return TvSearchAction::ViewUrl {
            url: format!("market://search?q={}", encoded),
            package: "com.android.vending".to_string(),
        };
    }
    if pkg.contains("amazonvideo") || pkg.contains("prime") {
        return TvSearchAction::ViewUrl {
            url: format!("https://app.primevideo.com/search?phrase={}", encoded),
            package: "com.amazon.amazonvideo.livingroom".to_string(),
        };
    }
    if pkg.contains("spotify") {
        return TvSearchAction::ViewUrl {
            url: format!("spotify:search:{}", encoded),
            package: "com.spotify.tv.android".to_string(),
        };
    }
    if pkg.contains("netflix") {
        return TvSearchAction::ViewUrl {
            url: format!("https://www.netflix.com/search?q={}", encoded),
            package: "com.netflix.ninja".to_string(),
        };
    }
    if pkg.contains("stremio") {
        return TvSearchAction::ViewUrl {
            url: format!("stremio:///search?search={}", encoded),
            package: "com.stremio.one".to_string(),
        };
    }
    if input_shown {
        return TvSearchAction::ClipboardPasteAndEnter(clean);
    }
    TvSearchAction::KatnissGlobalSearch(clean)
}

/// Detects whether Android TV has opened its Google Assistant / voice-search overlay or an app mic stream.
pub fn detect_tv_voice_prompt_active(focus_dump: &str, record_dump: &str) -> bool {
    let katniss_focused = focus_dump.lines().any(|line| {
        let l = line.to_lowercase();
        l.contains("mcurrentfocus") && l.contains("katniss") && !l.contains("=null")
    });
    if katniss_focused {
        return true;
    }

    let mut active_voice_rec = false;
    for raw in record_dump.lines() {
        let l = raw.to_lowercase();
        let interesting = l.contains("katniss") || l.contains("youtube") || l.contains("inputmethod");
        if !interesting {
            continue;
        }
        if l.contains("rec) start") || l.contains("state:start") || l.contains(" active ") {
            active_voice_rec = true;
        } else if l.contains("rec) stop") || l.contains("rec) release") || l.contains("state:stop")
        {
            active_voice_rec = false;
        }
    }
    active_voice_rec
}

impl TvVoiceManager {
    pub fn new() -> Self {
        Self::new_with_notify(false)
    }

    pub fn new_with_notify(native_notify: bool) -> Self {
        Self {
            pc_mic_available: detect_pc_mic_tool().is_some(),
            local_stt_engine: detect_local_stt_engine(),
            native_notify,
            inner: Mutex::new(TvVoiceInner {
                state: "idle".to_string(),
                mic_mode: "phone".to_string(),
                active_mic: None,
                auto_detect_tv: false,
                pc_mic_consent: false,
                pc_mic_recording: false,
                language: "auto".to_string(),
                partial_transcript: String::new(),
                last_query: None,
                last_error: None,
                pc_rms_db: None,
                phone_rms_db: None,
                last_submit_at: None,
                active: None,
            }),
        }
    }

    pub fn status(&self) -> TvVoiceStatus {
        let g = self.inner.lock().expect("tv_voice mutex poisoned");
        TvVoiceStatus {
            state: g.state.clone(),
            mic_mode: g.mic_mode.clone(),
            active_mic: g.active_mic.clone(),
            auto_detect_tv: g.auto_detect_tv,
            pc_mic_consent: g.pc_mic_consent,
            pc_mic_recording: g.pc_mic_recording,
            language: g.language.clone(),
            session_id: g.active.as_ref().map(|a| a.session_id.clone()),
            partial_transcript: g.partial_transcript.clone(),
            last_query: g.last_query.clone(),
            last_error: g.last_error.clone(),
            pc_rms_db: g.pc_rms_db,
            phone_rms_db: g.phone_rms_db,
            pc_mic_available: self.pc_mic_available,
            local_stt_engine: self.local_stt_engine.clone(),
        }
    }

    pub fn should_auto_detect(&self) -> bool {
        let g = self.inner.lock().expect("tv_voice mutex poisoned");
        if !g.auto_detect_tv || g.state != "idle" {
            return false;
        }
        if let Some(last) = g.last_submit_at {
            if last.elapsed() < Duration::from_secs(AUTO_DETECT_COOLDOWN_SECS) {
                return false;
            }
        }
        true
    }

    pub fn set_config(
        &self,
        mic_mode: Option<String>,
        auto_detect_tv: Option<bool>,
        language: Option<String>,
        pc_mic_consent: Option<bool>,
    ) -> TvVoiceStatus {
        {
            let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
            if let Some(consent) = pc_mic_consent {
                g.pc_mic_consent = consent;
                if !consent {
                    if g.mic_mode == "pc" {
                        g.mic_mode = "phone".to_string();
                    }
                    if let Some(ref mut act) = g.active {
                        act.cancel_pc.store(true, Ordering::SeqCst);
                    }
                    g.pc_mic_recording = false;
                }
            }
            if let Some(m) = mic_mode {
                let norm = match m.as_str() {
                    "phone" | "pc" | "auto" => m,
                    _ => g.mic_mode.clone(),
                };
                g.mic_mode = norm;
            }
            if let Some(auto) = auto_detect_tv {
                g.auto_detect_tv = auto;
            }
            if let Some(lang) = language {
                let trimmed = lang.trim();
                if !trimmed.is_empty() && trimmed.len() <= 20 {
                    g.language = trimmed.to_string();
                }
            }
        }
        self.status()
    }

    pub fn start_session(
        self: &Arc<Self>,
        device_id: String,
        mic_mode_override: Option<String>,
        language_override: Option<String>,
        initiator: &str,
        caller_mic_authorized: bool,
        outbound_tx: broadcast::Sender<String>,
        adb_tx: mpsc::UnboundedSender<DeviceCommand>,
    ) -> TvVoiceStatus {
        let session_id = format!("vs-{}", Uuid::new_v4());
        let cancel_pc = Arc::new(AtomicBool::new(false));
        let stop_pc = Arc::new(AtomicBool::new(false));

        let (mode, lang, pc_consent_snapshot) = {
            let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
            if let Some(prev) = g.active.take() {
                prev.cancel_pc.store(true, Ordering::SeqCst);
            }
            g.pc_mic_recording = false;
            let requested_mode = match mic_mode_override.as_deref() {
                Some("phone") => "phone".to_string(),
                Some("pc") => "pc".to_string(),
                Some("auto") => "auto".to_string(),
                _ => g.mic_mode.clone(),
            };
            let pc_allowed = can_use_pc_mic(
                &requested_mode,
                self.pc_mic_available,
                g.pc_mic_consent,
                caller_mic_authorized,
            );
            if requested_mode == "pc" && !pc_allowed {
                g.state = "error".to_string();
                g.active_mic = None;
                g.active = None;
                g.partial_transcript.clear();
                g.last_error = Some(if !self.pc_mic_available {
                    "PC microphone capture tool (parec/pw-record) not available".to_string()
                } else if !g.pc_mic_consent {
                    "PC microphone is opt-in — enable 'Allow PC Mic' in TV Voice Search first"
                        .to_string()
                } else {
                    "PC microphone requires Mic permission for the requesting device".to_string()
                });
                return TvVoiceStatus {
                    state: g.state.clone(),
                    mic_mode: g.mic_mode.clone(),
                    active_mic: g.active_mic.clone(),
                    auto_detect_tv: g.auto_detect_tv,
                    pc_mic_consent: g.pc_mic_consent,
                    pc_mic_recording: g.pc_mic_recording,
                    language: g.language.clone(),
                    session_id: None,
                    partial_transcript: g.partial_transcript.clone(),
                    last_query: g.last_query.clone(),
                    last_error: g.last_error.clone(),
                    pc_rms_db: g.pc_rms_db,
                    phone_rms_db: g.phone_rms_db,
                    pc_mic_available: self.pc_mic_available,
                    local_stt_engine: self.local_stt_engine.clone(),
                };
            }
            let effective_mode = if requested_mode == "auto" && !pc_allowed {
                "phone".to_string()
            } else {
                requested_mode
            };
            let lang = language_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 20)
                .map(str::to_string)
                .unwrap_or_else(|| g.language.clone());

            g.state = "listening".to_string();
            g.active_mic = Some(effective_mode.clone());
            g.partial_transcript.clear();
            g.last_error = None;
            g.pc_rms_db = None;
            g.phone_rms_db = None;

            g.active = Some(ActiveVoiceSession {
                session_id: session_id.clone(),
                mode: effective_mode.clone(),
                language: lang.clone(),
                pc_peak_dbfs: None,
                phone_peak_dbfs: None,
                phone_query: None,
                phone_finished: effective_mode == "pc",
                phone_unavailable: effective_mode == "pc",
                pc_pcm: None,
                pc_finished: effective_mode == "phone",
                pc_error: None,
                completed: false,
                cancel_pc: Arc::clone(&cancel_pc),
                stop_pc: Arc::clone(&stop_pc),
            });

            (effective_mode, lang, g.pc_mic_consent)
        };

        if mode == "phone" || mode == "auto" {
            let listen_env = WireEnvelope::new(
                device_id.clone(),
                EcosystemEvent::TvVoiceSearch {
                    action: "listen".to_string(),
                    session_id: Some(session_id.clone()),
                    query: None,
                    language: Some(lang.clone()),
                    mic_source: Some(mode.clone()),
                    rms_db: None,
                    audio_pcm_b64: None,
                    sample_rate: None,
                    app_hint: None,
                    message: None,
                },
            );
            if let Ok(json) = serde_json::to_string(&listen_env) {
                let _ = outbound_tx.send(json);
            }
        }

        if can_use_pc_mic(&mode, self.pc_mic_available, pc_consent_snapshot, caller_mic_authorized)
        {
            let mgr = Arc::clone(self);
            let sid = session_id.clone();
            let dev = device_id.clone();
            let init_label = initiator.to_string();
            let out = outbound_tx.clone();
            let adb = adb_tx.clone();
            spawn_voice_task(async move {
                mgr.run_pc_capture_task(sid, init_label, cancel_pc, stop_pc, dev, out, adb)
                    .await;
            });
        }

        self.status()
    }

    pub fn stop_session(
        self: &Arc<Self>,
        device_id: String,
        outbound_tx: broadcast::Sender<String>,
    ) -> TvVoiceStatus {
        let sid_opt = {
            let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
            g.pc_mic_recording = false;
            if let Some(ref mut act) = g.active {
                act.stop_pc.store(true, Ordering::SeqCst);
                act.cancel_pc.store(true, Ordering::SeqCst);
                let sid = act.session_id.clone();
                g.state = "idle".to_string();
                g.active_mic = None;
                g.active = None;
                Some(sid)
            } else {
                g.state = "idle".to_string();
                g.active_mic = None;
                None
            }
        };

        if let Some(sid) = sid_opt {
            let stop_env = WireEnvelope::new(
                device_id,
                EcosystemEvent::TvVoiceSearch {
                    action: "stop".to_string(),
                    session_id: Some(sid),
                    query: None,
                    language: None,
                    mic_source: None,
                    rms_db: None,
                    audio_pcm_b64: None,
                    sample_rate: None,
                    app_hint: None,
                    message: None,
                },
            );
            if let Ok(json) = serde_json::to_string(&stop_env) {
                let _ = outbound_tx.send(json);
            }
        }

        self.status()
    }

    async fn run_pc_capture_task(
        self: Arc<Self>,
        session_id: String,
        initiator: String,
        cancel_pc: Arc<AtomicBool>,
        stop_pc: Arc<AtomicBool>,
        device_id: String,
        outbound_tx: broadcast::Sender<String>,
        adb_tx: mpsc::UnboundedSender<DeviceCommand>,
    ) {
        struct PcRecordingGuard {
            mgr: Arc<TvVoiceManager>,
        }
        impl Drop for PcRecordingGuard {
            fn drop(&mut self) {
                if let Ok(mut g) = self.mgr.inner.lock() {
                    g.pc_mic_recording = false;
                }
            }
        }

        let consent_ok = {
            let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
            let active_matches = g
                .active
                .as_ref()
                .map(|a| a.session_id == session_id && !a.completed)
                .unwrap_or(false);
            if !g.pc_mic_consent || !active_matches {
                false
            } else {
                g.pc_mic_recording = true;
                true
            }
        };
        if !consent_ok {
            return;
        }

        let _rec_guard = PcRecordingGuard {
            mgr: Arc::clone(&self),
        };
        if self.native_notify {
            crate::desktop_notify::notify_pc_mic_recording(initiator);
        }

        let mgr_ref = Arc::clone(&self);
        let sid_ref = session_id.clone();
        let res = tokio::task::spawn_blocking(move || {
            record_pc_mic_utterance(cancel_pc, stop_pc, move |db| {
                let mut g = mgr_ref.inner.lock().expect("tv_voice mutex poisoned");
                g.pc_rms_db = Some(db);
                if let Some(ref mut act) = g.active {
                    if act.session_id == sid_ref {
                        act.pc_peak_dbfs =
                            Some(act.pc_peak_dbfs.map(|p| p.max(db)).unwrap_or(db));
                    }
                }
            })
        })
        .await;

        drop(_rec_guard);

        let (pcm_opt, peak_db, err_opt) = match res {
            Ok(Ok((pcm, peak))) => (Some(pcm), Some(peak), None),
            Ok(Err(e)) => (None, None, Some(e)),
            Err(e) => (None, None, Some(format!("PC mic task panicked: {}", e))),
        };

        {
            let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
            let Some(ref mut act) = g.active else {
                return;
            };
            if act.session_id != session_id || act.completed {
                return;
            }
            act.pc_finished = true;
            if let Some(p) = peak_db {
                act.pc_peak_dbfs = Some(act.pc_peak_dbfs.map(|prev| prev.max(p)).unwrap_or(p));
            }
            act.pc_pcm = pcm_opt;
            act.pc_error = err_opt;
        }

        self.evaluate_session(&session_id, &device_id, &outbound_tx, &adb_tx)
            .await;
    }

    pub async fn handle_peer_event(
        self: &Arc<Self>,
        action: String,
        session_id: Option<String>,
        query: Option<String>,
        language: Option<String>,
        mic_source: Option<String>,
        rms_db: Option<f32>,
        app_hint: Option<String>,
        message: Option<String>,
        caller_mic_authorized: bool,
        device_id: String,
        outbound_tx: broadcast::Sender<String>,
        adb_tx: mpsc::UnboundedSender<DeviceCommand>,
    ) {
        match action.as_str() {
            "start_pc_mic" => {
                self.start_session(
                    device_id,
                    Some("pc".to_string()),
                    language,
                    "phone_ui",
                    caller_mic_authorized,
                    outbound_tx,
                    adb_tx,
                );
            }
            "listen" => {
                self.start_session(
                    device_id,
                    mic_source,
                    language,
                    "phone_ui",
                    caller_mic_authorized,
                    outbound_tx,
                    adb_tx,
                );
            }
            "stop" => {
                let active_sid = {
                    let g = self.inner.lock().expect("tv_voice mutex poisoned");
                    g.active.as_ref().map(|a| a.session_id.clone())
                };
                if session_id.is_none() || session_id == active_sid {
                    self.stop_session(device_id, outbound_tx);
                }
            }
            "rms" => {
                if let Some(db) = rms_db {
                    let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
                    g.phone_rms_db = Some(db);
                    if let Some(ref mut act) = g.active {
                        if session_id.as_deref().unwrap_or(&act.session_id) == act.session_id {
                            act.phone_peak_dbfs =
                                Some(act.phone_peak_dbfs.map(|p| p.max(db)).unwrap_or(db));
                        }
                    }
                }
            }
            "partial" => {
                if let Some(txt) = query {
                    let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
                    g.partial_transcript = txt;
                }
            }
            "submit" => {
                let clean = query.as_deref().map(sanitize_query).unwrap_or_default();
                let should_direct_submit = {
                    let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
                    if let Some(db) = rms_db {
                        g.phone_rms_db = Some(db);
                    }
                    let matches_active = g
                        .active
                        .as_ref()
                        .map(|a| {
                            session_id
                                .as_deref()
                                .map(|sid| sid == a.session_id)
                                .unwrap_or(true)
                        })
                        .unwrap_or(false);

                    if matches_active && session_id.is_some() {
                        if let Some(ref mut act) = g.active {
                            if let Some(db) = rms_db {
                                act.phone_peak_dbfs = Some(
                                    act.phone_peak_dbfs.map(|p| p.max(db)).unwrap_or(db),
                                );
                            }
                            act.phone_finished = true;
                            act.phone_query = if clean.is_empty() {
                                None
                            } else {
                                Some(clean.clone())
                            };
                        }
                        false
                    } else {
                        true
                    }
                };

                if should_direct_submit {
                    if !clean.is_empty() {
                        let used = mic_source.as_deref().unwrap_or("phone");
                        let _ = self
                            .finish_and_search(&clean, used, app_hint.as_deref(), &adb_tx)
                            .await;
                    }
                    return;
                }

                if let Some(sid) = session_id {
                    self.evaluate_session(&sid, &device_id, &outbound_tx, &adb_tx)
                        .await;
                }
            }
            "transcribe_result" => {
                let clean = query.as_deref().map(sanitize_query).unwrap_or_default();
                let sid_match = {
                    let g = self.inner.lock().expect("tv_voice mutex poisoned");
                    g.active
                        .as_ref()
                        .map(|a| {
                            session_id
                                .as_deref()
                                .map(|sid| sid == a.session_id)
                                .unwrap_or(true)
                        })
                        .unwrap_or(false)
                };
                if !sid_match {
                    return;
                }
                if clean.is_empty() {
                    let fallback = {
                        let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
                        let fb = g.active.as_mut().and_then(|a| {
                            a.completed = true;
                            a.phone_query.take()
                        });
                        if fb.is_none() {
                            g.state = "error".to_string();
                            g.last_error = Some(
                                message.unwrap_or_else(|| "No speech detected on PC mic".into()),
                            );
                            g.active = None;
                            g.active_mic = None;
                        }
                        fb
                    };
                    if let Some(q) = fallback {
                        let _ = self.finish_and_search(&q, "phone", None, &adb_tx).await;
                    }
                } else {
                    {
                        let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
                        if let Some(ref mut act) = g.active {
                            act.completed = true;
                        }
                        g.active = None;
                    }
                    let _ = self
                        .finish_and_search(&clean, "pc", app_hint.as_deref(), &adb_tx)
                        .await;
                }
            }
            "unavailable" | "error" => {
                let sid_to_eval = {
                    let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
                    let Some(ref mut act) = g.active else {
                        return;
                    };
                    if let Some(ref sid) = session_id {
                        if sid != &act.session_id {
                            return;
                        }
                    }
                    act.phone_finished = true;
                    act.phone_unavailable = true;
                    if act.mode == "phone" {
                        act.completed = true;
                        g.state = "error".to_string();
                        g.last_error = Some(message.unwrap_or_else(|| {
                            "Phone mic unavailable (grant Microphone permission on Phone)".into()
                        }));
                        g.active = None;
                        g.active_mic = None;
                        return;
                    }
                    act.session_id.clone()
                };
                self.evaluate_session(&sid_to_eval, &device_id, &outbound_tx, &adb_tx)
                    .await;
            }
            _ => {}
        }
    }

    async fn evaluate_session(
        self: &Arc<Self>,
        session_id: &str,
        device_id: &str,
        outbound_tx: &broadcast::Sender<String>,
        adb_tx: &mpsc::UnboundedSender<DeviceCommand>,
    ) {
        enum Decision {
            Wait,
            UsePhone(String),
            TranscribePc { pcm: Vec<u8>, lang: String },
            Fail(String),
        }

        let decision = {
            let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
            let Some(ref mut act) = g.active else {
                return;
            };
            if act.session_id != session_id || act.completed {
                return;
            }

            let phone_has_text = act.phone_query.is_some();

            if act.mode == "auto" && act.phone_finished && phone_has_text {
                let pc_still_active = !act.pc_finished;
                let phone_pk = act.phone_peak_dbfs.unwrap_or(-22.0);
                let pc_pk = act.pc_peak_dbfs.unwrap_or(-90.0);

                // If Phone isn't clearly beaten by an already-loud PC mic, submit Phone right away!
                if !pc_still_active || (pc_pk <= -30.0 || pc_pk < phone_pk + 5.0) {
                    let chosen = pick_closest_mic(
                        act.pc_peak_dbfs,
                        act.phone_peak_dbfs,
                        true,
                        &act.mode,
                    );
                    if chosen == "phone" {
                        act.cancel_pc.store(true, Ordering::SeqCst);
                        act.completed = true;
                        let q = act.phone_query.take().unwrap_or_default();
                        g.active = None;
                        Decision::UsePhone(q)
                    } else {
                        act.stop_pc.store(true, Ordering::SeqCst);
                        Decision::Wait
                    }
                } else {
                    // PC is hearing much louder audio right now — finish capturing PC utterance
                    Decision::Wait
                }
            } else if act.phone_finished && act.pc_finished {
                let chosen = pick_closest_mic(
                    act.pc_peak_dbfs,
                    act.phone_peak_dbfs,
                    phone_has_text,
                    &act.mode,
                );
                if chosen == "pc" {
                    if let Some(pcm) = act.pc_pcm.take() {
                        if !pcm.is_empty() && act.pc_peak_dbfs.unwrap_or(-90.0) > -38.0 {
                            let lang = act.language.clone();
                            g.state = "transcribing".to_string();
                            g.active_mic = Some("pc".to_string());
                            Decision::TranscribePc { pcm, lang }
                        } else if let Some(q) = act.phone_query.take() {
                            act.completed = true;
                            g.active = None;
                            Decision::UsePhone(q)
                        } else {
                            act.completed = true;
                            g.active = None;
                            Decision::Fail("No speech heard on closest microphone".into())
                        }
                    } else if let Some(q) = act.phone_query.take() {
                        act.completed = true;
                        g.active = None;
                        Decision::UsePhone(q)
                    } else {
                        act.completed = true;
                        let err = act
                            .pc_error
                            .clone()
                            .unwrap_or_else(|| "PC mic capture failed".into());
                        g.active = None;
                        Decision::Fail(err)
                    }
                } else if let Some(q) = act.phone_query.take() {
                    act.completed = true;
                    g.active = None;
                    Decision::UsePhone(q)
                } else {
                    act.completed = true;
                    let err = if act.phone_unavailable {
                        "Phone & PC microphones heard no speech".into()
                    } else {
                        "No speech recognized".into()
                    };
                    g.active = None;
                    Decision::Fail(err)
                }
            } else {
                Decision::Wait
            }
        };

        match decision {
            Decision::Wait => {}
            Decision::UsePhone(query) => {
                // Stop phone recognizer if still open & execute search
                let stop_env = WireEnvelope::new(
                    device_id.to_string(),
                    EcosystemEvent::TvVoiceSearch {
                        action: "stop".to_string(),
                        session_id: Some(session_id.to_string()),
                        query: None,
                        language: None,
                        mic_source: Some("phone".to_string()),
                        rms_db: None,
                        audio_pcm_b64: None,
                        sample_rate: None,
                        app_hint: None,
                        message: None,
                    },
                );
                if let Ok(json) = serde_json::to_string(&stop_env) {
                    let _ = outbound_tx.send(json);
                }
                let _ = self.finish_and_search(&query, "phone", None, adb_tx).await;
            }
            Decision::TranscribePc { pcm, lang } => {
                // Stop phone recognizer cleanly while Phone (or local STT) transcribes PC PCM
                let stop_env = WireEnvelope::new(
                    device_id.to_string(),
                    EcosystemEvent::TvVoiceSearch {
                        action: "stop".to_string(),
                        session_id: Some(session_id.to_string()),
                        query: None,
                        language: None,
                        mic_source: Some("pc".to_string()),
                        rms_db: None,
                        audio_pcm_b64: None,
                        sample_rate: None,
                        app_hint: None,
                        message: None,
                    },
                );
                if let Ok(json) = serde_json::to_string(&stop_env) {
                    let _ = outbound_tx.send(json);
                }

                if let Some(ref stt_bin) = self.local_stt_engine {
                    let bin = stt_bin.clone();
                    let lang_c = lang.clone();
                    let pcm_c = pcm.clone();
                    if let Ok(Ok(txt)) = tokio::task::spawn_blocking(move || {
                        run_local_stt_cli(&bin, &pcm_c, &lang_c)
                    })
                    .await
                    {
                        let clean = sanitize_query(&txt);
                        if !clean.is_empty() {
                            {
                                let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
                                if let Some(ref mut act) = g.active {
                                    act.completed = true;
                                }
                                g.active = None;
                            }
                            let _ = self.finish_and_search(&clean, "pc", None, adb_tx).await;
                            return;
                        }
                    }
                }

                // Offload PC close-mic PCM transcription to paired Phone's SpeechRecognizer!
                if outbound_tx.receiver_count() == 0 {
                    let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
                    g.state = "error".to_string();
                    g.active = None;
                    g.active_mic = None;
                    g.last_error = Some(
                        "Connect your Phone (or install whisper-cli locally) to transcribe PC mic speech"
                            .into(),
                    );
                    return;
                }

                let capped = if pcm.len() > MAX_VOICE_PCM_BYTES {
                    &pcm[..MAX_VOICE_PCM_BYTES]
                } else {
                    &pcm[..]
                };
                let b64 = BASE64.encode(capped);
                let tx_env = WireEnvelope::new(
                    device_id.to_string(),
                    EcosystemEvent::TvVoiceSearch {
                        action: "transcribe_pcm".to_string(),
                        session_id: Some(session_id.to_string()),
                        query: None,
                        language: Some(lang),
                        mic_source: Some("pc".to_string()),
                        rms_db: None,
                        audio_pcm_b64: Some(b64),
                        sample_rate: Some(VOICE_SAMPLE_RATE),
                        app_hint: None,
                        message: None,
                    },
                );
                if let Ok(json) = serde_json::to_string(&tx_env) {
                    let _ = outbound_tx.send(json);
                }

                // Timeout guard so session never stays stuck in "transcribing"
                let mgr_timeout = Arc::clone(self);
                let sid_timeout = session_id.to_string();
                let adb_timeout = adb_tx.clone();
                spawn_voice_task(async move {
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    let fallback = {
                        let mut g = mgr_timeout.inner.lock().expect("tv_voice mutex poisoned");
                        let Some(ref mut act) = g.active else {
                            return;
                        };
                        if act.session_id != sid_timeout || act.completed {
                            return;
                        }
                        act.completed = true;
                        let fb = act.phone_query.take();
                        if fb.is_none() {
                            g.state = "error".to_string();
                            g.active_mic = None;
                            g.last_error = Some("Timed out waiting for PC mic transcription".into());
                        }
                        g.active = None;
                        fb
                    };
                    if let Some(q) = fallback {
                        let _ = mgr_timeout
                            .finish_and_search(&q, "phone", None, &adb_timeout)
                            .await;
                    }
                });
            }
            Decision::Fail(reason) => {
                let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
                g.state = "error".to_string();
                g.active_mic = None;
                g.last_error = Some(reason);
            }
        }
    }

    pub async fn submit_direct_query(
        self: &Arc<Self>,
        query: &str,
        app_hint: Option<&str>,
        mic_source: &str,
        adb_tx: &mpsc::UnboundedSender<DeviceCommand>,
    ) -> Result<String, String> {
        let clean = sanitize_query(query);
        if clean.is_empty() {
            return Err("Empty voice search query".into());
        }
        self.finish_and_search(&clean, mic_source, app_hint, adb_tx)
            .await
    }

    async fn finish_and_search(
        self: &Arc<Self>,
        query: &str,
        mic_source: &str,
        app_hint: Option<&str>,
        adb_tx: &mpsc::UnboundedSender<DeviceCommand>,
    ) -> Result<String, String> {
        {
            let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
            g.state = "searching".to_string();
            g.active_mic = Some(mic_source.to_string());
            g.partial_transcript = query.to_string();
            g.last_query = Some(query.to_string());
            g.last_error = None;
            g.last_submit_at = Some(Instant::now());
            g.active = None;
        }

        let q_owned = query.to_string();
        let hint_owned = app_hint.map(str::to_string);
        let adb_c = adb_tx.clone();
        let res = tokio::task::spawn_blocking(move || {
            tv_adb_bridge::execute_tv_voice_search(&q_owned, hint_owned.as_deref(), &adb_c)
        })
        .await
        .map_err(|e| format!("TV search failed: {}", e))?;

        {
            let mut g = self.inner.lock().expect("tv_voice mutex poisoned");
            match &res {
                Ok(_) => {
                    g.state = "idle".to_string();
                    g.last_submit_at = Some(Instant::now());
                }
                Err(e) => {
                    g.state = "error".to_string();
                    g.last_error = Some(e.clone());
                }
            }
        }

        res
    }
}

fn record_pc_mic_utterance<F: FnMut(f32)>(
    cancel: Arc<AtomicBool>,
    stop_early: Arc<AtomicBool>,
    mut on_rms: F,
) -> Result<(Vec<u8>, f32), String> {
    let tool = detect_pc_mic_tool().ok_or_else(|| "No parec or pw-record found".to_string())?;
    let mut cmd = if tool == "parec" {
        let mut c = Command::new("parec");
        c.args(["--rate=16000", "--channels=1", "--format=s16le", "--latency-msec=40"]);
        c
    } else {
        let mut c = Command::new("pw-record");
        c.args(["--rate=16000", "--channels=1", "--format=s16", "--raw", "-"]);
        c
    };

    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to start {} capture: {}", tool, e))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Missing audio stdout".to_string())?;

    let mut buffer = Vec::with_capacity(MAX_VOICE_PCM_BYTES);
    let mut chunk = [0u8; 1600]; // 50ms at 16 kHz mono s16le
    let mut peak_db = -90.0_f32;
    let mut heard_speech = false;
    let mut silent_frames = 0_u32;
    let start = Instant::now();

    loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok((Vec::new(), peak_db));
        }
        if stop_early.load(Ordering::SeqCst) || buffer.len() >= MAX_VOICE_PCM_BYTES {
            break;
        }
        match stdout.read_exact(&mut chunk) {
            Ok(()) => {
                buffer.extend_from_slice(&chunk);
                let db = compute_pcm_s16le_dbfs(&chunk);
                if db > peak_db {
                    peak_db = db;
                }
                on_rms(db);

                if db > -38.0 {
                    heard_speech = true;
                    silent_frames = 0;
                } else if heard_speech {
                    silent_frames += 1;
                    if silent_frames >= 24 && buffer.len() >= 16_000 {
                        break; // 1.2s trailing silence after speech
                    }
                } else if start.elapsed() > Duration::from_secs(4) {
                    break; // No speech onset within 4s
                }
            }
            Err(_) => break,
        }
    }

    let _ = child.kill();
    let _ = child.wait();
    Ok((buffer, peak_db))
}

fn run_local_stt_cli(bin: &str, pcm: &[u8], lang: &str) -> Result<String, String> {
    let wav_path = std::env::temp_dir().join(format!("ecosystem_voice_{}.wav", Uuid::new_v4()));
    write_wav_16k_mono(&wav_path, pcm)?;
    let out = if bin == "whisper-cli" {
        let mut args = vec![wav_path.to_str().unwrap_or(""), "--no-timestamps"];
        if lang != "auto" {
            args.push("-l");
            args.push(lang);
        }
        Command::new(bin).args(args).output()
    } else {
        Command::new(bin)
            .args([wav_path.to_str().unwrap_or("")])
            .output()
    };
    let _ = std::fs::remove_file(&wav_path);
    let output = out.map_err(|e| format!("Local STT failed: {}", e))?;
    if !output.status.success() {
        return Err(format!("Local STT exited with {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn write_wav_16k_mono(path: &std::path::Path, pcm: &[u8]) -> Result<(), String> {
    let data_len = pcm.len() as u32;
    let riff_len = 36_u32.saturating_add(data_len);
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_len.to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&VOICE_SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(VOICE_SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    std::fs::write(path, &wav).map_err(|e| format!("Write WAV error: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_pcm_dbfs_for_silence_and_loud_tone() {
        let silence = vec![0_u8; 640];
        assert_eq!(compute_pcm_s16le_dbfs(&silence), -90.0);

        let mut loud = Vec::with_capacity(640);
        for i in 0..320 {
            let sample: i16 = if i % 2 == 0 { 16384 } else { -16384 };
            loud.extend_from_slice(&sample.to_le_bytes());
        }
        let db = compute_pcm_s16le_dbfs(&loud);
        assert!(db > -7.0 && db < -5.5, "expected ~-6 dBFS, got {}", db);
    }

    #[test]
    fn closest_mic_arbiter_prefers_closer_speaker_and_phone_on_ties() {
        // Explicit overrides
        assert_eq!(pick_closest_mic(Some(-10.0), Some(-50.0), true, "phone"), "phone");
        assert_eq!(pick_closest_mic(Some(-50.0), Some(-10.0), true, "pc"), "pc");

        // Phone held close vs distant PC
        assert_eq!(pick_closest_mic(Some(-42.0), Some(-18.0), true, "auto"), "phone");

        // Nearly equal loudness -> Phone wins (on-device Google STT is instant)
        assert_eq!(pick_closest_mic(Some(-20.0), Some(-22.0), true, "auto"), "phone");

        // User speaking directly into PC mic while phone sits across the room -> PC wins
        assert_eq!(pick_closest_mic(Some(-14.0), Some(-36.0), true, "auto"), "pc");

        // Phone silent/unavailable while PC hears speech -> PC wins
        assert_eq!(pick_closest_mic(Some(-24.0), None, false, "auto"), "pc");
    }

    #[test]
    fn percent_encode_and_shell_single_quote_handle_arabic_and_metacharacters() {
        let q = "فيلم وثائقي; rm -rf / & 'hello'";
        let enc = percent_encode_query(q);
        assert!(!enc.contains(' '), "spaces must be encoded");
        assert!(!enc.contains(';'));
        assert!(!enc.contains('\''));
        assert!(enc.contains("%D9%81"));

        let quoted = shell_single_quote("foo'\nbar\0;baz");
        assert!(!quoted.contains('\n'));
        assert!(!quoted.contains('\0'));
        assert!(quoted.starts_with('\''));
        assert!(quoted.ends_with('\''));
    }

    #[test]
    fn builds_app_specific_tv_search_plans() {
        assert_eq!(
            build_tv_search_plan("com.google.android.youtube.tv", true, "lofi beats"),
            TvSearchAction::FastInputTypeAndEnter("lofi beats".into())
        );

        assert_eq!(
            build_tv_search_plan("com.google.android.youtube.tv", false, "عالم الحيوان"),
            TvSearchAction::ViewUrl {
                url: "https://www.youtube.com/results?search_query=%D8%B9%D8%A7%D9%84%D9%85%20%D8%A7%D9%84%D8%AD%D9%8A%D9%88%D8%A7%D9%86".into(),
                package: "com.google.android.youtube.tv".into(),
            }
        );

        assert_eq!(
            build_tv_search_plan("com.spotify.tv.android", false, "daft punk"),
            TvSearchAction::ViewUrl {
                url: "spotify:search:daft%20punk".into(),
                package: "com.spotify.tv.android".into(),
            }
        );

        assert_eq!(
            build_tv_search_plan("com.netflix.ninja", false, "dark"),
            TvSearchAction::ViewUrl {
                url: "https://www.netflix.com/search?q=dark".into(),
                package: "com.netflix.ninja".into(),
            }
        );

        assert_eq!(
            build_tv_search_plan("com.stremio.one", false, "interstellar"),
            TvSearchAction::ViewUrl {
                url: "stremio:///search?search=interstellar".into(),
                package: "com.stremio.one".into(),
            }
        );

        assert_eq!(
            build_tv_search_plan("com.android.vending", false, "vlc media player"),
            TvSearchAction::ViewUrl {
                url: "market://search?q=vlc%20media%20player".into(),
                package: "com.android.vending".into(),
            }
        );

        assert_eq!(
            build_tv_search_plan("com.amazon.amazonvideo.livingroom", false, "reacher"),
            TvSearchAction::ViewUrl {
                url: "https://app.primevideo.com/search?phrase=reacher".into(),
                package: "com.amazon.amazonvideo.livingroom".into(),
            }
        );

        assert_eq!(
            build_tv_search_plan("com.android.tv.launcher", false, "weather today"),
            TvSearchAction::KatnissGlobalSearch("weather today".into())
        );
    }

    #[test]
    fn detects_tv_voice_prompt_from_katniss_focus_or_recording_monitor() {
        assert!(detect_tv_voice_prompt_active(
            "  mCurrentFocus=Window{123 u0 com.google.android.katniss/.AssistActivity}",
            ""
        ));
        assert!(!detect_tv_voice_prompt_active(
            "  mCurrentFocus=Window{123 u0 com.google.android.youtube.tv/.MainActivity}",
            ""
        ));
        assert!(detect_tv_voice_prompt_active(
            "  mCurrentFocus=Window{123 u0 com.google.android.youtube.tv/.MainActivity}",
            "03-01 (rec) start client=com.google.android.youtube.tv"
        ));
        assert!(!detect_tv_voice_prompt_active(
            "  mCurrentFocus=Window{123 u0 com.google.android.youtube.tv/.MainActivity}",
            "03-01 (rec) start client=com.google.android.youtube.tv\n03-02 (rec) stop client=com.google.android.youtube.tv"
        ));
    }

    #[test]
    fn defaults_require_opt_in_for_auto_detect_and_pc_mic() {
        let mgr = TvVoiceManager::new();
        let st = mgr.status();
        assert!(!st.auto_detect_tv);
        assert!(!st.pc_mic_consent);
        assert!(!st.pc_mic_recording);
        assert_eq!(st.mic_mode, "phone");
        assert!(!mgr.should_auto_detect());
    }

    #[tokio::test]
    async fn pc_mic_gate_blocks_without_consent_or_mic_permission() {
        assert!(!can_use_pc_mic("pc", true, false, true));
        assert!(!can_use_pc_mic("pc", true, true, false));
        assert!(!can_use_pc_mic("auto", true, false, true));
        assert!(!can_use_pc_mic("auto", true, true, false));
        assert!(!can_use_pc_mic("phone", true, true, true));
        assert!(can_use_pc_mic("pc", true, true, true));
        assert!(can_use_pc_mic("auto", true, true, true));

        let mgr = Arc::new(TvVoiceManager::new());
        let (out_tx, mut out_rx) = broadcast::channel(8);
        let (adb_tx, _adb_rx) = mpsc::unbounded_channel();

        // Explicit PC mode without consent or caller permission must fail closed without emitting listen
        let st_err = mgr.start_session(
            "pc-1".into(),
            Some("pc".into()),
            None,
            "phone_ui",
            false,
            out_tx.clone(),
            adb_tx.clone(),
        );
        assert_eq!(st_err.state, "error");
        assert!(!st_err.pc_mic_recording);
        assert!(st_err.last_error.is_some());
        assert!(out_rx.try_recv().is_err());

        // Auto mode without caller mic permission downgrades safely to Phone-only
        let st_auto = mgr.start_session(
            "pc-1".into(),
            Some("auto".into()),
            None,
            "phone_ui",
            false,
            out_tx.clone(),
            adb_tx.clone(),
        );
        assert_eq!(st_auto.state, "listening");
        assert_eq!(st_auto.active_mic.as_deref(), Some("phone"));
        assert!(!st_auto.pc_mic_recording);

        mgr.stop_session("pc-1".into(), out_tx);
    }

    #[test]
    fn spawn_voice_task_works_without_current_tokio_reactor() {
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_voice_task(async move {
            let _ = tx.send(true);
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)), Ok(true));
    }
}
