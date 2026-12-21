//! Local command execution. Media, layouts and settings are voice-only.
pub(crate) mod launch;
mod media;

use crate::brain::{Layout, Media};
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
}

pub(crate) fn local_only(name: &str) -> bool {
    matches!(name, "arrange_window" | "media_control" | "haste_settings")
}

impl Local {
    pub(crate) fn bind(name: &str, args: &Value, display: Option<Display>) -> Result<Self> {
        match name {
            "arrange_window" => {
                Layout::deserialize(&args["layout"]).map(|layout| Self::Arrange(layout, display))
            }
            "media_control" => Media::deserialize(&args["op"]).map(Self::Media),
            "haste_settings" => SettingsPage::deserialize(&args["page"]).map(Self::Settings),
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
                    return Err(Error::new("Select a window to arrange."));
                };
                tokio::task::spawn_blocking(move || {
                    workspace::arrange(pid, window, layout, destination)
                })
                .await
                .map_err(|_| Error::new("Could not verify window placement."))?
            }
            Self::Media(command) => tokio::task::spawn_blocking(move || {
                media::execute(command, args["player"].as_str(), &Settings::load())
            })
            .await
            .map_err(|_| Error::new("Could not verify the media command."))?,
        }
    }
}
