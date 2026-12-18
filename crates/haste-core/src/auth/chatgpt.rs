//! Sign in with ChatGPT — OpenAI's documented open-source local loopback flow.
//!
//! - Uses `http://127.0.0.1:<port>/auth/callback` (never `localhost`).
//! - Self-registers with `client_id=dynamic_agent_client` + `agent_name_hint=Haste`
//!   and persistent `ext_agent_host_id`.
//! - Persists the issued `client_id` (`oaiapp_...`) before code exchange.
//! - Serializes rotating 30-day refresh tokens under a lock.
//! - Installed-app tokens live in the OS keychain; macOS dev builds use a
//!   private file so rebuilds do not re-prompt for Keychain access.

use crate::auth::{
    keychain, open_browser, pkce_s256, random_b64url, random_uuid_v4, wait_loopback_callback,
};
use crate::error::{Error, Result};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

pub const AUTHORIZE_URL: &str = "https://auth.openai.com/api/accounts/authorize";
pub const TOKEN_URL: &str = "https://auth.openai.com/api/accounts/oauth/token";
pub const REVOKE_URL: &str = "https://auth.openai.com/api/accounts/oauth/revoke";
pub const ISSUER: &str = "https://auth.openai.com";
pub const RESOURCE: &str = "https://api.openai.com/v1";
pub const MANAGE_USAGE_URL: &str = "https://chatgpt.com/settings/usage";
pub const CALLBACK_PATH: &str = "/auth/callback";
pub const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const DYNAMIC_CLIENT_ID: &str = "dynamic_agent_client";
const AGENT_NAME_HINT: &str = "Haste";

// The model client, startup refresh and Settings own separate HTTP clients
// but share one keychain service. A refresh must never undo a sign-out.
static REFRESH_LOCK: Mutex<()> = Mutex::const_new(());

