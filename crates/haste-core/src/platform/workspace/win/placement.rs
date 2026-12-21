use super::{monitors, Display, Monitor, Physical, Settings, Snapshot, Window};
use crate::brain::Layout;
use crate::error::{Error, Result};
use crate::platform::workspace::layout::{Frame, Plan};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL},
    UI::WindowsAndMessaging::{
        GetAncestor, GetShellWindow, GetWindowLongW, GetWindowPlacement, GetWindowRect, IsIconic,
        IsZoomed, SetWindowPlacement, SetWindowPos, GA_ROOT, GWL_EXSTYLE, SWP_ASYNCWINDOWPOS,
        SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SW_SHOWNOACTIVATE, WINDOWPLACEMENT,
        WPF_ASYNCWINDOWPLACEMENT, WS_EX_TOOLWINDOW,
    },
};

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

fn inspect(pid: u32, window_id: u64) -> Result<(Window, Vec<Monitor>)> {
    if !crate::platform::workspace::interactive() {
        return Err(Error::new("unavailable: Unlock Windows before moving a window."));
    }
    let hwnd = window_id as HWND;
    let screens = monitors();
    let snapshot = Snapshot {
        monitors: &screens,
        excluded: &Settings::load().excluded_apps,
        shell: unsafe { GetShellWindow() },
        windows: Vec::new(),
    };
    let window = snapshot
        .window(hwnd)
        .filter(|w| w.pid == pid && w.window_id == window_id)
        .filter(|_| unsafe { GetAncestor(hwnd, GA_ROOT) == hwnd })
        .ok_or_else(|| {
            Error::new("stale: The original window is no longer available or allowed. Choose a window and try again.")
        })?;
    Ok((window, screens))
}

fn frame(rect: RECT) -> Result<Frame> {
    Frame::new(
        rect.left,
        rect.top,
        rect.right.saturating_sub(rect.left),
        rect.bottom.saturating_sub(rect.top),
    )
}

fn window_frame(hwnd: HWND) -> Result<Frame> {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return Err(Error::new("Cannot read the window's position and size."));
    }
    frame(rect)
}

// WINDOWPLACEMENT uses workspace coordinates for non-tool windows. Convert
// the saved frame with the source taskbar inset and post with the target's.
fn workspace_offset(monitor: &Monitor, workspace: bool) -> (i32, i32) {
    if workspace {
        (
            monitor.work.left - monitor.display.x,
            monitor.work.top - monitor.display.y,
        )
    } else {
        (0, 0)
    }
}

fn place(
    pid: u32,
    window_id: u64,
    layout: Option<Layout>,
    destination: Option<Display>,
) -> Result<String> {
    let _physical =
        Physical::enter().ok_or_else(|| Error::new("Cannot verify display scaling."))?;
    let (window, screens) = inspect(pid, window_id)?;
    let hwnd = window_id as HWND;
    let app = window.process_name.trim_end_matches(".exe");
    let source = &screens[window.display];
    let on_screen = |monitor: &Monitor| unsafe {
        IsIconic(hwnd) == 0 && MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) == monitor.id
    };
    if layout.is_none() && destination == Some(source.display) && on_screen(source) {
        return Ok(format!(
            "{app} is already on display {}.",
            window.display + 1
        ));
    }

    let zoomed = unsafe { IsZoomed(hwnd) } != 0;
    // A plain move keeps a maximized frame intact. A layout instead starts
    // from the native restored bounds, never the iconic (-32000, -32000) rect.
    let restore = window.minimized || (zoomed && layout.is_some());
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let workspace =
        restore && unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW == 0;
    let current = if restore {
        if unsafe { GetWindowPlacement(hwnd, &mut placement) } == 0 {
            return Err(Error::new("Cannot read the window's restored size."));
        }
        let saved = frame(placement.rcNormalPosition)?;
        let (dx, dy) = workspace_offset(source, workspace);
        Frame::new(saved.x + dx, saved.y + dy, saved.width, saved.height)?
    } else {
        window_frame(hwnd)?
    };
    let plan = Plan::new(
        (pid, window_id),
        layout.unwrap_or(if zoomed {
            Layout::Maximize
        } else {
            Layout::Center
        }),
        destination,
        (source.display, current),
        restore,
    )?;
    let monitor = screens
        .iter()
        .find(|m| m.display == plan.display)
        .ok_or_else(|| {
            Error::new("disconnected: The display layout changed. Choose a connected display by number.")
        })?;
    let work = frame(monitor.work)?;
    let target = plan.target(work)?;
    let posted = if restore {
        // SW_RESTORE and SW_MAXIMIZE would activate the app. Restore directly
        // at the requested bounds, even for a full-work-area layout.
        let (dx, dy) = workspace_offset(monitor, workspace);
        placement.rcNormalPosition = RECT {
            left: target.x - dx,
            top: target.y - dy,
            right: target.x + target.width - dx,
            bottom: target.y + target.height - dy,
        };
        placement.showCmd = SW_SHOWNOACTIVATE as u32;
        placement.flags = WPF_ASYNCWINDOWPLACEMENT;
        unsafe { SetWindowPlacement(hwnd, &placement) }
    } else {
        unsafe {
            SetWindowPos(
                hwnd,
                null_mut(),
                target.x,
                target.y,
                target.width,
                target.height,
                SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOZORDER,
            )
        }
    };
    if posted == 0 {
        return Err(Error::new(
            "Windows couldn't position that window. Check its position before retrying.",
        ));
    }

    // A successful post to another UI thread isn't evidence of placement.
    let actual = Frame::verify(layout.map(|_| target), || {
        if !on_screen(monitor) || (layout.is_some() && unsafe { IsZoomed(hwnd) } != 0) {
            return None;
        }
        window_frame(hwnd).ok()
    })?;
    let (after, screens) = inspect(pid, window_id)?;
    let screen = &screens[after.display];
    if after.process_name != window.process_name
        || screen.id != monitor.id
        || screen.display != plan.display
        || frame(screen.work)? != work
        || !on_screen(screen)
    {
        return Err(Error::new(
            "unverified: The window or display changed during placement. Check the result before retrying.",
        ));
    }
    let number = after.display + 1;
    if layout.is_none() {
        Ok(format!("{app} is on display {number}."))
    } else {
        Ok(plan.complete(actual, app, number))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_window_on_negative_monitor_uses_its_own_taskbar_offsets() {
        let monitor = Monitor {
            id: null_mut(),
            display: Display {
                x: -1920,
                y: -200,
                width: 1920,
                height: 1080,
                scale: 1.0,
                primary: false,
            },
            work: RECT {
                left: -1890,
                top: -160,
                right: 0,
                bottom: 880,
            },
        };
        let current = Frame::new(0, 0, 1200, 1500).unwrap();
        let plan = Plan::new(
            (11, 22),
            Layout::Center,
            None,
            (monitor.display, current),
            true,
        )
        .unwrap();
        let target = plan.target(frame(monitor.work).unwrap()).unwrap();
        assert_eq!(target, Frame::new(-1545, -160, 1200, 1040).unwrap());
        let (dx, dy) = workspace_offset(&monitor, true);
        assert_eq!((target.x - dx, target.y - dy), (-1575, -200));
        assert_eq!(workspace_offset(&monitor, false), (0, 0));
    }
}
