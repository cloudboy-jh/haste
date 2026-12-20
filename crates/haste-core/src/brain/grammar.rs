use super::{launch, Direct};
use crate::storage::Settings;
use serde_json::{json, Value};

pub(super) fn request(text: &str) -> &str {
    let mut text = text.trim();
    while let Some(rest) = [
        "please ",
        "please, ",
        "can you ",
        "could you ",
        "would you ",
    ]
    .iter()
    .find_map(|prefix| {
        text.get(..prefix.len())
            .filter(|s| s.eq_ignore_ascii_case(prefix))
            .map(|_| text[prefix.len()..].trim_start())
    }) {
        text = rest;
    }
    text
}

// Only strip speech punctuation outside literal clipboard payloads.
pub(super) fn spoken(text: &str) -> &str {
    let text = text.trim_end_matches(['.', '!', '?']).trim_end();
    if let Some(i) = text.len().checked_sub(" please".len()) {
        if text
            .get(i..)
            .is_some_and(|s| s.eq_ignore_ascii_case(" please"))
        {
            return text[..i].trim_end_matches(',').trim_end();
        }
    }
    text
}

fn clipboard_payload(text: &str) -> Option<&str> {
    for prefix in [
        "copy to clipboard",
        "copy to the clipboard",
        "write to clipboard",
        "write to the clipboard",
        "set clipboard to",
        "set the clipboard to",
    ] {
        if text
            .get(..prefix.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        {
            let rest = &text[prefix.len()..];
            if let Some(value) = rest.strip_prefix([' ', ':']) {
                return Some(value.trim());
            }
        }
    }
    if text
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("copy "))
    {
        let content = text[5..].trim_end_matches(['.', '!', '?']);
        for suffix in [" to clipboard", " to the clipboard", " to my clipboard"] {
            if let Some(i) = content.len().checked_sub(suffix.len()) {
                if content
                    .get(i..)
                    .is_some_and(|s| s.eq_ignore_ascii_case(suffix))
                {
                    return Some(content[..i].trim());
                }
            }
        }
    }
    None
}

// Never turn the contents of a clipboard write into further commands. Only
// separate punctuation followed by whitespace, not delimiters inside URLs.
pub fn split_commands(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text.trim();
    loop {
        if clipboard_payload(request(rest)).is_some() {
            parts.push(rest.to_owned());
            break;
        }
        let separator = rest.match_indices(char::is_whitespace).find_map(|(i, _)| {
            let after = rest[i..].trim_start();
            let before = &rest[..i];
            if before.eq_ignore_ascii_case("please,")
                || after
                    .trim_end_matches(['.', '!', '?'])
                    .eq_ignore_ascii_case("please")
            {
                return None;
            }
            let before = before.strip_suffix([',', ';']).unwrap_or(before);
            for conjunction in ["and then ", "then ", "and "] {
                if after
                    .get(..conjunction.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(conjunction))
                {
                    return Some((before, after[conjunction.len()..].trim_start()));
                }
            }
            (before.len() != i || rest.as_bytes()[i] == b'\n').then_some((before, after))
        });
        let Some((command, tail)) = separator else {
            parts.push(rest.to_owned());
            break;
        };
        parts.push(command.trim_end().to_owned());
        rest = tail;
    }
    parts
}

