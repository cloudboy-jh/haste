//! Local commands are interpreted before looking up an app, PID or screen.
use super::desktop::{launch_target, monitor_suffix, window_label};
use crate::overlay::SettingsPage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Layout {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Maximize,
    Center,
    Restore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Media {
    Play,
    Pause,
    Next,
    Previous,
    Mute,
    Unmute,
    Volume(u8),
    Louder,
    Quieter,
}

/// Read-only facts Haste can state without a planner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Report {
    Apps,
    Displays,
    Playing,
}

#[derive(Debug)]
pub(crate) enum Command {
    Arrange {
        layout: Layout,
        application: Option<String>,
        monitor: Option<String>,
    },
    Playback(Media, Option<String>),
    Settings(SettingsPage),
    Report(Report),
}

impl Command {
    pub(crate) fn description(&self) -> String {
        match self {
            Self::Arrange {
                layout,
                application,
                monitor,
            } => {
                let target = application.as_deref().unwrap_or("current window");
                let mut description = format!("Arrange {target}: {layout:?}");
                if let Some(monitor) = monitor {
                    description.push_str(" on ");
                    description.push_str(monitor);
                }
                description
            }
            Self::Playback(Media::Volume(percent), _) => format!("Speaker volume: {percent}%"),
            Self::Playback(action, Some(player)) => format!("{action:?}: {player}"),
            Self::Playback(action, None) => format!("Audio: {action:?}"),
            Self::Settings(page) => format!("Haste Settings: {page:?}"),
            Self::Report(report) => format!("Check: {report:?}"),
        }
    }

    pub(super) fn call(&self) -> (&'static str, Value) {
        match self {
            Self::Arrange {
                layout,
                application,
                monitor,
            } => (
                "arrange_window",
                json!({"layout":layout, "application":application, "monitor":monitor}),
            ),
            Self::Playback(action, player) => {
                ("media_control", json!({"op":action, "player":player}))
            }
            Self::Settings(page) => ("haste_settings", json!({"page":page})),
            Self::Report(report) => ("desktop_report", json!({"about":report})),
        }
    }
}

pub(super) fn settings_page(name: &str) -> Option<SettingsPage> {
    let name = name
        .strip_prefix("haste's ")
        .or_else(|| name.strip_prefix("haste’s "))
        .or_else(|| name.strip_prefix("haste "))
        .or_else(|| name.strip_prefix("your "))
        .or_else(|| name.strip_suffix(" in haste"))?;
    match name {
        "preferences" | "settings" => Some(SettingsPage::General),
        "history" | "task history" => Some(SettingsPage::History),
        "microphone" | "mic" | "mic settings" | "microphone settings" => {
            Some(SettingsPage::Microphone)
        }
        _ => None,
    }
}

/// Match the whole request. "List apps and mute speakers" is not a report.
pub(crate) fn report(text: &str) -> Option<Report> {
    let text = text.replace(['\'', '’'], "");
    if let Some(mut rest) = ["list ", "show me ", "show "]
        .iter()
        .find_map(|verb| text.strip_prefix(verb))
    {
        while let Some(noun) = ["all ", "my ", "the ", "running ", "open "]
            .iter()
            .find_map(|filler| rest.strip_prefix(filler))
        {
            rest = noun;
        }
        return match rest {
            "apps" | "applications" => Some(Report::Apps),
            "displays" | "monitors" => Some(Report::Displays),
            _ => None,
        };
    }
    match text.as_str() {
        "whats running"
        | "what is running"
        | "what apps are running"
        | "which apps are running"
        | "what applications are running"
        | "what apps are open"
        | "which apps are open" => Some(Report::Apps),
        "how many displays"
        | "how many displays are connected"
        | "how many monitors"
        | "how many monitors are connected" => Some(Report::Displays),
        "whats playing"
        | "what is playing"
        | "now playing"
        | "what song is playing"
        | "what song is this"
            if cfg!(target_os = "macos") =>
        {
            Some(Report::Playing)
        }
        _ => None,
    }
}

pub(super) fn parse(text: &str) -> Option<Command> {
    if let Some(report) = report(text) {
        return Some(Command::Report(report));
    }
    if let Some(name) = launch_target(text) {
        return settings_page(name).map(Command::Settings);
    }
    playback(text).or_else(|| arrange(text))
}

