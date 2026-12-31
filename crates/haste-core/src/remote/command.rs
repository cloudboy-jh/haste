//! Narrow, pre-authorized controls. A failed action never falls through to an agent.
use super::{desktop::Access, snapshot, Card, Outcome};
use crate::actions::{self, launch::named, Local};
use crate::brain::{self, Command, Direct, Media, Report};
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
    Reading(Report),
    NowPlaying,
    Brave(Value),
    App { verb: named::Op, name: String },
    Local(&'static str, Value),
    Sequence(Vec<Request>),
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
            Self::Sequence(steps) => steps.iter().all(|step| step.allowed(access)),
            _ => access.expanded,
        }
    }
}

fn explicit_tab(phrase: &str) -> bool {
    let target = ["open ", "create ", "add "]
        .iter()
        .find_map(|verb| phrase.strip_prefix(verb))
        .unwrap_or(phrase);
    let tab = ["a ", "one ", "1 "]
        .iter()
        .find_map(|quantity| target.strip_prefix(quantity))
        .unwrap_or(target);
    matches!(
        tab,
        "tab in brave"
            | "new tab in brave"
            | "blank tab in brave"
            | "brave tab"
            | "new brave tab"
            | "blank brave tab"
    )
}

// Keep the phone grant narrower than desktop intelligence. A chain cannot
// disguise an app launch, a browser action, or an implicit window selection.
pub(super) fn resolve(text: &str) -> Result<Option<Request>> {
    let text = brain::corrected(text)?;
    let parts = brain::command_parts(&text)?;
    let mut steps = Vec::new();
    for part in &parts {
        let Some(request) = parse(part) else {
            continue;
        };
        if parts.len() == 1 {
            return Ok(Some(request));
        }
        steps.push(request);
    }
    if !steps.is_empty() {
        if steps.len() != parts.len()
            || steps.len() > 20
            || !steps.iter().all(|step| {
                matches!(
                    step,
                    Request::Apps
                        | Request::Displays
                        | Request::Reading(_)
                        | Request::NowPlaying
                        | Request::Local("media_control", _)
                )
            })
        {
            return Err(Error::new("Nothing ran. Ask for playback, speaker controls or Mac status together. Send other commands separately."));
        }
        return Ok(Some(Request::Sequence(steps)));
    }
    // An incomplete control isn't consent to send it to a planner. Valid
    // desktop-only actions such as quitting an app retain the Mac review path.
    if let Some(brain::Plan::Steps(steps)) = brain::Plan::parse(&text)? {
        if steps.iter().any(|step| {
            matches!(
                step,
                Direct::Local(Command::Playback(..) | Command::Report(_))
            )
        }) {
            return Err(Error::new("Name Spotify or Apple Music for playback, or specify the speakers for a sound change."));
        }
    }
    Ok(None)
}

fn parse(text: &str) -> Option<Request> {
    let lower = brain::spoken(brain::request(text)).to_ascii_lowercase();
    let phrase = lower.as_str();
    // The desktop parser can infer a browser and coalesce a launch with a tab action.
    // Require the exact single clause as well as the resulting argument shape.
    if explicit_tab(phrase) {
        let brain::Plan::Steps(mut plan) = brain::Plan::parse(phrase).ok()?? else {
            return None;
        };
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
            Report::Uptime
            | Report::Cpu
            | Report::Memory
            | Report::Storage
            | Report::Battery
            | Report::Network => Request::Reading(report),
        });
    }
    if let Some(Command::Playback(op, player)) = brain::playback(phrase) {
        let allowed = match (op, player.as_deref()) {
            (_, Some("spotify" | "apple music")) => true,
            (Media::Mute | Media::Unmute, None) => phrase.ends_with(" speakers"),
            (Media::Louder | Media::Quieter, None) => phrase.contains("volume"),
            (Media::Volume(_), None) => phrase.contains("speaker volume"),
            _ => false,
        };
        if !allowed {
            return None;
        }
        let (tool, args) = Direct::Local(Command::Playback(op, player)).call();
        return Some(Request::Local(tool, args));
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
    let (op, target) = match verb {
        "center" | "maximize" | "restore" => (verb, rest),
        "split" => {
            let (app, side @ ("left" | "right")) = rest.rsplit_once(' ')? else {
                return None;
            };
            (side, app)
        }
        _ => return None,
    };
    let steps = Direct::plan(phrase)?;
    let [step @ Direct::Local(_)] = steps.as_slice() else {
        return None;
    };
    let (name, args) = step.call();
    let target = (target != "this window").then_some(target);
    (name == "arrange_window"
        && args["layout"] == op
        && args["application"].as_str() == target
        && args["monitor"].is_null())
    .then_some(Request::Local(name, args))
}

