//! Chromium on Windows lays out screen DIPs from the primary monitor outwards.
//! Dividing a secondary monitor's absolute origin by its own scale is wrong.
use super::unavailable;
use crate::error::{Error, Result};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Display {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale: f64,
    primary: bool,
}

#[derive(Clone, Copy, Deserialize)]
struct Rect {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
}

impl Rect {
    fn right(self) -> i64 {
        i64::from(self.left) + i64::from(self.width)
    }

    fn bottom(self) -> i64 {
        i64::from(self.top) + i64::from(self.height)
    }

    fn valid(self) -> bool {
        self.width > 0
            && self.height > 0
            && self.right() <= i64::from(i32::MAX)
            && self.bottom() <= i64::from(i32::MAX)
    }

    fn overlap(self, other: Self) -> (i64, i64) {
        (
            self.right().min(other.right()) - i64::from(self.left.max(other.left)),
            self.bottom().min(other.bottom()) - i64::from(self.top.max(other.top)),
        )
    }
}

impl Display {
    fn physical(&self) -> Rect {
        Rect {
            left: self.x,
            top: self.y,
            width: self.width,
            height: self.height,
        }
    }

    fn dips(&self) -> Rect {
        // Chromium encloses the scaled rectangle, including fractional edges.
        let extent = |start: i32, end: i64| {
            ((end as f64 / self.scale).ceil() - (f64::from(start) / self.scale).floor()) as u32
        };
        Rect {
            left: 0,
            top: 0,
            width: extent(self.x, self.physical().right()),
            height: extent(self.y, self.physical().bottom()),
        }
    }

    fn adjacent(&self, parent: &Self, anchor: Rect) -> Option<Rect> {
        let a = parent.physical();
        let b = self.physical();
        let mut child = self.dips();
        // Along the shared edge Chromium preserves aligned ends, otherwise the
        // offset is relative to the monitor that contains the adjoining end.
        let offset = |start: i64, end: i64, span: i64| {
            if end == 0 && start != 0 {
                span
            } else if start >= 0 {
                (start as f64 / parent.scale).floor() as i64
            } else if end <= 0 {
                span - (-end as f64 / parent.scale).floor() as i64
            } else {
                (start as f64 / self.scale).floor() as i64
            }
        };
        let (left, top) = match a.overlap(b) {
            (0, h) if h > 0 => (
                if b.left < a.left {
                    i64::from(anchor.left) - i64::from(child.width)
                } else {
                    anchor.right()
                },
                i64::from(anchor.top)
                    + offset(
                        i64::from(b.top) - i64::from(a.top),
                        b.bottom() - a.bottom(),
                        i64::from(anchor.height) - i64::from(child.height),
                    ),
            ),
            (w, 0) if w > 0 => (
                i64::from(anchor.left)
                    + offset(
                        i64::from(b.left) - i64::from(a.left),
                        b.right() - a.right(),
                        i64::from(anchor.width) - i64::from(child.width),
                    ),
                if b.top < a.top {
                    i64::from(anchor.top) - i64::from(child.height)
                } else {
                    anchor.bottom()
                },
            ),
            _ => return None,
        };
        child.left = left.try_into().ok()?;
        child.top = top.try_into().ok()?;
        child.valid().then_some(child)
    }
}

pub(super) struct Layout {
    screens: Vec<Rect>,
    selected: usize,
}

impl Layout {
    pub(super) fn select(target: &Display, all: &[Display]) -> Result<Self> {
        let invalid = || Error::new("Invalid or ambiguous browser display layout.");
        let selected = all.iter().position(|d| d == target).ok_or_else(invalid)?;
        let primary = all.iter().position(|d| d.primary).ok_or_else(invalid)?;
        for (i, d) in all.iter().enumerate() {
            if d.primary != (i == primary)
                || d.primary != (d.x == 0 && d.y == 0)
                || !d.physical().valid()
                || !(1.0..=5.0).contains(&d.scale)
            {
                return Err(invalid());
            }
            for prior in &all[..i] {
                let (w, h) = d.physical().overlap(prior.physical());
                if (w > 0 && h > 0) || (w == 0 && h == 0) {
                    return Err(invalid());
                }
            }
        }
        let mut screens = vec![None; all.len()];
        screens[primary] = Some(all[primary].dips());
        let mut pending = vec![primary];
        while let Some(i) = pending.pop() {
            let anchor = screens[i].unwrap();
            for (j, d) in all.iter().enumerate() {
                if screens[j].is_some() {
                    continue;
                }
                let Some(child) = d.adjacent(&all[i], anchor) else {
                    continue;
                };
                // Reject alternate parents and DIP overlaps rather than rely
                // on Chromium's monitor enumeration order to break ties.
                for (k, placed) in screens.iter().enumerate() {
                    if let Some(rect) = placed {
                        let (w, h) = child.overlap(*rect);
                        if (w > 0 && h > 0) || (k != i && d.adjacent(&all[k], *rect).is_some()) {
                            return Err(invalid());
                        }
                    }
                }
                screens[j] = Some(child);
                pending.push(j);
            }
        }
        let screens = screens
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(invalid)?;
        Ok(Self { screens, selected })
    }

    pub(super) fn matches(&self, bounds: &Value) -> Result<bool> {
        let unknown = || unavailable("Cannot verify the browser window's display.");
        let window = Rect::deserialize(bounds).map_err(|_| unknown())?;
        if !matches!(
            bounds["windowState"].as_str(),
            Some("normal" | "maximized" | "fullscreen")
        ) || !window.valid()
        {
            return Err(unknown());
        }
        let area = u64::from(window.width) * u64::from(window.height);
        for (i, screen) in self.screens.iter().enumerate() {
            let (w, h) = window.overlap(*screen);
            // Require a strict majority even allowing for DIP rounding at a seam.
            if w > 0 && h > 0 && (w - 1) as u64 * (h - 1) as u64 > area / 2 {
                return Ok(i == self.selected);
            }
        }
        Err(unknown())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mixed_dpi_origins_are_relative_to_adjacent_edges() {
        let screens = [
            Display {
                x: -2560,
                y: 0,
                width: 2560,
                height: 1440,
                scale: 1.25,
                primary: false,
            },
            Display {
                x: 0,
                y: 0,
                width: 3840,
                height: 2160,
                scale: 2.0,
                primary: true,
            },
            Display {
                x: 3840,
                y: 0,
                width: 1920,
                height: 1080,
                scale: 1.0,
                primary: false,
            },
        ];
        let left = Layout::select(&screens[0], &screens).unwrap();
        let right = Layout::select(&screens[2], &screens).unwrap();
        let window = |x| json!({"left":x,"top":20,"width":800,"height":600,"windowState":"normal"});
        assert!(left.matches(&window(-2000)).unwrap());
        assert!(!left.matches(&window(2100)).unwrap());
        assert!(right.matches(&window(2100)).unwrap());
        assert!(right.matches(&window(1520)).is_err());
        assert!(left.matches(&window(-400)).is_err());
        let mut minimized = window(-2000);
        minimized["windowState"] = json!("minimized");
        assert!(left.matches(&minimized).is_err());
        assert!(Layout::select(&screens[2], &screens[..2]).is_err());
    }
}
