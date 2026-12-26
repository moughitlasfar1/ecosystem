#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Work around WebKitGTK/GStreamer DMA-BUF blank/white video compositing on
    // Wayland + nouveau (Quadro K2100M / Mesa) unless explicitly overridden.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    ecosystem_gallery_lib::run();
}
