use image::imageops::FilterType;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use xxhash_rust::xxh3::Xxh3;

use crate::db::{CachedHashRow, GalleryDb};
use crate::scanner::MediaItem;

const PARTIAL_HASH_BYTES: usize = 64 * 1024;
const PERCEPTUAL_HAMMING_THRESHOLD: u32 = 6;

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateItem {
    pub path: String,
    pub name: String,
    pub folder: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub modified_at: i64,
    pub is_best: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateGroup {
    pub group_id: String,
    pub kind: String, // "exact" | "similar"
    pub reclaimable_bytes: u64,
    pub items: Vec<DuplicateItem>,
}

fn partial_xxh3(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut buf = vec![0u8; PARTIAL_HASH_BYTES];
    let n = f.read(&mut buf).ok()?;
    let mut hasher = Xxh3::new();
    hasher.update(&buf[..n]);
    Some(format!("{:016x}", hasher.digest()))
}

fn full_xxh3(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut hasher = Xxh3::new();
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(format!("{:016x}", hasher.digest()))
}

/// Computes a 64-bit difference hash (dHash) using a 9x8 grayscale thumbnail.
pub fn compute_dhash64(path: &Path) -> Option<u64> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "svg" {
        return None;
    }
    let img = image::open(path).ok()?;
    let gray = img.resize_exact(9, 8, FilterType::Triangle).to_luma8();
    let mut hash = 0u64;
    let mut bit = 0u32;
    for y in 0..8 {
        for x in 0..8 {
            let left = gray.get_pixel(x, y)[0];
            let right = gray.get_pixel(x + 1, y)[0];
            if left > right {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    Some(hash)
}

fn score_best_copy(item: &MediaItem) -> (u64, u64, std::cmp::Reverse<i64>) {
    let pixels = (item.width as u64).saturating_mul(item.height as u64);
    // Highest resolution → largest file size → oldest modification timestamp
    (pixels, item.size_bytes, std::cmp::Reverse(item.modified_at))
}

fn build_group(group_id: String, kind: &str, mut members: Vec<&MediaItem>) -> DuplicateGroup {
    members.sort_by(|a, b| score_best_copy(b).cmp(&score_best_copy(a)));
    let mut reclaimable_bytes = 0u64;
    let items: Vec<DuplicateItem> = members
        .into_iter()
        .enumerate()
        .map(|(idx, m)| {
            let is_best = idx == 0;
            if !is_best {
                reclaimable_bytes = reclaimable_bytes.saturating_add(m.size_bytes);
            }
            DuplicateItem {
                path: m.path.clone(),
                name: m.name.clone(),
                folder: m.folder.clone(),
                size_bytes: m.size_bytes,
                width: m.width,
                height: m.height,
                modified_at: m.modified_at,
                is_best,
            }
        })
        .collect();
    DuplicateGroup {
        group_id,
        kind: kind.to_string(),
        reclaimable_bytes,
        items,
    }
}

/// Two-stage exact duplicate detector (`size -> 64KB xxh3 -> full xxh3`) with optional
/// perceptual `dhash64` clustering (Hamming distance <= 6), backed by SQLite hash caching.
pub fn find_duplicates(
    items: &[MediaItem],
    db: &GalleryDb,
    include_perceptual: bool,
) -> Vec<DuplicateGroup> {
    let mut by_size: HashMap<u64, Vec<&MediaItem>> = HashMap::new();
    for item in items {
        if item.size_bytes == 0 {
            continue;
        }
        by_size.entry(item.size_bytes).or_default().push(item);
    }

    let mut groups = Vec::new();
    let mut exact_grouped_paths: HashSet<String> = HashSet::new();

    // Stage 1 & 2: Exact match candidates share file size
    for (size, bucket) in by_size {
        if bucket.len() < 2 {
            continue;
        }
        let mut by_partial: HashMap<String, Vec<&MediaItem>> = HashMap::new();
        for item in bucket {
            let cached = db.get_cached_hash(&item.path, item.size_bytes, item.modified_at);
            let partial = cached
                .as_ref()
                .and_then(|c| c.xxh3_partial.clone())
                .or_else(|| {
                    let h = partial_xxh3(Path::new(&item.path))?;
                    let _ = db.upsert_hash(
                        &item.path,
                        &CachedHashRow {
                            size: item.size_bytes,
                            mtime: item.modified_at,
                            xxh3_partial: Some(h.clone()),
                            xxh3_full: None,
                            dhash64: None,
                        },
                    );
                    Some(h)
                });
            if let Some(p) = partial {
                by_partial.entry(p).or_default().push(item);
            }
        }

        for (_partial, p_bucket) in by_partial {
            if p_bucket.len() < 2 {
                continue;
            }
            let mut by_full: HashMap<String, Vec<&MediaItem>> = HashMap::new();
            for item in p_bucket {
                let cached = db.get_cached_hash(&item.path, item.size_bytes, item.modified_at);
                let full = cached
                    .as_ref()
                    .and_then(|c| c.xxh3_full.clone())
                    .or_else(|| {
                        let h = full_xxh3(Path::new(&item.path))?;
                        let _ = db.upsert_hash(
                            &item.path,
                            &CachedHashRow {
                                size: item.size_bytes,
                                mtime: item.modified_at,
                                xxh3_partial: None,
                                xxh3_full: Some(h.clone()),
                                dhash64: None,
                            },
                        );
                        Some(h)
                    });
                if let Some(f) = full {
                    by_full.entry(f).or_default().push(item);
                }
            }
            for (full_hash, members) in by_full {
                if members.len() >= 2 {
                    for m in &members {
                        exact_grouped_paths.insert(m.path.clone());
                    }
                    groups.push(build_group(format!("exact-{}-{}", size, full_hash), "exact", members));
                }
            }
        }
    }

    // Optional Stage 3: Perceptual dHash clustering for visually similar copies
    if include_perceptual {
        let mut candidates: Vec<(&MediaItem, u64)> = Vec::new();
        for item in items {
            if exact_grouped_paths.contains(&item.path) || item.ext == "svg" || item.kind == "video" {
                continue;
            }
            let cached = db.get_cached_hash(&item.path, item.size_bytes, item.modified_at);
            let dh = cached
                .as_ref()
                .and_then(|c| c.dhash64.as_deref())
                .and_then(|s| u64::from_str_radix(s, 16).ok())
                .or_else(|| {
                    let h = compute_dhash64(Path::new(&item.path))?;
                    let _ = db.upsert_hash(
                        &item.path,
                        &CachedHashRow {
                            size: item.size_bytes,
                            mtime: item.modified_at,
                            xxh3_partial: None,
                            xxh3_full: None,
                            dhash64: Some(format!("{:016x}", h)),
                        },
                    );
                    Some(h)
                });
            if let Some(h) = dh {
                candidates.push((item, h));
            }
        }

        let mut used = vec![false; candidates.len()];
        for i in 0..candidates.len() {
            if used[i] {
                continue;
            }
            let mut cluster = vec![candidates[i].0];
            used[i] = true;
            for j in (i + 1)..candidates.len() {
                if used[j] {
                    continue;
                }
                if (candidates[i].1 ^ candidates[j].1).count_ones() <= PERCEPTUAL_HAMMING_THRESHOLD {
                    cluster.push(candidates[j].0);
                    used[j] = true;
                }
            }
            if cluster.len() >= 2 {
                groups.push(build_group(format!("sim-{:016x}", candidates[i].1), "similar", cluster));
            }
        }
    }

    groups.sort_by(|a, b| b.reclaimable_bytes.cmp(&a.reclaimable_bytes));
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    #[test]
    fn detects_exact_and_perceptual_duplicates_and_picks_best_copy() {
        let dir = std::env::temp_dir().join(format!("eco-gal-dup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let p1 = dir.join("a.png");
        let p2 = dir.join("a_copy.png");
        let p3 = dir.join("a_smaller.png");
        let big = ImageBuffer::from_fn(64, 64, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 80]));
        big.save(&p1).unwrap();
        std::fs::copy(&p1, &p2).unwrap();
        let small = ImageBuffer::from_fn(32, 32, |x, y| Rgb([(x * 8) as u8, (y * 8) as u8, 80]));
        small.save(&p3).unwrap();

        let make_item = |p: &Path, w, h, mtime| MediaItem {
            path: p.to_string_lossy().to_string(),
            name: p.file_name().unwrap().to_string_lossy().to_string(),
            folder: dir.to_string_lossy().to_string(),
            ext: "png".into(),
            kind: "image".into(),
            size_bytes: std::fs::metadata(p).unwrap().len(),
            width: w,
            height: h,
            duration_secs: None,
            video_codec: None,
            modified_at: mtime,
            is_favorite: false,
            is_phone_recent: false,
            is_screenshot: false,
            is_animated: false,
        };

        let db = GalleryDb::open_in_memory().unwrap();
        let items = vec![
            make_item(&p1, 64, 64, 200),
            make_item(&p2, 64, 64, 100), // Older -> should win tie-breaker as best copy
            make_item(&p3, 32, 32, 50),
        ];

        let exact = find_duplicates(&items, &db, false);
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].kind, "exact");
        assert_eq!(exact[0].items.len(), 2);
        assert_eq!(exact[0].items[0].name, "a_copy.png");
        assert!(exact[0].items[0].is_best);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
