//! Read-only terminal observations. Listing never reads a screen. Run both
//! entry points on a worker, and request a preview only for an explicit click.

use crate::daemon::inventory;
#[cfg(any(target_os = "macos", test))]
use crate::daemon::inventory::{Inventory, ProcessId, Terminal};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
#[cfg(target_os = "macos")]
use std::{process::Command, time::Duration};

const UNAVAILABLE: &str = "Could not read this terminal screen.";
#[cfg(target_os = "macos")]
const TIMEOUT: Duration = Duration::from_millis(650);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pane {
    pub app: String,
    pub session: String,
    pub window: String,
    pub label: String,
    pub id: String,
    pub attached: bool,
}

pub(super) fn opaque(identity: impl Serialize) -> String {
    let bytes = serde_json::to_vec(&identity).expect("serializable terminal identity");
    URL_SAFE_NO_PAD.encode(Sha256::digest(bytes))
}

#[cfg(any(target_os = "macos", test))]
fn tmux(inv: &Inventory) -> impl Iterator<Item = (Pane, ProcessId, u32)> + '_ {
    inv.terminals.iter().filter_map(|terminal| {
        let Terminal::TmuxPane {
            server,
            child,
            session,
            window,
            pane,
            attached,
        } = *terminal
        else {
            return None;
        };
        let row = Pane {
            app: "tmux".into(),
            session: format!("Session ${session}"),
            window: format!("Window @{window}"),
            label: format!("Pane %{pane}"),
            id: opaque(("tmux", server, session, window, pane, child)),
            attached,
        };
        Some((row, server, pane))
    })
}

pub(super) fn compi_allowed(excluded: &[String]) -> bool {
    ["Compi", "com.compi.app", "compi-daemon"]
        .iter()
        .all(|name| inventory::allowed_name(name, excluded))
}

// Never run a PATH entry, shell shim or inherited --connect target. Use only
// the running installed application and its existing, private default socket.

#[cfg(target_os = "macos")]
fn compi_client(inv: &Inventory, excluded: &[String]) -> Option<(Command, String)> {
    use crate::platform::macos;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use std::path::Path;
    if !compi_allowed(excluded) {
        return None;
    }
    let app = inv
        .apps
        .iter()
        .find(|app| app.name.eq_ignore_ascii_case("Compi"))?;
    let uid = unsafe { libc::geteuid() };
    let binary = macos::executable_path(app.process.pid)?;
    let path = Path::new(&binary);
    let home = std::env::home_dir()?;
    let suffix = "Applications/Compi.app/Contents/MacOS/compi";
    if path != Path::new("/").join(suffix) && path != home.join(suffix) {
        return None;
    }
    let file = path.symlink_metadata().ok()?;
    let runtime = format!("/private/tmp/compi-{uid}");
    let directory = Path::new(&runtime);
    let dir = directory.symlink_metadata().ok()?;
    let socket = directory.join("default.sock").symlink_metadata().ok()?;
    if !file.is_file()
        || (file.uid() != uid && file.uid() != 0)
        || file.mode() & 0o022 != 0
        || !dir.is_dir()
        || dir.uid() != uid
        || dir.mode() & 0o077 != 0
        || !socket.file_type().is_socket()
        || socket.uid() != uid
        || inventory::process_start_us(app.process.pid)? != app.process.started_us
    {
        return None;
    }
    let host = format!("mac:{}:{}:{}", app.process, socket.dev(), socket.ino());
    let mut command = Command::new(path);
    command
        .env_clear()
        .env("HOME", home)
        .env("COMPI_RUNTIME_DIR", directory)
        .current_dir("/")
        .args(["--instance", "", "--json"]);
    Some((command, host))
}

#[derive(Deserialize)]
struct Reply<T> {
    ok: bool,
    result: T,
}

// Only project identity and status. In particular do not deserialize chat
// contents, working directories, titles, command lines or tab names.
#[derive(Deserialize)]
struct Row<'a> {
    workspace_id: &'a str,
    tab_id: &'a str,
    pane_id: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    surface_id: Option<&'a str>,
    #[serde(borrow)]
    surface: Option<Surface<'a>>,
    #[serde(borrow)]
    metadata: Option<Metadata<'a>>,
    #[serde(borrow)]
    program_status: Option<Vec<Program<'a>>>,
}

