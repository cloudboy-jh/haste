//! macOS workspace snapshots and verified window placement through
//! Accessibility. Coordinates exposed here match Rune's physical desktop
//! pixels; CoreGraphics window APIs use top-left global points.

use super::{Display, Window};
use crate::agent::gate;
use crate::context::{Focus, Press, Surface};
use crate::error::{Error, Result};
use crate::macos::{self, Screen, WindowInfo};
use crate::storage::Settings;
use std::time::{Duration, Instant};

pub(crate) fn interactive() -> bool {
    macos::interactive()
}

pub(crate) fn command_press() -> Result<Option<Press>> {
    if !interactive() {
        return Err(Error::new("Unlock your Mac before speaking."));
    }
    if !macos::accessibility_trusted() {
        return Err(Error::with_fix(
            "Accessibility access is required to read the focused app and field",
            "Grant Haste (or the terminal running it) access in System Settings → Privacy & Security → Accessibility, then try again",
        ));
    }
    let Some(app) = macos::frontmost_app() else {
        return Ok(None);
    };
    // A windowless app still has a process to check against exclusions.
    Ok(Some(Press {
        window_id: macos::frontmost_window(app.pid).map_or(0, |window| window.id),
        pid: app.pid,
        thread: 0,
        surface: Surface::App,
        focus: Focus::Idle,
    }))
}

pub(crate) fn voice_press() -> Result<Option<Press>> {
    let Some(mut press) = command_press()? else {
        return Ok(None);
    };
    if press.window_id != 0 {
        press.focus = macos::ax_focused_for_pid(press.pid)
            .and_then(|element| macos::ax_identity(&element))
            .filter(|&id| id != 0)
            .map(Focus::Control)
            .unwrap_or(Focus::Idle);
    }
    Ok(Some(press))
}

fn to_display(screen: &Screen) -> Display {
    Display {
        x: (screen.x * screen.scale).round() as i32,
        y: (screen.y * screen.scale).round() as i32,
        width: (screen.width * screen.scale).round() as u32,
        height: (screen.height * screen.scale).round() as u32,
        scale: screen.scale,
        primary: screen.primary,
    }
}

pub(crate) fn displays() -> Vec<Display> {
    let mut list: Vec<Display> = macos::screens().iter().map(to_display).collect();
    list.sort_unstable_by_key(|display| (display.x, display.y));
    list
}

pub(crate) fn pointer_display() -> Option<usize> {
    let (x, y) = macos::pointer_position()?;
    displays()
        .iter()
        .position(|d| x >= d.x && y >= d.y && x < d.x + d.width as i32 && y < d.y + d.height as i32)
        .or_else(|| displays().iter().position(|d| d.primary))
}

fn intersection(a: &WindowInfo, b: &Screen) -> f64 {
    let x1 = a.x.max(b.x);
    let y1 = a.y.max(b.y);
    let x2 = (a.x + a.width).min(b.x + b.width);
    let y2 = (a.y + a.height).min(b.y + b.height);
    if x2 <= x1 || y2 <= y1 {
        0.0
    } else {
        (x2 - x1) * (y2 - y1)
    }
}

fn screen_for_window(window: &WindowInfo, screens: &[Screen]) -> usize {
    let mut best = None;
    for (index, screen) in screens.iter().enumerate() {
        let area = intersection(window, screen);
        if area > 0.0 && best.is_none_or(|(_, best_area)| area > best_area) {
            best = Some((index, area));
        }
    }
    if let Some((index, _)) = best {
        return index;
    }
    let (cx, cy) = window.center();
    screens
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = (cx - (a.x + a.width * 0.5)).powi(2) + (cy - (a.y + a.height * 0.5)).powi(2);
            let db = (cx - (b.x + b.width * 0.5)).powi(2) + (cy - (b.y + b.height * 0.5)).powi(2);
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map_or(0, |(index, _)| index)
}

