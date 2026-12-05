use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct UniversalControlInfo {
    pub active: bool,
    pub target: String,
    pub edge: String,
    pub cursor_x: f32,
    pub cursor_y: f32,
}

/// Manages edge-triggered Universal Control state when PC mouse/keyboard hops over
/// to the paired Android Phone or Android TV.
pub struct UniversalControlManager {
    active: AtomicBool,
    target: Mutex<String>,
    edge: Mutex<String>,
    cursor: Mutex<(f32, f32)>,
}

impl Default for UniversalControlManager {
    fn default() -> Self {
        Self::new()
    }
}

impl UniversalControlManager {
    pub fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            target: Mutex::new("phone".to_string()),
            edge: Mutex::new("right".to_string()),
            cursor: Mutex::new((0.5, 0.5)),
        }
    }

    pub fn set_state(&self, active: bool, target: Option<String>, edge: Option<String>) -> UniversalControlInfo {
        self.active.store(active, Ordering::SeqCst);
        if let Some(t) = target {
            if let Ok(mut g) = self.target.lock() {
                *g = t;
            }
        }
        if let Some(e) = edge {
            if let Ok(mut g) = self.edge.lock() {
                *g = e;
            }
        }
        self.status()
    }

    pub fn move_delta(&self, dx: f32, dy: f32, width: u32, height: u32) -> (f32, f32, i32, i32) {
        let w = width.max(1) as f32;
        let h = height.max(1) as f32;
        let mut guard = self.cursor.lock().unwrap();
        guard.0 = (guard.0 + dx / w).clamp(0.0, 1.0);
        guard.1 = (guard.1 + dy / h).clamp(0.0, 1.0);
        let px = (guard.0 * w).round() as i32;
        let py = (guard.1 * h).round() as i32;
        (guard.0, guard.1, px, py)
    }

    pub fn set_pos(&self, x: f32, y: f32) -> (f32, f32) {
        let nx = x.clamp(0.0, 1.0);
        let ny = y.clamp(0.0, 1.0);
        if let Ok(mut guard) = self.cursor.lock() {
            guard.0 = nx;
            guard.1 = ny;
        }
        (nx, ny)
    }

    pub fn status(&self) -> UniversalControlInfo {
        let (cx, cy) = self.cursor.lock().map(|g| *g).unwrap_or((0.5, 0.5));
        UniversalControlInfo {
            active: self.active.load(Ordering::SeqCst),
            target: self
                .target
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| "phone".to_string()),
            edge: self
                .edge
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| "right".to_string()),
            cursor_x: cx,
            cursor_y: cy,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_cursor_coordinates_within_screen_bounds() {
        let mgr = UniversalControlManager::new();
        mgr.set_state(true, Some("phone".into()), Some("right".into()));
        let (nx, ny, px, py) = mgr.move_delta(540.0, -1200.0, 1080, 2400);
        assert!((nx - 1.0).abs() < 0.001);
        assert!((ny - 0.0).abs() < 0.001);
        assert_eq!((px, py), (1080, 0));
    }
}