#[derive(Deserialize)]
struct Surface<'a> {
    id: Option<&'a str>,
    process_lifetime_id: Option<&'a str>,
    status: &'a str,
    attached: bool,
}

#[derive(Deserialize)]
struct Metadata<'a> {
    #[serde(borrow)]
    surface_id: Option<&'a str>,
    process_lifetime_id: Option<&'a str>,
}

#[derive(Deserialize)]
struct Program<'a> {
    #[serde(borrow)]
    app: Option<&'a str>,
}

fn program_allowed(app: &str, excluded: &[String]) -> bool {
    inventory::allowed_name(app, excluded)
        && (!(app.eq_ignore_ascii_case("claude") || app.eq_ignore_ascii_case("Claude Code"))
            || (inventory::allowed_name("claude", excluded)
                && inventory::allowed_name("Claude Code", excluded)))
}

fn native_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

// Keep native selectors worker-local. SSH uses the same projection with its
// own host identity and obtains a fresh selector on each requested read.
pub(super) fn compi_panes(bytes: &[u8], excluded: &[String], host: &str) -> Vec<(Pane, String)> {
    if !compi_allowed(excluded) || host.is_empty() {
        return Vec::new();
    }
    let Ok(Reply {
        ok: true,
        result: rows,
    }) = serde_json::from_slice::<Reply<Vec<Row<'_>>>>(bytes)
    else {
        return Vec::new();
    };
    let mut workspaces = HashMap::new();
    let mut tabs = HashMap::new();
    let mut seen = HashSet::new();
    let mut panes = Vec::new();
    for row in rows {
        if !seen.insert(row.pane_id) {
            return Vec::new(); // ambiguous CLI selector
        }
        let next = workspaces.len() + 1;
        let (session, tab_count) = workspaces.entry(row.workspace_id).or_insert((next, 0usize));
        let (tab, index) = tabs
            .entry((row.workspace_id, row.tab_id))
            .or_insert_with(|| {
                *tab_count += 1;
                (*tab_count, 0usize)
            });
        *index += 1;
        let Some(surface) = row.surface else { continue };
        let Some(surface_id) = row.surface_id.or(surface.id) else {
            continue;
        };
        let metadata_id = row.metadata.as_ref().and_then(|m| m.surface_id);
        let metadata_life = row.metadata.and_then(|m| m.process_lifetime_id);
        let Some(life) = surface.process_lifetime_id.or(metadata_life) else {
            continue;
        };
        if row.kind != "terminal"
            || surface.status != "running"
            || surface.id.is_some_and(|id| id != surface_id)
            || metadata_id.is_some_and(|id| id != surface_id)
            || metadata_life.is_some_and(|id| id != life)
            || !native_id(row.pane_id)
            || row.workspace_id.is_empty()
            || row.tab_id.is_empty()
            || surface_id.is_empty()
            || life.is_empty()
            || row
                .program_status
                .iter()
                .flatten()
                .filter_map(|p| p.app)
                .any(|app| !program_allowed(app, excluded))
        {
            continue;
        }
        let pane = Pane {
            app: "Compi".into(),
            session: format!("Workspace {session}"),
            window: format!("Tab {tab}"),
            label: format!("Pane {index}"),
            id: opaque((
                "compi",
                host,
                row.workspace_id,
                row.tab_id,
                row.pane_id,
                surface_id,
                life,
            )),
            attached: surface.attached,
        };
        panes.push((pane, row.pane_id.to_owned()));
    }
    panes
}

#[cfg(target_os = "macos")]
fn list(mut command: Command, host: &str, excluded: &[String]) -> Vec<(Pane, String)> {
    let Some(bytes) =
        inventory::bounded_output(command.args(["pane", "list"]), 2 * 1024 * 1024, TIMEOUT)
    else {
        return Vec::new();
    };
    compi_panes(&bytes, excluded, host)
}

