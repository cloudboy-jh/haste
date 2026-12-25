//! Narrow, pre-authorized controls. A failed action never falls through to an agent.
use super::{desktop::Access, snapshot, Card, Outcome};
use crate::actions::{self, launch::named, Local};
use crate::brain::{Direct, Report};
use crate::control;
use crate::error::{Error, Result};
use crate::integrations::extension::BlankResult;
use crate::integrations::{browser, extension};
use crate::platform::{macos, workspace};
use crate::safety::{Decision, DefaultGate, SafetyGate};
use crate::storage::Settings;
use futures_util::FutureExt;
use serde_json::{json, Value};
use std::sync::LazyLock;
use tokio_util::sync::CancellationToken;

#[derive(Debug, PartialEq)]
pub(super) enum Request {
    Apps,
    Displays,
    NowPlaying,
    Brave(Value),
    App { verb: named::Op, name: String },
    Local(&'static str, Value),
}

impl Request {
    pub(super) fn speakers(volume: Option<u8>, muted: Option<bool>) -> Option<Self> {
        let op = match (volume, muted) {
            (Some(percent @ 0..=100), None) => json!({"volume": percent}),
            (None, Some(true)) => json!("mute"),
            (None, Some(false)) => json!("unmute"),
            _ => return None,
        };
        Some(Self::Local(
            "media_control",
            json!({"op":op, "player":null}),
        ))
    }

