//! Read-only projection of the desktop. Never query AX, window titles or document
//! content. The placement inventory contains on-screen windows; processes with
//! no visible windows (including hidden and minimized apps) still appear.

mod icons;

pub(crate) use icons::{app_icon, bundle_icon};

use super::TaskInfo;
#[cfg(test)]
use crate::daemon::inventory::read_settings;
pub(super) use crate::daemon::inventory::{allowed_name, settings};
use crate::daemon::inventory::{revalidate, running_apps, Desktop, Running};
use crate::platform::{macos, workspace};
use crate::safety;
use crate::storage::Settings;
use objc2::{class, msg_send, rc::autoreleasepool, runtime::AnyObject};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Serialize)]
pub(super) struct Snapshot {
    pub(super) apps: Vec<App>,
    windows: Vec<Window>,
    pub(super) displays: Vec<Display>,
    tasks: Vec<TaskInfo>,
    pub(super) truncated: bool,
}

#[derive(Serialize)]
pub(super) struct App {
    pid: u32,
    pub(super) name: String,
    frontmost: bool,
}

#[derive(Serialize)]
struct Window {
    id: u64,
    pid: u32,
    display: usize,
    minimized: bool,
}

#[derive(Serialize)]
pub(super) struct Display {
    id: usize,
    x: i32,
    y: i32,
    scale: f64,
    active: bool,
    width: u32,
    height: u32,
    primary: bool,
}

// Keep the entire JSON projection under 60 KiB even at maximum integer widths.
// Names cannot contain controls, so JSON quoting costs at most twice their bytes.
const MAX_APPS: usize = 256;
const NAME_BYTES: usize = 8 * 1024;
const MAX_WINDOWS: usize = 384;
const MAX_DISPLAYS: usize = 16;
const MAX_TASKS: usize = 16;

/// Resolve “this window” against the actual front app, including non-regular apps.
pub(super) fn foreground_pid(settings: &Settings) -> Result<u32, String> {
    if !workspace::interactive() {
        return Err("Unlock your Mac to access the desktop.".into());
    }
    autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return None;
        }
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return None;
        }
        Running::from_application(app, &settings.excluded_apps)
    })
    .filter(|app| app.allowed)
    .map(|app| app.pid)
    .ok_or_else(|| "The active Mac app is protected or unavailable.".into())
}

fn resolve(apps: &[Running], name: &str) -> Result<u32, String> {
    let mut matches = apps.iter().filter(|a| a.name.eq_ignore_ascii_case(name));
    let Some(app) = matches.next().filter(|a| a.allowed) else {
        return Err("That app is unavailable or protected.".into());
    };
    if matches.next().is_some() {
        return Err("More than one running app has that name.".into());
    }
    Ok(app.pid)
}

/// Resolve against the live, untruncated inventory, never the last phone view.
pub(super) fn unique_app(name: &str) -> Result<u32, String> {
    let excluded = settings()?.excluded_apps;
    let apps = running_apps(&excluded)?;
    let pid = resolve(&apps, name)?;
    revalidate(&excluded)?;
    Ok(pid)
}

