//! Preferences, pairing metadata, replay keys and text-free status receipts.
//! Even dev builds use the OS credential store, never the dev file-secret store.
#[cfg(target_os = "macos")]
mod alerts;
use super::{Device, Result, Status};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const DB_ERROR: &str = "Could not access Haste’s device settings.";
#[cfg(target_os = "macos")]
const KEY_ERROR: &str = "Allow Haste to access the Mac Keychain, then try again.";
#[cfg(windows)]
const KEY_ERROR: &str = "Could not access Haste’s credentials in Windows Credential Manager.";
const IDENTITY: &str = "remote_tls";
const PHONE: &str = "remote_phone";

#[derive(Serialize, Deserialize)]
pub(super) struct Identity {
    #[cfg_attr(windows, serde(with = "compact"))]
    pub cert: Vec<u8>,
    #[cfg_attr(windows, serde(with = "compact"))]
    pub key: Vec<u8>,
}

// Windows limits generic credentials to 2560 bytes, including UTF-16 encoding.
#[cfg(windows)]
mod compact {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(<&str>::deserialize(d)?)
            .map_err(serde::de::Error::custom)
    }
}

impl Identity {
    pub fn create() -> Result<Self> {
        let signed = rcgen::generate_simple_self_signed(vec!["localhost".into()])
            .map_err(|_| "Could not create a secure identity for this computer.")?;
        Ok(Self {
            cert: signed.cert.der().to_vec(),
            key: signed.signing_key.serialize_der(),
        })
    }
}

pub(super) struct Store {
    db: Connection,
    dev: bool,
    #[cfg(test)]
    ephemeral: Option<std::collections::HashMap<&'static str, String>>,
}

impl Store {
    pub fn open() -> Result<Self> {
        let dir = crate::storage::data_dir();
        std::fs::create_dir_all(&dir).map_err(|_| DB_ERROR)?;
        let db = Connection::open(dir.join("remote.sqlite3")).map_err(|_| DB_ERROR)?;
        Ok(Self {
            db,
            dev: std::env::var_os("HASTE_INSTANCE").is_some(),
            #[cfg(test)]
            ephemeral: None,
        })
    }

    #[cfg(test)]
    pub fn ephemeral() -> Self {
        Self {
            db: Connection::open_in_memory().unwrap(),
            dev: false,
            ephemeral: Some(Default::default()),
        }
    }

    // Older dev builds ignored the switch on disk, even when turning it off.
    // Never publish from that stale flag; require one new explicit opt-in.
    fn sharing_id(&self) -> i32 {
        if self.dev {
            2
        } else {
            1
        }
    }

