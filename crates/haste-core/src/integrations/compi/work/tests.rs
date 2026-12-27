use super::*;
use crate::integrations::compi::{read_frame, write_frame};
use serde_json::{json, Value};
use tokio::io::{duplex, DuplexStream};

const ENDPOINT: &str = "/private/runtime/default.sock";

fn workspace() -> Value {
    json!({"server_id":"server", "server_generation":"boot", "revision":7,
        "sessions":[{"tabs":[{"layout":{"type":"pane","surface_id":"terminal"}}]}],
        "surfaces":[{"id":"terminal","process_lifetime_id":"life","status":"running","attached":false}]})
}

fn thread() -> Value {
    json!({"chat":{"id":"chat-1","harness":"omp","environment":{"type":"host"},
        "session":"private-session","folder":"/private/project/tree",
        "worktree":{"repo":"/private/project","branch":"compi/tree"}},
        "project":{"environment":{"type":"host"},"root":"/private/project"},
        "model":{"value":"provider/model","name":"Model"},
        "title":"private first prompt","open":true,"activity":"idle","created_ms":12,"updated_ms":22})
}

fn listing() -> Listing {
    Listing {
        workspace: serde_json::from_value(workspace()).unwrap(),
        threads: vec![serde_json::from_value(thread()).unwrap()],
        reports: Default::default(),
    }
}

fn item(list: &Listing, settings: &Settings) -> Item {
    let mut result = None;
    list.chats(ENDPOINT, settings, |item, _| result = Some(item))
        .unwrap();
    result.unwrap()
}

#[test]
fn exact_session_rejects_stale_turns_swaps_and_restarts() {
    let policy = Settings::default();
    let mut list = listing();
    let original = item(&list, &policy);
    assert_eq!(original.action.as_deref(), Some("follow_up"));
    assert_eq!(original.project.as_deref(), Some("project · tree"));
    assert_eq!(original.model.as_deref(), Some("model"));
    let projection = serde_json::to_string(&original).unwrap();
    assert!(!projection.contains("private"));
    assert!(!projection.contains("chat-1"));
    let resolve = |list: &Listing, endpoint: &str| {
        list.target(endpoint, &policy, &original.id, &original.revision)
            .map(str::to_owned)
    };
    assert_eq!(resolve(&list, ENDPOINT).unwrap(), "chat-1");
    assert!(resolve(&list, "another.sock").is_err());
    list.threads[0].updated_ms += 1;
    assert_eq!(original.id, item(&list, &policy).id);
    assert!(resolve(&list, ENDPOINT).is_err());
    list.threads[0].updated_ms -= 1;
    list.threads[0].activity = "working".into();
    assert!(resolve(&list, ENDPOINT).is_err());
    list.threads[0].activity = "idle".into();
    list.threads[0].chat.session = Some("different".into());
    assert_ne!(original.id, item(&list, &policy).id);
    assert!(resolve(&list, ENDPOINT).is_err());
    list.threads[0].chat.session = None;
    assert!(item(&list, &policy).action.is_none());
    let mut list = listing();
    list.workspace.server_generation = "restarted".into();
    assert!(resolve(&list, ENDPOINT).is_err());
    list.workspace.server_generation = "boot".into();
    list.threads[0].open = false;
    assert!(resolve(&list, ENDPOINT).is_err());
}

#[test]
fn duplicate_native_identity_and_changed_privacy_block_delivery() {
    let mut list = listing();
    let mut policy = Settings::default();
    let original = item(&list, &policy);
    let mut conflict = thread();
    conflict["chat"]["session"] = json!("other");
    list.threads.push(serde_json::from_value(conflict).unwrap());
    assert!(list
        .target(ENDPOINT, &policy, &original.id, &original.revision)
        .is_err());
    list.threads[1].chat.id = "chat-2".into();
    assert_eq!(
        list.target(ENDPOINT, &policy, &original.id, &original.revision)
            .unwrap(),
        "chat-1"
    );
    list.threads[1].chat.session = Some("private-session".into());
    assert!(list
        .target(ENDPOINT, &policy, &original.id, &original.revision)
        .is_err());
    list.threads.pop();
    policy.approval_policy = ApprovalPolicy::Strict;
    assert!(item(&list, &policy).action.is_none());
    assert!(revalidate(&Settings::default(), &policy).is_err());
    policy.approval_policy = ApprovalPolicy::Autonomous;
    policy.excluded_apps.push("OMP.exe".into());
    assert!(revalidate(&Settings::default(), &policy).is_err());
    assert!(list
        .target(ENDPOINT, &policy, &original.id, &original.revision)
        .is_err());
}

