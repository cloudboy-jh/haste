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
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetWindowPlacement, GWL_EXSTYLE, GW_OWNER,
    SW_SHOWNOACTIVATE, WINDOWPLACEMENT, WPF_ASYNCWINDOWPLACEMENT, WS_EX_TOOLWINDOW,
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
        let owner = matches.then(|| session(pid)).flatten();
        if matches && filter.is_some() && owner.is_none() {
            return Err(Error::new(
                "Cannot check the session of a matching process. Not starting another instance.",
            ));
        }
        if owner == Some(current) {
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
                    // EnumWindows visits the topmost normal window first.
                    // Showing an app may use that window; background actions
                    // still reject Multiple rather than choose a document.
                    search.found = Presence::Multiple;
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

pub(in super::super) fn preflight_show(exe: &str, app: &App) -> Result<()> {
    match inspect(exe, &app.path)? {
        Some((_, Some(_))) => Ok(()),
        _ => trust::verify(exe, app).map(drop),
    }
}

fn owner(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

fn owns_window(hwnd: HWND, path: &Path, buffer: &mut [u16]) -> bool {
    let pid = owner(hwnd);
    pid != 0
        && image(pid, buffer).is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(path))
        && owner(hwnd) == pid
}

pub(in super::super) fn show(
    exe: &str,
    app: &App,
    before_write: &mut dyn FnMut() -> Result<()>,
) -> Result<String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetForegroundWindow, ShowWindowAsync, SW_RESTORE,
    };
    let mut buffer = vec![0u16; 32768];
    let window = || Ok::<_, Error>(inspect(exe, &app.path)?.and_then(|(_, hwnd)| hwnd));
    let mut target = window()?;
    if target.is_none() {
        // A native launch also lets a single-instance app reopen from the tray.
        let _image = trust::verify(exe, app)?;
        target = window()?;
        if target.is_none() {
            before_write()?;
            spawn(&app.path, Mode::Visible)?;
        }
    }
    if let Some(hwnd) = target {
        before_write()?;
        if !owns_window(hwnd, &app.path, &mut buffer) {
            return Err(Error::new("stale: The target window changed."));
        }
        if unsafe { IsIconic(hwnd) } != 0 {
            unsafe { ShowWindowAsync(hwnd, SW_RESTORE) };
        }
        before_write()?;
        if !owns_window(hwnd, &app.path, &mut buffer) {
            return Err(Error::new("stale: The target window changed."));
        }
        // Respect Windows' foreground lock. Never attach input queues,
        // simulate a keystroke, or repeatedly pull focus back.
        unsafe { SetForegroundWindow(hwnd) };
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        let front = unsafe { GetForegroundWindow() };
        if !front.is_null()
            && unsafe { IsWindowVisible(front) } != 0
            && unsafe { IsIconic(front) } == 0
            && owns_window(front, &app.path, &mut buffer)
        {
            return Ok(format!("Showing {}.", app.display));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(Error::new(format!(
        "unverified: I couldn't confirm a visible {} window in front.",
        app.display
    )))
}

pub(in super::super) fn running_pid(exe: &str, app: &App) -> Result<u32> {
    let (_, Some(hwnd)) = inspect(exe, &app.path)?
        .ok_or_else(|| Error::new(format!("{} is not running.", app.display)))?
    else {
        return Err(Error::new(
            "No application window is available for a normal quit.",
        ));
    };
    let pid = owner(hwnd);
    if pid == 0
        || crate::platform::workspace::windows()
            .iter()
            .any(|window| window.pid != pid && window.process_name.eq_ignore_ascii_case(exe))
    {
        return Err(ambiguous(&app.display));
    }
    Ok(pid)
}

pub(in super::super) fn quit(
    pid: u32,
    name: &str,
    before_write: &mut dyn FnMut() -> Result<()>,
) -> Result<String> {
    use crate::platform::workspace::{self, WindowCommand};
    use windows_sys::Win32::Foundation::STILL_ACTIVE;
    use windows_sys::Win32::System::Threading::GetExitCodeProcess;

    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return Err(Error::new("Cannot verify the application to quit."));
    }
    let process = unsafe { OwnedHandle::from_raw_handle(handle) };
    let exited = || {
        let mut status = 0;
        unsafe {
            GetExitCodeProcess(process.as_raw_handle(), &mut status) != 0
                && status != STILL_ACTIVE as u32
        }
    };
    // Ask the application to close normally. A save prompt or an app that
    // stays in the tray is not a successful quit, and never merits a kill.
    for window in workspace::windows().into_iter().filter(|w| w.pid == pid) {
        if exited() {
            break;
        }
        workspace::control_window(pid, window.window_id, WindowCommand::Close, before_write)?;
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if exited() {
            return Ok(format!("Quit {}.", name.trim_end_matches(".exe")));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(Error::new(
        "unverified: The app is still running. Check for a save prompt or tray icon.",
    ))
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
    if before.is_null() || !crate::platform::workspace::interactive() {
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
        (Presence::Multiple, _) => Err(ambiguous(&app.display)),
        _ => Err(Error::new(format!(
            "{} is running in the background, but there is no window to restore.",
            app.display
        ))),
    }
}

// STARTF_USESHOWWINDOW alone is only a hint. Restrict cold starts to an
// explicit windowless mode in the browser's standard machine installation.
// A per-user App Path, a Store activation alias or a matching basename alone
// must never be enough to select this strategy.
fn background_image(exe: &str, app: &App) -> Result<std::fs::File> {
    if !super::browser_dir(exe).is_some_and(|dir| {
        [super::CSIDL_PROGRAM_FILES, super::CSIDL_PROGRAM_FILESX86]
            .into_iter()
            .filter_map(super::folder)
            .any(|root| {
                root.join(dir)
                    .join(exe)
                    .as_os_str()
                    .eq_ignore_ascii_case(app.path.as_os_str())
            })
    }) {
        return Err(super::super::unsafe_start(&app.display));
    }
    trust::verify(exe, app)
}

pub(in super::super) fn preflight(exe: &str, app: &App) -> Result<()> {
    match inspect(exe, &app.path)? {
        Some((Presence::Multiple, _)) => Err(ambiguous(&app.display)),
        Some(_) => Ok(()),
        None => background_image(exe, app).map(drop),
    }
}

fn ambiguous(label: &str) -> Error {
    Error::new(format!(
        "ambiguous: multiple {label} windows are open. Choose one window."
    ))
}

pub(in super::super) fn open(exe: &str, app: &App) -> Result<String> {
    let label = &app.display;
    if let Some((seen, hwnd)) = inspect(exe, &app.path)? {
        return existing(exe, app, seen, hwnd);
    }
    // Keep the verified image open without write/delete sharing through
    // CreateProcess. Recheck in case a window appeared before spawning.
    let file = background_image(exe, app)?;
    if let Some((seen, hwnd)) = inspect(exe, &app.path)? {
        return existing(exe, app, seen, hwnd);
    }
    if !crate::platform::workspace::interactive() {
        return Err(Error::new("Unlock Windows before starting an application."));
    }
    let before = unsafe { GetForegroundWindow() };
    if before.is_null() {
        return Err(Error::new(
            "Cannot verify which app has focus. Nothing was opened.",
        ));
    }
    spawn(&app.path, Mode::BackgroundBrowser)?;
    drop(file);

    // Observe startup and PID handoff without issuing another launch.
    let start = Instant::now();
    let mut since = None;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        check_focus(before, exe)?;
        if inspect(exe, &app.path)?.is_some() {
            if since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(2) {
                return Ok(format!("Started {label} in the background."));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neither_unsafe_apps_nor_browser_lookalikes_can_start() {
        for exe in ["spotify.exe", "code.exe", "steam.exe", "chrome.exe"] {
            let app = App {
                path: Path::new(r"C:\Users\Public").join(exe),
                display: exe.into(),
                installed: true,
            };
            let err = background_image(exe, &app).unwrap_err();
            assert!(err.message.contains("could take focus"));
        }
    }
}