    pub fn load(&self) -> Result<Status> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS sharing (id INTEGER PRIMARY KEY, enabled INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS phone (id INTEGER PRIMARY KEY, name TEXT NOT NULL,
                 model TEXT NOT NULL, last_seen INTEGER NOT NULL, expanded INTEGER NOT NULL DEFAULT 0,
                 intelligence INTEGER NOT NULL DEFAULT 0, apps INTEGER NOT NULL DEFAULT 0,
                 dictation INTEGER NOT NULL DEFAULT 0, profile INTEGER NOT NULL DEFAULT 0,
                 activity INTEGER NOT NULL DEFAULT 0, direct INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS requests (id BLOB PRIMARY KEY) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS receipts (
                 id BLOB PRIMARY KEY NOT NULL, verified INTEGER NOT NULL CHECK (verified IN (0,1)));
             CREATE TRIGGER IF NOT EXISTS trim_receipts AFTER INSERT ON receipts
                 BEGIN DELETE FROM receipts WHERE rowid <= NEW.rowid - 512; END;
             -- Pairing and grant changes replace the phone row. Clear statuses
             -- in the same commit, never on a last-seen update or reconnect.
             CREATE TRIGGER IF NOT EXISTS reset_receipts AFTER INSERT ON phone
                 BEGIN DELETE FROM receipts; END;
             CREATE TRIGGER IF NOT EXISTS forget_receipts AFTER DELETE ON phone
                 BEGIN DELETE FROM receipts; END;
             CREATE TRIGGER IF NOT EXISTS disable_receipts AFTER INSERT ON sharing WHEN NOT NEW.enabled
                 BEGIN DELETE FROM receipts; END;",
        ).map_err(|_| DB_ERROR)?;
        // Never extend an existing pairing's permissions on upgrade.
        for column in [
            "expanded",
            "intelligence",
            "apps",
            "dictation",
            "profile",
            "activity",
            "direct",
            "review_plans",
            "file_names",
            "agent_answers",
            #[cfg(windows)]
            "uptime",
            #[cfg(windows)]
            "system_info",
            #[cfg(windows)]
            "media",
            #[cfg(windows)]
            "omp_replies",
        ] {
            if !self
                .db
                .prepare("SELECT * FROM phone")
                .map_err(|_| DB_ERROR)?
                .column_names()
                .contains(&column)
            {
                self.db
                    .execute(
                        &format!(
                            "ALTER TABLE phone ADD COLUMN {column} INTEGER NOT NULL DEFAULT 0"
                        ),
                        [],
                    )
                    .map_err(|_| DB_ERROR)?;
            }
        }
        #[cfg(target_os = "macos")]
        self.init_alerts()?;
        let enabled = self
            .db
            .query_row(
                "SELECT enabled FROM sharing WHERE id=?",
                [self.sharing_id()],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| DB_ERROR)?
            .unwrap_or(false);
        #[cfg(windows)]
        let device = self
            .db
            .query_row(
                "SELECT name, model, last_seen, uptime = 1, system_info = 1, media = 1,
                        activity = 1, activity = 1 AND direct = 1,
                        activity = 1 AND file_names = 1,
                        activity = 1 AND direct = 1 AND omp_replies = 1,
                        activity = 1 AND agent_answers = 1 FROM phone WHERE id=1",
                [],
                |r| {
                    Ok(Device {
                        name: r.get(0)?,
                        model: r.get(1)?,
                        last_seen: r.get(2)?,
                        uptime: r.get(3)?,
                        system_info: r.get(4)?,
                        media: r.get(5)?,
                        activity: r.get(6)?,
                        direct: r.get(7)?,
                        file_names: r.get(8)?,
                        omp_replies: r.get(9)?,
                        agent_answers: r.get(10)?,
                        ..Device::default()
                    })
                },
            )
            .optional()
            .map_err(|_| DB_ERROR)?;
        #[cfg(target_os = "macos")]
        let device = self
            .db
            .query_row(
                "SELECT name, model, last_seen, expanded, intelligence, apps, dictation, profile,
                        activity = 1, activity = 1 AND direct = 1,
                        activity = 1 AND direct = 1 AND review_plans = 1,
                        activity = 1 AND file_names = 1,
                        activity = 1 AND agent_answers = 1 FROM phone WHERE id=1",
                [],
                |r| {
                    Ok(Device {
                        name: r.get(0)?,
                        model: r.get(1)?,
                        last_seen: r.get(2)?,
                        connected: false,
                        expanded: r.get(3)?,
                        intelligence: r.get(4)?,
                        apps: r.get(5)?,
                        dictation: r.get(6)?,
                        profile: r.get(7)?,
                        activity: r.get(8)?,
                        direct: r.get(9)?,
                        review_plans: r.get(10)?,
                        file_names: r.get(11)?,
                        agent_answers: r.get(12)?,
                    })
                },
            )
            .optional()
            .map_err(|_| DB_ERROR)?;
        Ok(Status {
            enabled,
            device,
            ..Status::default()
        })
    }

    pub fn enable(&self, enabled: bool) -> Result<()> {
        self.db
            .execute(
                "INSERT OR REPLACE INTO sharing VALUES (?, ?)",
                (self.sharing_id(), enabled),
            )
            .map(|_| ())
            .map_err(|_| DB_ERROR)
    }