#[test]
fn errors_questions_and_permissions_never_offer_a_reply_or_leak_details() {
    let mut list = listing();
    for (state, kind, expected) in [
        ("error", None, "failed"),
        ("blocked", Some("question"), "waiting"),
        ("blocked", Some("permission"), "waiting"),
    ] {
        let record =
            json!({"state":state,"kind":kind,"app":"OMP","message":"private first prompt"});
        list.reports.chats.insert(
            "chat-1".into(),
            vec![serde_json::from_value(record).unwrap()],
        );
        if state == "blocked" {
            list.threads[0].title = None;
        }
        let row = item(&list, &Settings::default());
        assert_eq!(row.state, expected);
        assert!(!row.title.contains("private"));
        assert!(row.action.is_none() && row.choices.is_empty());
    }
}

fn connection() -> (CompiClient, DuplexStream) {
    let (stream, server) = duplex(8192);
    (
        CompiClient {
            stream: Box::new(stream),
            next_id: 1,
            endpoint: ENDPOINT.into(),
        },
        server,
    )
}

async fn request(server: &mut DuplexStream) -> Value {
    serde_json::from_slice(&read_frame(server).await.unwrap()).unwrap()
}

async fn frame(server: &mut DuplexStream, value: Value) {
    write_frame(server, &serde_json::to_vec(&value).unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn observation_uses_only_metadata_and_binds_pane_reports_to_process_lifetime() {
    let (mut client, mut server) = connection();
    let daemon = async {
        assert_eq!(request(&mut server).await["type"], "get_workspace");
        frame(
            &mut server,
            json!({"request_id":1,"type":"workspace","workspace":workspace()}),
        )
        .await;
        assert_eq!(request(&mut server).await["type"], "watch_program_status");
        frame(
            &mut server,
            json!({"type":"chat_program_status_changed","status":{"chat_id":"chat-1",
            "records":[{"state":"done","app":"OMP","message":"Restore panes"}]}}),
        )
        .await;
        frame(
            &mut server,
            json!({"type":"program_status_changed","status":{"surface_id":"terminal",
            "process_lifetime_id":"old","records":[{"state":"blocked","app":"OMP"}]}}),
        )
        .await;
        frame(
            &mut server,
            json!({"request_id":2,"type":"program_status_watching"}),
        )
        .await;
        assert_eq!(request(&mut server).await["type"], "list_threads");
        let mut thread = thread();
        thread["title"] = json!("Restore panes");
        frame(
            &mut server,
            json!({"request_id":3,"type":"threads","threads":[thread]}),
        )
        .await;
    };
    let (_, result) = tokio::join!(daemon, wire::inspect(&mut client));
    let mut list = result.unwrap();
    let settings = Settings::default();
    let done = item(&list, &settings);
    assert_eq!(done.title, "Restore panes");
    assert_eq!(done.state, "finished");
    let evidence = done.evidence.as_ref().unwrap();
    assert_eq!(evidence.steps, ["Finished"]);
    assert!(evidence.passed.is_none() && evidence.failed.is_none() && evidence.artifact.is_none());
    list.reports.chats.clear();
    assert_eq!(
        list.target(ENDPOINT, &settings, &done.id, &done.revision)
            .unwrap(),
        "chat-1"
    );
    let mut terminals = Vec::new();
    panes::append(&list, ENDPOINT, &settings, &mut terminals);
    assert_eq!(terminals[0].state, "idle");
    assert!(terminals[0].action.is_none());
    assert!(terminals[0].evidence.is_none());
    list.reports.panes.insert(
        "terminal".into(),
        (
            "life".into(),
            vec![serde_json::from_value(json!({
                "id":"run", "app":"claude", "state":"working",
                "message":"42 passed /private/log https://github.com/example/repo/pull/42"
            }))
            .unwrap()],
        ),
    );
    terminals.clear();
    panes::append(&list, ENDPOINT, &settings, &mut terminals);
    let terminal = &terminals[0];
    assert_eq!(terminal.workers[0].harness.as_deref(), Some("Claude Code"));
    assert_eq!(terminal.evidence.as_ref().unwrap().steps, ["Working"]);
    let view = serde_json::to_string(terminal).unwrap();
    assert!(!view.contains("private") && !view.contains("github.com") && !view.contains("42 passed"));
}

#[tokio::test]
async fn prompt_requires_correlated_acceptance_and_lost_receipt_is_unknown() {
    for reply in [Some("chat_accepted"), Some("error"), None] {
        let (mut client, mut server) = connection();
        let daemon = async move {
            assert_eq!(
                request(&mut server).await,
                json!({"request_id":1,"type":"send_chat",
                "chat":"chat-1","delivery":"prompt","text":"Check again"})
            );
            frame(&mut server, json!({"request_id":99,"type":"chat_accepted"})).await;
            if let Some(kind) = reply {
                frame(
                    &mut server,
                    json!({"request_id":1,"type":kind,"message":"private source error"}),
                )
                .await;
            }
        };
        let (_, result) = tokio::join!(daemon, wire::send(&mut client, "chat-1", "Check again"));
        match reply {
            Some("chat_accepted") => assert!(result.is_ok()),
            Some(_) => {
                let blocked = result.unwrap_err();
                assert!(!blocked.starts_with("unknown:") && !blocked.contains("private"));
            }
            None => assert!(result.unwrap_err().starts_with("unknown:")),
        }
    }
}
