//! Parse only the spoken structure here. Installed apps and Git remotes are
//! resolved on a blocking worker, never on the hotkey or UI thread.
use super::grammar::{browser_name, number, request, split_commands, spoken};
use super::{launch, Direct};
use crate::error::{Error, Result};
use serde_json::json;

#[derive(Debug)]
pub(crate) enum Plan {
    Steps(Vec<Direct>),
    Apps(Vec<String>),
    Repositories {
        names: Vec<String>,
        browser: Option<&'static str>,
        monitor: Option<String>,
    },
}

pub(super) fn monitor_suffix(phrase: &str) -> (&str, Option<&str>) {
    let moving = [
        "bring ", "brings ", "move ", "moves ", "pull ", "pulls ", "show ", "shows ",
    ]
    .iter()
    .any(|prefix| phrase.starts_with(prefix));
    if moving {
        if let Some(body) = phrase.strip_suffix(" here") {
            return (body, Some("this"));
        }
    }
    location_suffix(phrase, moving)
}

pub(super) fn location_suffix(phrase: &str, moving: bool) -> (&str, Option<&str>) {
    let Some((body, location)) = phrase
        .rsplit_once(" on ")
        .into_iter()
        .chain(moving.then(|| phrase.rsplit_once(" to ")).flatten())
        .chain(phrase.rsplit_once(" of ").filter(|(body, location)| {
            [" side", " half", " quarter", " corner"]
                .iter()
                .any(|s| body.ends_with(s))
                && [" monitor", " display", " screen"]
                    .iter()
                    .any(|s| location.ends_with(s))
        }))
        .max_by_key(|(body, _)| body.len())
    else {
        return (phrase, None);
    };
    let location = location
        .strip_prefix("my ")
        .or_else(|| location.strip_prefix("the "))
        .unwrap_or(location);
    let selector = [" monitor", " display", " screen"]
        .iter()
        .find_map(|suffix| location.strip_suffix(suffix))
        .unwrap_or(location);
    let ordinal = matches!(
        selector,
        "first" | "1st" | "second" | "2nd" | "third" | "3rd" | "fourth" | "4th"
    );
    match selector {
        "left" | "right" | "this" | "other" | "primary" | "top" | "bottom" | "current" | "main" => {
            (body, Some(selector))
        }
        _ if ordinal && selector != location => (body, Some(selector)),
        _ if ["display ", "monitor ", "screen "].iter().any(|prefix| {
            selector
                .strip_prefix(prefix)
                .is_some_and(|n| number(n.strip_prefix('#').unwrap_or(n)).is_some())
        }) =>
        {
            (body, Some(selector))
        }
        _ => (phrase, None),
    }
}

pub(super) fn clean_app_label(raw: &str) -> &str {
    let mut name = raw.trim();
    if let Some(rest) = name.strip_suffix(" back") {
        name = rest.trim_end();
    }
    let name = name
        .strip_prefix("my ")
        .or_else(|| name.strip_prefix("the "))
        .unwrap_or(name);
    let name = name
        .strip_suffix(" window")
        .or_else(|| name.strip_suffix(" app"))
        .unwrap_or(name);
    name.trim()
}

// None means invalid. A valid implicit target stays unbound until dispatch
// checks the window captured when the user pressed the shortcut.
pub(super) fn window_label(raw: &str) -> Option<Option<&str>> {
    let raw = raw.trim();
    let name = clean_app_label(raw.strip_suffix(" over").unwrap_or(raw));
    match name {
        "" | "app" | "window" | "this" | "that" | "current" | "active" | "it" => Some(None),
        _ if name.split_whitespace().any(|w| {
            matches!(
                w,
                "this"
                    | "that"
                    | "current"
                    | "active"
                    | "it"
                    | "left"
                    | "right"
                    | "top"
                    | "bottom"
                    | "other"
                    | "instead"
                    | "never"
                    | "dont"
                    | "unless"
                    | "both"
            )
        }) =>
        {
            None
        }
        _ if name.ends_with(" one") => None,
        _ if name == "copy" || application_name(name) => Some(Some(name)),
        _ => None,
    }
}

