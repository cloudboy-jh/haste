//! Opt-in OMP TUI extension. The socket path is a hint, never identity. Match
//! the connected peer to a permitted, live OMP instance before any data flows.
use super::{
    feed::{self, Evidence, Item, Worker},
    inventory::{self, ProcessId},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use futures_util::{stream, StreamExt};
use serde::Deserialize;
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::fs::{FileTypeExt, MetadataExt};
#[cfg(unix)]
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
#[cfg(unix)]
use tokio::net::UnixStream;
use tokio::time::timeout;
use uuid::Uuid;

#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::bridge;
#[cfg(windows)]
use windows::{connect, owners};

const OFFLINE: &str = "Couldn't reach the OMP session.";
const STALE: &str = "This OMP session changed. Check Activity before trying again.";
const UNKNOWN: &str = "unknown: Check OMP before sending another request.";
const NO_ANSWER: &str = "This answer isn't available. Check the original OMP session.";
const MAX_ANSWER: usize = 24 * 1024;
// A JSON control escape can occupy six bytes per byte of UTF-8. Allow room
// for the version, the two UUIDs and framing without relaxing request limits.
const MAX_ANSWER_LINE: u64 = (6 * MAX_ANSWER + 256) as u64;

#[derive(Deserialize)]
struct Snapshot {
    v: u8,
    instance: String,
    revision: String,
    updated_ms: u64,
    title: Option<String>,
    project: Option<String>,
    model: Option<String>,
    state: String,
    progress: Option<String>,
    workers: Vec<Worker>,
    evidence: Option<Evidence>,
    question: Option<String>,
    action: Option<String>,
    choices: Vec<String>,
}

fn label(s: &str, max: usize) -> bool {
    !s.trim().is_empty()
        && s.len() <= max
        && !s.contains(['/', '\\'])
        && !s.chars().any(char::is_control)
}

// The extension may report only event categories, not arbitrary step text.
fn valid_report(report: &Evidence) -> bool {
    (1..=4).contains(&report.steps.len())
        && report.steps.iter().all(|s| {
            matches!(
                s.as_str(),
                "Started"
                    | "Read"
                    | "Edited"
                    | "Tests"
                    | "PR"
                    | "Answered"
                    | "Working"
                    | "Reading"
                    | "Editing"
                    | "Waiting"
                    | "Stopping"
                    | "Finished"
                    | "Failed"
                    | "Stopped"
                    | "Unknown"
            )
        })
        && matches!(
            (report.passed, report.failed),
            (None, None) | (Some(0..=1_000_000), Some(0..=1_000_000))
        )
        && report.changes.as_ref().is_none_or(|changes| {
            (1..=10_000).contains(&changes.files)
                && changes.added <= 1_000_000
                && changes.removed <= 1_000_000
                && changes.files <= changes.added + changes.removed
        })
        && report.files.len() <= 24
        && (!report.more_files || !report.files.is_empty())
        && report.files.iter().all(feed::FileActivity::valid)
        && report.artifact.as_deref().is_none_or(feed::valid_artifact)
}

impl Snapshot {
    fn project(mut self, process: ProcessId) -> Result<Item, String> {
        if self.v != 1
            || Uuid::parse_str(&self.instance).is_err()
            || Uuid::parse_str(&self.revision).is_err()
            || self
                .project
                .iter()
                .chain(&self.model)
                .any(|s| !label(s, 320))
            || self.evidence.as_ref().is_some_and(|r| !valid_report(r))
            || self.workers.len() > 12
            || self.workers.iter().any(|w| {
                !label(&w.name, 320)
                    || w.run
                        .as_ref()
                        .is_some_and(|id| Uuid::parse_str(id).is_err())
                    || w.model.as_ref().is_some_and(|s| !label(s, 320))
                    || !matches!(
                        w.state.as_str(),
                        "working" | "waiting" | "finished" | "failed" | "cancelled"
                    )
            })
        {
            return Err(OFFLINE.into());
        }
        // This adapter observes OMP subagents, not arbitrary program names.
        for worker in &mut self.workers {
            worker.harness = Some("OMP".into());
        }
        let state = self.state;
        let detail = match (state.as_str(), self.action.as_deref()) {
            ("waiting", Some("answer"))
                if (2..=5).contains(&self.choices.len())
                    && self
                        .choices
                        .iter()
                        .enumerate()
                        .all(|(i, c)| label(c, 80) && !self.choices[..i].contains(c)) =>
            {
                self.question.filter(|s| label(s, 320)).ok_or(OFFLINE)?
            }
            _ if !self.choices.is_empty() || self.question.is_some() => return Err(OFFLINE.into()),
            ("waiting", None) if self.progress.as_deref() == Some("asking") => {
                "Question in OMP".into()
            }
            ("waiting", None) => "Review in OMP".into(),
            ("working", None) if self.progress.as_deref() == Some("stopping") => {
                "Stop requested".into()
            }
            ("working", Some("stop"))
                if matches!(self.progress.as_deref(), Some("asking" | "stopping")) =>
            {
                return Err(OFFLINE.into());
            }
            ("working", None | Some("stop")) => match self.progress.as_deref() {
                Some("editing") => "Editing files",
                Some("reading") => "Reading code",
                Some("tool") => "Using a tool",
                _ => "Working",
            }
            .into(),
            ("idle", None | Some("follow_up")) => "Open in terminal".into(),
            ("finished", None | Some("follow_up")) => "Turn ended".into(),
            ("failed", None) => "Turn failed".into(),
            ("cancelled", None) => "Turn cancelled".into(),
            ("unknown", None) => "Check the outcome in OMP".into(),
            _ => return Err(OFFLINE.into()),
        };
        #[cfg(unix)]
        let key = Sha256::digest(format!("{process}:{}", self.instance));
        // Windows estimates boot time independently in each observer. Bind the
        // same turn across CLI, desktop and host to its actual creation time.
        #[cfg(windows)]
        let key = Sha256::digest(format!(
            "{}:{}:{}",
            process.pid, process.started_us, self.instance
        ));
        let id = format!("omp:{}", URL_SAFE_NO_PAD.encode(key));
        Ok(Item {
            title: self
                .title
                .as_deref()
                .and_then(feed::session_title)
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    format!("{} · OMP", self.project.as_deref().unwrap_or("Terminal"))
                }),
            id,
            revision: self.revision,
            source: "OMP".into(),
            harness: "OMP".into(),
            model: self.model,
            project: self.project,
            evidence: self.evidence.or_else(|| Evidence::status(&state)),
            state,
            detail,
            updated_ms: self.updated_ms,
            workers: self.workers,
            action: self.action,
            choices: self.choices,
        })
    }
}

