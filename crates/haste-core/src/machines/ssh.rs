//! Fixed, read-only observations over a user-configured OpenSSH alias. Blocking;
//! call on a worker. The alias and selection are never remote shell source.
use super::{
    terminal::{self, Pane},
    System,
};
use crate::daemon::feed::{Item, Worker};
use crate::daemon::inventory::{allowed_name, revalidate};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use std::{
    io::{self, Read, Write},
    process::{Command, Stdio},
    thread,
    time::Duration,
};
#[cfg(unix)]
use std::{os::{fd::AsRawFd, unix::process::CommandExt}, time::Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    pub alias: String,
    pub windows: bool,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub name: String,
    pub description: String,
    pub apps: Vec<String>,
    pub agents: Vec<String>,
    pub sessions: Vec<Item>,
    pub panes: Vec<Pane>,
    pub displays: Vec<String>,
    pub system: System,
}

const CHANGED: &str = "Terminal changed or unavailable. Refresh and select it again.";
const FAILED: &str =
    "SSH unavailable. Check the alias, known host key and noninteractive key authentication.";
const INVALID: &str = "Unexpected SSH response. Check the machine type and remote tools.";
const LIMIT: usize = 1024 * 1024;

#[derive(Deserialize)]
struct Report {
    name: String,
    description: Option<String>,
    cpu: Option<u8>,
    memory: Option<u8>,
    disk: Option<u8>,
    processes: Vec<String>,
    apps: Vec<String>,
    services: Vec<String>,
    network: Vec<String>,
    #[serde(default)]
    displays: Vec<String>,
    #[serde(default)]
    panes: Vec<Tmux>,
    before: Option<String>,
}

#[derive(Deserialize)]
struct Compi {
    before: Option<String>,
    capture: Option<String>,
    after: Option<String>,
}

#[derive(Deserialize)]
struct Tmux {
    session: u32,
    window: u32,
    pane: u32,
    attached: bool,
    id: String,
    label: String,
    text: Option<String>,
}

impl Tmux {
    fn project(self, host: &str, excluded: &[String]) -> Option<Pane> {
        if self.id.len() != 64
            || !self.id.bytes().all(|b| b.is_ascii_hexdigit())
            || !permitted("tmux", excluded)
            || !permitted(&self.label, excluded)
        {
            return None;
        }
        Some(Pane {
            app: "tmux".into(),
            session: format!("Session {}", self.session),
            window: format!("Window {}", self.window),
            label: self.label,
            id: format!("{host}:tmux:{}:{}", self.pane, self.id),
            attached: self.attached,
        })
    }
}

fn plain(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 256
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

fn permitted(name: &str, excluded: &[String]) -> bool {
    plain(name) && !name.contains(['/', '\\']) && allowed_name(name, excluded)
}

fn agent(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_lowercase().as_str() {
        "omp" => "OMP",
        "codex" => "Codex",
        "claude" => "Claude Code",
        "opencode" => "OpenCode",
        "pi" => "Pi",
        _ => return None,
    })
}

