use super::*;
use crate::storage::events::TRACE_DIR;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::{client::TlsStream, rustls, TlsConnector};

const WAIT: Duration = Duration::from_secs(4);
const ID: &str = "F1EBAA79-767B-4526-97AA-C6258B5C6931";
const DENIED: &str = "65C98E5D-BB81-43C8-85C2-81A086A985AE";

fn server(store: Store) -> Server {
    let mut server = Server::new(store, Arc::new(RwLock::new(Settings::default()))).unwrap();
    server.publish = |identity| {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        Endpoint::new(identity, socket.into())
    };
    server
}

struct Phone(BufReader<TlsStream<TcpStream>>);

impl Phone {
    async fn send(&mut self, mut frame: Value) {
        frame["version"] = 1.into();
        let stream = self.0.get_mut();
        stream
            .write_all(format!("{frame}\n").as_bytes())
            .await
            .unwrap();
        stream.flush().await.unwrap();
    }

    async fn read(&mut self) -> Value {
        let mut line = String::new();
        timeout(WAIT, self.0.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["version"], 1);
        reply
    }

    async fn ask(&mut self, frame: Value) -> Value {
        self.send(frame).await;
        self.read().await
    }

    async fn disconnected(&mut self) {
        let mut line = String::new();
        assert!(matches!(
            timeout(WAIT, self.0.read_line(&mut line)).await.unwrap(),
            Ok(0) | Err(_)
        ));
    }
}

fn connect_to(pc: &Server, cert: Vec<u8>) -> impl AsyncFn() -> Phone + use<> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.into()).unwrap();
    let config = rustls::ClientConfig::builder_with_provider(
        rustls::crypto::aws_lc_rs::default_provider().into(),
    )
    .with_protocol_versions(&[&rustls::version::TLS13])
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));
    let address = pc.endpoint.as_ref().unwrap().local_addr().unwrap();
    async move || {
        let tcp = TcpStream::connect(address).await.unwrap();
        let stream = timeout(
            WAIT,
            connector.connect("localhost".try_into().unwrap(), tcp),
        )
        .await
        .unwrap()
        .unwrap();
        Phone(BufReader::new(stream))
    }
}

