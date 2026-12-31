mod placement;
pub(crate) use placement::{arrange, move_window};

use super::{Display, Window, WindowCommand};
use crate::error::{Error, Result};
use crate::{safety, context::process_name_for_pid, storage::Settings};
use std::{
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT},
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC,
            HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
        },
    },
    UI::{
        HiDpi::{
            GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
        },
        WindowsAndMessaging::{
            EnumWindows, GetCursorPos, GetShellWindow, GetWindow, GetWindowLongW,
            GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_OWNER,
            MONITORINFOF_PRIMARY, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        },
    },
};

// DPI awareness is a property of the calling thread. Never change the process
// default or leave an executor/overlay thread in another awareness context.
pub(crate) struct Physical(DPI_AWARENESS_CONTEXT);

impl Physical {
    pub(crate) fn enter() -> Option<Self> {
        let old =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        (!old.is_null()).then(|| Self(old))
    }
}

impl Drop for Physical {
    fn drop(&mut self) {
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

struct Monitor {
    id: HMONITOR,
    display: Display,
    work: RECT,
}

fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn visit(id: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut x_dpi, mut y_dpi) = (0, 0);
        if unsafe { GetMonitorInfoW(id, &mut info) } == 0
            || unsafe { GetDpiForMonitor(id, MDT_EFFECTIVE_DPI, &mut x_dpi, &mut y_dpi) } < 0
            || x_dpi == 0
        {
            return 0;
        }
        let bounds = info.rcMonitor;
        let display = Display {
            x: bounds.left,
            y: bounds.top,
            width: bounds.right.abs_diff(bounds.left),
            height: bounds.bottom.abs_diff(bounds.top),
            scale: f64::from(x_dpi) / 96.0,
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        };
        // EnumDisplayMonitors invokes the callback synchronously.
        unsafe { &mut *(data as *mut Vec<Monitor>) }.push(Monitor {
            id,
            display,
            work: info.rcWork,
        });
        1
    }
    let mut list: Vec<Monitor> = Vec::new();
    if unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(visit),
            (&mut list as *mut _) as LPARAM,
        )
    } == 0
    {
        // A hot-unplug must not silently shift indices in a partial snapshot.
        return Vec::new();
    }
    list.sort_unstable_by_key(|m| (m.display.x, m.display.y));
    list
}

pub(super) fn displays() -> Vec<Display> {
    let Some(_physical) = Physical::enter() else {
        return Vec::new();
    };
    monitors().into_iter().map(|m| m.display).collect()
}

pub(crate) fn display_for(hwnd: HWND, desktop: bool) -> Option<usize> {
    let _physical = Physical::enter()?;
    let id = if desktop {
        // Progman/WorkerW span the virtual desktop; their largest intersection
        // is not evidence of which monitor the user is pointing at.
        let mut pos = POINT::default();
        if unsafe { GetCursorPos(&mut pos) } == 0 {
            return None;
        }
        unsafe { MonitorFromPoint(pos, MONITOR_DEFAULTTONULL) }
    } else {
        unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }
    };
    monitors().iter().position(|m| m.id == id)
}

struct Snapshot<'a> {
    monitors: &'a [Monitor],
    excluded: &'a [String],
    shell: HWND,
    windows: Vec<Window>,
}

impl Snapshot<'_> {
    fn window(&self, hwnd: HWND) -> Option<Window> {
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if thread == 0
            || pid == 0
            || pid == std::process::id()
            || hwnd == self.shell
            || unsafe { IsWindowVisible(hwnd) } == 0
        {
            return None;
        }
        let process_name = process_name_for_pid(pid)?;
        safety::check_app(&process_name, self.excluded).ok()?;
        let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        if style & WS_EX_APPWINDOW == 0
            && (style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0
                || !unsafe { GetWindow(hwnd, GW_OWNER) }.is_null())
        {
            return None;
        }
        let mut cloaked = 0u32;
        if unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            )
        } < 0
            || cloaked != 0
        {
            return None;
        }
        if process_name.eq_ignore_ascii_case("explorer.exe")
            && super::shell::shell_class(hwnd).is_some()
        {
            return None;
        }
        // MonitorFromWindow uses the pre-minimize rectangle for iconic windows.
        let minimized = unsafe { IsIconic(hwnd) } != 0;
        let id = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let display = self.monitors.iter().position(|m| m.id == id)?;
        let mut owner = 0;
        if unsafe { GetWindowThreadProcessId(hwnd, &mut owner) } != thread || owner != pid {
            return None;
        }
        Some(Window {
            pid,
            window_id: hwnd as u64,
            display,
            process_name,
            minimized,
        })
    }
}

pub(super) fn windows(
    only: Option<(u32, u64)>,
    displays: Option<&mut Vec<Display>>,
) -> Vec<Window> {
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
        // The enumerator never retains this reference outside EnumWindows.
        let snapshot = unsafe { &mut *(data as *mut Snapshot<'_>) };
        if let Some(window) = snapshot.window(hwnd) {
            snapshot.windows.push(window);
        }
        1
    }
    if !super::shell::interactive() {
        return Vec::new();
    }
    let Some(_physical) = Physical::enter() else {
        return Vec::new();
    };
    let monitors = monitors();
    if monitors.is_empty() {
        return Vec::new();
    }
    if let Some(displays) = displays {
        displays.extend(monitors.iter().map(|m| m.display));
    }
    let settings = Settings::load();
    let mut snapshot = Snapshot {
        monitors: &monitors,
        excluded: &settings.excluded_apps,
        shell: unsafe { GetShellWindow() },
        windows: Vec::new(),
    };
    if let Some((pid, id)) = only {
        return snapshot
            .window(id as HWND)
            .filter(|w| w.pid == pid && w.window_id == id)
            .into_iter()
            .collect();
    }
    if unsafe { EnumWindows(Some(visit), (&mut snapshot as *mut _) as LPARAM) } == 0 {
        return Vec::new();
    }
    snapshot.windows
}

pub(crate) fn control_window(
    pid: u32,
    id: u64,
    command: WindowCommand,
    before_write: &mut dyn FnMut() -> Result<()>,
) -> Result<String> {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PostMessageW, ShowWindowAsync, SW_MINIMIZE, WM_CLOSE,
    };

    let target = windows(Some((pid, id)), None)
        .pop()
        .ok_or_else(|| Error::new("stale: The original window is no longer available."))?;
    let hwnd = id as HWND;
    let owner = || {
        let mut current = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut current) };
        current
    };
    let name = target.process_name.trim_end_matches(".exe");
    if command == WindowCommand::Minimize && target.minimized {
        return Ok(format!("Minimized {name}."));
    }
    before_write()?;
    if owner() != pid || !super::interactive() {
        return Err(Error::new("stale: The target window changed."));
    }
    let sent = unsafe {
        match command {
            WindowCommand::Minimize => ShowWindowAsync(hwnd, SW_MINIMIZE),
            WindowCommand::Close => PostMessageW(hwnd, WM_CLOSE, 0, 0),
        }
    };
    let start = Instant::now();
    while sent != 0 && start.elapsed() < Duration::from_secs(2) {
        match command {
            WindowCommand::Minimize if owner() == pid && unsafe { IsIconic(hwnd) } != 0 => {
                return Ok(format!("Minimized {name}."));
            }
            WindowCommand::Close if owner() == 0 || unsafe { IsWindowVisible(hwnd) } == 0 => {
                return Ok(format!("Closed the {name} window."));
            }
            _ => std::thread::sleep(Duration::from_millis(30)),
        }
    }
    Err(Error::new("unverified: Check the window for a prompt before retrying."))
}
