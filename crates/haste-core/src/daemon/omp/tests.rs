use super::*;
use serde_json::json;

fn process() -> ProcessId {
    ProcessId {
        boot: Uuid::nil(),
        pid: 22,
        started_us: 100,
    }
}

fn choice() -> Snapshot {
    serde_json::from_value(json!({
        "v":1,"instance":"19443565-f161-4613-b401-cea8ab6570a4",
        "revision":"b7d53190-4dcc-4164-b5aa-32dc967513e2", "updated_ms":42,
        "state":"waiting", "workers":[{"name":"Review","state":"working","model":"Astra"}],
        "question":"Which view?", "action":"answer", "choices":["Split", "Inline"],
        "prompt":"private", "workspace":"/Users/someone/hidden"
    }))
    .unwrap()
}

#[test]
fn names_do_not_replace_the_question_or_its_identity() {
    let original = choice().project(process()).unwrap();
    for name in [
        "Restore split panes",
        "Bearer secret",
        "/private/key",
        "ec44b4",
    ] {
        let mut session = choice();
        session.title = Some(name.into());
        let row = session.project(process()).unwrap();
        if name == "Restore split panes" {
            assert_eq!(row.title, name);
        } else {
            assert_eq!(row.title, original.title);
        }
        assert_eq!(row.id, original.id);
        assert_eq!(row.detail, "Which view?");
        assert!(feed::matches(&row, &original.revision, "answer", "Split"));
    }
}

#[test]
fn answers_are_exact_and_session_scoped() {
    let item = choice().project(process()).unwrap();
    assert!(feed::matches(&item, &item.revision, "answer", "Split"));
    assert!(!feed::matches(&item, &item.revision, "answer", "split"));
    assert!(!feed::matches(&item, "old", "answer", "Split"));
    assert!(!feed::matches(&item, &item.revision, "follow_up", "Split"));
    let next = choice()
        .project(ProcessId {
            started_us: 101,
            ..process()
        })
        .unwrap();
    assert_ne!(item.id, next.id);
    let view = serde_json::to_string(&item).unwrap();
    assert!(!view.contains("private") && !view.contains("hidden"));
    assert_eq!(item.workers[0].model.as_deref(), Some("Astra"));
    assert_eq!(item.workers[0].harness.as_deref(), Some("OMP"));
    let evidence = item.evidence.unwrap();
    assert_eq!(evidence.steps, ["Waiting"]);
    assert!(evidence.passed.is_none() && evidence.failed.is_none());
}

#[test]
fn answer_reads_reject_stale_or_ambiguous_envelopes_without_echoing_content() {
    let target = choice();
    let decode = |reply| {
        decode_answer(
            &serde_json::to_vec(&reply).unwrap(),
            &target.instance,
            &target.revision,
        )
    };
    let reply = json!({
        "v": 1, "instance": target.instance, "revision": target.revision,
        "answer": "private result"
    });
    assert_eq!(decode(reply.clone()).unwrap(), "private result");
    for (field, value) in [
        ("v", json!(2)),
        ("instance", json!("other")),
        ("revision", json!("other")),
        ("messages", json!([{"text": "private history"}])),
        ("answer", json!({"text": "private result"})),
        ("answer", json!("\n  ")),
        ("answer", json!("private\0result")),
        ("answer", json!("é".repeat(MAX_ANSWER / 2 + 1))),
    ] {
        let mut invalid = reply.clone();
        invalid[field] = value;
        assert!(!decode(invalid).unwrap_err().contains("private"));
    }
    // Older extensions reject the operation as an unknown action.
    assert!(decode(json!({"status": "stale"})).is_err());
}

#[test]
fn answer_frame_holds_full_utf8_even_when_json_expands_control_characters() {
    let target = choice();
    for answer in ["é".repeat(MAX_ANSWER / 2), "\u{1}".repeat(MAX_ANSWER)] {
        let mut line = serde_json::to_vec(&json!({
            "v": 1, "instance": target.instance, "revision": target.revision, "answer": answer
        }))
        .unwrap();
        line.push(b'\n');
        assert!(line.len() as u64 <= MAX_ANSWER_LINE);
        assert_eq!(
            decode_answer(&line, &target.instance, &target.revision).unwrap(),
            answer
        );
    }
}

fn running() -> Snapshot {
    let mut session = choice();
    session.state = "working".into();
    session.question = None;
    session.choices.clear();
    session.action = Some("stop".into());
    session
}

#[test]
fn only_an_advertised_current_turn_accepts_literal_stop() {
    let item = running().project(process()).unwrap();
    assert!(feed::matches(&item, &item.revision, "stop", "stop"));
    assert!(!feed::matches(&item, &item.revision, "stop", "stop\n"));
    assert!(!feed::matches(&item, "old", "stop", "stop"));
    assert!(!feed::matches(&item, &item.revision, "follow_up", "stop"));
    let mut legacy = running();
    legacy.action = None;
    let legacy = legacy.project(process()).unwrap();
    assert!(!feed::matches(&legacy, &legacy.revision, "stop", "stop"));
    for state in ["waiting", "finished", "idle", "cancelled", "failed"] {
        let mut session = running();
        session.state = state.into();
        assert!(session.project(process()).is_err());
    }
    for progress in ["asking", "stopping"] {
        let mut session = running();
        session.progress = Some(progress.into());
        assert!(session.project(process()).is_err());
    }
}