    pub fn remember(&self, device: &Device) -> Result<()> {
        #[cfg(windows)]
        let result = self.db.execute(
            "INSERT OR REPLACE INTO phone (id,name,model,last_seen,uptime,system_info,media,
                 activity,direct,file_names,omp_replies,agent_answers)
             VALUES (1,?,?,?,?,?,?,?,?,?,?,?)",
            (
                &device.name,
                &device.model,
                device.last_seen,
                device.uptime,
                device.system_info,
                device.media,
                device.activity,
                device.activity && device.direct,
                device.activity && device.file_names,
                device.activity && device.direct && device.omp_replies,
                device.activity && device.agent_answers,
            ),
        );
        #[cfg(target_os = "macos")]
        let result = self.db.execute(
            "INSERT OR REPLACE INTO phone (id,name,model,last_seen,expanded,intelligence,apps,
                 dictation,profile,activity,direct,review_plans,file_names,agent_answers)
             VALUES (1,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            rusqlite::params![
                device.name,
                device.model,
                device.last_seen,
                device.expanded,
                device.intelligence,
                device.apps,
                device.dictation,
                device.profile,
                device.activity,
                device.activity && device.direct,
                device.activity && device.direct && device.review_plans,
                device.activity && device.file_names,
                device.activity && device.agent_answers,
            ],
        );
        result.map(|_| ()).map_err(|_| DB_ERROR)
    }

    pub fn seen(&self, last_seen: u64) -> Result<()> {
        self.db
            .execute("UPDATE phone SET last_seen=? WHERE id=1", [last_seen])
            .map(|_| ())
            .map_err(|_| DB_ERROR)
    }

    // Commit before dispatch. An interrupted request must never be replayed,
    // even after a restart when its in-memory result is no longer available.
    pub fn reserve(&self, id: Uuid) -> Result<bool> {
        self.db
            .execute(
                "INSERT OR IGNORE INTO requests VALUES (?)",
                [id.as_bytes().as_slice()],
            )
            .map(|n| n == 1)
            .map_err(|_| "Could not safely record this request. Nothing was sent.")
    }

    pub fn save_receipt(&self, id: Uuid, verified: bool) -> Result<()> {
        self.db
            .execute(
                "INSERT INTO receipts (id, verified) VALUES (?, ?)",
                (id.as_bytes().as_slice(), verified),
            )
            .map(|_| ())
            .map_err(|_| "Could not save this request’s status.")
    }

    pub fn receipt(&self, id: Uuid) -> Result<Option<bool>> {
        self.db
            .query_row(
                "SELECT verified FROM receipts WHERE id=?",
                [id.as_bytes().as_slice()],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| "Could not read this request’s status.")
    }

    pub async fn identity(&mut self, restoring: bool) -> Result<Identity> {
        if let Some(value) = self.read(IDENTITY, restoring).await? {
            return serde_json::from_str(&value).map_err(|_| KEY_ERROR);
        }
        if restoring || self.load()?.device.is_some() {
            #[cfg(target_os = "macos")]
            return Err("Missing Mac identity. Check Keychain before pairing again.");
            #[cfg(windows)]
            return Err(
                "Missing PC identity. Check Windows Credential Manager before pairing again.",
            );
        }
        let identity = Identity::create()?;
        self.set(
            IDENTITY,
            Some(serde_json::to_string(&identity).map_err(|_| KEY_ERROR)?),
        )
        .await?;
        Ok(identity)
    }

    pub async fn trust(&mut self, restoring: bool) -> Result<[u8; 32]> {
        let value = self
            .read(PHONE, restoring)
            .await?
            .ok_or("Missing phone credential. Forget the phone and pair again.")?;
        serde_json::from_str(&value).map_err(|_| KEY_ERROR)
    }

    pub async fn pair(&mut self, digest: &[u8; 32], device: &Device) -> Result<()> {
        self.set(
            PHONE,
            Some(serde_json::to_string(digest).map_err(|_| KEY_ERROR)?),
        )
        .await?;
        self.remember(device)
    }

    pub async fn forget(&mut self) -> Result<()> {
        // Invalidate both sides of the association even if Keychain is locked.
        let removed = self
            .db
            .execute("DELETE FROM phone", [])
            .map_err(|_| DB_ERROR);
        self.set(PHONE, None).await?;
        #[cfg(target_os = "macos")]
        self.set(alerts::TOKEN, None).await?;
        // Keep only the opaque replay keys: even re-pairing must not make
        // an old, possibly already executed request dispatchable again.
        removed.map(|_| ())
    }

    async fn read(&mut self, account: &'static str, restoring: bool) -> Result<Option<String>> {
        #[cfg(test)]
        if let Some(items) = &self.ephemeral {
            return Ok(items.get(account).cloned());
        }
        #[cfg(target_os = "macos")]
        let silent = restoring && (self.dev || account == alerts::TOKEN);
        #[cfg(windows)]
        let silent = restoring;
        keychain(account, silent, |entry| match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e),
        })
        .await
    }

    async fn set(&mut self, account: &'static str, value: Option<String>) -> Result<()> {
        #[cfg(test)]
        if let Some(items) = &mut self.ephemeral {
            if let Some(value) = value {
                items.insert(account, value);
            } else {
                items.remove(account);
            }
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        let silent = account == alerts::TOKEN;
        #[cfg(windows)]
        let silent = false;
        keychain(account, silent, move |entry| match value {
            Some(value) => entry.set_password(&value),
            None => match entry.delete_credential() {
                Err(keyring::Error::NoEntry) => Ok(()),
                result => result,
            },
        })
        .await
    }
}

