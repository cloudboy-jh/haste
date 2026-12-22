//! Background control and dictation. Only inert identity data crosses COM apartments.
use crate::error::Result;
use crate::storage::Settings;

#[cfg(any(windows, target_os = "macos", test))]
mod request;
#[cfg(any(windows, target_os = "macos", test))]
mod text;
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::{execute, focused_with, insert, verify_window, window_for};
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::insert_checked;
#[cfg(target_os = "macos")]
pub use macos::{execute, focused_with, insert, verify_window, window_for};

/// A capture is not a license to type into whatever has focus later. The field,
/// document and all available selection evidence must still match at insertion.
#[derive(Clone, PartialEq, Eq)]
pub struct Field {
    pub pid: u32,
    pub window_id: u64,
    thread: u32,
    focus_handle: u64,
    runtime_id: Vec<i32>,
    digest: [u8; 32],
    selection: Option<std::ops::Range<usize>>,
    #[cfg(target_os = "macos")]
    original: Option<crate::platform::macos::AxIdentity>,
    adjacent: (Option<char>, Option<char>),
    window_fallback: bool,
}

impl Field {
    pub fn adjacent(&self) -> (Option<char>, Option<char>) {
        self.adjacent
    }

    pub(crate) fn has_selection(&self) -> bool {
        self.selection.is_some()
    }

    pub(crate) fn matches_press(&self, press: crate::context::Press) -> bool {
        use crate::context::Focus;
        self.pid != 0
            && self.window_id != 0
            && self.focus_handle != 0
            && self.pid == press.pid
            && self.window_id == press.window_id
            && self.thread == press.thread
            && matches!(press.focus, Focus::Control(h) | Focus::Caret(h) if h == self.focus_handle)
    }
}

pub(crate) fn terminal(app: &str) -> bool {
    [
        "WindowsTerminal.exe",
        "WindowsTerminalPreview.exe",
        "OpenConsole.exe",
        "conhost.exe",
        "terminal",
        "iterm",
        "iterm2",
        "ghostty",
        "kitty",
        "alacritty",
        "wezterm",
        "warp",
    ]
    .iter()
    .any(|host| app.eq_ignore_ascii_case(host))
}

impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Field")
            .field("pid", &self.pid)
            .field("window_id", &self.window_id)
            .finish_non_exhaustive()
    }
}

pub fn focused() -> Result<Option<Field>> {
    focused_with(&Settings::load())
}

#[cfg(not(any(windows, target_os = "macos")))]
mod unsupported {
    use super::*;
    use crate::error::Error;

    fn platform_only() -> Error {
        Error::new("Native control and focused-field dictation are not available on this platform")
    }

    pub fn verify_window(_: u32, _: u64) -> Result<()> {
        Err(platform_only())
    }

    pub fn window_for(_: u32) -> Result<u64> {
        Err(platform_only())
    }

    pub async fn execute(_: &serde_json::Value) -> Result<String> {
        Err(platform_only())
    }

    pub fn focused_with(_: &Settings) -> Result<Option<Field>> {
        Err(platform_only())
    }

    pub fn insert(_: &Field, _: &str, _: &tokio_util::sync::CancellationToken) -> Result<()> {
        Err(platform_only())
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
pub use unsupported::*;