// A pane list identifies open chats without fetching saved threads or drafts.
// It is not a revision-checked reply channel. Do not copy titles, paths or prompts.
fn sessions(bytes: &[u8], excluded: &[String], host: &str) -> Vec<Item> {
    #[derive(Deserialize)]
    struct List {
        ok: bool,
        result: Vec<Row>,
    }
    #[derive(Deserialize)]
    struct Row {
        #[serde(rename = "type")]
        kind: String,
        content: Option<Content>,
        program_status: Option<Vec<Status>>,
    }
    #[derive(Deserialize)]
    struct Content {
        id: Option<String>,
        harness: Option<String>,
        environment: Option<Environment>,
    }
    #[derive(Deserialize)]
    struct Environment {
        #[serde(rename = "type")]
        kind: String,
    }
    #[derive(Deserialize)]
    struct Status {
        id: Option<String>,
        app: Option<String>,
        state: String,
    }
    fn state(report: &Status) -> &'static str {
        match report.state.as_str() {
            "working" => "working",
            "blocked" => "waiting",
            "done" => "finished",
            "error" => "failed",
            "idle" => "idle",
            _ => "unknown",
        }
    }
    let Ok(List { ok: true, result }) = serde_json::from_slice(bytes) else {
        return Vec::new();
    };
    let harness = |name: &str| {
        agent(name).filter(|canonical| permitted(canonical, excluded) && permitted(name, excluded))
    };
    let mut items = Vec::new();
    for row in result {
        if row.kind != "chat" {
            continue;
        }
        let Some(Content {
            id: Some(id),
            harness: Some(name),
            environment: Some(env),
        }) = row.content
        else {
            continue;
        };
        let Some(name) = harness(&name) else {
            continue;
        };
        if env.kind != "host" || !plain(&id) {
            continue;
        }
        let reports = row.program_status.unwrap_or_default();
        if reports
            .iter()
            .filter_map(|s| s.app.as_deref())
            .any(|a| !permitted(a, excluded) || agent(a).is_some_and(|n| !permitted(n, excluded)))
        {
            continue;
        }
        let mut roots = reports
            .iter()
            .filter(|r| r.id.is_none() && r.app.as_deref().and_then(harness) == Some(name));
        let Some(root) = roots.next() else {
            continue;
        };
        if roots.next().is_some() {
            continue;
        }
        let workers = reports
            .iter()
            .filter(|r| r.id.is_some())
            .filter_map(|r| {
                let app = harness(r.app.as_deref()?)?;
                Some(Worker {
                    run: None,
                    name: app.into(),
                    harness: Some(app.into()),
                    model: None,
                    state: state(r).into(),
                })
            })
            .collect();
        let key = super::terminal::opaque((host, &id, name));
        items.push(Item {
            id: key.clone(),
            title: format!("{name} session · {}", &key[..7]),
            state: state(root).into(),
            source: "Compi".into(),
            harness: name.into(),
            workers,
            revision: String::new(),
            model: None,
            project: None,
            detail: String::new(),
            updated_ms: 0,
            evidence: None,
            action: None,
            choices: vec![],
        });
    }
    items
}

impl Host {
    pub fn new(alias: &str, windows: bool) -> Result<Self, String> {
        let alias = alias.trim();
        validate(alias)?;
        Ok(Self {
            alias: alias.into(),
            windows,
        })
    }

    fn identity(&self) -> String {
        format!(
            "ssh:{}:{}",
            if self.windows { "windows" } else { "ubuntu" },
            self.alias
        )
    }

    pub fn inspect(&self, excluded: &[String]) -> Result<Snapshot, String> {
        let selection = match (
            !self.windows && permitted("tmux", excluded),
            terminal::compi_allowed(excluded),
        ) {
            (true, true) => "inspect:tc",
            (false, true) => "inspect:c",
            (true, false) => "inspect:t",
            (false, false) => "inspect:",
        };
        let report: Report = self.request(selection, excluded)?;
        self.project(report, excluded)
    }

    fn project(&self, mut report: Report, excluded: &[String]) -> Result<Snapshot, String> {
        if !plain(&report.name)
            || [report.cpu, report.memory, report.disk]
                .into_iter()
                .flatten()
                .any(|p| p > 100)
        {
            return Err(INVALID.into());
        }
        let host = self.identity();
        let mut panes = Vec::new();
        let mut live = Vec::new();
        if let Some(list) = report.before.filter(|_| terminal::compi_allowed(excluded)) {
            live = sessions(list.as_bytes(), excluded, &host);
            panes.extend(
                terminal::compi_panes(list.as_bytes(), excluded, &host)
                    .into_iter()
                    .map(|(pane, _)| pane),
            );
        }
        if !self.windows {
            panes.extend(
                report
                    .panes
                    .into_iter()
                    .filter_map(|p| p.project(&host, excluded)),
            );
        }
        report.apps.retain(|name| permitted(name, excluded));
        report.processes.retain(|name| {
            permitted(name, excluded) && agent(name).is_none_or(|a| permitted(a, excluded))
        });
        report.services.retain(|name| {
            permitted(name, excluded) && permitted(name.trim_end_matches(".service"), excluded)
        });
        report.network.retain(|name| plain(name));
        report.displays.retain(|name| plain(name));
        let agents = report
            .processes
            .iter()
            .filter_map(|name| agent(name).map(String::from))
            .collect();
        Ok(Snapshot {
            name: report.name,
            description: report
                .description
                .filter(|s| plain(s))
                .unwrap_or_else(|| if self.windows { "Windows" } else { "Ubuntu" }.into()),
            apps: report.apps,
            agents,
            sessions: live,
            panes,
            displays: report.displays,
            system: System {
                cpu: report.cpu,
                memory: report.memory,
                disk: report.disk,
                processes: report.processes,
                services: report.services,
                network: report.network,
            },
        })
    }

