//! Activity reads a short-lived program-status watch, not a chat watch. The
//! latter would start the harness, replace its approval settings and return
//! its transcript. Keep the fresh preflight connection for the one write.

mod panes;
#[cfg(test)]
mod tests;
mod wire;

use super::{candidate_endpoints, unix_euid, CompiClient};
use crate::daemon::{
    feed::{Evidence, Item},
    inventory,
};
use crate::storage::{ApprovalPolicy, Settings};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use futures_util::{stream, StreamExt};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::time::Duration;
use wire::{Listing, Record, Thread};

const DEADLINE: Duration = Duration::from_secs(3);
const UNAVAILABLE: &str = "Compi is unavailable.";
const STALE: &str = "The Compi session changed or is not ready. Refresh Activity.";

fn settings() -> Result<Settings, String> {
    let settings = inventory::settings()?;
    if ["Compi", "com.compi.app", "compi-daemon"]
        .iter()
        .all(|name| inventory::allowed_name(name, &settings.excluded_apps))
    {
        Ok(settings)
    } else {
        Err(UNAVAILABLE.into())
    }
}

fn revalidate(before: &Settings, now: &Settings) -> Result<(), String> {
    if before.excluded_apps != now.excluded_apps || before.approval_policy != now.approval_policy {
        return Err("Privacy settings changed. Refresh Activity.".into());
    }
    Ok(())
}

// Only Compi's own private runtime directory and same-user socket files. A
// phone-supplied ID is never interpreted as a socket name or a native chat ID.
fn endpoints(settings: &Settings) -> Vec<String> {
    let uid = unix_euid();
    let mut endpoints = candidate_endpoints();
    endpoints.retain(|endpoint| {
        let path = Path::new(endpoint);
        let Some(stem) = path.file_stem().and_then(|name| name.to_str()) else {
            return false;
        };
        path.is_absolute()
            && (1..=32).contains(&stem.len())
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && (!stem.starts_with("compi-dev-")
                || inventory::allowed_app(
                    "Compi Dev",
                    Some("com.compi.dev-preview"),
                    &settings.excluded_apps,
                ))
            && path
                .parent()
                .and_then(|dir| dir.symlink_metadata().ok())
                .is_some_and(|dir| dir.is_dir() && dir.uid() == uid && dir.mode() & 0o077 == 0)
            && path
                .symlink_metadata()
                .is_ok_and(|file| file.file_type().is_socket() && file.uid() == uid)
    });
    endpoints.sort_unstable();
    endpoints
}

fn digest(fields: impl Serialize) -> String {
    let bytes = serde_json::to_vec(&fields).expect("serializable Compi identity fields");
    URL_SAFE_NO_PAD.encode(Sha256::digest(bytes))
}

fn scope(endpoint: &str) -> String {
    format!("compi:{}:", &digest(endpoint)[..16])
}

