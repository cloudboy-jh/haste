use super::{display::Layout, unavailable, Attempt, Op, Request, Socket};
use crate::error::{Error, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use url::Url;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tab {
    target_id: String,
    #[serde(default)]
    browser_context_id: String,
    #[serde(rename = "type")]
    kind: String,
    url: String,
    embedder_data: Option<Strip>,
}

// Recent Chromium builds publish strip metadata on `tab` targets. It is not
// part of the stable protocol; never substitute enumeration order or focus.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Strip {
    tab_strip_index: Option<u32>,
    tab_active: Option<bool>,
}

struct Window {
    id: i32,
    tabs: Vec<Tab>,
    tab_windows: std::collections::HashMap<String, i32>,
    strict_window: bool,
}

impl Window {
    fn context(&self) -> &str {
        self.tabs
            .first()
            .map_or("", |tab| tab.browser_context_id.as_str())
    }

    fn contains(&self, id: &str) -> bool {
        self.tabs.iter().any(|tab| tab.target_id == id)
    }

    fn window_of(&self, id: &str) -> Option<i32> {
        self.tab_windows.get(id).copied().or_else(|| {
            self.contains(id).then_some(self.id)
        })
    }

    fn active(&self) -> Option<&str> {
        self.active_in(self.id)
    }

    fn active_in(&self, window_id: i32) -> Option<&str> {
        let mut selected = None;
        for tab in &self.tabs {
            if self.window_of(&tab.target_id) != Some(window_id) {
                continue;
            }
            if tab.embedder_data.as_ref()?.tab_active?
                && selected.replace(tab.target_id.as_str()).is_some()
            {
                return None;
            }
        }
        selected
    }
    // Target.createTarget accepts a profile, not a window ID. Even an explicit
    // ID cannot make creation safe when two windows are available.
    async fn inspect(
        socket: &mut Socket,
        requested: Option<i32>,
        creating: bool,
        layout: Option<&Layout>,
    ) -> Result<Self> {
        let mut targets = socket
            .call("Target.getTargets", json!({"filter":[{"type":"tab"}]}))
            .await
            .map_err(unavailable)?;
        let tabs: Vec<Tab> = serde_json::from_value(targets["targetInfos"].take())
            .map_err(|_| unavailable("Cannot identify browser tabs."))?;
        let strict = requested.is_some() || layout.is_some();
        let mut window = None;
        let mut selected: Vec<Tab> = Vec::new();
        let mut tab_windows = std::collections::HashMap::new();
        let mut placements = std::collections::HashMap::new();
        let mut primary_context: Option<String> = None;
        for tab in tabs {
            if tab.kind != "tab" || tab.target_id.is_empty() {
                return Err(unavailable("Cannot verify the browser tab identities."));
            }
            let info = socket
                .call(
                    "Browser.getWindowForTarget",
                    json!({"targetId":tab.target_id}),
                )
                .await
                .map_err(unavailable)?;
            let id = info["windowId"]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .filter(|id| *id > 0)
                .ok_or_else(|| unavailable("Cannot verify the browser window."))?;
            if !creating && requested.is_some_and(|target| target != id) {
                continue;
            }
            if let Some(layout) = layout {
                let matches = layout.matches(&info["bounds"])?;
                if placements
                    .insert(id, matches)
                    .is_some_and(|previous| previous != matches)
                {
                    return Err(unavailable("The browser window moved between displays."));
                }
                if !matches {
                    if creating {
                        // Even an off-display window is a possible createTarget destination.
                        return Err(unavailable("Cannot constrain tab creation to the requested display. Use the extension."));
                    }
                    continue;
                }
            }
            if strict {
                if *window.get_or_insert(id) != id
                    || selected
                        .first()
                        .is_some_and(|first| first.browser_context_id != tab.browser_context_id)
                {
                    return Err(unavailable(
                        "Multiple browser windows or profiles. Choose a window using the extension.",
                    ));
                }
            } else {
                let ctx = primary_context.get_or_insert_with(|| tab.browser_context_id.clone());
                if tab.browser_context_id != *ctx {
                    continue;
                }
                window.get_or_insert(id);
            }
            tab_windows.insert(tab.target_id.clone(), id);
            selected.push(tab);
        }
        if requested.is_some() && requested != window {
            return Err(Error::new("The requested browser window was not found."));
        }
        let id = window.ok_or_else(|| unavailable("No existing browser window found."))?;
        let selected = Self {
            id,
            tabs: selected,
            tab_windows,
            strict_window: strict,
        };
        if creating
            && strict
            && (layout.is_some() || selected.has_active_metadata())
            && selected.active().is_none()
        {
            return Err(unavailable(
                "Cannot verify the selected tab. Use the extension.",
            ));
        }
        if let Some(layout) = layout {
            let current = socket
                .call("Browser.getWindowBounds", json!({"windowId":id}))
                .await
                .map_err(unavailable)?;
            if !layout.matches(&current["bounds"])? {
                return Err(unavailable("The browser window moved to another display."));
            }
        }
        Ok(selected)
    }
    fn has_active_metadata(&self) -> bool {
        self.tabs.iter().any(|tab| {
            tab.embedder_data
                .as_ref()
                .and_then(|strip| strip.tab_active)
                .is_some()
        })
    }

