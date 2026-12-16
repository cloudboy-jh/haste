//! Ambient context: title, PID and process of the foreground window, read at
//! hotkey press without changing focus. Windows first; macOS lands with the
//! second-platform slice.

use crate::error::{Error, Result};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct WindowContext {
    pub title: String,
    pub pid: u32,
    pub process_name: String,
    pub captured_at_unix_ms: u64,
}

impl WindowContext {
    pub fn unknown() -> Self {
        Self {
            title: "(unknown window)".to_string(),
            pid: 0,
            process_name: String::new(),
            captured_at_unix_ms: now_unix_ms(),
        }
    }

    /// One-line summary for logs and the model's task header.
    pub fn summary(&self) -> String {
        let title = if self.title.is_empty() {
            "(untitled)"
        } else {
            &self.title
        };
        let process = if self.process_name.is_empty() {
            "(unknown process)"
        } else {
            &self.process_name
        };
        format!("{title} — {process} (pid {})", self.pid)
    }
}

/// Best-effort capture for the press path: never fails the press, and redacts
/// windows belonging to excluded apps (e.g. password managers).
pub fn capture_best_effort() -> WindowContext {
    capture().unwrap_or_else(|_| WindowContext::unknown())
}

pub fn capture_filtered(excluded: &[String]) -> WindowContext {
    let ctx = capture_best_effort();
    let proc_lower = ctx.process_name.trim().to_ascii_lowercase();
    if !proc_lower.is_empty()
        && excluded
            .iter()
            .any(|e| e.trim().to_ascii_lowercase() == proc_lower)
    {
        return WindowContext {
            title: "(excluded app — not captured)".to_string(),
            pid: 0,
            process_name: String::new(),
            captured_at_unix_ms: now_unix_ms(),
        };
    }
    ctx
}

/// Resolve the executable file name for a running PID (used by both context
/// capture and the safety gate's allowlist/exclusion check).
#[cfg(target_os = "windows")]
pub fn process_name_for_pid(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const MAX_CHARS: usize = 512;
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut path_buf = [0u16; MAX_CHARS];
        let mut size = MAX_CHARS as u32;
        let out = if QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            path_buf.as_mut_ptr(),
            &mut size,
        ) != 0
        {
            let path = String::from_utf16_lossy(&path_buf[..size as usize]);
            path.rsplit(['\\', '/']).next().map(str::to_string)
        } else {
            None
        };
        CloseHandle(handle);
        out
    }
}

#[cfg(not(target_os = "windows"))]
pub fn process_name_for_pid(_pid: u32) -> Option<String> {
    None
}

fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(target_os = "windows")]
pub fn capture() -> Result<WindowContext> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    };

    const MAX_CHARS: usize = 512;

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return Err(Error::new("no foreground window"));
        }

        let mut title_buf = [0u16; MAX_CHARS];
        let title_len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), MAX_CHARS as i32);
        let title_len = title_len.max(0) as usize;
        let title = String::from_utf16_lossy(&title_buf[..title_len]);

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);

        let process_name = process_name_for_pid(pid).unwrap_or_default();

        Ok(WindowContext {
            title,
            pid,
            process_name,
            captured_at_unix_ms: now_unix_ms(),
        })
    }
}

#[cfg(not(target_os = "windows"))]
pub fn capture() -> Result<WindowContext> {
    Err(Error::with_fix(
        "window context capture is not implemented on this platform yet",
        "macOS context capture lands with the second-platform slice",
    ))
}
