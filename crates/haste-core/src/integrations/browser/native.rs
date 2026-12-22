//! Native commands never create tabs: Chromium's Apple event for insertion
//! always selects the new tab. Closing and replacing tabs also need information
//! (such as pinned and audible state) absent from Brave's scripting dictionary.
mod events;

use super::{Browser, Error, Op, Request, Result};
use events::{uncertain, Descriptor, Object, Session};
use objc2::rc::autoreleasepool;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use url::Url;

/// Call off the main thread. Only a user action in Settings may pass `true`.
pub fn automation_access(browser: &str, prompt: bool) -> Result<()> {
    let browser = Browser::parse(browser)?;
    autoreleasepool(|_| {
        Session::open(browser, browser.pairing().stop.subscribe(), None, prompt).map(|_| ())
    })
}

pub(crate) fn browser_in_front(browser: &str) -> bool {
    autoreleasepool(|_| {
        Browser::parse(browser)
            .and_then(|browser| {
                Session::open(browser, browser.pairing().stop.subscribe(), None, false)
            })
            .is_ok_and(|session| session.in_front())
    })
}

#[derive(Clone)]
pub(crate) struct NativeTab {
    pub(crate) pid: i32,
    pub(crate) window: i32,
    pub(crate) id: i32,
    pub(crate) active: bool,
    pub(crate) url: String,
}

fn stale() -> Error {
    Error::new("stale: The browser window or tab changed.")
}

fn missing() -> Error {
    Error::new("not_found: No matching tab in a normal browser window.")
}

enum Scope {
    Website,
    Listing(Option<i32>),
}

impl Scope {
    fn selected(&self, window: i32, windows: &[i32]) -> bool {
        // Never promote a normal window if a private one is in front.
        matches!(self, Self::Listing(_)) || windows.first() == Some(&window)
    }
}

#[derive(PartialEq)]
struct Strip {
    ids: Vec<i32>,
    selected: usize,
}

impl Session<'_> {
    fn ids(&self, object: Object) -> Result<Vec<i32>> {
        let ids = self.get(object, b"ID  ")?.list(Descriptor::id)?;
        let mut seen = HashSet::with_capacity(ids.len());
        if !ids.iter().all(|id| seen.insert(*id)) {
            return Err(stale());
        }
        Ok(ids)
    }

    fn normal(&self, window: i32) -> Result<bool> {
        match self.get(Object::Window(window), b"mode")?.text()?.as_str() {
            "normal" => Ok(true),
            "incognito" => Ok(false),
            _ => Err(stale()),
        }
    }

    fn strip(&self, window: i32) -> Result<Strip> {
        let ids = self.ids(Object::Tabs(window))?;
        let selected = self.get(Object::Window(window), b"acTI")?.id()? as usize - 1;
        if selected >= ids.len() {
            return Err(stale());
        }
        Ok(Strip { ids, selected })
    }

    // Window mode is immutable for the lifetime of its ID. Check it before
    // reading *any* tab metadata. Never enumerate URLs across all windows.
    fn tabs(&self, scope: Scope) -> Result<Vec<NativeTab>> {
        let windows = self.ids(Object::Windows)?;
        let mut tabs = Vec::new();
        let mut seen = HashSet::new();
        for &window in &windows {
            if matches!(scope, Scope::Listing(Some(id)) if id != window) || !self.normal(window)? {
                continue;
            }
            let strip = self.strip(window)?;
            let urls = self
                .get(Object::Tabs(window), b"URL ")?
                .list(Descriptor::text)?;
            if strip.ids.len() != urls.len() || strip != self.strip(window)? {
                return Err(stale());
            }
            for (index, (id, url)) in strip.ids.into_iter().zip(urls).enumerate() {
                if !seen.insert(id) {
                    return Err(stale());
                }
                tabs.push(NativeTab {
                    pid: self.pid,
                    window,
                    id,
                    active: index == strip.selected && scope.selected(window, &windows),
                    url,
                });
            }
        }
        if windows != self.ids(Object::Windows)? {
            return Err(stale());
        }
        self.check_access()?;
        Ok(tabs)
    }
}

pub(crate) fn native_tabs(browser: &str) -> Result<Vec<NativeTab>> {
    let browser = Browser::parse(browser)?;
    autoreleasepool(|_| {
        let session = Session::open(browser, browser.pairing().stop.subscribe(), None, false)?;
        session.tabs(Scope::Website)
    })
}

