//! Blocking Mac observations and explicit controls. Call on a desktop worker.

use crate::brain::Media;
use crate::daemon::inventory::{self, App, ProcessId};
use crate::error::{self, Error};
use crate::platform::{macos, workspace};
use crate::safety::{Decision, DefaultGate, SafetyGate};
use crate::storage::Settings;
use crate::{actions, control, remote};
use futures_util::FutureExt;
use serde_json::{json, Value};
use std::collections::HashMap;

// A remote process name can only select a known local logo, never a path.
pub fn known_app_icon(name: &str, excluded: &[String]) -> Option<Vec<u8>> {
    let bundle = match name {
        "Compi" | "compi" => "com.compi.app",
        "Brave" | "brave" => "com.brave.Browser",
        "Notes" => "com.apple.Notes",
        "Obsidian" => "md.obsidian",
        "Xcode" => "com.apple.dt.Xcode",
        "Spotify" => "com.spotify.client",
        "Terminal" => "com.apple.Terminal",
        "VS Code" | "Code" => "com.microsoft.VSCode",
        _ => return None,
    };
    if !inventory::allowed_app(name, Some(bundle), excluded) {
        return None;
    }
    remote::bundle_icon(bundle)
}

pub fn icons(apps: &[App]) -> HashMap<u32, Vec<u8>> {
    if apps.is_empty() {
        return HashMap::new();
    }
    let (Ok(settings), Ok(boot)) = (inventory::settings(), inventory::boot()) else {
        return HashMap::new();
    };
    let excluded = &settings.excluded_apps;
    let mut icons = HashMap::with_capacity(apps.len());
    for app in apps {
        let ProcessId {
            pid, started_us, ..
        } = app.process;
        if app.process.boot != boot || inventory::process_start_us(pid) != Some(started_us) {
            continue;
        }
        if let Some(png) = remote::app_icon(pid, &app.name, excluded, <[u8]>::to_vec) {
            if inventory::process_start_us(pid) == Some(started_us) {
                icons.insert(pid, png);
            }
        }
    }
    if inventory::revalidate(excluded).is_err() {
        return HashMap::new();
    }
    icons
}

pub fn displays() -> Vec<String> {
    if !workspace::interactive() {
        return Vec::new();
    }
    let labels = workspace::named_displays()
        .enumerate()
        .map(|(index, (screen, name))| {
            // A screen can disconnect between Quartz and AppKit. Keep its slot
            // so that a missing label never shifts another window's display.
            let name = name
                .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
                .unwrap_or_else(|| format!("Display {}", index + 1));
            format!("{name} · {} × {}", screen.width, screen.height)
        })
        .collect();
    if workspace::interactive() {
        labels
    } else {
        Vec::new()
    }
}

fn authorize(tool: &str, args: &Value, settings: &Settings) -> error::Result<()> {
    match DefaultGate::from_settings(settings).decide(tool, args) {
        Decision::Allow => Ok(()),
        Decision::Ask(_) => Err(Error::new(
            "This action requires approval. Use a voice command instead.",
        )),
        Decision::Deny(reason) => Err(Error::new(reason)),
    }
}

// Share the desktop's per-target reservation. Never queue a click and resolve
// its target later, or retry a write whose outcome couldn't be verified.
fn control(
    tool: &str,
    args: Value,
    run: impl FnOnce(&Settings, &mut dyn FnMut() -> error::Result<()>) -> error::Result<String>,
) -> Result<String, String> {
    let settings = inventory::settings()?;
    authorize(tool, &args, &settings).map_err(|e| e.message)?;
    let _reservation = control::acquire(tool, &args)
        .now_or_never()
        .flatten()
        .ok_or("The Mac is already working on this target.")?;
    let result = run(&settings, &mut || {
        let live = inventory::settings().map_err(Error::new)?;
        if live.excluded_apps != settings.excluded_apps {
            return Err(Error::new(
                "Mac app exclusions changed. Refresh to try again.",
            ));
        }
        authorize(tool, &args, &live)
    });
    inventory::revalidate(&settings.excluded_apps)?;
    result.map_err(|e| e.message)
}

