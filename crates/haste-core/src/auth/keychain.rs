//! OS keychain wrapper (Windows Credential Manager / macOS Keychain) via
//! `keyring`. Scoped by `storage::keychain_service()` so `cargo dev` never
//! collides with an installed Haste.

use crate::error::{Error, Result};
use crate::storage::keychain_service;

const ACCOUNT_CHATGPT: &str = "chatgpt_session";
const ACCOUNT_OPENROUTER: &str = "openrouter_api_key";

fn entry(account: &str) -> Result<keyring::Entry> {
    let service = keychain_service();
    keyring::Entry::new(&service, account)
        .map_err(|e| Error::new(format!("OS keychain unavailable ({service}/{account}): {e}")))
}

pub fn set_secret(account: &str, value: &str) -> Result<()> {
    entry(account)?.set_password(value).map_err(|e| {
        Error::with_fix(
            format!("could not store `{account}` in the OS keychain: {e}"),
            "check Windows Credential Manager / macOS Keychain access",
        )
    })
}

pub fn get_secret(account: &str) -> Result<Option<String>> {
    match entry(account)?.get_password() {
        Ok(val) => Ok(Some(val)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(Error::new(format!(
            "could not read `{account}` from the OS keychain: {e}"
        ))),
    }
}

pub fn delete_secret(account: &str) -> Result<()> {
    match entry(account)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(Error::new(format!(
            "could not delete `{account}` from the OS keychain: {e}"
        ))),
    }
}

pub fn load_openrouter_key() -> Result<Option<String>> {
    if let Ok(Some(k)) = get_secret(ACCOUNT_OPENROUTER) {
        if !k.trim().is_empty() {
            return Ok(Some(k));
        }
    }
    // Environment variable remains a fallback for CLI / headless scripts.
    if let Ok(env_key) = std::env::var("OPENROUTER_API_KEY") {
        if !env_key.trim().is_empty() {
            return Ok(Some(env_key));
        }
    }
    Ok(None)
}

pub fn save_openrouter_key(key: &str) -> Result<()> {
    set_secret(ACCOUNT_OPENROUTER, key.trim())
}

pub fn clear_openrouter_key() -> Result<()> {
    delete_secret(ACCOUNT_OPENROUTER)
}

pub fn load_chatgpt_raw() -> Result<Option<String>> {
    get_secret(ACCOUNT_CHATGPT)
}

pub fn save_chatgpt_raw(json: &str) -> Result<()> {
    set_secret(ACCOUNT_CHATGPT, json)
}

pub fn clear_chatgpt_raw() -> Result<()> {
    delete_secret(ACCOUNT_CHATGPT)
}