/// Only fixed site adapters supply scripts. They check the live page origin
/// inside the renderer: a conversation can redirect without changing tab ID.
pub(crate) fn run_chat_script(
    browser: &str,
    tab: &NativeTab,
    script: &str,
    cancel: &CancellationToken,
) -> Result<String> {
    let browser = Browser::parse(browser)?;
    autoreleasepool(|_| {
        let session = Session::open(
            browser,
            browser.pairing().stop.subscribe(),
            Some(cancel),
            false,
        )?;
        if session.pid != tab.pid || !session.normal(tab.window)? {
            return Err(stale());
        }
        let strip = session.strip(tab.window)?;
        if !strip.ids.contains(&tab.id)
            || (tab.active
                && (strip.ids[strip.selected] != tab.id
                    || session.ids(Object::Windows)?.first() != Some(&tab.window)))
        {
            return Err(stale());
        }
        let output = session.script(Object::Tab(tab.window, tab.id), script)?;
        session.check_access().map_err(|_| uncertain())?;
        Ok(output)
    })
}

enum Change {
    Switch,
    Reload,
    Back,
    Forward,
}

enum Action {
    List { local: bool },
    Change(Change),
}

struct Command {
    browser: Browser,
    window: Option<i32>,
    action: Action,
    selector: Selector,
}

enum Selector {
    Active,
    Index(usize),
    Last,
    Next,
    Previous,
}

impl Command {
    fn parse(args: &Value) -> Result<Option<Self>> {
        if !matches!(
            args["op"].as_str(),
            Some("list" | "localhost" | "switch" | "reload" | "back" | "forward")
        ) {
            return Ok(None);
        }
        let invalid = || Error::new("invalid: Invalid browser tab request.");
        if args
            .as_object()
            .is_some_and(|fields| fields.values().any(Value::is_null))
        {
            return Err(invalid());
        }
        let request = Request::deserialize(args).map_err(|_| invalid())?;
        if request.display.is_some() || request.displays.is_some() {
            // A display selector is never equivalent to the frontmost window.
            return Ok(None);
        }
        if request.count.unwrap_or(1) != 1
            || request.url.is_some()
            || request.window_id.is_some_and(|id| id <= 0)
            || request
                .index
                .is_some_and(|id| id == 0 || id > i32::MAX as u32)
        {
            return Err(invalid());
        }
        let selector = match (request.index, request.direction) {
            (None, None) => Selector::Active,
            (Some(i), None) => Selector::Index(i as usize - 1),
            (None, Some(direction)) if matches!(request.op, Op::Switch) => match direction {
                "last" => Selector::Last,
                "next" => Selector::Next,
                "previous" => Selector::Previous,
                _ => return Err(invalid()),
            },
            _ => return Err(invalid()),
        };
        let action = match request.op {
            Op::List | Op::Localhost if request.index.is_none() => Action::List {
                local: matches!(request.op, Op::Localhost),
            },
            Op::Switch if !matches!(selector, Selector::Active) => Action::Change(Change::Switch),
            Op::Reload => Action::Change(Change::Reload),
            Op::Back => Action::Change(Change::Back),
            Op::Forward => Action::Change(Change::Forward),
            _ => return Err(invalid()),
        };
        Ok(Some(Self {
            browser: request.browser,
            window: request.window_id,
            action,
            selector,
        }))
    }

    fn target(&self, strip: &Strip) -> Result<(usize, i32)> {
        let n = strip.ids.len();
        let index = match self.selector {
            Selector::Active => strip.selected,
            Selector::Index(i) => i,
            Selector::Last => n - 1,
            Selector::Next => (strip.selected + 1) % n,
            Selector::Previous => (strip.selected + n - 1) % n,
        };
        let id = *strip.ids.get(index).ok_or_else(missing)?;
        Ok((index, id))
    }

    fn window(&self, session: &Session<'_>) -> Result<i32> {
        let mut selected = None;
        for window in session.ids(Object::Windows)? {
            if self.window.is_some_and(|id| id != window) || !session.normal(window)? {
                continue;
            }
            if self.window.is_none() && session.get(Object::Window(window), b"pmnd")?.boolean()? {
                continue;
            }
            if selected.replace(window).is_some() {
                return Err(Error::new(
                    "ambiguous: Multiple browser windows; specify a window or display.",
                ));
            }
        }
        selected.ok_or_else(missing)
    }

