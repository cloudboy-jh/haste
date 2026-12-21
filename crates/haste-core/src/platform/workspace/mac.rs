//! macOS workspace snapshots and verified window placement through
//! Accessibility. Coordinates exposed here match Rune's physical desktop
//! pixels; CoreGraphics window APIs use top-left global points.

use super::layout::{Frame, Plan};
use super::{Display, Window};
use crate::brain::Layout;
use crate::context::{Focus, Press, Surface};
use crate::error::{Error, Result};
use crate::platform::macos::{self, Screen, WindowInfo};
use crate::safety;
use crate::storage::Settings;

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
    let Some(pid) = macos::frontmost_pid() else {
        return Ok(None);
    };
    // A windowless app still has a process to check against exclusions.
    Ok(Some(Press {
        window_id: macos::frontmost_window(pid).map_or(0, |window| window.id),
        pid,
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

fn ordered_screens() -> Vec<Screen> {
    let mut screens = macos::screens();
    screens.sort_unstable_by_key(|screen| {
        let display = to_display(screen);
        (display.x, display.y)
    });
    screens
}

pub(crate) fn displays() -> Vec<Display> {
    ordered_screens().iter().map(to_display).collect()
}

pub(crate) fn pointer_display() -> Option<usize> {
    let (x, y) = macos::pointer_cg_point()?;
    ordered_screens().iter().position(|s| s.contains(x, y))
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
    let screens = ordered_screens();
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
        if safety::check_app(&process_name, &excluded).is_err() {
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
    if desktop {
        return pointer_display();
    }
    let window = macos::window_info(window_id)?;
    let screens = ordered_screens();
    (!screens.is_empty()).then(|| screen_for_window(&window, &screens))
}

pub(crate) fn move_window(pid: u32, window_id: u64, destination: Display) -> Result<String> {
    place(pid, window_id, None, Some(destination))
}

pub(crate) fn arrange(
    pid: u32,
    window_id: u64,
    layout: Layout,
    destination: Option<Display>,
) -> Result<String> {
    place(pid, window_id, Some(layout), destination)
}

fn allowed_process(pid: u32) -> Result<String> {
    if !interactive() {
        return Err(Error::new("Unlock your Mac before moving a window."));
    }
    let unavailable = || Error::new("That app window is no longer available or allowed.");
    let name = macos::process_name_for_pid(pid)
        .filter(|_| pid != std::process::id())
        .ok_or_else(unavailable)?;
    safety::check_app(&name, &Settings::load().excluded_apps).map_err(|_| unavailable())?;
    Ok(name)
}

fn frame(window: &WindowInfo) -> Result<Frame> {
    Frame::new(
        window.x.round() as i32,
        window.y.round() as i32,
        window.width.round() as i32,
        window.height.round() as i32,
    )
}

fn work_area(screen: &Screen) -> Result<Frame> {
    let area = macos::work_area(screen)
        .ok_or_else(|| Error::new("Cannot read the display's work area."))?;
    Frame::new(
        area.origin.x.round() as i32,
        area.origin.y.round() as i32,
        area.size.width.round() as i32,
        area.size.height.round() as i32,
    )
}

fn place(
    pid: u32,
    window_id: u64,
    layout: Option<Layout>,
    destination: Option<Display>,
) -> Result<String> {
    let name = allowed_process(pid)?;
    let unavailable = || Error::new("That app window is no longer available or allowed.");
    let disconnected = || Error::new("The selected display changed or disconnected.");
    let info = macos::visible_window(pid, window_id, true).ok_or_else(unavailable)?;
    let screens = ordered_screens();
    let source = screens
        .get(screen_for_window(&info, &screens))
        .ok_or_else(disconnected)?;
    let current = frame(&info)?;
    let plan = Plan::new(
        (pid, window_id),
        layout.unwrap_or(Layout::Center),
        destination,
        (to_display(source), current),
        false,
    )?;
    let (index, screen) = screens
        .iter()
        .enumerate()
        .find(|(_, screen)| to_display(screen) == plan.display)
        .ok_or_else(disconnected)?;
    if layout.is_none() && source.id == screen.id {
        return Ok(format!("{name} is already on display {}.", index + 1));
    }

    let work = work_area(screen)?;
    let target = plan.target(work)?;
    if current != target {
        if !macos::accessibility_trusted() {
            return Err(Error::with_fix(
                "macOS needs Accessibility access to arrange windows.",
                "Grant Haste access in System Settings → Privacy & Security → Accessibility",
            ));
        }
        let app = macos::ax_application(pid).ok_or_else(unavailable)?;
        let window = macos::ax_window_by_info(&app, &info).ok_or_else(|| {
            Error::new("Could not uniquely identify that window through Accessibility.")
        })?;
        let resize = (current.width, current.height) != (target.width, target.height);
        let reposition = (current.x, current.y) != (target.x, target.y);
        if macos::ax_minimized(&window) == Some(true)
            || macos::ax_bool_attr(&window, "AXFullScreen") == Some(true)
            || (resize && !macos::ax_settable(&window, "AXSize"))
            || (reposition && !macos::ax_settable(&window, "AXPosition"))
        {
            return Err(Error::new(
                "macOS cannot arrange that window in its current state.",
            ));
        }
        let visible = || macos::visible_window(pid, window_id, false).ok_or_else(unavailable);
        if allowed_process(pid)? != name || frame(&visible()?)? != current {
            return Err(unavailable());
        }
        // Shrink before moving to the far edge; grow only once the window is
        // on its destination display so the old display cannot cap its size.
        let w = current.width.min(target.width);
        let h = current.height.min(target.height);
        let size = |w: i32, h: i32| macos::ax_set_size(&window, w.into(), h.into());
        if ((w, h) != (current.width, current.height) && !size(w, h))
            || (reposition && !macos::ax_set_position(&window, target.x.into(), target.y.into()))
            || ((w, h) != (target.width, target.height) && !size(target.width, target.height))
        {
            return Err(Error::new("macOS couldn't position or resize that window."));
        }
    }

    let actual = Frame::verify(layout.map(|_| target), || {
        let window = macos::visible_window(pid, window_id, false)?;
        if screen_for_window(&window, &screens) != index || intersection(&window, screen) == 0.0 {
            return None;
        }
        frame(&window).ok()
    })?;
    let after = ordered_screens();
    let (index, after_screen) = after
        .iter()
        .enumerate()
        .find(|(_, s)| s.id == screen.id && to_display(s) == plan.display)
        .ok_or_else(disconnected)?;
    if work_area(after_screen)? != work || allowed_process(pid)? != name {
        return Err(Error::new(
            "The window or display changed during placement.",
        ));
    }
    if layout.is_none() {
        Ok(format!("{name} is on display {}.", index + 1))
    } else {
        Ok(plan.complete(actual, &name, index + 1))
    }
}
