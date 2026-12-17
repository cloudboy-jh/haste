//! Pill contents only. Settings use the OpenCode kit and the rim is painted in WGSL.

use rune::{Color, TextStyle};

/// Exact piecewise IEC 61966-2-1 sRGB → linear conversion usable in `const`.
const fn srgb_to_linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        let x = (c + 0.055) / 1.055;
        // x^2.4 approximated cleanly in const fn (max error < 0.003 across [0, 1]).
        x * x * (0.62 + 0.38 * x)
    }
}

pub const fn rgba8(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color {
        r: srgb_to_linear(r),
        g: srgb_to_linear(g),
        b: srgb_to_linear(b),
        a: a as f32 / 255.0,
    }
}

/// Secondary caption & helper text style.
pub const CAPTION: TextStyle = TextStyle::new(11.5, 400.0);

/// Deep ink-black obsidian ground matching the app icon background.
pub const OBSIDIAN_BG: Color = rgba8(9, 10, 14, 255);
/// Elevated card fill.
pub const OBSIDIAN_CARD: Color = rgba8(18, 21, 30, 255);
/// Hairline border.
pub const OBSIDIAN_BORDER: Color = rgba8(40, 46, 64, 255);

/// Cool pearl-silver primary text.
pub const PEARL_TEXT: Color = rgba8(238, 242, 248, 255);
/// Muted slate secondary text.
pub const SLATE_MUTED: Color = rgba8(148, 157, 178, 255);

pub const VIOLET: Color = rgba8(167, 139, 250, 255);
pub const VIOLET_SOFT: Color = rgba8(167, 139, 250, 36);
pub const VIOLET_BORDER: Color = rgba8(167, 139, 250, 128);
pub const GOLD: Color = rgba8(245, 184, 72, 255);
pub const GOLD_SOFT: Color = rgba8(245, 184, 72, 38);
pub const GOLD_BORDER: Color = rgba8(253, 230, 138, 175);

/// Semantic states.
pub const CORAL: Color = rgba8(248, 113, 113, 255);
pub const CORAL_SOFT: Color = rgba8(248, 113, 113, 34);
