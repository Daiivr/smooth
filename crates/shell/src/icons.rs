//! Where pictures come from. A key is an app id, a path, or one of these prefixes.
use smooth_platform::image::Pixels;
use smooth_platform::{apps, image, wins};
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

/// Pixels of an app icon; depends on how fine the screens are.
pub static SIZE: AtomicI32 = AtomicI32::new(64);

/// Pictures that came with notifications.
pub const FACE: &str = "face:";

/// Pictures to look at closely: only a few of them are kept.
pub const BIG: &str = "big:";

pub const CLAUDE: &str = "plan:claude";
pub const CODEX: &str = "plan:codex";

/// Slow; runs on a worker thread. `window` is one of the app's, if it has any.
pub fn load(key: &str, window: Option<isize>) -> Option<Pixels> {
    // Render the marks without the launcher tiles. These are cached alongside the
    // other icons and work even if the user only has the command-line tools.
    if key == CLAUDE {
        return image::decode(include_bytes!("../res/lobe-icons/claude-color.png"), 64).ok();
    }
    if key == CODEX {
        let mut icon = image::decode(include_bytes!("../res/lobe-icons/codex.png"), 64).ok()?;
        // Tint the transparent mask in premultiplied BGRA, including its antialiased edges.
        for (y, row) in icon.bgra.chunks_exact_mut(icon.w as usize * 4).enumerate() {
            let t = y as f32 / icon.h as f32;
            for p in row.as_chunks_mut::<4>().0 {
                let a = p[3] as f32 / 255.0;
                p[0] = p[3];
                p[1] = ((184.0 - 87.0 * t) * a).round() as u8;
                p[2] = ((158.0 - 85.0 * t) * a).round() as u8;
            }
        }
        return Some(icon);
    }
    if let Some(p) = key.strip_prefix("preview:") {
        return apps::preview(p, 256);
    }
    if let Some(p) = key.strip_prefix(BIG) {
        return image::load(p, crate::jobs::BIG).ok().or_else(|| apps::preview(p, 256));
    }
    if let Some(p) = key.strip_prefix("wall:") {
        return image::load(p, 280).ok();
    }
    if let Some(p) = key.strip_prefix(FACE) {
        return image::load(p, 128).ok();
    }
    if key.starts_with("tray:") || key.is_empty() {
        return None;
    }
    let ext = std::path::Path::new(key).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    // An icon chosen by the user.
    if key.contains(":\\") && ["png", "jpg", "jpeg", "ico", "webp", "bmp"].contains(&ext.as_str()) {
        return image::load(key, 96).ok();
    }
    // Without an icon in the program Windows would only give a blank one.
    let own = window.filter(|_| ext == "exe" && !apps::has_icon(key)).and_then(wins::icon);
    own.or_else(|| apps::icon(key, SIZE.load(Relaxed))).or_else(|| apps::sender_icon(key))
}
