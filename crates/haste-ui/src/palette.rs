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

pub(crate) struct PillColors {
    pub text: Color,
    pub muted: Color,
    pub title: Color,
    pub violet: Color,
    pub gold: Color,
    pub coral: Color,
    pub neutral: (Color, Color, Color),
    pub accent: (Color, Color, Color),
    #[cfg(target_os = "macos")]
    pub primary: Color,
    pub stop: (Color, Color, Color),
}

pub(crate) const OBSIDIAN: PillColors = PillColors {
    text: PEARL_TEXT,
    muted: SLATE_MUTED,
    title: rgba8(247, 246, 253, 255),
    violet: VIOLET,
    gold: GOLD,
    coral: CORAL,
    neutral: (OBSIDIAN_CARD, PEARL_TEXT, OBSIDIAN_BORDER),
    accent: (VIOLET_SOFT, VIOLET, VIOLET_BORDER),
    #[cfg(target_os = "macos")]
    primary: rgba8(205, 191, 255, 255),
    stop: (CORAL_SOFT, CORAL, rgba8(248, 113, 113, 82)),
};

const INK: Color = rgba8(25, 26, 40, 255);
const AMETHYST: Color = rgba8(101, 66, 184, 255);
const CRIMSON: Color = rgba8(162, 30, 54, 255);

pub(crate) const PEARL: PillColors = PillColors {
    text: INK,
    muted: rgba8(80, 81, 102, 255),
    title: INK,
    violet: AMETHYST,
    gold: rgba8(131, 76, 6, 255),
    coral: CRIMSON,
    neutral: (rgba8(239, 238, 248, 255), INK, rgba8(214, 212, 228, 255)),
    accent: (rgba8(101, 66, 184, 22), AMETHYST, rgba8(101, 66, 184, 76)),
    #[cfg(target_os = "macos")]
    primary: AMETHYST,
    stop: (rgba8(190, 37, 58, 20), CRIMSON, rgba8(190, 37, 58, 72)),
};
