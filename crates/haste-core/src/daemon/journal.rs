use super::inventory;
use super::{data_dir, now_unix_ms, Error, File, Result, Settings, State};
use rusqlite::{params, Connection, OpenFlags};
use serde::Serialize;
use std::path::Path;
use std::sync::RwLock;

const DB: &str = "activity.sqlite3";
const KEEP: usize = 500;

pub(super) fn error(e: impl std::fmt::Display) -> Error {
    Error::with_fix(
        format!("Could not access Haste Activity: {e}"),
        "check the Haste data directory",
    )
}

type Label = std::borrow::Cow<'static, str>;

#[cfg_attr(windows, derive(Serialize, serde::Deserialize))]
pub(super) enum Change {
    Begin(Label, Label),
    Kind(Label),
    Progress(Label),
    Dispatch(Label, String),
    AppResult(Label, Label),
    Changes(super::feed::Changes),
    History(String),
    Finish(State),
}

#[derive(Debug, Serialize)]
pub struct Activity {
    pub machine: String,
    pub online: bool,
    pub records: Vec<Record>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Record {
    pub id: String,
    pub source: String,
    pub kind: String,
    pub target: Option<String>,
    pub requested_ms: u64,
    pub executing_ms: Option<u64>,
    pub dispatched_ms: Option<u64>,
    pub finished_ms: Option<u64>,
    pub state: String,
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<super::feed::Changes>,
}

pub(super) fn cutoff(days: u32) -> u64 {
    now_unix_ms().saturating_sub(u64::from(days) * 86_400_000)
}

pub(super) struct Journal(Connection);

fn has_changes(db: &Connection) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('activity') WHERE name='change_counts')",
        [],
        |row| row.get(0),
    )
    .map_err(error)
}

impl Journal {
    pub(super) fn open(dir: &Path, days: u32) -> Result<Self> {
        let path = dir.join(DB);
        let mut options = File::options();
        options.create(true).truncate(false).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path).map_err(error)?;
        let db = Connection::open(path).map_err(error)?;
        db.execute_batch(
            "PRAGMA secure_delete=ON;
             CREATE TABLE IF NOT EXISTS machine (id TEXT PRIMARY KEY);
             INSERT INTO machine SELECT lower(hex(randomblob(16))) WHERE NOT EXISTS (SELECT 1 FROM machine);
             CREATE TABLE IF NOT EXISTS activity (
                id TEXT PRIMARY KEY, source TEXT NOT NULL, kind TEXT NOT NULL, target TEXT,
                requested INTEGER NOT NULL, executing INTEGER, dispatched INTEGER, finished INTEGER,
                state TEXT NOT NULL, revision INTEGER NOT NULL DEFAULT 1, history TEXT);
             CREATE INDEX IF NOT EXISTS finished ON activity(finished);
             CREATE TABLE IF NOT EXISTS hidden_work (key BLOB PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS work_claims (key BLOB PRIMARY KEY) WITHOUT ROWID;"
        ).map_err(error)?;
        if !has_changes(&db)? {
            db.execute_batch("ALTER TABLE activity ADD COLUMN change_counts TEXT")
                .map_err(error)?;
        }
        // Only the exclusive owner can conclude the prior runtime is gone.
        db.execute("UPDATE activity SET state='unknown', finished=?1, revision=revision+1 WHERE finished IS NULL", [now_unix_ms()]).map_err(error)?;
        let journal = Self(db);
        journal.prune(days)?;
        Ok(journal)
    }

    // Only a digest of an opaque source revision. Deleting history cannot
    // re-enable a reply that may already have crossed the source boundary.
    pub(super) fn claim(&self, key: &[u8; 32]) -> Result<bool> {
        self.0
            .execute(
                "INSERT OR IGNORE INTO work_claims VALUES (?)",
                [key.as_slice()],
            )
            .map(|n| n == 1)
            .map_err(error)
    }

