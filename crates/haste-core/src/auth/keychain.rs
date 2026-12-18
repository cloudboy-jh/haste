//! OS keychain wrapper (Windows Credential Manager / macOS Keychain) via
//! `keyring`. Live dev runs share only ChatGPT across linked worktrees.
//!
//! On macOS, dev credentials use private files instead of Keychain: every
//! rebuild changes the binary's signature and would prompt for access again.

use crate::error::{Error, Result};
use crate::storage::keychain_service;
use std::fs::File;
use std::path::{Path, PathBuf};

const ACCOUNT_CHATGPT: &str = "chatgpt_session";
const ACCOUNT_OPENROUTER: &str = "openrouter_api_key";

fn guard_preview() -> Result<()> {
    if std::env::var_os("HASTE_PREVIEW").is_some() {
        return Err(Error::new("Credential access is disabled in preview mode"));
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
enum Store {
    Keychain(String),
    #[cfg(any(target_os = "macos", test))]
    Files(PathBuf),
}

impl Store {
    fn checkout() -> Result<Self> {
        guard_preview()?;
        let service = keychain_service();
        if std::env::var_os("HASTE_INSTANCE").is_some() {
            if service == "haste" {
                return Err(Error::new("Invalid isolated keychain instance"));
            }
            #[cfg(target_os = "macos")]
            return Ok(Self::Files(crate::storage::data_dir().join("dev-secrets")));
        }
        Ok(Self::Keychain(service))
    }

    fn save(&self, account: &str, value: &str) -> Result<()> {
        match self {
            Self::Keychain(service) => set_password(service, account, value),
            #[cfg(any(target_os = "macos", test))]
            Self::Files(dir) => {
                private_directory(dir)?;
                dev_store::set_in(dir, account, value)
            }
        }
    }

    fn load(&self, account: &str) -> Result<Option<String>> {
        match self {
            Self::Keychain(service) => get_password(service, account),
            #[cfg(any(target_os = "macos", test))]
            Self::Files(dir) => {
                private_directory(dir)?;
                dev_store::get_in(dir, account)
            }
        }
    }

    fn delete(&self, account: &str) -> Result<()> {
        match self {
            Self::Keychain(service) => delete_password(service, account),
            #[cfg(any(target_os = "macos", test))]
            Self::Files(dir) => {
                private_directory(dir)?;
                dev_store::delete_in(dir, account)
            }
        }
    }

    fn load_session(&self) -> Result<Option<String>> {
        match self {
            #[cfg(windows)]
            Self::Keychain(service) if service != "haste" => windows_session::load(service),
            _ => self.load(ACCOUNT_CHATGPT),
        }
    }

    fn replace_session(&self, json: Option<&str>) -> Result<()> {
        match self {
            #[cfg(windows)]
            Self::Keychain(service) if service != "haste" => windows_session::replace(service, json),
            _ => match json {
                Some(value) => self.save(ACCOUNT_CHATGPT, value),
                None => self.delete(ACCOUNT_CHATGPT),
            },
        }
    }
}

fn entry(service: &str, account: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(service, account)
        .map_err(|e| Error::new(format!("OS keychain unavailable ({service}/{account}): {e}")))
}

pub fn set_secret(account: &str, value: &str) -> Result<()> {
    Store::checkout()?.save(account, value)
}

fn set_password(service: &str, account: &str, value: &str) -> Result<()> {
    entry(service, account)?.set_password(value).map_err(|e| {
        Error::with_fix(
            format!("could not store `{account}` in the OS keychain: {e}"),
            "check Credential Manager / macOS Keychain access",
        )
    })
}

pub fn get_secret(account: &str) -> Result<Option<String>> {
    Store::checkout()?.load(account)
}

fn get_password(service: &str, account: &str) -> Result<Option<String>> {
    match entry(service, account)?.get_password() {
        Ok(val) => Ok(Some(val)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(Error::new(format!(
            "could not read `{account}` from the OS keychain: {e}"
        ))),
    }
}

pub fn delete_secret(account: &str) -> Result<()> {
    Store::checkout()?.delete(account)
}

fn delete_password(service: &str, account: &str) -> Result<()> {
    match entry(service, account)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(Error::new(format!(
            "could not delete `{account}` from the OS keychain: {e}"
        ))),
    }
}

fn private_directory(dir: &Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|e| Error::new(format!("could not create the dev credential store: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = dir
            .symlink_metadata()
            .map_err(|e| Error::new(format!("could not inspect the dev credential store: {e}")))?;
        if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
            return Err(Error::new("The dev credential directory must be private"));
        }
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
mod dev_store {
    use super::*;
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;

    fn file_in(dir: &Path, account: &str) -> Result<PathBuf> {
        if account.is_empty()
            || !account
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(Error::new("Invalid credential account name"));
        }
        Ok(dir.join(format!("{account}.secret")))
    }

    pub(super) fn get_in(dir: &Path, account: &str) -> Result<Option<String>> {
        match std::fs::read_to_string(file_in(dir, account)?) {
            Ok(value) => Ok(Some(value)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::new(format!(
                "could not read `{account}` from the dev credential store: {e}"
            ))),
        }
    }

    pub(super) fn set_in(dir: &Path, account: &str, value: &str) -> Result<()> {
        let path = file_in(dir, account)?;
        let nonce = getrandom::u64().map_err(|_| Error::new("could not stage dev credentials"))?;
        let pending = dir.join(format!("{account}.{nonce}.tmp"));
        let result = (|| -> std::io::Result<()> {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut file = options.open(&pending)?;
            file.write_all(value.as_bytes())?;
            file.sync_all()?;
            std::fs::rename(&pending, &path)
        })();
        if let Err(e) = result {
            let _ = std::fs::remove_file(&pending);
            return Err(Error::new(format!(
                "could not store `{account}` in the dev credential store: {e}"
            )));
        }
        Ok(())
    }

    pub(super) fn delete_in(dir: &Path, account: &str) -> Result<()> {
        match std::fs::remove_file(file_in(dir, account)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::new(format!(
                "could not delete `{account}` from the dev credential store: {e}"
            ))),
        }
    }

    #[cfg(all(test, unix))]
    mod tests {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        #[test]
        fn dev_files_round_trip_with_private_permissions() {
            let dir = std::env::temp_dir().join(format!(
                "haste-dev-secrets-{}",
                getrandom::u64().unwrap()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            assert_eq!(get_in(&dir, ACCOUNT_OPENROUTER).unwrap(), None);
            set_in(&dir, ACCOUNT_OPENROUTER, "sk-or-secret").unwrap();
            let path = file_in(&dir, ACCOUNT_OPENROUTER).unwrap();
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
                0
            );
            assert_eq!(
                get_in(&dir, ACCOUNT_OPENROUTER).unwrap().as_deref(),
                Some("sk-or-secret")
            );
            delete_in(&dir, ACCOUNT_OPENROUTER).unwrap();
            delete_in(&dir, ACCOUNT_OPENROUTER).unwrap();
            assert_eq!(get_in(&dir, ACCOUNT_OPENROUTER).unwrap(), None);
            let _ = std::fs::remove_dir_all(&dir);
            assert!(set_in(&dir, "../escape", "x").is_err());
        }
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

const REFRESH_LOCK_FILE: &str = "chatgpt.refresh.lock";

struct DevAuth {
    dir: PathBuf,
    store: Store,
}

impl DevAuth {
    fn current() -> Result<Option<Self>> {
        guard_preview()?;
        if std::env::var_os("HASTE_INSTANCE").is_none() {
            return Ok(None);
        }
        let instance = std::env::var_os("HASTE_DEV_AUTH_INSTANCE");
        let dir = std::env::var_os("HASTE_DEV_AUTH_DIR");
        if instance.is_none() && dir.is_none() {
            return Ok(None);
        }
        let instance = instance.as_deref().and_then(|s| s.to_str()).unwrap_or("");
        Self::new(instance, PathBuf::from(dir.unwrap_or_default())).map(Some)
    }

    fn new(instance: &str, dir: PathBuf) -> Result<Self> {
        let instance = instance.trim();
        if instance.is_empty() || !dir.is_absolute() {
            return Err(Error::new("Invalid isolated ChatGPT credential scope"));
        }
        #[cfg(target_os = "macos")]
        let store = Store::Files(dir.clone());
        #[cfg(not(target_os = "macos"))]
        let store = Store::Keychain(format!("haste.{instance}"));
        Ok(Self { dir, store })
    }

    fn lock(&self, name: &str) -> Result<File> {
        private_directory(&self.dir)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.dir.join(name))
            .map_err(|e| Error::new(format!("could not open the dev ChatGPT lock: {e}")))?;
        file.lock()
            .map_err(|e| Error::new(format!("could not lock dev ChatGPT credentials: {e}")))?;
        Ok(file)
    }

    fn load(&self, checkout: &Store) -> Result<Option<String>> {
        // Keep readers out of multipart replacement and serialize first-use
        // migration, without blocking synchronous UI reads on a network call.
        let _guard = self.lock("chatgpt.store.lock")?;
        let current = self.store.load_session()?;
        if current.is_some() || self.store == *checkout || self.cleared()? {
            return Ok(current);
        }
        let Some(previous) = checkout.load_session()? else {
            return Ok(None);
        };
        self.store.replace_session(Some(&previous))?;
        checkout.replace_session(None)?;
        Ok(Some(previous))
    }

    fn cleared(&self) -> Result<bool> {
        self.dir
            .join("chatgpt.cleared")
            .try_exists()
            .map_err(|e| Error::new(format!("could not check dev ChatGPT sign-out: {e}")))
    }

    fn replace(&self, json: Option<&str>) -> Result<()> {
        let _guard = self.lock("chatgpt.store.lock")?;
        if json.is_none() {
            // A normal sign-out preserves the host/client record. A hard clear
            // must also prevent another worktree importing its stale session.
            File::create(self.dir.join("chatgpt.cleared"))
                .map_err(|e| Error::new(format!("could not record dev ChatGPT sign-out: {e}")))?;
        }
        self.store.replace_session(json)
    }
}

// This lock spans read, token rotation/revocation, and write. Drop closes the
// handle on cancellation or process exit; waiting never blocks a Tokio worker.
pub(super) async fn lock_chatgpt_refresh() -> Result<Option<File>> {
    let Some(dev) = DevAuth::current()? else {
        return Ok(None);
    };
    tokio::task::spawn_blocking(move || dev.lock(REFRESH_LOCK_FILE))
        .await
        .map_err(|e| Error::new(format!("could not acquire dev ChatGPT refresh lock: {e}")))?
        .map(Some)
}

pub fn load_chatgpt_raw() -> Result<Option<String>> {
    let checkout = Store::checkout()?;
    match DevAuth::current()? {
        Some(dev) => dev.load(&checkout),
        None => checkout.load_session(),
    }
}

fn replace_chatgpt_raw(json: Option<&str>) -> Result<()> {
    let checkout = Store::checkout()?;
    match DevAuth::current()? {
        Some(dev) => dev.replace(json),
        None => checkout.replace_session(json),
    }
}

pub fn save_chatgpt_raw(json: &str) -> Result<()> {
    replace_chatgpt_raw(Some(json))
}

pub fn clear_chatgpt_raw() -> Result<()> {
    replace_chatgpt_raw(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("haste-dev-auth-{}", getrandom::u64().unwrap()))
    }

    #[test]
    fn dev_auth_requires_an_isolated_service_and_absolute_directory() {
        let dir = temp_dir();
        assert!(DevAuth::new(" ", dir.clone()).is_err());
        assert!(DevAuth::new("haste-dev-main", "relative".into()).is_err());
        let dev = DevAuth::new("haste-dev-main", dir.clone()).unwrap();
        #[cfg(not(target_os = "macos"))]
        assert!(dev.store == Store::Keychain("haste.haste-dev-main".into()));
        #[cfg(target_os = "macos")]
        assert!(dev.store == Store::Files(dir));
    }

    #[test]
    fn dev_auth_migrates_only_chatgpt_and_never_revives_a_signed_out_session() {
        let dir = temp_dir();
        let shared = dir.join("shared");
        let first = Store::Files(dir.join("first"));
        let second = Store::Files(dir.join("second"));
        let dev = DevAuth {
            dir: shared.clone(),
            store: Store::Files(shared),
        };
        first.save(ACCOUNT_OPENROUTER, "local").unwrap();
        first.replace_session(Some("session")).unwrap();
        second.replace_session(Some("stale")).unwrap();
        assert_eq!(dev.load(&first).unwrap().as_deref(), Some("session"));
        assert_eq!(first.load_session().unwrap(), None);
        assert_eq!(
            first.load(ACCOUNT_OPENROUTER).unwrap().as_deref(),
            Some("local")
        );
        assert_eq!(dev.store.load(ACCOUNT_OPENROUTER).unwrap(), None);
        assert_eq!(dev.load(&second).unwrap().as_deref(), Some("session"));

        dev.replace(Some("signed out")).unwrap();
        assert_eq!(dev.load(&second).unwrap().as_deref(), Some("signed out"));
        dev.replace(None).unwrap();
        assert_eq!(dev.load(&second).unwrap(), None);
        dev.replace(Some("new session")).unwrap();
        assert_eq!(dev.load(&first).unwrap().as_deref(), Some("new session"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dev_auth_serializes_refresh_without_blocking_session_reads() {
        let dir = temp_dir();
        let dev = DevAuth {
            dir: dir.clone(),
            store: Store::Files(dir.clone()),
        };
        let refresh = dev.lock(REFRESH_LOCK_FILE).unwrap();
        let contender = File::options()
            .read(true)
            .write(true)
            .open(dir.join(REFRESH_LOCK_FILE))
            .unwrap();
        assert!(matches!(
            contender.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        dev.replace(Some("rotated")).unwrap();
        assert_eq!(dev.load(&dev.store).unwrap().as_deref(), Some("rotated"));
        drop(refresh);
        contender.try_lock().unwrap();
        drop(contender);
        std::fs::remove_dir_all(dir).unwrap();
    }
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

    pub(super) fn load(service: &str) -> Result<Option<String>> {
        let _guard = ACCESS.lock().unwrap();
        let Some(head) = get_password(service, ACCOUNT_CHATGPT)? else {
            return Ok(None);
        };
        let Some((generation, count)) = parts(&head) else {
            return Ok(Some(head));
        };
        let mut bytes = Vec::new();
        for i in 0..count {
            let chunk = entry(service, &account(generation, i))?
                .get_secret()
                .map_err(|e| Error::new(format!("Could not read ChatGPT session: {e}")))?;
            bytes.extend_from_slice(&chunk);
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| Error::new("Invalid ChatGPT session in the OS keychain"))
    }

    fn remove(service: &str, generation: &str, count: usize) -> Result<()> {
        for i in 0..count {
            delete_password(service, &account(generation, i))?;
        }
        Ok(())
    }

    pub(super) fn replace(service: &str, json: Option<&str>) -> Result<()> {
        let _guard = ACCESS.lock().unwrap();
        let previous = get_password(service, ACCOUNT_CHATGPT)?;
        match json {
            None => delete_password(service, ACCOUNT_CHATGPT)?,
            Some(s) if s.encode_utf16().count() <= BLOB_BYTES / 2 => {
                set_password(service, ACCOUNT_CHATGPT, s)?
            }
            Some(s) => {
                let generation = crate::auth::random_uuid_v4()?;
                let chunks = s.as_bytes().chunks(BLOB_BYTES);
                let count = chunks.len();
                let write = || {
                    for (i, chunk) in chunks.enumerate() {
                        entry(service, &account(&generation, i))?
                            .set_secret(chunk)
                            .map_err(|e| {
                                Error::new(format!("Could not store ChatGPT session: {e}"))
                            })?;
                    }
                    set_password(
                        service,
                        ACCOUNT_CHATGPT,
                        &format!("parts:{generation}:{count}"),
                    )
                };
                if let Err(error) = write() {
                    let _ = remove(service, &generation, count);
                    return Err(error);
                }
            }
        }
        if let Some((generation, count)) = previous.as_deref().and_then(parts) {
            remove(service, generation, count)?;
        }
        Ok(())
    }
}
