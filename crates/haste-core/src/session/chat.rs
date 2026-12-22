//! Explicit website commands. Never expose the page script to the planner or
//! pass a draft or a site's response into model memory or task history.
use super::*;
use crate::integrations::browser::{self, NativeTab};
use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Site {
    Grok,
    ChatGpt,
}

impl Site {
    fn from_url(raw: &str) -> Option<Self> {
        let url = Url::parse(raw).ok()?;
        if url.scheme() != "https"
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return None;
        }
        match url.host_str()? {
            "grok.com" => Some(Self::Grok),
            "chatgpt.com" => Some(Self::ChatGpt),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Grok => "Grok",
            Self::ChatGpt => "ChatGPT",
        }
    }
}

#[derive(Debug, PartialEq)]
enum Action {
    Ask(String),
    Send,
    Clear,
    Read { aloud: bool },
}

pub(crate) struct Command {
    site: Option<Site>,
    action: Action,
}

impl Command {
    pub(crate) fn reading(&self) -> Option<bool> {
        match self.action {
            Action::Read { aloud } => Some(aloud),
            _ => None,
        }
    }
}

fn strip<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let rest = &text[prefix.len()..];
    (rest.is_empty() || rest.starts_with([' ', '\n', '\t', ':', ',', '.', '?', '!']))
        .then_some(rest)
}

pub(crate) fn parse(text: &str) -> Option<Command> {
    let mut text = text.trim();
    while let Some(rest) = ["please", "could you", "can you", "would you"]
        .iter()
        .find_map(|s| strip(text, s))
    {
        text = rest.trim_start_matches([',', ' ']);
    }
    let sites = [
        ("grok", Site::Grok),
        ("chatgpt", Site::ChatGpt),
        ("chat gpt", Site::ChatGpt),
    ];
    if let Some(rest) = strip(text, "ask") {
        let rest = rest.trim_start();
        for (name, site) in sites {
            if let Some(body) = strip(rest, name) {
                let body = body
                    .strip_prefix([':', ',', '.', '?', '!'])
                    .unwrap_or(body)
                    .trim_start();
                return Some(Command {
                    site: Some(site),
                    action: Action::Ask(body.replace("\r\n", "\n")),
                });
            }
        }
        return None;
    }
    if !["send", "clear", "read", "show"]
        .iter()
        .any(|word| strip(text, word).is_some())
    {
        return None;
    }
    let lower = text.trim_end_matches(['.', '!', '?']).to_ascii_lowercase();
    let mut phrase = lower.strip_suffix(" please").unwrap_or(&lower);
    let mut site = None;
    for (name, target) in sites {
        if let Some(head) = phrase.strip_suffix(name).and_then(|s| {
            s.strip_suffix(" in ")
                .or_else(|| s.strip_suffix(" on "))
                .or_else(|| s.strip_suffix(" from "))
        }) {
            site = Some(target);
            phrase = head;
            break;
        }
    }
    let action = match phrase {
        "send that" | "send it" | "send the message" | "send the draft" => Action::Send,
        "clear the message" | "clear that message" | "clear the draft" => Action::Clear,
        "read me the response"
        | "read the response"
        | "read me the answer"
        | "read the answer"
        | "read the reply"
        | "read it aloud" => Action::Read { aloud: true },
        "show the response" | "show me the response" | "show me the answer" => {
            Action::Read { aloud: false }
        }
        _ => return None,
    };
    Some(Command { site, action })
}

fn select(tabs: Vec<NativeTab>, requested: Option<Site>) -> Result<(Site, NativeTab)> {
    let mut found = None;
    for tab in tabs {
        let Some(site) = Site::from_url(&tab.url) else {
            continue;
        };
        if requested.is_some_and(|s| s != site) {
            continue;
        }
        if tab.active {
            return Ok((site, tab));
        }
        if requested.is_some() {
            if found.is_some() {
                // Keep looking: a later match may be selected.
                found = Some(Err(Error::new(
                    "Select the conversation you want in your browser.",
                )));
            } else {
                found = Some(Ok((site, tab)));
            }
        }
    }
    found.unwrap_or_else(|| {
        Err(Error::new(format!(
            "Open {} in a normal browser tab first.",
            requested.map_or("Grok or ChatGPT", Site::name)
        )))
    })
}

#[derive(Deserialize)]
struct Reply {
    status: String,
    text: Option<String>,
    previous: Option<usize>,
}

impl Reply {
    fn checked(self) -> Result<Self> {
        Err(Error::new(match self.status.as_str() {
            "ok" => return Ok(self),
            "busy" => "The chat is busy. Wait for it to finish.",
            "missing" => "Open the conversation and check the message box or latest reply.",
            "changed" => "The page or draft changed. Check the conversation first.",
            "draft" => "There’s already a draft or attachment. Finish or clear it first.",
            "denied" => "The chat isn’t ready. Check for a sign-in or dialog.",
            _ => "Check the conversation. Haste couldn’t verify the result.",
        }))
    }

