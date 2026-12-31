use super::*;
use crate::integrations::compi::{read_frame, write_frame};
use serde_json::{json, Value};
use tokio::io::{duplex, DuplexStream};

const ENDPOINT: &str = "/private/runtime/default.sock";
#[cfg(windows)]
const PROJECT: &str = r"C:\private\project";
#[cfg(unix)]
const PROJECT: &str = "/private/project";

fn workspace() -> Value {
    json!({"server_id":"server", "server_generation":"boot", "revision":7,
        "sessions":[{"tabs":[{"layout":{"type":"pane","surface_id":"terminal"}}]}],
        "surfaces":[{"id":"terminal","process_lifetime_id":"life","status":"running","attached":false}]})
}

fn thread() -> Value {
    json!({"chat":{"id":"chat-1","harness":"omp","environment":{"type":"host"},
        "session":"private-session","folder":Path::new(PROJECT).join("tree"),
        "worktree":{"repo":PROJECT,"branch":"compi/tree"}},
        "project":{"environment":{"type":"host"},"root":PROJECT},
        "model":{"value":"provider/model","name":"Model"},
        "title":"private first prompt","open":true,"activity":"idle","created_ms":12,"updated_ms":22})
}

fn listing() -> Listing {
    Listing {
        workspace: serde_json::from_value(workspace()).unwrap(),
        threads: vec![serde_json::from_value(thread()).unwrap()],
        reports: Default::default(),
        metadata: None,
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
    assert_eq!(original.project.as_deref(), Some("project"));
    assert!(!original.title.contains("tree"));
    assert_eq!(original.model.as_deref(), Some("Model"));
    let projection = serde_json::to_string(&original).unwrap();
    assert!(!projection.contains("private"));
    assert!(!projection.contains("chat-1"));
    let resolve = |list: &Listing, endpoint: &str| {
        list.target(endpoint, &policy, &original.id, &original.revision)
            .map(|target| matches!(target, Target::Legacy("chat-1")))
    };
    assert!(resolve(&list, ENDPOINT).unwrap());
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
        Target::Legacy("chat-1")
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
            list.threads[0].activity = "waiting".into();
        }
        let row = item(&list, &Settings::default());
        assert_eq!(row.state, expected);
        assert!(!row.title.contains("private"));
        assert!(row.action.is_none() && row.choices.is_empty());
    }
}

#[test]
fn matching_titles_do_not_expose_links_or_credentials() {
    let mut list = listing();
    for title in [
        "Review /private/file",
        "Bearer secret",
        "Fix sk-secret",
        "KEY=secret",
    ] {
        list.threads[0].title = Some(title.into());
        let report = json!({"app":"OMP","state":"done","message":title});
        list.reports.chats.insert(
            "chat-1".into(),
            vec![serde_json::from_value(report).unwrap()],
        );
        let row = item(&list, &Settings::default());
        assert!(!row.title.contains(title));
    }
}

#[test]
fn retained_reports_do_not_revive_idle_turns_or_offer_input() {
    let mut list = listing();
    for stale in ["blocked", "working"] {
        let report = json!({"app":"OMP","state":stale,"message":"private first prompt"});
        list.reports.chats.insert(
            "chat-1".into(),
            vec![serde_json::from_value(report).unwrap()],
        );
        let row = item(&list, &Settings::default());
        assert_eq!(row.state, "idle");
        assert!(row.action.is_none() && row.evidence.is_none());
        assert!(!row.title.contains("private"));
    }
    list.threads[0].activity = "working".into();
    list.reports.chats.get_mut("chat-1").unwrap()[0].state = "blocked".into();
    assert_eq!(item(&list, &Settings::default()).state, "working");
}

