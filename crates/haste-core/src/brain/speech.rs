//! Repair one explicit self-correction, never a transcript fragment, an agent
//! instruction or a chain of actions. Both sides must be known local requests.
use super::grammar::{clipboard_payload, plan_parts, request, split_commands, spoken};
use super::{Command, Direct, Media};
use crate::error::{Error, Result};
use std::borrow::Cow;

fn boundary(c: char) -> bool {
    c.is_whitespace() || matches!(c, ',' | '.' | '!' | '?' | ';' | ':' | '—' | '–' | '…')
}

fn consume<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    let (head, rest) = text.split_at_checked(marker.len())?;
    (head.eq_ignore_ascii_case(marker) && (rest.is_empty() || rest.starts_with(boundary)))
        .then(|| rest.trim_start_matches(boundary))
}

fn single(text: &str) -> Option<Direct> {
    let parts = split_commands(text);
    if parts.len() != 1 {
        return None;
    }
    let action = plan_parts(&parts)?.pop()?;
    match &action {
        Direct::Local(
            Command::Playback(Media::Play | Media::Pause | Media::Next | Media::Previous, None)
            | Command::Arrange {
                application: None, ..
            },
        ) => None,
        Direct::Local(_) | Direct::Launch(_) | Direct::Action("launch_app", _) => Some(action),
        Direct::Action("native_action", args)
            if args["op"] == "minimize" && args["application"].is_string() =>
        {
            Some(action)
        }
        _ => None,
    }
}

fn replace_slot(first: &Direct, replacement: &str) -> Option<String> {
    let verb = match first {
        Direct::Local(Command::Playback(Media::Pause, Some(_))) => "pause",
        Direct::Local(Command::Playback(Media::Play, Some(_))) => "resume",
        Direct::Local(Command::Playback(Media::Volume(_), target)) => {
            return Some(match target {
                Some(name) => format!("set {name} volume to {replacement}"),
                None => format!("set volume to {replacement}"),
            });
        }
        Direct::Launch(_) | Direct::Action("launch_app", _) => "open",
        _ => return None,
    };
    Some(format!("{verb} {replacement}"))
}

// Outside conversation classification, the clause still has its original
// casing and punctuation. Never normalize a clipboard payload as speech.
pub(super) fn task_request(text: &str) -> bool {
    let body = spoken(request(text));
    body.split_ascii_whitespace()
        .any(|word| word.eq_ignore_ascii_case("tasks") || word.eq_ignore_ascii_case("task"))
        && clipboard_payload(body).is_none()
        && super::task_status(&body.to_ascii_lowercase())
}

// Bind "it" only to an immediately preceding, explicitly named player in
// this request. No device-wide memory, and no guessing at the active session.
pub(crate) fn command_parts(text: &str) -> Result<Vec<String>> {
    let mut parts = split_commands(text);
    // The session can answer a standalone status request. A clause in a
    // sequence or correction must never fall through to the app-name parser.
    if parts.iter().any(|part| task_request(part)) {
        return Err(Error::new("Nothing ran. Ask about your tasks separately."));
    }
    // Check every clause before either desktop or phone can interpret “show”
    // as an app launch or dispatch the first action of a partial request.
    for part in &parts {
        let raw = request(part);
        if clipboard_payload(raw).is_some() {
            continue;
        }
        let phrase = spoken(raw).to_ascii_lowercase();
        if super::measurement(&phrase) && super::report(&phrase).is_none() {
            return Err(Error::new("I can’t verify that reading on this computer. Nothing ran. I can check uptime, CPU usage, memory, storage, battery or network status."));
        }
    }
    for i in 1..parts.len() {
        let phrase = spoken(request(&parts[i]));
        let Some((verb, rest)) = phrase.split_once(' ') else {
            continue;
        };
        if !["pause", "resume", "turn", "set"]
            .iter()
            .any(|v| verb.eq_ignore_ascii_case(v))
        {
            continue;
        }
        let Some(tail) = consume(rest, "it").or_else(|| consume(rest, "its")) else {
            continue;
        };
        let prior = spoken(request(&parts[i - 1])).to_ascii_lowercase();
        let Some(Command::Playback(_, Some(player))) = super::commands::playback(&prior) else {
            return Err(Error::new("Which player did you mean? Nothing ran."));
        };
        let mut command = format!("{verb} {player}");
        if !tail.is_empty() {
            command.push(' ');
            command.push_str(tail);
        }
        parts[i] = command;
    }
    Ok(parts)
}

pub(crate) fn corrected(text: &str) -> Result<Cow<'_, str>> {
    let unchanged = Cow::Borrowed(text);
    let body = request(text);
    if clipboard_payload(body).is_some() {
        return Ok(unchanged);
    }
    let clarify = || Error::new("Nothing ran. Please say the corrected command on its own.");
    let mut tail = body;
    while !tail.is_empty() {
        let marker = [
            "no",
            "actually",
            "i mean",
            "i meant",
            "sorry",
            "scratch that",
            "wait",
            "never mind",
            "nevermind",
            "cancel that",
            "hold on",
            "don't",
            "don’t",
            "do not",
        ]
        .iter()
        .find_map(|marker| consume(tail, marker).map(|rest| (*marker, rest)));
        let Some((marker, mut rest)) = marker else {
            tail = tail
                .trim_start_matches(|c: char| !c.is_whitespace() && !matches!(c, ',' | '—' | '–'))
                .trim_start_matches(boundary);
            continue;
        };
        // A later clipboard write owns its entire remaining payload too.
        if split_commands(body)
            .iter()
            .any(|part| clipboard_payload(request(part)).is_some())
        {
            return Ok(unchanged);
        }
        let before = body[..body.len() - tail.len()].trim_end_matches(boundary);
        let first = single(before);
        let local = first.is_some() || super::desktop::local_start(&before.to_ascii_lowercase());
        if !local && !before.is_empty() {
            return Ok(unchanged);
        }
        if !matches!(
            marker,
            "no" | "actually" | "i mean" | "i meant" | "sorry" | "scratch that"
        ) {
            return Err(Error::new(
                "Nothing ran. Say a new command when you're ready.",
            ));
        }
        let first = first.ok_or_else(clarify)?;
        for filler in ["sorry", "actually", "i mean", "i meant"] {
            rest = consume(rest, filler).unwrap_or(rest);
        }
        let rest = spoken(request(rest));
        if rest.is_empty()
            || rest
                .split_whitespace()
                .any(|word| word.eq_ignore_ascii_case("it"))
        {
            return Err(clarify());
        }
        if single(rest).is_some() {
            return Ok(Cow::Borrowed(rest));
        }
        let replacement = replace_slot(&first, rest).ok_or_else(clarify)?;
        let action = single(&replacement).ok_or_else(clarify)?;
        // A bare replacement can't broaden a named target to system audio,
        // or turn an incomplete second command into an arbitrary app name.
        match action {
            Direct::Action("launch_app", ref args)
                if args["name"]
                    .as_str()
                    .is_some_and(|name| !name.contains(' ') || name == "apple music") =>
            {
                return Ok(Cow::Owned(replacement));
            }
            Direct::Launch(_)
            | Direct::Local(Command::Playback(Media::Volume(_), _))
            | Direct::Local(Command::Playback(Media::Play | Media::Pause, Some(_))) => {
                return Ok(Cow::Owned(replacement));
            }
            _ => return Err(clarify()),
        }
    }
    Ok(unchanged)
}
