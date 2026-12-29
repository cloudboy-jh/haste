//! Local commands are interpreted before looking up an app, PID or screen.
use super::desktop::{launch_target, monitor_suffix, window_label};
use crate::overlay::SettingsPage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

mod inspection;
pub(crate) use inspection::measurement;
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
    Uptime,
    Cpu,
    Memory,
    Storage,
    Battery,
    Network,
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
            Self::Playback(Media::Volume(percent), target) => {
                format!(
                    "{} volume: {percent}%",
                    target.as_deref().unwrap_or("Speaker")
                )
            }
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

fn observation(text: &str) -> &str {
    let text = text
        .strip_suffix(" right now")
        .or_else(|| text.strip_suffix(" now"))
        .unwrap_or(text);
    let text = inspection::on_device(text);
    text.strip_suffix(" right now").unwrap_or(text)
}

/// A session read, not an app target. Keep launch verbs and explicit app
/// labels ("show the Tasks app") out of this grammar.
pub(crate) fn task_status(text: &str) -> bool {
    let text = observation(text);
    let text = text.strip_suffix(" in haste").unwrap_or(text);
    if let Some(subject) = ["show me ", "show ", "list ", "check ", "tell me "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
    {
        let subject = subject
            .strip_prefix("all of ")
            .or_else(|| subject.strip_prefix("all "))
            .unwrap_or(subject);
        let subject = subject
            .strip_prefix("my ")
            .or_else(|| subject.strip_prefix("the "))
            .unwrap_or(subject);
        return matches!(
            subject,
            "tasks"
                | "active tasks"
                | "running tasks"
                | "current tasks"
                | "open tasks"
                | "haste tasks"
                | "task list"
                | "task status"
                | "status of my tasks"
        );
    }
    matches!(
        text,
        "my tasks"
            | "active tasks"
            | "running tasks"
            | "task status"
            | "my task status"
            | "what are my tasks"
            | "what are my active tasks"
            | "what tasks do i have"
            | "what tasks do i have running"
            | "what tasks are running"
            | "which tasks are running"
            | "what tasks are active"
            | "how many tasks are running"
            | "are any tasks running"
            | "whats the status of my tasks"
            | "what is the status of my tasks"
    )
}

/// Match the whole request. "List apps and mute speakers" is not a report.
pub(crate) fn report(text: &str) -> Option<Report> {
    let normalized;
    let text = if text.contains(['\'', '’']) {
        normalized = text.replace(['\'', '’'], "");
        normalized.as_str()
    } else {
        text
    };
    let original = text;
    let text = observation(text);
    let verb = [
        "list ",
        "show me ",
        "show ",
        "tell me ",
        "let me know ",
        "check ",
        "showing me ",
        "get ",
        "give me ",
        "read ",
    ]
    .iter()
    .find_map(|prefix| text.strip_prefix(prefix));
    let text = verb.unwrap_or(text);
    if let Some(reading) = inspection::reading(text, original.len() != text.len()) {
        return Some(reading);
    }
    if verb.is_some() {
        let mut rest = text;
        while let Some(noun) = [
            "all ",
            "of ",
            "my ",
            "the ",
            "currently ",
            "running ",
            "open ",
        ]
        .iter()
        .find_map(|filler| rest.strip_prefix(filler))
        {
            rest = noun;
        }
        match rest {
            "apps" | "applications" => return Some(Report::Apps),
            "displays" | "monitors" | "screens" | "connected displays" | "connected monitors"
            | "connected screens" => return Some(Report::Displays),
            _ => {}
        }
    }
    if let Some(question) = text
        .strip_prefix("what ")
        .or_else(|| text.strip_prefix("which "))
    {
        if let Some(state) = question
            .strip_prefix("apps ")
            .or_else(|| question.strip_prefix("applications "))
        {
            if matches!(
                state,
                "are running"
                    | "are open"
                    | "are currently running"
                    | "are currently open"
                    | "do i have open"
                    | "do i have running"
            ) {
                return Some(Report::Apps);
            }
        }
    }
    match text {
        "whats running"
        | "what is running"
        | "whats currently running"
        | "what is currently running"
        | "whats open"
        | "what is open"
        | "running apps"
        | "how many apps are running"
        | "how many apps are open"
        | "how many applications are running" => Some(Report::Apps),
        "how many displays"
        | "how many displays are connected"
        | "how many displays are connected to my mac"
        | "how many displays do i have"
        | "how many monitors"
        | "how many monitors are connected"
        | "how many monitors are connected to my mac"
        | "how many monitors do i have"
        | "how many screens"
        | "how many screens are connected"
        | "what displays are connected"
        | "which displays are connected"
        | "what monitors are connected"
        | "which monitors are connected"
        | "how many screens do i have"
        | "connected displays" => Some(Report::Displays),
        "whats playing"
        | "what is playing"
        | "whats currently playing"
        | "what is currently playing"
        | "now playing"
        | "what song is playing"
        | "what song is this"
            if cfg!(any(windows, target_os = "macos")) =>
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

fn percent(amount: &str) -> Option<u8> {
    let raw = amount
        .strip_suffix(" percent")
        .or_else(|| amount.strip_suffix('%'))
        .unwrap_or(amount)
        .trim();
    if raw.bytes().all(|b| b.is_ascii_digit()) {
        return raw.parse::<u8>().ok().filter(|n| *n <= 100);
    }
    if raw == "zero" {
        return Some(0);
    }
    if raw == "one hundred" {
        return Some(100);
    }
    if let Some(number) = super::grammar::number(raw) {
        return Some(number);
    }
    let (tens, ones) = raw.split_once([' ', '-']).unwrap_or((raw, ""));
    let base = match tens {
        "twenty" => 20,
        "thirty" => 30,
        "forty" => 40,
        "fifty" => 50,
        "sixty" => 60,
        "seventy" => 70,
        "eighty" => 80,
        "ninety" => 90,
        _ => return None,
    };
    if ones.is_empty() {
        return Some(base);
    }
    Some(base + super::grammar::number(ones).filter(|n| *n < 10)?)
}

fn volume_target(target: &str) -> Option<Option<String>> {
    let target = target.strip_prefix("the ").unwrap_or(target);
    if matches!(
        target,
        "volume" | "speaker volume" | "system volume" | "output volume"
    ) {
        return Some(None);
    }
    let name = ["spotify", "apple music"].into_iter().find(|&player| {
        target
            .strip_prefix(player)
            .is_some_and(|rest| matches!(rest, "" | " volume" | "'s volume" | "’s volume"))
            || target.strip_prefix("volume on ") == Some(player)
            || target.strip_prefix("volume in ") == Some(player)
    })?;
    Some(Some(name.into()))
}

// A named volume change must stay attached to that player. Never silently
// fall back to the speakers or infer a target from the last active session.
fn volume(text: &str) -> Option<Command> {
    use Media::*;
    if let Some((target, amount)) = text.strip_prefix("set ").and_then(|s| s.split_once(" to ")) {
        return Some(Command::Playback(
            Volume(percent(amount)?),
            volume_target(target)?,
        ));
    }
    let text = [" a little bit", " a little", " a bit", " slightly"]
        .iter()
        .find_map(|suffix| text.strip_suffix(suffix))
        .unwrap_or(text);
    let (action, target) = if let Some(target) = text
        .strip_prefix("lower ")
        .or_else(|| text.strip_prefix("turn down "))
    {
        (Quieter, target)
    } else if let Some(target) = text
        .strip_prefix("raise ")
        .or_else(|| text.strip_prefix("turn up "))
    {
        (Louder, target)
    } else {
        let (target, direction) = text
            .strip_prefix("turn ")
            .unwrap_or(text)
            .rsplit_once(' ')?;
        match direction {
            "up" => (Louder, target),
            "down" => (Quieter, target),
            _ => return None,
        }
    };
    Some(Command::Playback(action, volume_target(target)?))
}

pub(crate) fn playback(text: &str) -> Option<Command> {
    use Media::*;
    if let Some(command) = volume(text) {
        return Some(command);
    }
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
        "turn it up" | "louder" => Louder,
        "turn it down" | "quieter" => Quieter,
        _ => {
            if let Some(amount) = ["volume to ", "volume "]
                .iter()
                .find_map(|prefix| text.strip_prefix(prefix))
            {
                Volume(percent(amount)?)
            } else {
                let (verb, rest) = text.split_once(' ').unwrap_or((text, ""));
                let action = match verb {
                    "play" | "resume" => Play,
                    "pause" | "pausing" => Pause,
                    "next" | "skip" => Next,
                    "previous" => Previous,
                    _ => return None,
                };
                let rest = rest.strip_prefix("the ").unwrap_or(rest);
                let rest = [
                    "music on ",
                    "music in ",
                    "playback in ",
                    "song in ",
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
        "pause" | "pausing" | "resume" | "spotify" | "skip" | "previous" | "next" => Some("Which player should I control? Name one player and one action."),
        "play" if text.contains(" or ") => Some("Which player should I control? Name one player."),
        "turn" | "set" | "lower" | "raise" if text.contains("spotify") || text.contains("apple music") || text.contains("volume") => Some("Which volume should I change? Name the speakers or one player and a level from 0 to 100."),
        _ => None,
    }
}
