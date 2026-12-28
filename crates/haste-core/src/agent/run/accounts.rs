//! Account commands never enter the planner. Only the device flow can cross
//! machines; model sign-in, API keys and loopback callbacks stay in Settings.
use super::*;
use crate::auth::{chatgpt::ChatGptSession, keychain};

mod github;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Provider {
    GitHub,
    ChatGpt,
    OpenRouter,
}

impl Provider {
    fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::ChatGpt => "ChatGPT",
            Self::OpenRouter => "OpenRouter",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Connect,
    Check,
    Disconnect,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Request {
    Account(Action, Provider),
    Invalid,
}

// Recognize a malformed sign-in too: never forward extra words (possibly
// credentials, a URL or a second instruction) to a model as a fallback.
fn parse(text: &str) -> Option<Request> {
    use Action::*;
    let lower = text
        .trim()
        .trim_end_matches(['.', '?', '!'])
        .to_ascii_lowercase();
    let mut words = lower.split_whitespace().peekable();
    words.next_if_eq(&"please");
    if words
        .next_if(|w| matches!(*w, "can" | "could" | "would"))
        .is_some()
    {
        words.next_if_eq(&"you")?;
        words.next_if_eq(&"please");
    }
    let action = match words.next()? {
        "connect" | "reconnect" => Connect,
        "check" | "verify" => Check,
        "disconnect" => Disconnect,
        "login" | "signin" | "sign-in" | "log-in" => Connect,
        "logout" | "signout" | "sign-out" | "log-out" => Disconnect,
        "sign" | "log" => {
            words.next_if_eq(&"me");
            match words.next()? {
                "in" | "into" => Connect,
                "out" => Disconnect,
                _ => return None,
            }
        }
        _ => return None,
    };
    match action {
        Connect => {
            words.next_if(|w| matches!(*w, "to" | "with"));
        }
        Disconnect => {
            words.next_if(|w| matches!(*w, "of" | "from"));
        }
        Check => {}
    }
    words.next_if_eq(&"my");
    let name = words.next()?;
    let (name, extra) = name.split_once([':', ',', ';']).unwrap_or((name, ""));
    let provider = match name {
        "github" | "github.com" => Provider::GitHub,
        "git" if words.next_if_eq(&"hub").is_some() => Provider::GitHub,
        "chatgpt" => Provider::ChatGpt,
        "chat" if words.next_if_eq(&"gpt").is_some() => Provider::ChatGpt,
        "openrouter" => Provider::OpenRouter,
        "open" if words.next_if_eq(&"router").is_some() => Provider::OpenRouter,
        _ => return None,
    };
    if !extra.is_empty() {
        return Some(Request::Invalid);
    }
    let account = words.next_if_eq(&"account").is_some();
    if action == Check {
        let login = words
            .next_if(|w| matches!(*w, "login" | "sign-in" | "connection"))
            .is_some();
        if account || login {
            words.next_if_eq(&"status");
        } else if words
            .peek()
            .is_some_and(|w| !matches!(*w, "please" | "token" | "key" | "password" | "secret"))
            && !words.clone().take(2).eq(["api", "key"])
        {
            // "Check GitHub Actions" and other normal tasks aren't auth.
            return None;
        }
    }
    words.next_if_eq(&"please");
    Some(if words.next().is_some() {
        Request::Invalid
    } else {
        Request::Account(action, provider)
    })
}

pub(super) fn matches(text: &str) -> bool {
    parse(text).is_some()
}

pub(super) async fn run(run: &mut AgentRun) -> RunOutcome {
    let Some(Request::Account(action, provider)) = parse(&run.transcript) else {
        return RunOutcome::Stuck {
            note: "Say just Connect, Check or Disconnect and the account name. Never dictate a key, code or password.".into(),
        };
    };
    if run.settings.is_excluded(provider.name()) {
        return RunOutcome::Stuck {
            note: "This provider is excluded in Haste Settings.".into(),
        };
    }
    if provider == Provider::GitHub {
        return github::account(run, action).await;
    }
    if action == Action::Check {
        run.started();
        run.progress("Checking saved sign-in");
        return match tokio::task::spawn_blocking(move || stored_status(provider)).await {
            Ok(Ok(status)) => run.done(status.into()),
            _ => RunOutcome::Error {
                message: "Could not read the local credential store.".into(),
            },
        };
    }

    // Settings owns both the session and the active model client. Do not
    // replace credentials behind its back or forward a callback to the phone.
    let verb = if action == Action::Connect {
        "connect"
    } else {
        "disconnect"
    };
    let prompt = format!(
        "Open Haste Settings on this computer to {verb} {}? Finish there, not on your phone.",
        provider.name()
    );
    if run
        .choose(prompt, vec!["Open Settings".into(), "Cancel".into()], true)
        .await
        != Some(0)
    {
        return RunOutcome::Cancelled;
    }
    run.started();
    match run
        .overlay
        .open_settings(crate::overlay::SettingsPage::Intelligence)
    {
        Ok(()) => run.done(format!(
            "Requested Haste Settings. Finish there to {verb} {}.",
            provider.name()
        )),
        Err(_) => RunOutcome::Stuck {
            note: "Open Haste Settings on your computer to manage this account.".into(),
        },
    }
}

fn stored_status(provider: Provider) -> crate::error::Result<&'static str> {
    Ok(match provider {
        Provider::ChatGpt => match ChatGptSession::load()? {
            Some(s) if s.is_signed_in() && !s.plan_usage_enabled() => {
                "ChatGPT is saved without plan access. Check your workspace in Settings."
            }
            Some(s) if s.is_signed_in() && s.is_expired() => {
                "ChatGPT is saved but needs a token refresh before use."
            }
            Some(s) if s.is_signed_in() => {
                "A ChatGPT session with plan access is saved on this computer."
            }
            _ => "No ChatGPT sign-in saved on this computer.",
        },
        Provider::OpenRouter if keychain::load_openrouter_key()?.is_some() => {
            "An OpenRouter key is configured on this computer. Online access wasn't tested."
        }
        Provider::OpenRouter => "No OpenRouter key configured on this computer.",
        Provider::GitHub => unreachable!("GitHub uses live identity verification"),
    })
}

#[cfg(test)]
mod tests {
    use super::{parse, Action::*, Provider::*, Request::*};

    #[test]
    fn conversational_account_commands() {
        for (command, expected) in [
            ("Connect GitHub", Account(Connect, GitHub)),
            ("Could you sign me into Git Hub?", Account(Connect, GitHub)),
            ("Check my GitHub account status.", Account(Check, GitHub)),
            ("Disconnect GitHub", Account(Disconnect, GitHub)),
            ("log out of Chat GPT please!", Account(Disconnect, ChatGpt)),
            (
                "Please sign in with Open Router",
                Account(Connect, OpenRouter),
            ),
        ] {
            assert_eq!(parse(command), Some(expected));
        }
    }

    #[test]
    fn malformed_auth_stays_local_but_other_tasks_pass_through() {
        for text in [
            "Connect GitHub with my password",
            "check GitHub token",
            "check OpenRouter API key abc",
            "connect github:client",
            "disconnect GitHub and open Chrome",
            "log in to GitHub https://elsewhere.invalid",
        ] {
            assert_eq!(parse(text), Some(Invalid));
        }
        for text in [
            "Open GitHub",
            "Check GitHub Actions",
            "check GitHub for new issues",
            "log git activity",
            "Connect GitHubDesktop",
            "Verify GitHub PR 42",
        ] {
            assert_eq!(parse(text), None);
        }
    }
}