#[derive(Clone, Copy)]
enum BrowserTarget {
    Default,
    Named(&'static str),
    Unsupported,
}

impl BrowserTarget {
    fn launched(exe: &str) -> Self {
        match exe {
            "msedge.exe" | "firefox.exe" => Self::Unsupported,
            _ => browser_name(exe).map_or(Self::Default, Self::Named),
        }
    }
}

pub(super) fn plan(text: &str) -> Option<Vec<Direct>> {
    let commands = split_commands(text);
    if commands.len() > 20 {
        return None;
    }
    let mut browser = BrowserTarget::Default;
    let mut actions = Vec::with_capacity(commands.len());
    for command in &commands {
        let raw = request(command);
        if let Some(payload) = clipboard_payload(raw) {
            if payload.is_empty() {
                return None;
            }
            actions.push(Direct::Action("clipboard_write", json!({"text":payload})));
            continue;
        }
        let raw = spoken(raw);
        let lower = raw.to_ascii_lowercase();
        if let Some(command) = super::commands::parse(&lower) {
            actions.push(Direct::Local(command));
            continue;
        }
        let (mut phrase, monitor) = super::desktop::monitor_suffix(&lower);
        let mut explicit = false;
        for prep in [" in ", " on ", " using "] {
            if let Some((body, target)) = phrase.rsplit_once(prep) {
                if let Some(name) = browser_name(target) {
                    browser = BrowserTarget::Named(name);
                    explicit = true;
                    phrase = body.trim_end();
                    break;
                }
            }
        }
        if !explicit {
            if let Some((target, editor)) = phrase.rsplit_once(" in ") {
                if matches!(super::desktop::launch_target(target), Some("project"))
                    && launch::application(editor).is_some_and(|(exe, _)| exe == "code.exe")
                {
                    if monitor.is_some() {
                        return None;
                    }
                    actions.push(Direct::Action(
                        "launch_app",
                        json!({"name":"code.exe","project":true}),
                    ));
                    continue;
                }
            }
            if let Some(mut action) = native(phrase) {
                if let Some(selector) = monitor {
                    let Direct::Action("native_action", args) = &mut action else {
                        return None;
                    };
                    args["monitor"] = json!(selector);
                }
                actions.push(action);
                continue;
            }
        }
        let mut args = if let Some(args) = tabs(phrase) {
            args
        } else if let Some((command, destination)) = phrase.split_once(" with ") {
            let mut args = tabs(command)?;
            if args["op"] != "create" {
                return None;
            }
            let original = &raw[phrase.len() - destination.len()..phrase.len()];
            let Direct::Navigate(url) = Direct::isolated(&format!("open {original}"))? else {
                return None;
            };
            args["url"] = json!(url.as_str());
            args
        } else {
            if is_shortcut(phrase) {
                return None;
            }
            let (destination, new_tab) = phrase
                .strip_suffix(" in a new tab")
                .map_or((phrase, false), |s| (s, true));
            let original = &raw[..destination.len()];
            let parsed = Direct::isolated(original);
            if !explicit && !new_tab && parsed.is_none() {
                if let Some(mut action) = super::desktop::named_action(phrase, monitor.is_some()) {
                    match action {
                        Direct::Launch(exe) => browser = BrowserTarget::launched(exe),
                        // Never silently send follow-up tabs to the default
                        // browser after an unrecognized app (e.g. Opera).
                        Direct::Action("launch_app", _) => browser = BrowserTarget::Unsupported,
                        _ => {}
                    }
                    if let Some(selector) = monitor {
                        let Direct::Action("native_action", args) = &mut action else {
                            return None;
                        };
                        args["monitor"] = json!(selector);
                    }
                    actions.push(action);
                    continue;
                }
            }
            let action = parsed.or_else(|| {
                // A URL list may omit the repeated verb: "open a.com and b.com".
                if !matches!(actions.last(), Some(Direct::Action("browser_tabs", args)) if args.get("url").is_some()) { return None; }
                let action = Direct::isolated(&format!("open {original}"))?;
                matches!(action, Direct::Navigate(_)).then_some(action)
            })?;
            match action {
                Direct::Launch(exe) if !explicit && !new_tab && monitor.is_none() => {
                    browser = BrowserTarget::launched(exe);
                    actions.push(Direct::Launch(exe));
                    continue;
                }
                Direct::Navigate(url) => {
                    json!({"op":if new_tab {"create"} else {"navigate"}, "count":1,"url":url.as_str()})
                }
                Direct::Localhost if !new_tab => tab("localhost", 1),
                _ => return None,
            }
        };
        if let Some(selector) = monitor {
            args["monitor"] = json!(selector);
        }
        if matches!(browser, BrowserTarget::Unsupported) {
            return None;
        }
        if let BrowserTarget::Named(name) = browser {
            args["browser"] = json!(name);
            // The authorized session is already open. A separate OS launch could
            // restore an unrelated profile or create an extra window before we
            // even know whether the requested tab operation is possible.
            if matches!(actions.last(), Some(Direct::Launch(exe)) if browser_name(exe) == Some(name))
            {
                actions.pop();
            }
            // A trailing browser qualifies the entire preceding bare URL list.
            if explicit && args.get("url").is_some() {
                for action in actions.iter_mut().rev() {
                    let Direct::Action("browser_tabs", prior) = action else {
                        break;
                    };
                    if prior.get("url").is_none() || prior.get("browser").is_some() {
                        break;
                    }
                    prior["browser"] = json!(name);
                }
            }
        }
        actions.push(Direct::Action("browser_tabs", args));
    }
    let mut defaults = None;
    for action in &mut actions {
        if let Direct::Action("browser_tabs", args) = action {
            if args.get("browser").is_none() {
                let name = defaults.get_or_insert_with(|| Settings::load().browser);
                args["browser"] = json!(browser_name(name)?);
            }
        }
    }
    Some(actions)
}

pub(super) fn browser_name(name: &str) -> Option<&'static str> {
    let name = name
        .strip_prefix("the ")
        .or_else(|| name.strip_prefix("my "))
        .unwrap_or(name);
    let name = name.strip_suffix(" window").unwrap_or(name);
    match launch::application(name)?.0 {
        "brave.exe" => Some("brave"),
        "chrome.exe" => Some("chrome"),
        _ => None,
    }
}