pub(super) fn launch_target(text: &str) -> Option<&str> {
    [
        "open up ",
        "open ",
        "opens ",
        "launch ",
        "launches ",
        "start ",
        "starts ",
        "pull up ",
        "pulls up ",
        "bring up ",
        "brings up ",
        "show ",
        "shows ",
    ]
    .iter()
    .find_map(|prefix| text.strip_prefix(prefix))
    .map(clean_app_label)
}

pub(crate) fn application_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name.split_whitespace().count() <= 6
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '+' | '_' | '&' | '(' | ')'))
        && !name.split_whitespace().any(|word| {
            matches!(
                word,
                "tab"
                    | "tabs"
                    | "then"
                    | "no"
                    | "actually"
                    | "sorry"
                    | "wait"
                    | "cancel"
                    | "instead"
                    | "unless"
                    | "never"
                    | "dont"
                    | "them"
                    | "ones"
                    | "others"
                    | "everything"
                    | "both"
                    | "all"
                    | "those"
                    | "these"
                    | "apps"
                    | "applications"
                    | "running"
                    | "what"
                    | "which"
                    | "whats"
                    | "and"
                    | "or"
                    | "except"
                    | "without"
                    | "not"
                    | "with"
                    | "from"
                    | "using"
                    | "on"
                    | "in"
                    | "window"
                    | "windows"
                    | "screen"
                    | "monitor"
                    | "display"
                    | "repo"
                    | "repos"
                    | "repository"
                    | "repositories"
                    | "clipboard"
                    | "project"
                    | "projects"
            )
        })
        && !matches!(
            name.split_whitespace().next(),
            Some(
                "open"
                    | "run"
                    | "launch"
                    | "start"
                    | "delete"
                    | "remove"
                    | "close"
                    | "quit"
                    | "minimise"
                    | "type"
                    | "send"
                    | "press"
                    | "check"
                    | "read"
                    | "show"
                    | "make"
                    | "create"
                    | "switch"
                    | "play"
                    | "pause"
                    | "stop"
                    | "search"
                    | "minimize"
                    | "install"
                    | "uninstall"
                    | "kill"
                    | "do"
                    | "don't"
                    | "go"
                    | "focus"
                    | "inspect"
                    | "reload"
                    | "refresh"
                    | "back"
                    | "forward"
                    | "undo"
                    | "redo"
                    | "resume"
                    | "mute"
                    | "unmute"
                    | "lower"
                    | "raise"
                    | "turn"
                    | "set"
                    | "volume"
                    | "skip"
                    | "next"
                    | "previous"
                    | "list"
                    | "tell"
                    | "split"
                    | "maximize"
                    | "center"
                    | "move"
                    | "copy"
                    | "paste"
            )
        )
}

