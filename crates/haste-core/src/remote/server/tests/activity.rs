use super::*;
use crate::daemon::feed::{Evidence, Feed, Item, Worker};

type Source = watch::Sender<Option<Result<Feed, String>>>;
const QUESTION: &str = "Restore the previous folder too?";
const CHOICE: &str = "Layout only";
const FOLLOW_UP: &str = "Check the other layout";

pub(in crate::remote::server) fn feed() -> Feed {
    let item = Item {
        id: "question".into(),
        revision: "r1".into(),
        title: "Restore split panes".into(),
        source: "Compi".into(),
        harness: "OMP".into(),
        model: Some("Astra".into()),
        project: Some("Editor".into()),
        state: "waiting".into(),
        detail: QUESTION.into(),
        updated_ms: 42,
        workers: vec![Worker {
            run: Some("test-run".into()),
            name: "Tests".into(),
            harness: Some("OMP".into()),
            model: None,
            state: "working".into(),
        }],
        evidence: Some(Evidence {
            changes: None,
            steps: vec!["Edited".into(), "Tests".into(), "Waiting".into()],
            passed: Some(4),
            failed: Some(1),
            artifact: Some("https://github.com/example/project/pull/42".into()),
            files: vec![crate::daemon::feed::FileActivity {
                name: "Layout.swift".into(),
                edited: true,
                added: Some(5),
                removed: Some(2),
            }],
            more_files: false,
        }),
        action: Some("answer".into()),
        choices: vec![CHOICE.into(), "Both".into()],
    };
    let idle = Item {
        id: "idle".into(),
        state: "idle".into(),
        detail: "Ready".into(),
        evidence: None,
        action: Some("follow_up".into()),
        choices: vec![],
        ..item.clone()
    };
    Feed {
        machine: "Test Mac".into(),
        items: vec![item, idle],
        history: vec![],
        sources: vec!["Compi".into()],
        unavailable: vec![],
    }
}

fn watch_request() -> Value {
    json!({"type":"watch_activity", "activityVersion":1})
}

fn direct(id: u128, action: &str, text: &str) -> Value {
    let work = if action == "answer" {
        "question"
    } else {
        "idle"
    };
    json!({"type":"direct_work", "id":Uuid::from_u128((1 << 96) | id).to_string(), "work":work,
        "revision":"r1", "action":action, "text":text})
}

#[tokio::test]
async fn detached_mac_keeps_omp_replies_but_never_replays_desktop_commands() {
    let mut work = feed();
    work.items[1].source = "OMP".into();
    work.items[1].id = "omp:idle".into();
    let (source, _) = watch::channel(Some(Ok(work)));
    let mut mac = Mac::launch_with(|server| {
        server.desktop = Desktop::new(Default::default());
        server.subscribe_activity = Box::new(move || source.subscribe());
        server.respond = |id, revision, action, text| {
            Box::pin(async move {
                assert_eq!(id, "omp:idle");
                assert_eq!(revision, "r1");
                assert_eq!(action, "follow_up");
                assert_eq!(text, FOLLOW_UP);
                Ok("accepted".into())
            })
        };
    })
    .await;
    let mut phone = mac.compare().await;
    mac.controls
        .send(Control::Confirm(mac.code.clone()))
        .unwrap();
    phone.send(json!({"type":"confirm"})).await;
    let auth = json!({"type":"auth","token":phone.receive().await["token"]});
    mac.controls.send(Control::SetActivity(true)).unwrap();
    mac.controls.send(Control::SetDirect(true)).unwrap();
    phone.ended().await;
    mac.wait(|s| s.device.as_ref().is_some_and(|d| d.direct))
        .await;
    let (mut phone, _) = mac.reconnect(&auth).await;
    let blocked = phone.ask("Open Calendar").await;
    assert_eq!(blocked["status"], "blocked");
    assert!(blocked["message"].as_str().unwrap().contains("Open Haste"));
    phone.send(watch_request()).await;
    assert_eq!(
        phone.receive().await["feed"]["items"][1]["action"],
        "follow_up"
    );
    let mut follow = direct(706, "follow_up", FOLLOW_UP);
    follow["work"] = json!("omp:idle");
    phone.send(follow.clone()).await;
    assert_eq!(phone.receive().await["status"], "pending");
    drop(phone);
    let (mut phone, _) = mac.reconnect(&auth).await;
    phone.send(follow).await;
    assert_eq!(phone.receive().await["status"], "verified");
    assert!(mac.commands.try_recv().is_err());
}

