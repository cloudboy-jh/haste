use super::*;
use crate::safety::DefaultGate;
use crate::agent::{
    run::{AgentRun, RunChannels, RunConfig, RunEvent, RunOutcome},
    tools::ToolRegistry,
};
use serde_json::json;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::sleep;
use wire::Endpoint;

// The ignored test owns its process and socket. No other task can accidentally
// connect to this test profile, and unit tests never consume a real pairing.
tokio::task_local! {
    static ISOLATED: Arc<Pairing>;
}

pub(super) fn pairing(browser: Browser) -> Result<Arc<Pairing>> {
    if !matches!(browser, Browser::Brave) {
        return Err(unavailable("No test Chrome session."));
    }
    ISOLATED
        .try_with(Arc::clone)
        .map_err(|_| unavailable("No isolated browser session."))
}

#[test]
fn profile_endpoint_cannot_redirect_to_other_hosts_or_page_sockets() {
    assert_eq!(
        Endpoint::parse("12345\r\n/devtools/browser/1d12c138-1601-4176-8c0f-77fef6143688\r\n")
            .unwrap()
            .port,
        12345
    );
    assert_eq!(
        Endpoint::parse("12345\n/devtools/browser").unwrap().port,
        12345
    );
    for contents in [
        "0\n/devtools/browser",
        "12345\nws://other/devtools/browser",
        "12345\n/devtools/page/1d12c138-1601-4176-8c0f-77fef6143688",
        "12345\n/devtools/browser/../page",
        "12345\n/devtools/browser?target=page",
        "12345\n/devtools/browser\nInjected: header",
        "12345",
    ] {
        assert!(Endpoint::parse(contents).is_none(), "{contents}");
    }
}

#[test]
fn authorization_is_browser_specific_and_exclusions_take_precedence() {
    let mut settings = crate::storage::Settings {
        browser: "chrome".into(),
        browser_access: false,
        ..Default::default()
    };
    assert!(Browser::Chrome.check_access(&settings).is_err());
    settings.browser_access = true;
    assert!(Browser::Chrome.check_access(&settings).is_ok());
    assert!(Browser::Brave.check_access(&settings).is_err());
    settings.excluded_apps.push("chrome.exe".into());
    assert!(Browser::Chrome.check_access(&settings).is_err());
}

#[tokio::test]
async fn status_does_not_pair_or_wait_behind_a_pending_connection() {
    let pairing = Pairing::new();
    assert_eq!(pairing.connection_status().await, "not connected");
    let _slot = pairing.socket.lock().await;
    assert_eq!(pairing.connection_status().await, "busy");
}

