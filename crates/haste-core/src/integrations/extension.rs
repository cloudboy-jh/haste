//! An explicitly installed, existing-profile tab bridge. No browser launch,
//! remote debugging, or keyboard fallback. A lost reply is never replayed.
use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Instant;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod registration;
#[cfg(windows)]
pub(crate) mod security;
#[cfg(windows)]
mod windows;

const PROTOCOL: u32 = 2;

fn valid_browser(browser: &str) -> bool {
    matches!(browser, "brave" | "chrome")
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

pub fn install(id: &str, browser: &str) -> Result<()> {
    if !valid_id(id) || !valid_browser(browser) {
        return Err(Error::new(
            "expected a 32-letter extension ID (a-p) and brave or chrome",
        ));
    }
    #[cfg(windows)]
    return windows::install(id, browser);
    #[cfg(target_os = "macos")]
    return macos::install(id, browser);
    #[cfg(not(any(windows, target_os = "macos")))]
    Err(Error::new(
        "the Haste tab bridge is not available on this platform",
    ))
}

/// Called before command-line parsing. Standard output is exclusively Chromium's
/// length-prefixed binary channel, including when startup fails.
pub fn host() -> Result<()> {
    #[cfg(windows)]
    return windows::host();
    #[cfg(target_os = "macos")]
    return macos::host();
    #[cfg(not(any(windows, target_os = "macos")))]
    Err(Error::new(
        "the Haste tab bridge is not available on this platform",
    ))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Tab {
    id: u32,
    window_id: u32,
    index: u32,
    active: bool,
    origin: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    id: String,
    requested: u32,
    completed: u32,
    code: String,
    window_id: Option<u32>,
    ids: Vec<u32>,
    #[serde(default)]
    tabs: Vec<Tab>,
}

impl Reply {
    fn matches(&self, id: &str, args: &Value, count: u32) -> bool {
        if self.id != id
            || self.requested != count
            || self.completed > count
            || !matches!(
                self.code.as_str(),
                "ok" | "invalid"
                    | "blocked"
                    | "display"
                    | "ambiguous"
                    | "not_found"
                    | "stale"
                    | "partial"
                    | "uncertain"
                    | "unverified"
            )
        {
            return false;
        }
        if self.completed == 0 {
            return self.code != "ok" && self.ids.is_empty() && self.tabs.is_empty();
        }
        let valid = |id: u32| (1..=i32::MAX as u32).contains(&id);
        if (!args["window_id"].is_null()
            && args["window_id"].as_u64() != self.window_id.map(u64::from))
            || (self.code == "ok" && self.completed != count)
        {
            return false;
        }
        let mut seen = HashSet::new();
        let local = args["op"] == "localhost";
        if local || args["op"] == "list" {
            let mut positions = HashSet::new();
            let mut selected = HashSet::new();
            let mut windows = HashSet::new();
            let verified = self.completed == 1
                && self.ids.is_empty()
                && !self.tabs.is_empty()
                && self.tabs.iter().all(|tab| {
                    windows.insert(tab.window_id);
                    valid(tab.id)
                        && valid(tab.index)
                        && valid(tab.window_id)
                        && seen.insert(tab.id)
                        && positions.insert((tab.window_id, tab.index))
                        && (!tab.active || selected.insert(tab.window_id))
                        && ((!local && tab.origin == "(internal)")
                            || url::Url::parse(&tab.origin).is_ok_and(|url| {
                                matches!(url.scheme(), "http" | "https")
                                    && url.origin().ascii_serialization() == tab.origin
                                    && (!local
                                        || matches!(
                                            url.host_str(),
                                            Some("localhost" | "127.0.0.1" | "[::1]")
                                        ))
                            }))
                });
            return verified
                && (local || windows == selected)
                && if windows.len() == 1 {
                    self.window_id == Some(self.tabs[0].window_id)
                } else {
                    self.window_id.is_none()
                };
        }
        self.window_id.is_some_and(valid)
            && self.tabs.is_empty()
            && self.ids.len() == self.completed as usize
            && self.ids.iter().all(|&id| valid(id) && seen.insert(id))
    }

    fn outcome(&self, op: &str) -> Result<String> {
        let n = self.completed;
        let noun = if n == 1 { "tab" } else { "tabs" };
        let summary = match op {
            "list" | "localhost" => self
                .tabs
                .iter()
                .map(|tab| {
                    format!(
                        "Window {}, tab {}: {}{}",
                        tab.window_id,
                        tab.index,
                        tab.origin,
                        if tab.active { " (selected)" } else { "" }
                    )
                })
                .collect::<Vec<_>>()
                .join(", "),
            "close" => format!("Closed {n} {noun}."),
            "switch" => "Selected the tab in the background window.".into(),
            "reload" => "Reloaded the tab.".into(),
            "back" | "forward" => format!("Navigated {op}."),
            "navigate" => "Opened the address in the background.".into(),
            "reopen" => format!("Reopened {n} closed {noun} by address in the background."),
            "create" => format!("Opened {n} background {noun}."),
            _ => return Err(Error::new("unknown tab operation")),
        };
        Ok(serde_json::json!({ "completed": n, "requested": self.requested, "window_id": self.window_id,
            "ids": self.ids, "tabs": self.tabs, "summary": summary }).to_string())
    }
}

fn failure(code: &str, done: u32, requested: u32) -> Error {
    let reason = match code {
        "invalid" => "invalid tab request",
        "blocked" => "cannot safely change a foreground, private, pinned, audible or last tab",
        "display" => "cannot identify one visible browser window on the requested display",
        "ambiguous" => "multiple browser windows; specify a window or display",
        "not_found" => "no matching tab in the selected window or recent sessions",
        "stale" => "browser window or selection changed before the action",
        "partial" => "tab action only partially verified; not retrying",
        "timeout" => "tab bridge timed out; result unknown, not retrying",
        _ => "could not verify the tab action; not retrying",
    };
    Error::new(format!("{code}: {reason} ({done}/{requested} confirmed)"))
}

#[cfg(not(any(windows, target_os = "macos")))]
async fn exchange(_: &str, _: &[u8]) -> Result<Vec<u8>> {
    Err(Error::new(
        "unavailable: the Haste tab bridge is not available on this platform",
    ))
}
#[cfg(target_os = "macos")]
use macos::exchange;
#[cfg(windows)]
use windows::exchange;

#[cfg(windows)]
fn paired_id(browser: &str) -> Result<Option<String>> {
    registration::read_id(browser)
}

#[cfg(target_os = "macos")]
fn paired_id(browser: &str) -> Result<Option<String>> {
    macos::read_id(browser)
}

fn request_id() -> Result<String> {
    let mut entropy = [0u8; 16];
    getrandom::fill(&mut entropy).map_err(|_| Error::new("could not generate a tab request ID"))?;
    Ok(format!("{:032x}", u128::from_ne_bytes(entropy)))
}

fn envelope(id: &str, command: &Value) -> Result<Vec<u8>> {
    // No `args` field: an outdated extension must refuse the entire command,
    // not ignore selectors introduced in a newer protocol.
    #[derive(Serialize)]
    struct Request<'a> {
        id: &'a str,
        protocol: u32,
        command: &'a Value,
    }
    serde_json::to_vec(&Request {
        id,
        protocol: PROTOCOL,
        command,
    })
    .map_err(|_| Error::new("invalid tab request"))
}

#[cfg(any(windows, target_os = "macos", test))]
fn verified_status(bytes: &[u8], id: &str, browser: &str, extension: &str) -> bool {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Status<'a> {
        protocol: u32,
        id: &'a str,
        browser: &'a str,
        extension_id: &'a str,
    }
    serde_json::from_slice::<Status<'_>>(bytes).is_ok_and(|reply| {
        reply.protocol == PROTOCOL
            && reply.id == id
            && reply.browser == browser
            && reply.extension_id == extension
    })
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) async fn status(browser: &str) -> &'static str {
    let extension = match paired_id(browser) {
        Ok(Some(id)) => id,
        Ok(None) => return "not paired",
        Err(_) => return "registration invalid — pair again",
    };
    let probe = async {
        let id = request_id()?;
        let bytes = envelope(&id, &serde_json::json!({"browser":browser, "op":"status"}))?;
        let response = exchange(browser, &bytes).await?;
        Ok::<_, Error>(verified_status(&response, &id, browser, &extension))
    };
    match tokio::time::timeout(std::time::Duration::from_secs(2), probe).await {
        Ok(Ok(true)) => "connected",
        Ok(Ok(false)) => "incompatible — update and reload",
        Ok(Err(error)) if error.message.starts_with("blocked:") => "paired, busy",
        Ok(Err(_)) => "paired, offline — reload in one profile",
        Err(_) => "paired, not responding",
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(super) async fn status(_: &str) -> &'static str {
    "not available on this platform"
}