async fn pair_mac() -> (Mac, Phone, Value, Source) {
    let (source, _) = watch::channel(Some(Ok(feed())));
    let mut mac = Mac::launch_with(|server| {
        let source = source.clone();
        server.subscribe_activity = Box::new(move || source.subscribe());
        server.respond = |work, revision, action, text| {
            Box::pin(async move {
                assert_eq!(revision, "r1");
                match (work.as_str(), action.as_str(), text.as_str()) {
                    ("question", "answer", CHOICE) => Ok(format!("private answer: {CHOICE}")),
                    ("question", "answer", "Both") => Err("private source reason".into()),
                    ("idle", "follow_up", FOLLOW_UP) => Err(format!("unknown: {FOLLOW_UP}")),
                    ("idle", "follow_up", "Wait") => std::future::pending().await,
                    ("omp:active", "stop", "stop") => Ok("stop requested".into()),
                    ("haste:plan", "answer", "Yes, run plan") => Ok("accepted".into()),
                    _ => panic!("unreviewed input reached the source"),
                }
            })
        };
    })
    .await;
    let mut phone = mac.compare().await;
    mac.controls
        .send(Control::Confirm(mac.code.clone()))
        .unwrap();
    phone.send(json!({"type":"confirm"})).await;
    let paired = phone.receive().await;
    assert_eq!(paired["activityVersion"], 1);
    assert_eq!(paired["activity"], false);
    assert_eq!(paired["agentAnswers"], false);
    assert_eq!(paired["direct"], false);
    let auth = json!({"type":"auth", "token":paired["token"]});
    (mac, phone, auth, source)
}

async fn direct_mac() -> (Mac, Phone, Value, Source) {
    let (mut mac, mut phone, auth, source) = pair_mac().await;
    mac.controls.send(Control::SetActivity(true)).unwrap();
    mac.controls.send(Control::SetDirect(true)).unwrap();
    phone.ended().await;
    mac.wait(|s| s.device.as_ref().is_some_and(|d| d.direct))
        .await;
    let (mut phone, ready) = mac.reconnect(&auth).await;
    assert_eq!(ready["activity"], true);
    assert_eq!(ready["direct"], true);
    phone.send(watch_request()).await;
    let items = &phone.receive().await["feed"]["items"];
    assert_eq!(items[0]["detail"], QUESTION);
    assert_eq!(items[0]["choices"][0], CHOICE);
    assert_eq!(items[0]["action"], "answer");
    assert_eq!(items[1]["action"], "follow_up");
    (mac, phone, auth, source)
}

