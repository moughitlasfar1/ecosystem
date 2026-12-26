use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageFormat};
use md5::{Digest, Md5};
use serde::Serialize;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

use crate::scanner::is_supported_video;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
pub struct ThumbCacheStats {
    pub total_bytes: u64,
    pub file_count: usize,
    pub cache_dir: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbTier {
    Normal, // 128px max per Freedesktop Thumbnail spec
    Large,  // 256px max per Freedesktop Thumbnail spec
}

impl ThumbTier {
    pub fn from_str(s: &str) -> Self {
        if s.eq_ignore_ascii_case("normal") {
            Self::Normal
        } else {
            Self::Large
        }
    }

    pub fn max_px(self) -> u32 {
        match self {
            Self::Normal => 128,
            Self::Large => 256,
        }
    }

    pub fn subdir(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Large => "large",
        }
    }
}

pub fn freedesktop_thumb_base_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from(".cache"))
        .join("thumbnails")
}

pub fn canonical_file_uri(path: &Path) -> Result<String, String> {
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    Url::from_file_path(&abs)
        .map(|u| u.to_string())
        .map_err(|_| format!("Cannot convert {:?} to file:// URI", path))
}

pub fn thumbnail_cache_path(base_dir: &Path, file_uri: &str, tier: ThumbTier) -> PathBuf {
    let digest = Md5::digest(file_uri.as_bytes());
    let name = format!("{}.png", hex::encode(digest));
    base_dir.join(tier.subdir()).join(name)
}

fn file_mtime_secs(path: &Path) -> u64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unique_tmp_path(target: &Path) -> PathBuf {
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stem = target
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("thumb");
    target.with_file_name(format!("{}.{}.{}.png.tmp", stem, pid, seq))
}

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn is_valid_png_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 24 || !bytes.starts_with(PNG_MAGIC) {
        return false;
    }
    image::load_from_memory(bytes)
        .map(|img| img.width() > 0 && img.height() > 0)
        .unwrap_or(false)
}

/// Returns `true` when a decoded PNG thumbnail is effectively solid black
/// (typical of a black intro/fade frame in videos).
pub fn is_nearly_black_png(bytes: &[u8]) -> bool {
    let Ok(img) = image::load_from_memory(bytes) else {
        return true;
    };
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return true;
    }
    let step_x = (w / 16).max(1) as usize;
    let step_y = (h / 16).max(1) as usize;
    let rgb = img.to_rgb8();
    let mut sampled = 0u32;
    let mut dark = 0u32;
    let mut max_luma = 0u8;
    for y in (0..h as usize).step_by(step_y) {
        for x in (0..w as usize).step_by(step_x) {
            let p = rgb.get_pixel(x as u32, y as u32);
            let luma = ((p[0] as u16 * 3 + p[1] as u16 * 6 + p[2] as u16) / 10) as u8;
            if luma > max_luma {
                max_luma = luma;
            }
            if luma < 12 {
                dark += 1;
            }
            sampled += 1;
        }
    }
    if sampled == 0 {
        return true;
    }
    max_luma < 16 || (dark as f32 / sampled as f32) > 0.98
}

fn try_read_cached(thumb_path: &Path, src_mtime: u64) -> Option<Vec<u8>> {
    let meta = fs::metadata(thumb_path).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() == 0 {
        let _ = fs::remove_file(thumb_path);
        return None;
    }
    let thumb_mtime = file_mtime_secs(thumb_path);
    if thumb_mtime < src_mtime {
        return None;
    }
    match fs::read(thumb_path) {
        Ok(bytes) if is_valid_png_bytes(&bytes) => Some(bytes),
        _ => {
            // Purge corrupt or truncated cached thumbnail so caller regenerates cleanly.
            let _ = fs::remove_file(thumb_path);
            None
        }
    }
}

