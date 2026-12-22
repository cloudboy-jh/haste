//! Clipboard export and a temporary, local-only macOS dictation pasteboard.

use crate::error::{Error, Result};

#[cfg(target_os = "macos")]
mod pasteboard;
#[cfg(target_os = "macos")]
pub use pasteboard::{pasteboard_allowed, request_pasteboard_access};
#[cfg(target_os = "macos")]
pub(crate) use pasteboard::{with_pasteboard, PERMISSION, UNREAD};

/// Copy plain/Markdown text to the OS clipboard. Never synthesizes Ctrl+V.
pub fn copy_text(text: &str) -> Result<()> {
    let mut cb = arboard::Clipboard::new().map_err(|e| {
        Error::with_fix(
            format!("could not open the clipboard: {e}"),
            "retry when the desktop session is unlocked",
        )
    })?;
    cb.set_text(text.to_string())
        .map_err(|e| Error::new(format!("could not write to the clipboard: {e}")))
}