#[tokio::test]
async fn plan_requires_separate_permission_and_does_not_replace_the_pending_command() {
    let (mut mac, mut phone, auth, source) = direct_mac().await;
    let mut latest = feed();
    let item = &mut latest.items[0];
    item.id = "haste:plan".into();
    item.source = "Haste".into();
    item.harness = "Haste".into();
    item.detail = "Plan: Inspect the checkout. Verify the result.".into();
    item.choices = vec!["No, cancel".into(), "Yes, run plan".into()];
    source.send_replace(Some(Ok(latest.clone())));
    let hidden = phone.receive().await;
    assert!(!hidden.to_string().contains("checkout"));
    let mut decision = direct(810, "answer", "Yes, run plan");
    decision["work"] = json!("haste:plan");
    phone.send(decision.clone()).await;
    assert_eq!(phone.receive().await["status"], "blocked");
    mac.controls.send(Control::SetIntelligence(true)).unwrap();
    mac.controls.send(Control::SetReviewPlans(true)).unwrap();
    phone.ended().await;
    mac.wait(|s| s.device.as_ref().is_some_and(|d| d.review_plans))
        .await;
    let (mut phone, _) = mac.reconnect(&auth).await;
    phone.send(watch_request()).await;
    let frame = phone.receive().await;
    assert_eq!(frame["feed"]["items"][0]["detail"], latest.items[0].detail);
    assert_eq!(frame["feed"]["cleanup"], true);
    phone
        .send(json!({"type":"command","id":ID,"text":"Review the checkout changes"}))
        .await;
    assert_eq!(phone.receive().await["status"], "pending");
    let Some(SessionCommand::Remote(task)) = timeout(WAIT, mac.commands.recv()).await.unwrap()
    else {
        panic!("missing original command")
    };
    assert!(task.review_plans);
    task.approval.send_replace(true);
    phone.send(json!({"type":"lookup", "id":ID})).await;
    assert!(phone.receive().await.get("reference").is_none());
    let mut command = latest.clone();
    command.items[0].id = format!("haste:{}", ID.to_ascii_lowercase());
    source.send_replace(Some(Ok(command)));
    assert_eq!(phone.receive().await["type"], "activity");
    phone.send(json!({"type":"lookup", "id":ID})).await;
    let receipt = phone.receive().await;
    assert_eq!(receipt["plan"], true);
    assert_eq!(receipt["reference"].as_str().unwrap().len(), 64);
    assert!(!receipt.to_string().contains("checkout"));
    task.approval.send_replace(false);
    source.send_replace(Some(Ok(latest.clone())));
    assert_eq!(phone.receive().await["type"], "activity");
    decision["id"] = direct(811, "answer", CHOICE)["id"].clone();
    phone.send(decision.clone()).await;
    assert_eq!(phone.receive().await["status"], "pending");
    phone
        .send(json!({"type":"lookup", "id":decision["id"]}))
        .await;
    assert_eq!(phone.receive().await["status"], "verified");
    phone.send(json!({"type":"lookup", "id":ID})).await;
    assert_eq!(phone.receive().await["status"], "pending");
    task.result
        .send(Ok("Completed on your Mac.".into()))
        .unwrap();
    phone.send(json!({"type":"lookup", "id":ID})).await;
    assert_eq!(phone.receive().await["message"], "Completed on your Mac.");
    latest.items[0].choices = vec!["Deny".into(), "Approve".into()];
    latest.items[0].revision = "r2".into();
    source.send_replace(Some(Ok(latest)));
    let private = phone.receive().await;
    assert!(private["feed"]["items"][0]["action"].is_null());
    assert!(!private.to_string().contains("checkout"));
}