    fn run(&self, session: &Session<'_>) -> Result<String> {
        let change = match &self.action {
            Action::List { local } => {
                return listing(session.tabs(Scope::Listing(self.window))?, *local)
            }
            Action::Change(change) => change,
        };
        let window = self.window(session)?;
        let mut expected = session.strip(window)?;
        let (index, id) = self.target(&expected)?;
        let tab = Object::Tab(window, id);
        let before = session.get(tab, b"URL ")?.text()?;
        if !matches!(change, Change::Switch) && web_url(&before).is_none() {
            return Err(Error::new("blocked: Choose an HTTP or HTTPS tab."));
        }
        if self.window(session)? != window
            || expected != session.strip(window)?
            || session.get(tab, b"URL ")?.text()? != before
            || session.get(tab, b"ldng")?.boolean()?
        {
            return Err(stale());
        }
        // No fallthrough, even if the very first event loses its reply. A
        // history event is acknowledged even when there's no entry to visit.
        let summary = match change {
            Change::Switch => {
                expected.selected = index;
                session.select(window, id)?;
                "Selected the tab."
            }
            Change::Reload => {
                session.command(tab, b"Rlod")?;
                "Reloaded the tab."
            }
            Change::Back => {
                session.command(tab, b"Back")?;
                "Navigated back."
            }
            Change::Forward => {
                session.command(tab, b"Fwd ")?;
                "Navigated forward."
            }
        };
        let verify = || -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(4);
            let mut saw_loading = false;
            loop {
                let loading = session.get(tab, b"ldng")?.boolean()?;
                saw_loading |= loading;
                if !loading {
                    let url = session.get(tab, b"URL ")?.text()?;
                    if change.observed(&before, &url, saw_loading) {
                        break;
                    }
                }
                if Instant::now() >= deadline {
                    return Err(uncertain());
                }
                std::thread::sleep(Duration::from_millis(60));
            }
            if !session.normal(window)? || expected != session.strip(window)? {
                return Err(uncertain());
            }
            session.check_access()
        };
        verify().map_err(|_| uncertain())?;
        Ok(json!({
            "completed": 1, "requested": 1, "window_id": window,
            "ids": [id], "tabs": [], "summary": summary
        })
        .to_string())
    }
}

impl Change {
    fn observed(&self, before: &str, after: &str, saw_loading: bool) -> bool {
        match self {
            Self::Switch => after == before,
            Self::Reload => saw_loading && after == before,
            Self::Back | Self::Forward => after != before && !after.is_empty(),
        }
    }
}