/// Spoken status needs either apps or displays, never a window or process scan.
pub(super) fn status(displays: bool) -> Result<Snapshot, String> {
    let excluded = settings()?.excluded_apps;
    let snapshot = if displays {
        project(
            Vec::new(),
            None,
            workspace::displays(),
            Vec::new(),
            Vec::new(),
        )
    } else {
        project(
            running_apps(&excluded)?,
            macos::frontmost_pid(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    };
    revalidate(&excluded)?;
    Ok(snapshot)
}

// A legacy snapshot request never receives extra frames. New clients stage
// bounded attachments until the final snapshot commits their identities.
pub(super) fn frames(
    tasks: Vec<TaskInfo>,
    known: Option<Vec<u32>>,
    players: HashMap<String, String>,
    read_speakers: bool,
) -> Result<Vec<Value>, String> {
    let policy = settings()?;
    let desktop = Desktop::capture(&policy.excluded_apps)?;
    let data = project(
        desktop.apps,
        desktop.frontmost,
        desktop.screens,
        desktop.windows,
        tasks,
    );
    let mut frames = Vec::new();
    if let Some(known) = known {
        for (pid, png) in icons::icons(&data.apps, &known) {
            frames.push(json!({"type":"icon","pid":pid,"image":png}));
        }
        for player in ["Spotify", "Apple Music"] {
            let Some(art) = players.get(player) else {
                continue;
            };
            if !data
                .apps
                .iter()
                .any(|app| app.name == player || (player == "Apple Music" && app.name == "Music"))
            {
                continue;
            }
            if let Some(track) = crate::actions::now_playing(player, &policy, Some(art)) {
                frames.push(json!({"type":"track","track":track}));
            }
        }
    }
    let mut frame = json!({"type":"snapshot","snapshot":data});
    if read_speakers {
        frame["speakers"] = json!(crate::actions::speakers());
    }
    revalidate(&policy.excluded_apps)?;
    frames.push(frame);
    Ok(frames)
}

fn project(
    running: Vec<Running>,
    frontmost: Option<u32>,
    screens: Vec<workspace::Display>,
    visible: Vec<workspace::Window>,
    mut tasks: Vec<TaskInfo>,
) -> Snapshot {
    let mut truncated = screens.len() > MAX_DISPLAYS || tasks.len() > MAX_TASKS;
    tasks.truncate(MAX_TASKS);
    let mut displays: Vec<_> = screens
        .into_iter()
        .take(MAX_DISPLAYS)
        .enumerate()
        .map(|(index, screen)| Display {
            id: index + 1,
            x: (screen.x as f64 / screen.scale).round() as i32,
            y: (screen.y as f64 / screen.scale).round() as i32,
            scale: screen.scale,
            active: false,
            width: screen.width,
            height: screen.height,
            primary: screen.primary,
        })
        .collect();

    let mut apps: Vec<_> = running
        .into_iter()
        .filter(|a| a.allowed)
        .map(|a| App {
            pid: a.pid,
            name: a.name,
            frontmost: Some(a.pid) == frontmost,
        })
        .collect();
    apps.sort_unstable_by(|a, b| {
        (!a.frontmost, &a.name, a.pid).cmp(&(!b.frontmost, &b.name, b.pid))
    });
    let mut bytes = NAME_BYTES;
    let mut remaining = MAX_APPS;
    apps.retain(|a| {
        if remaining == 0 || a.name.len() > bytes {
            truncated = true;
            return false;
        }
        remaining -= 1;
        bytes -= a.name.len();
        true
    });

    // Match both the PID and desktop's canonical process name. A filtered or
    // omitted app must not leave an orphan window (or reveal its window count).
    let owners: HashMap<_, _> = apps
        .iter()
        .map(|a| (a.pid, safety::canonical_name(&a.name).unwrap_or(&a.name)))
        .collect();
    let mut eligible = visible
        .into_iter()
        .filter(|w| owners.get(&w.pid).copied() == Some(w.process_name.as_str()));
    let windows: Vec<_> = eligible
        .by_ref()
        .take(MAX_WINDOWS)
        .map(|w| Window {
            id: w.window_id,
            pid: w.pid,
            display: if w.display < displays.len() {
                w.display + 1
            } else {
                0
            },
            minimized: w.minimized,
        })
        .collect();
    truncated |= eligible.next().is_some();
    // CG lists windows front to back. Never infer the active screen from
    // an excluded process, a minimized window or the primary screen flag.
    if let Some(window) = windows
        .iter()
        .find(|w| Some(w.pid) == frontmost && !w.minimized)
    {
        if window.display != 0 {
            displays[window.display - 1].active = true;
        }
    }
    Snapshot {
        apps,
        windows,
        displays,
        tasks,
        truncated,
    }
}

#[cfg(test)]
mod tests;
