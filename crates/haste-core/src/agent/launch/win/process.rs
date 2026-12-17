//! The index is a hint, never evidence that a window or process still exists.
use super::{spawn, trust, App, Duration, Error, Instant, Mode, Result};
use std::ffi::OsString;
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_NO_MORE_FILES, HWND, INVALID_HANDLE_VALUE, LPARAM,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowPlacement,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetWindowPlacement, SetWindowPos,
    GWL_EXSTYLE, GW_OWNER, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, WINDOWPLACEMENT, WPF_ASYNCWINDOWPLACEMENT, WS_EX_TOOLWINDOW,
};

fn session(pid: u32) -> Option<u32> {
    let mut id = 0;
    (unsafe { ProcessIdToSessionId(pid, &mut id) } != 0).then_some(id)
}

fn image(pid: u32, buffer: &mut [u16]) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(handle);
        let mut n = buffer.len() as u32;
        if QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut n) == 0 {
            return None;
        }
        Some(OsString::from_wide(&buffer[..n as usize]).into())
    }
}

pub(super) fn images(filter: Option<&str>, mut visit: impl FnMut(u32, PathBuf)) -> Result<()> {
    let current = session(unsafe { GetCurrentProcessId() })
        .ok_or_else(|| Error::new("Cannot verify the current Windows session."))?;
    let failed = || Error::new("Cannot check running applications. Background status is unknown.");
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(failed());
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut buffer = vec![0u16; 32768];
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while more != 0 {
        let pid = entry.th32ProcessID;
        let matches = filter.is_none_or(|exe| {
            let name = &entry.szExeFile;
            let n = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            if exe.is_ascii() {
                n == exe.len()
                    && name[..n]
                        .iter()
                        .zip(exe.bytes())
                        .all(|(&w, c)| w < 128 && (w as u8).eq_ignore_ascii_case(&c))
            } else {
                String::from_utf16(&name[..n]).is_ok_and(|s| s.to_lowercase() == exe)
            }
        });
        if matches && session(pid) == Some(current) {
            match image(pid, &mut buffer) {
                Some(path) => visit(pid, path),
                None if filter.is_some() => return Err(Error::new("A matching process exists but its image could not be verified. Not starting another instance.")),
                None => {}
            }
        }
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    if unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
        return Err(failed());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Presence {
    Window,
    Minimized,
    Background,
}

#[cfg(test)]
pub(super) fn observe(exe: &str, path: &Path) -> Result<Option<Presence>> {
    Ok(inspect(exe, path)?.map(|(presence, _)| presence))
}

fn inspect(exe: &str, path: &Path) -> Result<Option<(Presence, Option<HWND>)>> {
    struct Search {
        pids: Vec<u32>,
        found: Presence,
        hwnd: Option<HWND>,
    }
    let mut search = Search {
        pids: Vec::new(),
        found: Presence::Background,
        hwnd: None,
    };
    let mut conflict = false;
    images(Some(exe), |pid, image| {
        if image.as_os_str().eq_ignore_ascii_case(path.as_os_str()) {
            search.pids.push(pid);
        } else {
            conflict = true;
        }
    })?;
    if conflict {
        return Err(Error::new("A different application with that executable name is already running. Not starting another instance."));
    }
    if search.pids.is_empty() {
        return Ok(None);
    }
    // A launch can surface an owned dialog or tool window, not just its
    // main window. Check the actual target process, not unrelated focus changes.
    let foreground = unsafe { GetForegroundWindow() };
    if !foreground.is_null() {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(foreground, &mut pid) };
        if search.pids.contains(&pid) {
            return Ok(Some((Presence::Window, Some(foreground))));
        }
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
        // EnumWindows is synchronous; data remains valid through each callback.
        unsafe {
            let search = &mut *(data as *mut Search);
            if IsWindowVisible(hwnd) == 0
                || !GetWindow(hwnd, GW_OWNER).is_null()
                || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
            {
                return 1;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if search.pids.contains(&pid) {
                if IsIconic(hwnd) == 0 {
                    search.found = Presence::Window;
                    search.hwnd = Some(hwnd);
                    return 0;
                }
                search.found = Presence::Minimized;
                search.hwnd.get_or_insert(hwnd);
            }
            1
        }
    }
    let enumerated = unsafe { EnumWindows(Some(visit), (&mut search as *mut Search) as LPARAM) };
    if enumerated == 0 && search.found != Presence::Window {
        return Err(Error::new("Could not verify the application's windows."));
    }
    Ok(Some((search.found, search.hwnd)))
}

fn raise_no_activate(hwnd: HWND) {
    if unsafe { GetForegroundWindow() } == hwnd {
        return;
    }
    // Toggle topmost with SWP_NOACTIVATE so the window surfaces above other
    // normal windows without taking keyboard focus.
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
    }
}

fn restore_no_activate(hwnd: HWND) -> bool {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    if unsafe { GetWindowPlacement(hwnd, &mut placement) } == 0 {
        return false;
    }
    placement.showCmd = SW_SHOWNOACTIVATE as u32;
    placement.flags = WPF_ASYNCWINDOWPLACEMENT;
    unsafe { SetWindowPlacement(hwnd, &placement) != 0 }
}

fn unminimize(hwnd: HWND, label: &str) -> Result<String> {
    if !crate::workspace::interactive() {
        return Err(Error::new("Unlock Windows before opening an application."));
    }
    if !restore_no_activate(hwnd) {
        return Err(Error::new(format!("Could not restore {label}'s window.")));
    }
    let start = Instant::now();
    while unsafe { IsIconic(hwnd) } != 0 && start.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(25));
    }
    raise_no_activate(hwnd);
    Ok(format!("Opened {label}."))
}

