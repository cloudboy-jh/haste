//! Existing browsers only. Native macOS commands target a verified running PID.
//! Optional WebSocket connections require explicit pairing: a handshake can prompt.

mod display;
#[cfg(target_os = "macos")]
mod native;
#[cfg(target_os = "macos")]
pub use native::automation_access;
#[cfg(target_os = "macos")]
pub(crate) use native::{browser_in_front, native_action, native_tabs, run_chat_script, NativeTab};
#[cfg(windows)]
mod owner;
mod tabs;
#[cfg(test)]
mod tests;
mod wire;

use crate::error::{Error, Result};
use serde::Deserialize;
use serde_json::Value;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use tokio::sync::{watch, Mutex};
use tokio::time::timeout;
use url::Url;
use wire::Socket;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Browser {
    Brave,
    Chrome,
}

impl Browser {
    fn parse(name: &str) -> Result<Self> {
        match name {
            "brave" => Ok(Self::Brave),
            "chrome" => Ok(Self::Chrome),
            _ => Err(Error::new("Choose Brave or Chrome.")),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Brave => "Brave",
            Self::Chrome => "Chrome",
        }
    }

    fn check_access(self, settings: &crate::storage::Settings) -> Result<()> {
        if settings.is_excluded(self.name()) {
            return Err(Error::new(format!("blocked: {} is excluded.", self.name())));
        }
        if !settings.browser_access || !settings.browser.eq_ignore_ascii_case(self.name()) {
            let page = if cfg!(target_os = "macos") {
                "Devices → Browser"
            } else {
                "Connections"
            };
            return Err(Error::new(format!(
                "blocked: Connect {} in Haste Settings → {page}.",
                self.name()
            )));
        }
        Ok(())
    }

    fn pairing(self) -> &'static Pairing {
        static BRAVE: LazyLock<Pairing> = LazyLock::new(Pairing::new);
        static CHROME: LazyLock<Pairing> = LazyLock::new(Pairing::new);
        match self {
            Self::Brave => &BRAVE,
            Self::Chrome => &CHROME,
        }
    }
}

struct Pairing {
    socket: Mutex<Option<Socket>>,
    stop: watch::Sender<()>,
}

impl Pairing {
    fn new() -> Self {
        Self {
            socket: Mutex::new(None),
            stop: watch::channel(()).0,
        }
    }
}

pub(crate) fn check_access(browser: &str, settings: &crate::storage::Settings) -> Result<()> {
    let browser = Browser::parse(browser)?;
    #[cfg(test)]
    if tests::pairing(browser).is_ok() {
        return Ok(());
    }
    browser.check_access(settings)
}

/// All transports use the same live permission and revocation signal.
pub(super) fn extension_access(browser: &str) -> Result<watch::Receiver<()>> {
    let browser = Browser::parse(browser)?;
    let stop = browser.pairing().stop.subscribe();
    browser.check_access(&crate::storage::Settings::load())?;
    Ok(stop)
}

#[cfg(windows)]
pub(super) fn verify_browser_process(browser: &str, pid: u32) -> Result<()> {
    owner::Owner::from_pid(pid)?.verify_browser(Browser::parse(browser)?)
}

#[cfg(windows)]
pub(crate) fn verify_bridge_process(pid: u32) -> Result<std::os::windows::io::OwnedHandle> {
    owner::Owner::verify_haste(pid)
}

