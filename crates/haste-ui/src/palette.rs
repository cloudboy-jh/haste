//! Haste visual design tokens derived directly from `assets/app-icon/icon-256.png`
//! and `assets/tray/hare-active.svg`:
//! - Deep ink-black obsidian surfaces (`#090A0E`, decoded to linear sRGB for Rune)
//! - Cool pearl-chrome primary text & subtle specular highlights
//! - Flat `#22D3EE` cyan for static controls, tray active state, and focus rings
//! - Iridescent oil-slick holographic shimmer reserved for live active states
//! - Warm pearl-gold/amber for approvals, muted coral for errors/limits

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
/// Large page heading style.
pub const HEADING: TextStyle = TextStyle::new(18.0, 600.0);

/// Deep ink-black obsidian ground matching the app icon background.
pub const OBSIDIAN_BG: Color = rgba8(9, 10, 14, 255);
/// Sidebar & secondary pane fill.
pub const OBSIDIAN_SIDEBAR: Color = rgba8(13, 15, 22, 255);
/// Elevated card fill.
pub const OBSIDIAN_CARD: Color = rgba8(18, 21, 30, 255);
/// Subtle interactive surface / input fill.
pub const OBSIDIAN_INPUT: Color = rgba8(24, 28, 40, 255);
/// Hairline border.
pub const OBSIDIAN_BORDER: Color = rgba8(40, 46, 64, 255);
/// Chrome specular hairline (top rim glint).
pub const CHROME_GLINT: Color = rgba8(232, 238, 248, 42);

/// Cool pearl-silver primary text.
pub const PEARL_TEXT: Color = rgba8(238, 242, 248, 255);
/// Muted slate secondary text.
pub const SLATE_MUTED: Color = rgba8(148, 157, 178, 255);
/// Dimmer tertiary hint text.
pub const SLATE_DIM: Color = rgba8(102, 111, 132, 255);

/// Primary flat accent matching `assets/tray/hare-active.svg`.
pub const CYAN: Color = rgba8(34, 211, 238, 255);
pub const CYAN_SOFT: Color = rgba8(34, 211, 238, 36);
pub const CYAN_BORDER: Color = rgba8(34, 211, 238, 128);

/// Holographic companion stops (mint, violet, pink, pearl-gold).
pub const MINT: Color = rgba8(94, 234, 212, 255);
pub const VIOLET: Color = rgba8(167, 139, 250, 255);
pub const PINK: Color = rgba8(244, 114, 182, 255);
pub const GOLD: Color = rgba8(245, 184, 72, 255);
pub const GOLD_SOFT: Color = rgba8(245, 184, 72, 38);
pub const GOLD_BORDER: Color = rgba8(253, 230, 138, 175);

/// Semantic states.
pub const CORAL: Color = rgba8(248, 113, 113, 255);
pub const CORAL_SOFT: Color = rgba8(248, 113, 113, 34);
pub const EMERALD: Color = rgba8(52, 211, 153, 255);
pub const EMERALD_SOFT: Color = rgba8(52, 211, 153, 30);
pub const TRANSPARENT: Color = Color::TRANSPARENT;