fn show_existing(hwnd: Option<HWND>, label: &str) -> String {
    if let Some(hwnd) = hwnd {
        if crate::workspace::interactive() {
            raise_no_activate(hwnd);
        }
    }
    format!("Showed {label} (already running).")
}

pub(super) fn open(exe: &str, app: &App) -> Result<String> {
    let label = &app.display;
    let mut was_background = false;
    match inspect(exe, &app.path)? {
        Some((Presence::Window, hwnd)) => {
            return Ok(show_existing(hwnd, label));
        }
        Some((Presence::Minimized, Some(hwnd))) => {
            return unminimize(hwnd, label);
        }
        Some((Presence::Background, _)) | Some((Presence::Minimized, None)) => {
            was_background = true;
        }
        None => {}
    }
    // Keep the verified image open without write/delete sharing through
    // CreateProcess. Recheck in case a window appeared before spawning.
    let file = trust::verify(exe, app)?;
    let alias = app
        .store
        .as_ref()
        .and_then(|store| super::alias::find(exe, store));
    match inspect(exe, &app.path)? {
        Some((Presence::Window, hwnd)) => {
            return Ok(show_existing(hwnd, label));
        }
        Some((Presence::Minimized, Some(hwnd))) => {
            return unminimize(hwnd, label);
        }
        _ => {}
    }
    if !crate::workspace::interactive() {
        return Err(Error::new("Unlock Windows before starting an application."));
    }
    // Store apps cannot be launched directly from WindowsApps. Prefer a
    // verified App Execution Alias, falling back to AUMID activation.
    if let Some((entry, _alias_file)) = alias {
        spawn(&entry, Mode::Launch)?;
    } else if let Some(store) = &app.store {
        super::alias::activate(&store.aumid)?;
    } else {
        spawn(&app.path, Mode::Launch)?;
    }
    drop(file);

    // Successful launch is not proof of a running window. Wait through startup,
    // PID handoff, or single-instance tray wakeup; never steal focus.
    let start = Instant::now();
    let mut since = None;
    let mut restored = false;
    let timeout = if was_background {
        Duration::from_secs(5)
    } else {
        Duration::from_secs(10)
    };
    loop {
        std::thread::sleep(Duration::from_millis(100));
        if let Some((seen, hwnd)) = inspect(exe, &app.path)? {
            match seen {
                Presence::Window => {
                    if let Some(hwnd) = hwnd {
                        raise_no_activate(hwnd);
                    }
                    return Ok(format!("Opened {label}."));
                }
                Presence::Minimized => {
                    if let Some(hwnd) = hwnd.filter(|_| !restored) {
                        restored = restore_no_activate(hwnd);
                    } else if since.get_or_insert_with(Instant::now).elapsed()
                        >= Duration::from_millis(500)
                    {
                        return Ok(format!("Opened {label}."));
                    }
                }
                Presence::Background => {
                    let settle = if was_background {
                        Duration::from_secs(4)
                    } else {
                        Duration::from_secs(2)
                    };
                    if since.get_or_insert_with(Instant::now).elapsed() >= settle {
                        return Ok(format!("Started {label} in the background."));
                    }
                }
            }
        } else {
            since = None;
        }
        if start.elapsed() >= timeout {
            if was_background {
                return Ok(format!("{label} is running in the background."));
            }
            return Err(Error::new(format!(
                "Started {label}, but couldn't verify a running process within 10 seconds."
            )));
        }
    }
}
