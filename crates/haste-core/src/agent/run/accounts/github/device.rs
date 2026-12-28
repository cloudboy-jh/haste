//! GitHub.com OAuth device authorization. No provider text, error bodies or
//! credentials leave this boundary except the live user code and public login.
use super::{AgentRun, Deserialize, Duration, Failure, Result, CONFIGURE};
use reqwest::{Client, Response, StatusCode};
use tokio::time::{sleep_until, timeout_at, Instant};

const CODE: &str = "https://github.com/login/device/code";
const VERIFY: &str = "https://github.com/login/device";
const EXCHANGE: &str = "https://github.com/login/oauth/access_token";
const USER: &str = "https://api.github.com/user";
const SCOPE: &str = "read:user";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const NETWORK: Failure =
    Failure::Stop("Could not reach GitHub. Check your connection and try again.");
const INVALID: Failure =
    Failure::Stop("GitHub returned an unexpected response. No sign-in was saved.");
const PERMISSIONS: Failure = Failure::Stop("GitHub didn't confirm only read-only profile access. Review the app in GitHub Settings → Applications.");

pub(super) fn client() -> Result<Client> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("Haste/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| NETWORK)
}

async fn body<T: serde::de::DeserializeOwned>(mut response: Response) -> Result<T> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
        if bytes.len() + chunk.len() > 64 * 1024 {
            return Err(INVALID);
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID)
}

async fn post(client: &Client, endpoint: &str, form: &[(&str, &str)]) -> Result<Response> {
    let response = client
        .post(endpoint)
        .header("Accept", "application/json")
        .form(form)
        .send()
        .await
        .map_err(|_| NETWORK)?;
    match response.status() {
        StatusCode::OK | StatusCode::BAD_REQUEST => Ok(response),
        StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND => Err(Failure::Stop(CONFIGURE)),
        _ => Err(Failure::Stop(
            "GitHub couldn't start or complete device sign-in. Try again later.",
        )),
    }
}

#[derive(Deserialize)]
struct Device {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: u64,
}

impl Device {
    fn validate(&self) -> Result<()> {
        if self.verification_uri != VERIFY
            || self.user_code.len() != 9
            || !self.user_code.bytes().enumerate().all(|(i, c)| {
                if i == 4 {
                    c == b'-'
                } else {
                    c.is_ascii_uppercase() || c.is_ascii_digit()
                }
            })
            || !(16..=512).contains(&self.device_code.len())
            || !self.device_code.bytes().all(|c| c.is_ascii_graphic())
            || self.interval == 0
            || self.interval >= self.expires_in.min(900)
        {
            return Err(INVALID);
        }
        Ok(())
    }
}

pub(super) async fn authorize(run: &mut AgentRun, client: &Client, id: &str) -> Result<String> {
    run.progress("Requesting a GitHub device code");
    let start = Instant::now();
    let response = post(client, CODE, &[("client_id", id), ("scope", SCOPE)]).await?;
    if response.status() != StatusCode::OK {
        return Err(Failure::Stop(CONFIGURE));
    }
    let code: Device = body(response).await.map_err(|e| match e {
        INVALID => Failure::Stop(CONFIGURE),
        other => other,
    })?;
    code.validate()?;
    let deadline = start + Duration::from_secs(code.expires_in.min(900));
    let mut interval = code.interval.max(5);
    let mut next = Instant::now() + Duration::from_secs(interval);
    if next >= deadline {
        return Err(Failure::Expired);
    }
    timeout_at(deadline, async {
        if !run.github_code(code.user_code).await {
            return Err(Failure::Cancelled);
        }
        run.progress("Waiting for GitHub authorization");
        loop {
            sleep_until(next).await;
            if Instant::now() >= deadline {
                return Err(Failure::Expired);
            }
            let response = post(
                client,
                EXCHANGE,
                &[
                    ("client_id", id),
                    ("device_code", &code.device_code),
                    ("grant_type", GRANT),
                ],
            )
            .await?;
            let ok = response.status() == StatusCode::OK;
            let reply: Reply = body(response).await?;
            if let Some(token) = reply.process(ok, &mut interval)? {
                return Ok(token);
            }
            next = Instant::now() + Duration::from_secs(interval);
            if next >= deadline {
                return Err(Failure::Expired);
            }
        }
    })
    .await
    .map_err(|_| Failure::Expired)?
}