fn connection() -> (CompiClient, DuplexStream) {
    let (stream, server) = duplex(8192);
    (
        CompiClient {
            stream: Box::new(stream),
            next_id: 1,
            endpoint: ENDPOINT.into(),
            protocol_version: 50,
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
    assert!(list
        .target(ENDPOINT, &settings, &done.id, &done.revision)
        .is_err());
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
    assert!(
        !view.contains("private") && !view.contains("github.com") && !view.contains("42 passed")
    );
}

fn snapshot_row() -> Value {
    json!({
        "thread_id":"chat-1","session_id":"a".repeat(64),"harness":"omp",
        "title_source":"generated","title":"Fix login redirect","project":"Haste",
        "worktree":true,"branch":"fix/login","model_name":"GPT-6.3 Astra","model_id":"provider/gpt",
        "created_ms":12,"updated_ms":22,"state":"idle","turn":{"id":"turn-1","started_ms":12,"ended_ms":22,"outcome":"ended"},
        "reply_id":"b".repeat(64),"follow_up_available":true,
        "evidence":{"workers":{"running":0,"completed":3,"failed":1,"stopped":0},
            "changes":{"files":2,"additions":26,"deletions":12},
            "files":[{"name":"Home.swift","edited":true,"added":26,"removed":12},
                {"name":"info.rs","edited":true},{"name":"Cargo.toml","edited":false},
                {"name":"/private/test.rs","edited":false},{"name":"secret.key","edited":true}],
            "tests":{"passed":42,"failed":1,"ignored":2}},
        "message":"private user prompt","entries":["private assistant reply"]
    })
}

fn chat_workspace() -> Value {
    let mut ws = workspace();
    ws["sessions"][0]["tabs"][0]["layout"] = json!({"type":"content",
        "content":{"kind":"chat","id":"chat-1","harness":"omp","environment":{"type":"host"},"folder":PROJECT}});
    ws
}

fn modern(row: &Value) -> Listing {
    Listing {
        workspace: serde_json::from_value(chat_workspace()).unwrap(),
        metadata: Some(vec![serde_json::from_value(row.clone()).unwrap()]),
        threads: vec![],
        reports: Default::default(),
    }
}

#[tokio::test]
async fn metadata_without_a_chat_watch_preserves_results_and_binds_the_prompt() {
    let (mut client, mut server) = connection();
    client.protocol_version = 51;
    let daemon = async {
        assert_eq!(request(&mut server).await["type"], "get_workspace");
        frame(
            &mut server,
            json!({"request_id":1,"type":"workspace","workspace":chat_workspace()}),
        )
        .await;
        assert_eq!(
            request(&mut server).await,
            json!({"request_id":2,"type":"read_thread_metadata","version":1,"include_files":true})
        );
        frame(
            &mut server,
            json!({"request_id":2,"type":"thread_metadata","version":1,"threads":[snapshot_row()]}),
        )
        .await;
        assert_eq!(request(&mut server).await["type"], "watch_program_status");
        frame(
            &mut server,
            json!({"request_id":3,"type":"program_status_watching"}),
        )
        .await;
        assert_eq!(
            request(&mut server).await,
            json!({"request_id":4,"type":"send_thread_follow_up","version":1,
            "thread_id":"chat-1","session_id":"a".repeat(64),"reply_id":"b".repeat(64),"text":"Check again"})
        );
        frame(
            &mut server,
            json!({"request_id":4,"type":"error","message":"private stale turn"}),
        )
        .await;
    };
    let consume = async {
        let list = wire::inspect(&mut client).await.unwrap();
        let settings = Settings::default();
        let done = item(&list, &settings);
        assert_eq!(done.title, "Fix login redirect");
        assert_eq!(done.model.as_deref(), Some("GPT-6.3 Astra"));
        assert_eq!(done.state, "finished");
        assert!(done.detail.contains("fix/login") && done.detail.contains("3 finished, 1 failed"));
        assert!(done.workers.is_empty());
        let e = done.evidence.as_ref().unwrap();
        assert_eq!((e.passed, e.failed), (Some(42), Some(1)));
        let c = e.changes.as_ref().unwrap();
        assert_eq!((c.files, c.added, c.removed), (2, 26, 12));
        assert_eq!(e.files.len(), 3);
        assert_eq!((e.files[0].added, e.files[0].removed), (Some(26), Some(12)));
        assert!(e.files[1].edited && e.files[1].added.is_none());
        assert_eq!(e.files[2].name, "Cargo.toml");
        assert!(!e.files[2].edited);
        let encoded = serde_json::to_string(&done).unwrap();
        for hidden in [
            "private",
            "chat-1",
            "turn-1",
            "aaaaaaaaaaaa",
            "bbbbbbbbbbbb",
        ] {
            assert!(!encoded.contains(hidden));
        }
        let target = list
            .target(ENDPOINT, &settings, &done.id, &done.revision)
            .unwrap();
        let error = wire::send(&mut client, target, "Check again")
            .await
            .unwrap_err();
        assert!(!error.contains("private"));
    };
    tokio::join!(daemon, consume);
}

#[test]
fn rename_or_progress_is_not_a_new_reply_but_a_turn_or_decision_is() {
    let settings = Settings::default();
    let mut row = snapshot_row();
    let original = item(&modern(&row), &settings);
    let ready = |list: &Listing| {
        list.target(ENDPOINT, &settings, &original.id, &original.revision)
            .is_ok()
    };
    row["title"] = json!("Restore sign-in");
    row["updated_ms"] = json!(90);
    row["evidence"]["tests"]["passed"] = json!(50);
    let renamed = modern(&row);
    assert!(ready(&renamed));
    assert_eq!(item(&renamed, &settings).title, "Restore sign-in");
    for (key, value) in [
        ("reply_id", json!("c".repeat(64))),
        ("session_id", json!("c".repeat(64))),
        ("reply_id", Value::Null),
        ("state", json!("working")),
        ("decision", json!("question")),
        ("follow_up_available", json!(false)),
    ] {
        let mut changed = row.clone();
        changed[key] = value;
        assert!(!ready(&modern(&changed)), "{key}");
    }
    let mut missing = modern(&row);
    missing.workspace.sessions.clear();
    assert!(!ready(&missing));
    row["turn"]["id"] = json!("turn-2");
    assert!(!ready(&modern(&row)));
    row["state"] = json!("waiting");
    row["decision"] = json!("permission");
    let waiting = item(&modern(&row), &settings);
    assert!(waiting.action.is_none() && waiting.detail.contains("permission"));
    row["reply_id"] = json!("c".repeat(64));
    assert_ne!(waiting.revision, item(&modern(&row), &settings).revision);
}

#[test]
fn live_metadata_omits_untrusted_labels_and_never_fills_in_missing_counts() {
    let mut row = snapshot_row();
    row["state"] = json!("working");
    row["turn"] = json!({"id":"turn-2","started_ms":25});
    row["title_source"] = json!("prompt");
    row["title"] = json!("private first prompt");
    row["branch"] = json!("compi/private-prompt");
    row["model_name"] = json!("Bearer secret");
    row["evidence"] = json!({"action":"running_tests","changes":{"files":7}});
    let active = item(&modern(&row), &Settings::default());
    assert!(
        active.detail.starts_with("Running tests") && active.detail.contains("Files edited: 7")
    );
    assert!(!serde_json::to_string(&active).unwrap().contains("private"));
    assert_eq!(active.model.as_deref(), Some("gpt"));
    let evidence = active.evidence.unwrap();
    assert!(active.action.is_none() && evidence.changes.is_none() && evidence.passed.is_none());
    row["state"] = json!("closed");
    modern(&row)
        .chats(ENDPOINT, &Settings::default(), |_, _| {
            panic!("closed chat revived")
        })
        .unwrap();
}

#[test]
fn same_repository_threads_do_not_share_a_reply_and_closed_chats_are_not_targets() {
    let policy = Settings::default();
    let mut other = snapshot_row();
    other["thread_id"] = json!("chat-2");
    other["session_id"] = json!("other-session");
    let mut list = modern(&snapshot_row());
    let original = item(&list, &policy);
    list.metadata
        .as_mut()
        .unwrap()
        .push(serde_json::from_value(other.clone()).unwrap());
    let mut results = Vec::new();
    list.chats(ENDPOINT, &policy, |i, _| results.push(i))
        .unwrap();
    assert_ne!(results[0].id, results[1].id);
    assert_eq!(results[0].action.as_deref(), Some("follow_up"));
    assert!(results[1].action.is_none());
    other["session_id"] = json!("a".repeat(64));
    list.metadata.as_mut().unwrap()[1] = serde_json::from_value(other).unwrap();
    assert!(list
        .target(ENDPOINT, &policy, &original.id, &original.revision)
        .is_err());
}

#[test]
fn review_requires_the_exact_permitted_local_finished_turn_not_write_access() {
    let mut policy = Settings::default();
    let mut row = snapshot_row();
    row["follow_up_available"] = json!(false);
    row["reply_id"] = Value::Null;
    row["decision"] = Value::Null;
    let current = item(&modern(&row), &policy);
    let resolves = |list: &Listing, settings: &Settings| {
        metadata::resolve(
            list.metadata.as_ref().unwrap(),
            &list.workspace,
            ENDPOINT,
            settings,
            &current.id,
            &current.revision,
        )
        .is_ok()
    };
    assert!(current.action.is_none() && resolves(&modern(&row), &policy));
    for (path, value) in [
        ("/thread_id", json!("another")),
        ("/session_id", json!("replacement")),
        ("/turn/id", json!("turn-2")),
        ("/turn/started_ms", json!(30)),
        ("/turn/ended_ms", Value::Null),
        ("/turn/outcome", json!("cancelled")),
        ("/turn/outcome", json!("failed")),
        ("/turn/outcome", json!("interrupted")),
        ("/decision", json!("permission")),
        ("/state", json!("working")),
        ("/state", json!("closed")),
    ] {
        let mut changed = row.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(!resolves(&modern(&changed), &policy), "{path}");
    }
    let mut detached = modern(&row);
    detached.workspace.sessions.clear();
    assert!(!resolves(&detached, &policy));
    let mut restarted = modern(&row);
    restarted.workspace.server_generation = "boot-2".into();
    assert!(!resolves(&restarted, &policy));
    let mut duplicate = modern(&row);
    duplicate
        .metadata
        .as_mut()
        .unwrap()
        .push(serde_json::from_value(row.clone()).unwrap());
    assert!(!resolves(&duplicate, &policy));
    policy.excluded_apps.push("OMP".into());
    assert!(!resolves(&modern(&row), &policy));
}

async fn review_preflight(server: &mut DuplexStream, version: Option<u32>) {
    assert_eq!(request(server).await["type"], "get_workspace");
    frame(
        server,
        json!({"request_id":1,"type":"workspace","workspace":chat_workspace()}),
    )
    .await;
    assert_eq!(
        request(server).await,
        json!({"request_id":2,"type":"read_thread_metadata","version":1,"include_files":false})
    );
    let mut reply = json!({"request_id":2,"type":"thread_metadata","version":1,
        "threads":[snapshot_row()]});
    if let Some(version) = version {
        reply["answer_version"] = json!(version);
    }
    frame(server, reply).await;
}

#[tokio::test]
async fn review_never_probes_an_unadvertised_operation() {
    use tokio::io::AsyncReadExt;
    let policy = Settings::default();
    let item = item(&modern(&snapshot_row()), &policy);
    for (protocol, version) in [(50, None), (51, None), (51, Some(2))] {
        let (mut client, mut server) = connection();
        client.protocol_version = protocol;
        let daemon = async {
            if protocol == 51 {
                review_preflight(&mut server, version).await;
            }
            assert_eq!(server.read(&mut [0]).await.unwrap(), 0);
        };
        let reader = async {
            assert!(
                metadata::review(&mut client, &policy, &item.id, &item.revision)
                    .await
                    .is_err()
            );
            drop(client);
        };
        tokio::join!(daemon, reader);
    }
}

#[tokio::test]
async fn review_correlates_answer_and_rejects_ambiguous_or_invalid_text_without_echoes() {
    let policy = Settings::default();
    let item = item(&modern(&snapshot_row()), &policy);
    let boundary = "é".repeat(12 * 1024);
    for (field, value) in [
        ("text", json!(boundary)),
        ("text", json!(format!("{boundary}x"))),
        ("text", json!("  \n")),
        ("text", json!("ok\0tail")),
        ("version", json!(2)),
        ("type", json!("error")),
        ("transcript", json!("PRIVATE")),
        ("session_id", json!("other")),
        ("turn_id", json!("next")),
        ("thread_id", json!("another")),
    ] {
        let (mut client, mut server) = connection();
        client.protocol_version = 51;
        let daemon = async {
            review_preflight(&mut server, Some(1)).await;
            let mut reply = request(&mut server).await;
            assert_eq!(
                reply,
                json!({"request_id":3,"type":"read_thread_answer",
                    "version":1,"thread_id":"chat-1","session_id":"a".repeat(64),"turn_id":"turn-1"})
            );
            frame(&mut server, json!({"type":"workspace_changed","revision":8})).await;
            frame(
                &mut server,
                json!({"request_id":99,"type":"thread_answer","text":"PRIVATE"}),
            )
            .await;
            reply["type"] = json!("thread_answer");
            reply["text"] = json!("PRIVATE");
            reply[field] = value.clone();
            frame(&mut server, reply).await;
        };
        let reader = async {
            let review = metadata::review(&mut client, &policy, &item.id, &item.revision)
                .await
                .unwrap();
            review.read(&mut client).await
        };
        let (_, result) = tokio::join!(daemon, reader);
        if field == "text" && value.as_str() == Some(boundary.as_str()) {
            assert_eq!(result.unwrap(), boundary);
        } else {
            assert!(!result.unwrap_err().contains("PRIVATE"));
        }
    }
}

#[tokio::test]
async fn unsupported_metadata_cannot_downgrade_to_a_legacy_prompt() {
    let (mut client, mut server) = connection();
    client.protocol_version = 51;
    let daemon = async {
        request(&mut server).await;
        frame(
            &mut server,
            json!({"request_id":1,"type":"workspace","workspace":workspace()}),
        )
        .await;
        request(&mut server).await;
        frame(
            &mut server,
            json!({"request_id":2,"type":"thread_metadata","version":2,"threads":[]}),
        )
        .await;
    };
    let (_, result) = tokio::join!(daemon, wire::inspect(&mut client));
    assert!(matches!(result, Err(e) if e == UNAVAILABLE));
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
        let (_, result) = tokio::join!(
            daemon,
            wire::send(&mut client, Target::Legacy("chat-1"), "Check again")
        );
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
