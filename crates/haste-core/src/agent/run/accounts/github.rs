//! A GitHub OAuth App, not a GitHub App installation, CLI token or PAT.
//! Only this module can use the saved token, and only to verify identity.
use super::*;
use serde::{Deserialize, Serialize};

mod device;

const ACCOUNT: &str = "github_oauth";
const STORE_ERROR: Failure = Failure::Stop("Could not access the local GitHub credential store.");
const CHANGED: Failure = Failure::Stop("The saved account changed. Check GitHub and try again.");
const CONFIGURE: &str = "To connect GitHub, configure HASTE_GITHUB_CLIENT_ID with your GitHub OAuth App's public client ID and enable Device Flow.";

// A second account task must not write a stale sign-in after a disconnect.
static ACCOUNT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Serialize, Deserialize)]
struct Session<'a> {
    client_id: &'a str,
    user_id: u64,
    token: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Cancelled,
    Expired,
    Unauthorized,
    Stop(&'static str),
}

type Result<T, E = Failure> = std::result::Result<T, E>;

pub(super) async fn account(run: &mut AgentRun, action: Action) -> RunOutcome {
    let note = match perform(run, action).await {
        Ok(summary) => return run.done(summary.into()),
        Err(Failure::Cancelled) => return RunOutcome::Cancelled,
        Err(Failure::Expired) => "The GitHub code expired. Say Connect GitHub for a new code.",
        Err(Failure::Unauthorized) => {
            "GitHub rejected the sign-in. Say Connect GitHub to authorize again."
        }
        Err(Failure::Stop(note)) => note,
    };
    RunOutcome::Stuck { note: note.into() }
}

async fn confirm(run: &mut AgentRun, prompt: &str, accept: &str) -> Result<()> {
    match run
        .choose(prompt.into(), vec![accept.into(), "Cancel".into()], true)
        .await
    {
        Some(0) if !run.cancel.is_cancelled() => {
            if Settings::load().is_excluded("GitHub") {
                return Err(Failure::Stop("GitHub is now excluded in Haste Settings."));
            }
            Ok(())
        }
        _ => Err(Failure::Cancelled),
    }
}

fn load() -> Result<Option<String>> {
    keychain::get_secret(ACCOUNT).map_err(|_| STORE_ERROR)
}

fn replace(before: Option<&str>, after: Option<&str>) -> Result<()> {
    // Keep the commit and readback together. No detached write after a task
    // cancellation, and no deletion of a different session after approval.
    if load()?.as_deref() != before {
        return Err(CHANGED);
    }
    match after {
        Some(value) => keychain::set_secret(ACCOUNT, value),
        None => keychain::delete_secret(ACCOUNT),
    }
    .map_err(|_| STORE_ERROR)?;
    if load()?.as_deref() != after {
        return Err(STORE_ERROR);
    }
    Ok(())
}

async fn perform(run: &mut AgentRun, action: Action) -> Result<&'static str> {
    let _guard = ACCOUNT_LOCK.try_lock().map_err(|_| {
        Failure::Stop("Another GitHub account task is active. Finish or stop it first.")
    })?;
    run.progress("Checking the saved GitHub account");
    let saved = tokio::task::spawn_blocking(load)
        .await
        .map_err(|_| STORE_ERROR)??;
    if action == Action::Disconnect {
        let Some(raw) = saved.as_deref() else {
            return Ok("No GitHub account saved in Haste on this computer.");
        };
        confirm(
            run,
            "Forget GitHub in Haste on this computer? Other devices, GitHub CLI and the GitHub grant won't change.",
            "Disconnect",
        ).await?;
        run.started();
        replace(Some(raw), None)?;
        return Ok("Removed this computer's Haste sign-in. Revoke the grant separately in GitHub Settings → Applications.");
    }
    if action == Action::Check && saved.is_none() {
        return Ok("No GitHub account saved in Haste on this computer.");
    }

    let previous = saved.as_deref().map(restore).transpose()?;
    // Status and local removal don't need the OAuth registration. For a new
    // connection, never borrow another app's registration or an ID from speech.
    let client_id = if action == Action::Connect {
        option_env!("HASTE_GITHUB_CLIENT_ID")
            .map(str::to_owned)
            .or_else(|| std::env::var("HASTE_GITHUB_CLIENT_ID").ok())
    } else {
        None
    };
    let client = device::client()?;
    if let Some(session) = &previous {
        if client_id
            .as_deref()
            .is_some_and(|id| session.client_id != id)
        {
            return Err(Failure::Stop(
                "The GitHub app changed. Disconnect GitHub before using a different app.",
            ));
        }
        run.progress("Verifying the saved GitHub identity and profile permission");
        match device::verify(&client, session.token, Some(session.user_id)).await {
            Ok(_) => return Ok("GitHub verified the saved account and read-only profile access."),
            Err(Failure::Unauthorized) if action == Action::Connect => {}
            Err(error) => return Err(error),
        }
    }

    let Some(client_id) = client_id else {
        return check_cli(run).await;
    };
    if !valid_id(&client_id) {
        return Err(Failure::Stop(CONFIGURE));
    }
    confirm(
        run,
        "Connect GitHub to Haste? Check the app on GitHub and allow only read-only profile access. Never share or dictate the code.",
        "Get code",
    ).await?;
    let token = match device::authorize(run, &client, &client_id).await {
        Err(Failure::Expired) => {
            confirm(
                run,
                "The GitHub code expired. Request a new one?",
                "New code",
            )
            .await?;
            device::authorize(run, &client, &client_id).await?
        }
        result => result?,
    };
    run.progress("Verifying GitHub identity and profile permission");
    let user = device::verify(&client, &token, previous.map(|s| s.user_id)).await?;
    // The public login is validated and shown only in the live review, not in
    // progress, task history or logs. Reuse is bound to the stable numeric ID.
    confirm(
        run,
        &format!("Save GitHub @{} for Haste on this computer? Cancel skips saving; manage grants on GitHub.", user.login),
        "Save account",
    ).await?;
    let session = Session {
        client_id: &client_id,
        user_id: user.id,
        token: &token,
    };
    let json = serde_json::to_string(&session).map_err(|_| STORE_ERROR)?;
    run.started();
    replace(saved.as_deref(), Some(&json))?;
    Ok("GitHub identity and read-only profile access verified. Saved on this computer.")
}