async fn lock_session() -> Result<(tokio::sync::MutexGuard<'static, ()>, Option<std::fs::File>)> {
    let guard = REFRESH_LOCK.lock().await;
    Ok((guard, keychain::lock_chatgpt_refresh().await?))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatGptSession {
    pub host_id: String,
    pub client_id: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub id_token: Option<String>,
    pub scopes: Vec<String>,
    pub expires_at_unix_secs: u64,
    pub email: Option<String>,
    pub name: Option<String>,
}

impl ChatGptSession {
    pub fn load() -> Result<Option<Self>> {
        let Some(raw) = keychain::load_chatgpt_raw()? else {
            return Ok(None);
        };
        let parsed: Self = serde_json::from_str(&raw).map_err(|e| {
            Error::with_fix(
                format!("stored ChatGPT session in keychain is unreadable: {e}"),
                "sign out and run Continue with ChatGPT again",
            )
        })?;
        Ok(Some(parsed))
    }

    pub fn save(&self) -> Result<()> {
        let raw = serde_json::to_string(self)
            .map_err(|e| Error::new(format!("encode ChatGPT session: {e}")))?;
        keychain::save_chatgpt_raw(&raw)
    }

    pub fn is_signed_in(&self) -> bool {
        self.access_token.is_some() && self.client_id.is_some()
    }

    pub fn plan_usage_enabled(&self) -> bool {
        self.scopes.iter().any(|s| s == PLAN_SCOPE)
    }

    pub fn is_expired(&self) -> bool {
        now_secs() + 60 >= self.expires_at_unix_secs
    }
}

/// Manages ChatGPT sign-in, serialized token refresh, and revocation.
#[derive(Clone)]
pub struct ChatGptAuth {
    http: reqwest::Client,
}

impl ChatGptAuth {
    pub fn new() -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| Error::new(format!("http client: {e}")))?;
        Ok(Self { http })
    }

    /// Run the browser **Continue with ChatGPT** loopback PKCE flow.
    pub async fn sign_in(&self) -> Result<ChatGptSession> {
        let session = {
            let _guard = lock_session().await?;
            if let Some(session) = ChatGptSession::load()? {
                session
            } else {
                let session = ChatGptSession {
                    host_id: format!("urn:uuid:{}", random_uuid_v4()?),
                    client_id: None,
                    access_token: None,
                    refresh_token: None,
                    id_token: None,
                    scopes: Vec::new(),
                    expires_at_unix_secs: 0,
                    email: None,
                    name: None,
                };
                // Persist host_id before the first authorization request.
                session.save()?;
                session
            }
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| Error::new(format!("could not bind 127.0.0.1 callback: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| Error::new(format!("local_addr: {e}")))?
            .port();
        // OpenAI strictly requires 127.0.0.1 (never localhost) and a stable path.
        let redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");

        let verifier = random_b64url(32)?;
        let challenge = pkce_s256(&verifier);
        let state = random_b64url(16)?;
        let nonce = random_b64url(16)?;

        let first_registration = session.client_id.is_none();
        let client_id = session
            .client_id
            .clone()
            .unwrap_or_else(|| DYNAMIC_CLIENT_ID.to_string());

        let mut auth = url::Url::parse(AUTHORIZE_URL).expect("valid static URL");
        {
            let mut q = auth.query_pairs_mut();
            q.append_pair("response_type", "code")
                .append_pair("client_id", &client_id)
                .append_pair("redirect_uri", &redirect_uri)
                .append_pair("scope", SCOPES)
                .append_pair("resource", RESOURCE)
                .append_pair("state", &state)
                .append_pair("nonce", &nonce)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256")
                .append_pair("ext_agent_host_id", &session.host_id);
            if first_registration {
                q.append_pair("agent_name_hint", AGENT_NAME_HINT);
            }
        }

        open_browser(auth.as_str())?;

        let params =
            wait_loopback_callback(listener, CALLBACK_PATH, Duration::from_secs(300)).await?;
        if let Some(err) = params.get("error") {
            let desc = params
                .get("error_description")
                .map(String::as_str)
                .unwrap_or(err.as_str());
            return Err(Error::with_fix(
                format!("ChatGPT sign-in failed: {desc}"),
                "retry Continue with ChatGPT or sign in with OpenRouter",
            ));
        }
        if params.get("state").map(String::as_str) != Some(state.as_str()) {
            return Err(Error::new("ChatGPT OAuth state mismatch"));
        }

        // Don't hold the lock while waiting for the browser. Re-read under
        // it so a callback can't write back stale tokens after a rotation or
        // undo a sign-out in another worktree.
        let _guard = lock_session().await?;
        let mut session = ChatGptSession::load()?
            .filter(|current| {
                current.host_id == session.host_id
                    && current.client_id == session.client_id
                    && current.is_signed_in() == session.is_signed_in()
            })
            .ok_or_else(|| Error::new("ChatGPT sign-in changed; start sign-in again"))?;

        // Save the issued client_id BEFORE exchanging the one-time code.
        if let Some(issued) = params.get("client_id").filter(|s| !s.is_empty()) {
            session.client_id = Some(issued.clone());
            session.save()?;
        }
        let issued_client_id = session.client_id.clone().ok_or_else(|| {
            Error::with_fix(
                "ChatGPT callback did not return a `client_id`",
                "retry Continue with ChatGPT",
            )
        })?;
        let code = params
            .get("code")
            .ok_or_else(|| Error::new("ChatGPT callback missing `code`"))?;

        let resp = self
            .http
            .post(TOKEN_URL)
            .form(&[
                ("grant_type", "authorization_code"),
                ("client_id", issued_client_id.as_str()),
                ("code", code.as_str()),
                ("code_verifier", verifier.as_str()),
                ("redirect_uri", redirect_uri.as_str()),
                ("resource", RESOURCE),
            ])
            .send()
            .await
            .map_err(|e| Error::new(format!("ChatGPT token exchange failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::with_fix(
                format!("ChatGPT token exchange returned {status}: {text}"),
                "retry Continue with ChatGPT",
            ));
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| Error::new(format!("bad ChatGPT token reply: {e}")))?;

        apply_token_response(&mut session, &body, Some(&nonce), &issued_client_id)?;
        session.save()?;

        if !session.plan_usage_enabled() {
            return Err(Error::with_fix(
                "signed in, but ChatGPT plan usage was not granted for this account or workspace",
                "check your ChatGPT plan / workspace settings, or use OpenRouter instead",
            ));
        }
        Ok(session)
    }

    /// Return a valid access token, refreshing under a lock if it is close to
    /// expiry so rotating refresh tokens cannot race.
    pub async fn valid_access_token(&self) -> Result<String> {
        let _guard = lock_session().await?;
        let mut session = ChatGptSession::load()?.ok_or_else(|| {
            Error::with_fix(
                "not signed in with ChatGPT",
                "open Settings → Model and click Continue with ChatGPT",
            )
        })?;
        if !session.is_expired() {
            if let Some(tok) = session.access_token {
                return Ok(tok);
            }
        }
        let client_id = session
            .client_id
            .clone()
            .ok_or_else(|| Error::new("missing ChatGPT client_id"))?;
        let refresh = session.refresh_token.clone().ok_or_else(|| {
            Error::with_fix(
                "ChatGPT session expired with no refresh token",
                "open Settings → Model and click Continue with ChatGPT",
            )
        })?;

        let resp = self
            .http
            .post(TOKEN_URL)
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", client_id.as_str()),
                ("refresh_token", refresh.as_str()),
                ("resource", RESOURCE),
            ])
            .send()
            .await
            .map_err(|e| Error::new(format!("ChatGPT token refresh failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::with_fix(
                format!("ChatGPT token refresh returned {status}: {text}"),
                "open Settings → Model and sign in again with Continue with ChatGPT",
            ));
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| Error::new(format!("bad refresh response: {e}")))?;
        apply_token_response(&mut session, &body, None, &client_id)?;
        session.save()?;
        session
            .access_token
            .ok_or_else(|| Error::new("refresh returned no access_token"))
    }

    /// Revoke the refresh token and clear tokens while preserving `host_id`
    /// and `client_id` so re-auth stays clean.
    pub async fn sign_out(&self) -> Result<()> {
        let (_guard, dev_lock) = lock_session().await?;
        if let Some(mut session) = ChatGptSession::load()? {
            if let (Some(client_id), Some(refresh)) = (
                session.client_id.as_deref(),
                session.refresh_token.as_deref(),
            ) {
                let _ = self
                    .http
                    .post(REVOKE_URL)
                    .form(&[
                        ("client_id", client_id),
                        ("token", refresh),
                        ("token_type_hint", "refresh_token"),
                    ])
                    .send()
                    .await;
            }
            session.access_token = None;
            session.refresh_token = None;
            session.id_token = None;
            session.scopes.clear();
            session.expires_at_unix_secs = 0;
            session.email = None;
            session.name = None;
            session.save()?;
        } else if dev_lock.is_some() {
            // Even a worktree with no session can explicitly sign out the repo.
            keychain::clear_chatgpt_raw()?;
        }
        Ok(())
    }
}

