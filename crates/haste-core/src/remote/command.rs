//! Narrow, pre-authorized controls. A failed action never falls through to an agent.
use super::{snapshot, Card, Outcome};
use crate::actions::{self, Local};
use crate::brain::Direct;
use crate::control;
use crate::error::{Error, Result};
use crate::integrations::extension::BlankResult;
use crate::integrations::{browser, extension};
use crate::platform::{macos, workspace};
use crate::safety::{Decision, DefaultGate, SafetyGate};
use crate::storage::Settings;
use futures_util::FutureExt;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

#[derive(Debug, PartialEq)]
pub(super) enum Request {
    Apps,
    Displays,
    NowPlaying,
    Brave(Value),
    Local(&'static str, Value),
}

impl Request {
    pub(super) fn allowed(&self, expanded: bool) -> bool {
        expanded || matches!(self, Self::Brave(_))
    }
}

fn explicit_tab(phrase: &str) -> bool {
    let Some(body) = phrase.strip_suffix(" in brave") else {
        return false;
    };
    let target = ["open ", "create ", "add "]
        .iter()
        .find_map(|verb| body.strip_prefix(verb))
        .unwrap_or(body);
    let tab = ["a ", "one ", "1 "]
        .iter()
        .find_map(|quantity| target.strip_prefix(quantity))
        .unwrap_or(target);
    matches!(tab, "tab" | "new tab" | "blank tab")
}

pub(super) fn parse(text: &str) -> Option<Request> {
    let lower = text
        .trim()
        .trim_end_matches(['.', '?', '!'])
        .trim_end()
        .to_ascii_lowercase();
    let phrase = lower.strip_prefix("please ").unwrap_or(&lower);
    // Direct can infer a browser and coalesce a launch with a tab action.
    // Require the exact single clause as well as the resulting argument shape.
    if explicit_tab(phrase) {
        let mut plan = Direct::plan(phrase)?;
        let Direct::Action("browser_tabs", args) = plan.pop()? else {
            return None;
        };
        return (plan.is_empty()
            && args.as_object()?.len() == 3
            && args["browser"] == "brave"
            && args["op"] == "create"
            && args["count"] == 1)
            .then_some(Request::Brave(args));
    }
    match phrase {
        "what's playing" | "what’s playing" | "what is playing" | "now playing" => {
            return Some(Request::NowPlaying)
        }
        "what's running" | "what’s running" | "what is running" | "list apps" => {
            return Some(Request::Apps)
        }
        "how many displays" | "how many displays are connected" | "list displays" => {
            return Some(Request::Displays)
        }
        _ => (),
    }
    let (verb, rest) = phrase.split_once(' ')?;
    let (tool, key, op, target) = match verb {
        "center" | "maximize" | "restore" => ("arrange_window", "layout", verb, Some(rest)),
        "split" => {
            let (app, side @ ("left" | "right")) = rest.rsplit_once(' ')? else {
                return None;
            };
            ("arrange_window", "layout", side, Some(app))
        }
        "pause" | "resume" | "next" => {
            let (op, player) = match verb {
                "next" => ("next", rest.strip_prefix("track in ")?),
                "resume" => ("play", rest),
                _ => ("pause", rest),
            };
            if !matches!(player, "spotify" | "apple music") {
                return None;
            }
            ("media_control", "op", op, Some(player))
        }
        "mute" | "unmute" if rest == "speakers" => ("media_control", "op", verb, None),
        _ => return None,
    };
    let steps = Direct::plan(phrase)?;
    let [step @ Direct::Local(_)] = steps.as_slice() else {
        return None;
    };
    let (name, args) = step.call();
    let slot = if tool == "arrange_window" {
        "application"
    } else {
        "player"
    };
    (name == tool && args[key] == op && args[slot].as_str() == target && args["monitor"].is_null())
        .then_some(Request::Local(name, args))
}

fn authorize(settings: &Settings, tool: &str, args: &Value) -> Result<()> {
    if tool == "browser_tabs" {
        browser::check_access("brave", settings)?;
    }
    match DefaultGate::from_settings(settings).decide(tool, args) {
        Decision::Allow => Ok(()),
        Decision::Ask(_) => Err(Error::new(
            "This action requires approval on the Mac. Run it there instead.",
        )),
        Decision::Deny(reason) => Err(Error::new(reason)),
    }
}

// Use the desktop mutation locks, but never queue a phone action behind an
// unrelated task and resolve a different player/window after it finishes.
fn reserve(tool: &str, args: &Value) -> Result<control::Reservation> {
    control::acquire(tool, args)
        .now_or_never()
        .flatten()
        .ok_or_else(|| Error::new("The Mac is already working on this target."))
}

// CG inventory is geometry-only. Do not inspect the focused field or require
// Accessibility for an inactive tab, a status query or a media command.
fn foreground(settings: &Settings) -> Result<(u32, Option<u64>)> {
    let pid = snapshot::foreground_pid(settings).map_err(Error::new)?;
    Ok((pid, macos::frontmost_window(pid).map(|w| w.id)))
}

fn select_window(pid: u32, front: u32, mut ids: impl Iterator<Item = u64>) -> Result<u64> {
    if pid == front {
        return Err(Error::new(
            "Choose a background app, not the active Mac app.",
        ));
    }
    let id = ids
        .next()
        .ok_or_else(|| Error::new("No visible window for that app."))?;
    if ids.next().is_some() {
        return Err(Error::new(
            "Keep just one visible window open for that app.",
        ));
    }
    Ok(id)
}

fn window(name: &str, front: u32) -> Result<(u32, u64)> {
    let pid = snapshot::unique_app(name).map_err(Error::new)?;
    let ids = macos::windows()
        .into_iter()
        .filter(|w| w.pid == pid)
        .map(|w| w.id);
    Ok((pid, select_window(pid, front, ids)?))
}

fn status(request: Request) -> Result<String> {
    let state = snapshot::capture(Vec::new()).map_err(Error::new)?;
    if request == Request::Displays {
        return match state.displays.len() {
            0 => Err(Error::new("Could not verify the Mac’s displays.")),
            1 => Ok("1 display connected.".into()),
            count => Ok(format!("{count} displays connected.")),
        };
    }
    if state.apps.is_empty() {
        return Ok("No shareable apps are running.".into());
    }
    let mut summary = String::from("Running: ");
    for (i, app) in state.apps.iter().take(8).enumerate() {
        if i != 0 {
            summary.push_str(", ");
        }
        summary.push_str(&app.name);
    }
    if state.truncated || state.apps.len() > 8 {
        summary.push_str(", …");
    }
    Ok(summary)
}

fn local(request: Request, cancelled: CancellationToken) -> Result<Outcome> {
    let settings = snapshot::settings().map_err(Error::new)?;
    let front = foreground(&settings)?;
    let Request::Local(tool, mut args) = request else {
        let card = match request {
            Request::Apps => Card::Apps,
            Request::Displays => Card::Displays,
            Request::NowPlaying => Card::Media { target: None },
            _ => unreachable!(),
        };
        let message = if request == Request::NowPlaying {
            "Check playback in Spotify or Apple Music.".into()
        } else {
            status(request)?
        };
        if !focus_unchanged(front) {
            return Err(Error::new("Mac focus changed during the request."));
        }
        return Ok(Outcome::Card(message, card));
    };
    let action = Local::bind(tool, &args, None)?;
    let target = if let Some(name) = args["application"].as_str() {
        let (pid, id) = window(name, front.0)?;
        args["pid"] = json!(pid);
        args["window_id"] = json!(id);
        Some((pid, id))
    } else {
        None
    };
    authorize(&settings, tool, &args)?;
    let _reservation = reserve(tool, &args)?;
    let mut attempted = false;
    let mut before_write = || {
        if let Some(name) = args["application"].as_str() {
            if Some(window(name, front.0)?) != target {
                return Err(Error::new("The selected Mac window changed."));
            }
        }
        let live = snapshot::settings().map_err(Error::new)?;
        authorize(&live, tool, &args)?;
        if foreground(&live)? != front || cancelled.is_cancelled() {
            return Err(Error::new("Mac focus or remote access changed."));
        }
        attempted = true;
        Ok(())
    };
    let result = match (action, target) {
        (Local::Arrange(layout, None), Some((pid, id))) => {
            workspace::arrange_checked(pid, id, layout, &mut before_write)
        }
        (Local::Media(command), None) => {
            actions::verified_media(command, args["player"].as_str(), &settings, before_write)
        }
        _ => return Err(Error::new("Unsupported remote command.")),
    };
    match result {
        Ok(message) if focus_unchanged(front) => {
            let card = if let Some(name) = args["application"].as_str() {
                Card::Window {
                    target: name.into(),
                }
            } else if let Some(player) = args["player"].as_str() {
                Card::Media {
                    target: Some(player.into()),
                }
            } else {
                Card::Speakers {
                    muted: args["op"] == "mute",
                }
            };
            Ok(Outcome::Card(message, card))
        }
        Ok(_) => Ok(Outcome::Unknown(
            "Could not verify that Mac focus stayed unchanged.".into(),
        )),
        Err(error) if attempted => Ok(Outcome::Unknown(format!(
            "{} Check the Mac before trying again.",
            error.message
        ))),
        Err(error) => Err(error),
    }
}

fn focus_unchanged(front: (u32, Option<u64>)) -> bool {
    snapshot::settings().is_ok_and(|live| foreground(&live).ok() == Some(front))
}

async fn brave(args: Value) -> Result<Outcome> {
    let settings = snapshot::settings().map_err(Error::new)?;
    authorize(&settings, "browser_tabs", &args)?;
    let _reservation = reserve("browser_tabs", &args)?;
    let front = foreground(&settings)?;
    Ok(match extension::remote_blank().await {
        BlankResult::Verified if focus_unchanged(front) => {
            Outcome::Card("Opened one inactive tab in Brave.".into(), Card::Browser)
        }
        BlankResult::Verified => {
            Outcome::Unknown("The tab opened, but Mac focus could not be verified.".into())
        }
        BlankResult::Blocked(reason) => Outcome::Blocked(reason),
        BlankResult::Unknown => Outcome::Unknown(
            "Could not verify the new tab. Check Brave before trying again.".into(),
        ),
    })
}

pub(super) async fn execute(request: Request) -> Outcome {
    let result = match request {
        Request::Brave(args) => brave(args).await,
        request => {
            // Revocation drops this future, but cannot abort a blocking worker.
            // Keep the reservation in that worker and cancel at its write boundary.
            let cancel = CancellationToken::new();
            let _guard = cancel.clone().drop_guard();
            tokio::task::spawn_blocking(move || local(request, cancel))
                .await
                .unwrap_or_else(|_| Ok(Outcome::Unknown("Could not verify the Mac action.".into())))
        }
    };
    result.unwrap_or_else(|error| Outcome::Blocked(error.message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::ApprovalPolicy;

    #[test]
    fn only_one_explicit_brave_clause() {
        for text in [
            "Open one new tab in Brave.",
            "Please open a blank tab in Brave!",
            "Open 1 tab in Brave",
        ] {
            let request = parse(text).unwrap();
            assert!(matches!(request, Request::Brave(_)), "{text}");
            assert!(request.allowed(false));
        }
        for text in [
            "open a new tab",
            "open two tabs in Brave",
            "open a tab in Chrome",
            "open Brave and open one new tab in Brave",
            "open one tab in Brave and close it",
            "open one tab in Brave\nopen one tab in Brave",
            "open example.org in a new tab in Brave",
            "open one new tab in Brave on monitor 2",
            "press ctrl+t in Brave",
            "reopen a tab in Brave",
            "open a new tab in Chrome or in Brave",
            "dictate open one new tab in Brave",
        ] {
            assert!(parse(text).is_none(), "{text}");
        }
    }

    #[test]
    fn expanded_commands_require_consent_and_an_exact_target() {
        for (text, op, target) in [
            ("Please pause Spotify!", "pause", Some("spotify")),
            ("Resume Apple Music", "play", Some("apple music")),
            ("Next track in Spotify", "next", Some("spotify")),
            ("Next track in Apple Music", "next", Some("apple music")),
            ("Mute speakers", "mute", None),
            ("Unmute speakers", "unmute", None),
        ] {
            assert!(!parse(text).unwrap().allowed(false));
            assert_eq!(
                parse(text),
                Some(Request::Local(
                    "media_control",
                    json!({"op":op, "player":target})
                ))
            );
        }
        for (text, layout, app) in [
            ("Center TextEdit", "center", "textedit"),
            (
                "Maximize Visual Studio Code",
                "maximize",
                "visual studio code",
            ),
            ("Split Brave Browser left", "left", "brave browser"),
            ("Split Finder right", "right", "finder"),
            ("Restore Notes", "restore", "notes"),
        ] {
            assert!(!parse(text).unwrap().allowed(false));
            assert_eq!(
                parse(text),
                Some(Request::Local(
                    "arrange_window",
                    json!({"layout":layout, "application":app, "monitor":null})
                ))
            );
        }
        for (text, expected) in [
            ("What’s running?", Request::Apps),
            ("What's running?", Request::Apps),
            ("List apps", Request::Apps),
            ("What’s playing?", Request::NowPlaying),
            ("What's playing?", Request::NowPlaying),
            ("How many displays?", Request::Displays),
            ("How many displays are connected?", Request::Displays),
        ] {
            assert!(!parse(text).unwrap().allowed(false));
            assert_eq!(parse(text), Some(expected));
        }
    }

    #[test]
    fn no_implicit_targets_fallbacks_or_multiple_actions() {
        for text in [
            "Open Spotify",
            "Pause",
            "Pause music",
            "Pause Spotify or Apple Music",
            "Next track",
            "Play Apple Music",
            "Resume Zoom",
            "Mute microphone",
            "Mute",
            "Mute speakers and pause Spotify",
            "Set volume to 50%",
            "Center this window",
            "Restore it",
            "Split left",
            "Maximize the Finder window",
            "Center Finder on display two",
            "Center Finder and close TextEdit",
            "Split Finder left\nPause Spotify",
            "Open Haste Settings",
            "List windows",
            "List apps and mute speakers",
            "Send a message",
            "Approve",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn one_visible_background_window_or_nothing() {
        assert!(select_window(7, 7, [11].into_iter()).is_err());
        assert!(select_window(7, 8, std::iter::empty()).is_err());
        assert!(select_window(7, 8, [11, 12].into_iter()).is_err());
        assert_eq!(select_window(7, 8, [11].into_iter()).unwrap(), 11);
    }

    #[test]
    fn pairing_cannot_override_desktop_policy() {
        let Request::Brave(args) = parse("Open one new tab in Brave").unwrap() else {
            panic!("expected a Brave command")
        };
        let mut settings = Settings {
            browser: "brave".into(),
            browser_access: true,
            ..Settings::default()
        };
        let brave = |s: &Settings| authorize(s, "browser_tabs", &args);
        assert!(brave(&settings).is_ok());
        let media = json!({"op":"pause","player":"spotify"});
        settings.approval_policy = ApprovalPolicy::Strict;
        assert!(brave(&settings).is_err());
        assert!(authorize(&settings, "media_control", &media).is_err());
        settings.approval_policy = ApprovalPolicy::Autonomous;
        settings.excluded_apps.push("Spotify.app".into());
        assert!(authorize(&settings, "media_control", &media).is_err());
        settings.excluded_apps.push("Brave Browser.app".into());
        assert!(brave(&settings).is_err());
        settings.excluded_apps.clear();
        settings.browser_access = false;
        assert!(brave(&settings).is_err());
        settings.browser_access = true;
        settings.browser = "chrome".into();
        assert!(brave(&settings).is_err());
    }
}
