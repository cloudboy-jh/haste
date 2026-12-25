//! Only opaque run keys, delivery receipts and a Keychain binding live on disk.
use super::{OptionalExtension, Result, Store, DB_ERROR};
use crate::remote::server::alerts::Watches;
use sha2::{Digest, Sha256};

pub(super) const TOKEN: &str = "remote_apns_sandbox";

impl Store {
    pub(super) fn init_alerts(&self) -> Result<()> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS push (
                id INTEGER PRIMARY KEY CHECK(id=1), binding BLOB NOT NULL, watches TEXT NOT NULL DEFAULT '{}');
             CREATE TABLE IF NOT EXISTS notified (reference TEXT UNIQUE NOT NULL);
             CREATE TRIGGER IF NOT EXISTS trim_notified AFTER INSERT ON notified
                BEGIN DELETE FROM notified WHERE rowid <= NEW.rowid - 512; END;
             CREATE TRIGGER IF NOT EXISTS stop_alerts AFTER INSERT ON phone WHEN NOT NEW.activity
                BEGIN DELETE FROM push; END;
             CREATE TRIGGER IF NOT EXISTS forget_alerts AFTER DELETE ON phone
                BEGIN DELETE FROM push; DELETE FROM notified; END;
             CREATE TRIGGER IF NOT EXISTS disable_alerts AFTER INSERT ON sharing WHEN NOT NEW.enabled
                BEGIN DELETE FROM push; END;",
        ).map_err(|_| DB_ERROR)
    }

    pub(in crate::remote::server) fn stop_alerts(&self) -> Result<bool> {
        self.db
            .execute("DELETE FROM push", [])
            .map(|n| n != 0)
            .map_err(|_| DB_ERROR)
    }

    pub(in crate::remote::server) async fn clear_token(&mut self) -> Result<()> {
        if self.stop_alerts()? {
            self.set(TOKEN, None).await?;
        }
        Ok(())
    }

    pub(in crate::remote::server) async fn register_token(
        &mut self,
        trust: &[u8; 32],
        token: &str,
    ) -> Result<()> {
        let binding = binding(trust, token);
        self.set(TOKEN, Some(token.to_owned())).await?;
        self.db.execute("INSERT INTO push(id,binding) VALUES(1,?) ON CONFLICT(id) DO UPDATE SET binding=excluded.binding",
            [binding.as_slice()]).map_err(|_| DB_ERROR)?;
        Ok(())
    }

    pub(in crate::remote::server) async fn registered_token(
        &mut self,
        trust: &[u8; 32],
    ) -> Result<Option<String>> {
        let expected: Option<Vec<u8>> = self
            .db
            .query_row("SELECT binding FROM push WHERE id=1", [], |row| row.get(0))
            .optional()
            .map_err(|_| DB_ERROR)?;
        let Some(expected) = expected else {
            return Ok(None);
        };
        let token = self.read(TOKEN, true).await?;
        Ok(token.filter(|token| expected == binding(trust, token)))
    }

    pub(in crate::remote::server) fn watches(&self) -> Result<Watches> {
        let data: String = self
            .db
            .query_row("SELECT watches FROM push WHERE id=1", [], |row| row.get(0))
            .map_err(|_| DB_ERROR)?;
        serde_json::from_str(&data).map_err(|_| DB_ERROR)
    }

    pub(in crate::remote::server) fn save_watches(&self, watches: &Watches) -> Result<()> {
        let data = serde_json::to_string(watches).map_err(|_| DB_ERROR)?;
        match self
            .db
            .execute("UPDATE push SET watches=? WHERE id=1", [data])
        {
            Ok(1) => Ok(()),
            _ => Err(DB_ERROR),
        }
    }

    // Reserve before dispatch. A timeout is not evidence Apple didn't accept it.
    pub(in crate::remote::server) fn reserve_alert(&self, reference: &str) -> Result<bool> {
        self.db
            .execute(
                "INSERT OR IGNORE INTO notified(reference) VALUES(?)",
                [reference],
            )
            .map(|n| n == 1)
            .map_err(|_| DB_ERROR)
    }
}

fn binding(trust: &[u8; 32], token: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(trust)
        .chain_update(token.as_bytes())
        .finalize()
        .into()
}
