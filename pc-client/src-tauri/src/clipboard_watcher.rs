use arboard::Clipboard;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

use crate::protocol::{EcosystemEvent, WireEnvelope};

/// Polls the OS clipboard and broadcasts local text updates to all connected mobile peers.
/// Uses `last_remote_clipboard` to suppress infinite feedback loops when a remote device
/// updates this PC's clipboard.
pub async fn start_clipboard_watcher(
    device_id: String,
    clipboard: Arc<Mutex<Option<Clipboard>>>,
    last_remote_clipboard: Arc<Mutex<Option<String>>>,
    outbound_tx: broadcast::Sender<String>,
) {
    let mut last_seen = String::new();
    let mut interval = tokio::time::interval(Duration::from_millis(600));

    loop {
        interval.tick().await;

        let current_text = {
            let Ok(mut guard) = clipboard.lock() else {
                continue;
            };
            let Some(ref mut cb) = *guard else {
                continue;
            };
            cb.get_text().ok()
        };

        let Some(text) = current_text else {
            continue;
        };

        if text.is_empty() || text == last_seen {
            continue;
        }

        // Skip re-broadcasting payloads that arrived from a remote peer
        let is_remote_echo = last_remote_clipboard
            .lock()
            .map(|last| last.as_deref() == Some(text.as_str()))
            .unwrap_or(false);

        last_seen = text.clone();
        if is_remote_echo {
            continue;
        }

        let envelope = WireEnvelope::new(
            device_id.clone(),
            EcosystemEvent::ClipboardSync {
                mime_type: "text/plain".to_string(),
                payload: text,
            },
        );

        if let Ok(serialized) = serde_json::to_string(&envelope) {
            let _ = outbound_tx.send(serialized);
        }
    }
}
