use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

use crate::db::CachedVideoMeta;

pub const SUPPORTED_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "svg"];
pub const SUPPORTED_VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "m4v"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaItem {
    pub path: String,
    pub name: String,
    pub folder: String,
    pub ext: String,
    pub kind: String, // "image" | "video"
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub duration_secs: Option<f64>,
    pub video_codec: Option<String>,
    pub modified_at: i64,
    pub is_favorite: bool,
    pub is_phone_recent: bool,
    pub is_screenshot: bool,
    pub is_animated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderSummary {
    pub path: String,
    pub name: String,
    pub count: usize,
    pub cover_path: Option<String>,
    pub latest_modified_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanResult {
    pub items: Vec<MediaItem>,
    pub folders: Vec<FolderSummary>,
    pub phone_recents_count: usize,
    pub videos_count: usize,
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub recursive: bool,
    pub show_hidden: bool,
    pub max_workers: usize,
    pub sort_order: String,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            recursive: true,
            show_hidden: false,
            max_workers: 4,
            sort_order: "newest".to_string(),
        }
    }
}

pub fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| SUPPORTED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn is_supported_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| SUPPORTED_VIDEO_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn is_supported_media(path: &Path) -> bool {
    is_supported_image(path) || is_supported_video(path)
}

fn read_dimensions_fast(path: &Path, ext: &str) -> (u32, u32) {
    if ext == "svg" {
        return (0, 0);
    }
    image::image_dimensions(path).unwrap_or((0, 0))
}

fn build_item(
    path: PathBuf,
    favorites: &HashSet<String>,
    phone_roots: &[PathBuf],
    cached_video_meta: &HashMap<String, CachedVideoMeta>,
) -> Option<MediaItem> {
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_video = SUPPORTED_VIDEO_EXTENSIONS.contains(&ext.as_str());
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(if is_video { "video" } else { "image" })
        .to_string();
    let folder = path
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let size_bytes = meta.len();
    let modified_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let path_str = path.to_string_lossy().to_string();

    let (width, height, duration_secs, video_codec) = if is_video {
        if let Some(cached) = cached_video_meta
            .get(&path_str)
            .filter(|c| c.size == size_bytes && c.mtime == modified_at)
        {
            (cached.width, cached.height, cached.duration_secs, cached.codec.clone())
        } else {
            (0, 0, None, None)
        }
    } else {
        let (w, h) = read_dimensions_fast(&path, &ext);
        (w, h, None, None)
    };

    let is_phone_recent = phone_roots.iter().any(|r| path.starts_with(r));
    let lower_path = path_str.to_ascii_lowercase();
    let is_screenshot = !is_video && (lower_path.contains("screenshot") || lower_path.contains("capture"));
    let is_animated = !is_video && (ext == "gif" || ext == "webp");

    Some(MediaItem {
        is_favorite: favorites.contains(&path_str),
        path: path_str,
        name,
        folder,
        ext,
        kind: if is_video { "video" } else { "image" }.to_string(),
        size_bytes,
        width,
        height,
        duration_secs,
        video_codec,
        modified_at,
        is_phone_recent,
        is_screenshot,
        is_animated,
    })
}

pub fn scan_folders(
    roots: &[String],
    phone_recents_roots: &[String],
    favorites: &HashSet<String>,
) -> ScanResult {
    scan_folders_with_options(
        roots,
        phone_recents_roots,
        favorites,
        &HashMap::new(),
        &ScanOptions::default(),
    )
}

