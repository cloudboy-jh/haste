//! The application artwork and pill glyphs.

use rune::{Pixels, TrayIcon};
use std::sync::LazyLock;

// 96 px export of the iOS Hare.imageset artwork for small desktop controls.
pub(crate) const PILL_HARE: &[u8] = include_bytes!("../../../assets/tray/hare-pill.png");

fn pixels(png: &[u8], tint: Option<[u8; 3]>) -> Pixels {
    let mut image = rune::image::png_rgba8(png).expect("valid embedded icon");
    if let Some(rgb) = tint {
        for pixel in image.pixels_mut() {
            // Keep the eye and the folds in the printed artwork visible.
            for (channel, tint) in pixel.0.iter_mut().zip(rgb) {
                *channel = (u16::from(*channel) + u16::from(tint)).div_ceil(2) as u8;
            }
        }
    }
    Pixels::from_rgba(image.width(), image.height(), image.into_raw())
}

pub(crate) fn wordmark_pixels() -> &'static Pixels {
    static MARK: LazyLock<Pixels> = LazyLock::new(|| {
        pixels(
            include_bytes!("../../../ios/Haste/Assets.xcassets/Wordmark.imageset/wordmark.png"),
            None,
        )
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
        pixels(png, None)
    });
    APP.clone()
}

pub fn hare_active_pixels() -> Pixels {
    static ACTIVE: LazyLock<Pixels> = LazyLock::new(|| pixels(PILL_HARE, None));
    ACTIVE.clone()
}

// Transcript and flat pills draw the hare in Rune rather than the Mercury shader.
pub(crate) fn hare_command_pixels() -> &'static Pixels {
    static COMMAND: LazyLock<Pixels> = LazyLock::new(|| {
        let mut image = rune::image::png_rgba8(PILL_HARE).expect("valid embedded hare");
        for pixel in image.pixels_mut() {
            let [r, g, b, _] = pixel.0;
            let light = (0.21 * r as f32 + 0.72 * g as f32 + 0.07 * b as f32) / 255.0;
            let t = ((light - 0.43) / 0.34).clamp(0.0, 1.0);
            let silver = t * t * (3.0 - 2.0 * t);
            let shade = (0.24 + 1.8 * light).min(1.0);
            for (channel, (low, high)) in
                pixel
                    .0
                    .iter_mut()
                    .zip([(148., 250.), (82., 250.), (250., 255.)])
            {
                *channel = ((low + (high - low) * silver) * shade).round() as u8;
            }
        }
        Pixels::from_rgba(image.width(), image.height(), image.into_raw())
    });
    &COMMAND
}

pub fn hare_pearl_pixels() -> Pixels {
    static PEARL: LazyLock<Pixels> = LazyLock::new(|| pixels(PILL_HARE, Some([238, 242, 248])));
    PEARL.clone()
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
