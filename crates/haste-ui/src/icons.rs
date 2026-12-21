//! The application artwork and the two separate pill glyphs.

use rune::{Pixels, TrayIcon};
use std::sync::LazyLock;

fn pixels(png: &[u8], tint: Option<[u8; 3]>) -> Pixels {
    let mut image = rune::image::png_rgba8(png).expect("valid embedded icon");
    if let Some(rgb) = tint {
        for pixel in image.pixels_mut() {
            pixel.0[..3].copy_from_slice(&rgb);
        }
    }
    Pixels::from_rgba(image.width(), image.height(), image.into_raw())
}

/// Original holographic hare for the sidebar and onboarding.
pub fn app_icon_pixels() -> Pixels {
    static APP: LazyLock<Pixels> = LazyLock::new(|| {
        pixels(
            include_bytes!("../../../assets/app-icon/icon-128.png"),
            None,
        )
    });
    APP.clone()
}

pub fn hare_active_pixels() -> Pixels {
    static ACTIVE: LazyLock<Pixels> = LazyLock::new(|| {
        pixels(
            include_bytes!("../../../assets/tray/hare-active@2x.png"),
            None,
        )
    });
    ACTIVE.clone()
}

pub fn hare_pearl_pixels() -> Pixels {
    static PEARL: LazyLock<Pixels> = LazyLock::new(|| {
        pixels(
            include_bytes!("../../../assets/tray/hareTemplate@2x.png"),
            Some([238, 242, 248]),
        )
    });
    PEARL.clone()
}

/// AppKit tints the template itself. Other hosts receive straight RGBA at
/// each small-icon scale so the ear gap and eye survive fractional DPI.
pub(crate) fn tray_icon(dark_background: bool) -> TrayIcon {
    #[cfg(target_os = "macos")]
    const FRAMES: &[&[u8]] = &[
        include_bytes!("../../../assets/tray/status-18.png"),
        include_bytes!("../../../assets/tray/status-36.png"),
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