    // Hiding revisions is independent of History and of write-once reply claims.
    pub(super) fn dismiss(&self, keys: &[[u8; 32]]) -> Result<()> {
        let tx = self.0.unchecked_transaction().map_err(error)?;
        {
            let mut insert = tx
                .prepare("INSERT OR IGNORE INTO hidden_work VALUES (?)")
                .map_err(error)?;
            for key in keys {
                insert.execute([key.as_slice()]).map_err(error)?;
            }
        }
        tx.execute(
            "DELETE FROM hidden_work WHERE rowid IN (
            SELECT rowid FROM hidden_work ORDER BY rowid DESC LIMIT -1 OFFSET 512)",
            [],
        )
        .map_err(error)?;
        tx.commit().map_err(error)
    }

    #[cfg(windows)]
    pub(super) fn detach(&self, days: u32) -> Result<()> {
        let count = self
            .0
            .execute(
                "UPDATE activity SET state='unknown', finished=?1, revision=revision+1
             WHERE source='desktop' AND finished IS NULL",
                [now_unix_ms()],
            )
            .map_err(error)?;
        if count != 0 {
            self.prune(days)?;
            super::feed::CHANGED.notify_one();
        }
        Ok(())
    }

    pub(super) fn prune(&self, days: u32) -> Result<()> {
        self.0.execute(
            "DELETE FROM activity WHERE finished <= ?1 OR rowid IN (
                SELECT rowid FROM activity WHERE finished IS NOT NULL ORDER BY finished DESC, rowid DESC LIMIT -1 OFFSET ?2)",
            params![cutoff(days), if days == 0 { 0 } else { KEEP }],
        ).map_err(error)?;
        Ok(())
    }

    pub(super) fn forget(&self, history: Option<&str>) -> Result<()> {
        let removed = self
            .0
            .execute(
                "DELETE FROM activity WHERE (?1 IS NULL AND finished IS NOT NULL) OR history=?1",
                [history],
            )
            .map_err(error)?;
        if removed != 0 {
            super::feed::CHANGED.notify_one();
        }
        Ok(())
    }

    pub(super) fn apply(
        &self,
        id: &str,
        at: u64,
        change: Change,
        settings: &RwLock<Settings>,
    ) -> Result<()> {
        // No upserts for progress: an expired or finished request cannot be
        // revived by a delayed callback, even after history is cleared.
        match change {
            Change::Begin(source, kind) => self.0.execute(
                "INSERT INTO activity(id,source,kind,requested,state) VALUES(?1,?2,?3,?4,'requested')",
                params![id, source, kind, at],
            ),
            Change::Progress(state) => self.0.execute(
                "UPDATE activity SET state=?2, executing=coalesce(executing,?3), revision=revision+1 WHERE id=?1 AND finished IS NULL AND state!=?2",
                params![id, state, at],
            ),
            Change::Kind(kind) => self.0.execute(
                "UPDATE activity SET kind=?2, revision=revision+1 WHERE id=?1 AND finished IS NULL AND dispatched IS NULL AND kind!=?2",
                params![id, kind],
            ),
            Change::Changes(counts) => self.0.execute(
                "UPDATE activity SET change_counts=?2, revision=revision+1 WHERE id=?1 AND finished IS NULL",
                params![id, serde_json::to_string(&counts).map_err(error)?],
            ),
            Change::History(history) => self.0.execute(
                "UPDATE activity SET history=?2 WHERE id=?1 AND finished IS NULL", params![id, history],
            ),
            Change::AppResult(kind, app) => self.0.execute(
                "UPDATE activity SET kind=?2, target=?3, revision=revision+1 WHERE id=?1 AND finished IS NULL",
                params![id, kind, app],
            ),
            Change::Dispatch(op, exe) => {
                let target = crate::storage::events::application(&exe, &settings.read().unwrap());
                self.0.execute(
                    "UPDATE activity SET kind=CASE WHEN dispatched IS NULL THEN ?2 ELSE 'multiple' END,
                     target=CASE WHEN dispatched IS NULL THEN ?3 END, dispatched=coalesce(dispatched,?4), revision=revision+1
                     WHERE id=?1 AND finished IS NULL", params![id, op, target, at],
                )
            }
            Change::Finish(state) => {
                let days = settings.read().unwrap().retention_days;
                if days == 0 {
                    self.0.execute("DELETE FROM activity WHERE id=?1 AND finished IS NULL", [id])
                } else {
                    // Cancelling the wait cannot undo a native write.
                    self.0.execute("UPDATE activity SET state=CASE WHEN ?2='cancelled' AND dispatched IS NOT NULL THEN 'unknown' ELSE ?2 END,
                        finished=?3, revision=revision+1 WHERE id=?1 AND finished IS NULL",
                        params![id, state.label(), at]).map_err(error)?;
                    return self.prune(days);
                }
            }
        }.map_err(error)?;
        Ok(())
    }

    fn read(&self, settings: &Settings, online: bool, live: bool) -> Result<Activity> {
        let machine = self
            .0
            .query_row("SELECT id FROM machine", [], |row| row.get(0))
            .map_err(error)?;
        // The read-only CLI may reach a previous release's database before
        // the desktop owner has migrated it.
        let counts = if online || has_changes(&self.0)? {
            "change_counts"
        } else {
            "NULL"
        };
        let mut stmt = self.0.prepare(&format!(
            "SELECT id,source,kind,target,requested,executing,dispatched,finished,state,revision,{counts} FROM activity
             WHERE (?4 AND finished IS NULL) OR (?1>0 AND finished>?2) ORDER BY rowid DESC LIMIT ?3"
        )).map_err(error)?;
        let days = if live { 0 } else { settings.retention_days };
        let records = stmt
            .query_map(params![days, cutoff(days), KEEP, !live || online], |row| {
                let target: Option<String> = row.get(3)?;
                let finished_ms = row.get(7)?;
                Ok(Record {
                    id: row.get(0)?,
                    source: row.get(1)?,
                    kind: row.get(2)?,
                    target: target
                        .filter(|app| inventory::allowed_app(app, None, &settings.excluded_apps)),
                    requested_ms: row.get(4)?,
                    executing_ms: row.get(5)?,
                    dispatched_ms: row.get(6)?,
                    finished_ms,
                    state: if !online && finished_ms.is_none() {
                        "unknown".into()
                    } else {
                        row.get(8)?
                    },
                    revision: row.get(9)?,
                    changes: row
                        .get::<_, Option<String>>(10)?
                        .and_then(|s| serde_json::from_str(&s).ok()),
                })
            })
            .map_err(error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(error)?;
        Ok(Activity {
            machine,
            online,
            records,
        })
    }
}

