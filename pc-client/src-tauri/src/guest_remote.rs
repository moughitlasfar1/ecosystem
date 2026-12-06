//! Time-limited, approval-gated Guest Browser Web Remote served on `:8901/guest/:token`.
//!
//! Security model:
//! - Disabled by default; explicitly started by the PC owner with a short TTL (default 15 min).
//! - Uses a 256-bit random hex token validated in constant time.
//! - Zero access to clipboard, files, screen, camera, mic, or shell commands: strictly allowlisted
//!   pointer moves/clicks/scrolls and navigation keys only.
//! - Browser join requests enter a pending queue and MUST be approved interactively on the PC
//!   before any `POST /guest/:token/input` returns `200 OK`; subsequent inputs are bound to that
//!   approved client IP address and stop immediately on expiry or instant revoke.

use axum::http::StatusCode;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::pairing::constant_time_str_eq;

pub const DEFAULT_GUEST_TTL_SECS: u64 = 15 * 60;
pub const MIN_GUEST_TTL_SECS: u64 = 60;
pub const MAX_GUEST_TTL_SECS: u64 = 60 * 60;

#[derive(Debug, Clone, PartialEq)]
pub enum GuestInputEvent {
    Move { dx: f32, dy: f32 },
    Click { button: String, state: String },
    Scroll { dx: f32, dy: f32 },
    Key { key: String },
}

pub type GuestInputCallback = Arc<dyn Fn(GuestInputEvent) + Send + Sync>;

