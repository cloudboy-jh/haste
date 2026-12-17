use super::{monitors, Display, Physical, Settings, Snapshot, Window};
use crate::error::{Error, Result};
use std::{
    mem::size_of,
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONULL,
    },
    UI::WindowsAndMessaging::{
        GetAncestor, GetShellWindow, GetWindowLongW, GetWindowPlacement, GetWindowRect, IsIconic,
        IsZoomed, SetWindowPlacement, SetWindowPos, GA_ROOT, GWL_EXSTYLE, HWND_NOTOPMOST,
        HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
        SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, WINDOWPLACEMENT,
        WPF_ASYNCWINDOWPLACEMENT, WS_EX_TOOLWINDOW,
    },
};

pub(crate) fn move_window(pid: u32, window_id: u64, destination: Display) -> Result<String> {
    let _physical =
        Physical::enter().ok_or_else(|| Error::new("Cannot verify display scaling."))?;
    let hwnd = window_id as HWND;
    let inspect = || -> Result<(Window, HMONITOR, usize)> {
        if !crate::workspace::interactive() {
            return Err(Error::new("Unlock Windows before moving a window."));
        }
        let screens = monitors();
        let index = screens
            .iter()
            .position(|m| m.display == destination)
            .ok_or_else(|| Error::new("The selected display changed or disconnected."))?;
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
            .ok_or_else(|| Error::new("That app window is no longer available or allowed."))?;
        Ok((window, screens[index].id, index + 1))
    };
    let (window, monitor, number) = inspect()?;
    let app = window.process_name.trim_end_matches(".exe");
    // Unlike the inventory's nearest monitor, require a real intersection.
    let on_screen = || unsafe {
        IsIconic(hwnd) == 0 && MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) == monitor
    };
    if on_screen() {
        return Ok(format!("{app} is already on display {number}."));
    }
    place(hwnd, monitor, window.minimized)?;

    // A successful post to another UI thread isn't evidence of placement.
    let start = Instant::now();
    let unverified = || Error::new("Couldn't verify the window on the selected display.");
    while !on_screen() {
        if start.elapsed() >= Duration::from_secs(1) {
            return Err(unverified());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let (after, current, number) = inspect()?;
    if current != monitor || after.process_name != window.process_name || !on_screen() {
        return Err(unverified());
    }
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
    }
    Ok(format!("{app} is on display {number}."))
}

fn place(hwnd: HWND, monitor: HMONITOR, minimized: bool) -> Result<()> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return Err(Error::new("Cannot read the display's work area."));
    }
    let failed = || Error::new("Windows couldn't position that window.");
    let posted = if minimized {
        // Restore directly on the destination, never at the iconic coordinates
        // or with SW_RESTORE (which would activate the window).
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if unsafe { GetWindowPlacement(hwnd, &mut placement) } == 0 {
            return Err(failed());
        }
        let workspace = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW == 0;
        placement.rcNormalPosition = centered(placement.rcNormalPosition, &info, workspace)?;
        placement.showCmd = SW_SHOWNOACTIVATE as u32;
        placement.flags = WPF_ASYNCWINDOWPLACEMENT;
        unsafe { SetWindowPlacement(hwnd, &placement) }
    } else {
        // Move a maximized frame intact; re-maximizing would take focus.
        let rect = if unsafe { IsZoomed(hwnd) } != 0 {
            info.rcWork
        } else {
            let mut rect = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
                return Err(failed());
            }
            centered(rect, &info, false)?
        };
        unsafe {
            SetWindowPos(
                hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOZORDER,
            )
        }
    };
    if posted == 0 {
        return Err(failed());
    }
    Ok(())
}

fn centered(rect: RECT, info: &MONITORINFO, workspace: bool) -> Result<RECT> {
    let area = info.rcWork;
    let width = (rect.right - rect.left).min(area.right - area.left);
    let height = (rect.bottom - rect.top).min(area.bottom - area.top);
    if width <= 0 || height <= 0 {
        return Err(Error::new("Cannot determine the window's restored size."));
    }
    // WINDOWPLACEMENT excludes top/left taskbar offsets for non-tool windows.
    let origin = if workspace { info.rcMonitor } else { area };
    let left = origin.left + (area.right - area.left - width) / 2;
    let top = origin.top + (area.bottom - area.top - height) / 2;
    Ok(RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_and_normal_windows_fit_the_same_left_hand_work_area() {
        let screen = RECT {
            left: -1920,
            top: -200,
            right: 0,
            bottom: 880,
        };
        let info = MONITORINFO {
            rcMonitor: screen,
            rcWork: RECT {
                top: -160,
                ..screen
            },
            ..Default::default()
        };
        let window = RECT {
            right: 1200,
            bottom: 1500,
            ..Default::default()
        };
        let normal = centered(window, &info, false).unwrap();
        assert_eq!((normal.left, normal.right), (-1560, -360));
        assert_eq!((normal.top, normal.bottom), (-160, 880));
        let restored = centered(window, &info, true).unwrap();
        assert_eq!((restored.top, restored.bottom), (-200, 840));
    }
}
