//! OS keychain wrapper (Windows Credential Manager / macOS Keychain) via
//! `keyring`. Scoped by `storage::keychain_service()` so `cargo dev` never
//! collides with an installed Haste.

use crate::error::{Error, Result};
use crate::storage::keychain_service;

const ACCOUNT_CHATGPT: &str = "chatgpt_session";
const ACCOUNT_OPENROUTER: &str = "openrouter_api_key";

fn entry(account: &str) -> Result<keyring::Entry> {
    let service = keychain_service();
    if std::env::var_os("HASTE_PREVIEW").is_some() {
        return Err(Error::new("Credential access is disabled in preview mode"));
    }
    if std::env::var_os("HASTE_INSTANCE").is_some() && service == "haste" {
        return Err(Error::new("Invalid isolated keychain instance"));
    }
    keyring::Entry::new(&service, account).map_err(|e| {
        Error::new(format!(
            "OS keychain unavailable ({service}/{account}): {e}"
        ))
    })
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
    // Never inherit a machine-wide key after signing out of an isolated app.
    if std::env::var_os("HASTE_INSTANCE").is_some() || std::env::var_os("HASTE_PREVIEW").is_some() {
        return Ok(get_secret(ACCOUNT_OPENROUTER)?.filter(|k| !k.trim().is_empty()));
    }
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
    #[cfg(windows)]
    if std::env::var_os("HASTE_INSTANCE").is_some() {
        return windows_session::load();
    }
    get_secret(ACCOUNT_CHATGPT)
}

pub fn save_chatgpt_raw(json: &str) -> Result<()> {
    #[cfg(windows)]
    if std::env::var_os("HASTE_INSTANCE").is_some() {
        return windows_session::replace(Some(json));
    }
    set_secret(ACCOUNT_CHATGPT, json)
}

pub fn clear_chatgpt_raw() -> Result<()> {
    #[cfg(windows)]
    if std::env::var_os("HASTE_INSTANCE").is_some() {
        return windows_session::replace(None);
    }
    delete_secret(ACCOUNT_CHATGPT)
}

// A Windows Credential Manager blob holds 5 * 512 bytes. A complete OAuth
// session can exceed that even in UTF-8. Keep it in the same OS keychain:
// write the new parts before switching the account, then retire the old ones.
#[cfg(windows)]
mod windows_session {
    use super::*;
    use std::sync::Mutex;

    const BLOB_BYTES: usize = 5 * 512;
    static ACCESS: Mutex<()> = Mutex::new(());

    fn parts(head: &str) -> Option<(&str, usize)> {
        let (generation, count) = head.strip_prefix("parts:")?.split_once(':')?;
        Some((generation, count.parse().ok()?))
    }

    fn account(generation: &str, i: usize) -> String {
        format!("{ACCOUNT_CHATGPT}.{generation}.{i}")
    }

    pub(super) fn load() -> Result<Option<String>> {
        let _guard = ACCESS.lock().unwrap();
        let Some(head) = get_secret(ACCOUNT_CHATGPT)? else {
            return Ok(None);
        };
        let Some((generation, count)) = parts(&head) else {
            return Ok(Some(head));
        };
        let mut bytes = Vec::new();
        for i in 0..count {
            let chunk = entry(&account(generation, i))?
                .get_secret()
                .map_err(|e| Error::new(format!("Could not read ChatGPT session: {e}")))?;
            bytes.extend_from_slice(&chunk);
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| Error::new("Invalid ChatGPT session in the OS keychain"))
    }

    fn remove(generation: &str, count: usize) -> Result<()> {
        for i in 0..count {
            delete_secret(&account(generation, i))?;
        }
        Ok(())
    }

    pub(super) fn replace(json: Option<&str>) -> Result<()> {
        let _guard = ACCESS.lock().unwrap();
        let previous = get_secret(ACCOUNT_CHATGPT)?;
        match json {
            None => delete_secret(ACCOUNT_CHATGPT)?,
            Some(s) if s.encode_utf16().count() <= BLOB_BYTES / 2 => {
                set_secret(ACCOUNT_CHATGPT, s)?
            }
            Some(s) => {
                let generation = crate::auth::random_uuid_v4()?;
                let chunks = s.as_bytes().chunks(BLOB_BYTES);
                let count = chunks.len();
                let write = || {
                    for (i, chunk) in chunks.enumerate() {
                        entry(&account(&generation, i))?
                            .set_secret(chunk)
                            .map_err(|e| {
                                Error::new(format!("Could not store ChatGPT session: {e}"))
                            })?;
                    }
                    set_secret(ACCOUNT_CHATGPT, &format!("parts:{generation}:{count}"))
                };
                if let Err(error) = write() {
                    let _ = remove(&generation, count);
                    return Err(error);
                }
            }
        }
        if let Some((generation, count)) = previous.as_deref().and_then(parts) {
            remove(generation, count)?;
        }
        Ok(())
    }
}