pub fn minimize(process: ProcessId, window: u64) -> Result<String, String> {
    let pid = process.pid;
    let args = json!({"op":"minimize", "pid":pid, "window_id":window});
    control("window_control", args, |settings, before_write| {
        let stale =
            || Error::new("The selected window is no longer available. Refresh and try again.");
        if process.boot != inventory::boot().map_err(Error::new)? {
            return Err(stale());
        }
        let check = || {
            let permitted = inventory::running_apps(&settings.excluded_apps)
                .map_err(Error::new)?
                .iter()
                .any(|app| app.pid == pid && app.allowed);
            if !permitted
                || inventory::process_start_us(pid) != Some(process.started_us)
                || macos::visible_window(pid, window, false).is_none()
            {
                return Err(stale());
            }
            Ok(())
        };
        check()?;
        // The native driver pins a unique AX element, checks it again before
        // the write and observes AXMinimized. No activation or key events.
        workspace::control_window(pid, window, workspace::WindowCommand::Minimize, &mut || {
            check()?;
            before_write()
        })
    })
}

#[derive(Clone, Debug)]
pub struct Playback {
    pub player: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub volume: Option<u8>,
}

pub fn playback() -> Option<Playback> {
    let settings = inventory::settings().ok()?;
    let mut selected = None;
    for player in ["Spotify", "Apple Music"] {
        let Some(track) = actions::now_playing(player, &settings, None) else {
            continue;
        };
        if track.playing {
            selected = Some(track);
            break;
        }
        selected.get_or_insert(track);
    }
    let track = selected?;
    let volume = if inventory::allowed_name("system audio", &settings.excluded_apps) {
        actions::speakers().volume
    } else {
        None
    };
    inventory::revalidate(&settings.excluded_apps).ok()?;
    Some(Playback {
        player: track.player.into(),
        title: track.title,
        artist: track.artist,
        playing: track.playing,
        volume,
    })
}

fn media_request<'a>(player: &'a str, action: &str) -> Result<(Media, Option<&'a str>), String> {
    if player.trim().is_empty() {
        return Err("Select an open player first.".into());
    }
    let command = match action {
        "previous" => Media::Previous,
        "play" => Media::Play,
        "pause" => Media::Pause,
        "next" => Media::Next,
        "volume up" => return Ok((Media::Louder, None)),
        "volume down" => return Ok((Media::Quieter, None)),
        _ => return Err("Unsupported playback action.".into()),
    };
    Ok((command, Some(player)))
}

pub fn media(player: &str, action: &str) -> Result<String, String> {
    let (command, target) = media_request(player, action)?;
    let args = json!({"op":command, "player":target});
    control("media_control", args, |settings, before_write| {
        // Only explicit output-volume actions address Core Audio. A stale
        // player card must not leave an independent system-volume control.
        if target.is_none() && actions::now_playing(player, settings, None).is_none() {
            return Err(Error::new(
                "Playback is no longer available. Refresh and try again.",
            ));
        }
        actions::verified_media(command, target, settings, before_write)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::ApprovalPolicy;

    #[test]
    fn missing_player_or_unknown_action_cannot_become_a_global_command() {
        for action in [
            "play",
            "pause",
            "previous",
            "next",
            "volume up",
            "volume down",
        ] {
            assert!(media_request(" ", action).is_err());
        }
        assert!(media_request("Spotify", "toggle").is_err());
        assert!(media_request("Spotify", "volume").is_err());
        for action in ["play", "pause", "previous", "next"] {
            assert_eq!(
                media_request("Apple Music", action).unwrap().1,
                Some("Apple Music")
            );
        }
    }

    #[test]
    fn volume_obeys_system_audio_exclusion_and_strict_approval() {
        let (command, target) = media_request("Spotify", "volume up").unwrap();
        let args = json!({"op": command, "player": target});
        let mut settings = Settings {
            approval_policy: ApprovalPolicy::Balanced,
            excluded_apps: Vec::new(),
            ..Settings::default()
        };
        assert!(authorize("media_control", &args, &settings).is_ok());
        settings.excluded_apps.push("system audio".into());
        assert!(authorize("media_control", &args, &settings).is_err());
        settings.excluded_apps.clear();
        settings.approval_policy = ApprovalPolicy::Strict;
        assert!(authorize("media_control", &args, &settings).is_err());
    }
}