#[test]
fn only_bounded_structured_evidence_crosses_the_socket() {
    let mut report = json!({
        "steps":["Edited", "Tests", "PR", "Working"],
        "passed":0, "failed":3,
        "changes":{"files":2, "added":26, "removed":12, "path":"/private/src"},
        "files":[{"name":"File.rs","edited":true,"added":12,"removed":8}],
        "artifact":"https://github.com/a-b/project_1.2/pull/42",
        "output":"private failure text"
    });
    let project = |value| {
        let mut session = running();
        session.evidence = serde_json::from_value(value).ok()?;
        session.project(process()).ok()
    };
    let item = project(report.clone()).unwrap();
    assert!(!serde_json::to_string(&item).unwrap().contains("private"));
    let evidence = item.evidence.unwrap();
    assert_eq!((evidence.passed, evidence.failed), (Some(0), Some(3)));
    assert_eq!(evidence.artifact.unwrap(), report["artifact"]);
    assert_eq!(evidence.files[0].name, "File.rs");
    assert_eq!(evidence.files[0].removed, Some(8));
    let changes = evidence.changes.unwrap();
    assert_eq!((changes.files, changes.added, changes.removed), (2, 26, 12));
    for (key, value) in [
        ("passed", json!(-1)),
        ("failed", json!(null)),
        ("passed", json!(1.5)),
        ("failed", json!(1_000_001)),
        ("changes", json!({"files":0,"added":1,"removed":0})),
        ("changes", json!({"files":1,"added":0,"removed":0})),
        ("changes", json!({"files":1,"added":-1,"removed":2})),
        ("changes", json!({"files":1,"added":1,"removed":1_000_001})),
        (
            "changes",
            json!({"files":10_001,"added":20_000,"removed":0}),
        ),
        ("changes", json!({"files":1,"added":1})),
        ("files", json!([{"name":"a/b.rs","edited":true}])),
        ("files", json!([{"name":".env","edited":false}])),
        ("files", json!([{"name":"API.key","edited":false}])),
        (
            "files",
            json!([{"name":"x.rs","edited":false,"added":1,"removed":0}]),
        ),
        ("files", json!([{"name":"x.rs","edited":true,"removed":0}])),
        (
            "files",
            json!(vec![json!({"name":"x.rs","edited":true}); 25]),
        ),
        ("steps", json!([])),
        ("steps", json!(["Read", "Edited", "Tests", "PR", "Working"])),
        ("steps", json!(["/private/file"])),
        ("steps", json!(["secret"])),
        (
            "artifact",
            json!("https://github.com/user/repo/pull/42?token=secret"),
        ),
    ] {
        let mut invalid = report.clone();
        invalid[key] = value;
        assert!(project(invalid).is_none(), "{key}");
    }
    report["passed"] = json!(null);
    report["failed"] = json!(null);
    report["steps"] = json!(["PR", "Working"]);
    assert!(project(report).unwrap().evidence.unwrap().passed.is_none());
}

#[test]
fn artifact_links_must_already_be_canonical() {
    assert!(feed::valid_artifact("https://github.com/a/.github/pull/1"));
    for url in [
        "http://github.com/user/repo/pull/1",
        "https://github.com@evil.example/user/repo/pull/1",
        "https://github.com.evil.example/user/repo/pull/1",
        "https://github.com:443/user/repo/pull/1",
        "https://github.com/-user/repo/pull/1",
        "https://github.com/a--b/repo/pull/1",
        "https://github.com/user/../pull/1",
        "https://github.com/user/%2e%2e/pull/1",
        "https://github.com/user/repo/pull/0",
        "https://github.com/user/repo/pull/01",
        "https://github.com/user/repo/pull/12345678901",
        "https://github.com/user/repo/pull/1#log",
        "https://github.com/user/repo/pull/1/",
        "https://github.com/user/repo/pull/1\n",
    ] {
        assert!(!feed::valid_artifact(url), "{url}");
    }
}

#[test]
fn no_controls_from_unsupported_or_ambiguous_questions() {
    let mut bad = choice();
    bad.choices[1] = bad.choices[0].clone();
    assert!(bad.project(process()).is_err());
    let mut bad = choice();
    bad.action = Some("approve".into());
    assert!(bad.project(process()).is_err());
    let mut bad = choice();
    bad.project = Some("/private/work".into());
    assert!(bad.project(process()).is_err());
    let mut stale = choice();
    stale.state = "working".into();
    assert!(stale.project(process()).is_err());
}
