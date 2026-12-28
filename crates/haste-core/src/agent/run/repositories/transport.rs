//! One fixed interpreter and protocol for both destinations. Neither ssh's
//! remote command nor an agent's argv interpolates any part of a request.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const WORKER: &[u8] = include_bytes!("worker.py");
// Read one *fixed* program line only. The next line is JSON, never source.
const BOOT: &str = "import base64,sys;exec(base64.b64decode(sys.stdin.buffer.readline()))";
const IO: &str = "Couldn't reach the worker. Check Python 3, Git and the connection.";
const UNCERTAIN: &str = "Could not verify every edit. Check the working tree before retrying.";

impl Destination {
    fn command(&self) -> Command {
        match self {
            Self::Local => {
                #[cfg(windows)]
                let mut cmd = {
                    let mut c = Command::new(r"C:\Windows\py.exe");
                    c.arg("-3");
                    c.creation_flags(0x08000000); // CREATE_NO_WINDOW
                    c
                };
                #[cfg(not(windows))]
                let mut cmd = Command::new("/usr/bin/python3");
                cmd.args(["-I", "-B", "-S", "-c", BOOT]);
                cmd
            }
            #[cfg(target_os = "macos")]
            Self::Ssh(host) => {
                let mut cmd = Command::new("/usr/bin/ssh");
                // Same one-hop restrictions as Machines' observation channel.
                cmd.args([
                    "-T",
                    "-a",
                    "-x",
                    "-S",
                    "none",
                    "-oBatchMode=yes",
                    "-oStrictHostKeyChecking=yes",
                    "-oUpdateHostKeys=no",
                    "-oVerifyHostKeyDNS=no",
                    "-oClearAllForwardings=yes",
                    "-oTunnel=no",
                    "-oPermitLocalCommand=no",
                    "-oControlMaster=no",
                    "-oControlPersist=no",
                    "-oForkAfterAuthentication=no",
                    "-oConnectTimeout=5",
                    "-oConnectionAttempts=1",
                    "-oPreferredAuthentications=publickey",
                    "-oAddKeysToAgent=no",
                    "--",
                ])
                .arg(&host.alias)
                .arg(if host.windows {
                    format!(r#"C:\Windows\py.exe -3 -I -B -S -c "{BOOT}""#)
                } else {
                    format!("/usr/bin/python3 -I -B -S -c '{BOOT}'")
                })
                .env("SSH_ASKPASS_REQUIRE", "never");
                cmd
            }
        }
    }
}

struct Pipe {
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    child: Option<Child>,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        // Signal the worker first, even when the outer task was dropped in the
        // middle of a read. Give its watchdog a chance to kill the agent group.
        drop(self.input.take());
        if let Some(mut child) = self.child.take() {
            tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
            });
        }
    }
}

impl Pipe {
    async fn start(dest: &Destination, request: Value) -> Result<Self, &'static str> {
        let mut child = dest
            .command()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| IO)?;
        let mut pipe = Self {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child: Some(child),
        };
        let input = pipe.input.as_mut().unwrap();
        let body = format!("{}\n{request}\n", STANDARD.encode(WORKER));
        input.write_all(body.as_bytes()).await.map_err(|_| IO)?;
        Ok(pipe)
    }

    async fn reply(&mut self) -> Result<Value, &'static str> {
        let mut bytes = Vec::new();
        (&mut self.output)
            .take(32768)
            .read_until(b'\n', &mut bytes)
            .await
            .map_err(|_| IO)?;
        if bytes.last() != Some(&b'\n') {
            return Err(IO);
        }
        let response: Value = serde_json::from_slice(&bytes).map_err(|_| IO)?;
        if let Some(code) = response.get("error") {
            return Err(match code.as_str() {
                Some("root") => "A project root is no longer available or contains a link.",
                Some("many") => "Too many entries. Choose a smaller project root or checkout.",
                Some("git") => "Git couldn't read the checkout or verify the changes.",
                Some("source") => "No clean tracked source files available to edit.",
                Some("agent") => "Check the agent version and sign-in on the destination.",
                Some("limit") => "Response exceeded the task limit.",
                Some("invalid") => "Unsafe or unclear edit proposal. Nothing applied.",
                Some("empty") => "Agent proposed no changes.",
                Some("changed") => "The checkout or installed agent changed. Review again.",
                _ => IO,
            });
        }
        Ok(response)
    }

    async fn finish(mut self) -> Result<(), &'static str> {
        drop(self.input.take());
        let status = self.child.as_mut().unwrap().wait().await.map_err(|_| IO)?;
        self.child.take();
        if status.success() {
            Ok(())
        } else {
            Err(IO)
        }
    }
}

#[derive(serde::Deserialize)]
pub(super) struct Scan {
    pub repos: Vec<Checkout>,
    pub agents: std::collections::BTreeMap<String, String>,
}

fn identifier(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) async fn scan(
    dest: &Destination,
    roots: &[String],
    agents: &[Agent],
) -> Result<Scan, &'static str> {
    let mut pipe = Pipe::start(dest, json!({"roots": roots, "agents": agents})).await?;
    let data: Scan = serde_json::from_value(pipe.reply().await?).map_err(|_| IO)?;
    pipe.finish().await?;
    if data.repos.iter().enumerate().any(|(i, repo)| {
        !identifier(&repo.id)
            || !label(&repo.name)
            || data.repos[..i].iter().any(|r| r.id == repo.id)
    }) || data.agents.values().any(|v| !identifier(v))
    {
        return Err(
            "A checkout name or worker identity can't be safely reviewed. Choose a narrower root.",
        );
    }
    Ok(data)
}

#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
pub(super) struct Stats {
    pub files: u32,
    pub added: u32,
    pub removed: u32,
}

impl Stats {
    fn parse(value: &Value) -> Result<Self, &'static str> {
        let stats = Self::deserialize(value).map_err(|_| IO)?;
        let lines = stats.added.saturating_add(stats.removed);
        if (1..=12).contains(&stats.files) && (stats.files..=1000).contains(&lines) {
            Ok(stats)
        } else {
            Err(IO)
        }
    }
}

use serde::Deserialize;

pub(super) async fn edit(
    dest: &Destination,
    request: Value,
    policy: &Policy,
) -> Result<Stats, &'static str> {
    policy.current()?;
    let mut pipe = Pipe::start(dest, request).await?;
    let response = pipe.reply().await?;
    let stats = Stats::parse(&response["prepared"])?;
    // Recheck on the controller, not in model-controlled text or on the host.
    policy.current()?;
    pipe.input
        .as_mut()
        .unwrap()
        .write_all(b"apply\n")
        .await
        .map_err(|_| UNCERTAIN)?;
    let response = pipe.reply().await.map_err(|_| UNCERTAIN)?;
    if Stats::parse(&response["verified"]).ok().as_ref() != Some(&stats) {
        return Err(UNCERTAIN);
    }
    pipe.finish().await.map_err(|_| UNCERTAIN)?;
    Ok(stats)
}
