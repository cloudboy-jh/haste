//! Desktop-only, on-demand inspection. No change to the phone or daemon wire format.
pub mod files;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(windows)]
pub mod win;
pub mod ssh;
pub(crate) mod system;
pub mod terminal;

use crate::daemon::inventory;
pub use system::{identity, local_system};
#[cfg(target_os = "macos")]
pub use mac::Playback;
#[cfg(windows)]
pub use win::Playback;

#[derive(Default, Clone, Debug)]
pub struct System {
    pub cpu: Option<u8>,
    pub memory: Option<u8>,
    pub disk: Option<u8>,
    pub processes: Vec<String>,
    pub services: Vec<String>,
    pub network: Vec<String>,
}

/// Never use a stale or silently defaulted policy for a background read.
pub fn permitted<T>(
    read: impl FnOnce(&crate::storage::Settings) -> Result<T, String>,
) -> Result<T, String> {
    let before = inventory::settings()?;
    let value = read(&before)?;
    let after = inventory::settings()?;
    if before.excluded_apps != after.excluded_apps
        || before.project_roots != after.project_roots
        || before.machine_hosts != after.machine_hosts
    {
        return Err("Access changed. Refresh to try again.".into());
    }
    Ok(value)
}