pub(super) fn number(s: &str) -> Option<u8> {
    const CARDINALS: [&str; 20] = [
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
    ];
    if s.bytes().all(|c| c.is_ascii_digit()) {
        s.parse().ok().filter(|n| (1..=20).contains(n))
    } else {
        CARDINALS
            .iter()
            .position(|&word| word == s)
            .map(|i| i as u8 + 1)
    }
}

fn index(s: &str) -> Option<u8> {
    const ORDINALS: [&str; 20] = [
        "first",
        "second",
        "third",
        "fourth",
        "fifth",
        "sixth",
        "seventh",
        "eighth",
        "ninth",
        "tenth",
        "eleventh",
        "twelfth",
        "thirteenth",
        "fourteenth",
        "fifteenth",
        "sixteenth",
        "seventeenth",
        "eighteenth",
        "nineteenth",
        "twentieth",
    ];
    if let Some(i) = ORDINALS.iter().position(|&word| word == s) {
        return Some(i as u8 + 1);
    }
    let (digits, suffix) = s.split_at(s.bytes().take_while(u8::is_ascii_digit).count());
    let n = number(digits)?;
    let expected = match n {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    };
    (suffix == expected).then_some(n)
}

fn tab(op: &str, count: u8) -> Value {
    json!({"op":op,"count":count})
}

fn shortcut(phrase: &str) -> &str {
    [
        "press ",
        "hit ",
        "send shortcut ",
        "use shortcut ",
        "shortcut ",
    ]
    .iter()
    .find_map(|prefix| phrase.strip_prefix(*prefix))
    .unwrap_or(phrase)
}

pub(super) fn is_shortcut(phrase: &str) -> bool {
    shortcut(phrase) != phrase
        || [
            "ctrl+",
            "ctrl ",
            "control ",
            "alt+",
            "alt ",
            "win+",
            "windows key ",
            "shift+",
            "send keys ",
        ]
        .iter()
        .any(|prefix| phrase.starts_with(*prefix))
}

