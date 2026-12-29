//! The only remote programs are fixed scripts. Their JSON arguments never
//! become SSH command-line text. Require the same remote account and OS on
//! every exchange, including after the time spent in the folder picker.
use super::workflow::{blocked, Folder, Request, Result};
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

const CONNECT: &str = "Couldn't verify the machine, account or software source. Check the SSH alias, known key, OS and non-admin account. Windows needs PowerShell and Linux needs Python 3 and user Flathub.";
const FAILED: &str = "Could not verify the package or destination. Check available space, an existing installation, signatures and user permissions on that machine before retrying.";

pub(super) enum Backend {
    Mac(mac::Brew),
    Remote(String),
}

impl Backend {
    pub async fn probe(req: &Request) -> Result<Self> {
        if req.host.is_none() {
            return mac::Brew::detect().map(Self::Mac);
        }
        let identity: String = remote(req, "probe", "", &Folder::default()).await?;
        if identity.len() != 64 || !identity.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(blocked(CONNECT));
        }
        Ok(Self::Remote(identity))
    }

    pub async fn list(&self, req: &Request, path: &Folder) -> Result<Vec<String>> {
        match self {
            Self::Mac(_) => mac::list(path),
            Self::Remote(identity) => remote(req, "list", identity, path).await,
        }
    }

    pub async fn apply(&self, req: &Request, path: &Folder) -> Result<String> {
        match self {
            Self::Mac(brew) => brew.apply(req, path).await,
            Self::Remote(identity) => {
                let action = if req.install { "install" } else { "download" };
                remote(req, action, identity, path).await
            }
        }
    }
}

async fn remote<T: serde::de::DeserializeOwned>(
    req: &Request,
    action: &str,
    identity: &str,
    path: &Folder,
) -> Result<T> {
    let host = req.host.as_ref().ok_or_else(|| blocked(CONNECT))?;
    let mut ssh = Command::new("/usr/bin/ssh");
    ssh.args([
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
        "-oConnectTimeout=4",
        "-oConnectionAttempts=1",
        "-oPreferredAuthentications=publickey",
        "-oAddKeysToAgent=no",
        "--",
    ])
    .arg(&host.alias)
    .env("SSH_ASKPASS_REQUIRE", "never");
    let args = json!({
        "action": action, "identity": identity, "folder": path.0,
        "package": if host.windows { req.app.winget.unwrap_or("Blender") } else { req.app.flatpak },
    })
    .to_string();
    let input = if host.windows {
        // A single compound input statement avoids cmd.exe's 8191-character
        // argument limit. Its only substitution is base64, decoded as data.
        ssh.arg(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe -NoLogo -NoProfile -NonInteractive -Command -");
        format!("& {{\n$p = ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}')))\n{}\n}}\n\n",
            STANDARD.encode(args), include_str!("windows.ps1").trim_end())
    } else {
        let script = include_str!("linux.py").replace('\'', "'\\''");
        ssh.arg(format!("/usr/bin/python3 -IBc '{script}'"));
        args
    };
    let error = match action {
        "probe" => CONNECT,
        "list" => {
            "Can't browse this folder. Choose an existing user folder without links or redirects."
        }
        _ => FAILED,
    };
    let bytes = output(ssh, input.as_bytes(), error).await?;
    serde_json::from_slice(&bytes).map_err(|_| blocked(error))
}

// A dropped wait must stop Homebrew's subprocesses too, not just the wrapper.
struct Group(i32);
impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: this is the new process group made only for this invocation.
        unsafe { libc::killpg(self.0, libc::SIGKILL) };
    }
}

pub(super) async fn output(mut command: Command, input: &[u8], error: &str) -> Result<Vec<u8>> {
    const MAX: u64 = 128 * 1024;
    let fail = || blocked(error);
    let mut child = command
        .process_group(0)
        .kill_on_drop(true)
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| fail())?;
    let group = Group(child.id().ok_or_else(fail)? as i32);
    let mut stdout = child.stdout.take().ok_or_else(fail)?.take(MAX + 1);
    let mut bytes = Vec::new();
    let stdin = child.stdin.take();
    tokio::try_join!(
        async {
            if let Some(mut pipe) = stdin {
                pipe.write_all(input).await.map_err(|_| fail())?;
            }
            Ok(())
        },
        async {
            stdout.read_to_end(&mut bytes).await.map_err(|_| fail())?;
            if bytes.len() as u64 > MAX {
                return Err(fail());
            }
            Ok(())
        }
    )?;
    let status = child.wait().await.map_err(|_| fail())?;
    std::mem::forget(group);
    if !status.success() {
        return Err(fail());
    }
    Ok(bytes)
}
