//! Local command execution. Media, layouts and settings never go to a planner.
pub(crate) mod launch;
mod media;
#[cfg(target_os = "macos")]
pub use media::media_access;

/// A desktop result can only resume the named, running player. Use the
/// non-prompting, state-verified path; never fall back to global play.
#[cfg(target_os = "macos")]
pub fn resume_playback(player: &str) -> Result<String> {
    let settings = Settings::load();
    verified_media(Media::Play, Some(player), &settings, || Ok(()))
}
#[cfg(target_os = "macos")]
pub(crate) use media::{now_playing, speakers, verified as verified_media, Duck, Speakers};
#[cfg(windows)]
pub(crate) use media::{machine_media, media_observe, volume_percent};
pub(crate) mod report;

use crate::brain::{Layout, Media, Report};
use crate::error::{Error, Result};
use crate::overlay::{Overlay, SettingsPage};
use crate::platform::workspace::{self, Display};
use crate::storage::Settings;
use serde::Deserialize;
use serde_json::Value;

pub(crate) enum Local {
    Arrange(Layout, Option<Display>),
    Media(Media),
    Settings(SettingsPage),
    Report(Report),
}

pub(crate) fn local_only(name: &str) -> bool {
    matches!(
        name,
        "arrange_window" | "media_control" | "haste_settings" | "desktop_report"
    )
}

impl Local {
    pub(crate) fn bind(name: &str, args: &Value, display: Option<Display>) -> Result<Self> {
        match name {
            "arrange_window" => {
                Layout::deserialize(&args["layout"]).map(|layout| Self::Arrange(layout, display))
            }
            "media_control" => Media::deserialize(&args["op"]).map(Self::Media),
            "haste_settings" => SettingsPage::deserialize(&args["page"]).map(Self::Settings),
            "desktop_report" => Report::deserialize(&args["about"]).map(Self::Report),
            _ => return Err(Error::new("Unknown local command.")),
        }
        .map_err(|_| Error::new("Invalid local command."))
    }

    pub(crate) async fn execute(self, args: Value, overlay: &dyn Overlay) -> Result<String> {
        match self {
            Self::Settings(page) => {
                overlay.open_settings(page)?;
                Ok(format!("Requested Haste Settings: {page:?}."))
            }
            Self::Arrange(layout, destination) => {
                let pid = args["pid"]
                    .as_u64()
                    .and_then(|pid| u32::try_from(pid).ok())
                    .filter(|p| *p != 0);
                let window = args["window_id"].as_u64().filter(|id| *id != 0);
                let (Some(pid), Some(window)) = (pid, window) else {
                    return Err(Error::new("invalid: Select a window to arrange."));
                };
                let appkit = (cfg!(target_os = "macos") && pid == std::process::id())
                    .then(std::time::Instant::now);
                let result = tokio::task::spawn_blocking(move || {
                    workspace::arrange(pid, window, layout, destination)
                })
                .await
                .map_err(|_| {
                    Error::new("unverified: Check the window's position before retrying.")
                })?;
                if let Some(start) = appkit {
                    crate::control::attempt(
                        "appkit",
                        1,
                        u32::from(result.is_ok()),
                        start.elapsed().as_millis() as u64,
                        result
                            .as_ref()
                            .err()
                            .map_or("ok", |e| crate::control::code(&e.message)),
                    );
                }
                result
            }
            Self::Report(about) => {
                tokio::task::spawn_blocking(move || report::read(about, &Settings::load()))
                    .await
                    .map_err(|_| Error::new("Could not check the desktop."))?
            }
            Self::Media(command) => tokio::task::spawn_blocking(move || {
                media::execute(command, args["player"].as_str(), &Settings::load())
            })
            .await
            .map_err(|_| Error::new("Could not verify the media command."))?,
        }
    }
}
