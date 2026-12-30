use image::ImageFormat;
use serde::Serialize;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use url::Url;

#[derive(Debug, Clone, Serialize)]
pub struct CopyResult {
    pub mode: String,  // "image" | "uri"
    pub label: String, // "Copied image" | "Copied file"
}

pub fn resolve_effective_mode(requested_mode: &str, is_video: bool, ext: &str) -> &'static str {
    if requested_mode.eq_ignore_ascii_case("uri") || is_video || ext.eq_ignore_ascii_case("svg") {
        "uri"
    } else {
        "image"
    }
}

pub fn build_uri_list_payload(path: &Path) -> Result<Vec<u8>, String> {
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let url = Url::from_file_path(&abs)
        .map_err(|_| format!("Cannot convert {} to file:// URI", path.display()))?;
    Ok(format!("{}\r\n", url.as_str()).into_bytes())
}

fn prepare_image_png_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "png" {
        return std::fs::read(path).map_err(|e| format!("Read PNG failed: {}", e));
    }
    let img = image::open(path).map_err(|e| format!("Decode image failed: {}", e))?;
    let mut out = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut out);
    img.write_to(&mut cursor, ImageFormat::Png)
        .map_err(|e| format!("Encode PNG for clipboard failed: {}", e))?;
    Ok(out)
}

fn pipe_to_command(program: &str, args: &[&str], payload: &[u8]) -> Result<(), std::io::Error> {
    // CRITICAL: stdout & stderr MUST be Stdio::null() because `wl-copy` forks a
    // background server inheriting open FDs; `.output()` would hang indefinitely.
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(payload)?;
        stdin.flush()?;
        drop(stdin);
    }

    let status = child.wait()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "{} exited with status {}",
            program, status
        )))
    }
}

pub(crate) fn write_wayland_or_x11_clipboard(mime: &str, payload: &[u8]) -> Result<(), String> {
    // Prefer wl-copy on Wayland (works cleanly on KDE Plasma 6 KWin Wayland).
    let mut last_err = match pipe_to_command("wl-copy", &["--type", mime], payload) {
        Ok(()) => return Ok(()),
        Err(e) => format!("wl-copy: {}", e),
    };

    // X11 fallback: xclip
    match pipe_to_command("xclip", &["-selection", "clipboard", "-t", mime, "-i"], payload) {
        Ok(()) => return Ok(()),
        Err(e) => last_err = format!("{}; xclip: {}", last_err, e),
    }

    // Secondary X11 text fallback for URI lists
    if mime == "text/uri-list" {
        match pipe_to_command("xsel", &["--clipboard", "--input"], payload) {
            Ok(()) => return Ok(()),
            Err(e) => last_err = format!("{}; xsel: {}", last_err, e),
        }
    }

    Err(format!(
        "Clipboard copy failed ({}). Ensure wl-clipboard is installed.",
        last_err
    ))
}

#[tauri::command]
pub async fn copy_media_to_clipboard(
    state: tauri::State<'_, crate::GalleryAppState>,
    path: String,
    mode: String,
    is_video: bool,
) -> Result<CopyResult, String> {
    let resolved_path = if let Some((id, name)) = crate::pixel_media::parse_pixel_path(&path) {
        state
            .pixel
            .materialize_local_file(&id, &name)
            .await?
            .to_string_lossy()
            .to_string()
    } else {
        path
    };
    tokio::task::spawn_blocking(move || {
        let p = Path::new(&resolved_path);
        if !p.is_file() {
            return Err(format!("File not found: {}", resolved_path));
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let effective = resolve_effective_mode(&mode, is_video, &ext);
        if effective == "uri" {
            let payload = build_uri_list_payload(p)?;
            write_wayland_or_x11_clipboard("text/uri-list", &payload)?;
            Ok(CopyResult {
                mode: "uri".to_string(),
                label: "Copied file".to_string(),
            })
        } else {
            let png = prepare_image_png_bytes(p)?;
            write_wayland_or_x11_clipboard("image/png", &png)?;
            Ok(CopyResult {
                mode: "image".to_string(),
                label: "Copied image".to_string(),
            })
        }
    })
    .await
    .map_err(|e| format!("Clipboard task failed: {}", e))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    #[test]
    fn resolves_effective_copy_mode() {
        assert_eq!(resolve_effective_mode("smart", false, "jpg"), "image");
        assert_eq!(resolve_effective_mode("smart", false, "png"), "image");
        assert_eq!(resolve_effective_mode("smart", false, "svg"), "uri");
        assert_eq!(resolve_effective_mode("smart", true, "mp4"), "uri");
        assert_eq!(resolve_effective_mode("image", true, "mp4"), "uri");
        assert_eq!(resolve_effective_mode("uri", false, "png"), "uri");
    }

    #[test]
    fn builds_encoded_uri_list_payload() {
        let dir = std::env::temp_dir().join(format!("eco-gal-clip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("my photo 1.png");
        std::fs::write(&file, b"png").unwrap();

        let payload = build_uri_list_payload(&file).unwrap();
        let text = String::from_utf8(payload).unwrap();
        assert!(text.starts_with("file:///"));
        assert!(text.contains("my%20photo%201.png"));
        assert!(text.ends_with("\r\n"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prepares_png_fast_path_and_converts_jpeg() {
        let dir = std::env::temp_dir().join(format!("eco-gal-clip-img-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let img = ImageBuffer::from_pixel(8, 8, Rgb([100u8, 150u8, 200u8]));
        let p_png = dir.join("a.png");
        let p_jpg = dir.join("b.jpg");
        img.save(&p_png).unwrap();
        img.save(&p_jpg).unwrap();

        let raw_png = std::fs::read(&p_png).unwrap();
        assert_eq!(prepare_image_png_bytes(&p_png).unwrap(), raw_png);

        let converted = prepare_image_png_bytes(&p_jpg).unwrap();
        assert!(converted.starts_with(b"\x89PNG\r\n\x1a\n"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