fn repositories(body: &str, monitor: Option<&str>) -> Result<Option<Plan>> {
    let Some(mut body) = launch_target(body) else {
        return Ok(None);
    };
    let mut browser = None;
    if let Some((before, app)) = body.rsplit_once(" in ") {
        if let Some(name) = browser_name(app) {
            browser = Some(name);
            body = before;
        }
    }
    let (subject, quantity) = match body.rsplit_once(" in ") {
        Some((subject, quantity)) if quantity.ends_with("tab") || quantity.ends_with("tabs") => {
            (subject, Some(quantity))
        }
        _ => (body, None),
    };
    let subject = subject
        .strip_suffix(" pages")
        .or_else(|| subject.strip_suffix(" page"))
        .unwrap_or(subject);
    let Some(names) = [" repositories", " repository", " repos", " repo"]
        .iter()
        .find_map(|suffix| subject.strip_suffix(suffix))
    else {
        return Ok(None);
    };
    let names = names
        .strip_prefix("the ")
        .or_else(|| names.strip_prefix("my "))
        .unwrap_or(names);
    let names = split_commands(names);
    if !(1..=20).contains(&names.len())
        || names
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 96 || s.contains(['/', '\\', ':', '@', ';']))
    {
        return Err(Error::new(
            "Name each repository before asking for its page.",
        ));
    }
    if let Some(text) = quantity {
        let expected = match text {
            "a new tab" | "a tab" => Some(1),
            "new tabs" => Some(names.len() as u8),
            _ => text
                .strip_suffix("tabs")
                .or_else(|| text.strip_suffix("tab"))
                .map(str::trim_end)
                .and_then(|n| number(n.strip_suffix(" new").unwrap_or(n))),
        };
        if expected.map(usize::from) != Some(names.len()) {
            return Err(Error::new("Specify one new tab for each named repository."));
        }
    }
    Ok(Some(Plan::Repositories {
        names,
        browser,
        monitor: monitor.map(str::to_owned),
    }))
}

pub(super) fn local_start(lower: &str) -> bool {
    let first = lower.split_whitespace().next().unwrap_or_default();
    super::grammar::is_shortcut(lower)
        || launch_target(lower).is_some() && !matches!(first, "show" | "shows")
        || matches!(
            first,
            "move"
                | "bring"
                | "pull"
                | "minimize"
                | "minimise"
                | "close"
                | "quit"
                | "focus"
                | "copy"
                | "reopen"
                | "re-open"
                | "pause"
                | "resume"
                | "mute"
                | "unmute"
                | "volume"
        )
        || (matches!(
            first,
            "add"
                | "create"
                | "make"
                | "find"
                | "locate"
                | "look"
                | "switch"
                | "restore"
                | "select"
                | "list"
                | "reload"
                | "refresh"
        ) && lower
            .split_whitespace()
            .any(|s| matches!(s, "tab" | "tabs")))
        || (matches!(
            first,
            "what" | "what's" | "what’s" | "whats" | "which" | "show" | "list" | "tell"
        ) && lower
            .split_whitespace()
            .any(|s| matches!(s, "apps" | "applications" | "running")))
}

impl Plan {
    pub(crate) fn parse(text: &str) -> Result<Option<Self>> {
        let text = super::corrected(text)?;
        let text = text.as_ref();
        let lower = spoken(request(text)).to_ascii_lowercase();
        let (body, monitor) = monitor_suffix(&lower);
        if let Some(projects) = repositories(body, monitor)? {
            return Ok(Some(projects));
        }
        let parts = super::command_parts(text)?;
        // Coordinate lists may omit the repeated launch verb.
        if launch_target(&lower).is_some()
            && (lower.contains(" and ") || lower.contains(", "))
            && !lower.contains(" then ")
            && !lower.contains(';')
        {
            let mut names = Vec::new();
            for part in &parts {
                let part = spoken(request(part)).to_ascii_lowercase();
                let name = launch_target(&part).unwrap_or(&part);
                if !application_name(name)
                    || super::commands::parse(&part).is_some()
                    || super::commands::settings_page(name).is_some()
                    || matches!(name, "github" | "git hub" | "localhost" | "local host")
                {
                    names.clear();
                    break;
                }
                names.push(name.to_owned());
            }
            if names.len() > 12 {
                return Err(Error::new("Open at most twelve applications at once."));
            }
            if names.len() > 1 {
                return Ok(Some(Self::Apps(names)));
            }
        }
        if let Some(actions) = super::grammar::plan_parts(&parts) {
            return Ok(Some(Self::Steps(actions)));
        }
        if let Some(actions) = super::intent::infer(&lower) {
            return Ok(Some(Self::Steps(actions)));
        }
        // An explicit observation following a valid navigation needs the
        // planner. Give it the entire task; don't execute the prefix locally.
        if let Some((navigation, review)) = lower
            .split_once(" and then ")
            .or_else(|| lower.split_once(" and "))
        {
            if ["check ", "explain ", "summarize ", "inspect ", "diagnose "]
                .iter().any(|verb| review.starts_with(verb))
                && !review.contains([';', '\n', ','])
                && !review.contains(" then ")
                && !review.contains(" and ")
                && !review.contains("clipboard")
                && Direct::plan(navigation).is_some_and(|steps| matches!(steps.as_slice(),
                    [Direct::Action("browser_tabs", args)] if args["op"] == "navigate" && args["url"].is_string()))
            {
                return Ok(None);
            }
        }
        // Don't escalate malformed local commands to a planner that might
        // reinterpret a count or execute only the recognized prefix.
        let local = local_start(&lower)
            || parts.len() > 1
                && parts.iter().any(|part| {
                    let phrase = spoken(request(part)).to_ascii_lowercase();
                    local_start(&phrase)
                        || super::commands::clarification(&phrase).is_some()
                        || super::grammar::plan_parts(std::slice::from_ref(part)).is_some()
                });
        if let Some(reason) = super::commands::clarification(&lower) {
            return Err(Error::new(reason));
        }
        if local || super::intent::needs_clarification(&lower) {
            return Err(Error::new(
                "I couldn't tell which action and target you meant. Nothing ran. Try one command at a time.",
            ));
        }
        Ok(None)
    }
}