#[tokio::test]
async fn pairing_reconnect_uptime_and_revocation() {
    let traces = tempfile::tempdir().unwrap();
    TRACE_DIR.with_borrow_mut(|dir| *dir = Some(traces.path().into()));
    let mut pc = server(Store::ephemeral());
    assert!(!pc.status.enabled);
    assert!(pc.control(Control::StartPairing).await.is_err());
    assert!(pc.endpoint.is_none());
    pc.control(Control::Enable).await.unwrap();
    let cert = pc.store.identity(true).await.unwrap().cert;
    let nonce = "ab".repeat(32);
    let digest = Sha256::new()
        .chain_update(&cert)
        .chain_update(&nonce)
        .finalize();
    let code = digest[..6]
        .chunks_exact(2)
        .map(|b| format!("{:02x}{:02x}", b[0], b[1]))
        .collect::<Vec<_>>()
        .join("-");
    let address = pc.endpoint.as_ref().unwrap().local_addr().unwrap();
    let connect = connect_to(&pc, cert);
    let (control, rx) = mpsc::unbounded_channel();
    let (state, mut status) = watch::channel(Status::default());
    let task = tokio::spawn(pc.serve(rx, state));
    let pair = json!({"type":"pair", "name":"Test", "model":"iPhone", "nonce":nonce});
    let command = json!({"type":"command", "id":ID, "text":"What's my uptime on this machine?"});
    assert_eq!(connect().await.ask(pair.clone()).await["type"], "error");
    assert_eq!(connect().await.ask(command.clone()).await["type"], "error");
    control.send(Control::StartPairing).unwrap();
    timeout(WAIT, status.wait_for(|s| s.pairing))
        .await
        .unwrap()
        .unwrap();
    let mut phone = connect().await;
    assert_eq!(phone.ask(pair.clone()).await["type"], "compare");
    timeout(WAIT, status.wait_for(|s| s.code.as_ref() == Some(&code)))
        .await
        .unwrap()
        .unwrap();
    control.send(Control::Confirm("stale".into())).unwrap();
    phone.send(json!({"type":"confirm"})).await;
    // A stale desktop confirmation must not release a token to the peer.
    assert_eq!(phone.ask(command.clone()).await["type"], "error");
    phone.disconnected().await;
    control.send(Control::StartPairing).unwrap();
    timeout(WAIT, status.wait_for(|s| s.pairing && s.code.is_none()))
        .await
        .unwrap()
        .unwrap();
    let mut phone = connect().await;
    assert_eq!(phone.ask(pair).await["type"], "compare");
    control.send(Control::Confirm(code)).unwrap();
    let paired = phone.ask(json!({"type":"confirm"})).await;
    assert_eq!(paired["type"], "paired");
    assert_eq!(paired["platform"], "windows");
    assert_eq!(paired["activityVersion"], 1);
    assert_eq!(paired["activity"], false);
    assert_eq!(paired["direct"], false);
    assert_eq!(paired["uptime"], false);
    let auth = json!({"type":"auth", "token":paired["token"]});
    assert_eq!(
        connect()
            .await
            .ask(json!({"type":"auth", "token":"invalid"}))
            .await["code"],
        "unauthorized"
    );
    let denied = json!({"type":"command", "id":DENIED, "text":"uptime"});
    assert_eq!(phone.ask(denied.clone()).await["status"], "blocked");
    control.send(Control::SetUptime(true)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    let ready = phone.ask(auth.clone()).await;
    assert_eq!(ready["type"], "ready");
    assert_eq!(ready["uptime"], true);
    for flag in [
        "expanded",
        "apps",
        "dictation",
        "intelligence",
        "profileAccess",
        "systemInfo",
        "media",
    ] {
        assert_eq!(ready[flag], false);
    }
    // Uptime grant alone must not unlock other system readings or media controls.
    let cpu_denied =
        json!({"type":"command","id":Uuid::from_u128(10).to_string(),"text":"Check CPU usage"});
    assert_eq!(phone.ask(cpu_denied).await["status"], "blocked");
    let vol_denied =
        json!({"type":"command","id":Uuid::from_u128(11).to_string(),"text":"Mute speakers"});
    assert_eq!(phone.ask(vol_denied).await["status"], "blocked");
    assert_eq!(phone.ask(denied).await["status"], "unknown");
    let result = phone.ask(command.clone()).await;
    assert_eq!(result["status"], "verified");
    assert_eq!(result["id"], ID);
    assert!(result["message"].as_str().unwrap().starts_with("Uptime: "));
    drop(phone);
    let mut phone = connect().await;
    assert_eq!(phone.ask(auth.clone()).await["type"], "ready");
    assert_eq!(phone.ask(json!({"type":"lookup", "id":ID})).await, result);
    assert_eq!(phone.ask(command.clone()).await, result);
    let entries = trace::list().unwrap();
    assert_eq!(entries.len(), 4);
    let trace = &entries[0];
    assert_eq!(trace.id, ID.to_ascii_lowercase());
    assert_eq!(trace.source, Source::Phone);
    let origin = trace.origin.unwrap();
    assert_eq!(origin.platform, trace::Platform::Ios);
    assert_eq!(origin.activation, trace::Activation::Submit);
    assert_eq!(origin.input, trace::Input::Unknown);
    assert_eq!(
        trace.destination.unwrap().platform,
        trace::Platform::Windows
    );
    assert_eq!(trace.intents, [Intent::Uptime]);
    assert_eq!(trace.route, Route::Native);
    assert_eq!(trace.verification, Verification::Read);
    assert_eq!(trace.report.model_calls, 0);
    assert_eq!(trace.provider_calls, 0);
    assert_eq!(trace.report.attempts[0].strategy, "win32");
    let saved = std::fs::read_to_string(traces.path().join("events.jsonl")).unwrap();
    assert!(!saved.contains("my uptime") && !saved.contains("Uptime: "));
    let unsupported =
        json!({"type":"command","id":Uuid::from_u128(1).to_string(),"text":"Dictate uptime"});
    assert_eq!(phone.ask(unsupported).await["status"], "blocked");
    let automatic = json!({"type":"command","id":Uuid::from_u128(2).to_string(),"text":"uptime","automatic":true});
    assert_eq!(phone.ask(automatic).await["status"], "blocked");
    control.send(Control::SetUptime(false)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    assert_eq!(phone.ask(auth.clone()).await["uptime"], false);
    assert_eq!(phone.ask(command).await["status"], "unknown");
    let revoked = json!({"type":"command","id":Uuid::from_u128(3).to_string(),"text":"uptime"});
    assert_eq!(phone.ask(revoked).await["status"], "blocked");
    assert!(trace::list().unwrap()[..3]
        .iter()
        .all(|t| t.verification == Verification::NotRun
            && t.report.attempts.is_empty()
            && t.report.model_calls == 0));
    // Granting System readings unlocks CPU, memory, storage, network, displays, apps, and uptime at zero model calls.
    control.send(Control::SetSystemInfo(true)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    let ready = phone.ask(auth.clone()).await;
    assert_eq!(ready["systemInfo"], true);
    assert_eq!(ready["media"], false);
    let mem_id = Uuid::from_u128(20).to_string();
    let mem = phone
        .ask(json!({"type":"command","id":mem_id,"text":"How much RAM am I using?"}))
        .await;
    assert_eq!(mem["status"], "verified");
    assert!(mem["message"].as_str().unwrap().starts_with("RAM: "));
    let mem_trace = &trace::list().unwrap()[0];
    assert_eq!(mem_trace.intents, [Intent::Memory]);
    assert_eq!(mem_trace.verification, Verification::Read);
    assert_eq!(mem_trace.report.model_calls, 0);
    assert_eq!(mem_trace.provider_calls, 0);
    assert_eq!(mem_trace.report.attempts[0].strategy, "win32");
    let net_id = Uuid::from_u128(21).to_string();
    let net = phone
        .ask(json!({"type":"command","id":net_id,"text":"Check network status"}))
        .await;
    assert_eq!(net["status"], "verified");
    assert_eq!(trace::list().unwrap()[0].intents, [Intent::Network]);
    let displays_id = Uuid::from_u128(22).to_string();
    let displays = phone
        .ask(json!({"type":"command","id":displays_id,"text":"List displays"}))
        .await;
    assert_eq!(displays["status"], "verified");
    assert_eq!(trace::list().unwrap()[0].intents, [Intent::Displays]);
    // Media still blocked without explicit Media grant.
    let media_still_blocked =
        json!({"type":"command","id":Uuid::from_u128(23).to_string(),"text":"Pause Spotify"});
    assert_eq!(phone.ask(media_still_blocked).await["status"], "blocked");
    control.send(Control::SetMedia(true)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    assert_eq!(phone.ask(auth.clone()).await["media"], true);
    control.send(Control::SetMedia(false)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    assert_eq!(phone.ask(auth.clone()).await["media"], false);
    assert_eq!(
        phone.ask(json!({"type":"forget"})).await["type"],
        "forgotten"
    );
    assert_eq!(connect().await.ask(auth).await["code"], "unauthorized");
    control.send(Control::Disable).unwrap();
    timeout(WAIT, status.wait_for(|s| !s.enabled && s.device.is_none()))
        .await
        .unwrap()
        .unwrap();
    assert!(TcpStream::connect(address).await.is_err());
    drop(control);
    task.await.unwrap();
    TRACE_DIR.with_borrow_mut(|dir| *dir = None);
}

#[tokio::test]
async fn activity_is_scoped_to_the_grant_connection_and_visible_turn() {
    use daemon::feed::{Evidence, Feed, FileActivity, Item};
    let mut pc = server(Store::ephemeral());
    let cert = pc.store.identity(false).await.unwrap().cert;
    let token = "paired-test-phone";
    pc.store
        .pair(&Sha256::digest(token).into(), &Device::default())
        .await
        .unwrap();
    pc.enable(false).await.unwrap();
    assert!(pc.control(Control::SetDirect(true)).await.is_err());
    assert!(pc.control(Control::SetOmpReplies(true)).await.is_err());
    assert!(pc.control(Control::SetFileNames(true)).await.is_err());
    assert!(pc.control(Control::SetAgentAnswers(true)).await.is_err());

    let session = Item {
        id: "compi:session".into(),
        revision: "turn-1".into(),
        title: "Check the layout".into(),
        source: "Compi".into(),
        harness: "OMP".into(),
        model: None,
        project: None,
        state: "finished".into(),
        detail: "Turn ended".into(),
        updated_ms: 42,
        workers: vec![],
        evidence: Some(Evidence {
            steps: vec!["Edited".into()],
            changes: None,
            passed: None,
            failed: None,
            artifact: None,
            files: vec![FileActivity {
                name: "Layout.rs".into(),
                edited: true,
                added: None,
                removed: None,
            }],
            more_files: false,
        }),
        action: Some("follow_up".into()),
        choices: vec![],
    };
    let plan = Item {
        id: "haste:plan".into(),
        source: "Haste".into(),
        harness: "Haste".into(),
        state: "waiting".into(),
        detail: "Private plan".into(),
        evidence: None,
        action: Some("answer".into()),
        choices: vec!["No, cancel".into(), "Yes, run plan".into()],
        ..session.clone()
    };
    let choice = Item {
        id: "omp:standalone".into(),
        source: "OMP".into(),
        harness: "OMP".into(),
        detail: "Which layout?".into(),
        choices: vec!["Inline".into(), "Split".into()],
        ..plan.clone()
    };
    let mut feed = Feed {
        machine: "PC".into(),
        items: vec![session, plan, choice],
        history: vec![],
        sources: vec!["Haste".into(), "Compi".into(), "OMP".into()],
        unavailable: vec![],
    };
    let (source, _) = watch::channel(Some(Ok(feed.clone())));
    let publisher = source.clone();
    pc.subscribe_activity = Box::new(move || publisher.subscribe());
    pc.read_answer = |target| Box::pin(async { (target, Some("Layout restored.".into())) });
    pc.respond = |work, revision, action, text| {
        Box::pin(async move {
            if work == "omp:standalone" {
                assert_eq!(revision, "turn-1");
                assert_eq!(action, "answer");
                assert_eq!(text, "Split");
                return Ok("Preference received".into());
            }
            assert_eq!(work, "compi:session");
            assert_eq!(revision, "turn-2");
            assert_eq!(action, "follow_up");
            assert_eq!(text, "Check again");
            Ok("Private source reply".into())
        })
    };

    let connect = connect_to(&pc, cert);
    let (control, rx) = mpsc::unbounded_channel();
    let (state, _) = watch::channel(Status::default());
    let task = tokio::spawn(pc.serve(rx, state));
    let auth = json!({"type":"auth","token":token});
    let watch = json!({"type":"watch_activity","activityVersion":1});
    let follow = |id: u128, revision: &str| {
        json!({
            "type":"direct_work", "id":Uuid::from_u128(id).to_string(), "work":"compi:session",
            "revision":revision, "action":"follow_up", "text":"Check again"
        })
    };
    let mut phone = connect().await;
    let ready = phone.ask(auth.clone()).await;
    assert_eq!(ready["platform"], "windows");
    assert_eq!(ready["activity"], false);
    assert!(phone.ask(watch.clone()).await.get("feed").is_none());
    assert_eq!(source.receiver_count(), 0);

    control.send(Control::SetActivity(true)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    assert_eq!(phone.ask(auth.clone()).await["activity"], true);
    let bad_version = json!({"type":"watch_activity","activityVersion":2});
    assert!(phone.ask(bad_version).await.get("feed").is_none());
    let view = phone.ask(watch.clone()).await;
    assert_eq!(view["feed"]["items"][0]["revision"], "turn-1");
    assert!(view["feed"]["items"][0]["action"].is_null());
    assert!(!view.to_string().contains("Layout.rs"));
    assert_eq!(phone.ask(follow(1, "turn-1")).await["status"], "blocked");

    let read = json!({"type":"read_answer", "activityVersion":1, "work":"compi:session",
        "revision":"turn-1", "id":ID});
    assert!(phone.ask(read.clone()).await["text"].is_null());
    control.send(Control::SetAgentAnswers(true)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    let ready = phone.ask(auth.clone()).await;
    assert_eq!(ready["agentAnswers"], true);
    assert_eq!(ready["direct"], false);
    assert!(phone.ask(read.clone()).await["text"].is_null());
    assert!(!phone
        .ask(watch.clone())
        .await
        .to_string()
        .contains("Layout restored."));
    assert_eq!(phone.ask(read).await["text"], "Layout restored.");

    control.send(Control::SetFileNames(true)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    assert_eq!(phone.ask(auth.clone()).await["direct"], false);
    let files = phone.ask(watch.clone()).await;
    assert_eq!(
        files["feed"]["items"][0]["evidence"]["files"][0]["name"],
        "Layout.rs"
    );

    control.send(Control::SetDirect(true)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    let ready = phone.ask(auth.clone()).await;
    assert_eq!(ready["direct"], true);
    assert_eq!(ready["reviewPlans"], false);
    assert_eq!(phone.ask(follow(2, "turn-1")).await["status"], "blocked");
    let view = phone.ask(watch.clone()).await;
    assert_eq!(view["feed"]["items"][0]["action"], "follow_up");
    assert!(!view.to_string().contains("Private plan"));
    assert!(view["feed"]["items"][1]["action"].is_null());
    assert!(!view.to_string().contains("Which layout?"));
    let answer = |id: u128| {
        json!({
            "type":"direct_work", "id":Uuid::from_u128(id).to_string(), "work":"omp:standalone",
            "revision":"turn-1", "action":"answer", "text":"Split"
        })
    };
    assert_eq!(phone.ask(answer(7)).await["status"], "blocked");
    assert_eq!(phone.ask(follow(1, "turn-1")).await["status"], "unknown");
    feed.items[0].revision = "turn-2".into();
    source.send_replace(Some(Ok(feed)));
    assert_eq!(phone.read().await["feed"]["items"][0]["revision"], "turn-2");
    assert_eq!(phone.ask(follow(3, "turn-1")).await["status"], "blocked");
    let mut automatic = follow(4, "turn-2");
    automatic["automatic"] = true.into();
    assert_eq!(phone.ask(automatic).await["status"], "blocked");
    let send = follow(5, "turn-2");
    assert_eq!(phone.ask(send.clone()).await["status"], "pending");

    let mut replacement = connect().await;
    assert_eq!(replacement.ask(auth.clone()).await["type"], "ready");
    phone.disconnected().await;
    assert_eq!(source.receiver_count(), 0);
    let receipt = replacement
        .ask(json!({"type":"lookup","id":send["id"]}))
        .await;
    assert_eq!(receipt["status"], "verified");
    assert!(!receipt.to_string().contains("Private source reply"));
    assert_eq!(replacement.ask(send).await, receipt);
    assert_eq!(
        replacement.ask(follow(6, "turn-2")).await["status"],
        "blocked"
    );
    control.send(Control::SetOmpReplies(true)).unwrap();
    replacement.disconnected().await;
    let mut phone = connect().await;
    phone.ask(auth.clone()).await;
    let view = phone.ask(watch.clone()).await;
    assert_eq!(view["feed"]["items"][2]["detail"], "Which layout?");
    assert_eq!(view["feed"]["items"][2]["action"], "answer");
    assert_eq!(phone.ask(answer(8)).await["status"], "pending");
    assert_eq!(
        phone
            .ask(json!({"type":"lookup","id":answer(8)["id"]}))
            .await["status"],
        "verified"
    );
    control.send(Control::SetDirect(false)).unwrap();
    phone.disconnected().await;
    control.send(Control::SetDirect(true)).unwrap();
    let mut phone = connect().await;
    assert_eq!(phone.ask(auth.clone()).await["direct"], true);
    assert!(!phone
        .ask(watch.clone())
        .await
        .to_string()
        .contains("Which layout?"));
    assert_eq!(phone.ask(answer(9)).await["status"], "blocked");
    control.send(Control::SetActivity(false)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    let ready = phone.ask(auth.clone()).await;
    assert_eq!(ready["activity"], false);
    assert_eq!(ready["direct"], false);
    assert_eq!(ready["agentAnswers"], false);
    control.send(Control::SetActivity(true)).unwrap();
    phone.disconnected().await;
    let mut phone = connect().await;
    assert_eq!(phone.ask(auth).await["direct"], false);
    assert!(!phone.ask(watch).await.to_string().contains("Layout.rs"));
    drop(control);
    task.await.unwrap();
}

#[tokio::test]
async fn restore_requires_credentials_and_never_replays_an_interrupted_id() {
    let mut pc = server(Store::ephemeral());
    assert!(pc.enable(true).await.is_err());
    pc.enable(false).await.unwrap();
    let identity = pc.store.identity(true).await.unwrap();
    assert!(
        serde_json::to_string(&identity)
            .unwrap()
            .encode_utf16()
            .count()
            * 2
            <= 2560
    );
    let mut phone = Device {
        name: "Test".into(),
        model: "iPhone".into(),
        ..Default::default()
    };
    pc.store.remember(&phone).unwrap();
    pc.disable().unwrap();
    assert!(pc.enable(false).await.is_err());
    assert!(pc.endpoint.is_none());
    phone.uptime = true;
    phone.activity = true;
    phone.file_names = true;
    phone.agent_answers = true;
    phone.direct = true;
    phone.omp_replies = true;
    pc.store.pair(&[42; 32], &phone).await.unwrap();
    pc.enable(false).await.unwrap();
    assert!(pc.store.reserve(Uuid::parse_str(ID).unwrap()).unwrap());
    let mut restarted = server(pc.store);
    restarted.enable(true).await.unwrap();
    assert_eq!(restarted.trust, Some([42; 32]));
    assert_eq!(restarted.status.device.as_ref(), Some(&phone));
    let duplicate = Input::Command {
        text: "uptime".into(),
        automatic: false,
    };
    let reply = restarted
        .answer(&ID.to_ascii_lowercase(), Some(duplicate))
        .unwrap();
    assert_eq!(reply["status"], "unknown");
    restarted.control(Control::Revoke).await.unwrap();
    assert!(restarted.trust.is_none());
    assert!(restarted.store.trust(true).await.is_err());
    assert!(restarted.store.load().unwrap().device.is_none());
    restarted
        .store
        .pair(&[23; 32], &Device::default())
        .await
        .unwrap();
    assert!(!restarted.store.load().unwrap().device.unwrap().uptime);
    assert!(!restarted
        .store
        .reserve(Uuid::parse_str(ID).unwrap())
        .unwrap());
}

#[test]
fn windows_remote_only_accepts_whole_local_requests() {
    for (text, expected) in [
        ("uptime", WindowsCommand::Report(Report::Uptime)),
        (
            "Haste, check uptime!",
            WindowsCommand::Report(Report::Uptime),
        ),
        (
            "How long has this PC been running?",
            WindowsCommand::Report(Report::Uptime),
        ),
        (
            "What's the uptime on my machine?",
            WindowsCommand::Report(Report::Uptime),
        ),
        ("Check CPU usage", WindowsCommand::Report(Report::Cpu)),
        (
            "How much RAM am I using?",
            WindowsCommand::Report(Report::Memory),
        ),
        (
            "How much storage is left?",
            WindowsCommand::Report(Report::Storage),
        ),
        (
            "Check network status",
            WindowsCommand::Report(Report::Network),
        ),
        ("List displays", WindowsCommand::Report(Report::Displays)),
        (
            "What apps are running?",
            WindowsCommand::Report(Report::Apps),
        ),
        ("What's playing?", WindowsCommand::Report(Report::Playing)),
        (
            "Set volume to 35 percent",
            WindowsCommand::Playback(Media::Volume(35), None),
        ),
        ("Mute speakers", WindowsCommand::Playback(Media::Mute, None)),
        (
            "Pause Spotify",
            WindowsCommand::Playback(Media::Pause, Some("spotify".into())),
        ),
    ] {
        assert_eq!(parse_request(text), Some(expected), "{text}");
    }
    for text in [
        "Dictate uptime",
        "Dictate mute speakers",
        "uptime and open Notepad",
        "check uptime on my Mac",
        "my Mac’s uptime",
        "uptime on a server",
        "What is RAM?",
        "",
    ] {
        assert_eq!(parse_request(text), None, "{text}");
    }
}