// Login Keychain prompts belong to explicit settings actions, never a hot
// reload. The dev remote actor is the only dev login-Keychain client. Scope
// the process-wide setting to one synchronous read, including on unwind.
#[cfg(target_os = "macos")]
#[link(name = "Security", kind = "framework")]
extern "C" {
    fn SecKeychainGetUserInteractionAllowed(allowed: *mut u8) -> i32;
    fn SecKeychainSetUserInteractionAllowed(allowed: u8) -> i32;
}

#[cfg(target_os = "macos")]
struct SilentRead(u8);

#[cfg(target_os = "macos")]
impl SilentRead {
    fn begin() -> Result<Self> {
        let mut previous = 0;
        // SAFETY: the output byte is writable for the duration of the call.
        unsafe {
            if SecKeychainGetUserInteractionAllowed(&mut previous) != 0
                || SecKeychainSetUserInteractionAllowed(0) != 0
            {
                return Err(KEY_ERROR);
            }
        }
        Ok(Self(previous))
    }
}

#[cfg(target_os = "macos")]
impl Drop for SilentRead {
    fn drop(&mut self) {
        unsafe {
            SecKeychainSetUserInteractionAllowed(self.0);
        }
    }
}

pub(in crate::remote) async fn keychain<T: Send + 'static>(
    account: &'static str,
    silent: bool,
    operation: impl FnOnce(keyring::Entry) -> std::result::Result<T, keyring::Error> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || {
        let service = crate::storage::keychain_service();
        if service == "haste" && std::env::var_os("HASTE_INSTANCE").is_some() {
            return Err(KEY_ERROR);
        }
        // SilentRead changes a process-wide Security.framework flag.
        static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = SERIAL.lock().map_err(|_| KEY_ERROR)?;
        #[cfg(target_os = "macos")]
        let _silent = silent.then(SilentRead::begin).transpose()?;
        let entry = keyring::Entry::new(&service, account).map_err(|_| KEY_ERROR)?;
        operation(entry).map_err(|_| {
            if cfg!(target_os = "macos") && silent {
                "Turn on Share this Mac to allow this build to use the existing pairing."
            } else {
                KEY_ERROR
            }
        })
    })
    .await
    .map_err(|_| KEY_ERROR)?
}

#[cfg(test)]
mod grant_tests {
    use super::*;

    #[test]
    fn agent_answers_require_separate_consent_even_for_existing_activity_users() {
        let store = Store::ephemeral();
        store.db.execute_batch(
            "CREATE TABLE phone(id INTEGER PRIMARY KEY, name TEXT, model TEXT, last_seen INTEGER,
                 activity INTEGER, direct INTEGER, file_names INTEGER);
             INSERT INTO phone VALUES (1, 'Phone', 'iPhone', 42, 1, 1, 1);",
        ).unwrap();
        let mut phone = store.load().unwrap().device.unwrap();
        assert!(phone.activity && phone.direct && phone.file_names);
        assert!(!phone.agent_answers);

        phone.direct = false;
        phone.file_names = false;
        phone.agent_answers = true;
        store.remember(&phone).unwrap();
        assert_eq!(store.load().unwrap().device.as_ref(), Some(&phone));

        // Neither stale flags on write nor a stale row on read can restore access.
        phone.activity = false;
        store.remember(&phone).unwrap();
        store.db.execute("UPDATE phone SET activity=1", []).unwrap();
        assert!(!store.load().unwrap().device.unwrap().agent_answers);
        store.db.execute("UPDATE phone SET activity=0, agent_answers=1", []).unwrap();
        assert!(!store.load().unwrap().device.unwrap().agent_answers);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::remote::server::{Desktop, Server};
    use tokio::sync::{mpsc, watch};

    #[test]
    fn upgrade_preserves_existing_permissions_without_granting_new_ones() {
        let store = Store::ephemeral();
        store.db.execute_batch(
            "CREATE TABLE phone(id INTEGER PRIMARY KEY, name TEXT, model TEXT, last_seen INTEGER, expanded INTEGER);
             INSERT INTO phone VALUES (1, 'Phone', 'iPhone', 42, 1);"
        ).unwrap();
        let mut device = store.load().unwrap().device.unwrap();
        assert!(device.expanded && !device.intelligence && !device.apps && !device.dictation);
        assert!(!device.profile && !device.activity && !device.direct && !device.review_plans);
        assert!(!device.file_names);
        device.intelligence = true;
        device.apps = true;
        device.dictation = true;
        device.profile = true;
        device.activity = true;
        device.direct = true;
        device.review_plans = true;
        device.file_names = true;
        store.remember(&device).unwrap();
        assert_eq!(store.load().unwrap().device, Some(device));
    }

