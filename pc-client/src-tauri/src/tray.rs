use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    App, Manager,
};

use crate::audio_bridge;
use crate::mic_bridge;
use crate::network_listener::SessionCapability;
use crate::pairing::DEFAULT_PAIRING_WINDOW_SECS;
use crate::protocol::{EcosystemEvent, WireEnvelope};
use crate::AppContext;

pub fn setup_tray(app: &App) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show", "Toggle Control Center", true, None::<&str>)?;
    let tv_mouse_item = MenuItem::with_id(
        app,
        "toggle_tv_mouse",
        "Control TV Mouse (Ctrl+Shift+M)",
        true,
        None::<&str>,
    )?;
    let widget_item = MenuItem::with_id(
        app,
        "toggle_widget",
        "Desktop Widget (Ctrl+Shift+E)",
        true,
        None::<&str>,
    )?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let audio_item = MenuItem::with_id(
        app,
        "toggle_audio",
        "Toggle Audio Sink (Ecosystem_Audio)",
        true,
        None::<&str>,
    )?;
    let cam_item = MenuItem::with_id(
        app,
        "toggle_camera",
        "Toggle Continuity Camera",
        true,
        None::<&str>,
    )?;
    let mic_item = MenuItem::with_id(
        app,
        "toggle_mic",
        "Toggle Continuity Mic (Ecosystem_Mic)",
        true,
        None::<&str>,
    )?;
    let stop_voice_mic_item = MenuItem::with_id(
        app,
        "stop_voice_mic",
        "Stop PC Voice Mic",
        true,
        None::<&str>,
    )?;
    let ring_item = MenuItem::with_id(
        app,
        "ring_phone",
        "Find My Phone (Ring)",
        true,
        None::<&str>,
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let pair_item = MenuItem::with_id(
        app,
        "pair",
        "Open 2-Min Pairing Window",
        true,
        None::<&str>,
    )?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit Ecosystem PC", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &tv_mouse_item,
            &widget_item,
            &sep1,
            &audio_item,
            &cam_item,
            &mic_item,
            &stop_voice_mic_item,
            &ring_item,
            &sep2,
            &pair_item,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Ecosystem PC Hub (Continuity Active • Port 8900)")
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                let app = tray.app_handle();
                crate::toggle_main_popover_at_rect(app, Some(rect));
            }
        })
        .on_menu_event(|app, event| {
            let ctx = app.state::<AppContext>();
            match event.id.as_ref() {
                "show" => {
                    crate::toggle_main_popover_internal(app);
                }
                "toggle_tv_mouse" => {
                    crate::toggle_tv_mouse_overlay_internal(app);
                }
                "toggle_widget" => {
                    crate::toggle_desktop_widget_internal(app);
                }
                "toggle_audio" => {
                    let active = ctx.service_state.audio.status().active;
                    let action = if active {
                        ctx.service_state
                            .session_grants
                            .revoke(SessionCapability::Audio);
                        ctx.service_state.audio.stop();
                        Some("stop")
                    } else {
                        match ctx
                            .service_state
                            .resolve_session_target(None, Some("phone"))
                        {
                            Ok(peer_id) => {
                                if let Err(e) =
                                    ctx.service_state.audio.start(Some("phone".to_string()))
                                {
                                    eprintln!("[Ecosystem][Tray] Audio sink start failed: {}", e);
                                    None
                                } else {
                                    ctx.service_state
                                        .session_grants
                                        .grant(SessionCapability::Audio, &peer_id);
                                    Some("start")
                                }
                            }
                            Err(msg) => {
                                eprintln!("[Ecosystem][Tray] Audio toggle blocked: {}", msg);
                                None
                            }
                        }
                    };
                    if let Some(action) = action {
                        let env = WireEnvelope::new(
                            ctx.device_id.clone(),
                            EcosystemEvent::AudioStreamControl {
                                action: action.to_string(),
                                sample_rate: audio_bridge::AUDIO_SAMPLE_RATE,
                                channels: audio_bridge::AUDIO_CHANNELS,
                                encoding: "pcm_s16le".to_string(),
                                target: if action == "start" {
                                    Some("phone".to_string())
                                } else {
                                    None
                                },
                            },
                        );
                        if let Ok(j) = serde_json::to_string(&env) {
                            let _ = ctx.outbound_tx.send(j);
                        }
                    }
                }
                "toggle_camera" => {
                    let active = ctx.service_state.camera.status().active;
                    let facing = ctx.service_state.camera.current_facing();
                    let action = if active {
                        ctx.service_state
                            .session_grants
                            .revoke(SessionCapability::Camera);
                        ctx.service_state.camera.end_incoming_stream();
                        Some("stop")
                    } else {
                        match ctx
                            .service_state
                            .resolve_session_target(None, Some("phone"))
                        {
                            Ok(peer_id) => {
                                ctx.service_state
                                    .session_grants
                                    .grant(SessionCapability::Camera, &peer_id);
                                Some("start")
                            }
                            Err(msg) => {
                                eprintln!("[Ecosystem][Tray] Camera toggle blocked: {}", msg);
                                None
                            }
                        }
                    };
                    if let Some(action) = action {
                        let env = WireEnvelope::new(
                            ctx.device_id.clone(),
                            EcosystemEvent::CameraStreamControl {
                                action: action.to_string(),
                                width: 1280,
                                height: 720,
                                fps: 30,
                                facing,
                                encoding: "mjpeg".to_string(),
                            },
                        );
                        if let Ok(j) = serde_json::to_string(&env) {
                            let _ = ctx.outbound_tx.send(j);
                        }
                    }
                }
                "toggle_mic" => {
                    let active = ctx.service_state.mic.status().active;
                    let action = if active {
                        ctx.service_state
                            .session_grants
                            .revoke(SessionCapability::Mic);
                        ctx.service_state.mic.end_incoming_stream();
                        Some("stop")
                    } else {
                        match ctx
                            .service_state
                            .resolve_session_target(None, Some("phone"))
                        {
                            Ok(peer_id) => {
                                ctx.service_state
                                    .session_grants
                                    .grant(SessionCapability::Mic, &peer_id);
                                Some("start")
                            }
                            Err(msg) => {
                                eprintln!("[Ecosystem][Tray] Mic toggle blocked: {}", msg);
                                None
                            }
                        }
                    };
                    if let Some(action) = action {
                        let env = WireEnvelope::new(
                            ctx.device_id.clone(),
                            EcosystemEvent::MicStreamControl {
                                action: action.to_string(),
                                sample_rate: mic_bridge::MIC_SAMPLE_RATE,
                                channels: mic_bridge::MIC_CHANNELS,
                                encoding: "pcm_s16le".to_string(),
                            },
                        );
                        if let Ok(j) = serde_json::to_string(&env) {
                            let _ = ctx.outbound_tx.send(j);
                        }
                    }
                }
                "stop_voice_mic" => {
                    ctx.service_state
                        .tv_voice
                        .stop_session(ctx.device_id.clone(), ctx.outbound_tx.clone());
                }
                "ring_phone" => {
                    let env = WireEnvelope::new(
                        ctx.device_id.clone(),
                        EcosystemEvent::FindDevice {
                            action: "ring".to_string(),
                            target: "phone".to_string(),
                            message: Some(format!("Find My Phone from {}", ctx.device_name)),
                        },
                    );
                    if let Ok(j) = serde_json::to_string(&env) {
                        let _ = ctx.outbound_tx.send(j);
                    }
                }
                "pair" => {
                    let _ = ctx.pairing.enable_pairing_mode(DEFAULT_PAIRING_WINDOW_SECS);
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.unminimize();
                        let _ = window.set_focus();
                    }
                }
                "quit" => {
                    app.exit(0);
                }
                _ => {}
            }
        });

    let tray_icon_bytes = include_bytes!("../icons/tray-monochrome.png");
    if let Ok(decoded) = image::load_from_memory(tray_icon_bytes) {
        let rgba = decoded.to_rgba8();
        let (w, h) = rgba.dimensions();
        builder = builder.icon(tauri::image::Image::new_owned(rgba.into_raw(), w, h));
    } else if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    Ok(())
}
