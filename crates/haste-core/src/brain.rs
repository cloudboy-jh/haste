//! Validate the entire instruction before returning any executable actions.
mod desktop;
#[cfg(target_os = "macos")]
pub(crate) use desktop::application_name;
pub(crate) use desktop::Plan;
mod grammar;
mod intent;
mod questions;
mod speech;
pub(crate) use grammar::request;
#[cfg(target_os = "macos")]
pub(crate) use grammar::spoken;
pub(crate) use questions::{battery_level, local_answer, local_question};
pub(crate) use speech::{command_parts, corrected};
pub(crate) mod local;
pub use grammar::split_commands;
mod commands;
#[cfg(test)]
mod plan_tests;
use crate::actions::launch;
use crate::error::{Error, Result};
#[cfg(target_os = "macos")]
pub(crate) use commands::playback;
pub(crate) use commands::Command;
pub(crate) use commands::{measurement, report, task_status, Layout, Media, Report};
use serde_json::{json, Value};
use url::Url;

#[derive(Debug)]
pub(crate) enum Direct {
    Local(Command),
    Launch(&'static str),
    Navigate(Url),
    Localhost,
    Action(&'static str, Value),
}

/// Only a request that is neither a local command nor a malformed one can
/// reach the planner. Skills and isolated browser commands obey the same rule.
pub(crate) fn understand(text: &str, isolated: Option<&str>) -> Result<Option<Plan>> {
    if let Some(text) = isolated {
        if let Some(action) = Direct::parse(text) {
            return Ok(Some(Plan::Steps(vec![action])));
        }
        return match Plan::parse(text) {
            Ok(None) => Ok(None),
            _ => Err(Error::new(
                "That command isn't available in an isolated browser.",
            )),
        };
    }
    let Some(commands) = crate::skills::expand(text)? else {
        return Plan::parse(text);
    };
    let mut steps = Vec::with_capacity(commands.len());
    for command in commands {
        steps.extend(
            Direct::plan(&command)
                .ok_or_else(|| Error::new("The workflow contains an unsupported action."))?,
        );
    }
    if steps.is_empty() {
        return Err(Error::new("The workflow has no actions."));
    }
    Ok(Some(Plan::Steps(steps)))
}

/// The whole request is something Haste can run without a planner.
pub(crate) fn known(text: &str) -> bool {
    local_question(text)
        || speech::task_request(text)
        || matches!(understand(text, None), Ok(Some(_)))
}

impl Direct {
    pub fn plan(text: &str) -> Option<Vec<Self>> {
        grammar::plan(text)
    }

    // An explicitly isolated request must never mutate the user's normal session.
    pub fn parse(text: &str) -> Option<Self> {
        match Self::isolated(grammar::request(text))? {
            action @ (Self::Navigate(_) | Self::Localhost) => Some(action),
            _ => None,
        }
    }

    fn isolated(text: &str) -> Option<Self> {
        let text = grammar::spoken(text);
        let lower = text.to_ascii_lowercase();
        let request = lower.as_str();
        if ["find ", "locate ", "look for "]
            .iter()
            .find_map(|verb| request.strip_prefix(verb))
            .is_some_and(|target| {
                let target = target
                    .strip_prefix("my ")
                    .or_else(|| target.strip_prefix("the "))
                    .unwrap_or(target);
                matches!(target, "localhost tab" | "local host tab")
            })
        {
            return Some(Self::Localhost);
        }
        let name = ["open ", "launch ", "start ", "go to ", "navigate to "]
            .into_iter()
            .find_map(|prefix| request.strip_prefix(prefix))?
            .trim_start();
        if let Some((exe, _)) = launch::application(name) {
            return Some(Self::Launch(exe));
        }
        let destination = match name {
            "github" | "git hub" => "https://github.com/",
            "localhost" | "local host" => "http://localhost/",
            _ if !name.contains(char::is_whitespace) => &text[text.len() - name.len()..],
            _ => return None,
        };
        let url = if name.starts_with("localhost:") || name.starts_with("127.0.0.1:") {
            Url::parse(&format!("http://{destination}")).ok()?
        } else if !destination.contains("://")
            && name
                .split('/')
                .next()?
                .rsplit_once('.')
                .is_some_and(|(_, suffix)| {
                    matches!(
                        suffix,
                        "com" | "org" | "net" | "dev" | "io" | "app" | "ai" | "co" | "edu" | "gov"
                    )
                })
        {
            Url::parse(&format!("https://{destination}")).ok()?
        } else {
            Url::parse(destination).ok()?
        };
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return None;
        }
        let host = url.host_str()?;
        if host != "localhost" && !host.contains('.') && host != "[::1]" {
            return None;
        }
        Some(Self::Navigate(url))
    }

    pub fn call(&self) -> (&'static str, Value) {
        match self {
            Self::Local(command) => command.call(),
            Self::Launch(exe) => ("launch_app", json!({"name":exe})),
            Self::Navigate(url) => ("cdp_navigate", json!({"url":url.as_str()})),
            Self::Localhost => ("cdp_tabs", json!({})),
            Self::Action(tool, args) => (tool, args.clone()),
        }
    }

    pub fn summary(&self, result: &str) -> Result<String> {
        if matches!(
            self,
            Self::Local(_) | Self::Launch(..) | Self::Action("launch_app", _)
        ) {
            return Ok(result.to_owned());
        }
        if let Self::Action(tool, args) = self {
            match *tool {
                "clipboard_read" => return Ok(result.to_owned()),
                "clipboard_write" => return Ok("Copied to the clipboard.".into()),
                _ => {}
            }
            let data: Value = serde_json::from_str(result)
                .map_err(|_| Error::new("Could not verify the action result."))?;
            let expected = args["count"].as_u64().unwrap_or(1);
            if data["requested"].as_u64() != Some(expected)
                || data["completed"].as_u64() != Some(expected)
            {
                return Err(Error::new(format!(
                    "Confirmed {} of {expected} actions.",
                    data["completed"].as_u64().unwrap_or(0)
                )));
            }
            return data["summary"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .ok_or_else(|| Error::new("The action returned no summary."));
        }
        let data: Value = serde_json::from_str(result)
            .map_err(|_| Error::new("Could not verify the browser result."))?;
        if matches!(self, Self::Navigate(_)) {
            let url = data["url"].as_str().and_then(|s| Url::parse(s).ok());
            let host = url
                .as_ref()
                .and_then(Url::host_str)
                .ok_or_else(|| Error::new("Could not verify the opened page."))?;
            return Ok(format!("Opened {host}."));
        }
        let mut found = Vec::new();
        for tab in data.as_array().into_iter().flatten() {
            let Some(url) = tab["url"].as_str().and_then(|s| Url::parse(s).ok()) else {
                continue;
            };
            if matches!(url.scheme(), "http" | "https")
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
            {
                found.push(url.origin().ascii_serialization());
            }
        }
        if found.is_empty() {
            return Err(Error::new(
                "No localhost tab found in the connected browser.",
            ));
        }
        Ok(format!("Found {}", found.join(", ")))
    }
}

pub(crate) fn activity(name: &str, args: &Value) -> String {
    let label = match name {
        "haste_settings" => "Showing Haste settings…",
        "desktop_report" => "Checking your desktop…",
        "media_control" => "Adjusting playback…",
        "arrange_window" => "Arranging the window…",
        "launch_app" if args["project"] == true => "Opening the project in VS Code…",
        "launch_app" => {
            if let Some(exe) = args["name"].as_str() {
                return format!("Opening {}…", exe.trim_end_matches(".exe"));
            }
            "Opening app…"
        }
        "browser_tabs" => match args["op"].as_str() {
            Some("create") => match args["count"].as_u64() {
                Some(1) => "Opening a browser tab…",
                Some(count) => return format!("Opening {count} browser tabs…"),
                None => "Opening browser tabs…",
            },
            Some("close") => "Closing browser tabs…",
            Some("switch") => "Switching tabs…",
            Some("reload") => "Reloading the page…",
            Some("navigate" | "back" | "forward") => "Navigating…",
            Some("reopen") => "Reopening a tab…",
            Some("localhost") => "Finding the localhost tab…",
            _ => "Checking browser tabs…",
        },
        "clipboard_read" => "Reading the clipboard…",
        "clipboard_write" => "Copying to the clipboard…",
        "native_action" if args["op"] == "move" => "Moving the window…",
        "native_action" if args["op"] == "minimize" => "Minimizing the window…",
        "native_action" if args["op"] == "close" => "Closing the window…",
        "native_action" if args["op"] == "quit" => "Quitting the app…",
        "native_action" => "Checking the window control…",
        "cdp_tabs" => "Checking browser tabs…",
        "cdp_navigate" => {
            if let Some(url) = args["url"].as_str().and_then(|s| Url::parse(s).ok()) {
                if let Some(host) = url.host_str() {
                    return format!("Opening {host}…");
                }
            }
            "Opening page…"
        }
        "cdp_logs" => "Checking console and network logs…",
        "cdp_snapshot" | "get_browser_state" => "Reading page…",
        "cdp_screenshot" => "Capturing page…",
        "cdp_eval" => "Running approved page script…",
        "compi_list_threads" => "Checking Compi sessions…",
        "compi_send_message" => "Sending update to Compi…",
        "list_apps" | "list_windows" => "Finding the window…",
        "get_window_state" | "get_accessibility_tree" => "Reading window controls…",
        "verify_state" => "Checking the result…",
        "type_text" | "set_value" | "cdp_type" | "browser_type" => "Filling in the field…",
        "scroll" => "Scrolling…",
        "click" | "double_click" | "right_click" | "cdp_click" | "browser_click" => {
            "Selecting a control…"
        }
        _ => "Working in the background…",
    };
    label.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_commands_preserve_urls_and_leave_compound_tasks_to_the_planner() {
        assert_eq!(
            Direct::parse("Please open GitHub.").unwrap().call().1["url"],
            "https://github.com/"
        );
        assert_eq!(
            Direct::parse("Open localhost:3000/CamelCase")
                .unwrap()
                .call()
                .1["url"],
            "http://localhost:3000/CamelCase"
        );
        for request in [
            "Open Brave and delete the tab",
            "open GitHub and check my PRs",
            "open javascript:alert(1)",
            "open file:///a.txt",
            "open https://me@example.org",
            "open secrets.json",
            "open anything.exe",
            "open three tabs in Brave",
            "open Spotify",
        ] {
            assert!(Direct::parse(request).is_none(), "{request}");
        }
    }
    #[test]
    fn tab_search_matches_loopback_hosts_not_paths_or_suffixes() {
        let search = Direct::parse("Find my localhost tab").unwrap();
        assert!(search
            .summary(r#"[{"url":"https://localhost.example.com/localhost"}]"#)
            .is_err());
        assert_eq!(
            search
                .summary(r#"[{"url":"http://localhost:3000/?secret=abc"}]"#)
                .unwrap(),
            "Found http://localhost:3000"
        );
    }
}
