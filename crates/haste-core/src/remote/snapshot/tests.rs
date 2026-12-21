use super::*;
use serde_json::json;

fn screen(primary: bool) -> workspace::Display {
    workspace::Display {
        x: 0,
        y: 0,
        width: 2560,
        height: 1440,
        scale: 2.0,
        primary,
    }
}

fn window(id: u64, pid: u32, process: &str, display: usize) -> workspace::Window {
    workspace::Window {
        window_id: id,
        pid,
        process_name: process.into(),
        display,
        minimized: false,
    }
}

#[test]
fn unreadable_policy_never_falls_back_to_a_less_restrictive_default() {
    use std::io::ErrorKind;
    let bytes = br#"{"excluded_apps":["Calendar"]}"#.to_vec();
    assert!(read_settings(Ok(bytes)).unwrap().is_excluded("Calendar"));
    assert!(read_settings(Ok(br#"{"excluded_apps":false}"#.to_vec())).is_err());
    assert!(read_settings(Err(ErrorKind::PermissionDenied.into())).is_err());
    assert!(read_settings(Err(ErrorKind::NotFound.into()))
        .unwrap()
        .is_excluded("1Password"));
}

#[test]
fn private_apps_and_their_windows_do_not_leak_even_when_frontmost() {
    let excluded = [
        "chrome.exe".into(),
        "Apple Music".into(),
        "com.local.vault".into(),
    ];
    let apps = vec![
        Running::new(1, "Google Chrome".into(), None, &excluded),
        Running::new(2, "SecurityAgent".into(), None, &excluded),
        Running::new(3, "Music".into(), Some("com.apple.Music"), &excluded),
        Running::new(4, "Notes".into(), Some("com.local.vault"), &excluded),
        Running::new(5, "Brave Browser".into(), None, &excluded),
        Running::new(6, "Calendar".into(), None, &excluded),
    ];
    let windows = vec![
        window(10, 1, "chrome", 0),
        window(20, 2, "SecurityAgent", 0),
        window(30, 3, "Music", 0),
        window(40, 4, "Notes", 0),
        window(50, 5, "brave", 1),
        window(51, 5, "brave", usize::MAX),
        window(60, 6, "Unrelated", 0), // PID reused between the two reads
        window(70, 7, "Helper", 0),
    ];
    let snapshot = project(
        apps,
        Some(1),
        vec![screen(false), screen(true)],
        windows,
        vec![],
    );
    let value = serde_json::to_value(snapshot).unwrap();
    assert_eq!(
        value["apps"],
        json!([
            {"pid": 5, "name": "Brave Browser", "frontmost": false},
            {"pid": 6, "name": "Calendar", "frontmost": false}
        ])
    );
    assert_eq!(
        value["windows"],
        json!([
            {"id": 50, "pid": 5, "display": 2, "minimized": false},
            {"id": 51, "pid": 5, "display": 0, "minimized": false}
        ])
    );
    assert_eq!(value["displays"][1]["id"], 2);
    assert_eq!(value["displays"][1]["primary"], true);
    assert!(value["displays"]
        .as_array()
        .unwrap()
        .iter()
        .all(|d| d["active"] == false));
    assert_eq!(value["truncated"], false);
}

#[test]
fn commands_require_one_exact_running_name_even_with_a_hidden_duplicate() {
    let mut apps = vec![Running::new(10, "Editor".into(), None, &[])];
    assert_eq!(resolve(&apps, "editor").unwrap(), 10);
    assert!(resolve(&apps, "Edit").is_err());
    apps.push(Running::new(11, "EDITOR".into(), None, &[]));
    assert!(resolve(&apps, "Editor").is_err());
    apps[1] = Running::new(11, "Editor".into(), Some("vault"), &["vault".into()]);
    assert!(resolve(&apps, "editor").is_err());
    assert!(resolve(&apps[1..], "editor").is_err());
}

#[test]
fn oversized_names_are_omitted_whole_with_their_windows() {
    let apps = vec![
        Running::new(1, "Z".repeat(NAME_BYTES - 1), None, &[]),
        Running::new(2, "Aé".into(), None, &[]),
        Running::new(3, "B".into(), None, &[]),
    ];
    let snapshot = project(apps, Some(1), vec![], vec![window(5, 2, "Aé", 0)], vec![]);
    assert!(snapshot.truncated);
    assert!(snapshot.windows.is_empty());
    assert_eq!(snapshot.apps.len(), 2);
    assert_eq!(snapshot.apps[0].pid, 1);
    assert!(snapshot.apps[0].frontmost);
    assert_eq!(snapshot.apps[1].name, "B");
}

#[test]
fn active_screen_tracks_the_front_window_in_mixed_scale_coordinates() {
    let snapshot = project(
        vec![Running::new(1, "Editor".into(), None, &[])],
        Some(1),
        vec![
            workspace::Display {
                x: -2560,
                y: -80,
                ..screen(false)
            },
            workspace::Display {
                scale: 1.0,
                ..screen(true)
            },
        ],
        vec![window(5, 1, "Editor", 0), window(6, 1, "Editor", 1)],
        vec![],
    );
    let left = &snapshot.displays[0];
    assert_eq!((left.x, left.y), (-1280, -40));
    assert!(left.active && !snapshot.displays[1].active);
}

#[test]
fn maximum_rows_and_json_escaping_fit_in_the_transport() {
    let name = format!("A{}", "\"".repeat(NAME_BYTES / MAX_APPS - 1));
    let apps = (0..=MAX_APPS)
        .map(|n| Running::new(u32::MAX - n as u32, name.clone(), None, &[]))
        .collect();
    let screens = vec![
        workspace::Display {
            width: u32::MAX,
            height: u32::MAX,
            ..screen(false)
        };
        MAX_DISPLAYS + 1
    ];
    let windows = (0..=MAX_WINDOWS)
        .map(|n| window(u64::MAX - n as u64, u32::MAX - 1, &name, MAX_DISPLAYS - 1))
        .collect();
    let tasks = (0..=MAX_TASKS)
        .map(|n| TaskInfo {
            id: u64::MAX - n as u64,
            state: "approval",
            selected: false,
        })
        .collect();
    let snapshot = project(apps, None, screens, windows, tasks);
    assert!(snapshot.truncated);
    assert_eq!(snapshot.apps.len(), MAX_APPS);
    assert_eq!(snapshot.windows.len(), MAX_WINDOWS);
    assert_eq!(snapshot.displays.len(), MAX_DISPLAYS);
    assert_eq!(snapshot.tasks.len(), MAX_TASKS);
    assert!(serde_json::to_vec(&snapshot).unwrap().len() < 60 * 1024);
}