    pub fn capture(&self, pane: &Pane, excluded: &[String]) -> Result<String, String> {
        if !permitted(&pane.app, excluded) || !permitted(&pane.label, excluded) {
            return Err(CHANGED.into());
        }
        let host = self.identity();
        if pane.app == "tmux" && !self.windows {
            let key = pane
                .id
                .strip_prefix(&format!("{host}:tmux:"))
                .and_then(|s| s.split_once(':'))
                .map(|(_, key)| key)
                .filter(|key| key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or(CHANGED)?;
            let mut row: Tmux = self.request(key, excluded)?;
            let text = row.text.take().ok_or(CHANGED)?;
            if row.project(&host, excluded).as_ref() != Some(pane) {
                return Err(CHANGED.into());
            }
            return Ok(terminal::screen(text));
        }
        if pane.app != "Compi" {
            return Err(CHANGED.into());
        }
        let lookup = |list: Option<String>| {
            let list = list?;
            terminal::compi_panes(list.as_bytes(), excluded, &host)
                .into_iter()
                .find_map(|(current, id)| (&current == pane).then_some(id))
        };
        let list: Compi = self.request("list", excluded)?;
        let id = lookup(list.before).ok_or(CHANGED)?;
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(CHANGED.into());
        }
        let captured: Compi = self.request(&format!("c:{id}"), excluded)?;
        if lookup(captured.before).as_ref() != Some(&id)
            || lookup(captured.after).as_ref() != Some(&id)
        {
            return Err(CHANGED.into());
        }
        terminal::compi_text(captured.capture.ok_or(CHANGED)?.as_bytes())
    }

    fn request<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
        excluded: &[String],
    ) -> Result<T, String> {
        validate(&self.alias)?; // Host fields are public; validate at the trust boundary too.
        revalidate(excluded)?;
        let mut cmd = Command::new(ssh_program());
        cmd.args([
            "-T",
            "-a",
            "-x",
            "-oBatchMode=yes",
            "-oStrictHostKeyChecking=yes",
            "-oUpdateHostKeys=no",
            "-oVerifyHostKeyDNS=no",
            "-oClearAllForwardings=yes",
            "-oPermitLocalCommand=no",
            "-oConnectTimeout=4",
            "-oConnectionAttempts=1",
            "-oPreferredAuthentications=publickey",
            "-oAddKeysToAgent=no",
        ]);
        #[cfg(not(windows))]
        cmd.args([
            "-S",
            "none",
            "-oTunnel=no",
            "-oControlMaster=no",
            "-oControlPersist=no",
            "-oForkAfterAuthentication=no",
        ]);
        cmd.args(["--"])
        .arg(&self.alias)
        .arg(remote(self.windows))
        .env("SSH_ASKPASS_REQUIRE", "never");
        let bytes = exchange(cmd, key)?;
        revalidate(excluded)?;
        serde_json::from_slice(&bytes).map_err(|_| INVALID.into())
    }
}

fn validate(alias: &str) -> Result<(), String> {
    if alias.len() > 253
        || !alias
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || !alias
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_'))
    {
        return Err("Enter an SSH alias, not a command, user name or URL.".into());
    }
    Ok(())
}

fn remote(windows: bool) -> String {
    if windows {
        let utf16: Vec<_> = include_str!("ssh/windows.ps1")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        format!(
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe -NoLogo -NoProfile -NonInteractive -EncodedCommand {}",
            STANDARD.encode(utf16)
        )
    } else {
        let source = include_str!("ssh/ubuntu.py").replace('\'', "'\\''");
        format!("/usr/bin/python3 -IBc '{source}'")
    }
}

// A blocking read or reader-thread join can outlive SSH if a helper inherits
// stdout. Poll a nonblocking pipe under the same deadline as the child.
fn ssh_program() -> &'static str {
    if cfg!(windows) {
        r"C:\Windows\System32\OpenSSH\ssh.exe"
    } else {
        "/usr/bin/ssh"
    }
}