fn authorize(settings: &Settings, tool: &str, args: &Value) -> Result<()> {
    if tool == "browser_tabs" {
        browser::check_access("brave", settings).map_err(|error| {
            Error::new(format!(
                "{} Check Haste → Settings → Devices → Browser on your Mac.",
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
    let Request::Sequence(steps) = request else {
        return run(request, &cancelled, ticket, false);
    };
    let settings = snapshot::settings().map_err(Error::new)?;
    let mut media = None;
    // Preflight the entire grant before the first mutation. One media lock
    // also prevents a desktop task from slipping between relative changes.
    for step in &steps {
        if let Request::Local(tool, args) = step {
            authorize(&settings, tool, args)?;
            if media.is_none() {
                media = Some(reserve(tool, args)?);
            }
        }
    }
    let mut summary = String::new();
    let mut last = None;
    for step in steps {
        let outcome = run(step, &cancelled, None, media.is_some());
        let (message, card) = match outcome {
            Ok(Outcome::Card(message, card)) => (message, Some(card)),
            Ok(Outcome::Verified(message)) => (message, None),
            Ok(Outcome::Unknown(message)) => {
                if !summary.is_empty() {
                    summary.push('\n');
                }
                summary.push_str(&message);
                return Ok(Outcome::Unknown(summary));
            }
            Err(error) if summary.is_empty() => return Err(error),
            Err(error) => {
                return Ok(Outcome::Blocked(format!(
                    "{summary}\nStopped: {}",
                    error.message
                )))
            }
            _ => unreachable!(),
        };
        if !summary.is_empty() {
            summary.push('\n');
        }
        summary.push_str(&message);
        last = card;
    }
    Ok(match last {
        Some(card) => Outcome::Card(summary, card),
        None => Outcome::Verified(summary),
    })
}

fn run(
    request: Request,
    cancelled: &CancellationToken,
    ticket: Option<crate::daemon::Ticket>,
    reserved: bool,
) -> Result<Outcome> {
    if cancelled.is_cancelled() {
        return Err(Error::new("Remote access changed."));
    }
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
    if let Request::Reading(about) = request {
        let message = actions::report::read(about, &settings)?;
        crate::daemon::inventory::revalidate(&settings.excluded_apps).map_err(Error::new)?;
        return Ok(Outcome::Verified(message));
    }
    let Request::Local(tool, mut args) = request else {
        let card = match request {
            Request::Apps => Card::Apps,
            Request::Displays => Card::Displays,
            Request::NowPlaying => Card::Media { target: None },
            _ => unreachable!(),
        };
        let message = if request == Request::NowPlaying {
            actions::report::read(Report::Playing, &settings)?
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
    let _reservation = if reserved {
        None
    } else {
        Some(reserve(tool, &args)?)
    };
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
            "Open one new tab in Brave",
            "Open one new tab in Brave.",
            "Open a new Brave tab",
            "Please open a blank tab in Brave!",
            "Open 1 tab in Brave",
        ] {
            let request = resolve(text).unwrap().unwrap();
            assert!(matches!(request, Request::Brave(_)), "{text}");
            assert!(request.allowed(Access::default()));
        }
        for text in [
            "open a new tab",
            "open two tabs in Brave",
            "open two new Brave tabs",
            "open a new Brave tab and close it",
            "open a new Brave tab in Chrome",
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
            ("Check connected displays", Request::Displays),
            ("How many screens are connected?", Request::Displays),
            ("Check what’s playing", Request::NowPlaying),
            ("What's currently playing?", Request::NowPlaying),
            ("Check running apps", Request::Apps),
            (
                "What's my uptime on this machine",
                Request::Reading(Report::Uptime),
            ),
            (
                "How much battery do I have left?",
                Request::Reading(Report::Battery),
            ),
            ("How much CPU am I using?", Request::Reading(Report::Cpu)),
            ("Check my RAM usage", Request::Reading(Report::Memory)),
            ("Show me disk space", Request::Reading(Report::Storage)),
            ("Am I online?", Request::Reading(Report::Network)),
        ] {
            assert!(!parse(text).unwrap().allowed(Access::default()));
            assert_eq!(parse(text), Some(expected));
        }
    }

    #[test]
    fn single_controls_do_not_acquire_implicit_targets_or_fallbacks() {
        for text in [
            "Open Spotify and quit Notes",
            "Pause",
            "Pause music",
            "Pause Spotify or Apple Music",
            "Next track",
            "Resume Zoom",
            "Mute microphone",
            "Mute",
            "Volume up in Spotify",
            "Set volume to 50%",
            "Restore it",
            "Split left",
            "Maximize the Finder window",
            "Center Finder on display two",
            "Center Finder and close TextEdit",
            "Split Finder left\nPause Spotify",
            "Open Haste Settings",
            "List windows",
            "Send a message",
            "Approve",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn phone_sequences_preserve_order_targets_and_the_remote_controls_grant() {
        let request = resolve("Please pause Spotify and turn it down a little, then show me what's running on my Mac?").unwrap().unwrap();
        assert!(!request.allowed(Access {
            apps: true,
            intelligence: true,
            ..Default::default()
        }));
        assert!(request.allowed(Access {
            expanded: true,
            ..Default::default()
        }));
        assert_eq!(
            request,
            Request::Sequence(vec![
                Request::Local("media_control", json!({"op":"pause","player":"spotify"})),
                Request::Local("media_control", json!({"op":"quieter","player":"spotify"})),
                Request::Apps,
            ])
        );
        assert_eq!(
            resolve("Could you set Spotify volume to 50, no, thirty percent?").unwrap(),
            Some(Request::Local(
                "media_control",
                json!({"op":{"volume":30},"player":"spotify"})
            ))
        );
        assert_eq!(
            resolve("Could you show me what apps are running on my Mac?").unwrap(),
            Some(Request::Apps)
        );
        assert_eq!(
            resolve("Set speaker volume to 45 percent").unwrap(),
            Request::speakers(Some(45), None)
        );
        for text in [
            "Mute speakers and pause Spotify",
            "Volume down and pause Spotify",
            "List apps and mute speakers",
        ] {
            assert!(
                matches!(resolve(text), Ok(Some(Request::Sequence(_)))),
                "{text}"
            );
        }
    }

    #[test]
    fn a_bad_clause_or_a_missing_target_cannot_escape_to_desktop_intelligence() {
        for text in [
            "What's running on my Mac and close the slow ones?",
            "Please pause Spotify and do something else",
            "Pause Spotify and turn Apple Music down or up",
            "Pause Spotify then open a new tab in Brave",
            "Open Brave and open a new tab in Brave",
            "Pause Spotify, never mind",
            "Pause Spotify or Apple Music",
            "Pause music",
            "Mute",
            "Set volume to 101%",
        ] {
            assert!(resolve(text).is_err(), "{text}");
        }
        for text in [
            "close Safari",
            "Connect GitHub",
            "Install Blender on BruisedPear",
            "Use Oh My Pi to update sign-in across all three repos on BruisedPear",
        ] {
            assert!(matches!(resolve(text), Ok(None)), "{text}");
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
