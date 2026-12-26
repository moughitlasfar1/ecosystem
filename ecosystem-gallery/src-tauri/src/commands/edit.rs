use image::{DynamicImage, GenericImageView, ImageFormat};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::commands::clipboard::write_wayland_or_x11_clipboard;

#[derive(Debug, Clone, Deserialize)]
pub struct EditParams {
    pub path: String,
    pub crop_preset: String, // "free" | "1:1" | "16:9" | "9:16"
    pub crop_x: Option<f32>,
    pub crop_y: Option<f32>,
    pub crop_w: Option<f32>,
    pub crop_h: Option<f32>,
    pub rotate_deg: i32,
    pub flip_h: bool,
    pub flip_v: bool,
    #[serde(default = "default_true")]
    pub strip_exif: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
pub struct EditEstimate {
    pub orig_width: u32,
    pub orig_height: u32,
    pub orig_bytes: u64,
    pub new_width: u32,
    pub new_height: u32,
    pub est_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct EditSaveResult {
    pub saved_path: String,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
}

fn format_for_ext(ext: &str) -> ImageFormat {
    match ext {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::WebP,
        "bmp" => ImageFormat::Bmp,
        _ => ImageFormat::Png,
    }
}

fn ext_for_save(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "jpg",
        "webp" => "webp",
        "bmp" => "bmp",
        _ => "png",
    }
}

/// Computes a non-destructive destination path (`<stem>_edited.<ext>`, `_edited_2`, ...).
pub fn next_edited_path(orig: &Path) -> PathBuf {
    let parent = orig.parent().unwrap_or_else(|| Path::new("."));
    let stem = orig
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image");
    let ext = ext_for_save(orig);
    let first = parent.join(format!("{}_edited.{}", stem, ext));
    if !first.exists() {
        return first;
    }
    for n in 2..=999 {
        let candidate = parent.join(format!("{}_edited_{}.{}", stem, n, ext));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{}_edited_{}.{}", stem, std::process::id(), ext))
}

/// Applies rotate, flip, and crop transforms non-destructively in memory.
pub fn apply_edits(mut img: DynamicImage, params: &EditParams) -> DynamicImage {
    let rot = params.rotate_deg.rem_euclid(360);
    img = match rot {
        90 => img.rotate90(),
        180 => img.rotate180(),
        270 => img.rotate270(),
        _ => img,
    };

    if params.flip_h {
        img = img.fliph();
    }
    if params.flip_v {
        img = img.flipv();
    }

    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return img;
    }

    let (cx, cy, cw, ch) = match params.crop_preset.as_str() {
        "1:1" => {
            let side = w.min(h);
            ((w - side) / 2, (h - side) / 2, side, side)
        }
        "16:9" => centered_aspect_crop(w, h, 16.0, 9.0),
        "9:16" => centered_aspect_crop(w, h, 9.0, 16.0),
        "free" => {
            let fx = params.crop_x.unwrap_or(0.0).clamp(0.0, 0.95);
            let fy = params.crop_y.unwrap_or(0.0).clamp(0.0, 0.95);
            let fw = params.crop_w.unwrap_or(1.0 - fx).clamp(0.05, 1.0 - fx);
            let fh = params.crop_h.unwrap_or(1.0 - fy).clamp(0.05, 1.0 - fy);
            let x = ((fx * w as f32).round() as u32).min(w - 1);
            let y = ((fy * h as f32).round() as u32).min(h - 1);
            let cw = ((fw * w as f32).round() as u32).max(1).min(w - x);
            let ch = ((fh * h as f32).round() as u32).max(1).min(h - y);
            (x, y, cw, ch)
        }
        _ => (0, 0, w, h),
    };

    if cx == 0 && cy == 0 && cw == w && ch == h {
        img
    } else {
        img.crop_imm(cx, cy, cw, ch)
    }
}

fn centered_aspect_crop(w: u32, h: u32, ar_w: f64, ar_h: f64) -> (u32, u32, u32, u32) {
    let target = ar_w / ar_h;
    let current = w as f64 / h as f64;
    if (current - target).abs() < 0.001 {
        return (0, 0, w, h);
    }
    if current > target {
        let cw = ((h as f64 * target).round() as u32).max(1).min(w);
        ((w - cw) / 2, 0, cw, h)
    } else {
        let ch = ((w as f64 / target).round() as u32).max(1).min(h);
        (0, (h - ch) / 2, w, ch)
    }
}

fn encode_clean(img: &DynamicImage, format: ImageFormat) -> Result<Vec<u8>, String> {
    // Re-encoding through the `image` crate omits EXIF/GPS/camera metadata segments cleanly.
    let normalized = match format {
        ImageFormat::Jpeg => DynamicImage::ImageRgb8(img.to_rgb8()),
        _ => {
            if img.color().has_alpha() {
                DynamicImage::ImageRgba8(img.to_rgba8())
            } else {
                DynamicImage::ImageRgb8(img.to_rgb8())
            }
        }
    };
    let mut out = Vec::new();
    normalized
        .write_to(&mut std::io::Cursor::new(&mut out), format)
        .map_err(|e| format!("Encode edited image failed: {}", e))?;
    Ok(out)
}

fn load_raster(path: &Path) -> Result<DynamicImage, String> {
    if !path.is_file() {
        return Err(format!("Image not found: {}", path.display()));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "svg" {
        return Err("Quick Edit is only supported for raster images (not SVG).".to_string());
    }
    image::open(path).map_err(|e| format!("Open image failed: {}", e))
}

#[tauri::command]
pub async fn estimate_edited_image(params: EditParams) -> Result<EditEstimate, String> {
    tokio::task::spawn_blocking(move || {
        let p = PathBuf::from(&params.path);
        let orig_bytes = fs::metadata(&p).map_err(|e| e.to_string())?.len();
        let img = load_raster(&p)?;
        let (orig_width, orig_height) = img.dimensions();
        let edited = apply_edits(img, &params);
        let (new_width, new_height) = edited.dimensions();
        let orig_pixels = (orig_width as u64).saturating_mul(orig_height as u64).max(1);
        let new_pixels = (new_width as u64).saturating_mul(new_height as u64);
        let exif_savings = if params.strip_exif { 0.96_f64 } else { 1.0_f64 };
        let est_bytes = ((orig_bytes as f64) * (new_pixels as f64 / orig_pixels as f64) * exif_savings)
            .round() as u64;
        Ok(EditEstimate {
            orig_width,
            orig_height,
            orig_bytes,
            new_width,
            new_height,
            est_bytes: est_bytes.max(128),
        })
    })
    .await
    .map_err(|e| format!("Estimate task failed: {}", e))?
}

#[tauri::command]
pub async fn save_edited_image(params: EditParams) -> Result<EditSaveResult, String> {
    tokio::task::spawn_blocking(move || {
        let p = PathBuf::from(&params.path);
        let img = load_raster(&p)?;
        let edited = apply_edits(img, &params);
        let (width, height) = edited.dimensions();
        let out_ext = ext_for_save(&p);
        let format = format_for_ext(out_ext);
        let bytes = encode_clean(&edited, format)?;
        let dest = next_edited_path(&p);
        let tmp = dest.with_extension(format!("{}.tmp", out_ext));
        {
            let mut f = File::create(&tmp).map_err(|e| format!("Create temp file failed: {}", e))?;
            f.write_all(&bytes)
                .map_err(|e| format!("Write temp file failed: {}", e))?;
            f.flush().map_err(|e| format!("Flush temp file failed: {}", e))?;
        }
        fs::rename(&tmp, &dest).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Save edited image failed: {}", e)
        })?;
        Ok(EditSaveResult {
            saved_path: dest.to_string_lossy().to_string(),
            width,
            height,
            size_bytes: bytes.len() as u64,
        })
    })
    .await
    .map_err(|e| format!("Save edit task failed: {}", e))?
}

