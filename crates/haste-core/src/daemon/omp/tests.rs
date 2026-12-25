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