    #[test]
    fn removing_activity_clears_direct_work_but_keeps_replay_protection() {
        let store = Store::ephemeral();
        store.load().unwrap();
        let mut device = Device {
            activity: true,
            direct: true,
            review_plans: true,
            file_names: true,
            ..Default::default()
        };
        store.remember(&device).unwrap();
        let id = Uuid::from_u128(41);
        assert!(store.reserve(id).unwrap());
        store.save_receipt(id, true).unwrap();
        store.seen(200).unwrap();
        assert_eq!(store.receipt(id).unwrap(), Some(true));
        device.activity = false;
        store.remember(&device).unwrap();
        assert_eq!(store.receipt(id).unwrap(), None);
        assert!(!store.reserve(id).unwrap());
        let mut restored = store.load().unwrap().device.unwrap();
        assert!(!restored.activity && !restored.direct && !restored.review_plans);
        assert!(!restored.file_names);
        restored.activity = true;
        store.remember(&restored).unwrap();
        assert!(!store.load().unwrap().device.unwrap().direct);
    }

    #[test]
    fn evicted_receipts_do_not_release_replay_keys() {
        let store = Store::ephemeral();
        store.load().unwrap();
        let oldest = Uuid::nil();
        for n in 0..=1024 {
            let id = Uuid::from_u128(n);
            assert!(store.reserve(id).unwrap());
            store.save_receipt(id, true).unwrap();
        }
        assert_eq!(store.receipt(oldest).unwrap(), None);
        assert!(!store.reserve(oldest).unwrap());
        assert_eq!(store.receipt(Uuid::from_u128(1024)).unwrap(), Some(true));
    }

    #[tokio::test]
    async fn stale_dev_preference_keeps_pairing_without_unlocking_or_publishing() {
        let mut store = Store::ephemeral();
        store.load().unwrap();
        let device = Device {
            name: "Phone".into(),
            ..Default::default()
        };
        store.remember(&device).unwrap();
        // An older dev build saved the same enabled flag as an installed app.
        store.enable(true).unwrap();
        assert!(store.load().unwrap().enabled);
        store.dev = true;
        let mut server = Server::new(store, Desktop::test().0).unwrap();
        server.publish = |_| panic!("sharing started without user action");
        let (controls, rx) = mpsc::unbounded_channel();
        let (state, status) = watch::channel(Status::default());
        drop(controls);
        server.serve(rx, state).await;
        // No credentials are present. An attempted restore would report an error.
        assert_eq!(
            *status.borrow(),
            Status {
                device: Some(device),
                ..Default::default()
            }
        );
    }

    #[tokio::test]
    async fn missing_identity_does_not_replace_a_paired_mac_on_restart() {
        let mut store = Store::ephemeral();
        store.dev = true;
        store.load().unwrap();
        let device = Device {
            name: "Duo".into(),
            ..Default::default()
        };
        store.pair(&[42; 32], &device).await.unwrap();
        store.enable(true).unwrap();
        let mut server = Server::new(store, Desktop::test().0).unwrap();
        server.publish = |_| panic!("a replacement identity would break the phone pin");
        let (_, rx) = mpsc::unbounded_channel();
        let (state, status) = watch::channel(Status::default());
        server.serve(rx, state).await;
        let status = status.borrow();
        assert!(status.error.is_some() && !status.enabled);
        assert_eq!(status.device, Some(device));
    }

    #[tokio::test]
    async fn dev_restart_restores_opt_in_and_original_permissions_until_disabled() {
        let mut store = Store::ephemeral();
        store.dev = true;
        store.load().unwrap();
        let cert = store.identity(false).await.unwrap().cert;
        let device = Device {
            name: "Duo".into(),
            expanded: true,
            ..Default::default()
        };
        store.pair(&[42; 32], &device).await.unwrap();
        store.enable(true).unwrap();
        let mut server = Server::new(store, Desktop::test().0).unwrap();
        assert!(server.status.enabled);
        server.publish = |identity| {
            let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            socket.set_nonblocking(true).unwrap();
            super::super::Endpoint::new(identity, socket.into())
        };
        server.enable(true).await.unwrap();
        assert_eq!(server.store.identity(true).await.unwrap().cert, cert);
        assert_eq!(server.trust, Some([42; 32]));
        assert_eq!(server.status.device.as_ref(), Some(&device));
        server.disable().unwrap();
        let status = server.store.load().unwrap();
        assert!(!status.enabled);
        assert_eq!(status.device, Some(device));
    }
}
