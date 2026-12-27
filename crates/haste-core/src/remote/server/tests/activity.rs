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
            steps: vec!["Edited".into(), "Tests".into(), "Waiting".into()],
            passed: Some(4),
            failed: Some(1),
            artifact: Some("https://github.com/example/project/pull/42".into()),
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
    assert_eq!(items[0]["evidence"]["steps"], json!(["Edited", "Tests", "Waiting"]));
    assert_eq!(items[0]["evidence"]["passed"], 4);
    assert_eq!(items[0]["evidence"]["failed"], 1);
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
    phone.send(json!({"type":"lookup","id":request["id"]})).await;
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