fn run_ffmpegthumbnailer(source_path: &Path, tmp_path: &Path, max_px: u32, seek: &str) -> bool {
    let size_arg = max_px.to_string();
    let status = Command::new("ffmpegthumbnailer")
        .arg("-i")
        .arg(source_path)
        .arg("-o")
        .arg(tmp_path)
        .args(["-s", &size_arg, "-t", seek, "-c", "png"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    status.map(|s| s.success()).unwrap_or(false)
        && fs::metadata(tmp_path).map(|m| m.len() > 0).unwrap_or(false)
}

fn run_ffmpeg_extract(source_path: &Path, tmp_path: &Path, max_px: u32, seek: &str) -> bool {
    let vf = format!(
        "scale='min({max_px},iw)':'min({max_px},ih)':force_original_aspect_ratio=decrease"
    );
    let status = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-ss", seek, "-i"])
        .arg(source_path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &vf,
            "-f",
            "image2",
            "-c:v",
            "png",
        ])
        .arg(tmp_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    status.map(|s| s.success()).unwrap_or(false)
        && fs::metadata(tmp_path).map(|m| m.len() > 0).unwrap_or(false)
}

/// Generates or reuses a cached Freedesktop PNG thumbnail for a video file using
/// `ffmpegthumbnailer` (preferred) with `ffmpeg` frame-extraction fallback,
/// skipping solid-black intro frames when brighter frames are available.
pub fn generate_video_thumbnail(
    source_path: &Path,
    tier: ThumbTier,
    cache_base: &Path,
) -> Result<(Vec<u8>, &'static str), String> {
    let uri = canonical_file_uri(source_path)?;
    let thumb_path = thumbnail_cache_path(cache_base, &uri, tier);
    let src_mtime = file_mtime_secs(source_path);

    if let Some(bytes) = try_read_cached(&thumb_path, src_mtime) {
        return Ok((bytes, "image/png"));
    }

    if let Some(parent) = thumb_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let tmp_path = unique_tmp_path(&thumb_path);
    let max_px = tier.max_px();

    let attempts: &[(&str, &str)] = &[
        ("thumbnailer", "10%"),
        ("thumbnailer", "25%"),
        ("ffmpeg", "00:00:03"),
        ("ffmpeg", "00:00:01"),
        ("ffmpeg", "0"),
    ];

    let mut fallback_valid: Option<Vec<u8>> = None;
    let mut chosen: Option<Vec<u8>> = None;

    for (tool, seek) in attempts {
        let _ = fs::remove_file(&tmp_path);
        let ok = if *tool == "thumbnailer" {
            run_ffmpegthumbnailer(source_path, &tmp_path, max_px, seek)
        } else {
            run_ffmpeg_extract(source_path, &tmp_path, max_px, seek)
        };
        if !ok {
            continue;
        }
        let Ok(bytes) = fs::read(&tmp_path) else {
            continue;
        };
        if !is_valid_png_bytes(&bytes) {
            continue;
        }
        if !is_nearly_black_png(&bytes) {
            chosen = Some(bytes);
            break;
        }
        if fallback_valid.is_none() {
            fallback_valid = Some(bytes);
        }
    }
    let _ = fs::remove_file(&tmp_path);

    let Some(png_bytes) = chosen.or(fallback_valid) else {
        return Err("Failed to generate video thumbnail".to_string());
    };

    if let Ok(f) = File::create(&tmp_path) {
        use std::io::Write;
        let mut writer = BufWriter::new(f);
        if writer.write_all(&png_bytes).is_ok() && writer.flush().is_ok() {
            let _ = fs::rename(&tmp_path, &thumb_path);
        } else {
            let _ = fs::remove_file(&tmp_path);
        }
    }

    Ok((png_bytes, "image/png"))
}

/// Returns `(bytes, mime_type)` for a requested thumbnail, reusing or populating the
/// Freedesktop thumbnail cache (`~/.cache/thumbnails/{normal,large}`).
pub fn get_or_generate_thumbnail(
    source_path: &Path,
    tier: ThumbTier,
    cache_base: &Path,
) -> Result<(Vec<u8>, &'static str), String> {
    get_or_generate_thumbnail_with_options(source_path, tier, cache_base, true)
}

pub fn get_or_generate_thumbnail_with_options(
    source_path: &Path,
    tier: ThumbTier,
    cache_base: &Path,
    allow_video_thumbs: bool,
) -> Result<(Vec<u8>, &'static str), String> {
    if is_supported_video(source_path) {
        if !allow_video_thumbs {
            return Err("Video thumbnails disabled".to_string());
        }
        return generate_video_thumbnail(source_path, tier, cache_base);
    }

    let ext = source_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // SVGs are passed straight through so WebKitGTK renders them crisp at zero CPU cost.
    if ext == "svg" {
        let raw = fs::read(source_path).map_err(|e| format!("Read SVG failed: {}", e))?;
        return Ok((raw, "image/svg+xml"));
    }

    let uri = canonical_file_uri(source_path)?;
    let thumb_path = thumbnail_cache_path(cache_base, &uri, tier);
    let src_mtime = file_mtime_secs(source_path);

    if let Some(bytes) = try_read_cached(&thumb_path, src_mtime) {
        return Ok((bytes, "image/png"));
    }

    let dyn_img = image::open(source_path).map_err(|e| format!("Decode image failed: {}", e))?;
    let max_px = tier.max_px();
    let resized = if dyn_img.width() > max_px || dyn_img.height() > max_px {
        dyn_img.resize(max_px, max_px, FilterType::Triangle)
    } else {
        dyn_img
    };

    // Normalize to explicit 8-bit RGB/RGBA so 16-bit/palette/unusual layouts never
    // encode to solid black or corrupt PNG thumbnails in WebKitGTK.
    let normalized = if resized.color().has_alpha() {
        DynamicImage::ImageRgba8(resized.to_rgba8())
    } else {
        DynamicImage::ImageRgb8(resized.to_rgb8())
    };

    if let Some(parent) = thumb_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp_path = unique_tmp_path(&thumb_path);
    let mut png_bytes = Vec::new();
    {
        let mut cursor = std::io::Cursor::new(&mut png_bytes);
        normalized
            .write_to(&mut cursor, ImageFormat::Png)
            .map_err(|e| format!("Encode thumbnail failed: {}", e))?;
    }
    if let Ok(f) = File::create(&tmp_path) {
        use std::io::Write;
        let mut writer = BufWriter::new(f);
        if writer.write_all(&png_bytes).is_ok() && writer.flush().is_ok() {
            let _ = fs::rename(&tmp_path, &thumb_path);
        } else {
            let _ = fs::remove_file(&tmp_path);
        }
    }

    Ok((png_bytes, "image/png"))
}

pub fn get_cache_stats(cache_base: &Path) -> ThumbCacheStats {
    let mut total_bytes = 0u64;
    let mut file_count = 0usize;
    for sub in ["normal", "large"] {
        let dir = cache_base.join(sub);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            if p.extension().and_then(|e| e.to_str()) == Some("png") {
                if let Ok(meta) = entry.metadata() {
                    total_bytes = total_bytes.saturating_add(meta.len());
                    file_count += 1;
                }
            }
        }
    }
    ThumbCacheStats {
        total_bytes,
        file_count,
        cache_dir: cache_base.to_string_lossy().to_string(),
    }
}

pub fn clear_cache(cache_base: &Path) -> Result<ThumbCacheStats, String> {
    for sub in ["normal", "large"] {
        let dir = cache_base.join(sub);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            if name.ends_with(".png") || name.ends_with(".png.tmp") {
                let _ = fs::remove_file(&p);
            }
        }
    }
    Ok(get_cache_stats(cache_base))
}