/// A separate CLI reader never starts a second listener or recovers active rows.
pub fn activity() -> Result<Activity> {
    snapshot(false)
}

/// Join desktop receipts to the private local history without adding a
/// history identifier, summary or transcript to any shared snapshot.
pub fn desktop_history() -> Result<std::collections::HashMap<String, String>> {
    let path = data_dir().join(DB);
    if !path.try_exists().map_err(error)? {
        return Ok(Default::default());
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(error)?;
    let mut query = db.prepare(
        "SELECT id,history FROM activity WHERE history IS NOT NULL ORDER BY rowid DESC LIMIT 16"
    ).map_err(error)?;
    let links = query
        .query_map([], |row| {
            Ok((format!("haste:{}", row.get::<_, String>(0)?), row.get(1)?))
        })
        .map_err(error)?;
    links.collect::<rusqlite::Result<_>>().map_err(error)
}

pub(super) fn filter_hidden(
    items: &mut Vec<super::feed::Item>,
    prior: &[[u8; 32]],
) -> Result<(), String> {
    if items.is_empty() {
        return Ok(());
    }
    let db = Connection::open_with_flags(data_dir().join(DB), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| error(e).message)?;
    let mut hidden = db
        .prepare("SELECT 1 FROM hidden_work WHERE key=?")
        .map_err(|e| error(e).message)?;
    let mut failure = None;
    items.retain(|item| {
        let key = super::feed::claim_key(&item.id, &item.revision);
        match hidden.exists([key.as_slice()]) {
            Ok(found) => !found && !prior.contains(&key),
            Err(e) => {
                failure = Some(error(e).message);
                false
            }
        }
    });
    failure.map_or(Ok(()), Err)
}

pub(super) fn filter_claimed(
    items: &mut [super::feed::Item],
    read_only: bool,
) -> Result<(), String> {
    if !items.iter().any(|item| item.action.is_some()) {
        return Ok(());
    }
    let mut check = || -> rusqlite::Result<()> {
        let db =
            Connection::open_with_flags(data_dir().join(DB), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut claimed = db.prepare("SELECT 1 FROM work_claims WHERE key=?")?;
        for item in items.iter_mut().filter(|item| item.action.is_some()) {
            if read_only
                || claimed.exists([super::feed::claim_key(&item.id, &item.revision).as_slice()])?
            {
                item.action = None;
                item.choices.clear();
                if item.state == "waiting" {
                    item.detail = if cfg!(windows) {
                        "Check the original session on this PC.".into()
                    } else {
                        "Check the original session on your Mac.".into()
                    };
                }
            }
        }
        Ok(())
    };
    check().map_err(|e| error(e).message)
}

pub(super) fn live() -> Result<Option<Activity>> {
    if !data_dir().join(DB).try_exists().map_err(error)? {
        return Ok(None);
    }
    snapshot(true).map(Some)
}

fn snapshot(live: bool) -> Result<Activity> {
    let settings = inventory::settings().map_err(Error::new)?;
    let dir = data_dir();
    let lock = File::open(dir.join("daemon.lock")).map_err(|_| {
        Error::with_fix(
            "No local Activity yet.",
            if cfg!(windows) {
                "start Haste on this PC"
            } else {
                "start Haste on this Mac"
            },
        )
    })?;
    let online = match lock.try_lock_shared() {
        Ok(()) => {
            lock.unlock().map_err(error)?;
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(e) => return Err(error(e)),
    };
    let db = Connection::open_with_flags(dir.join(DB), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(error)?;
    let snapshot = Journal(db).read(&settings, online, live)?;
    let current = inventory::settings().map_err(Error::new)?;
    if current.excluded_apps != settings.excluded_apps
        || current.retention_days != settings.retention_days
    {
        return Err(Error::new(if cfg!(windows) {
            "App exclusions changed. Refresh to try again."
        } else {
            "Mac app exclusions changed. Refresh to try again."
        }));
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hiding_a_result_survives_restart_without_deleting_history_or_a_new_turn() {
        let dir = std::env::temp_dir().join(HistoryEntry::new_id());
        std::fs::create_dir(&dir).unwrap();
        let settings = RwLock::new(Settings::default());
        let db = Journal::open(&dir, 30).unwrap();
        for change in [
            Change::Begin("desktop".into(), "repositories".into()),
            Change::Changes(crate::daemon::feed::Changes {
                files: 2,
                added: 26,
                removed: 10,
            }),
            Change::History("original".into()),
            Change::Finish(State::Completed),
        ] {
            db.apply("a", now_unix_ms(), change, &settings).unwrap();
        }
        let key = super::super::feed::claim_key("haste:a", "3");
        db.dismiss(&[key, key]).unwrap();
        drop(db);
        let db = Journal::open(&dir, 30).unwrap();
        let history: String =
            db.0.query_row("SELECT history FROM activity WHERE id='a'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(history, "original");
        let snapshot = || db.read(&settings.read().unwrap(), true, false).unwrap();
        let retained = snapshot();
        assert_eq!(retained.records[0].id, "a");
        let counts = retained.records[0].changes.as_ref().unwrap();
        assert_eq!((counts.files, counts.added, counts.removed), (2, 26, 10));
        assert!(!serde_json::to_string(&retained)
            .unwrap()
            .contains("original"));
        db.forget(Some("original")).unwrap();
        assert!(snapshot().records.is_empty());
        let mut query =
            db.0.prepare("SELECT 1 FROM hidden_work WHERE key=?")
                .unwrap();
        assert!(query.exists([key.as_slice()]).unwrap());
        assert!(!query
            .exists([super::super::feed::claim_key("haste:a", "4").as_slice()])
            .unwrap());
        drop(query);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancellation_after_dispatch_does_not_claim_the_app_was_stopped() {
        let dir = std::env::temp_dir().join(HistoryEntry::new_id());
        std::fs::create_dir(&dir).unwrap();
        let db = Journal::open(&dir, 30).unwrap();
        let settings = RwLock::new(Settings::default());
        let now = now_unix_ms();
        for id in ["before", "after"] {
            db.apply(
                id,
                now,
                Change::Begin("iphone".into(), "command".into()),
                &settings,
            )
            .unwrap();
            db.apply(id, now, Change::Kind("open".into()), &settings)
                .unwrap();
            if id == "after" {
                db.apply(
                    id,
                    now,
                    Change::Dispatch("open".into(), "spotify.exe".into()),
                    &settings,
                )
                .unwrap();
            }
            db.apply(id, now, Change::Finish(State::Cancelled), &settings)
                .unwrap();
        }
        let result = db.read(&settings.read().unwrap(), true, false).unwrap();
        assert_eq!(result.records[0].state, "unknown");
        assert_eq!(result.records[1].state, "cancelled");
        let mut rows = result
            .records
            .into_iter()
            .map(crate::daemon::feed::Item::from);
        assert_eq!(
            rows.next().unwrap().evidence.unwrap().steps,
            ["Requested", "Dispatched", "Outcome unknown"]
        );
        assert_eq!(
            rows.next().unwrap().evidence.unwrap().steps,
            ["Requested", "Cancelled"]
        );
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn interruption_never_becomes_success_and_late_writes_cannot_revive_work() {
        let dir = std::env::temp_dir().join(HistoryEntry::new_id());
        std::fs::create_dir(&dir).unwrap();
        let settings = RwLock::new(Settings::default());
        let db = Journal::open(&dir, 30).unwrap();
        let now = now_unix_ms();
        assert!(db.claim(&[7; 32]).unwrap());
        assert!(!db.claim(&[7; 32]).unwrap());
        let send = |id, change| db.apply(id, now, change, &settings).unwrap();
        send("a", Change::Begin("desktop".into(), "task".into()));
        send("a", Change::Progress("running".into()));
        send("a", Change::Dispatch("open".into(), "spotify.exe".into()));
        send("a", Change::History("run-1".into()));
        send("b", Change::Begin("iphone".into(), "command".into()));
        send("b", Change::Finish(State::Blocked));
        send("b", Change::Progress("running".into()));
        let live = db.read(&settings.read().unwrap(), true, false).unwrap();
        let tasks = db.read(&settings.read().unwrap(), true, true).unwrap();
        assert_eq!(tasks.records.len(), 1);
        assert_eq!(tasks.records[0].id, "a");
        assert_eq!(live.records[0].state, "blocked");
        assert_eq!(live.records[0].executing_ms, None);
        assert_eq!(live.records[1].state, "running");
        assert_eq!(live.records[1].target.as_deref(), Some("spotify.exe"));
        assert_eq!(live.records[1].dispatched_ms, Some(now));
        assert_eq!(
            db.read(&settings.read().unwrap(), false, false)
                .unwrap()
                .records[1]
                .state,
            "unknown"
        );
        assert!(db
            .read(&settings.read().unwrap(), false, true)
            .unwrap()
            .records
            .is_empty());
        drop(db);
        let db = Journal::open(&dir, 30).unwrap();
        db.apply("a", now, Change::Finish(State::Verified), &settings)
            .unwrap();
        let mut restricted = settings.into_inner().unwrap();
        restricted.excluded_apps.push("spotify".into());
        let recovered = db.read(&restricted, true, false).unwrap();
        assert_eq!(live.machine, recovered.machine);
        assert_eq!(recovered.records[1].state, "unknown");
        assert_eq!(recovered.records[1].target, None);
        db.forget(Some("run-1")).unwrap();
        assert_eq!(
            db.read(&restricted, true, false).unwrap().records[0].id,
            "b"
        );
        db.prune(0).unwrap();
        assert!(!db.claim(&[7; 32]).unwrap());
        assert!(db.claim(&[8; 32]).unwrap());
        assert!(db
            .read(&restricted, true, false)
            .unwrap()
            .records
            .is_empty());
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    use crate::storage::HistoryEntry;
}
