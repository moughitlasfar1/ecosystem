#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
fn set_env_default(key: &str, value: &str) {
    if std::env::var_os(key).is_none() {
        std::env::set_var(key, value);
    }
}

fn main() {
    // Work around WebKitGTK/GStreamer DMA-BUF, GL video sink, and compositor
    // row-stride corruption on Wayland + nouveau (Quadro K2100M / Mesa) unless
    // explicitly overridden by the user.
    #[cfg(target_os = "linux")]
    {
        set_env_default("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        set_env_default("WEBKIT_GST_DMABUF_SINK_DISABLED", "1");
        set_env_default(
            "GST_PLUGIN_FEATURE_RANK",
            "vaapidecodebin:NONE,vah264dec:NONE,vah265dec:NONE,vavp9dec:NONE,vaav1dec:NONE,vapostproc:NONE,nvh264dec:NONE,nvdec:NONE,nvmpeg2videodec:NONE,nvmpeg4videodec:NONE,nvmpegvideodec:NONE,nvjpegdec:NONE",
        );
    }

    ecosystem_gallery_lib::run();
}
