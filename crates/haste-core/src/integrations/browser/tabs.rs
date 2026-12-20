use super::{display::Layout, unavailable, Attempt, Op, Request, Socket};
use crate::error::{Error, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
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
    #[serde(skip)]
    window_id: i32,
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

    fn active(&self) -> Option<&str> {
        let mut selected = None;
        for tab in &self.tabs {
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
        let mut ids = HashSet::with_capacity(tabs.len());
        for tab in &tabs {
            if tab.kind != "tab" || tab.target_id.is_empty() || !ids.insert(&tab.target_id) {
                return Err(unavailable("Cannot verify the browser tab identities."));
            }
        }
        drop(ids);
        let mut window = None;
        let mut selected: Vec<Tab> = Vec::new();
        let mut placements = std::collections::HashMap::new();
        for mut tab in tabs {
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
            let first = *window.get_or_insert(id);
            if creating && first != id {
                return Err(unavailable(
                    "Multiple browser windows. Choose a window or display with Haste Tabs.",
                ));
            }
            if selected
                .first()
                .is_some_and(|first| first.browser_context_id != tab.browser_context_id)
            {
                return Err(unavailable("Multiple browser profiles. Use Haste Tabs."));
            }
            tab.window_id = id;
            selected.push(tab);
        }
        if requested.is_some() && requested != window {
            return Err(Error::new("The requested browser window was not found."));
        }
        let id = window.ok_or_else(|| unavailable("No existing browser window found."))?;
        let selected = Self { id, tabs: selected };
        if creating && selected.active().is_none() {
            return Err(unavailable(
                "Cannot verify the selected tab. Use the extension.",
            ));
        }
        if let Some(layout) = layout {
            for (window_id, matches) in placements {
                if !matches {
                    continue;
                }
                let current = socket
                    .call("Browser.getWindowBounds", json!({"windowId":window_id}))
                    .await
                    .map_err(unavailable)?;
                if !layout.matches(&current["bounds"])? {
                    return Err(unavailable("The browser window moved to another display."));
                }
            }
        }
        Ok(selected)
    }

    fn verify_created(&self, after: &Self, id: &str) -> Result<()> {
        let observed: HashSet<_> = after.tabs.iter().map(|tab| &tab.target_id).collect();
        if id.is_empty()
            || self.contains(id)
            || !after.contains(id)
            || self.context() != after.context()
            || self.id != after.id
            || observed.len() != self.tabs.len() + 1
            || self
                .tabs
                .iter()
                .any(|tab| !observed.contains(&tab.target_id))
            || after.tabs.iter().any(|tab| tab.window_id != self.id)
        {
            return Err(Error::new(
                "Could not verify the new tab in the same window and profile.",
            ));
        }
        let selected = self.active();
        if selected.is_none() || after.active() != selected {
            return Err(Error::new("The active tab changed during the request."));
        }
        Ok(())
    }

    fn listing(&self, localhost: bool) -> Result<String> {
        let mut tabs = Vec::new();
        let mut origins = Vec::new();
        let mut windows = HashSet::new();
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
            windows.insert(tab.window_id);
            let mut entry = json!({"id":tab.target_id,"window_id":tab.window_id,"origin":origin});
            if let Some(data) = &tab.embedder_data {
                if let Some(index) = data.tab_strip_index.and_then(|index| index.checked_add(1)) {
                    entry["index"] = json!(index);
                }
                if let Some(active) = data.tab_active {
                    entry["active"] = json!(active);
                }
            }
            if let Some(origin) = origin {
                let position = entry["index"].as_u64().map_or_else(
                    || format!("window {}", tab.window_id),
                    |index| format!("window {}, tab {index}", tab.window_id),
                );
                origins.push(format!("{origin} ({position})"));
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
        let window_id = (windows.len() == 1).then(|| windows.into_iter().next().unwrap());
        Ok(
            json!({"completed":1,"requested":1,"window_id":window_id,"summary":summary,"tabs":tabs})
                .to_string(),
        )
    }
}

// Brave can keep returning an empty URL from getTargetInfo until the tab
// strip is enumerated again. Verify destination and window in the same snapshot.
async fn observe_created(
    socket: &mut Socket,
    before: &Window,
    id: &str,
    destination: &str,
    layout: Option<&Layout>,
) -> Result<Window> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let after = Window::inspect(socket, Some(before.id), true, layout).await?;
        before.verify_created(&after, id)?;
        let tab = after.tabs.iter().find(|tab| tab.target_id == id).unwrap();
        if tab.url == destination {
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
        let after = observe_created(socket, &window, &id, destination, layout).await?;
        let verified = created
            .iter()
            .filter(|prior| {
                after
                    .tabs
                    .iter()
                    .any(|tab| tab.target_id == **prior && tab.url == destination)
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
            window_id: 5,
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
        };
        let mut after = Window {
            id: 5,
            tabs: vec![
                tab("A", "about:blank", true),
                tab("B", "about:blank", false),
            ],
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
        let mut window = Window {
            id: 5,
            tabs: vec![
                tab("A", "http://localhost:3000/private?secret=1#abc", true),
                tab("B", "https://localhost.example.com/localhost", false),
                tab("C", "http://[::1]:8080/private", false),
                tab("D", "https://username:secret@127.0.0.1/private", false),
                tab("E", "file:///private", false),
            ],
        };
        window.tabs[2].window_id = 9;
        let local: Value = serde_json::from_str(&window.listing(true).unwrap()).unwrap();
        assert!(local["window_id"].is_null());
        assert_eq!(local["tabs"][1]["window_id"], 9);
        assert_eq!(
            local["summary"],
            "Found http://localhost:3000 (window 5), http://[::1]:8080 (window 9), https://127.0.0.1 (window 5)"
        );
        let all = window.listing(false).unwrap();
        for term in ["username", "secret", "private", "#abc"] {
            assert!(!all.contains(term));
        }
    }

    #[test]
    fn rejects_relocated_new_tabs_and_unrelated_strip_changes() {
        let before = Window {
            id: 5,
            tabs: vec![
                tab("A", "about:blank", true),
                tab("B", "about:blank", false),
            ],
        };
        let mut after = Window {
            id: 5,
            tabs: vec![
                tab("A", "about:blank", true),
                tab("B", "about:blank", false),
                tab("C", "about:blank", false),
            ],
        };
        assert!(before.verify_created(&after, "C").is_ok());
        after.tabs[2].window_id = 9;
        assert!(before.verify_created(&after, "C").is_err());
        after.tabs[2].window_id = 5;
        after.tabs[1].target_id = "unrelated".into();
        assert!(before.verify_created(&after, "C").is_err());
    }
}
