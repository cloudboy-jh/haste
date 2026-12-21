//! Verify the target executable on disk before launching, without blocking
//! ordinary installed apps from opening.
use super::{discover, App, Error, Result};
use std::fs::{self, File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

pub(super) fn verify(exe: &str, app: &App) -> Result<File> {
    let path = &app.path;
    let label = &app.display;
    if !app.installed {
        return Err(Error::new(format!(
            "{label} is no longer running and has no verified installation."
        )));
    }
    let invalid = || {
        Error::new(format!(
            "I couldn't verify {label}'s installation on disk. Nothing was launched."
        ))
    };
    if !discover::fixed_drive(path)
        || !path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(exe))
    {
        return Err(invalid());
    }
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|_| invalid())?;
    // Reject junctions, redirected files and alternate names. The discovery
    // cache may predate an update or installation change.
    let actual = fs::canonicalize(path).map_err(|_| invalid())?;
    if !actual
        .to_str()
        .and_then(|p| p.strip_prefix(r"\\?\"))
        .is_some_and(|p| path.as_os_str().eq_ignore_ascii_case(p))
    {
        return Err(invalid());
    }
    Ok(file)
}