pub(crate) fn windows() -> Vec<Window> {
    if !interactive() {
        return Vec::new();
    }
    let screens = macos::screens();
    if screens.is_empty() {
        return Vec::new();
    }
    let excluded = Settings::load().excluded_apps;
    let own = std::process::id();
    let mut out = Vec::new();
    for window in macos::windows() {
        if window.pid == own {
            continue;
        }
        let Some(process_name) = macos::process_name_for_pid(window.pid) else {
            continue;
        };
        if gate::check_app(&process_name, &excluded).is_err() {
            continue;
        }
        let display = screen_for_window(&window, &screens);
        out.push(Window {
            pid: window.pid,
            window_id: window.id,
            display,
            process_name,
            minimized: false,
        });
    }
    out
}

pub(crate) fn display_for(window_id: u64, desktop: bool) -> Option<usize> {
    let screen_id = if desktop {
        let (x, y) = macos::pointer_cg_point()?;
        macos::screens()
            .iter()
            .find(|screen| screen.contains(x, y))?
            .id
    } else {
        let window = macos::window_info(window_id)?;
        let screens = macos::screens();
        screens.get(screen_for_window(&window, &screens))?.id
    };
    let screens = macos::screens();
    let screen = screens.iter().find(|s| s.id == screen_id)?;
    let display = to_display(screen);
    displays().iter().position(|candidate| *candidate == display)
}

pub(crate) fn move_window(pid: u32, window_id: u64, destination: Display) -> Result<String> {
    if !interactive() {
        return Err(Error::new("Unlock your Mac before moving a window."));
    }
    let list = displays();
    let number = list
        .iter()
        .position(|display| *display == destination)
        .ok_or_else(|| Error::new("The selected display changed or disconnected."))?;
    let screens = macos::screens();
    let target = screens
        .iter()
        .find(|screen| to_display(screen) == destination)
        .ok_or_else(|| Error::new("The selected display changed or disconnected."))?;
    let info = macos::window_info(window_id)
        .filter(|window| window.pid == pid)
        .ok_or_else(|| Error::new("That app window is no longer available or allowed."))?;
    let process_name = macos::process_name_for_pid(pid)
        .ok_or_else(|| Error::new("That app window is no longer available or allowed."))?;
    let settings = Settings::load();
    gate::check_app(&process_name, &settings.excluded_apps)
        .map_err(|_| Error::new("That app window is no longer available or allowed."))?;

    let current = screen_for_window(&info, &screens);
    if screens.get(current).is_some_and(|screen| screen.id == target.id) {
        return Ok(format!("{process_name} is already on display {}.", number + 1));
    }

    let app = macos::ax_application(pid)
        .ok_or_else(|| Error::new("That app window is no longer available or allowed."))?;
    let window = macos::ax_window_by_info(&app, &info)
        .ok_or_else(|| Error::new("Could not identify that window through Accessibility."))?;
    let width = info.width.min(target.width).max(1.0);
    let height = info.height.min(target.height).max(1.0);
    let x = target.x + (target.width - width) * 0.5;
    let y = target.y + (target.height - height) * 0.5;
    let moved = macos::ax_set_position(&window, x, y)
        && ((info.width - width).abs() < 1.0
            || macos::ax_set_size(&window, width, height));
    if !moved {
        return Err(Error::with_fix(
            "macOS could not move that window.",
            "Grant Accessibility access to Haste in System Settings → Privacy & Security → Accessibility",
        ));
    }

    let target_id = target.id;
    let start = Instant::now();
    let on_target = || {
        macos::window_info(window_id)
            .filter(|window| window.pid == pid)
            .is_some_and(|window| {
                let screens = macos::screens();
                screens
                    .get(screen_for_window(&window, &screens))
                    .is_some_and(|screen| screen.id == target_id)
            })
    };
    while !on_target() {
        if start.elapsed() >= Duration::from_secs(1) {
            return Err(Error::new("Couldn't verify the window on the selected display."));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(format!("{process_name} is on display {}.", number + 1))
}