fn playback(text: &str) -> Option<Command> {
    use Media::*;
    // People also name the player first: "Spotify pause".
    if let Some((player, verb)) = text.rsplit_once(' ') {
        if matches!(player, "spotify" | "apple music" | "itunes")
            && matches!(
                verb,
                "play" | "resume" | "pause" | "next" | "skip" | "previous"
            )
        {
            return playback(&format!("{verb} {player}"));
        }
    }
    let action = match text {
        "mute" | "mute sound" | "mute audio" | "mute volume" | "mute speakers" => Mute,
        "unmute" | "unmute sound" | "unmute audio" | "unmute volume" | "unmute speakers" => Unmute,
        "volume up" | "turn it up" | "turn up the volume" | "turn the volume up"
        | "raise volume" | "louder" => Louder,
        "volume down"
        | "turn it down"
        | "turn down the volume"
        | "turn the volume down"
        | "lower volume"
        | "quieter" => Quieter,
        _ => {
            if let Some(amount) = [
                "set volume to ",
                "set the volume to ",
                "volume to ",
                "volume ",
            ]
            .iter()
            .find_map(|prefix| text.strip_prefix(prefix))
            {
                let raw = amount
                    .strip_suffix(" percent")
                    .or_else(|| amount.strip_suffix('%'))
                    .unwrap_or(amount)
                    .trim();
                let percent = raw.parse::<u8>().ok().filter(|n| *n <= 100)?;
                Volume(percent)
            } else {
                let (verb, rest) = text.split_once(' ').unwrap_or((text, ""));
                let action = match verb {
                    "play" | "resume" => Play,
                    "pause" => Pause,
                    "next" | "skip" => Next,
                    "previous" => Previous,
                    _ => return None,
                };
                let rest = rest.strip_prefix("the ").unwrap_or(rest);
                let rest = [
                    "music on ",
                    "playback on ",
                    "track on ",
                    "track in ",
                    "song on ",
                    "on ",
                    "in ",
                ]
                .iter()
                .find_map(|prefix| rest.strip_prefix(prefix))
                .unwrap_or(rest);
                let player = match rest {
                    "" | "playback" | "music" | "media" => None,
                    "song" | "track" if matches!(action, Next | Previous) => None,
                    "spotify" | "spot ify" | "spotify music" => Some("spotify".to_owned()),
                    "apple music" | "itunes" | "vlc" | "media player" | "windows media player" => {
                        Some(rest.to_owned())
                    }
                    _ => return None,
                };
                return Some(Command::Playback(action, player));
            }
        }
    };
    Some(Command::Playback(action, None))
}

fn arrange(text: &str) -> Option<Command> {
    use Layout::*;
    // A bare side means tiling. "To the left monitor" still moves between screens.
    let (body, monitor) = if text.ends_with(|c: char| c.is_ascii_digit())
        || [" monitor", " display", " screen"]
            .iter()
            .any(|s| text.ends_with(s))
        || text.contains(" on display ")
        || text.contains(" on monitor ")
        || text.contains(" on screen ")
    {
        monitor_suffix(text)
    } else {
        (text, None)
    };
    let (verb, rest) = body.split_once(' ').unwrap_or((body, ""));
    // Fill the work area without activating the app or switching macOS Spaces.
    let (layout, target) = match verb {
        "maximize" | "maximise" | "fullscreen" | "full-screen" => (Maximize, rest),
        "full" if rest == "screen" => (Maximize, ""),
        "full" => (Maximize, rest.strip_prefix("screen ")?),
        "go" if matches!(rest, "full screen" | "full-screen" | "fullscreen") => (Maximize, ""),
        "restore" => (Restore, rest),
        "center" | "centre" => (Center, rest),
        "move" | "put" | "make" | "snap" | "tile" | "split" | "dock" | "place" => {
            let position = rest.strip_suffix(" of the screen").unwrap_or(rest);
            let position = [" half", " quarter", " corner", " side"]
                .iter()
                .find_map(|suffix| position.strip_suffix(suffix))
                .unwrap_or(position);
            let (layout, target) = [
                ("full screen", Maximize),
                ("full-screen", Maximize),
                ("fullscreen", Maximize),
                ("top left", TopLeft),
                ("top right", TopRight),
                ("bottom left", BottomLeft),
                ("bottom right", BottomRight),
                ("left", Left),
                ("right", Right),
                ("top", Top),
                ("bottom", Bottom),
                ("center", Center),
                ("centre", Center),
            ]
            .into_iter()
            .find_map(|(suffix, layout)| {
                let prefix = position.strip_suffix(suffix)?;
                (prefix.is_empty() || prefix.ends_with(' ')).then_some((layout, prefix.trim_end()))
            })?;
            if layout == Maximize {
                if position != rest || verb == "split" {
                    return None;
                }
            } else if verb == "make" {
                return None;
            }
            let target = [
                "to the", "on the", "in the", "to", "on", "in", "split", "the",
            ]
            .iter()
            .find_map(|suffix| {
                let name = target.strip_suffix(suffix)?;
                (name.is_empty() || name.ends_with(' ')).then_some(name.trim_end())
            })
            .unwrap_or(target);
            (layout, target)
        }
        _ => return None,
    };
    let application = window_label(target)?.map(str::to_owned);
    Some(Command::Arrange {
        layout,
        application,
        monitor: monitor.map(str::to_owned),
    })
}

pub(super) fn clarification(text: &str) -> Option<&'static str> {
    let verb = text.split_whitespace().next()?;
    match verb {
        "tile" | "snap" | "split" | "maximize" | "maximise" | "center" | "centre" | "move" =>
            Some("Which window and position? Try ‘split Compi left’ or ‘move Compi to display two’. Nothing moved."),
        "volume" | "mute" | "unmute" => Some("Specify speaker volume from 0 to 100, mute or unmute. Microphones are never changed."),
        "set" if text.starts_with("set volume") || text.starts_with("set the volume") => Some("What speaker volume from 0 to 100?"),
        "pause" | "play" | "resume" if text.contains(" or ") => Some("Which player should I control? Name one player."),
        _ => None,
    }
}
