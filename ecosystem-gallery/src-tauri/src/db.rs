use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize)]
pub struct MemoryHighlight {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub count: usize,
    pub cover_path: Option<String>,
    pub paths: Vec<String>,
}

/// Converts Unix epoch seconds (UTC) into `(year, month 1..=12, day 1..=31, weekday 0=Sun..=6=Sat)`
/// using Howard Hinnant's civil-from-days algorithm (zero extra dependencies).
fn ymd_from_epoch(secs: i64) -> (i32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let dow = (days + 4).rem_euclid(7) as u32; // 1970-01-01 was Thursday (4)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m as u32, d as u32, dow)
}

#[derive(Debug, Clone)]
pub struct CachedHashRow {
    pub size: u64,
    pub mtime: i64,
    pub xxh3_partial: Option<String>,
    pub xxh3_full: Option<String>,
    pub dhash64: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CachedVideoMeta {
    pub size: u64,
    pub mtime: i64,
    pub duration_secs: Option<f64>,
    pub width: u32,
    pub height: u32,
    pub codec: Option<String>,
}

pub struct GalleryDb {
    conn: Mutex<Connection>,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl GalleryDb {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Create db dir failed: {}", e))?;
        }
        let conn = Connection::open(path).map_err(|e| format!("Open sqlite failed: {}", e))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS favorites (
                 path TEXT PRIMARY KEY,
                 added_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS file_hashes (
                 path TEXT PRIMARY KEY,
                 size INTEGER NOT NULL,
                 mtime INTEGER NOT NULL,
                 xxh3_partial TEXT,
                 xxh3_full TEXT,
                 dhash64 TEXT
             );
             CREATE TABLE IF NOT EXISTS google_photos_uploads (
                 sha256 TEXT PRIMARY KEY,
                 path TEXT NOT NULL,
                 media_item_id TEXT,
                 uploaded_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS video_metadata (
                 path TEXT PRIMARY KEY,
                 size INTEGER NOT NULL,
                 mtime INTEGER NOT NULL,
                 duration_secs REAL,
                 width INTEGER NOT NULL DEFAULT 0,
                 height INTEGER NOT NULL DEFAULT 0,
                 codec TEXT
             );
             CREATE TABLE IF NOT EXISTS media_items (
                 path TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 folder TEXT NOT NULL,
                 ext TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 modified_at INTEGER NOT NULL,
                 year INTEGER NOT NULL,
                 month_day TEXT NOT NULL,
                 is_favorite INTEGER NOT NULL DEFAULT 0,
                 is_phone_recent INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS idx_media_month_day ON media_items(month_day, year);
             CREATE INDEX IF NOT EXISTS idx_media_modified ON media_items(modified_at);",
        )
        .map_err(|e| format!("Init sqlite schema failed: {}", e))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
        conn.execute_batch(
            "CREATE TABLE favorites (path TEXT PRIMARY KEY, added_at INTEGER NOT NULL);
             CREATE TABLE file_hashes (
                 path TEXT PRIMARY KEY, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
                 xxh3_partial TEXT, xxh3_full TEXT, dhash64 TEXT
             );
             CREATE TABLE google_photos_uploads (
                 sha256 TEXT PRIMARY KEY, path TEXT NOT NULL, media_item_id TEXT, uploaded_at INTEGER NOT NULL
             );
             CREATE TABLE video_metadata (
                 path TEXT PRIMARY KEY,
                 size INTEGER NOT NULL,
                 mtime INTEGER NOT NULL,
                 duration_secs REAL,
                 width INTEGER NOT NULL DEFAULT 0,
                 height INTEGER NOT NULL DEFAULT 0,
                 codec TEXT
             );
             CREATE TABLE media_items (
                 path TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 folder TEXT NOT NULL,
                 ext TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 modified_at INTEGER NOT NULL,
                 year INTEGER NOT NULL,
                 month_day TEXT NOT NULL,
                 is_favorite INTEGER NOT NULL DEFAULT 0,
                 is_phone_recent INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX idx_media_month_day ON media_items(month_day, year);
             CREATE INDEX idx_media_modified ON media_items(modified_at);",
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn list_favorites(&self) -> HashSet<String> {
        let Ok(conn) = self.conn.lock() else {
            return HashSet::new();
        };
        let Ok(mut stmt) = conn.prepare("SELECT path FROM favorites") else {
            return HashSet::new();
        };
        stmt.query_map([], |row| row.get::<_, String>(0))
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .collect()
    }

    pub fn set_favorite(&self, path: &str, favorite: bool) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        if favorite {
            conn.execute(
                "INSERT INTO favorites (path, added_at) VALUES (?1, ?2)
                 ON CONFLICT(path) DO UPDATE SET added_at = excluded.added_at",
                params![path, now_secs()],
            )
            .map_err(|e| e.to_string())?;
        } else {
            conn.execute("DELETE FROM favorites WHERE path = ?1", params![path])
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn toggle_favorite(&self, path: &str) -> Result<bool, String> {
        let exists = {
            let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
            conn.query_row(
                "SELECT 1 FROM favorites WHERE path = ?1",
                params![path],
                |_| Ok(true),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .unwrap_or(false)
        };
        let next = !exists;
        self.set_favorite(path, next)?;
        Ok(next)
    }

    pub fn get_cached_hash(&self, path: &str, size: u64, mtime: i64) -> Option<CachedHashRow> {
        let conn = self.conn.lock().ok()?;
        let row = conn
            .query_row(
                "SELECT size, mtime, xxh3_partial, xxh3_full, dhash64 FROM file_hashes WHERE path = ?1",
                params![path],
                |r| {
                    Ok(CachedHashRow {
                        size: r.get::<_, i64>(0)? as u64,
                        mtime: r.get(1)?,
                        xxh3_partial: r.get(2)?,
                        xxh3_full: r.get(3)?,
                        dhash64: r.get(4)?,
                    })
                },
            )
            .optional()
            .ok()??;
        if row.size == size && row.mtime == mtime {
            Some(row)
        } else {
            None
        }
    }

    pub fn upsert_hash(&self, path: &str, row: &CachedHashRow) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO file_hashes (path, size, mtime, xxh3_partial, xxh3_full, dhash64)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(path) DO UPDATE SET
               size = excluded.size,
               mtime = excluded.mtime,
               xxh3_partial = COALESCE(excluded.xxh3_partial, file_hashes.xxh3_partial),
               xxh3_full = COALESCE(excluded.xxh3_full, file_hashes.xxh3_full),
               dhash64 = COALESCE(excluded.dhash64, file_hashes.dhash64)",
            params![
                path,
                row.size as i64,
                row.mtime,
                row.xxh3_partial,
                row.xxh3_full,
                row.dhash64,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn is_uploaded_sha256(&self, sha256: &str) -> bool {
        let Ok(conn) = self.conn.lock() else {
            return false;
        };
        conn.query_row(
            "SELECT 1 FROM google_photos_uploads WHERE sha256 = ?1",
            params![sha256],
            |_| Ok(true),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or(false)
    }

    pub fn record_upload(&self, sha256: &str, path: &str, media_item_id: Option<&str>) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO google_photos_uploads (sha256, path, media_item_id, uploaded_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(sha256) DO UPDATE SET
               path = excluded.path,
               media_item_id = COALESCE(excluded.media_item_id, google_photos_uploads.media_item_id),
               uploaded_at = excluded.uploaded_at",
            params![sha256, path, media_item_id, now_secs()],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn count_uploads(&self) -> (u64, Option<i64>) {
        let Ok(conn) = self.conn.lock() else {
            return (0, None);
        };
        let count: u64 = conn
            .query_row("SELECT COUNT(*) FROM google_photos_uploads", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as u64;
        let last: Option<i64> = conn
            .query_row(
                "SELECT MAX(uploaded_at) FROM google_photos_uploads",
                [],
                |r| r.get(0),
            )
            .ok()
            .flatten();
        (count, last)
    }

    pub fn list_all_video_metadata(&self) -> HashMap<String, CachedVideoMeta> {
        let mut out = HashMap::new();
        let Ok(conn) = self.conn.lock() else {
            return out;
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT path, size, mtime, duration_secs, width, height, codec FROM video_metadata",
        ) else {
            return out;
        };
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                CachedVideoMeta {
                    size: r.get::<_, i64>(1)? as u64,
                    mtime: r.get(2)?,
                    duration_secs: r.get(3)?,
                    width: r.get::<_, i64>(4)? as u32,
                    height: r.get::<_, i64>(5)? as u32,
                    codec: r.get(6)?,
                },
            ))
        });
        if let Ok(iter) = rows {
            for (path, meta) in iter.filter_map(Result::ok) {
                out.insert(path, meta);
            }
        }
        out
    }

    pub fn get_video_metadata(&self, path: &str, size: u64, mtime: i64) -> Option<CachedVideoMeta> {
        let conn = self.conn.lock().ok()?;
        let row = conn
            .query_row(
                "SELECT size, mtime, duration_secs, width, height, codec FROM video_metadata WHERE path = ?1",
                params![path],
                |r| {
                    Ok(CachedVideoMeta {
                        size: r.get::<_, i64>(0)? as u64,
                        mtime: r.get(1)?,
                        duration_secs: r.get(2)?,
                        width: r.get::<_, i64>(3)? as u32,
                        height: r.get::<_, i64>(4)? as u32,
                        codec: r.get(5)?,
                    })
                },
            )
            .optional()
            .ok()??;
        if row.size == size && row.mtime == mtime {
            Some(row)
        } else {
            None
        }
    }

    pub fn upsert_video_metadata(&self, path: &str, meta: &CachedVideoMeta) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO video_metadata (path, size, mtime, duration_secs, width, height, codec)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(path) DO UPDATE SET
               size = excluded.size,
               mtime = excluded.mtime,
               duration_secs = excluded.duration_secs,
               width = excluded.width,
               height = excluded.height,
               codec = excluded.codec",
            params![
                path,
                meta.size as i64,
                meta.mtime,
                meta.duration_secs,
                meta.width as i64,
                meta.height as i64,
                meta.codec,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Synchronizes indexed media metadata into SQLite inside a single transaction
    /// so local memory queries ("On This Day", "This Weekend", "Recent Videos") stay instant.
    pub fn sync_media_items(&self, items: &[crate::scanner::MediaItem]) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|_| "DB lock poisoned".to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM media_items", [])
            .map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO media_items (path, name, folder, ext, kind, modified_at, year, month_day, is_favorite, is_phone_recent)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )
                .map_err(|e| e.to_string())?;
            for item in items {
                let (year, month, day, _) = ymd_from_epoch(item.modified_at);
                let month_day = format!("{:02}-{:02}", month, day);
                stmt.execute(params![
                    item.path,
                    item.name,
                    item.folder,
                    item.ext,
                    item.kind,
                    item.modified_at,
                    year,
                    month_day,
                    if item.is_favorite { 1 } else { 0 },
                    if item.is_phone_recent { 1 } else { 0 },
                ])
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Queries 100% local SQLite memory highlights, omitting any card with 0 items.
    pub fn query_memory_highlights(&self, now_secs: i64) -> Vec<MemoryHighlight> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let (year, month, day, dow) = ymd_from_epoch(now_secs);
        let today_md = format!("{:02}-{:02}", month, day);

        // 1. On This Day (same MM-DD in previous years)
        if let Ok(mut stmt) = conn.prepare(
            "SELECT path FROM media_items
             WHERE month_day = ?1 AND year < ?2
             ORDER BY modified_at DESC
             LIMIT 100",
        ) {
            let paths: Vec<String> = stmt
                .query_map(params![today_md, year], |r| r.get::<_, String>(0))
                .ok()
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .collect();
            if !paths.is_empty() {
                out.push(MemoryHighlight {
                    id: "on_this_day".to_string(),
                    title: "On This Day".to_string(),
                    subtitle: format!("From past years · {}", today_md),
                    count: paths.len(),
                    cover_path: paths.first().cloned(),
                    paths,
                });
            }
        }

        // 2. This Weekend (most recent Fri 18:00 through Mon 06:00 window)
        let days_since_fri = ((dow as i64) - 5).rem_euclid(7);
        let day_start = now_secs.div_euclid(86_400) * 86_400;
        let fri_start = day_start - days_since_fri * 86_400 + 18 * 3600;
        let wk_start = if fri_start > now_secs {
            fri_start - 7 * 86_400
        } else {
            fri_start
        };
        let wk_end = wk_start + 60 * 3600; // Fri 18:00 + 60h = Mon 06:00
        if let Ok(mut stmt) = conn.prepare(
            "SELECT path FROM media_items
             WHERE modified_at >= ?1 AND modified_at <= ?2
             ORDER BY modified_at DESC
             LIMIT 100",
        ) {
            let paths: Vec<String> = stmt
                .query_map(params![wk_start, wk_end], |r| r.get::<_, String>(0))
                .ok()
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .collect();
            if !paths.is_empty() {
                out.push(MemoryHighlight {
                    id: "this_weekend".to_string(),
                    title: "This Weekend".to_string(),
                    subtitle: "Fri evening to Mon morning".to_string(),
                    count: paths.len(),
                    cover_path: paths.first().cloned(),
                    paths,
                });
            }
        }

        // 3. Recent Videos (last 30 days)
        let thirty_days_ago = now_secs - 30 * 86_400;
        if let Ok(mut stmt) = conn.prepare(
            "SELECT path FROM media_items
             WHERE kind = 'video' AND modified_at >= ?1
             ORDER BY modified_at DESC
             LIMIT 60",
        ) {
            let paths: Vec<String> = stmt
                .query_map(params![thirty_days_ago], |r| r.get::<_, String>(0))
                .ok()
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .collect();
            if !paths.is_empty() {
                out.push(MemoryHighlight {
                    id: "recent_videos".to_string(),
                    title: "Recent Videos".to_string(),
                    subtitle: "Last 30 days".to_string(),
                    count: paths.len(),
                    cover_path: paths.first().cloned(),
                    paths,
                });
            }
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favorites_hashes_and_upload_ledger_work() {
        let db = GalleryDb::open_in_memory().unwrap();
        assert!(!db.list_favorites().contains("/a.jpg"));
        assert!(db.toggle_favorite("/a.jpg").unwrap());
        assert!(db.list_favorites().contains("/a.jpg"));
        assert!(!db.toggle_favorite("/a.jpg").unwrap());
        assert!(!db.list_favorites().contains("/a.jpg"));

        db.upsert_hash(
            "/a.jpg",
            &CachedHashRow {
                size: 123,
                mtime: 456,
                xxh3_partial: Some("aa".into()),
                xxh3_full: None,
                dhash64: Some("01".into()),
            },
        )
        .unwrap();
        assert!(db.get_cached_hash("/a.jpg", 123, 999).is_none());
        let row = db.get_cached_hash("/a.jpg", 123, 456).unwrap();
        assert_eq!(row.xxh3_partial.as_deref(), Some("aa"));
        assert_eq!(row.dhash64.as_deref(), Some("01"));

        assert!(!db.is_uploaded_sha256("deadbeef"));
        db.record_upload("deadbeef", "/a.jpg", Some("item-1")).unwrap();
        assert!(db.is_uploaded_sha256("deadbeef"));
        let (cnt, last) = db.count_uploads();
        assert_eq!(cnt, 1);
        assert!(last.is_some());
    }

    #[test]
    fn video_metadata_upserts_and_invalidates_on_mtime_change() {
        let db = GalleryDb::open_in_memory().unwrap();
        let meta = CachedVideoMeta {
            size: 1024,
            mtime: 500,
            duration_secs: Some(12.5),
            width: 1920,
            height: 1080,
            codec: Some("h264".into()),
        };
        db.upsert_video_metadata("/clip.mp4", &meta).unwrap();
        assert!(db.get_video_metadata("/clip.mp4", 1024, 501).is_none());
        let fetched = db.get_video_metadata("/clip.mp4", 1024, 500).unwrap();
        assert_eq!(fetched.duration_secs, Some(12.5));
        assert_eq!((fetched.width, fetched.height), (1920, 1080));
        assert_eq!(fetched.codec.as_deref(), Some("h264"));
        let all = db.list_all_video_metadata();
        assert_eq!(all.len(), 1);
        assert!(all.contains_key("/clip.mp4"));
    }

    #[test]
    fn memory_highlights_return_only_non_empty_local_groups() {
        let db = GalleryDb::open_in_memory().unwrap();
        // Reference "now": 2026-12-26 (Saturday) 12:00:00 UTC
        let now = 1_798_286_400_i64;
        let (y, m, d, dow) = ymd_from_epoch(now);
        assert_eq!((y, m, d, dow), (2026, 12, 26, 6));

        let make = |path: &str, kind: &str, mtime: i64| crate::scanner::MediaItem {
            path: path.to_string(),
            name: path.rsplit('/').next().unwrap().to_string(),
            folder: "/pics".to_string(),
            ext: if kind == "video" { "mp4" } else { "png" }.to_string(),
            kind: kind.to_string(),
            size_bytes: 100,
            width: 100,
            height: 100,
            duration_secs: None,
            video_codec: None,
            modified_at: mtime,
            is_favorite: false,
            is_phone_recent: false,
            is_screenshot: false,
            is_animated: false,
        };

        let one_year_ago = now - 365 * 86_400; // 2025-12-26 12:00:00 UTC
        let recent_vid = now - 3600; // 2026-12-26 11:00:00 UTC (also in weekend!)
        db.sync_media_items(&[
            make("/pics/throwback.png", "image", one_year_ago),
            make("/pics/clip.mp4", "video", recent_vid),
        ])
        .unwrap();

        let highlights = db.query_memory_highlights(now);
        assert!(highlights.iter().any(|h| h.id == "on_this_day" && h.count == 1));
        assert!(highlights.iter().any(|h| h.id == "this_weekend" && h.count == 1));
        assert!(highlights.iter().any(|h| h.id == "recent_videos" && h.count == 1));

        // Empty DB omits all highlights
        let empty_db = GalleryDb::open_in_memory().unwrap();
        assert!(empty_db.query_memory_highlights(now).is_empty());
    }
}
