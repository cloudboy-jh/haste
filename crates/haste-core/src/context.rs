//! Ambient context, captured without activating or modifying a window.

use crate::error::{Error, Result};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct WindowContext {
    pub title: String,
    pub pid: u32,
    /// A local identity for revalidation, never a history or model identifier.
    #[serde(skip)]
    pub window_id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<usize>,
    #[serde(skip)]
    pub pointer_display: Option<usize>,
    pub process_name: String,
    pub captured_at_unix_ms: u64,
}

impl WindowContext {
    pub fn unknown() -> Self {
        Self {
            title: "(unknown window)".to_string(),
            pid: 0,
            window_id: 0,
            display: None,
            pointer_display: None,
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
        match self.display {
            Some(index) => format!(
                "{title} — {process} (pid {}, display {})",
                self.pid,
                index + 1
            ),
            None => format!("{title} — {process} (pid {})", self.pid),
        }
    }
}

/// Best-effort capture for callers that do not require a verified voice route.
pub fn capture_best_effort() -> WindowContext {
    capture().unwrap_or_else(|_| WindowContext::unknown())
}

pub fn capture_filtered(excluded: &[String]) -> WindowContext {
    capture_allowed(excluded).unwrap_or_else(|_| WindowContext::unknown())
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

#[cfg(target_os = "macos")]
pub fn process_name_for_pid(pid: u32) -> Option<String> {
    crate::platform::macos::process_name_for_pid(pid)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn process_name_for_pid(_pid: u32) -> Option<String> {
    None
}

fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn capture() -> Result<WindowContext> {
    capture_allowed(&[])
}

pub(crate) fn capture_allowed(excluded: &[String]) -> Result<WindowContext> {
    let press = command_press()?;
    let authorized = authorize(press, excluded)?;
    if press.is_none() || command_press()? != press {
        return Ok(WindowContext::unknown());
    }
    let context = authorized.context();
    #[cfg(target_os = "macos")]
    let context = WindowContext {
        pointer_display: crate::platform::macos::pointer_cg_point()
            .and_then(crate::platform::workspace::pointer_display),
        ..context
    };
    Ok(context)
}

pub(crate) const HANDOFF: std::time::Duration = std::time::Duration::from_millis(100);
/// The browser reported a page or window, not the control with the caret.
pub(crate) const NO_TEXT_BOX: &str =
    "No text box found. Click in a field or use the Command shortcut.";
pub(crate) const UNCERTAIN_EDITOR: &str =
    "Couldn’t confirm the text field. Click in the field or use the Command shortcut.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    App,
    #[cfg(any(windows, test))]
    Desktop,
    #[cfg(any(windows, test))]
    Taskbar,
}

#[cfg(any(windows, test))]
impl Surface {
    pub(crate) fn from_class(class: &str) -> Option<Self> {
        match class {
            "Progman" | "WorkerW" => Some(Self::Desktop),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" => Some(Self::Taskbar),
            _ => None,
        }
    }

    // A rename Edit, Search or embedded XAML host must not become a command.
    pub(crate) fn idle_child(self, class: &str) -> bool {
        match self {
            Self::Desktop => matches!(class, "SHELLDLL_DefView" | "SysListView32"),
            Self::Taskbar => matches!(
                class,
                "MSTaskSwWClass" | "MSTaskListWClass" | "TrayNotifyWnd" | "ToolbarWindow32"
            ),
            Self::App => false,
        }
    }
}

/// A missing keyboard focus is different from a control whose provider hasn't
/// answered yet. Only the former can safely skip the editable-field probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    Idle,
    Control(u64),
    #[cfg(any(windows, test))]
    Caret(u64),
}

impl Focus {
    pub(crate) fn handle(self) -> Option<u64> {
        match self {
            Self::Idle => None,
            Self::Control(handle) => Some(handle),
            #[cfg(any(windows, test))]
            Self::Caret(handle) => Some(handle),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Press {
    pub window_id: u64,
    pub pid: u32,
    pub thread: u32,
    pub surface: Surface,
    pub focus: Focus,
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) use crate::platform::workspace::{command_press, voice_press};

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) use self::voice_press as command_press;

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn voice_press() -> Result<Option<Press>> {
    Err(Error::new(
        "Window focus detection is not available on this platform.",
    ))
}

pub(crate) struct Authorized(Option<(Press, String)>);

impl Authorized {
    pub(crate) fn context(self) -> WindowContext {
        self.0
            .map_or_else(WindowContext::unknown, |(press, name)| press.context(name))
    }
}

/// Privacy is mandatory even when there is no window to describe. The window
/// need not stay in front for a global command; a field is checked separately.
#[cfg(windows)]
pub(crate) fn authorize(press: Option<Press>, excluded: &[String]) -> Result<Authorized> {
    authorize_on(
        crate::platform::workspace::interactive(),
        press,
        excluded,
        process_name_for_pid,
    )
}

#[cfg(target_os = "macos")]
pub(crate) fn authorize(press: Option<Press>, excluded: &[String]) -> Result<Authorized> {
    if !crate::platform::workspace::interactive() {
        return Err(Error::new("Unlock your Mac before speaking."));
    }
    let Some(press) = press else {
        return Ok(Authorized(None));
    };
    let name = process_name_for_pid(press.pid)
        .ok_or_else(|| Error::new("Cannot verify the active app."))?;
    crate::safety::check_app(&name, excluded).map_err(Error::new)?;
    if press.surface != Surface::App && name != "finder" {
        return Err(Error::new("Cannot verify the macOS desktop."));
    }
    Ok(Authorized(Some((press, name))))
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn authorize(_: Option<Press>, _: &[String]) -> Result<Authorized> {
    Err(Error::new(
        "Window focus detection is not available on this platform.",
    ))
}

#[cfg(any(windows, test))]
fn authorize_on(
    interactive: bool,
    press: Option<Press>,
    excluded: &[String],
    process: impl FnOnce(u32) -> Option<String>,
) -> Result<Authorized> {
    if !interactive {
        return Err(Error::new("Unlock Windows before speaking."));
    }
    let Some(press) = press else {
        return Ok(Authorized(None));
    };
    let name = process(press.pid).ok_or_else(|| Error::new("Cannot verify the active app."))?;
    crate::safety::check_app(&name, excluded).map_err(Error::new)?;
    if press.surface != Surface::App && !name.eq_ignore_ascii_case("explorer.exe") {
        return Err(Error::new("Cannot verify the Windows shell."));
    }
    Ok(Authorized(Some((press, name))))
}

impl Press {
    #[cfg(windows)]
    fn context(self, process_name: String) -> WindowContext {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
        let hwnd = self.window_id as _;
        let title = match self.surface {
            Surface::Desktop => "Windows desktop".into(),
            Surface::Taskbar => "Windows taskbar".into(),
            Surface::App => {
                let mut buf = [0u16; 512];
                let count = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
                String::from_utf16_lossy(&buf[..count.max(0) as usize])
            }
        };
        let display =
            crate::platform::workspace::display_for(hwnd, self.surface == Surface::Desktop);
        WindowContext {
            title,
            pid: self.pid,
            window_id: self.window_id,
            display,
            pointer_display: None,
            process_name,
            captured_at_unix_ms: now_unix_ms(),
        }
    }

    #[cfg(target_os = "macos")]
    fn context(self, process_name: String) -> WindowContext {
        if self.window_id == 0 {
            return WindowContext::unknown();
        }
        let Some(window) = crate::platform::macos::owned_window(self.pid, self.window_id) else {
            return WindowContext::unknown();
        };
        let display = crate::platform::workspace::display_for(&window);
        let title = if window.title.is_empty() {
            crate::platform::macos::ax_focused_window_title(&window)
                .unwrap_or_else(|| "(untitled)".into())
        } else {
            window.title
        };
        WindowContext {
            title,
            pid: self.pid,
            window_id: self.window_id,
            display,
            pointer_display: None,
            process_name,
            captured_at_unix_ms: now_unix_ms(),
        }
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn context(self, _: String) -> WindowContext {
        WindowContext::unknown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_window_still_requires_the_unlocked_input_desktop() {
        let process = |_| -> Option<String> { panic!("there is no foreground process") };
        assert!(authorize_on(false, None, &[], process).is_err());
        let ctx = authorize_on(true, None, &[], process).unwrap().context();
        assert_eq!((ctx.pid, ctx.window_id, ctx.display), (0, 0, None));
        assert!(ctx.process_name.is_empty());
    }

    #[test]
    fn no_keyboard_focus_does_not_bypass_process_privacy() {
        let press = Press {
            window_id: 3,
            pid: 7,
            thread: 5,
            surface: Surface::App,
            focus: Focus::Idle,
        };
        let excluded = ["Private".into()];
        for name in [None, Some("CredentialUIBroker.exe"), Some("private.exe")] {
            let app = |_| name.map(str::to_owned);
            assert!(authorize_on(true, Some(press), &excluded, app).is_err());
        }
        let shell = Press {
            surface: Surface::Taskbar,
            ..press
        };
        assert!(authorize_on(true, Some(shell), &[], |_| Some("other.exe".into())).is_err());
    }

    #[test]
    fn task_context_identifies_the_display_but_does_not_leak_handles() {
        let ctx = WindowContext {
            window_id: 918273,
            display: Some(1),
            title: "Windows desktop".into(),
            process_name: "explorer.exe".into(),
            ..WindowContext::unknown()
        };
        assert!(ctx.summary().contains("display 2"));
        assert!(!ctx.summary().contains("918273"));
        let json = serde_json::to_value(&ctx).unwrap();
        assert!(json.get("window_id").is_none());
        assert_eq!(json["display"], 1);
    }

    #[test]
    fn explorer_editing_and_search_are_not_idle_shell_surfaces() {
        assert_eq!(Surface::from_class("WorkerW"), Some(Surface::Desktop));
        assert_eq!(
            Surface::from_class("Shell_SecondaryTrayWnd"),
            Some(Surface::Taskbar)
        );
        assert_eq!(Surface::from_class("CabinetWClass"), None);
        assert!(Surface::Desktop.idle_child("SysListView32"));
        for class in [
            "Edit",
            "SearchBox",
            "Windows.UI.Core.CoreWindow",
            "RichEditD2DPT",
            "",
        ] {
            assert!(!Surface::Desktop.idle_child(class));
            assert!(!Surface::Taskbar.idle_child(class));
        }
    }
}
