//! Read-only projection of the desktop. Never query AX, window titles or document
//! content. The placement inventory contains on-screen windows; processes with
//! no visible windows (including hidden and minimized apps) still appear.

mod icons;

use super::TaskInfo;
use crate::platform::{macos, workspace};
use crate::safety;
use crate::storage::Settings;
use objc2::{class, msg_send, rc::autoreleasepool, runtime::AnyObject};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::CStr;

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

// An excluded instance must still count against uniqueness, but never go on the wire.
struct Running {
    pid: u32,
    name: String,
    allowed: bool,
}

pub(super) fn allowed_name(name: &str, excluded: &[String]) -> bool {
    let permitted = |s: &str| safety::check_app(s, excluded).is_ok();
    !name.chars().any(char::is_control)
        && permitted(name)
        && (!name.eq_ignore_ascii_case("Music")
            || (permitted("Apple Music") && permitted("AppleMusic")))
}

impl Running {
    fn new(pid: u32, name: String, bundle: Option<&str>, excluded: &[String]) -> Self {
        let allowed = allowed_name(&name, excluded)
            && bundle.is_none_or(|id| safety::check_app(id, excluded).is_ok());
        Self { pid, name, allowed }
    }

    // The caller holds a live NSRunningApplication in an autorelease pool.
    unsafe fn from_application(app: *mut AnyObject, excluded: &[String]) -> Option<Self> {
        let pid: libc::pid_t = msg_send![app, processIdentifier];
        let terminated: bool = msg_send![app, isTerminated];
        if pid <= 0 || terminated {
            return None;
        }
        let pid = pid as u32;
        let name = macos::raw_app_name(pid)?;
        let bundle: *mut AnyObject = msg_send![app, bundleIdentifier];
        // The NSString owns these bytes. Use them only inside this pool.
        let id = if bundle.is_null() {
            None
        } else {
            let value: *const libc::c_char = msg_send![bundle, UTF8String];
            if value.is_null() {
                return None;
            }
            Some(CStr::from_ptr(value).to_str().ok()?)
        };
        Some(Self::new(pid, name, id, excluded))
    }
}

pub(super) fn settings() -> Result<Settings, String> {
    if !workspace::interactive() {
        return Err("Unlock your Mac to access the desktop.".into());
    }
    read_settings(std::fs::read(Settings::path()))
}

// A new installation has no settings file. A damaged or unreadable one must
// not silently replace the user's exclusions or approval policy with defaults.
fn read_settings(file: std::io::Result<Vec<u8>>) -> Result<Settings, String> {
    const ERROR: &str = "Could not verify the Mac's privacy settings.";
    match file {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| ERROR.into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(_) => Err(ERROR.into()),
    }
}

// Discard the whole result on a lock, user switch or policy change mid-read.
fn revalidate(excluded: &[String]) -> Result<(), String> {
    if settings()?.excluded_apps != excluded {
        return Err("Mac app exclusions changed. Refresh to try again.".into());
    }
    Ok(())
}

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

fn running_apps(excluded: &[String]) -> Result<Vec<Running>, String> {
    autoreleasepool(|_| unsafe {
        const ERROR: &str = "Could not read running Mac apps.";
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return Err(ERROR.into());
        }
        let apps: *mut AnyObject = msg_send![workspace, runningApplications];
        if apps.is_null() {
            return Err(ERROR.into());
        }
        let mut running = Vec::new();
        let count: usize = msg_send![apps, count];
        for index in 0..count {
            let app: *mut AnyObject = msg_send![apps, objectAtIndex: index];
            let policy: isize = msg_send![app, activationPolicy];
            if policy != 0 {
                continue; // NSApplicationActivationPolicyRegular only, not helpers or agents.
            }
            if let Some(candidate) = Running::from_application(app, excluded) {
                if candidate.pid != std::process::id() {
                    running.push(candidate);
                }
            }
        }
        Ok(running)
    })
}

/// Names of permitted running apps, without reading windows or displays.
pub(crate) fn app_names() -> Result<Vec<String>, String> {
    let excluded = settings()?.excluded_apps;
    let apps = running_apps(&excluded)?;
    revalidate(&excluded)?;
    Ok(apps
        .into_iter()
        .filter(|app| app.allowed)
        .map(|app| app.name)
        .collect())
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

fn inventory(tasks: Vec<TaskInfo>, settings: &Settings) -> Result<Snapshot, String> {
    let apps = running_apps(&settings.excluded_apps)?;
    let mut screens = Vec::new();
    let windows = workspace::window_snapshot(None, Some(&mut screens));
    Ok(project(
        apps,
        macos::frontmost_pid(),
        screens,
        windows,
        tasks,
    ))
}

pub(super) fn capture(tasks: Vec<TaskInfo>) -> Result<Snapshot, String> {
    let policy = settings()?;
    let snapshot = inventory(tasks, &policy)?;
    revalidate(&policy.excluded_apps)?;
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
    let data = inventory(tasks, &policy)?;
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
