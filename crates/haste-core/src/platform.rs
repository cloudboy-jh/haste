//! Native device, window and accessibility operations. Speech never reaches these adapters.
#[cfg(target_os = "macos")]
pub mod macos;
pub mod native;
pub mod system;
pub mod workspace;