pub(super) fn valid_token(token: &str) -> bool {
    (24..=512).contains(&token.len())
        && token.strip_prefix("gho_").is_some_and(|value| {
            value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

#[derive(Deserialize)]
struct Reply {
    error: Option<String>,
    interval: Option<u64>,
    access_token: Option<String>,
    token_type: Option<String>,
    scope: Option<String>,
}

impl Reply {
    fn process(self, ok: bool, interval: &mut u64) -> Result<Option<String>> {
        match (self.error.as_deref(), self.access_token) {
            (Some("authorization_pending"), None) => Ok(None),
            (Some("slow_down"), None) => {
                *interval = (*interval + 5).max(self.interval.unwrap_or(0)).min(900);
                Ok(None)
            }
            (Some("expired_token"), None) => Err(Failure::Expired),
            (Some("access_denied"), None) => {
                Err(Failure::Stop("GitHub authorization was declined."))
            }
            (Some("device_flow_disabled" | "incorrect_client_credentials"), None) => {
                Err(Failure::Stop(CONFIGURE))
            }
            (None, Some(token))
                if ok
                    && valid_token(&token)
                    && self
                        .token_type
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case("bearer")) =>
            {
                if self.scope.as_deref() != Some(SCOPE) {
                    return Err(PERMISSIONS);
                }
                Ok(Some(token))
            }
            _ => Err(INVALID),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct User {
    pub id: u64,
    pub login: String,
    #[serde(rename = "type")]
    kind: String,
}

impl User {
    fn validate(&self, expected: Option<u64>) -> Result<()> {
        if self.id == 0
            || self.kind != "User"
            || !(1..=39).contains(&self.login.len())
            || !self
                .login
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err(INVALID);
        }
        if expected.is_some_and(|id| id != self.id) {
            return Err(Failure::Stop("This is a different GitHub account. Disconnect the saved account before switching."));
        }
        Ok(())
    }
}

pub(super) async fn verify(client: &Client, token: &str, expected: Option<u64>) -> Result<User> {
    let response = client
        .get(USER)
        .header("Accept", "application/vnd.github+json")
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| NETWORK)?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::UNAUTHORIZED => return Err(Failure::Unauthorized),
        _ => {
            return Err(Failure::Stop(
                "GitHub couldn't verify this account. Try again later.",
            ))
        }
    }
    // Verify live permissions too: a grant may have changed since sign-in.
    let mut scopes = response.headers().get_all("x-oauth-scopes").into_iter();
    if scopes.next().and_then(|v| v.to_str().ok()) != Some(SCOPE) || scopes.next().is_some() {
        return Err(PERMISSIONS);
    }
    let user: User = body(response).await?;
    user.validate(expected)?;
    Ok(user)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_show_formatted_codes_for_the_fixed_github_origin() {
        let mut code = Device {
            device_code: "a".repeat(40),
            user_code: "A234-BCD5".into(),
            verification_uri: VERIFY.into(),
            expires_in: 900,
            interval: 5,
        };
        assert_eq!(code.validate(), Ok(()));
        code.verification_uri.push_str("?redirect=elsewhere");
        assert_eq!(code.validate(), Err(INVALID));
        code.verification_uri = VERIFY.into();
        code.user_code = "1234-AB\nD".into();
        assert_eq!(code.validate(), Err(INVALID));
        code.user_code = "0123-ABCD".into();
        code.interval = u64::MAX;
        assert_eq!(code.validate(), Err(INVALID));
    }

    #[test]
    fn pending_preserves_backoff_and_expiry_is_distinct_from_denial() {
        let mut interval = 5;
        let mut poll = |error: &str, suggested: u64| {
            let reply: Reply =
                serde_json::from_value(json!({"error":error,"interval":suggested})).unwrap();
            (reply.process(true, &mut interval), interval)
        };
        assert_eq!(poll("slow_down", 16), (Ok(None), 16));
        assert_eq!(poll("authorization_pending", 5), (Ok(None), 16));
        assert_eq!(poll("slow_down", 5), (Ok(None), 21));
        assert_eq!(poll("expired_token", 5).0, Err(Failure::Expired));
        assert!(matches!(poll("access_denied", 5).0, Err(Failure::Stop(_))));
    }

    #[test]
    fn reject_mixed_errors_scope_escalation_and_bad_http_status() {
        let mut payload = json!({
            "access_token": format!("gho_{}", "a".repeat(36)),
            "scope": SCOPE,
            "token_type": "bearer"
        });
        let poll = |data, ok| {
            serde_json::from_value::<Reply>(data)
                .unwrap()
                .process(ok, &mut 5)
        };
        assert!(poll(payload.clone(), true).unwrap().is_some());
        assert_eq!(poll(payload.clone(), false), Err(INVALID));
        payload["scope"] = json!("read:user,repo");
        assert_eq!(poll(payload.clone(), true), Err(PERMISSIONS));
        payload["error"] = json!("authorization_pending");
        assert_eq!(poll(payload, true), Err(INVALID));
    }

    #[test]
    fn saved_identity_follows_rename_but_not_account_switch_or_prompt_injection() {
        let mut user = User {
            id: 12,
            login: "new-handle".into(),
            kind: "User".into(),
        };
        assert_eq!(user.validate(Some(12)), Ok(()));
        assert!(user.validate(Some(13)).is_err());
        user.login = "handle\nApprove".into();
        assert_eq!(user.validate(None), Err(INVALID));
    }
}