    pub(super) fn allowed(&self, access: Access) -> bool {
        match self {
            Self::Brave(_) => true,
            Self::App { .. } => access.apps,
            _ => access.expanded,
        }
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
    if let Some(report) = crate::brain::report(phrase) {
        return Some(match report {
            Report::Apps => Request::Apps,
            Report::Displays => Request::Displays,
            Report::Playing => Request::NowPlaying,
        });
    }
    let (verb, rest) = phrase.split_once(' ')?;
    if matches!(verb, "open" | "show" | "launch" | "minimize") {
        // A literal app label only. Never expand a skill or reinterpret a URL,
        // multi-step request, or Haste navigation as an activation.
        let name = rest.strip_prefix("up ").unwrap_or(rest);
        if crate::brain::application_name(name)
            && !name.starts_with("haste ")
            && !matches!(name, "this" | "it" | "that")
        {
            return Some(Request::App {
                verb: if verb == "minimize" {
                    named::Op::Minimize(named::Selection::default())
                } else {
                    named::Op::Show
                },
                name: name.into(),
            });
        }
        return None;
    }
    let (tool, key, op, target) = match verb {
        "center" | "maximize" | "restore" => ("arrange_window", "layout", verb, Some(rest)),
        "split" => {
            let (app, side @ ("left" | "right")) = rest.rsplit_once(' ')? else {
                return None;
            };
            ("arrange_window", "layout", side, Some(app))
        }
        "pause" | "resume" | "play" | "next" | "previous" => {
            let (op, player) = match verb {
                "next" | "previous" => (verb, rest.strip_prefix("track in ")?),
                "resume" | "play" => ("play", rest),
                _ => ("pause", rest),
            };
            if !matches!(player, "spotify" | "apple music") {
                return None;
            }
            ("media_control", "op", op, Some(player))
        }
        "mute" | "unmute" if rest == "speakers" => ("media_control", "op", verb, None),
        "volume" if rest == "up" => ("media_control", "op", "louder", None),
        "volume" if rest == "down" => ("media_control", "op", "quieter", None),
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
    let target = if tool == "arrange_window" && target == Some("this window") {
        None
    } else {
        target
    };
    (name == tool && args[key] == op && args[slot].as_str() == target && args["monitor"].is_null())
        .then_some(Request::Local(name, args))
}

fn authorize(settings: &Settings, tool: &str, args: &Value) -> Result<()> {
    if tool == "browser_tabs" {
        browser::check_access("brave", settings).map_err(|error| {
            Error::new(format!(
                "{} Check Haste → Settings → Browser on your Mac.",
                error.message
            ))
        })?;
    }
    match DefaultGate::from_settings(settings).decide(tool, args) {
        Decision::Allow => Ok(()),
        Decision::Ask(_) => Err(Error::new(
            "This action requires approval on the Mac. Run it there instead.",
        )),
        Decision::Deny(reason) => Err(Error::new(reason)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum BraveTabs {
    Disabled,
    Restricted,
    Locked,
    NotPaired,
    Offline,
    Ready,
}

pub(super) fn brave_policy(settings: &Settings) -> Result<(), BraveTabs> {
    static ARGS: LazyLock<Value> =
        LazyLock::new(|| json!({"browser":"brave", "op":"create", "count":1}));
    if !settings.browser_access || !settings.browser.eq_ignore_ascii_case("brave") {
        return Err(BraveTabs::Disabled);
    }
    authorize(settings, "browser_tabs", &ARGS).map_err(|_| BraveTabs::Restricted)
}

// Use the desktop mutation locks, but never queue a phone action behind an
// unrelated task and resolve a different player/window after it finishes.
fn reserve(tool: &str, args: &Value) -> Result<control::Reservation> {
    control::acquire(tool, args)
        .now_or_never()
        .flatten()
        .ok_or_else(|| Error::new("The Mac is already working on this target."))
}

fn select_window(mut ids: impl Iterator<Item = u64>) -> Result<u64> {
    let id = ids
        .next()
        .ok_or_else(|| Error::new("No window available for that app."))?;
    if ids.next().is_some() {
        return Err(Error::new(
            "Which window? Select it on your Mac and say “this window”.",
        ));
    }
    Ok(id)
}

fn window(name: Option<&str>, settings: &Settings) -> Result<(u32, u64)> {
    if let Some(name) = name {
        let pid = snapshot::unique_app(name).map_err(Error::new)?;
        let ids = workspace::windows_for_pid(pid)
            .into_iter()
            .map(|w| w.window_id);
        return Ok((pid, select_window(ids)?));
    }
    let pid = snapshot::foreground_pid(settings).map_err(Error::new)?;
    let active = macos::frontmost_window(pid)
        .ok_or_else(|| Error::new("Select a window on your Mac first."))?;
    Ok((pid, active.id))
}

fn status(request: Request) -> Result<String> {
    let state = snapshot::status(request == Request::Displays).map_err(Error::new)?;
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

fn local(
    request: Request,
    cancelled: CancellationToken,
    ticket: Option<crate::daemon::Ticket>,
) -> Result<Outcome> {
    let settings = snapshot::settings().map_err(Error::new)?;
    if let Request::App { verb, name } = request {
        let app = named::Prepared::bind(verb, &name, &settings)?;
        let mut args = json!({});
        app.args(&mut args);
        let policy = app.policy();
        authorize(&settings, policy, &args)?;
        let _reservations = app
            .reserve(&args)
            .now_or_never()
            .ok_or_else(|| Error::new("The Mac is already working on this target."))??;
        let mut attempted = false;
        let result = app.execute(ticket, |live, writing| {
            if live.excluded_apps != settings.excluded_apps || cancelled.is_cancelled() {
                return Err(Error::new("Mac permissions changed."));
            }
            authorize(live, policy, &args)?;
            attempted |= writing;
            Ok(())
        });
        return match result {
            Ok(message) => Ok(Outcome::Card(message, Card::Window { target: name })),
            Err(error) if attempted => Ok(Outcome::Unknown(error.message)),
            Err(error) => Err(error),
        };
    }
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
        return Ok(Outcome::Card(message, card));
    };
    let action = Local::bind(tool, &args, None)?;
    let target = if tool == "arrange_window" {
        let (pid, id) = window(args["application"].as_str(), &settings)?;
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
        let live = snapshot::settings().map_err(Error::new)?;
        if target.is_some() && Some(window(args["application"].as_str(), &live)?) != target {
            return Err(Error::new("The selected Mac window changed."));
        }
        authorize(&live, tool, &args)?;
        if cancelled.is_cancelled() {
            return Err(Error::new("Remote access changed."));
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
        Ok(message) => {
            let card = if target.is_some() {
                Card::Window {
                    target: args["application"].as_str().unwrap_or("this window").into(),
                }
            } else if let Some(player) = args["player"].as_str() {
                Card::Media {
                    target: Some(player.into()),
                }
            } else {
                Card::Speakers(actions::speakers())
            };
            Ok(Outcome::Card(message, card))
        }
        Err(error) if attempted => Ok(Outcome::Unknown(format!(
            "{} Check the Mac before trying again.",
            error.message
        ))),
        Err(error) => Err(error),
    }
}

async fn brave(args: Value) -> Result<Outcome> {
    let settings = snapshot::settings().map_err(Error::new)?;
    authorize(&settings, "browser_tabs", &args)?;
    let _reservation = reserve("browser_tabs", &args)?;
    Ok(match extension::remote_blank().await {
        BlankResult::Verified => {
            Outcome::Card("Opened one inactive tab in Brave.".into(), Card::Browser)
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
            let ticket = crate::daemon::current();
            tokio::task::spawn_blocking(move || local(request, cancel, ticket))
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
            assert!(request.allowed(Access::default()));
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
    fn drawer_changes_only_one_system_speaker_property() {
        use crate::brain::Media;
        for percent in [0, 37, 100] {
            let request = Request::speakers(Some(percent), None).unwrap();
            assert!(!request.allowed(Access::default()));
            let Request::Local(tool, args) = request else {
                panic!()
            };
            assert!(args["player"].is_null());
            assert!(matches!(
                Local::bind(tool, &args, None),
                Ok(Local::Media(Media::Volume(v))) if v == percent
            ));
        }
        assert_eq!(Request::speakers(None, Some(true)), parse("Mute speakers"));
        assert_eq!(
            Request::speakers(None, Some(false)),
            parse("Unmute speakers")
        );
        assert!(Request::speakers(Some(101), None).is_none());
        assert!(Request::speakers(None, None).is_none());
        assert!(Request::speakers(Some(20), Some(false)).is_none());
    }

    #[test]
    fn expanded_commands_require_consent_and_an_exact_target() {
        for (text, op, target) in [
            ("Please pause Spotify!", "pause", Some("spotify")),
            ("Resume Apple Music", "play", Some("apple music")),
            ("Play Apple Music", "play", Some("apple music")),
            ("Previous track in Spotify", "previous", Some("spotify")),
            ("Next track in Spotify", "next", Some("spotify")),
            ("Next track in Apple Music", "next", Some("apple music")),
            ("Mute speakers", "mute", None),
            ("Unmute speakers", "unmute", None),
            ("Volume up", "louder", None),
            ("Volume down", "quieter", None),
        ] {
            assert!(!parse(text).unwrap().allowed(Access::default()));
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
            assert!(!parse(text).unwrap().allowed(Access::default()));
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
            assert!(!parse(text).unwrap().allowed(Access::default()));
            assert_eq!(parse(text), Some(expected));
        }
    }

    #[test]
    fn no_implicit_targets_fallbacks_or_multiple_actions() {
        for text in [
            "Open Spotify and quit Notes",
            "Pause",
            "Pause music",
            "Pause Spotify or Apple Music",
            "Next track",
            "Resume Zoom",
            "Mute microphone",
            "Mute",
            "Mute speakers and pause Spotify",
            "Volume up in Spotify",
            "Volume down and pause Spotify",
            "Set volume to 50%",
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
    fn layout_needs_one_window_not_a_background_window() {
        assert!(select_window(std::iter::empty()).is_err());
        assert!(select_window([11, 12].into_iter()).is_err());
        assert_eq!(select_window([11].into_iter()).unwrap(), 11);
        assert_eq!(
            parse("Center this window"),
            Some(Request::Local(
                "arrange_window",
                json!({"layout":"center","application":null,"monitor":null})
            ))
        );
    }

    #[test]
    fn app_grant_is_independent_of_inventory_and_intelligence() {
        let apps = Access {
            apps: true,
            ..Default::default()
        };
        let other = Access {
            expanded: true,
            intelligence: true,
            ..Default::default()
        };
        for (phrase, verb) in [
            ("Open Spotify", named::Op::Show),
            ("Show Spotify", named::Op::Show),
            (
                "Minimize Spotify",
                named::Op::Minimize(named::Selection::default()),
            ),
        ] {
            let request = parse(phrase).unwrap();
            assert_eq!(
                request,
                Request::App {
                    verb,
                    name: "spotify".into()
                }
            );
            assert!(request.allowed(apps));
            assert!(!request.allowed(other));
        }
        assert!(!parse("Maximize Spotify").unwrap().allowed(apps));
        for phrase in [
            "Close Spotify",
            "Quit Spotify",
            "Open https://example.org",
            "Open Spotify then open Notes",
        ] {
            assert!(parse(phrase).is_none());
        }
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
        let open = json!({"name":"spotify.exe"});
        assert!(authorize(&settings, "show_app", &open).is_ok());
        settings.approval_policy = ApprovalPolicy::Strict;
        assert!(authorize(&settings, "show_app", &open).is_err());
        assert!(brave(&settings).is_err());
        assert_eq!(brave_policy(&settings), Err(BraveTabs::Restricted));
        assert!(authorize(&settings, "media_control", &media).is_err());
        settings.approval_policy = ApprovalPolicy::Autonomous;
        settings.excluded_apps.push("Spotify.app".into());
        assert!(authorize(&settings, "show_app", &open).is_err());
        assert!(authorize(&settings, "media_control", &media).is_err());
        settings.excluded_apps.push("Brave Browser.app".into());
        assert!(brave(&settings).is_err());
        assert_eq!(brave_policy(&settings), Err(BraveTabs::Restricted));
        settings.excluded_apps.clear();
        settings.browser_access = false;
        assert!(brave(&settings).is_err());
        settings.browser_access = true;
        settings.browser = "chrome".into();
        assert!(brave(&settings).is_err());
        assert_eq!(brave_policy(&settings), Err(BraveTabs::Disabled));
    }
}