#[tauri::command]
pub async fn copy_edited_image_to_clipboard(params: EditParams) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let p = PathBuf::from(&params.path);
        let img = load_raster(&p)?;
        let edited = apply_edits(img, &params);
        let png = encode_clean(&edited, ImageFormat::Png)?;
        write_wayland_or_x11_clipboard("image/png", &png)?;
        Ok("Copied edited PNG".to_string())
    })
    .await
    .map_err(|e| format!("Copy edit task failed: {}", e))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    #[test]
    fn applies_crop_rotate_and_flip_cleanly() {
        let img = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(400, 200, Rgb([10, 90, 200])));

        let p_sq = EditParams {
            path: String::new(),
            crop_preset: "1:1".into(),
            crop_x: None,
            crop_y: None,
            crop_w: None,
            crop_h: None,
            rotate_deg: 0,
            flip_h: false,
            flip_v: false,
            strip_exif: true,
        };
        assert_eq!(apply_edits(img.clone(), &p_sq).dimensions(), (200, 200));

        let p_rot = EditParams {
            crop_preset: "16:9".into(),
            rotate_deg: 90,
            flip_h: true,
            flip_v: true,
            ..p_sq
        };
        let rotated = apply_edits(img, &p_rot);
        assert_eq!(rotated.width(), 200);
        assert_eq!(rotated.height(), 113);
    }

    #[test]
    fn next_edited_path_never_overwrites_original() {
        let dir = std::env::temp_dir().join(format!("eco-gal-edit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let orig = dir.join("photo.jpg");
        fs::write(&orig, b"orig").unwrap();

        let first = next_edited_path(&orig);
        assert_eq!(first.file_name().unwrap().to_str().unwrap(), "photo_edited.jpg");
        fs::write(&first, b"edited1").unwrap();

        let second = next_edited_path(&orig);
        assert_eq!(second.file_name().unwrap().to_str().unwrap(), "photo_edited_2.jpg");

        let _ = fs::remove_dir_all(&dir);
    }
}
