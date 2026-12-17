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
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetWindowPlacement,
    GWL_EXSTYLE, GW_OWNER, SW_SHOWNOACTIVATE, WINDOWPLACEMENT, WPF_ASYNCWINDOWPLACEMENT,
    WS_EX_TOOLWINDOW,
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
    Multiple,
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
                if search.hwnd.is_some() {
                    search.found = Presence::Multiple;
                    search.hwnd = None;
                    return 0;
                }
                search.found = if IsIconic(hwnd) == 0 {
                    Presence::Window
                } else {
                    Presence::Minimized
                };
                search.hwnd = Some(hwnd);
            }
            1
        }
    }
    let enumerated = unsafe { EnumWindows(Some(visit), (&mut search as *mut Search) as LPARAM) };
    if enumerated == 0 && search.found != Presence::Multiple {
        return Err(Error::new("Could not verify the application's windows."));
    }
    Ok(Some((search.found, search.hwnd)))
}

fn check_focus(before: HWND, exe: &str) -> Result<()> {
    let current = unsafe { GetForegroundWindow() };
    if before != current && !current.is_null() {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(current, &mut pid) };
        if crate::context::process_name_for_pid(pid)
            .is_some_and(|name| name.eq_ignore_ascii_case(exe))
        {
            return Err(Error::new(
                "uncertain: the application took focus. No further action was taken.",
            ));
        }
    }
    Ok(())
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

fn unminimize(hwnd: HWND, exe: &str, app: &App) -> Result<String> {
    let label = &app.display;
    let before = unsafe { GetForegroundWindow() };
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
    check_focus(before, exe)?;
    if inspect(exe, &app.path)? != Some((Presence::Window, Some(hwnd))) {
        return Err(Error::new(format!(
            "unverified: couldn't confirm {label}'s restored window."
        )));
    }
    Ok(format!("Opened {label}."))
}

fn existing(exe: &str, app: &App, seen: Presence, hwnd: Option<HWND>) -> Result<String> {
    match (seen, hwnd) {
        (Presence::Window, _) => Ok(format!("{} is already open.", app.display)),
        (Presence::Minimized, Some(hwnd)) => unminimize(hwnd, exe, app),
        (Presence::Background, _) => Ok(format!(
            "{} is already running in the background.",
            app.display
        )),
        (Presence::Multiple, _) => Err(Error::new(format!(
            "ambiguous: multiple {} windows are open. Choose one window.",
            app.display
        ))),
        _ => Err(Error::new(format!(
            "{} is running in the background, but there is no window to restore.",
            app.display
        ))),
    }
}

pub(super) fn open(exe: &str, app: &App) -> Result<String> {
    let label = &app.display;
    if let Some((seen, hwnd)) = inspect(exe, &app.path)? {
        return existing(exe, app, seen, hwnd);
    }
    // Keep the verified image open without write/delete sharing through
    // CreateProcess. Recheck in case a window appeared before spawning.
    let file = trust::verify(exe, app)?;
    let alias = app
        .store
        .as_ref()
        .and_then(|store| super::alias::find(exe, store));
    if let Some((seen, hwnd)) = inspect(exe, &app.path)? {
        return existing(exe, app, seen, hwnd);
    }
    if !crate::workspace::interactive() {
        return Err(Error::new("Unlock Windows before starting an application."));
    }
    let before = unsafe { GetForegroundWindow() };
    // AUMID activation has no no-activate contract. Never use it as a fallback.
    if let Some((entry, _alias_file)) = alias {
        spawn(&entry, Mode::Launch)?;
    } else if app.store.is_some() {
        return Err(Error::new(format!(
            "unavailable: enable the App Execution Alias for {label} in Windows to start it without activation."
        )));
    } else {
        spawn(&app.path, Mode::Launch)?;
    }
    drop(file);

    // Observe startup and PID handoff without issuing another launch.
    let start = Instant::now();
    let mut since = None;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        check_focus(before, exe)?;
        if let Some((seen, hwnd)) = inspect(exe, &app.path)? {
            match seen {
                Presence::Window => return Ok(format!("Opened {label}.")),
                Presence::Minimized | Presence::Multiple => return existing(exe, app, seen, hwnd),
                Presence::Background => {
                    if since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(2) {
                        return Ok(format!("Started {label} in the background."));
                    }
                }
            }
        } else {
            since = None;
        }
        if start.elapsed() >= Duration::from_secs(10) {
            return Err(Error::new(format!(
                "Started {label}, but couldn't verify a running process within 10 seconds."
            )));
        }
    }
}

pub(super) fn open_project(app: &App, project: &super::super::Project) -> Result<String> {
    const EXE: &str = "code.exe";
    if app.store.is_some() {
        return Err(Error::new(
            "Install desktop VS Code to open a local project.",
        ));
    }
    let folder = project
        .path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::new("Cannot identify the project folder."))?;
    let _image = trust::verify(EXE, app)?;
    // Reject a conflicting image before invoking Code's single-instance handoff.
    inspect(EXE, &app.path)?;
    let editor_windows = || {
        crate::workspace::windows()
            .into_iter()
            .filter(|w| w.process_name.eq_ignore_ascii_case(EXE))
    };
    let matches_project = |window: &crate::workspace::Window| {
        let mut title = [0u16; 1024];
        let n = unsafe {
            GetWindowTextW(
                window.window_id as HWND,
                title.as_mut_ptr(),
                title.len() as i32,
            )
        };
        n > 0
            && (n as usize) < title.len() - 1
            && String::from_utf16(&title[..n as usize])
                .is_ok_and(|s| super::super::project::code_title_matches(&s, folder))
    };
    let previous: Vec<_> = editor_windows().collect();
    if previous.iter().any(matches_project) {
        return Err(Error::new(
            "A VS Code window already has that project name. No duplicate was opened.",
        ));
    }
    project.revalidate(&crate::storage::Settings::load().project_roots)?;
    if !crate::workspace::interactive() {
        return Err(Error::new("Unlock Windows before opening a project."));
    }
    let before = unsafe { GetForegroundWindow() };
    spawn(&app.path, Mode::Project(&project.path))?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(150));
        check_focus(before, EXE)?;
        let mut matching = editor_windows()
            .filter(|w| !previous.iter().any(|p| p.window_id == w.window_id) && matches_project(w));
        if let Some(window) = matching.next() {
            if matching.next().is_some()
                || !image(window.pid, &mut [0u16; 32768])
                    .is_some_and(|path| path.as_os_str().eq_ignore_ascii_case(&app.path))
            {
                break;
            }
            return Ok("Opened the configured project in VS Code.".into());
        }
    }
    Err(Error::new("unverified: couldn't confirm the project in a new VS Code window. Check the editor before retrying."))
}