fn valid_id(id: &str) -> bool {
    id.len() == 20 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn restore(raw: &str) -> Result<Session<'_>> {
    serde_json::from_str::<Session>(raw)
        .ok()
        .filter(|s| valid_id(s.client_id) && s.user_id != 0 && device::valid_token(s.token))
        .ok_or(Failure::Stop(
            "The saved sign-in is unreadable. Disconnect GitHub, then connect again.",
        ))
}

// `gh auth login` may launch a browser and fall back to a plaintext file.
// Only offer a status check, never import the CLI's credentials into Haste.
async fn check_cli(run: &mut AgentRun) -> Result<&'static str> {
    use std::process::Stdio;
    let paths = if cfg!(windows) {
        &[r"C:\Program Files\GitHub CLI\gh.exe"][..]
    } else {
        &["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "/usr/bin/gh"][..]
    };
    let Some(path) = paths.iter().map(std::path::Path::new).find(|p| p.is_file()) else {
        return Err(Failure::Stop(CONFIGURE));
    };
    if run.settings.is_excluded("gh") || run.settings.is_excluded("GitHub CLI") {
        return Err(Failure::Stop(CONFIGURE));
    }
    confirm(
        run,
        "Haste needs its own GitHub OAuth app. Check the separate GitHub CLI sign-in instead? No credentials will be imported.",
        "Check GitHub CLI",
    ).await?;
    let live = Settings::load();
    if live.is_excluded("gh") || live.is_excluded("GitHub CLI") {
        return Err(Failure::Stop("GitHub CLI is excluded in Haste Settings."));
    }
    let mut cmd = tokio::process::Command::new(path);
    cmd.args(["auth", "status", "--active", "--hostname", "github.com"])
        .current_dir(path.parent().expect("absolute CLI path"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_HOST")
        .env_remove("GH_DEBUG")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PROMPT_DISABLED", "1")
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    run.progress("Checking GitHub CLI sign-in");
    match tokio::time::timeout(Duration::from_secs(15), cmd.status()).await {
        Ok(Ok(status)) if status.success() => Ok("GitHub CLI verified its own sign-in. Haste still needs HASTE_GITHUB_CLIENT_ID to connect separately."),
        _ => Err(Failure::Stop("Could not verify GitHub CLI. To connect Haste directly, configure HASTE_GITHUB_CLIENT_ID and enable Device Flow.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_unbound_or_non_oauth_credentials_before_reuse() {
        let mut session = json!({
            "client_id": "0123456789abcdefghij",
            "user_id": 3,
            "token": format!("gho_{}", "a".repeat(36))
        });
        assert!(restore(&session.to_string()).is_ok());
        for (key, value) in [
            ("client_id", json!("https://github.com")),
            ("user_id", json!(0)),
            ("token", json!(format!("ghp_{}", "a".repeat(36)))),
        ] {
            let old = std::mem::replace(&mut session[key], value);
            assert!(restore(&session.to_string()).is_err());
            session[key] = old;
        }
    }
}
