use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct CachedHashRow {
    pub size: u64,
    pub mtime: i64,
    pub xxh3_partial: Option<String>,
    pub xxh3_full: Option<String>,
    pub dhash64: Option<String>,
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
             );",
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
             );",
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
}
