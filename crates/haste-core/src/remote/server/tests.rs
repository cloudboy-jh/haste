use super::*;
use crate::session::SessionCommand;
use std::net::SocketAddr;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::{client::TlsStream, rustls, TlsConnector};

const ID: &str = "F1EBAA79-767B-4526-97AA-C6258B5C6931";
const NONCE: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const WAIT: Duration = Duration::from_secs(3);

struct Mac {
    address: SocketAddr,
    connector: TlsConnector,
    controls: mpsc::UnboundedSender<Control>,
    status: watch::Receiver<Status>,
    code: String,
    commands: mpsc::UnboundedReceiver<SessionCommand>,
}

struct Phone(BufReader<TlsStream<TcpStream>>);

impl Mac {
    async fn launch() -> Self {
        Self::launch_with(|_| {}).await
    }

    async fn launch_with(configure: impl FnOnce(&mut Server)) -> Self {
        let (desktop, commands) = Desktop::test();
        let mut server = Server::new(Store::ephemeral(), desktop).unwrap();
        // Never read the test machine's activity, settings or vocabulary.
        server.read_profile = || {
            profile::capture(
                || {
                    Ok(crate::storage::Settings {
                        vocabulary: vec!["local term".into()],
                        ..Default::default()
                    })
                },
                |_| Ok(Default::default()),
            )
        };
        server.publish = |identity| {
            let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            socket.set_nonblocking(true).unwrap();
            Endpoint::new(identity, socket.into())
        };
        configure(&mut server);
        let cert = server.store.identity(false).await.unwrap().cert;
        let mut hash = Sha256::new();
        hash.update(&cert);
        hash.update(NONCE.as_bytes());
        let digest = hash.finalize();
        let code = digest[..6]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| format!("{:04x}", u16::from_be_bytes(b)))
            .collect::<Vec<_>>()
            .join("-");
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
        server.enable(false).await.unwrap();
        let address = server.endpoint.as_ref().unwrap().local_addr().unwrap();
        let (controls, rx) = mpsc::unbounded_channel();
        let (state, status) = watch::channel(Status::default());
        tokio::spawn(server.serve(rx, state));
        Self {
            commands,
            address,
            connector,
            controls,
            status,
            code,
        }
    }

    async fn wait(&mut self, condition: impl Fn(&Status) -> bool) {
        timeout(WAIT, self.status.wait_for(condition))
            .await
            .unwrap()
            .unwrap();
    }

    async fn phone(&self) -> Phone {
        let tcp = TcpStream::connect(self.address).await.unwrap();
        let stream = timeout(
            WAIT,
            self.connector.connect("localhost".try_into().unwrap(), tcp),
        )
        .await
        .unwrap()
        .unwrap();
        Phone(BufReader::new(stream))
    }

    async fn reconnect(&self, auth: &Value) -> (Phone, Value) {
        let mut phone = self.phone().await;
        phone.send(auth.clone()).await;
        let ready = phone.receive().await;
        assert_eq!(ready["type"], "ready");
        (phone, ready)
    }

    async fn compare(&mut self) -> Phone {
        self.controls.send(Control::StartPairing).unwrap();
        self.wait(|s| s.pairing && s.code.is_none()).await;
        let mut phone = self.phone().await;
        phone.send(pair()).await;
        assert_eq!(phone.receive().await["type"], "compare");
        self.wait(|s| s.code.is_some()).await;
        assert_eq!(self.status.borrow().code.as_ref(), Some(&self.code));
        phone
    }
}

fn pair() -> Value {
    json!({"type":"pair", "name":"Test Phone", "model":"iPhone", "nonce":NONCE})
}

impl Phone {
    async fn ask(&mut self, text: &str) -> Value {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = Uuid::from_u128(NEXT.fetch_add(1, Ordering::Relaxed) as u128).to_string();
        self.send(json!({"type":"command","id":id,"text":text}))
            .await;
        assert_eq!(self.receive().await["status"], "pending");
        self.result(&id).await
    }