    fn verify_created(&self, after: &Self, id: &str) -> Result<()> {
        if id.is_empty()
            || self.contains(id)
            || !after.contains(id)
            || self.context() != after.context()
            || (self.strict_window && self.id != after.id)
        {
            return Err(Error::new(
                "Could not verify the new tab in the same window and profile.",
            ));
        }
        let target_window = after.window_of(id).unwrap_or(after.id);
        if after.active_in(target_window) == Some(id)
            || self
                .active_in(target_window)
                .is_some_and(|active| after.active_in(target_window) != Some(active))
        {
            return Err(Error::new("The active tab changed during the request."));
        }
        Ok(())
    }

    fn listing(&self, localhost: bool) -> Result<String> {
        let mut tabs = Vec::new();
        let mut origins = Vec::new();
        for tab in &self.tabs {
            // Do not forward titles, credentials, paths, fragments or queries
            // from the user's live session into the agent or its history.
            let url = Url::parse(&tab.url)
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https"));
            if localhost
                && !matches!(
                    url.as_ref().and_then(Url::host_str),
                    Some("localhost" | "127.0.0.1" | "[::1]")
                )
            {
                continue;
            }
            let origin = url.map(|url| url.origin().ascii_serialization());
            let mut entry = json!({"id":tab.target_id,"origin":origin});
            if let Some(data) = &tab.embedder_data {
                if let Some(index) = data.tab_strip_index.and_then(|index| index.checked_add(1)) {
                    entry["index"] = json!(index);
                }
                if let Some(active) = data.tab_active {
                    entry["active"] = json!(active);
                }
            }
            if let Some(origin) = origin {
                origins.push(origin);
            }
            tabs.push(entry);
        }
        let summary = if localhost {
            if origins.is_empty() {
                return Err(Error::new(
                    "No localhost tab found in the connected browser window.",
                ));
            }
            format!("Found {}", origins.join(", "))
        } else {
            let count = tabs.len();
            let names = if origins.is_empty() {
                String::new()
            } else {
                format!(": {}", origins.join(", "))
            };
            format!(
                "Found {count} {}{names}.",
                if count == 1 { "tab" } else { "tabs" }
            )
        };
        Ok(
            json!({"completed":1,"requested":1,"window_id":self.id,"summary":summary,"tabs":tabs})
                .to_string(),
        )
    }
}

