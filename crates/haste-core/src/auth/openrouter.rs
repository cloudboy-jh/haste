//! OpenRouter auth: OAuth PKCE loopback (`http://localhost:<port>/callback`)
//! minting a user-owned API key, plus manual key paste and key management link.

use crate::auth::{keychain, open_browser, pkce_s256, random_b64url, wait_loopback_callback};
use crate::error::{Error, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::Duration;

const AUTH_URL: &str = "https://openrouter.ai/auth";
const EXCHANGE_URL: &str = "https://openrouter.ai/api/v1/auth/keys";
const CALLBACK_PATH: &str = "/callback";

/// Run the browser OAuth PKCE flow to mint a Haste-labeled OpenRouter API key
/// and persist it into the OS keychain.
pub async fn sign_in_pkce() -> Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| Error::new(format!("could not bind OpenRouter callback port: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| Error::new(format!("local_addr: {e}")))?
        .port();
    // OpenRouter expects `localhost` (whereas OpenAI requires `127.0.0.1`).
    let callback_url = format!("http://localhost:{port}{CALLBACK_PATH}");

    let verifier = random_b64url(32)?;
    let challenge = pkce_s256(&verifier);
    let state = random_b64url(16)?;

    let mut auth = url::Url::parse(AUTH_URL).expect("valid static URL");
    auth.query_pairs_mut()
        .append_pair("callback_url", &callback_url)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("key_label", "Haste")
        .append_pair("state", &state);

    open_browser(auth.as_str())?;

    let params =
        wait_loopback_callback(listener, CALLBACK_PATH, Duration::from_secs(300)).await?;
    if let Some(got_state) = params.get("state") {
        if got_state != &state {
            return Err(Error::new("OpenRouter OAuth state mismatch"));
        }
    }
    let code = params
        .get("code")
        .ok_or_else(|| Error::new("OpenRouter callback did not include `code`"))?;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| Error::new(format!("http client: {e}")))?;
    let resp = client
        .post(EXCHANGE_URL)
        .json(&json!({
            "code": code,
            "code_verifier": verifier,
            "code_challenge_method": "S256",
        }))
        .send()
        .await
        .map_err(|e| Error::new(format!("OpenRouter key exchange failed: {e}")))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(Error::with_fix(
            format!("OpenRouter key exchange returned {status}: {body}"),
            "retry Sign in with OpenRouter or paste an API key",
        ));
    }
    let val: Value = resp
        .json()
        .await
        .map_err(|e| Error::new(format!("bad OpenRouter exchange reply: {e}")))?;
    let key = val
        .get("key")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Error::new("OpenRouter did not return a `key`"))?
        .to_string();

    keychain::save_openrouter_key(&key)?;
    Ok(key)
}

/// Persist a manually pasted OpenRouter API key in the OS keychain.
pub fn save_pasted_key(key: &str) -> Result<()> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err(Error::with_fix(
            "OpenRouter API key cannot be empty",
            "paste a key from https://openrouter.ai/keys",
        ));
    }
    keychain::save_openrouter_key(trimmed)
}

/// Deep-link URL to manage this key in OpenRouter Settings (`SHA-256` hex).
pub fn manage_key_url(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    format!("https://openrouter.ai/keys/{hex}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manage_url_uses_sha256_hex() {
        let url = manage_key_url("sk-or-test");
        assert!(url.starts_with("https://openrouter.ai/keys/"));
        assert_eq!(url.len(), "https://openrouter.ai/keys/".len() + 64);
    }
}
