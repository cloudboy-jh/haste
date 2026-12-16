//! Cross-platform clipboard export for dev artifacts (no paste simulation).

use crate::error::{Error, Result};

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