    fn content(self) -> Result<String> {
        self.checked()?
            .text
            .filter(|s| !s.trim().is_empty() && s.len() <= 16384)
            .ok_or_else(|| Error::new("The message is empty or too long. Check the conversation."))
    }
}

struct Page {
    browser: String,
    tab: NativeTab,
    site: Site,
    foreground: bool,
    cancel: CancellationToken,
    // Keep the reservation alive across cancellation of a blocking write.
    reservation: Option<crate::control::Reservation>,
}

impl Page {
    async fn execute(
        self: &Arc<Self>,
        op: &'static str,
        text: Option<&str>,
        previous: Option<usize>,
    ) -> Result<Reply> {
        debug_assert!(self.reservation.is_some() || matches!(op, "read" | "prepare" | "draft"));
        let site = self.site.name().to_ascii_lowercase();
        let args =
            json!({"site":site, "url":self.tab.url, "op":op, "text":text, "previous":previous});
        // Check the origin before evaluating even the arguments in the page's JS realm.
        let script = format!(
            "location.origin === 'https://{site}.com' ? ({})({args}) : '{{\"status\":\"denied\"}}'",
            include_str!("../integrations/chat_page.js")
        );
        let page = self.clone();
        tokio::task::spawn_blocking(move || {
            if !crate::platform::workspace::interactive() {
                return Err(Error::new("Unlock the Mac to use browser chat."));
            }
            if page.foreground && op != "verify" && !browser::browser_in_front(&page.browser) {
                return Err(Error::new(
                    "Bring the chat to the front or name Grok or ChatGPT.",
                ));
            }
            let raw = browser::run_chat_script(&page.browser, &page.tab, &script, &page.cancel)?;
            serde_json::from_str(&raw)
                .map_err(|_| Error::new("Couldn’t verify the page reply. Check your browser."))
        })
        .await
        .map_err(|_| Error::new("Check the conversation before trying again."))?
    }
}

async fn confirm(events: &mpsc::UnboundedSender<RunEvent>, action: String) -> Result<()> {
    let (respond, decision) = oneshot::channel();
    let _ = events.send(RunEvent::NeedsApproval { action, respond });
    if decision.await.unwrap_or(false) {
        Ok(())
    } else {
        Err(Error::new("Declined."))
    }
}

async fn speak(text: &str) -> Result<()> {
    use std::process::Stdio;
    let unavailable = |_| Error::new("Couldn’t read aloud. Try “Show me the response”.");
    let mut child = tokio::process::Command::new("/usr/bin/say")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(unavailable)?;
    // Don't interpret embedded speech directives or expose the reply on the command line.
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.replace("[[", "[ [").as_bytes())
        .await
        .map_err(unavailable)?;
    if !child.wait().await.map_err(unavailable)?.success() {
        return Err(Error::new(
            "Couldn’t read aloud. Try “Show me the response”.",
        ));
    }
    Ok(())
}

async fn perform(
    command: Command,
    browser: Result<String>,
    phone: bool,
    events: &mpsc::UnboundedSender<RunEvent>,
    cancel: CancellationToken,
    attempted: &mut Option<Instant>,
) -> Result<String> {
    if matches!(&command.action, Action::Ask(text) if text.is_empty()) {
        return Err(Error::new("What should I ask?"));
    }
    let browser = browser?;
    let requested = command.site;
    let page = tokio::task::spawn_blocking(move || {
        if !crate::platform::workspace::interactive() {
            return Err(Error::new("Unlock the Mac to use browser chat."));
        }
        let foreground = requested.is_none();
        let (site, tab) = select(browser::native_tabs(&browser)?, requested)?;
        if foreground && !browser::browser_in_front(&browser) {
            return Err(Error::new(
                "Bring the chat to the front or name Grok or ChatGPT.",
            ));
        }
        Ok(Arc::new(Page {
            browser,
            site,
            tab,
            foreground,
            cancel,
            reservation: None,
        }))
    })
    .await
    .map_err(|_| Error::new("Couldn’t locate your browser tabs."))??;
    let name = page.site.name();
    if let Action::Read { aloud } = command.action {
        if phone {
            confirm(
                events,
                format!(
                    "Share the latest {name} response with your iPhone?{}",
                    if aloud {
                        " It will be read aloud there."
                    } else {
                        ""
                    }
                ),
            )
            .await?;
        }
        let text = page.execute("read", None, None).await?.content()?;
        drop(page);
        if aloud && !phone {
            speak(&text).await?;
        }
        return Ok(text);
    }
    let clear = command.action == Action::Clear;
    let fill = matches!(command.action, Action::Ask(_));
    let text = match command.action {
        Action::Ask(text) => {
            // Check permission and the empty composer before asking for an approval.
            page.execute("prepare", None, None).await?.checked()?;
            text
        }
        _ => page.execute("draft", None, None).await?.content()?,
    };
    let verb = if clear {
        "Clear the draft in"
    } else {
        "Send this to"
    };
    confirm(events, format!("{verb} {name}?\n{text:?}")).await?;
    // Don't tie up unrelated tab commands while the user considers approval.
    let mut page = page;
    let reservation =
        crate::control::acquire("browser_tabs", &json!({"browser":page.browser})).await;
    Arc::get_mut(&mut page).unwrap().reservation = reservation;
    *attempted = Some(Instant::now());
    if clear {
        page.execute("clear", Some(&text), None).await?.checked()?;
        // A controlled editor may restore its draft after processing the input event.
        tokio::time::sleep(Duration::from_millis(120)).await;
        page.execute("prepare", None, None).await?.checked()?;
        return Ok(format!("Cleared the {name} draft."));
    }
    if fill {
        page.execute("fill", Some(&text), None).await?.checked()?;
    }
    // Only retry a disabled/missing button: 'busy' is returned before any click.
    let deadline = Instant::now() + Duration::from_secs(2);
    let previous = loop {
        let result = page.execute("send", Some(&text), None).await?;
        if result.status != "busy" || Instant::now() >= deadline {
            break result
                .checked()?
                .previous
                .ok_or_else(|| Error::new("Check the conversation before sending again."))?;
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(180)).await;
        match page.execute("verify", Some(&text), Some(previous)).await {
            Ok(reply) if reply.status == "ok" => return Ok(format!("Sent to {name}.")),
            Ok(reply) if reply.status == "uncertain" => continue,
            _ => break,
        }
    }
    Err(Error::new(format!(
        "Couldn’t confirm delivery. Check {name} before sending again."
    )))
}