/// Scans root folders using `walkdir` and a bounded `rayon` pool so the CPU stays responsive
/// while indexing thousands of images and videos (never spawning `ffprobe` during scan).
pub fn scan_folders_with_options(
    roots: &[String],
    phone_recents_roots: &[String],
    favorites: &HashSet<String>,
    cached_video_meta: &HashMap<String, CachedVideoMeta>,
    opts: &ScanOptions,
) -> ScanResult {
    let mut seen_paths = HashSet::new();
    let mut discovered = Vec::new();
    let phone_roots: Vec<PathBuf> = phone_recents_roots
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .collect();

    for root in roots {
        let root_path = Path::new(root);
        if !root_path.exists() {
            continue;
        }
        let mut walker = WalkDir::new(root_path).follow_links(false);
        if !opts.recursive {
            walker = walker.max_depth(1);
        }
        for entry in walker
            .into_iter()
            .filter_entry(|e| {
                if !opts.show_hidden && e.depth() > 0 {
                    if let Some(name) = e.file_name().to_str() {
                        if name.starts_with('.') {
                            return false;
                        }
                    }
                }
                true
            })
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            if !is_supported_media(p) {
                continue;
            }
            let key = p.to_string_lossy().to_string();
            if seen_paths.insert(key) {
                discovered.push(p.to_path_buf());
            }
        }
    }

    let workers = opts.max_workers.clamp(1, 8);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .ok();
    let mut items: Vec<MediaItem> = match pool {
        Some(p) => p.install(|| {
            discovered
                .into_par_iter()
                .filter_map(|path| build_item(path, favorites, &phone_roots, cached_video_meta))
                .collect()
        }),
        None => discovered
            .into_iter()
            .filter_map(|path| build_item(path, favorites, &phone_roots, cached_video_meta))
            .collect(),
    };

    match opts.sort_order.as_str() {
        "oldest" => items.sort_by(|a, b| a.modified_at.cmp(&b.modified_at).then_with(|| a.name.cmp(&b.name))),
        "name_asc" => items.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        }),
        "name_desc" => items.sort_by(|a, b| {
            b.name
                .to_ascii_lowercase()
                .cmp(&a.name.to_ascii_lowercase())
        }),
        "size_desc" => items.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| a.name.cmp(&b.name))),
        _ => items.sort_by(|a, b| b.modified_at.cmp(&a.modified_at).then_with(|| a.name.cmp(&b.name))),
    }

    let mut folder_map: HashMap<String, FolderSummary> = HashMap::new();
    let mut phone_recents_count = 0usize;
    let mut videos_count = 0usize;
    for item in &items {
        if item.is_phone_recent {
            phone_recents_count += 1;
        }
        if item.kind == "video" {
            videos_count += 1;
        }
        let entry = folder_map
            .entry(item.folder.clone())
            .or_insert_with(|| FolderSummary {
                path: item.folder.clone(),
                name: Path::new(&item.folder)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&item.folder)
                    .to_string(),
                count: 0,
                cover_path: Some(item.path.clone()),
                latest_modified_at: item.modified_at,
            });
        entry.count += 1;
        if item.modified_at > entry.latest_modified_at {
            entry.latest_modified_at = item.modified_at;
            entry.cover_path = Some(item.path.clone());
        }
    }

    let mut folders: Vec<FolderSummary> = folder_map.into_values().collect();
    folders.sort_by(|a, b| b.latest_modified_at.cmp(&a.latest_modified_at));

    ScanResult {
        items,
        folders,
        phone_recents_count,
        videos_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    #[test]
    fn scans_supported_formats_and_marks_phone_recents() {
        let dir = std::env::temp_dir().join(format!("eco-gal-scan-{}", std::process::id()));
        let recents = dir.join("Ecosystem");
        let hidden = dir.join(".hidden");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&recents).unwrap();
        std::fs::create_dir_all(&hidden).unwrap();

        let img = ImageBuffer::from_pixel(16, 12, Rgb([10u8, 20u8, 30u8]));
        let p_png = dir.join("photo.png");
        let p_recent = recents.join("Screenshot_phone_shot.png");
        let p_gif = dir.join("loop.gif");
        let p_mp4 = dir.join("clip.mp4");
        let p_mkv = dir.join("movie.mkv");
        let p_hidden = hidden.join("secret.png");
        img.save(&p_png).unwrap();
        img.save(&p_recent).unwrap();
        img.save(&p_hidden).unwrap();
        std::fs::write(&p_gif, b"GIF89a").unwrap();
        std::fs::write(&p_mp4, b"fake-mp4").unwrap();
        std::fs::write(&p_mkv, b"fake-mkv").unwrap();
        std::fs::write(dir.join("ignore.txt"), b"nope").unwrap();
        std::fs::write(dir.join("vector.svg"), b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();

        let mut favs = HashSet::new();
        favs.insert(p_png.to_string_lossy().to_string());

        let res = scan_folders(
            &[dir.to_string_lossy().to_string()],
            &[recents.to_string_lossy().to_string()],
            &favs,
        );
        assert_eq!(res.items.len(), 6);
        assert_eq!(res.phone_recents_count, 1);
        assert_eq!(res.videos_count, 2);
        let png = res.items.iter().find(|i| i.name == "photo.png").unwrap();
        assert_eq!((png.width, png.height), (16, 12));
        assert_eq!(png.kind, "image");
        assert!(png.is_favorite);
        assert!(!png.is_screenshot);
        assert!(!png.is_animated);
        let rec = res.items.iter().find(|i| i.name == "Screenshot_phone_shot.png").unwrap();
        assert!(rec.is_phone_recent);
        assert!(rec.is_screenshot);
        let gif = res.items.iter().find(|i| i.name == "loop.gif").unwrap();
        assert!(gif.is_animated);
        let mp4 = res.items.iter().find(|i| i.name == "clip.mp4").unwrap();
        assert_eq!(mp4.kind, "video");
        assert_eq!(mp4.duration_secs, None);

        // Non-recursive scan excludes recents subdir
        let non_rec = scan_folders_with_options(
            &[dir.to_string_lossy().to_string()],
            &[],
            &favs,
            &HashMap::new(),
            &ScanOptions {
                recursive: false,
                show_hidden: false,
                max_workers: 2,
                sort_order: "name_asc".to_string(),
            },
        );
        assert!(!non_rec.items.iter().any(|i| i.name == "Screenshot_phone_shot.png"));
        assert_eq!(non_rec.items[0].name, "clip.mp4");

        // show_hidden includes .hidden/secret.png
        let with_hidden = scan_folders_with_options(
            &[dir.to_string_lossy().to_string()],
            &[],
            &favs,
            &HashMap::new(),
            &ScanOptions {
                recursive: true,
                show_hidden: true,
                max_workers: 2,
                sort_order: "name_desc".to_string(),
            },
        );
        assert!(with_hidden.items.iter().any(|i| i.name == "secret.png"));
        assert_eq!(with_hidden.items[0].name, "vector.svg");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
