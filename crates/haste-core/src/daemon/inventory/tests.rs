use super::process::{Record, Records, Stamp};
use super::*;
use crate::platform::workspace;

fn record(path: &str, parent: u32, started_us: u64) -> Record {
    Record {
        path: path.into(),
        stamp: Stamp {
            started_us,
            parent,
            tty: false,
        },
        app_allowed: None,
    }
}

fn desktop() -> Desktop {
    Desktop {
        apps: vec![Running::new(10, "Compi".into(), None, &[])],
        frontmost: Some(10),
        screens: vec![],
        windows: vec![workspace::Window {
            pid: 10,
            window_id: 8,
            display: 0,
            minimized: false,
            process_name: "compi".into(),
        }],
    }
}

#[test]
fn recycled_pid_or_exec_drops_the_app_windows_and_child_observations() {
    let path = "/Applications/Compi.app/Contents/MacOS/Compi";
    let mut app = record(path, 1, 100);
    app.app_allowed = Some(true);
    let mut records = Records::from([(10, app), (11, record("/private/tools/omp", 10, 200))]);
    let snapshot = Inventory::project(Uuid::nil(), &records, desktop(), vec![]);
    assert_eq!(snapshot.windows[0].process, snapshot.apps[0].process);
    assert_eq!(snapshot.agents[0].process, snapshot.processes[1].id);
    assert!(!serde_json::to_string(&snapshot)
        .unwrap()
        .contains("/private"));

    let new = Stamp {
        started_us: 300,
        ..records[&10].stamp
    };
    assert!(!records[&10].matches(Some(records[&10].stamp), Some("/bin/sh")));
    records.retain(|&pid, r| pid != 10 || r.matches(Some(new), Some(path)));
    let stale = Inventory::project(Uuid::nil(), &records, desktop(), vec![]);
    assert!(stale.apps.is_empty() && stale.windows.is_empty());
    assert!(stale.processes.is_empty() && stale.terminals.is_empty() && stale.agents.is_empty());
}

#[cfg(windows)]
#[test]
fn an_opted_in_terminal_cannot_bypass_a_live_excluded_or_replaced_parent() {
    let pid = std::process::id();
    let agent = record("omp.exe", pid, 200);
    let mut records = Records::new();
    assert!(!agent.permitted_extension(&records));
    let mut parent = record("terminal.exe", 1, 100);
    parent.app_allowed = Some(false);
    records.insert(pid, parent);
    assert!(!agent.permitted_extension(&records));
    records.get_mut(&pid).unwrap().app_allowed = Some(true);
    assert!(agent.permitted_extension(&records));
    records.get_mut(&pid).unwrap().stamp.started_us = 300;
    assert!(!agent.permitted_extension(&records));
}

#[test]
fn a_replacement_parent_cannot_adopt_an_old_agent_or_its_identity() {
    let mut records = Records::from([
        (10, record("/bin/zsh", 1, 100)),
        (11, record("/bin/omp", 10, 200)),
    ]);
    let before = Inventory::project(Uuid::nil(), &records, desktop(), vec![]);
    let reboot = Inventory::project(Uuid::from_u128(42), &records, desktop(), vec![]);
    assert_ne!(before.agents[0].process, reboot.agents[0].process);
    records.get_mut(&10).unwrap().stamp.started_us = 300;
    let after = Inventory::project(Uuid::nil(), &records, desktop(), vec![]);
    assert_ne!(before.processes[0].id, after.processes[0].id);
    assert!(after.agents.is_empty());
}

#[test]
fn bundle_and_executable_exclusions_apply_before_classification() {
    let excluded = [
        "com.example.private".into(),
        "Chrome".into(),
        "Claude Code".into(),
    ];
    assert!(!allowed_app(
        "Editor",
        Some("com.example.private"),
        &excluded
    ));
    assert!(!allowed_app("Apple Music", None, &["Music".into()]));
    assert!(!process::allowed_path(
        "/Applications/Google Chrome.app/Contents/Frameworks/Helper.app/Contents/MacOS/helper",
        &excluded,
    ));
    assert!(!process::allowed_path("/opt/bin/claude", &excluded));
    let records = Records::from([
        (
            10,
            record("/Applications/Compi.app/Contents/MacOS/Compi", 1, 100),
        ),
        (11, record("/bin/omp", 10, 200)),
        (12, record("/bin/bun", 1, 300)),
    ]);
    let result = Inventory::project(Uuid::nil(), &records, desktop(), vec![]);
    assert!(result.apps.is_empty() && result.windows.is_empty());
    assert!(result.agents.is_empty() && result.terminals.is_empty());
    assert_eq!(result.processes[0].executable, "bun");
}
