use super::*;
use crate::storage::Settings;
use std::sync::{Arc, RwLock};
use tokio::process::Command;

// Use real processes: the profile lease, process identities and OnceLock must
// be independent. No ambient pairing, installed profile or Compi connection.
#[tokio::test]
async fn desktop_exit_keeps_the_owner_and_replay_claim() {
    const STEP: &str = "HASTE_TEST_HOST_STEP";
    const KEY: [u8; 32] = [39; 32];
    match std::env::var(STEP).as_deref() {
        Ok("host") => {
            let mut settings = Settings::default();
            settings.excluded_apps.push("Compi".into());
            settings.save().unwrap();
            timeout(Duration::from_secs(25), run(false))
                .await
                .unwrap()
                .unwrap();
        }
        Ok("first") => {
            let mut link = timeout(LIMIT, async {
                loop {
                    if let Some(pipe) = client::open().await.unwrap() {
                        break Link::new(pipe);
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
            link.send(&Hello::Desktop).await.unwrap();
            assert!(matches!(
                link.read::<ToDesktop>().await.unwrap(),
                ToDesktop::Status(Status { enabled: false, .. })
            ));
            assert!(super::super::start(Arc::new(RwLock::new(Settings::default()))).is_err());
            assert!(shutdown().await.is_err());
            link.send(&ToHost::Update(
                "unfinished".into(),
                crate::storage::now_unix_ms(),
                Change::Begin("desktop".into(), "task".into()),
            ))
            .await
            .unwrap();
            link.send(&ToHost::Claim(KEY)).await.unwrap();
            assert!(matches!(
                link.read().await.unwrap(),
                ToDesktop::Receipt(Ok(true))
            ));
            // Leave the receipt open, as on a crash.
        }
        Ok("reopen") => {
            let (_controls, mut status) = attach(
                #[cfg(target_os = "macos")]
                watch::channel(Vec::new()).1,
                #[cfg(target_os = "macos")]
                mpsc::unbounded_channel().0,
                #[cfg(target_os = "macos")]
                Default::default(),
                #[cfg(target_os = "macos")]
                Default::default(),
            );
            timeout(LIMIT, async {
                loop {
                    status.changed().await.unwrap();
                    if status.borrow_and_update().error.is_none() {
                        break;
                    }
                }
            })
            .await
            .unwrap();
            let (tx, rx) = oneshot::channel();
            OWNER
                .get()
                .unwrap()
                .try_send(Message::Claim(KEY, tx))
                .unwrap();
            assert!(!timeout(LIMIT, rx).await.unwrap().unwrap().unwrap());
            let db = rusqlite::Connection::open_with_flags(
                crate::storage::data_dir().join("activity.sqlite3"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            let state: String = db
                .query_row(
                    "SELECT state FROM activity WHERE id='unfinished' AND finished IS NOT NULL",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(state, "unknown");
            let mut activity = feed::subscribe();
            let snapshot = timeout(LIMIT, activity.wait_for(Option::is_some))
                .await
                .unwrap()
                .unwrap();
            match snapshot.as_ref().unwrap() {
                Ok(feed) => assert!(feed
                    .items
                    .iter()
                    .any(|item| item.id == "haste:unfinished" && item.action.is_none())),
                Err(error) => assert!(!crate::platform::workspace::interactive(), "{error}"),
            }
        }
        Ok("stop") => shutdown().await.unwrap(),
        _ => {
            let dir = tempfile::tempdir().unwrap();
            let instance = crate::storage::HistoryEntry::new_id();
            let spawn = |step: &str| {
                Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "daemon::host::tests::desktop_exit_keeps_the_owner_and_replay_claim",
                        "--nocapture",
                    ])
                    .env(STEP, step)
                    .env("HASTE_INSTANCE", &instance)
                    .env("HASTE_DATA_DIR", dir.path())
                    .env_remove("HASTE_PREVIEW")
                    .kill_on_drop(true)
                    .spawn()
                    .unwrap()
            };
            let mut host = spawn("host");
            for step in ["first", "reopen", "stop"] {
                assert!(host.try_wait().unwrap().is_none());
                assert!(
                    timeout(Duration::from_secs(8), spawn(step).wait())
                        .await
                        .unwrap()
                        .unwrap()
                        .success(),
                    "{step}"
                );
            }
            assert!(timeout(LIMIT, host.wait())
                .await
                .unwrap()
                .unwrap()
                .success());
        }
    }
}