#[cfg(target_os = "macos")]
pub(crate) enum BlankResult {
    Verified,
    Blocked(String),
    Unknown,
}

#[cfg(target_os = "macos")]
fn blank_result(bytes: &[u8], id: &str, args: &Value) -> BlankResult {
    let Ok(reply) = serde_json::from_slice::<Reply>(bytes) else {
        return BlankResult::Unknown;
    };
    if !reply.matches(id, args, 1) {
        return BlankResult::Unknown;
    }
    // The worker reports ok only after observing a new inactive about:blank
    // ID in the original window with unchanged selection and focus.
    match (reply.code.as_str(), reply.completed) {
        ("ok", 1) => BlankResult::Verified,
        ("ambiguous", 0) => BlankResult::Blocked("Keep just one visible Brave window open.".into()),
        ("not_found", 0) => BlankResult::Blocked("Open a normal Brave window first.".into()),
        ("invalid", 0) => BlankResult::Blocked("Update and reload Haste Tabs in Brave.".into()),
        ("blocked" | "stale", 0) => {
            BlankResult::Blocked("Cannot safely target this Brave window.".into())
        }
        _ => BlankResult::Unknown,
    }
}

#[cfg(target_os = "macos")]
pub(crate) async fn remote_blank() -> BlankResult {
    let mut stop = match super::browser::extension_access("brave") {
        Ok(stop) => stop,
        Err(e) => return BlankResult::Blocked(e.message),
    };
    let args = serde_json::json!({"browser":"brave", "op":"remote_blank", "count":1});
    let Ok(id) = request_id() else {
        return BlankResult::Blocked("Could not start the tab request.".into());
    };
    let Ok(bytes) = envelope(&id, &args) else {
        return BlankResult::Blocked("Could not prepare the tab request.".into());
    };
    let response = tokio::select! {
        biased;
        _ = stop.changed() => return BlankResult::Unknown,
        response = exchange("brave", &bytes) => response,
    };
    match response {
        Ok(bytes) => blank_result(&bytes, &id, &args),
        Err(e) if e.message.starts_with("unavailable:") || e.message.starts_with("blocked:") => {
            BlankResult::Blocked(e.message)
        }
        Err(_) => BlankResult::Unknown,
    }
}

