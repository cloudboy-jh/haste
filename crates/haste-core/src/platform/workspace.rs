//! On-demand snapshots and verified placement. Display indices are zero-based in physical
//! desktop order (left to right, then top to bottom); spoken numbers start at 1.

use crate::error::{Error, Result};

#[cfg(any(windows, target_os = "macos", test))]
mod layout;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod win;
#[cfg(target_os = "macos")]
pub(crate) use mac::{
    arrange, command_press, display_for, interactive, move_window, pointer_display, voice_press,
};
#[cfg(windows)]
pub(crate) use shell::{command_press, interactive, voice_press};
#[cfg(windows)]
pub(crate) use win::{arrange, display_for, move_window};

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn arrange(
    _: u32,
    _: u64,
    _: crate::brain::Layout,
    _: Option<Display>,
) -> Result<String> {
    Err(Error::new("Window layouts require macOS or Windows."))
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn move_window(_: u32, _: u64, _: Display) -> Result<String> {
    Err(Error::new(
        "unsupported: window placement requires this platform.",
    ))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub primary: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Window {
    pub pid: u32,
    pub window_id: u64,
    pub display: usize,
    pub process_name: String,
    pub minimized: bool,
}

pub fn displays() -> Vec<Display> {
    #[cfg(windows)]
    return win::displays();
    #[cfg(target_os = "macos")]
    return mac::displays();
    #[cfg(not(any(windows, target_os = "macos")))]
    Vec::new()
}

pub fn windows() -> Vec<Window> {
    #[cfg(windows)]
    return win::windows();
    #[cfg(target_os = "macos")]
    return mac::windows();
    #[cfg(not(any(windows, target_os = "macos")))]
    Vec::new()
}

pub fn resolve_display(selector: &str, current: Option<usize>) -> Result<Display> {
    resolve(&displays(), selector, current)
}

fn resolve(displays: &[Display], selector: &str, current: Option<usize>) -> Result<Display> {
    let missing =
        || Error::new("No display matches that selection. Choose a connected display by number.");
    let ambiguous = || Error::new("More than one display matches. Choose a display by number.");
    let here = || {
        current
            .and_then(|index| displays.get(index))
            .ok_or_else(|| {
                Error::new("The current display is unknown. Choose a display by number.")
            })
    };
    let text = selector.trim().to_ascii_lowercase();
    let mut name = text.strip_prefix("the ").unwrap_or(&text);
    for noun in ["display", "monitor", "screen"] {
        if let Some(rest) = name.strip_prefix(noun).and_then(|s| s.strip_prefix(' ')) {
            name = rest.trim_start();
            break;
        }
        if let Some(rest) = name.strip_suffix(noun).and_then(|s| s.strip_suffix(' ')) {
            name = rest.trim_end();
            break;
        }
    }
    let unique = |predicate: &dyn Fn(&Display) -> bool| {
        let mut found = displays.iter().filter(|d| predicate(d));
        let first = found.next().ok_or_else(missing)?;
        if found.next().is_some() {
            return Err(ambiguous());
        }
        Ok(*first)
    };
    match name {
        "primary" | "main" => unique(&|d| d.primary),
        "this" | "current" | "here" => here().copied(),
        "other" => {
            let source = here()?;
            unique(&|d| !std::ptr::eq(d, source))
        }
        "left" | "leftmost" | "right" | "rightmost" | "top" | "topmost" | "upper" | "bottom"
        | "bottommost" | "lower" => {
            // A mere offset between stacked displays is not a left/right layout.
            // Require the entire display to lie on the requested side.
            if displays.len() < 2 {
                return Err(missing());
            }
            unique(&|d| {
                displays
                    .iter()
                    .all(|other| std::ptr::eq(d, other) || on_side(d, other, name))
            })
        }
        "to the left" | "left of this" | "to the right" | "right of this" | "above" | "below" => {
            let source = here()?;
            unique(&|d| on_side(d, source, name))
        }
        _ => {
            let number = name.strip_prefix('#').unwrap_or(name);
            parse_display_number(number)
                .and_then(|n| n.checked_sub(1))
                .and_then(|index| displays.get(index))
                .copied()
                .ok_or_else(missing)
        }
    }
}

fn parse_display_number(text: &str) -> Option<usize> {
    if let Ok(n) = text.parse::<usize>() {
        return Some(n);
    }
    match text {
        "one" | "first" | "1st" => Some(1),
        "two" | "second" | "2nd" => Some(2),
        "three" | "third" | "3rd" => Some(3),
        "four" | "fourth" | "4th" => Some(4),
        "five" | "fifth" | "5th" => Some(5),
        "six" | "sixth" | "6th" => Some(6),
        "seven" | "seventh" | "7th" => Some(7),
        "eight" | "eighth" | "8th" => Some(8),
        _ => None,
    }
}

fn on_side(d: &Display, other: &Display, direction: &str) -> bool {
    let left = |a: &Display, b: &Display| i64::from(a.x) + i64::from(a.width) <= i64::from(b.x);
    let above = |a: &Display, b: &Display| i64::from(a.y) + i64::from(a.height) <= i64::from(b.y);
    match direction {
        "left" | "leftmost" | "to the left" | "left of this" => left(d, other),
        "right" | "rightmost" | "to the right" | "right of this" => left(other, d),
        "top" | "topmost" | "upper" | "above" => above(d, other),
        "bottom" | "bottommost" | "lower" | "below" => above(other, d),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: Display = Display {
        x: 0,
        y: 0,
        width: 2560,
        height: 1440,
        scale: 1.5,
        primary: true,
    };
    const LEFT: Display = Display {
        x: -1920,
        y: -120,
        width: 1920,
        height: 1080,
        scale: 1.0,
        primary: false,
    };
    const ABOVE: Display = Display {
        x: 50,
        y: -1440,
        primary: false,
        ..MAIN
    };

    #[test]
    fn physical_positions_do_not_depend_on_scale_or_primary_order() {
        let screens = [LEFT, MAIN];
        assert_eq!(resolve(&screens, "The Left Monitor", None).unwrap(), LEFT);
        assert_eq!(resolve(&screens, "right", None).unwrap(), MAIN);
        assert_eq!(resolve(&screens, "primary", Some(0)).unwrap(), MAIN);
        assert_eq!(resolve(&screens, "this screen", Some(0)).unwrap(), LEFT);
        assert_eq!(resolve(&screens, "other", Some(1)).unwrap(), LEFT);
        assert_eq!(resolve(&screens, "display #2", None).unwrap(), MAIN);
        assert_eq!(resolve(&screens, "display two", Some(0)).unwrap(), MAIN);
        assert_eq!(resolve(&screens, "here", Some(0)).unwrap(), LEFT);
    }

    #[test]
    fn never_substitute_primary_for_a_missing_or_ambiguous_monitor() {
        let screens = [LEFT, MAIN, ABOVE];
        for (selector, current) in [
            ("this", None),
            ("here", None),
            ("this", Some(3)),
            ("other", Some(0)),
            ("other", None),
            ("right", None),
            ("to the right", Some(0)),
            ("0", None),
            ("4", None),
            ("", None),
        ] {
            assert!(resolve(&screens, selector, current).is_err(), "{selector}");
        }
        assert!(resolve(&[MAIN], "left", Some(0)).is_err());
        assert!(resolve(&[MAIN, ABOVE], "right", None).is_err());
        assert_eq!(resolve(&screens, "above", Some(1)).unwrap(), ABOVE);
        assert_eq!(resolve(&screens, "left", None).unwrap(), LEFT);
    }
}
