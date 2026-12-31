#[cfg(target_os = "macos")]
#[path = "system_mac.rs"]
mod native;
#[cfg(windows)]
#[path = "system_win.rs"]
mod native;

pub use native::identity;
pub use native::local_system;
#[cfg(target_os = "macos")]
pub(crate) use native::{cpu, disk, memory};