fn tabs(phrase: &str) -> Option<Value> {
    let keys = shortcut(phrase);
    if let Some(n) = keys
        .strip_prefix("ctrl+")
        .or_else(|| keys.strip_prefix("control "))
        .or_else(|| keys.strip_prefix("ctrl "))
        .and_then(number)
    {
        return match n {
            1..=8 => Some(json!({"op":"switch","count":1,"index":n})),
            9 => Some(json!({"op":"switch","count":1,"direction":"last"})),
            _ => None,
        };
    }
    let phrase = match keys {
        "ctrl+t" | "control t" | "ctrl t" => "new tab",
        "ctrl+w" | "control w" | "ctrl w" => "close tab",
        "ctrl+shift+t" | "control shift t" | "ctrl shift t" => "reopen tab",
        "ctrl+tab" | "control tab" | "ctrl tab" => "next tab",
        "ctrl+shift+tab" | "control shift tab" | "ctrl shift tab" => "previous tab",
        "ctrl+r" | "control r" | "ctrl r" | "f5" => "reload",
        "alt+left" | "alt left" => "go back",
        "alt+right" | "alt right" => "go forward",
        _ => phrase,
    };
    match phrase {
        "list tabs" | "list my tabs" | "list all tabs" | "list open tabs" | "show tabs"
        | "show my tabs" | "show open tabs" | "what tabs are open" => return Some(tab("list", 1)),
        "go back" | "back" => return Some(tab("back", 1)),
        "go forward" | "forward" => return Some(tab("forward", 1)),
        "refresh" | "reload" | "refresh page" | "reload page" | "refresh the page"
        | "reload the page" => return Some(tab("reload", 1)),
        "undo close tab" => return Some(tab("reopen", 1)),
        "new tab" => return Some(tab("create", 1)),
        _ => {}
    }
    let (op, target) = if matches!(phrase, "next tab" | "previous tab" | "last tab") {
        ("switch", phrase)
    } else {
        let (verb, rest) = phrase.split_once(' ')?;
        match verb {
            "open" | "start" | "create" | "add" | "make" => ("create", rest),
            "switch" | "go" => ("switch", rest.strip_prefix("to ")?),
            "select" => ("switch", rest),
            "close" => ("close", rest),
            "reopen" | "re-open" | "restore" => ("reopen", rest),
            "reload" | "refresh" => ("reload", rest),
            _ => return None,
        }
    };
    let target = target
        .strip_prefix("the ")
        .or_else(|| target.strip_prefix("my "))
        .unwrap_or(target);
    if op == "reopen" && matches!(target, "last tab" | "closed tab" | "last closed tab") {
        return Some(tab("reopen", 1));
    }
    if op == "close" {
        let count = if target == "last tab" {
            Some(1)
        } else {
            target
                .strip_prefix("last ")
                .and_then(|s| s.strip_suffix(" tabs"))
                .and_then(number)
        };
        if let Some(count) = count {
            return Some(json!({"op":"close","count":count,"direction":"last"}));
        }
    }
    if op == "switch" {
        if let Some(direction @ ("next" | "previous" | "last")) = target.strip_suffix(" tab") {
            return Some(json!({"op":op,"count":1,"direction":direction}));
        }
    }
    if matches!(op, "switch" | "close" | "reload") {
        let position = if let Some(n) = target.strip_prefix("tab ") {
            number(n.strip_prefix("number ").unwrap_or(n))
        } else {
            target.strip_suffix(" tab").and_then(index)
        };
        if let Some(i) = position {
            return Some(json!({"op":op,"count":1,"index":i}));
        }
        if op == "switch" {
            return None;
        }
        if matches!(target, "this tab" | "current tab" | "active tab") {
            return Some(tab(op, 1));
        }
    }
    let plural = target.ends_with("tabs");
    let stem = target.strip_suffix(if plural { "tabs" } else { "tab" })?;
    let mut quantity = if stem.is_empty() {
        ""
    } else {
        stem.strip_suffix(' ')?
    };
    if op == "create" {
        quantity = [" new", " blank", " fresh"]
            .iter()
            .find_map(|suffix| quantity.strip_suffix(suffix))
            .unwrap_or(quantity);
        if !plural && matches!(quantity, "a" | "new" | "blank" | "fresh") {
            quantity = "";
        }
    }
    if quantity.is_empty() && !plural {
        return Some(tab(op, 1));
    }
    let count = number(quantity)?;
    ((plural || count == 1) && (op != "reload" || count == 1)).then(|| tab(op, count))
}

fn native(phrase: &str) -> Option<Direct> {
    let action = |args| Some(Direct::Action("native_action", args));
    match phrase {
        "read clipboard"
        | "read the clipboard"
        | "read my clipboard"
        | "show clipboard"
        | "what's on my clipboard"
        | "what is on my clipboard" => return Some(Direct::Action("clipboard_read", json!({}))),
        "inspect window" | "inspect this window" | "inspect the current window" => {
            return action(json!({"op":"inspect"}))
        }
        "minimize" | "minimize window" | "minimize this window" | "minimize the current window" => {
            return action(json!({"op":"minimize"}))
        }
        _ => {}
    }
    let keys = match shortcut(phrase) {
        "ctrl+s" | "control s" | "ctrl s" | "save document" => "ctrl+s",
        "ctrl+f" | "control f" | "ctrl f" => "ctrl+f",
        "ctrl+z" | "control z" | "ctrl z" | "undo" => "ctrl+z",
        "ctrl+y" | "control y" | "ctrl y" | "redo" => "ctrl+y",
        "ctrl+a" | "control a" | "ctrl a" | "select all" => "ctrl+a",
        _ => return None,
    };
    action(json!({"op":"shortcut","keys":keys}))
}
