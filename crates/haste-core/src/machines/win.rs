//! Windows observations and the controls this PC can actually perform.

use crate::actions::{machine_media, media_observe, volume_percent};
use crate::brain::Media;
use crate::daemon::inventory::{self, ProcessId};
use crate::error::Error;
use crate::platform::workspace;
use crate::safety::{Decision, DefaultGate, SafetyGate};
use crate::storage::Settings;
use futures_util::FutureExt;
use serde_json::{json, Value};

pub struct Playback {
    pub player: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub volume: Option<u8>,
}

pub fn displays() -> Vec<String> {
    if !workspace::interactive() {
        return Vec::new();
    }
    workspace::displays()
        .into_iter()
        .enumerate()
        .map(|(index, screen)| {
            format!(
                "Display {} · {} × {} at {:.0}%",
                index + 1,
                screen.width,
                screen.height,
                screen.scale * 100.0
            )
        })
        .collect()
}

pub fn playback() -> Option<Playback> {
    let settings = inventory::settings().ok()?;
    let track = media_observe(&settings)?;
    let volume = inventory::allowed_name("system audio", &settings.excluded_apps)
        .then(volume_percent)
        .flatten();
    inventory::revalidate(&settings.excluded_apps).ok()?;
    Some(Playback {
        player: track.player.into(),
        title: track.title,
        artist: track.artist,
        playing: track.playing,
        volume,
    })
}

fn authorize(tool: &str, args: &Value, settings: &Settings) -> Result<(), String> {
    match DefaultGate::from_settings(settings).decide(tool, args) {
        Decision::Allow => Ok(()),
        Decision::Ask(_) => {
            Err("This action requires approval. Use a voice command instead.".into())
        }
        Decision::Deny(reason) => Err(reason),
    }
}

pub fn minimize(process: ProcessId, window: u64) -> Result<String, String> {
    let settings = inventory::settings()?;
    let args = json!({"op":"minimize", "pid":process.pid, "window_id":window});
    authorize("window_control", &args, &settings)?;
    let _reservation = crate::control::acquire("window_control", &args)
        .now_or_never()
        .flatten()
        .ok_or("This PC is already working on this target.")?;
    let stale = "The selected window is no longer available. Refresh and try again.";
    if process.boot != inventory::boot().map_err(|_| stale.to_owned())? {
        return Err(stale.into());
    }
    let live = workspace::windows()
        .into_iter()
        .find(|item| item.pid == process.pid && item.window_id == window);
    if live.is_none() || inventory::process_start_us(process.pid) != Some(process.started_us) {
        return Err(stale.into());
    }
    let summary = workspace::control_window(
        process.pid,
        window,
        workspace::WindowCommand::Minimize,
        &mut || {
            inventory::revalidate(&settings.excluded_apps).map_err(Error::new)?;
            authorize(
                "window_control",
                &args,
                &inventory::settings().map_err(Error::new)?,
            )
            .map_err(Error::new)?;
            Ok(())
        },
    )
    .map_err(|e| e.message)?;
    inventory::revalidate(&settings.excluded_apps)?;
    Ok(summary)
}

pub fn media(player: &str, action: &str) -> Result<String, String> {
    let settings = inventory::settings()?;
    let (command, target) = match action {
        "previous" => (Media::Previous, Some(player)),
        "play" => (Media::Play, Some(player)),
        "pause" => (Media::Pause, Some(player)),
        "next" => (Media::Next, Some(player)),
        "volume up" => (Media::Louder, None),
        "volume down" => (Media::Quieter, None),
        _ => return Err("Unsupported playback action.".into()),
    };
    if target.is_none() && !inventory::allowed_name("system audio", &settings.excluded_apps) {
        return Err("System audio is excluded.".into());
    }
    let args = json!({"op":command, "player":target});
    authorize("media_control", &args, &settings)?;
    let result = machine_media(command, target, &settings).map_err(|e| e.message);
    inventory::revalidate(&settings.excluded_apps)?;
    result
}
