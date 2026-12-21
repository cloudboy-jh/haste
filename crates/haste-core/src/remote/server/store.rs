//! Only preferences, display metadata and idempotency keys go to disk. In
//! particular, dev builds must use Keychain too, not the dev file-secret store.
use super::{Device, Result, Status};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const DB_ERROR: &str = "Could not access Haste’s device settings.";
const KEY_ERROR: &str = "Allow Haste to access the Mac Keychain, then try again.";
const IDENTITY: &str = "remote_tls";
const PHONE: &str = "remote_phone";

#[derive(Serialize, Deserialize)]
pub(super) struct Identity {
    pub cert: Vec<u8>,
    pub key: Vec<u8>,
}

impl Identity {
    pub fn create() -> Result<Self> {
        let signed = rcgen::generate_simple_self_signed(vec!["localhost".into()])
            .map_err(|_| "Could not create a secure Mac identity.")?;
        Ok(Self {
            cert: signed.cert.der().to_vec(),
            key: signed.signing_key.serialize_der(),
        })
    }
}

pub(super) struct Store {
    db: Connection,
    // A rebuilt dev executable has a new Keychain identity. Restore the
    // pairing metadata, but only unlock credentials on an explicit enable.
    persist_sharing: bool,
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
            persist_sharing: std::env::var_os("HASTE_INSTANCE").is_none(),
            #[cfg(test)]
            ephemeral: None,
        })
    }

    #[cfg(test)]
    pub fn ephemeral() -> Self {
        Self {
            db: Connection::open_in_memory().unwrap(),
            persist_sharing: true,
            ephemeral: Some(Default::default()),
        }
    }

    pub fn load(&self) -> Result<Status> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS sharing (id INTEGER PRIMARY KEY, enabled INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS phone (id INTEGER PRIMARY KEY, name TEXT NOT NULL,
                 model TEXT NOT NULL, last_seen INTEGER NOT NULL, expanded INTEGER NOT NULL DEFAULT 0,
                 intelligence INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS requests (id BLOB PRIMARY KEY) WITHOUT ROWID;",
        ).map_err(|_| DB_ERROR)?;
        // Never extend an existing pairing's permissions on upgrade.
        for column in ["expanded", "intelligence"] {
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
        let enabled = self.persist_sharing
            && self
                .db
                .query_row("SELECT enabled FROM sharing WHERE id=1", [], |r| r.get(0))
                .optional()
                .map_err(|_| DB_ERROR)?
                .unwrap_or(false);
        let device = self
            .db
            .query_row(
                "SELECT name, model, last_seen, expanded, intelligence FROM phone WHERE id=1",
                [],
                |r| {
                    Ok(Device {
                        name: r.get(0)?,
                        model: r.get(1)?,
                        last_seen: r.get(2)?,
                        connected: false,
                        expanded: r.get(3)?,
                        intelligence: r.get(4)?,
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
        if !self.persist_sharing {
            return Ok(());
        }
        self.db
            .execute("INSERT OR REPLACE INTO sharing VALUES (1, ?)", [enabled])
            .map(|_| ())
            .map_err(|_| DB_ERROR)
    }

    pub fn remember(&self, device: &Device) -> Result<()> {
        self.db
            .execute(
                "INSERT OR REPLACE INTO phone (id,name,model,last_seen,expanded,intelligence) VALUES (1, ?, ?, ?, ?, ?)",
                (&device.name, &device.model, device.last_seen, device.expanded, device.intelligence),
            )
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

    pub async fn identity(&mut self) -> Result<Identity> {
        if let Some(value) = self.read(IDENTITY).await? {
            return serde_json::from_str(&value).map_err(|_| KEY_ERROR);
        }
        let identity = Identity::create()?;
        self.set(
            IDENTITY,
            Some(serde_json::to_string(&identity).map_err(|_| KEY_ERROR)?),
        )
        .await?;
        Ok(identity)
    }

    pub async fn trust(&mut self) -> Result<[u8; 32]> {
        let value = self
            .read(PHONE)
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
        removed?;
        self.db
            .execute("DELETE FROM requests", [])
            .map_err(|_| DB_ERROR)?;
        Ok(())
    }

    async fn read(&mut self, account: &'static str) -> Result<Option<String>> {
        #[cfg(test)]
        if let Some(items) = &self.ephemeral {
            return Ok(items.get(account).cloned());
        }
        keychain(account, |entry| match entry.get_password() {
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
        keychain(account, move |entry| match value {
            Some(value) => entry.set_password(&value),
            None => match entry.delete_credential() {
                Err(keyring::Error::NoEntry) => Ok(()),
                result => result,
            },
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::server::{Desktop, Server};
    use tokio::sync::{mpsc, watch};

    #[test]
    fn upgrade_does_not_grant_provider_or_agent_access() {
        let store = Store::ephemeral();
        store.db.execute_batch(
            "CREATE TABLE phone(id INTEGER PRIMARY KEY, name TEXT, model TEXT, last_seen INTEGER, expanded INTEGER);
             INSERT INTO phone VALUES (1, 'Phone', 'iPhone', 42, 1);"
        ).unwrap();
        let mut device = store.load().unwrap().device.unwrap();
        assert!(device.expanded && !device.intelligence);
        device.intelligence = true;
        store.remember(&device).unwrap();
        assert_eq!(store.load().unwrap().device, Some(device));
    }

    #[tokio::test]
    async fn dev_restart_keeps_the_pairing_without_unlocking_or_publishing() {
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
        store.persist_sharing = false;
        let mut server = Server::new(store, Desktop::test().0).unwrap();
        server.publish = |_| panic!("sharing started without user action");
        let (controls, rx) = mpsc::unbounded_channel();
        let (state, status) = watch::channel(Status::default());
        drop(controls);
        server.serve(rx, state).await;
        // No credential is present. An attempted restore would report a
        // missing phone credential, even before starting the listener.
        assert_eq!(
            *status.borrow(),
            Status {
                device: Some(device),
                ..Default::default()
            }
        );
    }
}

async fn keychain<T: Send + 'static>(
    account: &'static str,
    operation: impl FnOnce(keyring::Entry) -> std::result::Result<T, keyring::Error> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || {
        let service = crate::storage::keychain_service();
        if service == "haste" && std::env::var_os("HASTE_INSTANCE").is_some() {
            return Err(KEY_ERROR);
        }
        let entry = keyring::Entry::new(&service, account).map_err(|_| KEY_ERROR)?;
        operation(entry).map_err(|_| KEY_ERROR)
    })
    .await
    .map_err(|_| KEY_ERROR)?
}
