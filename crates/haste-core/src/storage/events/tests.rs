use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "haste-stats-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn store(&self) -> Store {
        Store::new(self.0.clone())
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tabs(strategy: &str, requested: u32, completed: u32, code: &str) -> Attempt {
    Attempt {
        action: "browser_tabs".into(),
        strategy: strategy.into(),
        requested,
        completed,
        ms: 20,
        code: code.into(),
    }
}

fn task(report: &Report, ok: bool) -> Event<'_> {
    Event::Task {
        app: Some("brave.exe".into()),
        ok,
        learn: true,
        report: Cow::Borrowed(report),
    }
}

#[test]
fn sanitized_at_rest_and_on_export() {
    let dir = TestDir::new();
    let settings = Settings::default();
    let store = dir.store();
    let report = Report {
        attempts: vec![Attempt {
            action: "private_identifier".into(),
            strategy: "private@example.org".into(),
            code: "failed: https://example.org/private".into(),
            ..Attempt::default()
        }],
        ..Report::default()
    };
    let app = application(r"C:\Users\Private\Brave.EXE", &settings);
    assert_eq!(app.as_deref(), Some("brave.exe"));
    assert_eq!(application("Private document - Brave", &settings), None);
    assert_eq!(
        application("https://private.example/app.exe", &settings),
        None
    );
    assert_eq!(application("1Password.exe", &settings), None);
    store
        .append(
            &settings,
            Event::Task {
                app,
                ok: false,
                learn: true,
                report: Cow::Borrowed(&report),
            },
        )
        .unwrap();
    let disk = fs::read_to_string(dir.0.join("events.jsonl")).unwrap();
    let export = serde_json::to_string(&store.load(&settings).unwrap()).unwrap();
    for text in [disk, export] {
        assert!(!text.to_ascii_lowercase().contains("private"));
        assert!(text.contains("brave.exe"));
        assert!(text.contains(r#""code":"error""#));
    }
}

#[test]
fn partial_work_counts_only_completed_units_without_claiming_success_or_full_cost() {
    let success = Report {
        attempts: vec![tabs("extension", 3, 3, "ok")],
        ..Report::default()
    };
    let partial = Report {
        attempts: vec![
            tabs("cdp", 5, 0, "unavailable"),
            tabs("extension", 5, 2, "partial"),
        ],
        model_calls: 1,
        input_tokens: 35,
        output_tokens: 8,
        cost: Some(0.5),
        local_calls: 0,
    };
    let unknown = Report {
        model_calls: 1,
        ..Report::default()
    };
    let mut entries = vec![
        Entry {
            at_ms: 1,
            event: task(&success, true),
        },
        Entry {
            at_ms: 2,
            event: task(&partial, false),
        },
        Entry {
            at_ms: 3,
            event: Event::Dictation {
                words: 11,
                ms: 1234,
            },
        },
    ];
    let profile = aggregate(&entries);
    assert_eq!(
        (
            profile.tasks,
            profile.local_tasks,
            profile.actions,
            profile.successes
        ),
        (2, 1, 5, 1)
    );
    assert_eq!((profile.dictations, profile.words), (1, 11));
    assert_eq!(
        (
            profile.model_calls,
            profile.input_tokens,
            profile.output_tokens,
            profile.cost
        ),
        (1, 35, 8, Some(0.5))
    );
    assert_eq!(profile.apps, vec![("brave".into(), 2, 1)]);
    entries.push(Entry {
        at_ms: 4,
        event: task(&unknown, false),
    });
    assert_eq!(aggregate(&entries).cost, None);
}

#[test]
fn local_planning_is_not_charged_at_cloud_rates_or_confused_with_free_cloud_calls() {
    let settings = Settings {
        input_price: 2.0,
        output_price: 4.0,
        ..Settings::default()
    };
    let mut report = Report::default();
    let mut local = report.start_local_call();
    local.update(
        &mut report,
        Usage {
            input_tokens: Some(16),
            output_tokens: Some(2),
            cost: None,
        },
        &settings,
    );
    let stats = aggregate(&[Entry {
        at_ms: 1,
        event: task(&report, true),
    }]);
    assert_eq!(
        (
            stats.local_tasks,
            stats.model_calls,
            stats.input_tokens,
            stats.output_tokens,
            stats.cost
        ),
        (1, 1, 16, 2, Some(0.0))
    );
    let mut cloud = report.start_call();
    cloud.update(
        &mut report,
        Usage {
            cost: Some(0.0),
            ..Usage::default()
        },
        &settings,
    );
    let stats = aggregate(&[Entry {
        at_ms: 1,
        event: task(&report, true),
    }]);
    assert_eq!(
        (stats.local_tasks, stats.model_calls, stats.cost),
        (0, 2, Some(0.0))
    );
}

#[test]
fn preference_is_scoped_and_superseded_by_failure_not_partial_retries() {
    let good = Report {
        attempts: vec![tabs("cdp", 3, 3, "ok")],
        ..Report::default()
    };
    let bad = Report {
        attempts: vec![tabs("extension", 4, 1, "ok")],
        ..Report::default()
    };
    let mut entries = vec![
        Entry {
            at_ms: 1,
            event: task(&good, true),
        },
        Entry {
            at_ms: 2,
            event: task(&bad, true),
        },
    ];
    assert_eq!(preference(&entries, "brave", "browser_tabs"), Some("cdp"));
    assert_eq!(preference(&entries, "chrome", "browser_tabs"), None);
    assert_eq!(preference(&entries, "brave", "launch_app"), None);
    entries.push(Entry {
        at_ms: 3,
        event: task(&good, false),
    });
    assert_eq!(preference(&entries, "brave", "browser_tabs"), None);
    entries.push(Entry {
        at_ms: 4,
        event: Event::Task {
            app: Some("brave.exe".into()),
            ok: true,
            learn: false,
            report: Cow::Borrowed(&good),
        },
    });
    assert_eq!(preference(&entries, "brave", "browser_tabs"), None);
}

#[test]
fn retention_repairs_interrupted_tail_and_clear_removes_spare_copy() {
    let dir = TestDir::new();
    let store = dir.store();
    let path = dir.0.join("events.jsonl");
    let mut settings = Settings {
        statistics: false,
        retention_days: 1,
        ..Settings::default()
    };
    let event = || Event::Dictation { words: 7, ms: 100 };
    store.append(&settings, event()).unwrap();
    assert!(!path.exists());
    let old = serde_json::to_string(&Entry {
        at_ms: 1,
        event: event(),
    })
    .unwrap();
    fs::write(&path, format!("{old}\n{{\"at_ms\":")).unwrap();
    settings.statistics = true;
    store.append(&settings, event()).unwrap();
    assert_eq!(aggregate(&store.load(&settings).unwrap()).words, 7);
    assert!(!fs::read_to_string(&path).unwrap().contains(&old));
    fs::write(path.with_extension("tmp"), &old).unwrap();
    store.clear().unwrap();
    assert!(!path.exists() && !path.with_extension("tmp").exists());
    store.append(&settings, event()).unwrap();
    settings.retention_days = 0;
    assert!(store.load(&settings).unwrap().is_empty());
    assert!(!path.exists());
}

#[test]
fn trace_storage_redacts_attempts_and_honors_retention_without_counting_an_extra_task() {
    use crate::trace::{Request, Source, Status, Verification};
    let dir = TestDir::new();
    let mut request = Request::new(std::time::Instant::now(), Source::Pill);
    request.trace.report.attempts.push(Attempt {
        action: "private page".into(),
        strategy: "private tool".into(),
        code: "private error".into(),
        ..Default::default()
    });
    let trace = request.complete(Status::Failed, Verification::Unconfirmed);
    let mut settings = Settings {
        statistics: false,
        ..Settings::default()
    };
    dir.store()
        .append(&settings, Event::Trace(trace.clone()))
        .unwrap();
    assert!(dir.store().load(&settings).unwrap().is_empty());
    settings.statistics = true;
    dir.store()
        .append(&settings, Event::Dictation { words: 2, ms: 3 })
        .unwrap();
    dir.store().append(&settings, Event::Trace(trace)).unwrap();
    let entries = dir.store().load(&settings).unwrap();
    assert_eq!(entries.len(), 2);
    assert!(!fs::read_to_string(dir.0.join("events.jsonl"))
        .unwrap()
        .contains("private"));
    let stats = aggregate(&entries);
    assert_eq!((stats.tasks, stats.words, stats.dictations), (0, 2, 1));
    settings.retention_days = 0;
    assert!(dir.store().load(&settings).unwrap().is_empty());
}

#[test]
fn concurrent_writers_and_readers_keep_every_complete_record() {
    let dir = TestDir::new();
    let settings = Settings {
        statistics: true,
        retention_days: 1,
        ..Settings::default()
    };
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let store = dir.store();
                for i in 1..=8 {
                    store
                        .append(&settings, Event::Dictation { words: i, ms: 1 })
                        .unwrap();
                    let _ = store.load(&settings).unwrap();
                }
            });
        }
    });
    let entries = dir.store().load(&settings).unwrap();
    let stats = aggregate(&entries);
    assert_eq!((stats.dictations, stats.words), (32, 144));
}

#[test]
fn byte_cap_keeps_the_newest_complete_records() {
    use std::io::{Seek, SeekFrom, Write};
    let dir = TestDir::new();
    let path = dir.0.join("events.jsonl");
    let settings = Settings {
        statistics: true,
        retention_days: 1,
        ..Settings::default()
    };
    let mut file = fs::File::create(&path).unwrap();
    file.seek(SeekFrom::Start(store::MAX_BYTES)).unwrap();
    let tail = Entry {
        at_ms: crate::storage::now_unix_ms(),
        event: Event::Dictation { words: 3, ms: 1 },
    };
    writeln!(file, "\n{}", serde_json::to_string(&tail).unwrap()).unwrap();
    drop(file);
    let store = dir.store();
    store
        .append(&settings, Event::Dictation { words: 4, ms: 1 })
        .unwrap();
    assert!(path.metadata().unwrap().len() <= store::MAX_BYTES);
    let stats = aggregate(&store.load(&settings).unwrap());
    assert_eq!((stats.dictations, stats.words), (2, 7));
}