#[cfg(unix)]
fn directory() -> PathBuf {
    PathBuf::from(format!("/private/tmp/haste-omp-{}", unsafe {
        libc::geteuid()
    }))
}

#[cfg(unix)]
fn owners() -> Result<Vec<ProcessId>, String> {
    let dir = directory();
    let info = match dir.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(OFFLINE.into()),
        Ok(info) => info,
    };
    if !info.is_dir() || info.uid() != unsafe { libc::geteuid() } || info.mode() & 0o077 != 0 {
        return Err(OFFLINE.into());
    }
    if dir.read_dir().map_err(|_| OFFLINE)?.next().is_none() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    for process in inventory::omp_processes()? {
        let path = dir.join(format!("{}.sock", process.pid));
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket() && m.uid() == info.uid())
        {
            result.push(process);
        }
    }
    Ok(result)
}

async fn sessions() -> Result<Vec<ProcessId>, String> {
    tokio::task::spawn_blocking(owners)
        .await
        .map_err(|_| OFFLINE)?
}

#[cfg(unix)]
fn peer(socket: &UnixStream, process: ProcessId) -> bool {
    let mut pid: libc::pid_t = 0;
    let mut len = size_of_val(&pid) as libc::socklen_t;
    let status = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&mut pid as *mut libc::pid_t).cast(),
            &mut len,
        )
    };
    status == 0
        && len as usize == size_of_val(&pid)
        && pid as u32 == process.pid
        && inventory::process_start_us(process.pid) == Some(process.started_us)
        && crate::platform::macos::executable_path(process.pid)
            .is_some_and(|path| path.ends_with("/omp"))
}

#[cfg(unix)]
async fn connect(process: ProcessId) -> Result<UnixStream, String> {
    let socket = UnixStream::connect(directory().join(format!("{}.sock", process.pid)))
        .await
        .map_err(|_| OFFLINE)?;
    if !peer(&socket, process) {
        return Err(STALE.into());
    }
    Ok(socket)
}

enum Request<'a> {
    Snapshot,
    Answer(&'a [u8], &'a [String]),
    Respond(&'a [u8]),
}