async fn inspect(endpoint: &str) -> Result<(CompiClient, Listing), String> {
    tokio::time::timeout(DEADLINE, async {
        let mut client = CompiClient::negotiate(endpoint)
            .await
            .map_err(|_| UNAVAILABLE)?;
        let listing = wire::inspect(&mut client).await?;
        Ok((client, listing))
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

pub async fn snapshot() -> Result<Vec<Item>, String> {
    let policy = settings()?;
    let mut sources = stream::iter(endpoints(&policy))
        .map(|endpoint| async move { inspect(&endpoint).await })
        .buffered(4);
    let mut items = Vec::new();
    let mut found = false;
    while let Some(source) = sources.next().await {
        // An abandoned dev socket must not hide a reachable installed daemon.
        let Ok((client, listing)) = source else {
            continue;
        };
        found = true;
        listing.chats(client.endpoint(), &policy, |item, _| items.push(item))?;
        panes::append(&listing, client.endpoint(), &policy, &mut items);
    }
    if !found {
        return Err(UNAVAILABLE.into());
    }
    revalidate(&policy, &settings()?)?;
    Ok(items)
}

pub async fn respond(id: &str, revision: &str, action: &str, text: &str) -> Result<String, String> {
    if action != "follow_up" || text.trim().is_empty() || text.len() > 256 * 1024 {
        return Err("Send a text follow-up to a ready Compi session.".into());
    }
    let policy = settings()?;
    if policy.approval_policy == ApprovalPolicy::Strict {
        return Err("Strict approval requires sending in Compi.".into());
    }
    let mut candidates = endpoints(&policy)
        .into_iter()
        .filter(|p| id.starts_with(&scope(p)));
    let endpoint = candidates.next().ok_or(STALE)?;
    if candidates.next().is_some() {
        return Err(STALE.into());
    }
    let (mut client, listing) = inspect(&endpoint).await?;
    let chat = listing.target(&endpoint, &policy, id, revision)?;
    // The explicit Send confirms this text and target only. Never answer a
    // harness permission or reuse a grant after the Mac locks or policy changes.
    revalidate(&policy, &settings()?)?;
    wire::send(&mut client, chat, text).await
}

fn harness(name: &str) -> Option<&'static str> {
    Some(match name {
        "omp" | "OMP" => "OMP",
        "claude" | "Claude Code" => "Claude Code",
        "codex" | "Codex" => "Codex",
        "opencode" | "OpenCode" => "OpenCode",
        "pi" | "Pi" => "Pi",
        _ => return None,
    })
}

fn permitted(name: &str, policy: &Settings) -> bool {
    let allowed = |s| inventory::allowed_name(s, &policy.excluded_apps);
    allowed(name)
        && (harness(name) != Some("Claude Code") || (allowed("claude") && allowed("Claude Code")))
}

// Never copy paths or links into the phone projection. Model IDs may be
// provider-qualified, but neither component is itself a path or URL.
fn label(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()
        && text.len() <= 180
        && !text.contains(['/', '\\'])
        && !text.contains("www.")
        && !text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }))
    .then_some(text)
}

fn basename(path: &str) -> Option<&str> {
    let name = Path::new(path);
    if !name.is_absolute() {
        return None;
    }
    label(name.file_name()?.to_str()?)
}

fn model(id: &str) -> Option<String> {
    let name = id.rsplit('/').next()?;
    if id.starts_with(['/', '~', '.'])
        || id.contains([':', '\\'])
        || id.split('/').any(|s| label(s).is_none() || s == "..")
    {
        return None;
    }
    Some(name.to_owned())
}

impl Listing {
    fn target(
        &self,
        endpoint: &str,
        policy: &Settings,
        id: &str,
        revision: &str,
    ) -> Result<&str, String> {
        let mut target = None;
        self.chats(endpoint, policy, |item, chat| {
            if item.id == id
                && item.revision == revision
                && item.action.as_deref() == Some("follow_up")
            {
                target = Some(chat);
            }
        })?;
        target.ok_or_else(|| STALE.into())
    }