fn apply_token_response(
    session: &mut ChatGptSession,
    body: &Value,
    expected_nonce: Option<&str>,
    expected_aud: &str,
) -> Result<()> {
    let access = body
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| Error::new("ChatGPT token response missing access_token"))?;
    let expires_in = body
        .get("expires_in")
        .and_then(|v| v.as_u64())
        .unwrap_or(3600);

    if let Some(id_token) = body.get("id_token").and_then(|v| v.as_str()) {
        let claims = decode_jwt_claims(id_token)?;
        if claims.get("iss").and_then(|v| v.as_str()) != Some(ISSUER) {
            return Err(Error::new("ChatGPT ID token issuer mismatch"));
        }
        let aud_ok = match claims.get("aud") {
            Some(Value::String(s)) => s == expected_aud,
            Some(Value::Array(arr)) => arr.iter().any(|v| v.as_str() == Some(expected_aud)),
            _ => false,
        };
        if !aud_ok {
            return Err(Error::new("ChatGPT ID token audience mismatch"));
        }
        if let Some(nonce) = expected_nonce {
            if claims.get("nonce").and_then(|v| v.as_str()) != Some(nonce) {
                return Err(Error::new("ChatGPT ID token nonce mismatch"));
            }
        }
        session.email = claims
            .get("email")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        session.name = claims
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        session.id_token = Some(id_token.to_string());
    }

    session.access_token = Some(access.to_string());
    if let Some(refresh) = body.get("refresh_token").and_then(|v| v.as_str()) {
        session.refresh_token = Some(refresh.to_string());
    }
    if let Some(scope) = body.get("scope").and_then(|v| v.as_str()) {
        session.scopes = scope.split_whitespace().map(str::to_string).collect();
    }
    session.expires_at_unix_secs = now_secs() + expires_in;
    Ok(())
}

fn decode_jwt_claims(jwt: &str) -> Result<Value> {
    let payload_b64 = jwt
        .split('.')
        .nth(1)
        .ok_or_else(|| Error::new("malformed ID token"))?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload_b64)
        .map_err(|e| Error::new(format!("bad ID token encoding: {e}")))?;
    serde_json::from_slice(&bytes).map_err(|e| Error::new(format!("bad ID token JSON: {e}")))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