#[cfg(target_os = "macos")]
pub fn panes(inv: &Inventory) -> Vec<Pane> {
    let Ok(policy) = inventory::settings() else {
        return Vec::new();
    };
    let excluded = &policy.excluded_apps;
    let mut rows = Vec::new();
    if let Some((command, host)) = compi_client(inv, excluded) {
        rows.extend(
            list(command, &host, excluded)
                .into_iter()
                .map(|(pane, _)| pane),
        );
    }
    if inventory::allowed_name("tmux", excluded) {
        rows.extend(tmux(inv).map(|(pane, _, _)| pane));
    }
    if inventory::revalidate(excluded).is_err() {
        rows.clear();
    }
    rows
}

// Resolve from fresh inventory, never parse a UI-provided ID as an argument.
// Repeating the resolution after the read also rejects a respawn or move.
#[cfg(target_os = "macos")]
fn selected(pane: &Pane, excluded: &[String]) -> Result<Command, String> {
    const STALE: &str = "The terminal changed or is unavailable. Refresh Machines.";
    let inv = Inventory::capture()?;
    match pane.app.as_str() {
        "tmux" if inventory::allowed_name("tmux", excluded) => {
            let (_, server, id) = tmux(&inv).find(|(row, _, _)| row == pane).ok_or(STALE)?;
            let mut command = inventory::tmux_client(server).ok_or(STALE)?;
            command.args(["capture-pane", "-p", "-t", &format!("%{id}")]);
            Ok(command)
        }
        "Compi" => {
            let (command, host) = compi_client(&inv, excluded).ok_or(STALE)?;
            let (_, id) = list(command, &host, excluded)
                .into_iter()
                .find(|(row, _)| row == pane)
                .ok_or(STALE)?;
            let (mut command, current) = compi_client(&inv, excluded).ok_or(STALE)?;
            if current != host {
                return Err(STALE.into());
            }
            command.args([
                "--pane", &id, "pane", "capture", "--scope", "screen", "--format", "text",
            ]);
            Ok(command)
        }
        _ => Err(STALE.into()),
    }
}

#[cfg(target_os = "macos")]
pub fn capture(pane: &Pane) -> Result<String, String> {
    const SCREEN_LIMIT: u64 = 256 * 1024;
    let excluded = inventory::settings()?.excluded_apps;
    let mut command = selected(pane, &excluded)?;
    inventory::revalidate(&excluded)?;
    let bytes =
        inventory::bounded_output(&mut command, SCREEN_LIMIT, TIMEOUT).ok_or(UNAVAILABLE)?;
    selected(pane, &excluded)?;
    inventory::revalidate(&excluded)?;
    if pane.app == "Compi" {
        compi_text(&bytes)
    } else {
        String::from_utf8(bytes)
            .map(screen)
            .map_err(|_| UNAVAILABLE.into())
    }
}

pub(super) fn compi_text(bytes: &[u8]) -> Result<String, String> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Screen {
        Capture { text: String },
        Text(String),
    }
    match serde_json::from_slice::<Reply<Screen>>(bytes) {
        Ok(Reply {
            ok: true,
            result: Screen::Capture { text } | Screen::Text(text),
        }) => Ok(screen(text)),
        _ => Err(UNAVAILABLE.into()),
    }
}