    fn chats<'a>(
        &'a self,
        endpoint: &str,
        policy: &Settings,
        mut visit: impl FnMut(Item, &'a str),
    ) -> Result<(), String> {
        let prefix = scope(endpoint);
        let mut native = HashSet::new();
        let mut sessions = HashSet::new();
        for thread in self.threads.iter().filter(|t| t.open) {
            let chat = &thread.chat;
            // send_chat addresses only the native chat key. Conflicting
            // sessions on that key cannot be disambiguated by a display ID.
            if !native.insert(&chat.id) {
                return Err(STALE.into());
            }
            let Some(agent) = harness(&chat.harness) else {
                continue;
            };
            if !permitted(&chat.harness, policy) {
                continue;
            }
            if let Some(session) = chat.session.as_deref().filter(|s| !s.is_empty()) {
                if !sessions.insert((&chat.harness, &chat.environment, session)) {
                    return Err(STALE.into());
                }
            }
            let records = self
                .reports
                .chats
                .get(&chat.id)
                .map_or(&[][..], Vec::as_slice);
            let report = match records {
                [] => None,
                [record]
                    if record.id.is_none()
                        && record.app.as_deref().and_then(harness) == Some(agent) =>
                {
                    Some(record)
                }
                _ => return Err(STALE.into()),
            };
            let (state, detail) = lifecycle(thread, report);
            let checkout = chat.worktree.as_ref();
            let key = digest((
                endpoint,
                &self.workspace.server_id,
                &chat.id,
                thread.created_ms,
                &chat.harness,
                &chat.environment,
                &chat.session,
                &chat.folder,
                checkout.map(|w| &w.repo),
            ));
            let id = format!("{prefix}{key}");
            let revision = digest((
                &id,
                &self.workspace.server_generation,
                self.workspace.revision,
                thread,
            ));
            // ThreadInfo.title falls back to the first user prompt. Only the
            // non-error program report carries the actual session title.
            let title = report
                .filter(|r| matches!(r.state.as_str(), "working" | "blocked" | "done"))
                .and_then(|r| r.message.as_deref())
                .and_then(label)
                .filter(|title| Some(*title) == thread.title.as_deref())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{agent} session · {}", &key[..7]));
            let root = thread
                .project
                .as_ref()
                .map(|p| p.root.as_str())
                .or_else(|| checkout.map(|w| w.repo.as_str()))
                .unwrap_or(&chat.folder);
            let project =
                basename(root).map(|name| match checkout.and_then(|_| basename(&chat.folder)) {
                    Some(tree) => format!("{name} · {tree}"),
                    None => name.to_owned(),
                });
            let actionable = matches!(state, "idle" | "finished")
                && thread.activity == "idle"
                && policy.approval_policy != ApprovalPolicy::Strict
                && thread.addressable();
            visit(
                Item {
                    id,
                    revision,
                    title,
                    source: "Compi".into(),
                    harness: agent.into(),
                    model: thread.model.as_deref().and_then(model),
                    project,
                    state: state.into(),
                    detail: detail.into(),
                    updated_ms: thread.updated_ms,
                    workers: Vec::new(),
                    evidence: Evidence::status(state),
                    action: actionable.then(|| "follow_up".into()),
                    choices: Vec::new(),
                },
                &chat.id,
            );
        }
        Ok(())
    }
}

impl Thread {
    fn addressable(&self) -> bool {
        let chat = &self.chat;
        chat.session
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty() && s.len() <= 256)
            && !chat.id.is_empty()
            && chat.id.len() <= 64
            && chat
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && matches!(
                chat.harness.as_str(),
                "omp" | "claude" | "opencode" | "codex" | "pi"
            )
            && chat.environment["type"] == "host"
            && Path::new(&chat.folder).is_absolute()
            && self.created_ms > 0
            && self.updated_ms > 0
    }
}

fn lifecycle(thread: &Thread, report: Option<&Record>) -> (&'static str, &'static str) {
    match (thread.activity.as_str(), report.map(|r| r.state.as_str())) {
        ("waiting", _) | (_, Some("blocked")) => (
            "waiting",
            match report.and_then(|r| r.kind.as_deref()) {
                Some("permission") => "Permission requested. Review in Compi.",
                Some("question") => "Question waiting. Answer in Compi.",
                Some("auth") => "Sign in through Compi.",
                _ => "Waiting for input in Compi.",
            },
        ),
        ("working", _) | (_, Some("working")) => ("working", "Turn in progress in Compi."),
        ("idle", Some("error")) => (
            "failed",
            "Compi reported an error. Check the session in Compi.",
        ),
        ("idle", Some("done")) => ("finished", "Compi reported that the turn finished."),
        ("idle", None) => ("idle", "Open in Compi. No active turn reported."),
        _ => ("unknown", "Check the session in Compi."),
    }
}