#[test]
fn history_is_read_only_even_when_direct_work_is_enabled() {
    let mut latest = feed();
    let mut hidden = latest.items[1].clone();
    hidden.id = "hidden".into();
    hidden.state = "finished".into();
    latest.history = vec![hidden, latest.items[0].clone()];
    let (source, updates) = watch::channel(Some(Ok(latest.clone())));
    let mut stream = super::super::activity::Subscription::new(updates, false);
    for direct in [false, true] {
        let frame: Value = serde_json::from_slice(&stream.snapshot(direct, true).unwrap()).unwrap();
        let history = &frame["feed"]["history"];
        assert_eq!(history.as_array().unwrap().len(), 1);
        assert_eq!(history[0]["id"], "hidden");
        assert!(history[0]["action"].is_null());
        assert_eq!(history[0]["choices"], json!([]));
        for (action, text) in [
            ("follow_up", FOLLOW_UP),
            ("dismiss", "dismiss"),
            ("clear", r#"[["hidden","r1"]]"#),
        ] {
            let request = serde_json::from_value(json!({
                "work":"hidden", "revision":"r1", "action":action, "text":text
            }))
            .unwrap();
            assert!(stream.preflight(&request, true).is_err());
        }
    }
    latest.history.clear();
    source.send_replace(Some(Ok(latest)));
    let frame: Value = serde_json::from_slice(&stream.snapshot(true, true).unwrap()).unwrap();
    assert_eq!(frame["feed"]["history"], json!([]));
}

#[test]
fn large_file_lists_yield_to_tasks_and_never_appear_in_history() {
    let mut latest = feed();
    let mut row = latest.items.remove(0);
    let files = &mut row.evidence.as_mut().unwrap().files;
    files[0].name = "a".repeat(96);
    files.resize(24, files[0].clone());
    let mut saved = row.clone();
    saved.state = "finished".into();
    latest.history.push(saved);
    for n in 0..24 {
        row.id = n.to_string();
        latest.items.push(row.clone());
    }
    let (_source, updates) = watch::channel(Some(Ok(latest)));
    let mut stream = super::super::activity::Subscription::new(updates, true);
    let frame: Value = serde_json::from_slice(&stream.snapshot(false, false).unwrap()).unwrap();
    let items = &frame["feed"]["items"];
    assert_eq!(items[24]["id"], "23");
    assert_eq!(items[1]["evidence"]["files"][0]["added"], 5);
    assert!(items[24]["evidence"].get("files").is_none());
    assert!(frame["feed"]["history"][0]["evidence"]
        .get("files")
        .is_none());
}

#[test]
fn cleanup_only_addresses_visible_revisions_and_never_clears_active_work() {
    let mut latest = feed();
    latest.items[1].state = "cancelled".into();
    let (source, updates) = watch::channel(Some(Ok(latest.clone())));
    let mut stream = super::super::activity::Subscription::new(updates, false);
    let direction = |action: &str, text: &str| {
        serde_json::from_value::<super::super::activity::Direction>(json!({
            "work":"idle", "revision":"r1", "action":action, "text":text
        }))
        .unwrap()
    };
    let clear = direction("clear", r#"[["idle","r1"]]"#);
    stream.snapshot(false, false).unwrap();
    assert!(stream.preflight(&clear, false).is_err());
    stream.snapshot(true, false).unwrap();
    assert_eq!(
        stream.preflight(&clear, false).unwrap(),
        vec![daemon::feed::claim_key("idle", "r1")]
    );
    for invalid in [
        r#"[["idle","r1"],["question","r1"]]"#,
        r#"[["idle","old"]]"#,
        "[]",
    ] {
        assert!(stream
            .preflight(&direction("clear", invalid), false)
            .is_err());
    }
    latest.items[1].state = "working".into();
    source.send_replace(Some(Ok(latest)));
    let dismiss = direction("dismiss", "dismiss");
    assert!(stream.preflight(&dismiss, false).is_err());
    stream.snapshot(true, false).unwrap();
    assert!(stream.preflight(&clear, false).is_err());
    assert_eq!(
        stream.preflight(&dismiss, false).unwrap(),
        vec![daemon::feed::claim_key("idle", "r1")]
    );
}

#[tokio::test]
async fn push_is_opt_in_and_never_replaces_view_or_reply_permissions() {
    let (mac, mut phone, auth, source) = pair_mac().await;
    phone
        .send(json!({"type":"push","pushVersion":1,"token":"ab".repeat(32)}))
        .await;
    let denied = phone.receive().await;
    assert_eq!(denied["enabled"], false);
    assert!(denied["message"]
        .as_str()
        .unwrap()
        .contains("View Activity"));
    mac.controls.send(Control::SetActivity(true)).unwrap();
    phone.ended().await;
    let (mut phone, ready) = mac.reconnect(&auth).await;
    assert_eq!(ready["pushVersion"], 1);
    for (version, token) in [
        (2, "aa".repeat(32)),
        (1, "ab/cd".into()),
        (1, "a".repeat(65)),
    ] {
        phone
            .send(json!({"type":"push","pushVersion":version,"token":token}))
            .await;
        let reply = phone.receive().await;
        assert_eq!(reply["enabled"], false);
        assert!(!reply.to_string().contains(&token));
    }
    phone
        .send(json!({"type":"push","pushVersion":1,"token":""}))
        .await;
    assert_eq!(phone.receive().await["enabled"], false);
    assert_eq!(source.receiver_count(), 0);
    phone
        .send(json!({"type":"watch_workers","pushVersion":1,"work":"question","revision":"r1"}))
        .await;
    assert_eq!(
        phone.receive().await["message"],
        crate::remote::server::activity::UNAVAILABLE
    );
    phone.send(direct(902, "answer", CHOICE)).await;
    assert_eq!(phone.receive().await["status"], "blocked");
}

#[tokio::test]
async fn tls_subscription_is_per_connection_and_viewing_does_not_grant_answers() {
    let (mut mac, mut phone, auth, source) = pair_mac().await;
    mac.controls.send(Control::SetDirect(true)).unwrap();
    mac.wait(|s| s.error.is_some()).await;
    phone.send(watch_request()).await;
    assert!(phone.receive().await.get("feed").is_none());
    assert_eq!(source.receiver_count(), 0);
    mac.controls.send(Control::SetActivity(true)).unwrap();
    phone.ended().await;
    let (mut phone, ready) = mac.reconnect(&auth).await;
    assert_eq!(ready["activityVersion"], 1);
    assert_eq!(ready["activity"], true);
    assert_eq!(ready["direct"], false);
    assert_eq!(ready["expanded"], false);
    // A legacy client can use its normal request/response protocol indefinitely.
    assert_eq!(phone.ask("Hello").await["kind"], "reply");
    assert_eq!(source.receiver_count(), 0);
    phone
        .send(json!({"type":"watch_activity", "activityVersion":2}))
        .await;
    assert!(phone.receive().await.get("feed").is_none());
    assert_eq!(source.receiver_count(), 0);
    phone.send(watch_request()).await;
    let frame = phone.receive().await;
    assert_eq!(frame["type"], "activity");
    assert_eq!(frame["activityVersion"], 1);
    let items = &frame["feed"]["items"];
    assert_eq!(items[0]["workers"][0]["state"], "working");
    assert_eq!(items[0]["workers"][0]["harness"], "OMP");
    assert!(items[0]["workers"][0].get("run").is_none());
    assert_eq!(
        items[0]["evidence"]["steps"],
        json!(["Edited", "Tests", "Waiting"])
    );
    assert_eq!(items[0]["evidence"]["passed"], 4);
    assert_eq!(items[0]["evidence"]["failed"], 1);
    assert!(items[0]["evidence"].get("files").is_none());
    assert_eq!(
        items[0]["evidence"]["artifact"],
        "https://github.com/example/project/pull/42"
    );
    assert!(items[1]["evidence"].is_null());
    assert_eq!(items[0]["title"], "Restore split panes");
    assert!(items[0]["action"].is_null() && items[1]["action"].is_null());
    assert!(!frame.to_string().contains(CHOICE) && !frame.to_string().contains(QUESTION));
    let denied = direct(101, "answer", CHOICE);
    phone.send(denied.clone()).await;
    assert_eq!(phone.receive().await["status"], "blocked");
    mac.controls.send(Control::SetDirect(true)).unwrap();
    phone.ended().await;
    timeout(WAIT, source.closed()).await.unwrap();
    let (mut phone, ready) = mac.reconnect(&auth).await;
    assert_eq!(ready["direct"], true);
    phone.send(direct(102, "answer", CHOICE)).await;
    assert_eq!(phone.receive().await["status"], "blocked");
    phone.send(watch_request()).await;
    assert_eq!(
        phone.receive().await["feed"]["items"][0]["detail"],
        QUESTION
    );
    phone.send(denied).await;
    assert_eq!(phone.receive().await["status"], "unknown");
    phone
        .send(json!({"type":"unwatch_activity", "activityVersion":1}))
        .await;
    timeout(WAIT, source.closed()).await.unwrap();
    phone.send(direct(103, "answer", CHOICE)).await;
    assert_eq!(phone.receive().await["status"], "blocked");
    assert!(mac.commands.try_recv().is_err());
}

#[tokio::test]
async fn answers_require_live_view_and_separate_grant_and_never_create_a_receipt() {
    let mut latest = feed();
    latest.items[1].state = "finished".into();
    latest.items[1].id = "omp:coffee".into();
    latest.items[1].source = "OMP".into();
    let (source, _) = watch::channel(Some(Ok(latest)));
    let mut mac = Mac::launch_with(|server| {
        server.subscribe_activity = Box::new(move || source.subscribe());
        server.read_answer =
            |target| Box::pin(async { (target, Some("You chose coffee.".into())) });
    })
    .await;
    let mut phone = mac.compare().await;
    mac.controls
        .send(Control::Confirm(mac.code.clone()))
        .unwrap();
    phone.send(json!({"type":"confirm"})).await;
    let auth = json!({"type":"auth","token":phone.receive().await["token"]});
    let read = json!({"type":"read_answer","activityVersion":1,"id":ID,
        "work":"omp:coffee","revision":"r1"});

    mac.controls.send(Control::SetAgentAnswers(true)).unwrap();
    mac.wait(|s| s.error.is_some()).await;
    mac.controls.send(Control::SetActivity(true)).unwrap();
    phone.ended().await;
    let (mut phone, ready) = mac.reconnect(&auth).await;
    assert_eq!(ready["agentAnswers"], false);
    phone.send(watch_request()).await;
    assert_eq!(phone.receive().await["type"], "activity");
    phone.send(read.clone()).await;
    assert!(phone.receive().await["text"].is_null());

    mac.controls.send(Control::SetAgentAnswers(true)).unwrap();
    phone.ended().await;
    let (mut phone, ready) = mac.reconnect(&auth).await;
    assert_eq!(ready["agentAnswers"], true);
    assert_eq!(ready["direct"], false);
    phone.send(read.clone()).await;
    assert!(phone.receive().await["text"].is_null());
    phone.send(watch_request()).await;
    assert!(!phone.receive().await.to_string().contains("coffee."));
    for (key, value) in [
        ("revision", json!("old")),
        ("work", json!("question")),
        ("activityVersion", json!(2)),
    ] {
        let mut invalid = read.clone();
        invalid[key] = value;
        phone.send(invalid).await;
        assert!(phone.receive().await["text"].is_null());
    }
    phone.send(read.clone()).await;
    let result = phone.receive().await;
    assert_eq!(result["type"], "agent_answer");
    for key in ["activityVersion", "id", "work", "revision"] {
        assert_eq!(result[key], read[key]);
    }
    assert_eq!(result["text"], "You chose coffee.");
    assert_eq!(phone.result(ID).await["status"], "unknown");
    mac.controls.send(Control::SetActivity(false)).unwrap();
    phone.ended().await;
    mac.controls.send(Control::SetActivity(true)).unwrap();
    mac.wait(|s| {
        s.device
            .as_ref()
            .is_some_and(|d| d.activity && !d.agent_answers)
    })
    .await;
    let (mut phone, _) = mac.reconnect(&auth).await;
    phone.send(watch_request()).await;
    assert_eq!(phone.receive().await["type"], "activity");
    phone.send(read).await;
    assert!(phone.receive().await["text"].is_null());
}

#[tokio::test]
async fn newer_activity_invalidates_an_inflight_answer_and_oversize_never_truncates() {
    use super::super::activity::{AnswerTarget, Event, Subscription};
    let mut latest = feed();
    latest.items[1].state = "finished".into();
    latest.items[1].updated_ms = 0;
    let (source, updates) = watch::channel(Some(Ok(latest.clone())));
    let mut stream = Subscription::new(updates, false);
    let target = || {
        serde_json::from_value::<AnswerTarget>(json!({"work":"idle","revision":"r1","id":ID}))
            .unwrap()
    };
    stream.snapshot(false, false).unwrap();
    let pane = stream.read_answer(target(), |_| panic!("pane has no native answer"));
    assert!(pane.unwrap()["text"].is_null());
    latest.items[1].updated_ms = 42;
    source.send_replace(Some(Ok(latest.clone())));
    stream.snapshot(false, false).unwrap();
    assert!(stream
        .read_answer(target(), |t| Box::pin(async {
            (t, Some("Previous turn".into()))
        }))
        .is_none());
    latest.items[1].revision = "r2".into();
    source.send_replace(Some(Ok(latest)));
    assert!(matches!(stream.next().await, Event::Snapshot(true)));
    stream.snapshot(false, false).unwrap();
    let Event::Answer(frame) = stream.next().await else {
        panic!("missing read result")
    };
    assert!(frame["text"].is_null());
    let bytes = Peer::encode(target().frame(Some("\u{1}".repeat(24 * 1024)))).unwrap();
    let frame: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(frame["text"].is_null());
    assert_eq!(frame["id"], ID);
}

#[tokio::test]
async fn sharing_file_names_is_independent_of_replies_and_revoked_with_activity() {
    let (mut mac, mut phone, auth, _source) = pair_mac().await;
    mac.controls.send(Control::SetActivity(true)).unwrap();
    mac.controls.send(Control::SetFileNames(true)).unwrap();
    phone.ended().await;
    mac.wait(|s| s.device.as_ref().is_some_and(|d| d.file_names))
        .await;
    let (mut phone, ready) = mac.reconnect(&auth).await;
    assert_eq!(ready["direct"], false);
    phone.send(watch_request()).await;
    let frame = phone.receive().await;
    let file = &frame["feed"]["items"][0]["evidence"]["files"][0];
    assert_eq!(file["name"], "Layout.swift");
    assert_eq!(file["added"], 5);
    assert!(!frame.to_string().contains(QUESTION));
    mac.controls.send(Control::SetActivity(false)).unwrap();
    phone.ended().await;
    mac.controls.send(Control::SetActivity(true)).unwrap();
    mac.wait(|s| {
        s.device
            .as_ref()
            .is_some_and(|d| d.activity && !d.file_names)
    })
    .await;
    let (mut phone, _) = mac.reconnect(&auth).await;
    phone.send(watch_request()).await;
    assert!(!phone.receive().await.to_string().contains("Layout.swift"));
}

#[tokio::test]
async fn tls_stop_requires_an_explicit_current_omp_capability() {
    let (_mac, mut phone, _, source) = direct_mac().await;
    let mut latest = feed();
    let item = &mut latest.items[1];
    item.id = "omp:active".into();
    item.state = "working".into();
    item.action = Some("stop".into());
    let mut request = direct(401, "stop", "stop");
    request["work"] = json!("omp:active");
    // A Compi session can be running OMP without owning an abort capability.
    source.send_replace(Some(Ok(latest.clone())));
    assert!(phone.receive().await["feed"]["items"][1]["action"].is_null());
    phone.send(request.clone()).await;
    assert_eq!(phone.receive().await["status"], "blocked");

    latest.items[1].source = "OMP".into();
    source.send_replace(Some(Ok(latest)));
    assert_eq!(phone.receive().await["feed"]["items"][1]["action"], "stop");
    for (i, (key, value)) in [
        ("automatic", json!(true)),
        ("text", json!("Stop")),
        ("text", json!("stop ")),
        ("revision", json!("old")),
        ("action", json!("follow_up")),
    ]
    .into_iter()
    .enumerate()
    {
        let mut invalid = request.clone();
        invalid["id"] = direct(402 + i as u128, "stop", "stop")["id"].clone();
        invalid[key] = value;
        phone.send(invalid).await;
        assert_eq!(phone.receive().await["status"], "blocked");
    }
    request["id"] = direct(407, "stop", "stop")["id"].clone();
    phone.send(request.clone()).await;
    assert_eq!(phone.receive().await["status"], "pending");
    phone
        .send(json!({"type":"lookup","id":request["id"]}))
        .await;
    let result = phone.receive().await;
    assert_eq!(result["status"], "verified");
    assert_eq!(result["message"], "OMP accepted the stop request.");
}

#[tokio::test]
async fn tls_direct_work_requires_exact_visible_choices_and_recovers_only_status() {
    let (mut mac, mut phone, auth, _source) = direct_mac().await;
    for (index, (key, value)) in [
        ("automatic", json!(true)),
        ("activityVersion", json!(2)),
        ("action", json!("approve")),
        ("action", json!("follow_up")),
        ("text", json!("Layout only ")),
        ("text", json!("")),
        ("revision", json!("r0")),
        ("work", json!("x".repeat(97))),
    ]
    .into_iter()
    .enumerate()
    {
        let mut request = direct(100 + index as u128, "answer", CHOICE);
        request[key] = value;
        phone.send(request).await;
        assert_eq!(phone.receive().await["status"], "blocked", "{key}");
    }
    for (index, text) in ["\n ".to_owned(), "a\0b".to_owned(), "é".repeat(2049)]
        .iter()
        .enumerate()
    {
        phone
            .send(direct(120 + index as u128, "follow_up", text))
            .await;
        assert_eq!(phone.receive().await["status"], "blocked");
    }
    let answer = direct(500, "answer", CHOICE);
    phone.send(answer.clone()).await;
    assert_eq!(phone.receive().await["status"], "pending");
    drop(phone);
    let (mut phone, _) = mac.reconnect(&auth).await;
    phone
        .send(json!({"type":"lookup", "id":answer["id"]}))
        .await;
    let receipt = phone.receive().await;
    assert_eq!(receipt["status"], "verified");
    assert!(!receipt.to_string().contains(CHOICE));
    phone.send(watch_request()).await;
    assert_eq!(phone.receive().await["type"], "activity");
    let follow_up = direct(501, "follow_up", FOLLOW_UP);
    phone.send(follow_up.clone()).await;
    assert_eq!(phone.receive().await["status"], "pending");
    phone
        .send(json!({"type":"lookup", "id":follow_up["id"]}))
        .await;
    let lost = phone.receive().await;
    assert_eq!(lost["status"], "unknown");
    assert!(!lost.to_string().contains(FOLLOW_UP));
    phone.send(answer).await;
    assert_eq!(phone.receive().await["status"], "verified");
    phone.send(follow_up).await;
    assert_eq!(phone.receive().await, lost);
    let rejected = direct(502, "answer", "Both");
    phone.send(rejected.clone()).await;
    assert_eq!(phone.receive().await["status"], "pending");
    phone
        .send(json!({"type":"lookup", "id":rejected["id"]}))
        .await;
    let blocked = phone.receive().await;
    assert_eq!(blocked["status"], "blocked");
    assert!(!blocked.to_string().contains("private source reason"));
    assert!(mac.commands.try_recv().is_err());
}

#[tokio::test]
async fn tls_replaces_stale_and_oversize_updates_without_losing_other_controls() {
    let (_mac, mut phone, _, source) = direct_mac().await;
    let mut latest = feed();
    latest.items[0].revision = "r2".into();
    source.send_replace(Some(Ok(latest.clone())));
    latest.items[0].revision = "r3".into();
    source.send_replace(Some(Ok(latest)));
    assert_eq!(phone.receive().await["feed"]["items"][0]["revision"], "r3");
    phone.send(direct(201, "answer", CHOICE)).await;
    assert_eq!(phone.receive().await["status"], "blocked");
    let mut huge = feed();
    huge.items[0].title = "a".repeat(transport::REPLY_LIMIT);
    for (index, update) in [Ok(huge), Err("private source error".into())]
        .into_iter()
        .enumerate()
    {
        source.send_replace(Some(update));
        let unavailable = phone.receive().await;
        assert_eq!(unavailable["type"], "activity");
        assert!(unavailable.get("feed").is_none() && unavailable["message"].is_string());
        assert!(!unavailable.to_string().contains("private source error"));
        phone
            .send(direct(202 + index as u128, "answer", CHOICE))
            .await;
        assert_eq!(phone.receive().await["status"], "blocked");
    }
    assert_eq!(phone.ask("Hello").await["kind"], "reply");
    source.send_replace(Some(Ok(feed())));
    assert_eq!(phone.receive().await["feed"]["items"][0]["revision"], "r1");
}

#[tokio::test]
async fn tls_removing_view_cancels_pending_direct_authority_and_does_not_restore_it() {
    let (mut mac, mut phone, auth, source) = direct_mac().await;
    let pending = direct(301, "follow_up", "Wait");
    phone.send(pending.clone()).await;
    assert_eq!(phone.receive().await["status"], "pending");
    mac.controls.send(Control::SetActivity(false)).unwrap();
    phone.ended().await;
    timeout(WAIT, source.closed()).await.unwrap();
    mac.controls.send(Control::SetActivity(true)).unwrap();
    mac.wait(|s| s.device.as_ref().is_some_and(|d| d.activity && !d.direct))
        .await;
    let (mut phone, ready) = mac.reconnect(&auth).await;
    assert_eq!(ready["direct"], false);
    phone
        .send(json!({"type":"lookup", "id":pending["id"]}))
        .await;
    assert_eq!(phone.receive().await["status"], "unknown");
    mac.controls.send(Control::SetDirect(true)).unwrap();
    phone.ended().await;
    let (mut phone, _) = mac.reconnect(&auth).await;
    phone.send(watch_request()).await;
    assert_eq!(phone.receive().await["type"], "activity");
    phone.send(pending).await;
    assert_eq!(phone.receive().await["status"], "unknown");
    mac.controls.send(Control::Revoke).unwrap();
    phone.ended().await;
    timeout(WAIT, source.closed()).await.unwrap();
}