// Both clients are explicitly in plain-text mode. Do not display embedded
// terminal instructions (including OSC hyperlink targets) or bidi overrides.
pub(super) fn screen(mut text: String) -> String {
    const LIMIT: usize = 16 * 1024;
    enum State {
        Plain,
        Escape,
        Csi,
        String,
        StringEscape,
    }
    use State::*;
    let mut state = Plain;
    text.retain(|ch| {
        state = match (&state, ch) {
            (String | StringEscape, '\u{7}' | '\u{9c}') | (StringEscape, '\\') => Plain,
            (String | StringEscape, '\u{1b}') => StringEscape,
            (String | StringEscape, _) => String,
            (_, '\u{1b}') => Escape,
            (_, '\u{9b}') | (Escape, '[') => Csi,
            (_, '\u{90}' | '\u{98}' | '\u{9d}'..='\u{9f}')
            | (Escape, 'P' | 'X' | ']' | '^' | '_') => String,
            (Csi, '@'..='~') => Plain,
            (Csi, _) => Csi,
            (Escape, ' '..='/') => Escape,
            (Escape, _) => Plain,
            (Plain, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') => Plain,
            (Plain, _) => return !ch.is_control() || matches!(ch, '\n' | '\t'),
        };
        false
    });
    text.truncate(text.floor_char_boundary(LIMIT));
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listing(life: &str, pane: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"ok":true, "result":[
            {"workspace_id":"ws", "tab_id":"tab", "pane_id":"chat", "type":"content",
                "content":{"kind":"chat","folder":"/private/path"}},
            {"workspace_id":"ws", "tab_id":"tab", "pane_id":pane, "type":"terminal",
                "surface_id":"surface", "surface":{"status":"running","attached":false},
                "metadata":{"surface_id":"surface","process_lifetime_id":life},
                "program_status":[{"app":"claude","message":"private"}]}
        ]}))
        .unwrap()
    }

    #[test]
    fn compi_selectors_are_host_and_lifetime_scoped_and_filter_protected_content() {
        let bytes = listing("a", "pane-1");
        let rows = compi_panes(&bytes, &[], "host");
        let [(pane, id)] = &rows[..] else {
            panic!("expected just the terminal")
        };
        assert_eq!(id, "pane-1");
        assert_eq!(pane.label, "Pane 2");
        assert!(!pane.attached);
        assert!(!format!("{pane:?}").contains("private"));
        assert_ne!(pane.id, compi_panes(&bytes, &[], "other")[0].0.id);
        assert_ne!(pane.id, compi_panes(&listing("b", id), &[], "host")[0].0.id);
        for app in ["Compi", "com.compi.app", "Claude Code"] {
            assert!(compi_panes(&bytes, &[app.into()], "host").is_empty());
        }
        for invalid in ["--help", "pane-1;id", "chat"] {
            assert!(compi_panes(&listing("a", invalid), &[], "host").is_empty());
        }
    }

    #[test]
    fn stale_metadata_cannot_authorize_a_replacement_surface() {
        let mut wire: serde_json::Value =
            serde_json::from_slice(&listing("old", "pane-1")).unwrap();
        wire["result"][1]["surface"]["process_lifetime_id"] = json!("new");
        assert!(compi_panes(&serde_json::to_vec(&wire).unwrap(), &[], "host").is_empty());
    }

    #[test]
    fn respawning_in_the_same_tmux_pane_invalidates_its_preview() {
        let server = ProcessId {
            boot: uuid::Uuid::nil(),
            pid: 42,
            started_us: 1,
        };
        let row = |started_us| {
            let terminal = Terminal::TmuxPane {
                server,
                child: ProcessId {
                    pid: 43,
                    started_us,
                    ..server
                },
                session: 1,
                window: 1,
                pane: 1,
                attached: true,
            };
            let inv = Inventory {
                terminals: vec![terminal],
                apps: vec![],
                windows: vec![],
                processes: vec![],
                agents: vec![],
            };
            let (pane, _, _) = tmux(&inv).next().unwrap();
            pane
        };
        assert_ne!(row(2).id, row(3).id);
    }

    #[test]
    fn plain_screen_hides_osc_targets_and_cuts_only_at_character_boundaries() {
        let bytes = serde_json::to_vec(&json!({"ok":true, "result":{
            "text":"\u{1b}[31mred\u{1b}[0m\r\n\u{1b}]8;;secret\u{1b}\\link\u{1b}]8;;\u{7}\u{202e}"
        }}))
        .unwrap();
        assert_eq!(compi_text(&bytes).unwrap(), "red\nlink");
        assert!(compi_text(br#"{"ok":false,"result":"private"}"#).is_err());
        assert_eq!(screen("界".repeat(6000)), "界".repeat(16384 / 3));
    }
}