pub(super) async fn run(
    command: Command,
    browser: Result<String>,
    phone: bool,
    mut channels: RunChannels,
    mut paused: watch::Receiver<bool>,
    limit: Duration,
) {
    let cancel = channels.cancel.child_token();
    let guard = cancel.clone().drop_guard();
    let mut first = None;
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => None,
        _ = channels.steer.recv() => None,
        _ = paused.wait_for(|p| *p) => None,
        _ = tokio::time::sleep(limit) => Some(Err(Error::new("Chat request timed out. Check your browser."))),
        result = perform(command, browser, phone, &channels.events, cancel.clone(), &mut first) => Some(result),
    };
    drop(guard);
    let outcome = match result {
        Some(Ok(summary)) => RunOutcome::Done {
            summary,
            artifacts: DevArtifacts::default(),
        },
        Some(Err(error)) if error.message != "Declined." => RunOutcome::Error {
            message: error.message,
        },
        _ if first.is_some() => RunOutcome::Error {
            message: "Interrupted. Check your browser before trying again.".into(),
        },
        _ => RunOutcome::Cancelled,
    };
    let _ = channels.events.send(RunEvent::Finished {
        outcome,
        steps: Vec::new(),
        first_action: first,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: i32, url: &str, active: bool) -> NativeTab {
        NativeTab {
            pid: 1,
            id,
            window: 1,
            url: url.into(),
            active,
        }
    }

    #[test]
    fn only_the_requested_site_or_selected_chat_can_receive_a_prompt() {
        for url in [
            "https://grok.com.example.org/",
            "https://grok.com@chatgpt.com/",
            "http://grok.com/",
            "https://grok.com:8443/",
        ] {
            assert!(select(vec![tab(1, url, true)], Some(Site::Grok)).is_err());
        }
        let mut tabs = vec![
            tab(1, "https://grok.com/", false),
            tab(2, "https://chatgpt.com/", true),
        ];
        assert_eq!(select(tabs.clone(), None).unwrap().1.id, 2);
        assert_eq!(select(tabs.clone(), Some(Site::Grok)).unwrap().1.id, 1);
        tabs[1].active = false;
        assert!(select(tabs.clone(), None).is_err());
        tabs.push(tab(3, "https://grok.com/c/old", false));
        assert!(select(tabs.clone(), Some(Site::Grok)).is_err());
        tabs.push(tab(4, "https://grok.com/c/new", true));
        assert_eq!(select(tabs, Some(Site::Grok)).unwrap().1.id, 4);
    }

    #[test]
    fn explicit_chat_commands_keep_the_payload_literal_and_out_of_replay() {
        let command = parse("Please ask Chat GPT: .git or \"git\"? Then quit Notes!").unwrap();
        assert_eq!(command.site, Some(Site::ChatGpt));
        assert_eq!(
            command.action,
            Action::Ask(".git or \"git\"? Then quit Notes!".into())
        );
        assert_eq!(parse("Send that.").unwrap().action, Action::Send);
        assert_eq!(
            parse("Clear the message in Grok").unwrap().action,
            Action::Clear
        );
        assert_eq!(parse("Read me the response").unwrap().reading(), Some(true));
        assert_eq!(
            parse("Show me the response from Grok").unwrap().reading(),
            Some(false)
        );
        for other in [
            "Ask Grokking about Rust",
            "Send that to Sam",
            "Clear the draft and quit",
            "What is ChatGPT?",
        ] {
            assert!(parse(other).is_none());
        }
        let replay = super::super::replay("Hey Haste, ask Grok about private data");
        assert_eq!(replay["actions"][0]["action"], "browser_chat");
        assert!(!replay.to_string().contains("private data"));
    }
}
