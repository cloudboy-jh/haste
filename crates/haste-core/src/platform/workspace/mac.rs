//! macOS workspace snapshots and verified window placement through
//! Accessibility. Coordinates exposed here match Rune's physical desktop
//! pixels; CoreGraphics window APIs use top-left global points.

use super::layout::{Frame, Plan};
use super::{Display, Window, WindowCommand};
use crate::brain::Layout;
use crate::context::{Focus, Press, Surface};
use crate::error::{Error, Result};
use crate::platform::macos::{self, Screen, WindowInfo};
use crate::safety;
use crate::storage::Settings;
use std::time::{Duration, Instant};

pub(crate) fn interactive() -> bool {
    macos::interactive()
}

pub(crate) fn command_press() -> Result<Option<Press>> {
    if !interactive() {
        return Err(Error::new("Unlock your Mac before speaking."));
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

pub(crate) fn voice_press(expected: Press) -> Result<Option<Press>> {
    let Some(mut press) = command_press()? else {
        return Ok(None);
    };
    // Only ask the app authorized at shortcut press to expose its web tree.
    if press != expected {
        return Err(Error::new("The active window changed. Speak again."));
    }
    if !macos::accessibility_trusted() {
        return Err(Error::with_fix(
            "Accessibility access is required to check the focused field",
            "Grant Haste (or the terminal running it) access in System Settings → Privacy & Security → Accessibility, then try again",
        ));
    }
    if press.window_id != 0 {
        let element = macos::ax_focused_for_pid(press.pid)?;
        press.focus = Focus::Control(macos::ax_identity(&element).unwrap_or(0));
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

pub(crate) fn named_displays() -> impl Iterator<Item = (Display, Option<String>)> {
    ordered_screens()
        .into_iter()
        .map(|screen| (to_display(&screen), macos::screen_name(&screen)))
}

pub(crate) fn pointer_display((x, y): (f64, f64)) -> Option<usize> {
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

pub(crate) fn windows_for_pid(pid: u32) -> Vec<Window> {
    windows(None, None, Some(pid))
}

pub(super) fn windows(
    only: Option<(u32, u64)>,
    displays: Option<&mut Vec<Display>>,
    direct_pid: Option<u32>,
) -> Vec<Window> {
    if !interactive() {
        return Vec::new();
    }
    let screens = ordered_screens();
    if screens.is_empty() {
        return Vec::new();
    }
    if let Some(displays) = displays {
        displays.extend(screens.iter().map(to_display));
    }
    let excluded = Settings::load().excluded_apps;
    let own = std::process::id();
    let mut out = Vec::new();
    let minimized = std::cell::OnceCell::new();
    let mut add = |window: WindowInfo, visible: bool| {
        if window.pid == own || only.is_some_and(|id| id != (window.pid, window.id)) {
            return;
        }
        let Some(process_name) = macos::process_name_for_pid(window.pid) else {
            return;
        };
        if safety::check_app(&process_name, &excluded).is_err() {
            return;
        }
        if !visible {
            // Offscreen windows are requested for a single authorized PID.
            // Fetch AXWindows once, not again for every other Space.
            let candidates = minimized.get_or_init(|| {
                let mut windows = macos::ax_application(window.pid)
                    .map(|app| macos::ax_windows(&app))
                    .unwrap_or_default();
                windows.retain(|w| macos::ax_minimized(w) == Some(true));
                windows
            });
            if macos::ax_match_window(candidates, &window).is_none() {
                return;
            }
        }
        let display = screen_for_window(&window, &screens);
        out.push(Window {
            pid: window.pid,
            window_id: window.id,
            display,
            process_name,
            minimized: !visible,
        });
    };
    if let Some(pid) = direct_pid {
        for (window, visible) in macos::app_windows(pid) {
            add(window, visible);
        }
    } else if let Some((pid, id)) = only {
        if let Some(window) = macos::visible_window(pid, id, false) {
            add(window, true);
        }
    } else {
        for window in macos::windows() {
            add(window, true);
        }
    }
    out
}

pub(crate) fn display_for(window: &WindowInfo) -> Option<usize> {
    let screens = ordered_screens();
    (!screens.is_empty()).then(|| screen_for_window(window, &screens))
}

pub(crate) fn move_window(pid: u32, window_id: u64, destination: Display) -> Result<String> {
    place(pid, window_id, None, Some(destination), None)
}

pub(crate) fn move_checked(
    pid: u32,
    window_id: u64,
    destination: Display,
    before_write: &mut dyn FnMut() -> Result<()>,
) -> Result<String> {
    place(pid, window_id, None, Some(destination), Some(before_write))
}

pub(crate) fn arrange(
    pid: u32,
    window_id: u64,
    layout: Layout,
    destination: Option<Display>,
) -> Result<String> {
    place(pid, window_id, Some(layout), destination, None)
}

pub(crate) fn arrange_checked(
    pid: u32,
    window_id: u64,
    layout: Layout,
    before_write: &mut dyn FnMut() -> Result<()>,
) -> Result<String> {
    place(pid, window_id, Some(layout), None, Some(before_write))
}

fn allowed_process(pid: u32) -> Result<String> {
    if !interactive() {
        return Err(Error::new(
            "unavailable: Unlock your Mac before moving a window.",
        ));
    }
    let name = macos::process_name_for_pid(pid).ok_or_else(window_changed)?;
    safety::check_app(&name, &Settings::load().excluded_apps)
        .map_err(|reason| Error::new(format!("Blocked: {reason}.")))?;
    Ok(name)
}

fn wait_for(mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if done() {
            return true;
        }
        if start.elapsed() >= Duration::from_secs(2) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn ax_window(info: &WindowInfo) -> Result<macos::Ax> {
    super::check_window_access(macos::accessibility_trusted())?;
    let app = macos::ax_application(info.pid).ok_or_else(window_changed)?;
    macos::ax_window_by_info(&app, info)
        .filter(|w| macos::ax_pid(w) == Some(info.pid))
        .ok_or_else(|| Error::new(
            "ambiguous: I couldn't identify a unique window through Accessibility. Separate overlapping windows and try again.",
        ))
}

pub(crate) fn control_window(
    pid: u32,
    id: u64,
    command: WindowCommand,
    before_write: &mut dyn FnMut() -> Result<()>,
) -> Result<String> {
    if pid == std::process::id() {
        return Err(Error::new("Blocked: Choose a window outside Haste."));
    }
    let name = allowed_process(pid)?;
    let info = macos::owned_window(pid, id).ok_or_else(window_changed)?;
    let window = ax_window(&info)?;
    let check = || -> Result<()> {
        if allowed_process(pid)? != name
            || !macos::owned_window(pid, id)
                .is_some_and(|w| ax_window(&w).is_ok_and(|live| live.same_element(&window)))
        {
            return Err(window_changed());
        }
        Ok(())
    };
    match command {
        WindowCommand::Minimize => {
            if macos::ax_minimized(&window) != Some(true) {
                if !macos::ax_settable(&window, "AXMinimized") {
                    return Err(Error::new("This window cannot be minimized."));
                }
                check()?;
                before_write()?;
                if !macos::ax_set_minimized(&window, true)
                    || !wait_for(|| macos::ax_minimized(&window) == Some(true))
                {
                    return Err(Error::new("unverified: Could not confirm minimization."));
                }
            }
            Ok(format!("Minimized {name}."))
        }
        WindowCommand::Close => {
            let button = macos::ax_close_button(&window)
                .ok_or_else(|| Error::new("This window has no enabled close button."))?;
            check()?;
            before_write()?;
            if !macos::ax_action(&button, "AXPress")
                || !wait_for(|| {
                    macos::visible_window(pid, id, false).is_none()
                        && macos::ax_window_closed(pid, &window)
                })
            {
                return Err(Error::new(
                    "unverified: Could not confirm the window closed. Check for a save prompt.",
                ));
            }
            Ok(format!("Closed the {name} window."))
        }
    }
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

// Only local layout commands can target Haste's own Settings window. Use its
// captured window number, never the key window at the time the command runs.
fn settings_frame(id: u64, primary_height: f64, change: Option<(Frame, Frame)>) -> Result<Frame> {
    use objc2_app_kit::{NSApplication, NSWindowStyleMask as Style};
    use objc2_foundation::{ns_string, NSPoint, NSRect, NSSize};

    dispatch2::run_on_main(|mtm| {
        let unavailable =
            || Error::new("The original Haste Settings window is no longer available.");
        let window = NSApplication::sharedApplication(mtm)
            .windowWithWindowNumber(id as isize)
            .ok_or_else(unavailable)?;
        let style = window.styleMask();
        let title = if std::env::var_os("HASTE_INSTANCE").is_some() {
            ns_string!("Haste Dev")
        } else {
            ns_string!("Haste")
        };
        if !style.contains(Style::Titled | Style::Resizable)
            || style.contains(Style::FullScreen)
            || !window.isVisible()
            || window.isMiniaturized()
            || window.isSheet()
            || window.attachedSheet().is_some()
            || &*window.title() != title
        {
            return Err(unavailable());
        }
        // WindowServer can include a one-point border. Save and restore the
        // actual AppKit frame so repeated layouts never grow the window.
        let read = || {
            let rect = window.frame();
            Frame::new(
                rect.origin.x.round() as i32,
                (primary_height - rect.origin.y - rect.size.height).round() as i32,
                rect.size.width.round() as i32,
                rect.size.height.round() as i32,
            )
        };
        let Some((current, target)) = change else {
            return read();
        };
        if !interactive() || read()? != current {
            return Err(unavailable());
        }
        let min = window.minSize();
        let size = NSSize::new(target.width.into(), target.height.into());
        if size.width < min.width || size.height < min.height {
            return Err(Error::new(
                "Haste Settings needs more room for that layout.",
            ));
        }
        let origin = NSPoint::new(
            target.x.into(),
            primary_height - f64::from(target.y) - size.height,
        );
        window.setFrame_display(NSRect::new(origin, size), true);
        read()
    })
}

fn window_changed() -> Error {
    Error::new("stale: I couldn't verify the original window. Check that it's open and try again.")
}

fn place(
    pid: u32,
    window_id: u64,
    layout: Option<Layout>,
    destination: Option<Display>,
    mut before_write: Option<&mut dyn FnMut() -> Result<()>>,
) -> Result<String> {
    let own = pid == std::process::id();
    if own && (before_write.is_some() || layout.is_none()) {
        return Err(Error::new("Blocked: Name a window outside Haste."));
    }
    let name = allowed_process(pid)?;
    let disconnected = || {
        Error::new(
            "disconnected: The display layout changed. Choose a connected display by number.",
        )
    };
    let mut restored = false;
    let info = match macos::visible_window(pid, window_id, true) {
        Some(info) => info,
        None if !own && (layout.is_some() || before_write.is_some()) => {
            let info = macos::owned_window(pid, window_id).ok_or_else(window_changed)?;
            let window = ax_window(&info)?;
            if macos::ax_minimized(&window) != Some(true)
                || !macos::ax_settable(&window, "AXMinimized")
                || allowed_process(pid)? != name
            {
                return Err(window_changed());
            }
            if let Some(check) = &mut before_write {
                check()?;
            }
            if !macos::ax_set_minimized(&window, false)
                || !wait_for(|| {
                    macos::ax_minimized(&window) == Some(false)
                        && macos::visible_window(pid, window_id, false).is_some()
                })
            {
                return Err(Error::new(
                    "unverified: Could not confirm restoration of the window.",
                ));
            }
            restored = true;
            macos::visible_window(pid, window_id, true).ok_or_else(window_changed)?
        }
        None => return Err(window_changed()),
    };
    let screens = ordered_screens();
    let source = screens
        .get(screen_for_window(&info, &screens))
        .ok_or_else(disconnected)?;
    let settings = if own {
        let primary = screens
            .iter()
            .find(|s| s.primary)
            .ok_or_else(disconnected)?;
        Some(|change| settings_frame(window_id, primary.height, change))
    } else {
        None
    };
    let current = match settings {
        Some(settings) => settings(None)?,
        None => frame(&info)?,
    };
    let plan = Plan::new(
        (pid, window_id),
        layout.unwrap_or(Layout::Center),
        destination,
        (to_display(source), current),
        restored,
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
    let mut settings_result = None;
    if let Some(settings) = settings {
        settings_result = Some(if current == target {
            current
        } else {
            settings(Some((current, target)))?
        });
    } else if current != target {
        let window = ax_window(&info)?;
        let resize = (current.width, current.height) != (target.width, target.height);
        let reposition = (current.x, current.y) != (target.x, target.y);
        if macos::ax_minimized(&window) == Some(true)
            || macos::ax_bool_attr(&window, "AXFullScreen") == Some(true)
            || (resize && !macos::ax_settable(&window, "AXSize"))
            || (reposition && !macos::ax_settable(&window, "AXPosition"))
        {
            return Err(Error::new(
                "unavailable: Restore the window or exit full screen, then try again. Some windows can't be resized.",
            ));
        }
        let visible = || macos::visible_window(pid, window_id, false).ok_or_else(window_changed);
        if allowed_process(pid)? != name || frame(&visible()?)? != current {
            return Err(window_changed());
        }
        // Each AX call can block. Check remote authorization and identity
        // again before the next write, including between resize and move.
        let mut apply = |change: &dyn Fn() -> bool| -> Result<()> {
            if let Some(check) = &mut before_write {
                check()?;
            }
            if !change() {
                super::check_window_access(macos::accessibility_trusted())?;
                return Err(Error::new(
                    "macOS couldn't position or resize that window. Check its position before retrying.",
                ));
            }
            Ok(())
        };
        // Shrink before moving to the far edge; grow only once the window is
        // on its destination display so the old display cannot cap its size.
        let w = current.width.min(target.width);
        let h = current.height.min(target.height);
        let size = |w: i32, h: i32| macos::ax_set_size(&window, w.into(), h.into());
        if (w, h) != (current.width, current.height) {
            apply(&|| size(w, h))?;
        }
        if reposition {
            apply(&|| macos::ax_set_position(&window, target.x.into(), target.y.into()))?;
        }
        if (w, h) != (target.width, target.height) {
            apply(&|| size(target.width, target.height))?;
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
            "unverified: The window or display changed during placement. Check the result before retrying.",
        ));
    }
    if layout.is_none() {
        Ok(format!("{name} is on display {}.", index + 1))
    } else {
        Ok(plan.complete(settings_result.unwrap_or(actual), &name, index + 1))
    }
}
