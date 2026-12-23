use image::imageops::FilterType;
use image::ImageFormat;
use md5::{Digest, Md5};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use url::Url;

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

/// Returns `(bytes, mime_type)` for a requested thumbnail, reusing or populating the
/// Freedesktop thumbnail cache (`~/.cache/thumbnails/{normal,large}`).
pub fn get_or_generate_thumbnail(
    source_path: &Path,
    tier: ThumbTier,
    cache_base: &Path,
) -> Result<(Vec<u8>, &'static str), String> {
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

    if thumb_path.is_file() {
        let thumb_mtime = file_mtime_secs(&thumb_path);
        if thumb_mtime >= src_mtime {
            if let Ok(bytes) = fs::read(&thumb_path) {
                return Ok((bytes, "image/png"));
            }
        }
    }

    let dyn_img = image::open(source_path).map_err(|e| format!("Decode image failed: {}", e))?;
    let max_px = tier.max_px();
    let resized = if dyn_img.width() > max_px || dyn_img.height() > max_px {
        dyn_img.resize(max_px, max_px, FilterType::Triangle)
    } else {
        dyn_img
    };

    if let Some(parent) = thumb_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp_path = thumb_path.with_extension("png.tmp");
    let mut png_bytes = Vec::new();
    {
        let mut cursor = std::io::Cursor::new(&mut png_bytes);
        resized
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
}