#[derive(Debug, Clone, Deserialize)]
pub struct GuestJoinPayload {
    pub guest_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GuestInputPayload {
    pub kind: String,
    pub dx: Option<f32>,
    pub dy: Option<f32>,
    pub button: Option<String>,
    pub state: Option<String>,
    pub key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GuestRemoteStatus {
    pub active: bool,
    pub token: String,
    pub url: String,
    pub remaining_secs: u64,
    pub approved: bool,
    pub pending_approval: bool,
    pub pending_ip: Option<String>,
    pub client_ip: Option<String>,
    pub guest_name: String,
    pub events_count: u64,
}

impl Default for GuestRemoteStatus {
    fn default() -> Self {
        Self {
            active: false,
            token: String::new(),
            url: String::new(),
            remaining_secs: 0,
            approved: false,
            pending_approval: false,
            pending_ip: None,
            client_ip: None,
            guest_name: String::new(),
            events_count: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct GuestSession {
    token: String,
    expires_at: Instant,
    approved: bool,
    pending_approval: bool,
    pending_ip: Option<IpAddr>,
    client_ip: Option<IpAddr>,
    guest_name: String,
    events_count: u64,
}

impl GuestSession {
    fn remaining_secs(&self, now: Instant) -> u64 {
        if now >= self.expires_at {
            0
        } else {
            (self.expires_at - now).as_secs().max(1)
        }
    }

    fn to_status(&self, lan_ip: &str, media_port: u16, now: Instant) -> GuestRemoteStatus {
        let rem = self.remaining_secs(now);
        GuestRemoteStatus {
            active: rem > 0,
            token: self.token.clone(),
            url: format!("http://{}:{}/guest/{}", lan_ip, media_port, self.token),
            remaining_secs: rem,
            approved: self.approved,
            pending_approval: self.pending_approval,
            pending_ip: self.pending_ip.map(|ip| ip.to_string()),
            client_ip: self.client_ip.map(|ip| ip.to_string()),
            guest_name: self.guest_name.clone(),
            events_count: self.events_count,
        }
    }
}

#[derive(Default)]
pub struct GuestRemoteManager {
    session: Mutex<Option<GuestSession>>,
}

fn sanitize_guest_name(raw: Option<String>) -> String {
    let cleaned: String = raw
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(32)
        .collect();
    if cleaned.is_empty() {
        "Guest Browser".to_string()
    } else {
        cleaned
    }
}

fn is_allowed_guest_key(key: &str) -> bool {
    matches!(
        key,
        "Return"
            | "Backspace"
            | "Space"
            | "Escape"
            | "LeftArrow"
            | "RightArrow"
            | "UpArrow"
            | "DownArrow"
            | "MediaPlayPause"
    )
}

impl GuestRemoteManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(&self, lan_ip: &str, media_port: u16, ttl_secs: u64) -> GuestRemoteStatus {
        let mut raw = [0u8; 32];
        OsRng.fill_bytes(&mut raw);
        let token = hex::encode(raw);
        let clamped_ttl = ttl_secs.clamp(MIN_GUEST_TTL_SECS, MAX_GUEST_TTL_SECS);
        let now = Instant::now();
        let sess = GuestSession {
            token,
            expires_at: now + Duration::from_secs(clamped_ttl),
            approved: false,
            pending_approval: false,
            pending_ip: None,
            client_ip: None,
            guest_name: "Guest Browser".to_string(),
            events_count: 0,
        };
        let status = sess.to_status(lan_ip, media_port, now);
        if let Ok(mut guard) = self.session.lock() {
            *guard = Some(sess);
        }
        status
    }

    pub fn status(&self, lan_ip: &str, media_port: u16) -> GuestRemoteStatus {
        let Ok(mut guard) = self.session.lock() else {
            return GuestRemoteStatus::default();
        };
        let now = Instant::now();
        if let Some(ref sess) = *guard {
            if now < sess.expires_at {
                return sess.to_status(lan_ip, media_port, now);
            }
        }
        *guard = None;
        GuestRemoteStatus::default()
    }

    pub fn revoke(&self) {
        if let Ok(mut guard) = self.session.lock() {
            *guard = None;
        }
    }

    pub fn approve(&self, approved: bool, lan_ip: &str, media_port: u16) -> GuestRemoteStatus {
        let Ok(mut guard) = self.session.lock() else {
            return GuestRemoteStatus::default();
        };
        let now = Instant::now();
        let Some(ref mut sess) = *guard else {
            return GuestRemoteStatus::default();
        };
        if now >= sess.expires_at {
            *guard = None;
            return GuestRemoteStatus::default();
        }
        if !approved {
            *guard = None;
            return GuestRemoteStatus::default();
        }
        if let Some(pending) = sess.pending_ip {
            sess.client_ip = Some(pending);
            sess.pending_ip = None;
            sess.pending_approval = false;
            sess.approved = true;
        }
        sess.to_status(lan_ip, media_port, now)
    }

    pub fn is_valid_token(&self, token: &str) -> bool {
        self.public_status_for_token(token).is_ok()
    }

    pub fn public_status_for_token(&self, token: &str) -> Result<(bool, bool, bool, u64), StatusCode> {
        let mut guard = self
            .session
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let now = Instant::now();
        let Some(ref sess) = *guard else {
            return Err(StatusCode::NOT_FOUND);
        };
        if now >= sess.expires_at {
            *guard = None;
            return Err(StatusCode::NOT_FOUND);
        }
        if !constant_time_str_eq(token, &sess.token) {
            return Err(StatusCode::NOT_FOUND);
        }
        Ok((true, sess.approved, sess.pending_approval, sess.remaining_secs(now)))
    }

    pub fn request_join(
        &self,
        token: &str,
        client_ip: IpAddr,
        guest_name: Option<String>,
    ) -> Result<bool, StatusCode> {
        let mut guard = self
            .session
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let now = Instant::now();
        let Some(ref mut sess) = *guard else {
            return Err(StatusCode::NOT_FOUND);
        };
        if now >= sess.expires_at {
            *guard = None;
            return Err(StatusCode::NOT_FOUND);
        }
        if !constant_time_str_eq(token, &sess.token) {
            return Err(StatusCode::NOT_FOUND);
        }
        if sess.approved {
            if sess.client_ip == Some(client_ip) {
                return Ok(true);
            }
            return Err(StatusCode::FORBIDDEN);
        }
        sess.pending_approval = true;
        sess.pending_ip = Some(client_ip);
        sess.guest_name = sanitize_guest_name(guest_name);
        Ok(false)
    }

    pub fn validate_and_authorize_input(
        &self,
        token: &str,
        client_ip: Option<IpAddr>,
        payload: GuestInputPayload,
    ) -> Result<GuestInputEvent, StatusCode> {
        let mut guard = self
            .session
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let now = Instant::now();
        let Some(ref mut sess) = *guard else {
            return Err(StatusCode::NOT_FOUND);
        };
        if now >= sess.expires_at {
            *guard = None;
            return Err(StatusCode::NOT_FOUND);
        }
        if !constant_time_str_eq(token, &sess.token) {
            return Err(StatusCode::NOT_FOUND);
        }
        if !sess.approved || client_ip.is_none() || sess.client_ip != client_ip {
            return Err(StatusCode::FORBIDDEN);
        }

        let ev = match payload.kind.as_str() {
            "move" => {
                let dx = payload.dx.unwrap_or(0.0);
                let dy = payload.dy.unwrap_or(0.0);
                if !dx.is_finite() || !dy.is_finite() {
                    return Err(StatusCode::BAD_REQUEST);
                }
                GuestInputEvent::Move {
                    dx: dx.clamp(-200.0, 200.0),
                    dy: dy.clamp(-200.0, 200.0),
                }
            }
            "click" => {
                let btn = payload.button.unwrap_or_else(|| "left".to_string());
                if !matches!(btn.as_str(), "left" | "right" | "middle") {
                    return Err(StatusCode::BAD_REQUEST);
                }
                let st = payload.state.unwrap_or_else(|| "click".to_string());
                if !matches!(st.as_str(), "click" | "down" | "up") {
                    return Err(StatusCode::BAD_REQUEST);
                }
                GuestInputEvent::Click {
                    button: btn,
                    state: st,
                }
            }
            "scroll" => {
                let dx = payload.dx.unwrap_or(0.0);
                let dy = payload.dy.unwrap_or(0.0);
                if !dx.is_finite() || !dy.is_finite() {
                    return Err(StatusCode::BAD_REQUEST);
                }
                GuestInputEvent::Scroll {
                    dx: dx.clamp(-40.0, 40.0),
                    dy: dy.clamp(-40.0, 40.0),
                }
            }
            "key" => {
                let key = payload.key.unwrap_or_default();
                if !is_allowed_guest_key(&key) {
                    return Err(StatusCode::BAD_REQUEST);
                }
                GuestInputEvent::Key { key }
            }
            _ => return Err(StatusCode::BAD_REQUEST),
        };

        sess.events_count = sess.events_count.saturating_add(1);
        Ok(ev)
    }

    #[cfg(test)]
    pub fn force_expire_for_test(&self) {
        if let Ok(mut guard) = self.session.lock() {
            if let Some(ref mut sess) = *guard {
                sess.expires_at = Instant::now() - Duration::from_secs(1);
            }
        }
    }
}

pub const GUEST_TOUCHPAD_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, maximum-scale=1, user-scalable=no">
<title>Ecosystem Guest Touchpad</title>
<style>
  :root { --bg:#FFF8F5; --card:#FFFFFF; --ink:#3A0B00; --muted:#6B4A3F; --accent:#A63B1F; --teal:#00696B; }
  * { box-sizing:border-box; touch-action:manipulation; }
  body { margin:0; font-family:system-ui,-apple-system,sans-serif; background:var(--bg); color:var(--ink); display:flex; flex-direction:column; min-height:100vh; padding:16px; gap:12px; }
  .top { display:flex; justify-content:space-between; align-items:center; gap:8px; }
  .badge { background:#FFDBD0; color:var(--ink); padding:6px 12px; border-radius:99px; font-weight:800; font-size:12px; }
  .card { background:var(--card); border-radius:28px; padding:18px; box-shadow:0 4px 16px rgba(58,11,0,0.06); }
  #pad { flex:1; min-height:260px; border:2px dashed #CFA89A; border-radius:28px; background:#fff; display:flex; flex-direction:column; align-items:center; justify-content:center; text-align:center; padding:16px; touch-action:none; user-select:none; }
  #pad.ready { border-style:solid; border-color:var(--teal); }
  .row { display:flex; gap:8px; flex-wrap:wrap; }
  button { border:0; border-radius:20px; padding:12px 16px; font-weight:800; font-size:14px; cursor:pointer; background:#FFE9E1; color:var(--ink); flex:1; min-width:80px; }
  button.primary { background:var(--accent); color:#fff; }
  button.teal { background:var(--teal); color:#fff; }
  input { width:100%; border:1px solid #E8C9BD; border-radius:16px; padding:12px 14px; font-size:15px; margin-bottom:10px; }
</style>
</head>
<body>
  <div class="top">
    <strong>Ecosystem Guest Remote</strong>
    <span id="statusBadge" class="badge">Connecting...</span>
  </div>

  <div id="gate" class="card">
    <h3 style="margin:0 0 6px;">Request Temporary Touchpad Access</h3>
    <p style="margin:0 0 12px; color:var(--muted); font-size:14px;">Pointer &amp; navigation keys only. No clipboard or file access. The PC owner must approve.</p>
    <input id="guestName" type="text" maxlength="32" placeholder="Your name (optional)">
    <button class="primary" style="width:100%;" onclick="joinSession()">Request PC Approval</button>
  </div>

  <div id="remoteArea" style="display:none; flex:1; flex-direction:column; gap:10px;">
    <div id="pad" class="ready">
      <strong>Touchpad Ready</strong>
      <span style="font-size:13px; color:var(--muted); margin-top:4px;">Drag to move cursor · Tap to left-click</span>
    </div>
    <div class="row">
      <button onclick="sendInput({kind:'click',button:'left',state:'click'})">Left Click</button>
      <button onclick="sendInput({kind:'click',button:'right',state:'click'})">Right Click</button>
      <button class="teal" onclick="sendInput({kind:'key',key:'MediaPlayPause'})">Play / Pause</button>
    </div>
    <div class="row">
      <button onclick="sendInput({kind:'scroll',dx:0,dy:3})">Scroll Up</button>
      <button onclick="sendInput({kind:'scroll',dx:0,dy:-3})">Scroll Down</button>
      <button onclick="sendInput({kind:'key',key:'Escape'})">Esc</button>
      <button onclick="sendInput({kind:'key',key:'Return'})">Enter</button>
    </div>
  </div>

<script>
  const parts = location.pathname.split('/').filter(Boolean);
  const token = parts[parts.length - 1];
  const base = '/guest/' + encodeURIComponent(token);
  let lastTouch = null;
  let movedDist = 0;

  async function poll() {
    try {
      const r = await fetch(base + '/status');
      if (!r.ok) {
        document.getElementById('statusBadge').textContent = 'Expired / Revoked';
        document.getElementById('gate').style.display = 'block';
        document.getElementById('remoteArea').style.display = 'none';
        return;
      }
      const st = await r.json();
      const mins = Math.floor((st.remaining_secs || 0) / 60);
      const secs = (st.remaining_secs || 0) % 60;
      const timer = mins + ':' + String(secs).padStart(2, '0');
      if (st.approved) {
        document.getElementById('statusBadge').textContent = 'Approved · ' + timer;
        document.getElementById('gate').style.display = 'none';
        document.getElementById('remoteArea').style.display = 'flex';
      } else if (st.pending_approval) {
        document.getElementById('statusBadge').textContent = 'Waiting for PC Approval · ' + timer;
      } else {
        document.getElementById('statusBadge').textContent = 'Ready · ' + timer;
      }
    } catch (_) {}
  }

  async function joinSession() {
    const name = document.getElementById('guestName').value.trim();
    await fetch(base + '/join', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({guest_name: name || 'Guest'})
    });
    poll();
  }

  function sendInput(payload) {
    fetch(base + '/input', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify(payload)
    }).catch(() => {});
  }

  const pad = document.getElementById('pad');
  pad.addEventListener('touchstart', (e) => {
    if (e.touches.length === 1) {
      lastTouch = {x: e.touches[0].clientX, y: e.touches[0].clientY};
      movedDist = 0;
    }
  });
  pad.addEventListener('touchmove', (e) => {
    e.preventDefault();
    if (!lastTouch || e.touches.length !== 1) return;
    const nx = e.touches[0].clientX, ny = e.touches[0].clientY;
    const dx = (nx - lastTouch.x) * 1.4, dy = (ny - lastTouch.y) * 1.4;
    movedDist += Math.hypot(dx, dy);
    lastTouch = {x: nx, y: ny};
    if (Math.abs(dx) > 0.2 || Math.abs(dy) > 0.2) {
      sendInput({kind: 'move', dx, dy});
    }
  }, {passive: false});
  pad.addEventListener('touchend', () => {
    if (movedDist < 10) sendInput({kind: 'click', button: 'left', state: 'click'});
    lastTouch = null;
  });

  poll();
  setInterval(poll, 1500);
</script>
</body>
</html>"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_remote_requires_approval_binds_ip_allowlists_keys_and_expires() {
        let mgr = GuestRemoteManager::new();
        let st = mgr.start("192.168.1.6", 8901, 900);
        assert!(st.active);
        assert!(!st.approved);
        let guest_ip: IpAddr = "192.168.1.44".parse().unwrap();
        let other_ip: IpAddr = "192.168.1.99".parse().unwrap();

        // Input before approval MUST fail with 403 Forbidden
        let err = mgr
            .validate_and_authorize_input(
                &st.token,
                Some(guest_ip),
                GuestInputPayload {
                    kind: "move".into(),
                    dx: Some(5.0),
                    dy: Some(5.0),
                    button: None,
                    state: None,
                    key: None,
                },
            )
            .unwrap_err();
        assert_eq!(err, StatusCode::FORBIDDEN);

        // Request join -> pending approval
        assert!(!mgr.request_join(&st.token, guest_ip, Some("Alice".into())).unwrap());
        let st2 = mgr.approve(true, "192.168.1.6", 8901);
        assert!(st2.approved);
        assert_eq!(st2.client_ip.as_deref(), Some("192.168.1.44"));

        // Wrong IP MUST get 403 Forbidden
        assert_eq!(
            mgr.validate_and_authorize_input(
                &st.token,
                Some(other_ip),
                GuestInputPayload {
                    kind: "click".into(),
                    dx: None,
                    dy: None,
                    button: Some("left".into()),
                    state: None,
                    key: None,
                },
            )
            .unwrap_err(),
            StatusCode::FORBIDDEN
        );

        // Approved IP + clamped move works
        let ev = mgr
            .validate_and_authorize_input(
                &st.token,
                Some(guest_ip),
                GuestInputPayload {
                    kind: "move".into(),
                    dx: Some(999.0),
                    dy: Some(-5.0),
                    button: None,
                    state: None,
                    key: None,
                },
            )
            .unwrap();
        assert_eq!(ev, GuestInputEvent::Move { dx: 200.0, dy: -5.0 });

        // Disallowed key gets 400 Bad Request
        assert_eq!(
            mgr.validate_and_authorize_input(
                &st.token,
                Some(guest_ip),
                GuestInputPayload {
                    kind: "key".into(),
                    dx: None,
                    dy: None,
                    button: None,
                    state: None,
                    key: Some("Super_L".into()),
                },
            )
            .unwrap_err(),
            StatusCode::BAD_REQUEST
        );

        // Expiry invalidates immediately with 404 Not Found
        mgr.force_expire_for_test();
        assert_eq!(
            mgr.validate_and_authorize_input(
                &st.token,
                Some(guest_ip),
                GuestInputPayload {
                    kind: "click".into(),
                    dx: None,
                    dy: None,
                    button: Some("left".into()),
                    state: None,
                    key: None,
                },
            )
            .unwrap_err(),
            StatusCode::NOT_FOUND
        );
    }
}
