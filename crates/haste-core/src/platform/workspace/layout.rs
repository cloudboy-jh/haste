//! Top-left desktop coordinates: points on macOS, physical pixels on Windows.
//! Keep restore data in memory, never in app preferences or the command log.

use super::Display;
use crate::brain::Layout;
use crate::error::{Error, Result};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Frame {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Result<Self> {
        if width <= 0
            || height <= 0
            || x.checked_add(width).is_none()
            || y.checked_add(height).is_none()
        {
            return Err(Error::new(
                "Cannot determine valid window or display bounds.",
            ));
        }
        Ok(Self {
            x,
            y,
            width,
            height,
        })
    }

    fn target(self, layout: Layout, window: Self) -> Result<Self> {
        use Layout::*;
        let Self {
            x,
            y,
            width,
            height,
        } = self;
        let (w, h) = (window.width.min(width), window.height.min(height));
        // Split the extent, not the global coordinate. The right/bottom tiles
        // take the odd pixel so adjacent tiles share an edge on any display.
        let (dx, dy) = (width / 2, height / 2);
        match layout {
            Left => Self::new(x, y, dx, height),
            Right => Self::new(x + dx, y, width - dx, height),
            Top => Self::new(x, y, width, dy),
            Bottom => Self::new(x, y + dy, width, height - dy),
            TopLeft => Self::new(x, y, dx, dy),
            TopRight => Self::new(x + dx, y, width - dx, dy),
            BottomLeft => Self::new(x, y + dy, dx, height - dy),
            BottomRight => Self::new(x + dx, y + dy, width - dx, height - dy),
            Maximize => Ok(self),
            Center => Self::new(x + (width - w) / 2, y + (height - h) / 2, w, h),
            Restore => Self::new(
                window.x.clamp(x, x + width - w),
                window.y.clamp(y, y + height - h),
                w,
                h,
            ),
        }
    }

    fn matches(self, other: Self) -> bool {
        self.x.abs_diff(other.x) <= 2
            && self.y.abs_diff(other.y) <= 2
            && self.width.abs_diff(other.width) <= 2
            && self.height.abs_diff(other.height) <= 2
    }

    /// Observe only the requested window on its destination monitor. A plain
    /// move promises that monitor, while a layout also promises exact bounds.
    pub fn verify(target: Option<Self>, mut observe: impl FnMut() -> Option<Self>) -> Result<Self> {
        let start = Instant::now();
        loop {
            if let Some(actual) = observe().filter(|f| target.is_none_or(|t| t.matches(*f))) {
                return Ok(actual);
            }
            if start.elapsed() >= Duration::from_secs(1) {
                return Err(Error::new(
                    "unverified: I couldn't confirm the window's position and size. Check it before retrying.",
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

type Key = (u32, u64);
type Location = (Display, Frame);

struct Saved {
    key: Key,
    original: Location,
    placed: Location,
}

// Bound closed-window records without enumerating other apps. A manual move
// or resize invalidates the chain; consecutive layouts keep its first frame.
static SAVED: Mutex<VecDeque<Saved>> = Mutex::new(VecDeque::new());

pub(super) struct Plan {
    key: Key,
    layout: Layout,
    original: Location,
    current: Location,
    pub display: Display,
}

impl Plan {
    pub fn new(
        key: Key,
        layout: Layout,
        destination: Option<Display>,
        current: Location,
        native_restore: bool,
    ) -> Result<Self> {
        let mut saved = SAVED.lock().unwrap();
        saved.retain(|s| s.key != key || s.placed == current);
        let prior = saved.iter().find(|s| s.key == key);
        let restoring = matches!(layout, Layout::Restore);
        if restoring && prior.is_none() && !native_restore {
            return Err(Error::new(
                "unavailable: No saved layout for this window. Arrange it with Haste before asking to restore it.",
            ));
        }
        let original = prior.map_or(current, |s| s.original);
        let display = destination.unwrap_or(if restoring { original.0 } else { current.0 });
        Ok(Self {
            key,
            layout,
            original,
            current,
            display,
        })
    }

    pub fn target(&self, work: Frame) -> Result<Frame> {
        if matches!(self.layout, Layout::Restore) {
            // An explicit different monitor has a different coordinate space.
            let layout = if self.display == self.original.0 {
                Layout::Restore
            } else {
                Layout::Center
            };
            work.target(layout, self.original.1)
        } else {
            work.target(self.layout, self.current.1)
        }
    }

    pub fn complete(self, actual: Frame, app: &str, number: usize) -> String {
        let placed = (self.display, actual);
        let mut saved = SAVED.lock().unwrap();
        saved.retain(|s| s.key != self.key);
        if !matches!(self.layout, Layout::Restore) && placed != self.original {
            if saved.len() == 128 {
                saved.pop_front();
            }
            saved.push_back(Saved {
                key: self.key,
                original: self.original,
                placed,
            });
        }
        drop(saved);
        let position = match self.layout {
            Layout::Left => "on the left half",
            Layout::Right => "on the right half",
            Layout::Top => "on the top half",
            Layout::Bottom => "on the bottom half",
            Layout::TopLeft => "in the top left quarter",
            Layout::TopRight => "in the top right quarter",
            Layout::BottomLeft => "in the bottom left quarter",
            Layout::BottomRight => "in the bottom right quarter",
            Layout::Maximize => "maximized",
            Layout::Center => "centered",
            Layout::Restore => "restored",
        };
        format!("{app} is {position} on display {number}.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Layout::*;

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Frame {
        Frame::new(x, y, width, height).unwrap()
    }

    #[test]
    fn odd_work_area_tiles_meet_without_gaps_or_overlaps() {
        let work = rect(-1920, -160, 1919, 1039);
        for (layout, expected) in [
            (Left, rect(-1920, -160, 959, 1039)),
            (Right, rect(-961, -160, 960, 1039)),
            (Top, rect(-1920, -160, 1919, 519)),
            (Bottom, rect(-1920, 359, 1919, 520)),
            (TopLeft, rect(-1920, -160, 959, 519)),
            (TopRight, rect(-961, -160, 960, 519)),
            (BottomLeft, rect(-1920, 359, 959, 520)),
            (BottomRight, rect(-961, 359, 960, 520)),
            (Maximize, work),
        ] {
            assert_eq!(work.target(layout, rect(0, 0, 800, 600)).unwrap(), expected);
        }
    }

    #[test]
    fn center_and_restore_fit_inside_changed_work_area() {
        let work = rect(-1440, 25, 1440, 800);
        let large = rect(-1200, -10, 900, 1200);
        assert_eq!(
            work.target(Center, large).unwrap(),
            rect(-1170, 25, 900, 800)
        );
        assert_eq!(
            work.target(Restore, large).unwrap(),
            rect(-1200, 25, 900, 800)
        );
        assert!(Frame::new(i32::MAX, 0, 100, 10).is_err());
        assert!(rect(0, 0, 1, 200).target(Left, large).is_err());
    }

    #[test]
    fn verification_checks_position_and_size_not_just_monitor() {
        let target = rect(-960, 20, 960, 900);
        assert!(!target.matches(rect(-1920, 20, 960, 900)));
        assert!(!target.matches(rect(-960, 20, 1000, 900)));
        assert!(target.matches(rect(-959, 20, 959, 899)));
    }

    #[test]
    fn restore_tracks_the_original_across_layouts_but_not_manual_changes() {
        let key = (42, 123);
        let main = Display {
            x: 0,
            y: 0,
            width: 1440,
            height: 900,
            scale: 1.0,
            primary: true,
        };
        let other = Display {
            x: -1440,
            primary: false,
            ..main
        };
        let original = rect(10, 30, 700, 600);
        let first = rect(-1440, 25, 720, 875);
        let next = rect(-1440, 25, 1440, 875);
        Plan::new(key, Left, Some(other), (main, original), false)
            .unwrap()
            .complete(first, "App", 1);
        Plan::new(key, Maximize, None, (other, first), false)
            .unwrap()
            .complete(next, "App", 1);
        let restore = Plan::new(key, Restore, None, (other, next), false).unwrap();
        assert_eq!(restore.display, main);
        assert_eq!(restore.target(rect(0, 25, 1440, 875)).unwrap(), original);
        let here = Plan::new(key, Restore, Some(other), (other, next), false).unwrap();
        assert_eq!(
            here.target(rect(-1440, 25, 1440, 875)).unwrap(),
            rect(-1070, 162, 700, 600),
        );
        assert!(Plan::new(key, Restore, None, (other, first), false).is_err());
        assert!(Plan::new(key, Restore, None, (other, next), false).is_err());
    }
}
