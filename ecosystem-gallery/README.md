# Ecosystem Gallery

A lightweight, native Linux photo & video gallery built with **Rust + Tauri v2 + Svelte 5** for **CachyOS / KDE Plasma Wayland** (tuned for low idle CPU/RAM with zero `backdrop-filter` or heavy CSS blur).

## Features

- **Appearance & Theme Library:** Match System, **Light**, and **12 dark styles** (`Dark`, `Midnight`, `Graphite`, `OLED Black`, `Mocha`, `Forest`, `Aubergine`, `Arctic Night`, `Ocean`, `Crimson`, `Slate`, `Espresso`) paired with **Auto** + **17 curated accent colors**.
- **Full Video Support:** Indexes `mp4`, `mkv`, `webm`, `mov`, `avi`, and `m4v` with lazy `ffprobe` metadata cached in SQLite, Freedesktop cached thumbnails via `ffmpegthumbnailer` (with black-frame skipping and corrupt-cache regeneration), a token-protected loopback HTTP streaming server with full chunked `Range` (`206 Partial Content` / `200 OK`) scrubbing, and **auto-open in `mpv`** for heavy videos (`AV1` / `HEVC` / `>1080p`, toggleable in Settings → Viewer & Video). Includes Linux Wayland `nouveau` safeguards (`WEBKIT_DISABLE_DMABUF_RENDERER=1`, `WEBKIT_GST_DMABUF_SINK_DISABLED=1`, and HW-decoder rank guard).
- **Ultra-Fast Wayland Clipboard:** Non-blocking async `wl-copy` integration (`Ctrl+C` smart image/file copy, `Ctrl+Shift+C` `text/uri-list` for Dolphin/file managers).
- **Smart Search (`/`):** Instant case-insensitive search across filename, folder, extension, and formatted date with tokens: `type:video`, `type:image`, `fav`, `today`, `week`, `pixel`, `screenshot`.
- **Command Palette (`Ctrl+K`):** Keyboard-first launcher for views, folders, themes, accents, and actions.
- **Side-by-Side Compare (`V`):** Multi-select 2–4 items for synchronized zoom/pan comparison with quick Keep/Trash controls.
- **Quick Edit & Strip EXIF (`E`):** Non-destructive Rust edits (crop presets `Free` / `1:1` / `16:9` / `9:16`, rotate 90° L/R, flip H/V, privacy EXIF stripping) saved as a copy or copied straight to Wayland clipboard.
- **Duplicate Cleaner:** Exact SHA-256 and perceptual duplicate detection with best-copy highlighting and safe Linux Trash deletion.
- **Local Memory Strip:** 100% local SQLite highlights (`On This Day`, `This Weekend`, `Recent Videos`), dismissible and configurable in Settings.
- **Ecosystem IPC & 1-Click Android TV Cast:** Exposes `/run/user/$UID/ecosystem-gallery.sock`, reacts to live Pixel Drop folders, and casts single images (`C`) or Ambient Slideshows (`Shift+C`) through Ecosystem PC Hub with automatic Android TV ADB wake/pair.
- **Google Photos Auto-Upload:** PKCE loopback OAuth integration with KWallet / Secret Service keyring storage (bring your own Google Desktop OAuth Client ID & Secret).

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+K` | Open Command Palette |
| `Ctrl+,` | Open / close Settings |
| `/` | Focus Smart Search (`Esc` clears) |
| `←` / `→` | Navigate media (or seek in video) |
| `Shift+←` / `Shift+→` | Seek video ±15s |
| `Space` | Play / pause video |
| `M` | Mute / unmute video |
| `O` | Open video externally in `mpv` |
| `F` | Toggle Favorite |
| `E` | Open Quick Edit & Strip EXIF bar in Lightbox |
| `V` | Side-by-side Split Compare (2–4 selected items) |
| `Ctrl+C` | Fast Wayland copy (image or video URI) |
| `Ctrl+Shift+C` | Copy file URI (`text/uri-list`) |
| `C` | Cast current image to Android TV |
| `Shift+C` | Start TV Ambient Slideshow |
| `Del` | Move to Trash |
| `Esc` | Close modal / palette / Lightbox |

## CachyOS / Arch Runtime Dependencies

```bash
sudo pacman -S --needed \
  gst-plugins-good gst-plugins-bad gst-plugins-ugly gst-libav gst-plugin-dav1d \
  ffmpeg ffmpegthumbnailer wl-clipboard mpv kdialog
```

## Development & Build

```bash
cd ecosystem-gallery
npm install

# Verify types, Rust tests, and zero-blur constraint
npx tsc --noEmit
cargo test --manifest-path src-tauri/Cargo.toml
npm run build

# Build release binary & bundles (embeds dist/)
npm run tauri build
```

Built binary: `src-tauri/target/release/ecosystem-gallery` (optionally install to `~/.local/bin/ecosystem-gallery`).

### Updating the App Icon

```bash
npx tauri icon /path/to/gallery-icon.png
```