    async fn result(&mut self, id: &str) -> Value {
        timeout(WAIT, async {
            loop {
                self.send(json!({"type":"lookup","id":id})).await;
                let reply = self.receive().await;
                assert_eq!(reply["id"], id);
                if reply["status"] != "pending" {
                    return reply;
                }
            }
        })
        .await
        .unwrap()
    }

    async fn send(&mut self, mut value: Value) {
        if value.get("version").is_none() {
            value["version"] = 1.into();
        }
        let stream = self.0.get_mut();
        stream
            .write_all(format!("{value}\n").as_bytes())
            .await
            .unwrap();
        stream.flush().await.unwrap();
    }

    async fn receive(&mut self) -> Value {
        let mut line = String::new();
        timeout(WAIT, self.0.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["version"], 1);
        value
    }

    async fn ended(&mut self) {
        let mut line = String::new();
        let read = timeout(WAIT, self.0.read_line(&mut line)).await.unwrap();
        assert!(matches!(read, Ok(0) | Err(_)));
    }
}

#[tokio::test]
#[ignore = "read-only: requires an unlocked Mac with a battery and display"]
async fn paired_phone_reads_machine_status_without_desktop_intelligence() {
    let mut mac = Mac::launch().await;
    let mut phone = mac.compare().await;
    phone.send(json!({"type":"confirm"})).await;
    mac.controls
        .send(Control::Confirm(mac.code.clone()))
        .unwrap();
    let paired = phone.receive().await;
    let auth = json!({"type":"auth","token":paired["token"]});
    mac.controls.send(Control::SetAccess(true)).unwrap();
    phone.ended().await;
    let (mut phone, ready) = mac.reconnect(&auth).await;
    assert_eq!(ready["intelligence"], false);
    assert_eq!(ready["expanded"], true);
    for (text, expected) in [
        ("What's my uptime on this machine", "Uptime:"),
        ("Check CPU usage and memory usage", "CPU usage:"),
        ("How much disk space is free?", "Startup disk:"),
        ("How much battery do I have left?", "Battery:"),
        ("Am I connected?", "Network:"),
        ("How many displays?", "display"),
        ("What's running on my Mac", "Running:"),
    ] {
        let mut result = phone.ask(text).await;
        let id = result["id"].clone();
        timeout(WAIT, async {
            while result["status"] == "pending" {
                assert_ne!(result["kind"], "approval");
                tokio::time::sleep(Duration::from_millis(15)).await;
                phone.send(json!({"type":"lookup","id":id})).await;
                result = phone.receive().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            result["status"], "verified",
            "{text}: {}",
            result["message"]
        );
        let message = result["message"].as_str().unwrap();
        assert!(message.contains(expected), "{text}");
        if expected == "CPU usage:" {
            assert!(message.contains("\nRAM:"));
        }
        assert!(mac.commands.try_recv().is_err());
        eprintln!(
            "Phone: {}",
            if expected == "Running:" {
                "app list received"
            } else {
                message
            }
        );
    }
}

#[tokio::test]
async fn phone_review_grants_only_required_access_and_revokes_with_direct_work() {
    let mut mac = Mac::launch().await;
    let mut phone = mac.compare().await;
    phone.send(json!({"type":"confirm"})).await;
    mac.controls
        .send(Control::Confirm(mac.code.clone()))
        .unwrap();
    let paired = phone.receive().await;
    let auth = json!({"type":"auth", "token":paired["token"]});
    assert_eq!(paired["reviewPlans"], false);
    mac.controls
        .send(Control::EnableReviewPlansWithPrerequisites)
        .unwrap();
    phone.ended().await;
    let (mut phone, ready) = mac.reconnect(&auth).await;
    for grant in ["activity", "direct", "reviewPlans"] {
        assert_eq!(ready[grant], true);
    }
    for denied in [
        "expanded",
        "apps",
        "intelligence",
        "dictation",
        "profileAccess",
    ] {
        assert_eq!(ready[denied], false);
    }
    mac.controls.send(Control::SetDirect(false)).unwrap();
    phone.ended().await;
    let (_, revoked) = mac.reconnect(&auth).await;
    assert_eq!(revoked["activity"], true);
    assert_eq!(revoked["reviewPlans"], false);
}

#[tokio::test]
async fn tls_disconnect_keeps_execution_and_revoke_ends_access() {
    let mut mac = Mac::launch().await;
    let mut phone = mac.compare().await;
    phone.send(json!({"type":"confirm"})).await;
    mac.controls
        .send(Control::Confirm(mac.code.clone()))
        .unwrap();
    let paired = phone.receive().await;
    assert_eq!(paired["type"], "paired");
    let auth = json!({"type":"auth", "token":paired["token"]});
    mac.controls.send(Control::SetIntelligence(true)).unwrap();
    phone.ended().await;
    let mut phone = mac.phone().await;
    phone.send(auth.clone()).await;
    let ready = phone.receive().await;
    assert_eq!(ready["intelligence"], true);
    assert_eq!(ready["expanded"], false);
    assert_eq!(ready["apps"], false);
    assert_eq!(ready["dictation"], false);
    assert_eq!(phone.ask("Open Spotify").await["status"], "blocked");
    // Even a client that sends the wrong frame cannot turn dictated words
    // into an approved desktop task through Desktop intelligence.
    for text in ["Dictate: quit Safari", "Dictate send that", "Dictate."] {
        assert_eq!(phone.ask(text).await["status"], "blocked");
    }
    for (n, (text, expected)) in [
        ("Dictation test", "text box"),
        ("This is my draft.", "text box"),
        ("What's running?", "Remote controls"),
        ("What's my uptime on this machine", "Remote controls"),
        ("Pause Spotify", "Remote controls"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = Uuid::from_u128(1000 + n as u128).to_string();
        phone
            .send(json!({"type":"command","id":id,"text":text,"automatic":true}))
            .await;
        assert_eq!(phone.receive().await["status"], "pending");
        let reply = phone.result(&id).await;
        assert_eq!(reply["status"], "blocked", "{text}");
        let message = reply["message"].as_str().unwrap();
        assert!(message.contains(expected), "{message}");
        assert!(mac.commands.try_recv().is_err());
    }
    let missing = phone.ask("What is a mutex?").await;
    assert_eq!(missing["status"], "blocked");
    assert!(missing["message"].as_str().unwrap().contains("Sign in"));
    assert_eq!(
        phone.ask("How many displays are connected?").await["status"],
        "blocked"
    );
    assert!(mac.commands.try_recv().is_err());
    phone
        .send(json!({"type":"command", "id":ID, "text":"Hello, close Safari"}))
        .await;
    assert_eq!(phone.receive().await["status"], "pending");
    let Some(SessionCommand::Remote(task)) = timeout(WAIT, mac.commands.recv()).await.unwrap()
    else {
        panic!("missing Mac task");
    };
    assert_eq!(task.text, "close Safari");
    task.approval.send_replace(true);
    drop(phone);
    mac.wait(|s| s.device.as_ref().is_some_and(|d| !d.connected))
        .await;

    let mut phone = mac.phone().await;
    phone.send(auth.clone()).await;
    assert_eq!(phone.receive().await["type"], "ready");
    phone
        .send(json!({"type":"command", "id":ID.to_ascii_lowercase(), "text":"one"}))
        .await;
    let pending = phone.receive().await;
    assert_eq!(pending["status"], "pending");
    assert_eq!(pending["kind"], "approval");
    assert!(pending["message"].as_str().unwrap().contains("Approve"));
    assert!(!task.cancel.is_cancelled());
    let busy = Uuid::from_u128(9002).to_string();
    phone
        .send(json!({"type":"speakers","id":busy,"volume":25}))
        .await;
    assert_eq!(phone.receive().await["status"], "blocked");
    task.result
        .send(Ok("Completed on your Mac.".into()))
        .unwrap();
    let result = phone.result(ID).await;
    assert_eq!(result["id"], ID);
    assert_eq!(result["status"], "verified");
    phone
        .send(json!({"type":"command", "id":ID, "text":"one"}))
        .await;
    assert_eq!(phone.receive().await, result);

    // Lose the final reply to a later command. Completing another request
    // evicts its rich result, but reconnect can still recover the status.
    let lost = Uuid::from_u128(9003).to_string();
    phone
        .send(json!({"type":"command","id":lost,"text":"Hello"}))
        .await;
    assert_eq!(phone.receive().await["status"], "pending");
    assert_eq!(phone.result(&lost).await["status"], "verified");
    assert_eq!(phone.ask("Who are you?").await["status"], "verified");
    drop(phone);
    mac.wait(|s| s.device.as_ref().is_some_and(|d| !d.connected))
        .await;
    let mut phone = mac.phone().await;
    phone.send(auth.clone()).await;
    assert_eq!(phone.receive().await["type"], "ready");
    phone.send(json!({"type":"lookup","id":lost})).await;
    let receipt = phone.receive().await;
    assert_eq!(receipt["status"], "verified");
    assert!(receipt.get("kind").is_none());
    assert_ne!(receipt["message"], "Hey. What can I help with?");
    phone
        .send(json!({"type":"command","id":busy,"text":"Hello"}))
        .await;
    assert_eq!(phone.receive().await["status"], "blocked");
    phone
        .send(json!({"type":"command","id":ID,"text":"Hello"}))
        .await;
    let older = phone.receive().await;
    assert_eq!(older["status"], "verified");
    assert_ne!(older["message"], result["message"]);
    assert!(mac.commands.try_recv().is_err());

    phone
        .send(json!({"type":"command","id":Uuid::nil().to_string(),"text":"Quit Calendar"}))
        .await;
    assert_eq!(phone.receive().await["status"], "pending");
    let Some(SessionCommand::Remote(next)) = timeout(WAIT, mac.commands.recv()).await.unwrap()
    else {
        panic!("missing second Mac task");
    };
    mac.controls.send(Control::Revoke).unwrap();
    timeout(WAIT, next.cancel.cancelled()).await.unwrap();
    mac.wait(|s| s.device.is_none()).await;
    phone.ended().await;
    let mut other = mac.phone().await;
    other.send(auth).await;
    assert_eq!(other.receive().await["code"], "unauthorized");
    mac.controls.send(Control::Disable).unwrap();
    mac.wait(|s| !s.enabled).await;
    assert!(TcpStream::connect(mac.address).await.is_err());
}

#[tokio::test]
async fn tls_pairing_needs_current_mac_approval_and_phone_can_forget() {
    let mut mac = Mac::launch().await;
    let mut phone = mac.phone().await;
    phone.send(pair()).await;
    assert_eq!(phone.receive().await["type"], "error");
    let mut phone = mac.compare().await;
    mac.controls
        .send(Control::Confirm("stale code".into()))
        .unwrap();
    phone.send(json!({"type":"confirm"})).await;
    phone
        .send(json!({"type":"command", "id":ID, "text":"no"}))
        .await;
    assert_eq!(phone.receive().await["type"], "error");
    mac.wait(|s| !s.pairing && s.code.is_none()).await;
    assert!(mac.status.borrow().device.is_none());

    let mut phone = mac.compare().await;
    mac.controls
        .send(Control::Confirm(mac.code.clone()))
        .unwrap();
    phone.send(json!({"type":"confirm"})).await;
    let paired = phone.receive().await;
    assert_eq!(paired["type"], "paired");
    assert_eq!(paired["expanded"], false);
    assert_eq!(paired["intelligence"], false);
    assert_eq!(paired["braveTabs"], "checking");
    phone.send(json!({"type":"prepare","id":ID})).await;
    let denied = phone.receive().await;
    assert_eq!(denied["type"], "prepared");
    assert!(denied["message"].as_str().unwrap().contains("Dictation"));
    for (text, reply) in [
        ("Hello", "Hey. What can I help with?"),
        ("Can you hear me?", "Loud and clear."),
        ("Who are you?", "I'm Haste, your voice companion."),
    ] {
        let result = phone.ask(text).await;
        assert_eq!(result["kind"], "reply");
        assert_eq!(result["message"], reply);
    }
    let discover = phone.ask("What can you do?").await;
    assert_eq!(discover["kind"], "discover");
    let examples = discover["examples"].as_array().unwrap();
    assert!(examples.contains(&json!("Can you hear me?")));
    assert!(!examples.contains(&json!("Open Safari")));
    assert!(!examples.contains(&json!("Open one new tab in Brave")));
    assert!(!examples.contains(&json!("How many displays?")));
    assert!(!examples.contains(&json!("What’s playing?")));
    assert_eq!(discover["groups"][0], "Voice");
    for text in [
        "Open Safari",
        "How many displays?",
        "What is a mutex?",
        "What are you doing?",
        "What's playing?",
        "Volume down",
        "Volume up",
        "Ask Grok about Rust",
        "Send that",
        "Clear the message",
        "Read me the response from ChatGPT",
    ] {
        assert_eq!(phone.ask(text).await["status"], "blocked", "{text}");
    }
    assert!(mac.commands.try_recv().is_err());
    phone
        .send(json!({"type":"snapshot","icons":[],"players":{"Spotify":""}}))
        .await;
    let denied = phone.receive().await;
    assert!(denied.get("snapshot").is_none());
    assert!(denied["message"]
        .as_str()
        .unwrap()
        .contains("Remote controls"));

    let speaker_id = Uuid::from_u128(9001).to_string();
    phone
        .send(json!({"type":"speakers","id":speaker_id,"volume":37}))
        .await;
    assert_eq!(phone.receive().await["status"], "pending");
    phone.send(json!({"type":"lookup","id":speaker_id})).await;
    assert_eq!(phone.receive().await["status"], "blocked");
    assert!(mac.commands.try_recv().is_err());

    mac.controls.send(Control::SetAccess(true)).unwrap();
    phone.ended().await;
    let mut phone = mac.phone().await;
    let auth = json!({"type":"auth","token":paired["token"]});
    phone.send(auth.clone()).await;
    assert_eq!(phone.receive().await["expanded"], true);
    let discover = phone.ask("What can I say?").await;
    assert!(discover["examples"]
        .as_array()
        .unwrap()
        .contains(&json!("What’s playing?")));
    assert!(discover["examples"]
        .as_array()
        .unwrap()
        .contains(&json!("How many displays?")));
    assert_eq!(phone.ask("What is a mutex?").await["status"], "blocked");
    assert_eq!(phone.ask("Open Safari").await["status"], "blocked");
    assert!(mac.commands.try_recv().is_err());
    mac.controls.send(Control::SetAccess(false)).unwrap();
    phone.ended().await;
    let mut phone = mac.phone().await;
    phone.send(auth.clone()).await;
    assert_eq!(phone.receive().await["expanded"], false);
    mac.controls.send(Control::SetDictation(true)).unwrap();
    phone.ended().await;
    mac.controls.send(Control::SetApps(true)).unwrap();
    mac.wait(|s| s.device.as_ref().is_some_and(|d| d.apps && d.dictation))
        .await;
    let mut phone = mac.phone().await;
    phone.send(auth).await;
    let ready = phone.receive().await;
    assert_eq!(ready["apps"], true);
    assert_eq!(ready["dictation"], true);
    assert_eq!(ready["braveTabs"], "checking");
    phone.send(json!({"type":"watchtabs"})).await;
    let tabs = phone.receive().await;
    assert_eq!(tabs["type"], "braveTabs");
    assert_eq!(tabs["braveTabs"], "disabled");
    // App control must never route a chat read as launch/open.
    let denied = phone.ask("Show the response").await;
    assert_eq!(denied["status"], "blocked");
    assert!(denied["message"]
        .as_str()
        .unwrap()
        .contains("Desktop intelligence"));
    // Even an authorized client cannot dictate without a target on this connection.
    phone
        .send(json!({"type":"dictate","id":ID,"text":"Open Spotify"}))
        .await;
    assert_eq!(phone.receive().await["status"], "pending");
    phone.send(json!({"type":"lookup","id":ID})).await;
    assert_eq!(phone.receive().await["status"], "blocked");
    assert!(mac.commands.try_recv().is_err());
    phone.send(json!({"type":"forget"})).await;
    assert_eq!(phone.receive().await["type"], "forgotten");
    mac.wait(|s| s.device.is_none()).await;
    let mut other = mac.phone().await;
    other
        .send(json!({"type":"auth", "token":paired["token"]}))
        .await;
    assert_eq!(other.receive().await["code"], "unauthorized");
}

#[tokio::test]
async fn profile_requires_its_own_grant_and_never_dispatches_or_reserves_a_command() {
    let mut mac = Mac::launch().await;
    let mut phone = mac.compare().await;
    mac.controls
        .send(Control::Confirm(mac.code.clone()))
        .unwrap();
    phone.send(json!({"type":"confirm"})).await;
    let paired = phone.receive().await;
    assert_eq!(paired["profileAccess"], false);
    let auth = json!({"type":"auth","token":paired["token"]});
    let request = json!({"type":"profile","id":ID});

    for permission in [
        Control::SetAccess(true),
        Control::SetProfile(true),
        Control::SetProfile(false),
    ] {
        let allowed = permission == Control::SetProfile(true);
        mac.controls.send(permission).unwrap();
        phone.ended().await;
        phone = mac.phone().await;
        phone.send(auth.clone()).await;
        let ready = phone.receive().await;
        assert_eq!(ready["type"], "ready");
        assert_eq!(ready["expanded"], true);
        assert_eq!(ready["profileAccess"], allowed);
        phone.send(request.clone()).await;
        let reply = phone.receive().await;
        assert_eq!(reply["type"], "profile");
        assert_eq!(reply["id"], ID);
        if allowed {
            assert_eq!(reply["profile"]["vocabulary"], json!(["local term"]));
            assert!(reply.get("message").is_none());
        } else {
            assert!(reply.get("profile").is_none());
            assert!(reply["message"]
                .as_str()
                .unwrap()
                .contains("Enable Profile"));
        }
    }
    assert!(mac.commands.try_recv().is_err());
    phone
        .send(json!({"type":"command","id":ID,"text":"Hello"}))
        .await;
    assert_eq!(phone.receive().await["status"], "pending");
}

#[tokio::test]
async fn tls_rejects_bad_frames_and_commands_before_authentication() {
    let mac = Mac::launch().await;
    for message in [
        json!({"type":"auth", "version":2, "token":"wrong"}),
        json!({"type":"snapshot"}),
        json!({"type":"profile","id":ID}),
        json!({"type":"watchtabs"}),
        json!({"type":"watch_activity","activityVersion":1}),
        json!({"type":"unwatch_activity","activityVersion":1}),
        json!({"type":"direct_work","id":ID,"work":"a","revision":"1","action":"answer","text":"A"}),
        json!({"type":"prepare","id":ID}),
        json!({"type":"discard","id":ID}),
        json!({"type":"dictate","id":ID,"text":"Hello"}),
        json!({"type":"command", "id":ID, "text":"no"}),
    ] {
        let mut phone = mac.phone().await;
        phone.send(message).await;
        assert_eq!(phone.receive().await["type"], "error");
        phone.ended().await;
    }
    let mut phone = mac.phone().await;
    phone
        .send(json!({"type":"auth", "token":"x".repeat(8192)}))
        .await;
    phone.ended().await;
}

pub(super) mod activity;

#[tokio::test]
async fn chat_reads_use_desktop_intelligence_without_background_tabs() {
    let (desktop, mut commands) = Desktop::test();
    let mut conversation = Conversation::default();
    let response = desktop.respond(
        &mut conversation,
        "Show the response from ChatGPT".into(),
        false,
        Access {
            intelligence: true,
            brave_tabs: Some(false),
            ..Access::default()
        },
        watch::channel(false).0,
    );
    let complete = async {
        let Some(SessionCommand::Remote(task)) = timeout(WAIT, commands.recv()).await.unwrap()
        else {
            panic!("missing chat read")
        };
        task.result.send(Ok("Here is the reply.".into())).unwrap();
    };
    let (outcome, ()) = tokio::join!(response, complete);
    assert_eq!(
        outcome,
        Outcome::Chat {
            text: "Here is the reply.".into(),
            aloud: false,
        }
    );
}

#[tokio::test]
async fn discover_requires_live_tabs_even_when_browser_access_is_enabled() {
    let mut mac = Server::new(Store::ephemeral(), Desktop::test().0).unwrap();
    mac.status.device = Some(Device::default());
    {
        let mut settings = mac.desktop.settings.write().unwrap();
        settings.browser_access = true;
        settings.browser = "brave".into();
    }
    let (tx, rx) = watch::channel(BraveTabs::NotPaired);
    mac.tabs = Some(rx);
    let mut conversation = Conversation::default();
    for status in [BraveTabs::NotPaired, BraveTabs::Ready, BraveTabs::Offline] {
        tx.send_replace(status);
        let response = mac
            .desktop
            .respond(
                &mut conversation,
                "What can you do?".into(),
                true,
                mac.access(),
                watch::channel(false).0,
            )
            .await;
        let Outcome::Discover(examples) = response else {
            panic!("expected Discover")
        };
        assert_eq!(
            examples
                .iter()
                .any(|e| e.phrase == "Open one new tab in Brave"),
            status == BraveTabs::Ready,
        );
    }
    mac.drop_peer_state();
    assert_eq!(mac.access().brave_tabs, None);
}

#[tokio::test]
async fn only_a_confirmed_non_editor_releases_phone_speech_as_a_command() {
    let mut mac = Server::new(Store::ephemeral(), Desktop::test().0).unwrap();
    let id = Uuid::parse_str(ID).unwrap();
    let blocked = mac.finish_preparation(id, Err("Protected field".into()));
    assert!(blocked.get("noField").is_none());
    assert_eq!(blocked["message"], "Protected field");
    let idle = mac.finish_preparation(id, Ok(None));
    assert_eq!(idle["noField"], true);
    assert!(idle["message"]
        .as_str()
        .is_some_and(|message| !message.is_empty()));
    assert!(mac.prepared.is_none());
}

#[tokio::test]
async fn discard_only_releases_the_matching_capture() {
    let mut mac = Server::new(Store::ephemeral(), Desktop::test().0).unwrap();
    mac.status.device = Some(Device {
        dictation: true,
        ..Device::default()
    });
    mac.request(Request::Prepare { id: ID.into() })
        .await
        .unwrap();
    mac.request(Request::Discard {
        id: Uuid::nil().to_string(),
    })
    .await
    .unwrap();
    assert_eq!(
        mac.preparing.as_ref().unwrap().id,
        Uuid::parse_str(ID).unwrap()
    );
    mac.request(Request::Discard {
        id: ID.to_lowercase(),
    })
    .await
    .unwrap();
    assert!(mac.preparing.is_none());
}

#[test]
fn card_lookup_keeps_the_original_plain_result_and_action_state() {
    let mut mac = Server::new(Store::ephemeral(), Desktop::test().0).unwrap();
    mac.latest = Some((
        Uuid::parse_str(ID).unwrap(),
        Outcome::Card(
            "System output muted.".into(),
            super::super::Card::Speakers(crate::actions::Speakers {
                volume: Some(37),
                muted: Some(true),
            }),
        ),
    ));
    let reply = mac.answer(ID, None).unwrap();
    assert_eq!(reply["status"], "verified");
    assert_eq!(reply["message"], "System output muted.");
    assert_eq!(
        reply["card"],
        json!({"type":"speakers","muted":true,"volume":37})
    );
    assert_eq!(
        mac.answer(
            ID,
            Some(Input::Command {
                text: "Unmute speakers".into(),
                automatic: false,
            })
        )
        .unwrap(),
        reply
    );
}

#[tokio::test]
async fn restart_recovers_only_non_dictation_status_until_authority_changes() {
    let mut store = Store::ephemeral();
    store.load().unwrap();
    store.pair(&[42; 32], &Device::default()).await.unwrap();
    let mut mac = Server::new(store, Desktop::test().0).unwrap();
    let command = |text: &str| Input::Command {
        text: text.into(),
        automatic: false,
    };
    let blocked = Uuid::from_u128(1).to_string();
    let dictate = Uuid::from_u128(2).to_string();
    let legacy = Uuid::from_u128(3).to_string();
    for (id, input) in [
        (ID, command("Hello")),
        (
            blocked.as_str(),
            Input::Speakers {
                volume: Some(25),
                muted: None,
            },
        ),
        (dictate.as_str(), Input::Dictate("private text".into())),
        (legacy.as_str(), command("Haste, Dictate: private text")),
    ] {
        assert_eq!(mac.answer(id, Some(input)).unwrap()["status"], "pending");
        let (outcome, conversation) = mac.running.as_mut().unwrap().execution.as_mut().await;
        mac.complete(outcome, conversation);
    }

    let mut mac = Server::new(mac.store, Desktop::test().0).unwrap();
    for (id, status) in [
        (ID, "verified"),
        (blocked.as_str(), "blocked"),
        (dictate.as_str(), "unknown"),
        (legacy.as_str(), "unknown"),
    ] {
        let receipt = mac.answer(id, None).unwrap();
        assert_eq!(receipt["status"], status);
        assert_eq!(mac.answer(id, Some(command("Hello"))).unwrap(), receipt);
    }

    for grant in [true, false] {
        mac.control(Control::SetProfile(grant)).await.unwrap();
        assert_eq!(mac.answer(ID, None).unwrap()["status"], "unknown");
        assert_eq!(
            mac.answer(&blocked, Some(command("Hello"))).unwrap()["status"],
            "unknown"
        );
    }
    let fresh = Uuid::from_u128(4).to_string();
    mac.answer(&fresh, Some(command("Hello"))).unwrap();
    let (outcome, conversation) = mac.running.as_mut().unwrap().execution.as_mut().await;
    mac.complete(outcome, conversation);
    mac.control(Control::Revoke).await.unwrap();
    mac.store.pair(&[43; 32], &Device::default()).await.unwrap();
    let mut paired = Server::new(mac.store, Desktop::test().0).unwrap();
    assert_eq!(paired.answer(&fresh, None).unwrap()["status"], "unknown");
    assert_eq!(
        paired.answer(&fresh, Some(command("Hello"))).unwrap()["status"],
        "unknown"
    );
}

#[test]
fn interrupted_command_is_not_replayed_after_restart() {
    let mut first = Server::new(Store::ephemeral(), Desktop::test().0).unwrap();
    let command = || {
        Some(Input::Command {
            text: "one".into(),
            automatic: false,
        })
    };
    assert_eq!(first.answer(ID, command()).unwrap()["status"], "pending");
    let mut restarted = Server::new(first.store, Desktop::test().0).unwrap();
    assert_eq!(restarted.answer(ID, None).unwrap()["status"], "unknown");
    assert_eq!(
        restarted
            .answer(&ID.to_ascii_lowercase(), command())
            .unwrap()["status"],
        "unknown"
    );
}