pub fn prune_cache_to_limit(cache_base: &Path, limit_mb: u64) {
    if limit_mb == 0 {
        return;
    }
    let limit_bytes = limit_mb.saturating_mul(1024 * 1024);
    let target_bytes = (limit_bytes as f64 * 0.85) as u64;
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes = 0u64;

    for sub in ["normal", "large"] {
        let dir = cache_base.join(sub);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let p = entry.path();
            if !p.is_file() || p.extension().and_then(|e| e.to_str()) != Some("png") {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                let len = meta.len();
                let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
                total_bytes = total_bytes.saturating_add(len);
                files.push((p, len, mtime));
            }
        }
    }

    if total_bytes <= limit_bytes {
        return;
    }
    files.sort_by_key(|(_, _, mtime)| *mtime);
    for (p, len, _) in files {
        if total_bytes <= target_bytes {
            break;
        }
        if fs::remove_file(&p).is_ok() {
            total_bytes = total_bytes.saturating_sub(len);
        }
    }
}

pub fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    #[test]
    fn generates_and_caches_freedesktop_thumbnail() {
        let dir = std::env::temp_dir().join(format!("eco-gal-thumb-{}", std::process::id()));
        let cache = dir.join("cache");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("big.png");
        let img = ImageBuffer::from_pixel(600, 400, Rgb([200u8, 100u8, 50u8]));
        img.save(&src).unwrap();

        let (bytes1, mime1) = get_or_generate_thumbnail(&src, ThumbTier::Large, &cache).unwrap();
        assert_eq!(mime1, "image/png");
        let decoded = image::load_from_memory(&bytes1).unwrap();
        assert!(decoded.width() <= 256 && decoded.height() <= 256);

        let uri = canonical_file_uri(&src).unwrap();
        let expected_file = thumbnail_cache_path(&cache, &uri, ThumbTier::Large);
        assert!(expected_file.is_file());

        // Second read serves cached bytes
        let (bytes2, _) = get_or_generate_thumbnail(&src, ThumbTier::Large, &cache).unwrap();
        assert_eq!(bytes1, bytes2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mime_types_cover_all_video_extensions() {
        assert_eq!(mime_for_path(Path::new("a.mp4")), "video/mp4");
        assert_eq!(mime_for_path(Path::new("a.m4v")), "video/mp4");
        assert_eq!(mime_for_path(Path::new("a.mkv")), "video/x-matroska");
        assert_eq!(mime_for_path(Path::new("a.webm")), "video/webm");
        assert_eq!(mime_for_path(Path::new("a.mov")), "video/quicktime");
        assert_eq!(mime_for_path(Path::new("a.avi")), "video/x-msvideo");
    }

    #[test]
    fn cache_stats_clear_and_prune_work() {
        let dir = std::env::temp_dir().join(format!("eco-gal-cache-ops-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let large = dir.join("large");
        fs::create_dir_all(&large).unwrap();
        fs::write(large.join("a.png"), vec![1u8; 600_000]).unwrap();
        fs::write(large.join("b.png"), vec![2u8; 600_000]).unwrap();
        fs::write(large.join("ignore.txt"), b"keep").unwrap();

        let stats = get_cache_stats(&dir);
        assert_eq!(stats.file_count, 2);
        assert_eq!(stats.total_bytes, 1_200_000);

        // Limit 1 MB = 1_048_576 bytes -> should prune at least one file
        prune_cache_to_limit(&dir, 1);
        let after_prune = get_cache_stats(&dir);
        assert!(after_prune.total_bytes < 1_200_000);

        let cleared = clear_cache(&dir).unwrap();
        assert_eq!(cleared.file_count, 0);
        assert_eq!(cleared.total_bytes, 0);
        assert!(large.join("ignore.txt").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_and_zero_byte_cache_entries_are_regenerated() {
        let dir = std::env::temp_dir().join(format!("eco-gal-corrupt-{}", std::process::id()));
        let cache = dir.join("cache");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("valid.png");
        let img = ImageBuffer::from_pixel(120, 80, Rgb([40u8, 160u8, 220u8]));
        img.save(&src).unwrap();

        let uri = canonical_file_uri(&src).unwrap();
        let cached = thumbnail_cache_path(&cache, &uri, ThumbTier::Large);
        fs::create_dir_all(cached.parent().unwrap()).unwrap();

        // 0-byte cached file
        fs::write(&cached, b"").unwrap();
        let (bytes1, mime1) = get_or_generate_thumbnail(&src, ThumbTier::Large, &cache).unwrap();
        assert_eq!(mime1, "image/png");
        assert!(is_valid_png_bytes(&bytes1));

        // Corrupt cached file
        fs::write(&cached, b"not-a-valid-png-data").unwrap();
        let (bytes2, mime2) = get_or_generate_thumbnail(&src, ThumbTier::Large, &cache).unwrap();
        assert_eq!(mime2, "image/png");
        assert!(is_valid_png_bytes(&bytes2));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_nearly_black_png_vs_normal_image() {
        let mut black_bytes = Vec::new();
        let black = ImageBuffer::from_pixel(32, 32, Rgb([2u8, 2u8, 2u8]));
        DynamicImage::ImageRgb8(black)
            .write_to(&mut std::io::Cursor::new(&mut black_bytes), ImageFormat::Png)
            .unwrap();
        assert!(is_nearly_black_png(&black_bytes));

        let mut bright_bytes = Vec::new();
        let bright = ImageBuffer::from_pixel(32, 32, Rgb([120u8, 180u8, 90u8]));
        DynamicImage::ImageRgb8(bright)
            .write_to(&mut std::io::Cursor::new(&mut bright_bytes), ImageFormat::Png)
            .unwrap();
        assert!(!is_nearly_black_png(&bright_bytes));
    }
}