#[tokio::test]
async fn invalid_mutations_are_not_delegated_to_another_transport() {
    for args in [
        json!({"browser":"brave","op":"create","count":0}),
        json!({"browser":"brave","op":"create","count":21}),
        json!({"browser":"chrome","op":"create","count":1.5}),
        json!({"browser":"chrome","op":"create","window_id":-1}),
        json!({"browser":"brave","op":"create","url":"file:///C:/private"}),
        json!({"browser":"brave","op":"navigate","url":"https://user:pass@example.com"}),
        json!({"browser":"brave","op":"navigate","url":"javascript:alert(1)"}),
        json!({"browser":"chrome","op":"navigate","url":"https:unqualified.example"}),
        json!({"browser":"chrome","op":"navigate","url":"https://example.org\\path"}),
        json!({"browser":"chrome","op":"navigate","url":"https:///example.org"}),
        json!({"browser":"chrome","op":"navigate","url":"https://example.org","index":null}),
        json!({"browser":"chrome","op":"create","window_id":null}),
        json!({"browser":"chrome","op":"navigate"}),
        json!({"browser":"brave","op":"create","display":null}),
        json!({"browser":"brave","op":"create","displays":[]}),
        json!({"browser":"brave","op":"create","display":{"x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"primary":true}}),
        json!({"browser":"brave","op":"create","display":{"x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"primary":true},
            "displays":[{"x":0,"y":0,"width":1920,"height":1080,"scale":1.25,"primary":true}]}),
    ] {
        assert!(
            !execute(&args)
                .await
                .unwrap_err()
                .message
                .starts_with("unavailable:"),
            "{args}"
        );
    }
}

#[test]
fn lost_confirmation_never_permits_replay_including_on_the_first_tab() {
    for completed in [0, 1, 2] {
        let mut attempt = Attempt {
            started: Instant::now(),
            requested: 3,
            completed,
            sent: true,
            code: "cancelled",
        };
        let error =
            finish(&mut attempt, Err(unavailable("Multiple browser windows."))).unwrap_err();
        assert!(!error.message.starts_with("unavailable:"));
        assert!(error.message.contains(&format!("{completed} of 3")));
        assert_eq!(
            attempt.code,
            if completed == 0 {
                "uncertain"
            } else {
                "partial"
            }
        );
    }
}

struct Isolated {
    child: Child,
    profile: PathBuf,
}

impl Drop for Isolated {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

impl Isolated {
    async fn start() -> (Self, Socket) {
        let data = std::env::var_os("HASTE_DATA_DIR")
            .filter(|path| !path.is_empty())
            .expect("Run in a dedicated test process with a temporary HASTE_DATA_DIR");
        assert_eq!(
            crate::storage::Settings::path(),
            PathBuf::from(data).join("settings.json")
        );
        assert!(
            !crate::storage::Settings::path().exists(),
            "Use an empty test data directory"
        );
        #[cfg(windows)]
        let bin = crate::actions::launch::installed_browser()
            .filter(|path| {
                path.file_name()
                    .is_some_and(|exe| exe.eq_ignore_ascii_case("brave.exe"))
            })
            .expect("Install Brave to exercise the two Brave commands");
        #[cfg(not(windows))]
        let bin = [
            "/usr/bin/brave-browser",
            "/usr/bin/brave-browser-stable",
            "/usr/bin/brave",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .expect("Install Brave");
        let profile =
            std::env::temp_dir().join(format!("haste-paired-{}", getrandom::u64().unwrap()));
        std::fs::create_dir(&profile).unwrap();
        let child = Command::new(&bin)
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--headless=new",
                "--remote-debugging-address=127.0.0.1",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--disable-extensions",
                "--disable-component-update",
                "--disable-background-networking",
                "about:blank",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut isolated = Self { child, profile };
        let endpoint = loop {
            assert!(
                isolated.child.try_wait().unwrap().is_none(),
                "Headless Brave exited"
            );
            if let Some(endpoint) = Endpoint::read(&isolated.profile) {
                break endpoint;
            }
            sleep(Duration::from_millis(40)).await;
        };
        #[cfg(windows)]
        let owner = owner::Owner::listener(endpoint.port).unwrap();
        #[cfg(windows)]
        assert!(owner.matches_child(isolated.child.id(), &bin));
        let stream = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, endpoint.port))
            .await
            .unwrap();
        #[cfg(windows)]
        owner.check_connection(&stream).unwrap();
        let mut socket = Socket::handshake(stream, &endpoint).await.unwrap();
        while pages(&mut socket).await.is_empty() {
            sleep(Duration::from_millis(40)).await;
        }
        (isolated, socket)
    }
}

async fn pages(socket: &mut Socket) -> Vec<String> {
    let result = socket
        .call("Target.getTargets", json!({"filter":[{"type":"page"}]}))
        .await
        .unwrap();
    result["targetInfos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|target| target["targetId"].as_str().unwrap().to_owned())
        .collect()
}

async fn list() -> Value {
    let result = execute(&json!({"browser":"brave","op":"list"}))
        .await
        .unwrap();
    serde_json::from_str(&result).unwrap()
}

async fn local_navigation(window: &Value, op: &str, path: &'static str) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", server.local_addr().unwrap());
    // Chromium may speculatively open an idle connection before the GET.
    let serve = tokio::spawn(async move {
        let mut clients = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                incoming = server.accept() => {
                    let (stream, _) = incoming.unwrap();
                    clients.spawn(async move {
                        let mut reader = BufReader::new(stream);
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap() == 0 {
                            return false;
                        }
                        if !line.starts_with(&format!("GET {path} ")) {
                            return false;
                        }
                        loop {
                            line.clear();
                            if reader.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                                break;
                            }
                        }
                        reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").await.unwrap();
                        true
                    });
                }
                Some(client) = clients.join_next(), if !clients.is_empty() => {
                    if client.unwrap() {
                        break;
                    }
                }
            }
        }
    });
    let result = execute(
        &json!({"browser":"brave","op":op,"url":format!("{origin}{path}"),"window_id":window}),
    )
    .await;
    timeout(Duration::from_secs(3), serve)
        .await
        .unwrap()
        .unwrap();
    assert!(!result.unwrap().contains("private"));
    let found = execute(&json!({"browser":"brave","op":"localhost"}))
        .await
        .unwrap();
    assert!(found.contains(&origin));
    assert!(!found.contains("private"));
}

async fn direct(command: &str) {
    let (_tx, steer) = mpsc::unbounded_channel();
    let (events, mut rx) = mpsc::unbounded_channel();
    let run = AgentRun::new(
        None,
        Arc::new(ToolRegistry::empty()),
        Arc::new(DefaultGate::new()),
        Arc::new(crate::overlay::ConsoleOverlay::new(false)),
        RunConfig::default(),
        command.into(),
        crate::context::WindowContext::unknown(),
        RunChannels {
            steer,
            events,
            cancel: Default::default(),
        },
    );
    let start = Instant::now();
    let result = timeout(Duration::from_secs(2), run.run())
        .await
        .expect("three tabs took >= 2 s");
    let elapsed = start.elapsed();
    let RunOutcome::Done { artifacts, .. } = result else {
        panic!("{result:?}")
    };
    assert!(elapsed < Duration::from_secs(2));
    eprintln!("{command}: {}ms", elapsed.as_millis());
    assert_eq!(artifacts.report.model_calls, 0);
    let attempt = artifacts.report.attempts.last().unwrap();
    assert_eq!(attempt.strategy, "cdp");
    assert_eq!((attempt.requested, attempt.completed), (3, 3));
    assert_eq!(attempt.code, "ok");
    assert!(matches!(
        rx.try_recv(),
        Ok(RunEvent::Finished {
            first_action: Some(_),
            ..
        })
    ));
}

#[tokio::test]
#[ignore = "starts a disposable headless Brave; requires an empty temporary HASTE_DATA_DIR"]
async fn isolated_existing_session() {
    let (mut isolated, mut socket) = timeout(Duration::from_secs(15), Isolated::start())
        .await
        .unwrap();
    let original = pages(&mut socket).await;
    assert_eq!(original.len(), 1);
    assert!(socket.visible_in_test_profile(&original[0]).await);
    let pairing = Arc::new(Pairing::new());
    *pairing.socket.lock().await = Some(socket);
    ISOLATED.scope(pairing.clone(), async {
        let mut snapshot = list().await;
        crate::timing::enable(true);
        let commands = [
            "Start three new tabs in Brave Browser",
            "Open three new tabs in Brave",
            "Open Brave and create three new tabs",
        ];
        for command in commands {
            direct(command).await;
            let after = list().await;
            assert_eq!(after["window_id"], snapshot["window_id"]);
            let before = snapshot["tabs"].as_array().unwrap();
            let tabs = after["tabs"].as_array().unwrap();
            assert_eq!(tabs.len(), before.len() + 3);
            assert!(before.iter().all(|prior| tabs.iter().any(|tab| tab["id"] == prior["id"])));
            let mut slot = pairing.socket.lock().await;
            let socket = slot.as_mut().unwrap();
            let current = pages(socket).await;
            assert_eq!(current.len(), tabs.len());
            for page in &current {
                assert_eq!(socket.visible_in_test_profile(page).await, page == &original[0]);
            }
            snapshot = after;
        }
        let stats = crate::timing::summary();
        crate::timing::enable(false);
        for s in stats {
            eprintln!(
                "{}: median {:.1} ms, p95 {:.1} ms, n={}",
                s.label, s.median_ms, s.p95_ms, s.count
            );
        }
        local_navigation(&snapshot["window_id"], "navigate", "/one?private=1").await;
        local_navigation(&snapshot["window_id"], "create", "/two?private=2").await;
        let primary = json!({"x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"primary":true});
        let left = json!({"x":-1920,"y":0,"width":1920,"height":1080,"scale":1.0,"primary":false});
        let off_screen = execute(&json!({"browser":"brave","op":"create","display":left,"displays":[left,primary]})).await.unwrap_err();
        assert!(off_screen.message.starts_with("unavailable:"));
        let wrong = execute(&json!({"browser":"brave","op":"create","window_id":2147483647})).await.unwrap_err();
        assert!(!wrong.message.starts_with("unavailable:"));
        let mut slot = pairing.socket.lock().await;
        let socket = slot.as_mut().unwrap();
        let total = snapshot["tabs"].as_array().unwrap().len() + 2;
        assert_eq!(pages(socket).await.len(), total);
        assert!(socket.visible_in_test_profile(&original[0]).await);
        socket.call("Target.createTarget", json!({"url":"about:blank","background":true,"newWindow":true})).await.unwrap();
        drop(slot);
        let ambiguous = execute(&json!({"browser":"brave","op":"create","count":3,"window_id":snapshot["window_id"]})).await.unwrap_err();
        assert!(ambiguous.message.starts_with("unavailable:"));
        let mut slot = pairing.socket.lock().await;
        let socket = slot.as_mut().unwrap();
        assert_eq!(pages(socket).await.len(), total + 1);
        let _ = socket.call("Browser.close", json!({})).await;
    }).await;
    timeout(Duration::from_secs(4), async {
        while isolated.child.try_wait().unwrap().is_none() {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Headless Brave did not close");
}

#[tokio::test]
#[ignore = "disposable headless Brave, public GitHub pages and a dedicated empty HASTE_DATA_DIR"]
async fn isolated_repository_request() {
    let (_isolated, mut socket) = timeout(Duration::from_secs(15), Isolated::start())
        .await
        .unwrap();
    let original = pages(&mut socket).await;
    assert_eq!(original.len(), 1);
    let pairing = Arc::new(Pairing::new());
    *pairing.socket.lock().await = Some(socket);
    let mut settings = crate::storage::Settings::default();
    // Use public projects, not any of the user's actual remote URLs.
    let urls = [
        "https://github.com/rust-lang/rust",
        "https://github.com/rust-lang/cargo",
    ];
    settings.repo_aliases.insert("compi".into(), urls[0].into());
    settings.repo_aliases.insert("haste".into(), urls[1].into());
    let (_tx, steer) = mpsc::unbounded_channel();
    let (events, _rx) = mpsc::unbounded_channel();
    let mut run = AgentRun::new(
        None,
        Arc::new(ToolRegistry::empty()),
        Arc::new(DefaultGate::new()),
        Arc::new(crate::overlay::ConsoleOverlay::new(false)),
        RunConfig::default(),
        "Open the Compi and Haste repo pages in 2 new tabs".into(),
        crate::context::WindowContext::unknown(),
        RunChannels {
            steer,
            events,
            cancel: Default::default(),
        },
    );
    run.settings = settings;
    ISOLATED
        .scope(pairing.clone(), async {
            let before = list().await;
            let outcome = run.run().await;
            let RunOutcome::Done { artifacts, .. } = outcome else {
                panic!("{outcome:?}")
            };
            assert_eq!(artifacts.report.model_calls, 0);
            assert_eq!(
                artifacts
                    .report
                    .attempts
                    .iter()
                    .map(|r| r.completed)
                    .sum::<u32>(),
                2
            );
            assert_eq!(list().await["window_id"], before["window_id"]);
            let mut guard = pairing.socket.lock().await;
            let socket = guard.as_mut().unwrap();
            let strip = socket
                .call("Target.getTargets", json!({"filter":[{"type":"tab"}]}))
                .await
                .unwrap();
            let targets = strip["targetInfos"].as_array().unwrap();
            assert_eq!(targets.len(), 3);
            for url in urls {
                assert!(targets
                    .iter()
                    .any(|tab| tab["url"] == url && tab["embedderData"]["tabActive"] == false));
            }
            assert!(socket.visible_in_test_profile(&original[0]).await);
            let _ = socket.call("Browser.close", json!({})).await;
        })
        .await;
}