pub(super) fn named_action(phrase: &str, has_monitor: bool) -> Option<Direct> {
    if has_monitor {
        if let Some(name) = [
            "pull up ",
            "pulls up ",
            "bring up ",
            "brings up ",
            "bring ",
            "brings ",
            "move ",
            "moves ",
            "pull ",
            "pulls ",
            "show ",
            "shows ",
        ]
        .iter()
        .find_map(|prefix| phrase.strip_prefix(prefix))
        {
            return window_action("move", name);
        }
    }
    if let Some((verb, target)) = phrase.split_once(' ') {
        match verb {
            "minimize" | "minimizes" | "minimise" | "minimises" => {
                return window_action("minimize", target);
            }
            "close" => return window_action("close", target),
            "quit" if !has_monitor && target != "window" && !target.ends_with(" window") => {
                return window_action("quit", target);
            }
            _ => {}
        }
    }
    let name = launch_target(phrase)?;
    if let Some((exe, _)) = launch::application(name) {
        return Some(Direct::Launch(exe));
    }
    application_name(name).then(|| Direct::Action("launch_app", json!({"name":name})))
}

fn window_action(op: &str, raw: &str) -> Option<Direct> {
    let mut args = json!({"op":op});
    if let Some(name) = window_label(raw)? {
        args["application"] = json!(name);
    }
    Some(Direct::Action("native_action", args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_launches_and_ordered_work_are_distinct() {
        for (text, expected) in [
            ("Open Spotify and Steam.", vec!["spotify", "steam"]),
            (
                "Launch Discord, Slack and Brave",
                vec!["discord", "slack", "brave"],
            ),
            ("Open Steam and open Spotify", vec!["steam", "spotify"]),
        ] {
            let Some(Plan::Apps(names)) = Plan::parse(text).unwrap() else {
                panic!("{text}")
            };
            assert_eq!(names, expected);
        }
        let Some(Plan::Steps(actions)) = Plan::parse("open Spotify then open Steam").unwrap()
        else {
            panic!("expected ordered actions")
        };
        assert_eq!(actions.len(), 2);
        let Some(Plan::Steps(actions)) =
            Plan::parse("Open Brave and create three new tabs").unwrap()
        else {
            panic!("expected browser operation")
        };
        assert!(
            matches!(actions.as_slice(), [Direct::Action("browser_tabs", args)]
            if args["browser"] == "brave" && args["count"] == 3)
        );
        for text in [
            "Open Spotify and delete my files",
            "open Spotify and run calc.exe",
            "open Spotify and not Steam",
        ] {
            assert!(Plan::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn project_pages_are_not_apps_or_search_terms() {
        for quantity in ["2", "two"] {
            let query = format!("Open the Compi and Haste repo pages in {quantity} new tabs");
            let Some(Plan::Repositories { names, .. }) = Plan::parse(&query).unwrap() else {
                panic!()
            };
            assert_eq!(names, ["compi", "haste"]);
        }
        assert!(Plan::parse("Open Compi and Haste repo pages in three new tabs").is_err());
    }

    #[test]
    fn closing_a_window_is_not_quitting_an_app_or_closing_a_tab() {
        for (phrase, op, app) in [
            ("Close Spotify", "close", Some("spotify")),
            ("Close the Spotify window", "close", Some("spotify")),
            ("Close this window", "close", None),
            ("Quit Spotify", "quit", Some("spotify")),
            ("Quit the current app", "quit", None),
            ("Minimise the active window", "minimize", None),
        ] {
            let Some(Plan::Steps(steps)) = Plan::parse(phrase).unwrap() else {
                panic!("{phrase}")
            };
            let [step] = &steps[..] else {
                panic!("{phrase}")
            };
            let (tool, args) = step.call();
            assert_eq!(tool, "native_action", "{phrase}");
            assert_eq!(args["op"], op, "{phrase}");
            assert_eq!(args["application"].as_str(), app, "{phrase}");
        }
        for phrase in [
            "quit",
            "close",
            "quit this window",
            "quit Spotify on display two",
            "close Spotify or Steam",
            "close all tabs",
        ] {
            assert!(Plan::parse(phrase).is_err(), "{phrase}");
        }
    }

    #[test]
    fn keep_monitor_constraints_on_the_exact_action() {
        for (text, monitor) in [
            ("Bring Spotify to this monitor", "this"),
            ("Move the Spotify window to display 1.", "display 1"),
            ("Bring Spotify here", "this"),
        ] {
            let plan = Direct::plan(text).unwrap();
            assert_eq!(plan.len(), 1);
            assert_eq!(
                plan[0].call().1,
                json!({"op":"move","application":"spotify","monitor":monitor})
            );
        }
        let plan = Direct::plan("Open three tabs in the Brave window on my left monitor.").unwrap();
        assert_eq!(
            plan[0].call().1,
            json!({"op":"create","count":3,"browser":"brave","monitor":"left"})
        );
        let plan = Direct::plan("Minimize Spotify on the other display").unwrap();
        assert_eq!(
            plan[0].call().1,
            json!({"op":"minimize","application":"spotify","monitor":"other"})
        );
        let plan = Direct::plan("Minimize Spotify on display 2").unwrap();
        assert_eq!(plan[0].call().1["monitor"], "display 2");
    }

    #[test]
    fn pull_up_and_show_app_windows_route_directly() {
        for text in [
            "Pull up my Spotify window",
            "Show the Spotify window",
            "Bring up Spotify",
            "Show Steam",
        ] {
            let plan = Direct::plan(text).unwrap();
            assert_eq!(plan.len(), 1, "{text}");
            assert_eq!(plan[0].call().0, "launch_app", "{text}");
        }
        for (text, monitor) in [
            ("Moves Spotify to this monitor", "this"),
            ("Pull up my Spotify window on this monitor", "this"),
            ("Pull Spotify here", "this"),
            ("Move Spotify to display two", "display two"),
            ("Move Spotify back to my other monitor", "other"),
            ("Move Spotify to the second monitor", "second"),
        ] {
            let plan = Direct::plan(text).unwrap();
            assert_eq!(
                plan[0].call(),
                (
                    "native_action",
                    json!({"op":"move","application":"spotify","monitor":monitor})
                ),
                "{text}"
            );
        }
    }
}
