//! Embedded app and tray icon assets decoded once to RGBA8.

use rune::{Pixels, TrayIcon};
use std::io::Cursor;
use std::sync::LazyLock;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/app-icon/icon-128.png");
const TRAY_ACTIVE_PNG: &[u8] = include_bytes!("../../../assets/tray/hare-active@2x.png");
const TRAY_TEMPLATE_PNG: &[u8] = include_bytes!("../../../assets/tray/hareTemplate@2x.png");

#[derive(Clone)]
struct DecodedPng {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

fn decode_png(bytes: &[u8]) -> DecodedPng {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().expect("valid embedded PNG");
    let mut buf = vec![0; reader.output_buffer_size().expect("PNG buffer size")];
    let info = reader.next_frame(&mut buf).expect("decode embedded PNG");
    buf.truncate(info.buffer_size());

    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in buf.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in buf.chunks_exact(2) {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &g in &buf {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => vec![0; (info.width * info.height * 4) as usize],
    };

    DecodedPng {
        width: info.width,
        height: info.height,
        rgba,
    }
}

static APP_ICON_RAW: LazyLock<DecodedPng> = LazyLock::new(|| decode_png(APP_ICON_PNG));
static TRAY_ACTIVE_RAW: LazyLock<DecodedPng> = LazyLock::new(|| decode_png(TRAY_ACTIVE_PNG));
static TRAY_WHITE_RAW: LazyLock<DecodedPng> = LazyLock::new(|| {
    let mut d = decode_png(TRAY_TEMPLATE_PNG);
    // Template PNG is black-on-transparent; tint pearl-white for dark surfaces & Windows dark tray.
    for px in d.rgba.chunks_exact_mut(4) {
        if px[3] > 0 {
            px[0] = 238;
            px[1] = 242;
            px[2] = 248;
        }
    }
    d
});

/// Holographic hare app icon (`128×128`) for Settings & First-Run hero.
pub fn app_icon_pixels() -> Pixels {
    let raw = &*APP_ICON_RAW;
    Pixels::from_rgba(raw.width, raw.height, raw.rgba.clone())
}

/// Cyan (`#22D3EE`) active hare icon for the floating pill & active tray state.
pub fn hare_active_pixels() -> Pixels {
    let raw = &*TRAY_ACTIVE_RAW;
    Pixels::from_rgba(raw.width, raw.height, raw.rgba.clone())
}

/// Pearl-white hare silhouette for idle/neutral headers.
pub fn hare_pearl_pixels() -> Pixels {
    let raw = &*TRAY_WHITE_RAW;
    Pixels::from_rgba(raw.width, raw.height, raw.rgba.clone())
}

pub fn tray_icon_idle() -> TrayIcon {
    let raw = &*TRAY_WHITE_RAW;
    TrayIcon::rgba(raw.width, raw.height, raw.rgba.clone())
}

pub fn tray_icon_active() -> TrayIcon {
    let raw = &*TRAY_ACTIVE_RAW;
    TrayIcon::rgba(raw.width, raw.height, raw.rgba.clone())
}