// Brave can keep returning an empty URL from getTargetInfo until the tab
// strip is enumerated again. Verify destination and window in the same snapshot.
async fn observe_created(
    socket: &mut Socket,
    before: &Window,
    requested: Option<i32>,
    id: &str,
    destination: Option<&Url>,
    layout: Option<&Layout>,
) -> Result<Window> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(3);
    let expected_window = if before.strict_window {
        Some(before.id)
    } else {
        requested
    };
    loop {
        let after = Window::inspect(socket, expected_window, true, layout).await?;
        before.verify_created(&after, id)?;
        let Some(destination) = destination else {
            return Ok(after);
        };
        let tab = after.tabs.iter().find(|tab| tab.target_id == id).unwrap();
        if Url::parse(&tab.url).is_ok_and(|actual| actual == *destination) {
            return Ok(after);
        }
        if !matches!(tab.url.as_str(), "" | "about:blank") || Instant::now() >= deadline {
            return Err(Error::new(
                "A tab opened, but its destination could not be verified.",
            ));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

pub(super) async fn perform(
    socket: &mut Socket,
    request: &Request<'_>,
    layout: Option<&Layout>,
    url: Option<&Url>,
    attempt: &mut Attempt,
) -> Result<String> {
    let creating = matches!(request.op, Op::Create | Op::Navigate);
    let mut window = Window::inspect(socket, request.window_id, creating, layout).await?;
    if !creating {
        let output = window.listing(matches!(request.op, Op::Localhost))?;
        attempt.completed = 1;
        return Ok(output);
    }

    let destination = url.map_or("about:blank", Url::as_str);
    let mut created = Vec::<String>::with_capacity(attempt.requested as usize);
    for _ in 0..attempt.requested {
        // No auto-activation or focus restoration. Each mutation is acknowledged
        // and observed before the next one; never replay an uncertain result.
        attempt.sent = true;
        let mut params = json!({
            "url": destination,
            "background": true,
            "focus": false,
            "newWindow": false,
            "forTab": true
        });
        if !window.context().is_empty() {
            params["browserContextId"] = json!(window.context());
        }
        let mut result = socket.call("Target.createTarget", params).await?;
        let Value::String(id) = result["targetId"].take() else {
            return Err(Error::new("The browser did not identify the new tab."));
        };
        let after = observe_created(socket, &window, request.window_id, &id, url, layout).await?;
        let verified = created
            .iter()
            .filter(|prior| {
                after.tabs.iter().any(|tab| {
                    tab.target_id == **prior
                        && url.is_none_or(|expected| {
                            Url::parse(&tab.url).is_ok_and(|actual| actual == *expected)
                        })
                })
            })
            .count();
        if verified != created.len() {
            attempt.completed = verified as u32;
            return Err(Error::new(
                "A previously opened tab left the window or changed address.",
            ));
        }
        created.push(id);
        attempt.completed += 1;
        window = after;
    }
    let count = attempt.completed;
    let browser = request.browser.name();
    let summary = match (count, url.and_then(Url::host_str)) {
        (1, Some(host)) => format!("Opened {host} in a background {browser} tab."),
        (1, None) => format!("Opened a background tab in {browser}."),
        _ => format!("Opened {count} background tabs in {browser}."),
    };
    Ok(
        json!({"completed":count,"requested":attempt.requested,"window_id":window.id,
        "summary":summary,"target_ids":created})
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str, url: &str, active: bool) -> Tab {
        Tab {
            target_id: id.into(),
            url: url.into(),
            browser_context_id: "ctx".into(),
            kind: "tab".into(),
            embedder_data: Some(Strip {
                tab_strip_index: None,
                tab_active: Some(active),
            }),
        }
    }

    #[test]
    fn verify_rejects_prior_ids_changed_windows_and_activation() {
        let before = Window {
            id: 5,
            tabs: vec![tab("A", "about:blank", true)],
            tab_windows: std::collections::HashMap::from([("A".into(), 5)]),
            strict_window: true,
        };
        let mut after = Window {
            id: 5,
            tabs: vec![
                tab("A", "about:blank", true),
                tab("B", "about:blank", false),
            ],
            tab_windows: std::collections::HashMap::from([("A".into(), 5), ("B".into(), 5)]),
            strict_window: true,
        };
        assert!(before.verify_created(&after, "A").is_err());
        assert!(before.verify_created(&after, "C").is_err());
        after.id = 6;
        assert!(before.verify_created(&after, "B").is_err());
        after.id = 5;
        after.tabs = vec![
            tab("A", "about:blank", false),
            tab("B", "about:blank", true),
        ];
        assert!(before.verify_created(&after, "B").is_err());
    }

    #[test]
    fn local_tabs_match_origins_only_and_never_disclose_private_urls() {
        let window = Window {
            id: 7,
            tabs: vec![
                tab("A", "http://localhost:3000/private?secret=1#abc", true),
                tab("B", "https://localhost.example.com/localhost", false),
                tab("C", "http://[::1]:8080/private", false),
                tab("D", "https://username:secret@127.0.0.1/private", false),
                tab("E", "file:///private", false),
            ],
            tab_windows: std::collections::HashMap::new(),
            strict_window: false,
        };
        let local: Value = serde_json::from_str(&window.listing(true).unwrap()).unwrap();
        assert_eq!(
            local["summary"],
            "Found http://localhost:3000, http://[::1]:8080, https://127.0.0.1"
        );
        let all = window.listing(false).unwrap();
        for term in ["username", "secret", "private", "#abc"] {
            assert!(!all.contains(term));
        }
    }

    #[test]
    fn unconstrained_creation_allows_multiple_windows_in_the_same_profile() {
        let before = Window {
            id: 5,
            tabs: vec![
                tab("A", "about:blank", true),
                tab("B", "about:blank", true),
            ],
            tab_windows: std::collections::HashMap::from([("A".into(), 5), ("B".into(), 9)]),
            strict_window: false,
        };
        let after = Window {
            id: 5,
            tabs: vec![
                tab("A", "about:blank", true),
                tab("B", "about:blank", true),
                tab("C", "about:blank", false),
            ],
            tab_windows: std::collections::HashMap::from([
                ("A".into(), 5),
                ("B".into(), 9),
                ("C".into(), 9),
            ]),
            strict_window: false,
        };
        assert!(before.verify_created(&after, "C").is_ok());
    }
}
