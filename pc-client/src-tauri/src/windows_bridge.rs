//! Windows native CoreAudio (WASAPI) + System Media Transport Controls (SMTC) bridge.

pub fn clamp_scalar_volume(level: f32) -> f32 {
    if level.is_nan() {
        return 0.5;
    }
    level.clamp(0.0, 1.0)
}

pub fn step_scalar_volume(current: f32, delta: f32) -> f32 {
    clamp_scalar_volume(current + delta)
}

pub fn map_smtc_status(code: i32) -> &'static str {
    match code {
        4 => "playing", // GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing
        5 => "paused",  // GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused
        _ => "stopped",
    }
}

pub fn friendly_windows_app_id(aumid: &str) -> String {
    let trimmed = aumid.trim();
    if trimmed.is_empty() {
        return "Windows Media".to_string();
    }
    let tail = trimmed.split('!').last().unwrap_or(trimmed);
    let stem = tail.strip_suffix(".exe").unwrap_or(tail);
    let clean = stem.rsplit('.').next().unwrap_or(stem);
    if clean.is_empty() {
        "Windows Media".to_string()
    } else {
        clean.to_string()
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::broadcast;
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;

    use crate::mpris_bridge::MediaStateInfo;
    use crate::protocol::{EcosystemEvent, WireEnvelope};

    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init() -> Result<Self, String> {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_ok() {
                Ok(Self { should_uninit: true })
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self {
                    should_uninit: false,
                })
            } else {
                Err(format!("CoInitializeEx failed: {:?}", hr))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn default_endpoint_volume() -> Result<IAudioEndpointVolume, String> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("MMDeviceEnumerator failed: {}", e))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|e| format!("GetDefaultAudioEndpoint failed: {}", e))?;
            device
                .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                .map_err(|e| format!("Activate IAudioEndpointVolume failed: {}", e))
        }
    }

    pub fn query_master_volume() -> Option<f32> {
        let _com = ComGuard::init().ok()?;
        let ep = default_endpoint_volume().ok()?;
        let level = unsafe { ep.GetMasterVolumeLevelScalar().ok()? };
        Some(clamp_scalar_volume(level))
    }

    pub fn query_master_mute() -> Option<bool> {
        let _com = ComGuard::init().ok()?;
        let ep = default_endpoint_volume().ok()?;
        let muted = unsafe { ep.GetMute().ok()? };
        Some(muted.as_bool())
    }

    pub fn set_master_volume(level: f32) -> Result<(), String> {
        let _com = ComGuard::init()?;
        let ep = default_endpoint_volume()?;
        let clamped = clamp_scalar_volume(level);
        unsafe {
            ep.SetMasterVolumeLevelScalar(clamped, std::ptr::null())
                .map_err(|e| format!("SetMasterVolumeLevelScalar failed: {}", e))
        }
    }

    pub fn toggle_master_mute() -> Result<(), String> {
        let _com = ComGuard::init()?;
        let ep = default_endpoint_volume()?;
        unsafe {
            let muted = ep
                .GetMute()
                .map_err(|e| format!("GetMute failed: {}", e))?;
            ep.SetMute(!muted.as_bool(), std::ptr::null())
                .map_err(|e| format!("SetMute failed: {}", e))
        }
    }

    pub fn adjust_master_volume(delta: f32) -> Result<(), String> {
        let _com = ComGuard::init()?;
        let ep = default_endpoint_volume()?;
        unsafe {
            let cur = ep
                .GetMasterVolumeLevelScalar()
                .map_err(|e| format!("GetMasterVolumeLevelScalar failed: {}", e))?;
            let next = step_scalar_volume(cur, delta);
            ep.SetMasterVolumeLevelScalar(next, std::ptr::null())
                .map_err(|e| format!("SetMasterVolumeLevelScalar failed: {}", e))
        }
    }

    fn current_smtc_session(
    ) -> Result<windows::Media::Control::GlobalSystemMediaTransportControlsSession, String> {
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .map_err(|e| format!("SMTC RequestAsync failed: {}", e))?
            .get()
            .map_err(|e| format!("SMTC manager await failed: {}", e))?;
        manager
            .GetCurrentSession()
            .map_err(|e| format!("No active SMTC session: {}", e))
    }

    pub fn handle_media_control(
        action: &str,
        volume: Option<f32>,
        position_ms: Option<u64>,
    ) -> Result<(), String> {
        match action {
            "volume_up" => adjust_master_volume(0.05),
            "volume_down" => adjust_master_volume(-0.05),
            "volume_mute" => toggle_master_mute(),
            "set_volume" => set_master_volume(volume.unwrap_or(0.5)),
            "seek" => {
                let ms = position_ms.ok_or_else(|| "Missing position_ms for seek".to_string())?;
                let sess = current_smtc_session()?;
                let ticks = (ms as i64).saturating_mul(10_000);
                sess.TryChangePlaybackPositionAsync(ticks)
                    .map_err(|e| format!("SMTC TryChangePlaybackPositionAsync failed: {}", e))?
                    .get()
                    .map_err(|e| format!("SMTC TryChangePlaybackPositionAsync get failed: {}", e))?;
                Ok(())
            }
            "play_pause" => {
                let sess = current_smtc_session()?;
                sess.TryTogglePlayPauseAsync()
                    .map_err(|e| format!("SMTC TryTogglePlayPauseAsync failed: {}", e))?
                    .get()
                    .map_err(|e| format!("SMTC TryTogglePlayPauseAsync get failed: {}", e))?;
                Ok(())
            }
            "play" => {
                let sess = current_smtc_session()?;
                sess.TryPlayAsync()
                    .map_err(|e| format!("SMTC TryPlayAsync failed: {}", e))?
                    .get()
                    .map_err(|e| format!("SMTC TryPlayAsync get failed: {}", e))?;
                Ok(())
            }
            "pause" => {
                let sess = current_smtc_session()?;
                sess.TryPauseAsync()
                    .map_err(|e| format!("SMTC TryPauseAsync failed: {}", e))?
                    .get()
                    .map_err(|e| format!("SMTC TryPauseAsync get failed: {}", e))?;
                Ok(())
            }
            "stop" => {
                let sess = current_smtc_session()?;
                sess.TryStopAsync()
                    .map_err(|e| format!("SMTC TryStopAsync failed: {}", e))?
                    .get()
                    .map_err(|e| format!("SMTC TryStopAsync get failed: {}", e))?;
                Ok(())
            }
            "next" => {
                let sess = current_smtc_session()?;
                sess.TrySkipNextAsync()
                    .map_err(|e| format!("SMTC TrySkipNextAsync failed: {}", e))?
                    .get()
                    .map_err(|e| format!("SMTC TrySkipNextAsync get failed: {}", e))?;
                Ok(())
            }
            "previous" => {
                let sess = current_smtc_session()?;
                sess.TrySkipPreviousAsync()
                    .map_err(|e| format!("SMTC TrySkipPreviousAsync failed: {}", e))?
                    .get()
                    .map_err(|e| format!("SMTC TrySkipPreviousAsync get failed: {}", e))?;
                Ok(())
            }
            other => Err(format!("Unsupported Windows media_control action: {}", other)),
        }
    }

    pub fn query_current_media() -> Option<MediaStateInfo> {
        let volume = query_master_volume();
        let muted = query_master_mute();

        if let Ok(sess) = current_smtc_session() {
            let pb_status = sess
                .GetPlaybackInfo()
                .ok()
                .and_then(|info| info.PlaybackStatus().ok())
                .map(|s| map_smtc_status(s.0))
                .unwrap_or("stopped")
                .to_string();

            let props = sess
                .TryGetMediaPropertiesAsync()
                .ok()
                .and_then(|op| op.get().ok());

            let title = props
                .as_ref()
                .and_then(|p| p.Title().ok())
                .map(|h| h.to_string_lossy().trim().to_string())
                .unwrap_or_default();
            let artist = props
                .as_ref()
                .and_then(|p| p.Artist().ok())
                .map(|h| h.to_string_lossy().trim().to_string())
                .filter(|s| !s.is_empty());
            let album = props
                .as_ref()
                .and_then(|p| p.AlbumTitle().ok())
                .map(|h| h.to_string_lossy().trim().to_string())
                .filter(|s| !s.is_empty());
            let aumid = sess
                .SourceAppUserModelId()
                .ok()
                .map(|h| h.to_string_lossy())
                .unwrap_or_default();
            let player = friendly_windows_app_id(&aumid);

            if !title.is_empty() || pb_status != "stopped" {
                return Some(MediaStateInfo {
                    player,
                    status: pb_status,
                    title: if title.is_empty() {
                        "Unknown track".to_string()
                    } else {
                        title
                    },
                    artist,
                    album,
                    volume,
                    muted,
                    position_ms: None,
                    duration_ms: None,
                    can_seek: None,
                    url: None,
                    can_next: true,
                    can_prev: true,
                });
            }
        }

        volume.map(|vol| MediaStateInfo {
            player: "System Audio".to_string(),
            status: "stopped".to_string(),
            title: String::new(),
            artist: None,
            album: None,
            volume: Some(vol),
            muted,
            position_ms: None,
            duration_ms: None,
            can_seek: Some(false),
            url: None,
            can_next: false,
            can_prev: false,
        })
    }

    pub async fn start_windows_media_watcher(
        device_id: String,
        current_media: Arc<Mutex<Option<MediaStateInfo>>>,
        outbound_tx: broadcast::Sender<String>,
    ) {
        let mut last_state: Option<MediaStateInfo> = None;
        let mut interval = tokio::time::interval(Duration::from_millis(1200));

        loop {
            interval.tick().await;
            let queried = tokio::task::spawn_blocking(query_current_media)
                .await
                .ok()
                .flatten();

            if queried == last_state {
                continue;
            }
            last_state = queried.clone();

            if let Ok(mut guard) = current_media.lock() {
                *guard = queried.clone();
            }

            let Some(info) = queried else {
                continue;
            };

            let envelope = WireEnvelope::new(
                device_id.clone(),
                EcosystemEvent::MediaState {
                    player: info.player,
                    status: info.status,
                    title: info.title,
                    artist: info.artist,
                    album: info.album,
                    volume: info.volume,
                    can_next: Some(info.can_next),
                    can_prev: Some(info.can_prev),
                    target: Some("pc".to_string()),
                    package_name: None,
                    position_ms: info.position_ms,
                    duration_ms: info.duration_ms,
                    can_seek: info.can_seek,
                    muted: info.muted,
                    url: info.url,
                },
            );
            if let Ok(serialized) = serde_json::to_string(&envelope) {
                let _ = outbound_tx.send(serialized);
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub use imp::{
    adjust_master_volume, handle_media_control, query_current_media, query_master_mute,
    query_master_volume, set_master_volume, start_windows_media_watcher, toggle_master_mute,
};

#[cfg(not(target_os = "windows"))]
pub fn query_master_volume() -> Option<f32> {
    None
}

#[cfg(not(target_os = "windows"))]
pub fn query_master_mute() -> Option<bool> {
    None
}

#[cfg(not(target_os = "windows"))]
pub fn set_master_volume(_level: f32) -> Result<(), String> {
    Err("Windows CoreAudio is only supported on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_volume_and_smtc_helpers_handle_bounds_and_app_ids() {
        assert_eq!(clamp_scalar_volume(-0.25), 0.0);
        assert_eq!(clamp_scalar_volume(1.8), 1.0);
        assert_eq!(clamp_scalar_volume(f32::NAN), 0.5);
        assert!((step_scalar_volume(0.95, 0.1) - 1.0).abs() < 1e-6);
        assert!((step_scalar_volume(0.02, -0.05) - 0.0).abs() < 1e-6);

        assert_eq!(map_smtc_status(4), "playing");
        assert_eq!(map_smtc_status(5), "paused");
        assert_eq!(map_smtc_status(0), "stopped");

        assert_eq!(friendly_windows_app_id("Spotify.exe"), "Spotify");
        assert_eq!(
            friendly_windows_app_id("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"),
            "ZuneMusic"
        );
        assert_eq!(friendly_windows_app_id(""), "Windows Media");
    }
}
