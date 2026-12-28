use std::fmt;

/// Haste's error shape, mirroring splice: a message plus an optional fix.
/// The CLI prints these as `error:` / `fix:` lines and exits 1.
#[derive(Debug, Clone)]
pub struct Error {
    pub message: String,
    pub fix: Option<String>,
}

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            fix: None,
        }
    }

    pub fn with_fix(message: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            fix: Some(fix.into()),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T, E = Error> = std::result::Result<T, E>;

// One initial attempt plus at most two retries across a voice request.
// Only consume this budget for confirmed contention before any side effect.
pub(crate) fn retry_delay(retries: &mut u8) -> Option<std::time::Duration> {
    let ms = *[40, 100].get(usize::from(*retries))?;
    *retries += 1;
    Some(std::time::Duration::from_millis(ms))
}