async fn exchange(process: ProcessId, request: Request<'_>) -> Result<Vec<u8>, String> {
    let mut socket = connect(process).await?;
    let (bytes, failure, limit) = match request {
        Request::Snapshot => (&b"{\"v\":1,\"op\":\"read\"}\n"[..], OFFLINE, 32 * 1024),
        Request::Answer(bytes, excluded) => {
            inventory::revalidate(excluded)?;
            (bytes, OFFLINE, MAX_ANSWER_LINE)
        }
        Request::Respond(bytes) => {
            feed::validate_access("OMP")?;
            (bytes, UNKNOWN, 32 * 1024)
        }
    };
    socket.write_all(bytes).await.map_err(|_| failure)?;
    let mut line = Vec::new();
    BufReader::new(socket.take(limit))
        .read_until(b'\n', &mut line)
        .await
        .map_err(|_| failure)?;
    if line.last() != Some(&b'\n') {
        return Err(failure.into());
    }
    Ok(line)
}

async fn read(process: ProcessId) -> Result<(ProcessId, String, Item), String> {
    let line = timeout(
        Duration::from_millis(600),
        exchange(process, Request::Snapshot),
    )
    .await
    .map_err(|_| OFFLINE)??;
    let snapshot: Snapshot = serde_json::from_slice(&line).map_err(|_| OFFLINE)?;
    Ok((
        process,
        snapshot.instance.clone(),
        snapshot.project(process)?,
    ))
}

pub(super) async fn snapshot() -> Result<Vec<Item>, String> {
    let sessions = sessions().await?;
    let mut updates = stream::iter(sessions).map(read).buffer_unordered(16);
    let mut items = Vec::new();
    let mut failed = false;
    while let Some(update) = updates.next().await {
        match update {
            Ok((_, _, item)) => items.push(item),
            Err(_) => failed = true,
        }
    }
    if failed && items.is_empty() {
        return Err(OFFLINE.into());
    }
    Ok(items)
}

async fn lookup(id: &str) -> Result<(ProcessId, String, Item), String> {
    let mut updates = stream::iter(sessions().await?)
        .map(read)
        .buffer_unordered(16);
    while let Some(update) = updates.next().await {
        let Ok((process, instance, item)) = update else {
            continue;
        };
        if item.id == id {
            return Ok((process, instance, item));
        }
    }
    Err(STALE.into())
}

fn decode_answer(line: &[u8], instance: &str, revision: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reply<'a> {
        v: u8,
        instance: &'a str,
        revision: &'a str,
        answer: String,
    }
    let reply: Reply<'_> = serde_json::from_slice(line).map_err(|_| NO_ANSWER)?;
    if reply.v != 1 || reply.instance != instance || reply.revision != revision {
        return Err(STALE.into());
    }
    let text = reply.answer;
    if text.len() > MAX_ANSWER || text.contains('\0') || text.trim().is_empty() {
        return Err(NO_ANSWER.into());
    }
    Ok(text)
}

pub(super) async fn answer(id: &str, revision: &str) -> Result<String, String> {
    // Check exclusions and lock state, not the mutation approval policy. The
    // owner lookup also checks the terminal's parent chain on both platforms.
    let excluded = inventory::settings()?.excluded_apps;
    if !inventory::allowed_name("OMP", &excluded) {
        return Err(NO_ANSWER.into());
    }
    let (process, instance, item) = lookup(id).await?;
    if item.state != "finished" || item.revision != revision {
        return Err(STALE.into());
    }
    let mut bytes = serde_json::to_vec(&serde_json::json!({
        "v": 1, "op": "read_answer", "instance": instance, "revision": revision
    }))
    .map_err(|_| NO_ANSWER)?;
    bytes.push(b'\n');
    let line = timeout(
        Duration::from_secs(2),
        exchange(process, Request::Answer(&bytes, &excluded)),
    )
    .await
    .map_err(|_| OFFLINE)??;
    inventory::revalidate(&excluded)?;
    decode_answer(&line, &instance, revision)
}

pub(super) async fn respond(
    id: &str,
    revision: &str,
    action: &str,
    text: &str,
) -> Result<String, String> {
    let (process, instance, item) = lookup(id).await?;
    if !feed::matches(&item, revision, action, text) {
        return Err(STALE.into());
    }
    let mut bytes = serde_json::to_vec(&serde_json::json!({
        "v": 1, "op": action, "instance": instance, "revision": revision, "text": text
    }))
    .map_err(|_| STALE)?;
    bytes.push(b'\n');
    let line = timeout(
        Duration::from_secs(2),
        exchange(process, Request::Respond(&bytes)),
    )
    .await
    .map_err(|_| UNKNOWN)??;
    let reply: serde_json::Value = serde_json::from_slice(&line).map_err(|_| UNKNOWN)?;
    match reply["status"].as_str() {
        Some("accepted") if action == "stop" => Ok("OMP received your stop request.".into()),
        Some("accepted") => Ok("OMP received your reply.".into()),
        Some("stale") => Err(STALE.into()),
        _ => Err(UNKNOWN.into()),
    }
}