impl Pairing {
    // Never open a new socket here: a handshake can prompt for browser consent.
    async fn connection_status(&self) -> &'static str {
        let Ok(mut slot) = self.socket.try_lock() else {
            return "busy";
        };
        let Some(mut socket) = slot.take() else {
            return "not connected";
        };
        if matches!(
            timeout(Duration::from_secs(1), socket.probe()).await,
            Ok(Ok(()))
        ) {
            *slot = Some(socket);
            "connected"
        } else {
            "disconnected"
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Tabs,
    Debugging,
    NotPaired,
    NeedsAttention(&'static str),
}

/// Inspect existing transports only. No tab metadata, discovery or consent.
pub async fn status(browser: &str) -> Result<Status> {
    let selected = Browser::parse(browser)?;
    selected.check_access(&crate::storage::Settings::load())?;
    let (cdp, extension) = tokio::join!(
        selected.pairing().connection_status(),
        super::extension::status(browser)
    );
    Ok(match (extension, cdp) {
        ("connected", _) => Status::Tabs,
        (_, "connected") => Status::Debugging,
        (_, "busy") => Status::NeedsAttention("Browser busy. Refresh when the current task ends."),
        ("not paired", _) => Status::NotPaired,
        (detail, _) => Status::NeedsAttention(detail),
    })
}

/// For an explicit user pairing action only, never a tool or startup hook.
pub async fn connect(browser: &str) -> Result<String> {
    let browser = Browser::parse(browser)?;
    browser.check_access(&crate::storage::Settings::load())?;
    let pairing = browser.pairing();
    let mut stop = pairing.stop.subscribe();
    let mut slot = pairing
        .socket
        .try_lock()
        .map_err(|_| Error::new("Browser is busy."))?;
    let open = async {
        if let Some(mut socket) = slot.take() {
            if matches!(
                timeout(Duration::from_secs(2), socket.probe()).await,
                Ok(Ok(()))
            ) {
                return Ok(socket);
            }
        }
        timeout(Duration::from_secs(60), wire::open(browser))
            .await
            .map_err(|_| {
                Error::new("Pairing timed out. Connect again and approve the browser prompt.")
            })?
    };
    let socket = tokio::select! {
        biased;
        _ = stop.changed() => return Err(Error::new("Browser pairing cancelled.")),
        socket = open => socket?,
    };
    browser.check_access(&crate::storage::Settings::load())?;
    *slot = Some(socket);
    Ok(format!(
        "Connected to your existing {} session.",
        browser.name()
    ))
}

/// Revoking access also cancels a pending consent prompt or counted action.
pub async fn disconnect(browser: &str) -> Result<()> {
    let pairing = Browser::parse(browser)?.pairing();
    pairing.stop.send_replace(());
    *pairing.socket.lock().await = None;
    Ok(())
}

fn unavailable(why: impl std::fmt::Display) -> Error {
    Error::new(format!("unavailable: {why}"))
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Op {
    Create,
    Navigate,
    List,
    Localhost,
    Close,
    Switch,
    Reload,
    Back,
    Forward,
    Reopen,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request<'a> {
    browser: Browser,
    op: Op,
    count: Option<u32>,
    #[serde(borrow)]
    url: Option<&'a str>,
    index: Option<u32>,
    #[serde(borrow)]
    direction: Option<&'a str>,
    window_id: Option<i32>,
    display: Option<display::Display>,
    displays: Option<Vec<display::Display>>,
}

impl Request<'_> {
    fn validate(&self) -> Result<Option<Url>> {
        let count = self.count.unwrap_or(1);
        if !(1..=20).contains(&count)
            || self.index == Some(0)
            || self.window_id.is_some_and(|id| id <= 0)
        {
            return Err(Error::new("Invalid tab count, index or window ID."));
        }
        let url = self
            .url
            .map(|raw| {
                Url::parse(raw)
                    .ok()
                    .filter(|url| {
                        matches!(url.scheme(), "http" | "https")
                            && url.has_host()
                            && url.username().is_empty()
                            && url.password().is_none()
                            && !raw.chars().any(char::is_control)
                            && !raw.contains('\\')
                            && !raw.chars().any(char::is_whitespace)
                            && raw.split_once("://").is_some_and(|(scheme, rest)| {
                                scheme.eq_ignore_ascii_case(url.scheme()) && !rest.starts_with('/')
                            })
                    })
                    .ok_or_else(|| Error::new("Use an HTTP or HTTPS URL without credentials."))
            })
            .transpose()?;
        if !matches!(self.op, Op::Create | Op::Navigate) && url.is_some() {
            return Err(Error::new(
                "Only creating or navigating a tab accepts a URL.",
            ));
        }
        if matches!(self.op, Op::Navigate) && url.is_none() {
            return Err(Error::new("Navigation needs a URL."));
        }
        // The stable browser protocol cannot reliably address a strip index,
        // active tab, history, or closed tabs. Never guess from target order.
        if !matches!(
            self.op,
            Op::Create | Op::Navigate | Op::List | Op::Localhost
        ) || (matches!(self.op, Op::Navigate) && self.index.is_some())
        {
            return Err(unavailable("This action needs the browser extension."));
        }
        if self.index.is_some()
            || self.direction.is_some()
            || (count != 1 && !matches!(self.op, Op::Create))
        {
            return Err(Error::new("Invalid arguments for this tab operation."));
        }
        Ok(url)
    }
}

// A cancellation can drop the future between two targets. Only count targets
// observed in the original window; never advertise fallback after sending.
struct Attempt {
    started: Instant,
    requested: u32,
    completed: u32,
    sent: bool,
    code: &'static str,
}

impl Drop for Attempt {
    fn drop(&mut self) {
        crate::storage::events::attempt(
            "cdp",
            self.requested,
            self.completed,
            self.started.elapsed().as_millis() as u64,
            self.code,
        );
    }
}

pub async fn execute(args: &Value) -> Result<String> {
    let mut attempt = Attempt {
        started: Instant::now(),
        requested: 1,
        completed: 0,
        sent: false,
        code: "cancelled",
    };
    let result = if args
        .as_object()
        .is_some_and(|fields| fields.values().any(Value::is_null))
    {
        // A null index/window must not become an unscoped background creation.
        Err(Error::new("Invalid browser tab selector."))
    } else {
        run(args, &mut attempt).await
    };
    if result.is_ok()
        && args["browser"] == "brave"
        && args["op"] == "create"
        && attempt.requested == 3
    {
        crate::timing::record(crate::timing::Metric::ThreeTabs, attempt.started.elapsed());
    }
    finish(&mut attempt, result)
}

fn finish(attempt: &mut Attempt, result: Result<String>) -> Result<String> {
    match result {
        Ok(output) => {
            attempt.code = "ok";
            Ok(output)
        }
        Err(error) if attempt.sent => {
            attempt.code = if attempt.completed == 0 {
                "uncertain"
            } else {
                "partial"
            };
            Err(Error::new(format!(
                "Verified {} of {} requested tabs in the original window. {} Do not repeat the action; check the browser first.",
                attempt.completed, attempt.requested, error.message.trim_start_matches("unavailable: ")
            )))
        }
        Err(error) => {
            attempt.code = if error.message.starts_with("unavailable:") {
                "unavailable"
            } else {
                "failed"
            };
            Err(error)
        }
    }
}

async fn run(args: &Value, attempt: &mut Attempt) -> Result<String> {
    let request =
        Request::deserialize(args).map_err(|_| Error::new("Invalid browser tab request."))?;
    attempt.requested = request.count.unwrap_or(1);
    let layout = match (&request.display, &request.displays) {
        (Some(target), Some(all)) => Some(display::Layout::select(target, all)?),
        (None, None) if args.get("display").is_none() && args.get("displays").is_none() => None,
        _ => {
            return Err(Error::new(
                "Supply both the requested display and the monitor layout.",
            ))
        }
    };
    let url = request.validate()?;
    #[cfg(not(test))]
    let pairing = request.browser.pairing();
    #[cfg(test)]
    let pairing = tests::pairing(request.browser)?;
    let mut stop = pairing.stop.subscribe();
    let mut slot = pairing.socket.lock().await;
    #[cfg(not(test))]
    request
        .browser
        .check_access(&crate::storage::Settings::load())?;
    // Take the socket for the entire action. Cancellation/timeout must not
    // leave a late response or a partially flushed command for the next call.
    let mut socket = slot
        .take()
        .ok_or_else(|| unavailable(format!("Connect {} in Settings.", request.browser.name())))?;
    let operation = tabs::perform(
        &mut socket,
        &request,
        layout.as_ref(),
        url.as_ref(),
        attempt,
    );
    let result = tokio::select! {
        biased;
        _ = stop.changed() => return Err(Error::new("Browser disconnected.")),
        result = timeout(Duration::from_secs(10), operation) => result.map_err(|_| unavailable("Browser did not respond in time."))?,
    };
    if socket.ready() {
        *slot = Some(socket);
    }
    result
}