#[cfg(windows)]
fn exchange(mut cmd: Command, key: &str) -> Result<Vec<u8>, String> {
    use std::os::windows::process::CommandExt;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(|_| FAILED)?;
    let mut stdin = child.stdin.take().ok_or(FAILED)?;
    let mut stdout = child.stdout.take().ok_or(FAILED)?;
    let key = key.to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let sent = (|| -> io::Result<()> {
            writeln!(stdin, "{key}")?;
            let mut data = Vec::new();
            let mut buf = [0; 8192];
            loop {
                match stdout.read(&mut buf)? {
                    0 => break,
                    n if data.len() + n > LIMIT => {
                        return Err(io::Error::other("SSH response exceeds the size limit."));
                    }
                    n => data.extend_from_slice(&buf[..n]),
                }
            }
            tx.send(Ok(data)).ok();
            Ok(())
        })();
        if let Err(error) = sent {
            tx.send(Err(error.to_string())).ok();
        }
    });
    let result = rx.recv_timeout(Duration::from_secs(12));
    let failed = !matches!(result, Ok(Ok(_)));
    if failed {
        let _ = child.kill();
    }
    let status = child.wait();
    match result {
        Ok(Ok(data)) if status.is_ok_and(|status| status.success()) => Ok(data),
        Ok(Err(error)) => Err(error),
        Err(_) => Err("SSH timed out.".into()),
        _ => Err(FAILED.into()),
    }
}

#[cfg(unix)]
fn exchange(mut cmd: Command, key: &str) -> Result<Vec<u8>, String> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|_| FAILED)?;
    let result = (|| -> io::Result<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_secs(12);
        writeln!(child.stdin.take().unwrap(), "{key}")?;
        let mut stdout = child.stdout.take().unwrap();
        // SAFETY: stdout owns this valid descriptor throughout the call.
        if unsafe { libc::fcntl(stdout.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut data = Vec::new();
        let mut buf = [0; 8192];
        while Instant::now() < deadline {
            match stdout.read(&mut buf) {
                Ok(0) => {
                    if let Some(status) = child.try_wait()? {
                        return if status.success() {
                            Ok(data)
                        } else {
                            Err(io::Error::other(FAILED))
                        };
                    }
                }
                Ok(n) => {
                    if data.len() + n > LIMIT {
                        return Err(io::Error::other("SSH response exceeds the size limit."));
                    }
                    data.extend_from_slice(&buf[..n]);
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
            thread::sleep(Duration::from_millis(15));
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "SSH timed out."))
    })();
    if result.is_err() && matches!(child.try_wait(), Ok(None)) {
        // SAFETY: this unreaped child leads a private process group.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.wait();
    }
    result.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ssh_options_and_shell_syntax() {
        for alias in [
            "",
            "-oProxyCommand=sh",
            "a\nb",
            "user@pc",
            "foo;id",
            "$(id)",
            "a:22",
        ] {
            assert!(Host::new(alias, false).is_err());
        }
        assert_eq!(
            Host::new("lab-pc_1.local", true).unwrap().alias,
            "lab-pc_1.local"
        );
        // cmd.exe limits command lines to 8191 characters.
        assert!(remote(true).len() < 8100);
    }

    #[test]
    fn remote_sessions_are_host_bound_without_prompts_or_reply_authority() {
        let list=br#"{"ok":true,"result":[{"type":"chat","content":{"id":"one","environment":{"type":"host"},"harness":"omp","folder":"private"},"program_status":[{"app":"OMP","state":"working","message":"private"},{"app":"claude","id":"child","state":"done"}]}]}"#;
        let items = sessions(list, &[], "pc");
        let item = &items[0];
        assert_eq!(item.state, "working");
        assert_eq!(item.workers[0].state, "finished");
        assert_ne!(item.id, sessions(list, &[], "ubuntu")[0].id);
        assert_eq!(item.available_action(), None);
        assert!(!format!("{item:?}").contains("private"));
        assert!(sessions(list, &["Claude Code".into()], "pc").is_empty());
    }

    #[test]
    fn exclusions_apply_to_all_name_projections() {
        let report=serde_json::from_str(r#"{"name":"pc","processes":["code","claude","codex","winlogon"],"apps":["Code","Explorer"],"network":[],"services":["code.service","sshd.service"]}"#).unwrap();
        let snapshot = Host::new("pc", true)
            .unwrap()
            .project(report, &["Visual Studio Code".into(), "Claude Code".into()])
            .unwrap();
        assert_eq!(snapshot.system.processes, ["codex"]);
        assert_eq!(snapshot.agents, ["Codex"]);
        assert_eq!(snapshot.apps, ["Explorer"]);
        assert_eq!(snapshot.system.services, ["sshd.service"]);
    }
}
