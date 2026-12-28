//! The application artwork and pill glyphs.

use rune::{Pixels, TrayIcon};
use std::sync::LazyLock;

// 96 px export of the iOS Hare.imageset artwork for small desktop controls.
pub(crate) const PILL_HARE: &[u8] = include_bytes!("../../../assets/tray/hare-pill.png");

fn pixels(png: &[u8]) -> Pixels {
    let image = rune::image::png_rgba8(png).expect("valid embedded icon");
    Pixels::from_rgba(image.width(), image.height(), image.into_raw())
}

#[cfg(target_os = "macos")]
pub(crate) fn file_icon(name: &str, size: f32, muted: rune::Color) -> rune::El {
    use rune_theme_opencode::icons;

    macro_rules! mark {
        ($name:literal) => {{
            static IMAGE: LazyLock<Pixels> = LazyLock::new(|| {
                pixels(include_bytes!(concat!(
                    "../../../ios/Haste/FileTypes/",
                    $name,
                    ".png"
                )))
            });
            rune::el().size(size, size).pixels(&IMAGE)
        }};
    }

    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let lower;
    let ext = if ext.bytes().any(|b| b.is_ascii_uppercase()) {
        lower = ext.to_ascii_lowercase();
        lower.as_str()
    } else {
        ext
    };
    match ext {
        "rs" => mark!("rust"),
        "swift" => mark!("swift"),
        "ts" | "mts" | "cts" => mark!("typescript"),
        "js" | "mjs" | "cjs" => mark!("javascript"),
        "py" | "pyi" | "pyw" => mark!("python"),
        "go" => mark!("go"),
        "kt" | "kts" => mark!("kotlin"),
        "rb" => mark!("ruby"),
        "java" => mark!("java"),
        "html" | "htm" => mark!("html"),
        "css" => mark!("css"),
        "jsx" | "tsx" => mark!("react"),
        "vue" => mark!("vue"),
        "md" | "markdown" | "mdx" => mark!("markdown"),
        "json" | "jsonc" | "jsonl" => mark!("json"),
        "toml" => mark!("toml"),
        "yaml" | "yml" => mark!("yaml"),
        "sh" | "bash" | "zsh" | "fish" => mark!("shell"),
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "heic" | "ico" => {
            rune::icon(&icons::PHOTO, size).color(muted)
        }
        "ini" | "conf" | "cfg" | "config" | "plist" | "xcconfig" => {
            rune::icon(&crate::settings::controls::GEAR, size).color(muted)
        }
        "lock" => rune::icon(&icons::LOCK, size).color(muted),
        _ => rune::icon(&icons::FILE_DOCUMENT, size).color(muted),
    }
    .a11y_hidden()
}

pub(crate) fn wordmark_pixels() -> &'static Pixels {
    static MARK: LazyLock<Pixels> = LazyLock::new(|| {
        pixels(include_bytes!(
            "../../../ios/Haste/Assets.xcassets/Wordmark.imageset/wordmark.png"
        ))
    });
    &MARK
}

/// Boxed app icon for the tray panel.
pub fn app_icon_pixels() -> Pixels {
    static APP: LazyLock<Pixels> = LazyLock::new(|| {
        let png: &[u8] = if *crate::DEV {
            include_bytes!("../../../assets/app-icon/dev-128.png")
        } else {
            include_bytes!("../../../assets/app-icon/icon-128.png")
        };
        pixels(png)
    });
    APP.clone()
}

pub fn hare_active_pixels() -> Pixels {
    static ACTIVE: LazyLock<Pixels> = LazyLock::new(|| pixels(PILL_HARE));
    ACTIVE.clone()
}

/// AppKit tints the 18 pt silhouette. Other hosts use the detailed tray
/// artwork at each small-icon scale so the ear gap and eye survive fractional DPI.
pub(crate) fn tray_icon(dark_background: bool) -> TrayIcon {
    #[cfg(target_os = "macos")]
    const FRAMES: &[&[u8]] = &[
        include_bytes!("../../../assets/tray/status-macos-18.png"),
        include_bytes!("../../../assets/tray/status-macos-36.png"),
    ];
    #[cfg(not(target_os = "macos"))]
    const FRAMES: &[&[u8]] = &[
        include_bytes!("../../../assets/tray/status-16.png"),
        include_bytes!("../../../assets/tray/status-20.png"),
        include_bytes!("../../../assets/tray/status-24.png"),
        include_bytes!("../../../assets/tray/status-28.png"),
        include_bytes!("../../../assets/tray/status-32.png"),
        include_bytes!("../../../assets/tray/status-36.png"),
        include_bytes!("../../../assets/tray/status-40.png"),
        include_bytes!("../../../assets/tray/status-48.png"),
        include_bytes!("../../../assets/tray/status-56.png"),
        include_bytes!("../../../assets/tray/status-64.png"),
    ];
    let template = cfg!(target_os = "macos");
    let side = if template { 18.0 } else { 16.0 };
    FRAMES
        .iter()
        .map(|png| {
            let mut image = rune::image::png_rgba8(png).expect("valid embedded tray icon");
            if !template && dark_background {
                for pixel in image.pixels_mut() {
                    pixel.0[..3].fill(255);
                }
            }
            TrayIcon::rgba(image.width(), image.height(), image.into_raw())
        })
        .reduce(TrayIcon::with_representation)
        .unwrap()
        .point_size(side, side)
        .template(template)
}
