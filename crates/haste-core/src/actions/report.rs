//! Answers about the desktop, read directly from the OS. Excluded apps are left out.
use crate::brain::Report;
use crate::error::{Error, Result};
use crate::platform::workspace;
use crate::storage::Settings;

mod system;

pub(crate) fn read(about: Report, settings: &Settings) -> Result<String> {
    match about {
        Report::Apps => {
            let mut names = apps(settings)?;
            names.sort_unstable_by_key(|name| name.to_lowercase());
            names.dedup();
            Ok(match names.len() {
                0 => "No apps to show.".into(),
                1 => format!("1 app running: {}.", names[0]),
                count => format!("{count} apps running: {}.", names.join(", ")),
            })
        }
        Report::Displays => {
            let displays = workspace::displays();
            let sizes: Vec<_> = displays
                .iter()
                .enumerate()
                .map(|(i, display)| {
                    let main = if display.primary { ", main" } else { "" };
                    format!(
                        "display {} ({} × {}{main})",
                        i + 1,
                        display.width,
                        display.height
                    )
                })
                .collect();
            match sizes.len() {
                0 => Err(Error::new("Could not read the displays.")),
                1 => Ok(format!("1 display connected: {}.", sizes[0])),
                count => Ok(format!("{count} displays connected: {}.", sizes.join(", "))),
            }
        }
        Report::Playing => playing(settings),
        Report::Uptime => system::uptime(),
        Report::Cpu => system::cpu(),
        Report::Memory => system::memory(),
        Report::Storage => system::storage(),
        Report::Network => system::network(),
        Report::Battery => crate::brain::battery_level()
            .map(|percent| format!("Battery: {percent}%."))
            .ok_or_else(|| Error::new("No battery level is available on this computer.")),
    }
}

#[cfg(target_os = "macos")]
fn apps(_: &Settings) -> Result<Vec<String>> {
    crate::daemon::inventory::app_names().map_err(Error::new)
}

#[cfg(not(target_os = "macos"))]
fn apps(settings: &Settings) -> Result<Vec<String>> {
    Ok(workspace::windows()
        .into_iter()
        .map(|window| window.process_name)
        .filter(|name| crate::safety::check_app(name, &settings.excluded_apps).is_ok())
        .map(|name| name.strip_suffix(".exe").unwrap_or(&name).to_owned())
        .collect())
}

#[cfg(target_os = "macos")]
fn playing(settings: &Settings) -> Result<String> {
    let tracks = super::media::playing(settings);
    Ok(if tracks.is_empty() {
        "No track found in Spotify or Apple Music. If one is playing, check Settings → Devices → Media."
            .into()
    } else {
        tracks.join("\n")
    })
}

#[cfg(windows)]
fn playing(settings: &Settings) -> Result<String> {
    Ok(match super::media::media_observe(settings) {
        Some(track) if !track.artist.is_empty() => format!(
            "{} — {} by {} ({})",
            track.player,
            track.title,
            track.artist,
            if track.playing { "playing" } else { "paused" }
        ),
        Some(track) => format!(
            "{} — {} ({})",
            track.player,
            track.title,
            if track.playing { "playing" } else { "paused" }
        ),
        None => "No track found in a supported music player.".into(),
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn playing(_: &Settings) -> Result<String> {
    Err(Error::new("Track details require macOS or Windows."))
}