fn web_url(raw: &str) -> Option<Url> {
    Url::parse(raw).ok().filter(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn listing(tabs: Vec<NativeTab>, local: bool) -> Result<String> {
    let mut entries = Vec::new();
    let mut summary = String::new();
    let mut window = None;
    let mut last = None;
    let mut index = 0;
    for tab in tabs {
        if last.replace(tab.window) != Some(tab.window) {
            index = 0;
        }
        index += 1;
        let url = web_url(&tab.url);
        if local
            && !matches!(
                url.as_ref().and_then(Url::host_str),
                Some("localhost" | "127.0.0.1" | "[::1]")
            )
        {
            continue;
        }
        let origin = url.map_or_else(
            || "(internal)".into(),
            |url| url.origin().ascii_serialization(),
        );
        if entries.is_empty() {
            window = Some(tab.window);
        } else {
            window = window.filter(|id| *id == tab.window);
            summary.push_str(", ");
        }
        use std::fmt::Write;
        let _ = write!(
            summary,
            "Window {}, tab {index}: {origin}{}",
            tab.window,
            if tab.active { " (selected)" } else { "" }
        );
        entries.push(json!({
            "window_id": tab.window, "id": tab.id, "index": index,
            "active": tab.active, "origin": origin
        }));
    }
    if entries.is_empty() {
        return Err(missing());
    }
    Ok(json!({
        "completed": 1, "requested": 1, "window_id": window,
        "ids": [], "tabs": entries, "summary": summary
    })
    .to_string())
}

pub(crate) async fn native_action(args: &Value) -> Option<Result<String>> {
    let command = match Command::parse(args) {
        Ok(command) => command?,
        Err(error) => return Some(Err(error)),
    };
    let start = Instant::now();
    let stop = command.browser.pairing().stop.subscribe();
    let cancel = CancellationToken::new();
    // Dropping a JoinHandle doesn't stop a blocking worker. Cancel at the AE
    // boundary so a cancelled lookup cannot turn into a late mutation.
    let _guard = cancel.clone().drop_guard();
    let result = tokio::task::spawn_blocking(move || {
        autoreleasepool(|_| {
            let session = Session::open(command.browser, stop, Some(&cancel), false)?;
            command.run(&session)
        })
    })
    .await
    .unwrap_or_else(|_| Err(uncertain()));
    // Only unsupported operations return None. Keep Automation recovery
    // instructions instead of redirecting ordinary commands to Haste Tabs.
    let code = match &result {
        Ok(_) => "ok",
        Err(error) => crate::control::code(&error.message),
    };
    crate::control::attempt(
        "apple_events",
        1,
        u32::from(code == "ok"),
        start.elapsed().as_millis() as u64,
        code,
    );
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_invalid_selectors_and_leaves_background_creation_to_other_transports() {
        for args in [
            json!({"op":"switch", "index":1, "direction":"last"}),
            json!({"op":"switch"}),
            json!({"op":"back", "index":null}),
            json!({"op":"reload", "count":2}),
            json!({"op":"reload", "index":0}),
            json!({"op":"list", "window_id":-1}),
            json!({"op":"localhost", "index":1}),
            json!({"op":"reload", "tab_id":3}),
            json!({"op":"forward", "url":"https://example.com"}),
        ] {
            let mut args = args;
            args["browser"] = json!("brave");
            assert!(Command::parse(&args).is_err(), "{args}");
        }
        for op in ["create", "navigate", "close", "reopen", "remote_blank"] {
            let args = json!({"op":op, "browser":"brave"});
            assert!(Command::parse(&args).unwrap().is_none());
            assert!(crate::integrations::browser::native_action(&args)
                .await
                .is_none());
        }
    }

    #[test]
    fn exact_positions_and_wraparound_are_bound_to_stable_ids() {
        let mut strip = Strip {
            ids: vec![91, 32, 4],
            selected: 0,
        };
        let select = |selector, strip: &Strip| {
            let request = Command {
                browser: Browser::Chrome,
                window: Some(3),
                action: Action::Change(Change::Switch),
                selector,
            };
            request.target(strip)
        };
        assert_eq!(select(Selector::Previous, &strip).unwrap(), (2, 4));
        assert_eq!(select(Selector::Index(1), &strip).unwrap(), (1, 32));
        assert!(select(Selector::Index(3), &strip).is_err());
        strip.selected = 2;
        assert_eq!(select(Selector::Next, &strip).unwrap(), (0, 91));
    }

    #[test]
    fn private_front_window_does_not_make_a_background_chat_active() {
        let windows = [81, 3];
        assert!(!Scope::Website.selected(3, &windows));
        assert!(Scope::Listing(None).selected(3, &windows));
        assert!(Scope::Website.selected(3, &[3, 81]));
    }

    #[test]
    fn localhost_retains_positions_and_never_discloses_paths_or_credentials() {
        let tab = |id, url: &str| NativeTab {
            pid: 4,
            window: 7,
            id,
            active: id == 2,
            url: url.into(),
        };
        let tabs = vec![
            tab(1, "http://localhost.example.net"),
            tab(2, "http://[::1]:8181/private?key=secret"),
            tab(3, "https://user:secret@localhost"),
            tab(4, "brave://settings"),
        ];
        let result: Value = serde_json::from_str(&listing(tabs, true).unwrap()).unwrap();
        assert_eq!(
            result,
            json!({
                "completed": 1, "requested": 1, "window_id": 7, "ids": [],
                "summary": "Window 7, tab 2: http://[::1]:8181 (selected)",
                "tabs": [{"id":2,"window_id":7,"index":2,"active":true,"origin":"http://[::1]:8181"}]
            })
        );
    }

    #[test]
    fn acknowledgement_alone_does_not_verify_a_reload_or_history_change() {
        let url = "https://example.net";
        assert!(!Change::Reload.observed(url, url, false));
        assert!(!Change::Reload.observed(url, "https://example.org", true));
        assert!(Change::Reload.observed(url, url, true));
        assert!(!Change::Back.observed(url, url, true));
        assert!(!Change::Forward.observed(url, "", false));
        assert!(Change::Forward.observed(url, "https://example.org", false));
    }
}