pub async fn execute(args: &Value) -> Result<String> {
    let start = Instant::now();
    let count = args.get("count").map_or(1, |value| {
        value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or_default()
    });
    let browser = args["browser"].as_str().unwrap_or_default();
    let op = args["op"].as_str().unwrap_or_default();
    let record = |completed, code: &str| {
        crate::storage::events::attempt(
            "extension",
            count,
            completed,
            start.elapsed().as_millis() as u64,
            code,
        )
    };
    if !valid_browser(browser)
        || !(1..=20).contains(&count)
        || !matches!(
            op,
            "create"
                | "list"
                | "localhost"
                | "switch"
                | "close"
                | "navigate"
                | "back"
                | "forward"
                | "reload"
                | "reopen"
        )
    {
        record(0, "invalid");
        return Err(failure("invalid", 0, count));
    }
    let mut stop =
        super::browser::extension_access(browser).inspect_err(|_| record(0, "blocked"))?;
    let id = request_id().inspect_err(|_| record(0, "error"))?;
    let bytes = envelope(&id, args).inspect_err(|_| record(0, "invalid"))?;
    let response = tokio::select! {
        biased;
        _ = stop.changed() => Err(Error::new("Browser disconnected; check the result before repeating.")),
        response = exchange(browser, &bytes) => response,
    }
    .inspect_err(|err| {
        let code = if err.message.starts_with("unavailable:") {
            "unavailable"
        } else if err.message.starts_with("blocked:") {
            "blocked"
        } else if err.message.contains("timed out") {
            "timeout"
        } else {
            "uncertain"
        };
        record(0, code);
    })?;
    let reply = serde_json::from_slice::<Reply>(&response)
        .ok()
        .filter(|reply| reply.matches(&id, args, count))
        .ok_or_else(|| {
            record(0, "unverified");
            failure("unverified", 0, count)
        })?;
    record(reply.completed, &reply.code);
    if reply.code != "ok" {
        return Err(failure(&reply.code, reply.completed, count));
    }
    if browser == "brave" && op == "create" && count == 3 {
        crate::timing::record(crate::timing::Metric::ThreeTabs, start.elapsed());
    }
    reply.outcome(op)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn denies_wildcards_and_malformed_extension_ids() {
        assert!(valid_id("abcdefghijklmnopabcdefghijklmnop"));
        for id in [
            "*",
            "abcdefghijklmnopabcdefghijklmnop/",
            "abcdefghijklmnopabcdefghijklmnoq",
            "abcdefghijklmnopabcdefghijklmno*",
        ] {
            assert!(!valid_id(id));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn remote_blank_requires_correlated_tab_and_window_evidence() {
        let args = json!({"browser":"brave", "op":"remote_blank", "count":1});
        let classify =
            |reply: &Value| blank_result(&serde_json::to_vec(reply).unwrap(), "current", &args);
        let reply = json!({"id":"current", "code":"ok", "requested":1,
            "completed":1, "ids":[42], "window_id":7});
        assert!(matches!(classify(&reply), BlankResult::Verified));
        for (key, invalid) in [
            ("id", json!("old")),
            ("window_id", Value::Null),
            ("window_id", json!(0)),
            ("ids", json!([])),
            ("ids", json!([42, 43])),
            ("ids", json!([0])),
            ("code", json!("unverified")),
            ("completed", json!(0)),
        ] {
            let mut bad = reply.clone();
            bad[key] = invalid;
            assert!(matches!(classify(&bad), BlankResult::Unknown));
        }
        let mut refusal = json!({"id":"current", "code":"ambiguous", "requested":1,
            "completed":0, "ids":[]});
        assert!(matches!(classify(&refusal), BlankResult::Blocked(_)));
        refusal["code"] = json!("uncertain");
        assert!(matches!(classify(&refusal), BlankResult::Unknown));
    }

    #[test]
    fn only_distinct_ids_in_the_requested_window_count() {
        let args = json!({"op":"create", "window_id": 7});
        let mut reply: Reply =
            serde_json::from_value(json!({"id":"current", "code":"ok", "requested":2,
            "completed":2, "ids":[5,6], "window_id":7}))
            .unwrap();
        assert!(reply.matches("current", &args, 2));
        assert!(!reply.matches("stale", &args, 2));
        assert!(!reply.matches("current", &args, 3));
        reply.ids[1] = 5;
        assert!(!reply.matches("current", &args, 2));
        reply.ids.pop();
        reply.completed = 1;
        assert!(!reply.matches("current", &args, 2));
        reply.code = "partial".into();
        assert!(reply.matches("current", &args, 2));
        reply.window_id = Some(8);
        assert!(!reply.matches("current", &args, 2));
    }

    #[test]
    fn listing_cannot_return_a_path_or_an_impostor_loopback_host() {
        let args = json!({"op":"localhost"});
        let mut reply: Reply = serde_json::from_value(json!({"id":"request", "code":"ok", "requested":1,
            "completed":1, "ids":[], "window_id":7, "tabs":[{"origin":"http://[::1]:8888", "window_id":7, "index":1, "active":true, "id":2}]})).unwrap();
        assert!(reply.matches("request", &args, 1));
        for malicious in [
            "http://localhost/private",
            "http://localhost.attacker.test",
            "http://user@localhost",
        ] {
            reply.tabs[0].origin = malicious.into();
            assert!(!reply.matches("request", &args, 1));
        }
    }

    #[test]
    fn status_is_bound_to_the_browser_extension_and_current_challenge() {
        let extension = "abcdefghijklmnopabcdefghijklmnop";
        let response =
            json!({"id":"current","protocol":2,"browser":"chrome","extension_id":extension});
        let bytes = serde_json::to_vec(&response).unwrap();
        assert!(verified_status(&bytes, "current", "chrome", extension));
        assert!(!verified_status(&bytes, "stale", "chrome", extension));
        assert!(!verified_status(&bytes, "current", "brave", extension));
        assert!(!verified_status(
            &bytes,
            "current",
            "chrome",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        ));
    }

    #[test]
    fn listing_verifies_each_window_and_position_and_rejects_replayable_error_codes() {
        let args = json!({"op":"list"});
        let mut reply: Reply = serde_json::from_value(json!({
            "id":"current", "requested":1, "completed":1, "code":"ok", "ids":[],
            "tabs":[
                {"id":1,"window_id":7,"index":1,"active":true,"origin":"https://example.org"},
                {"id":2,"window_id":8,"index":1,"active":true,"origin":"(internal)"}
            ]
        }))
        .unwrap();
        assert!(reply.matches("current", &args, 1));
        assert!(!reply.matches("current", &json!({"op":"list", "window_id":7}), 1));
        reply.window_id = Some(7);
        assert!(!reply.matches("current", &args, 1));
        reply.tabs[1].window_id = 7;
        reply.tabs[1].active = false;
        assert!(!reply.matches("current", &args, 1));
        reply.tabs.clear();
        reply.completed = 0;
        reply.code = "unavailable".into();
        assert!(!reply.matches("current", &args, 1));
    }
}
