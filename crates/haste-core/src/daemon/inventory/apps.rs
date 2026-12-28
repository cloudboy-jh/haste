//! NSWorkspace is also the cheap app-only source for voice and phone actions.

use super::process::{self, Records};
use crate::platform::workspace;
use crate::safety;
use crate::storage::Settings;
#[cfg(target_os = "macos")]
use crate::platform::macos;
#[cfg(target_os = "macos")]
use objc2::{class, msg_send, rc::autoreleasepool, runtime::AnyObject};
#[cfg(target_os = "macos")]
use std::ffi::CStr;

pub(crate) fn settings() -> Result<Settings, String> {
    if !workspace::interactive() {
        return Err(if cfg!(windows) {
            "Unlock this PC to access the desktop."
        } else {
            "Unlock your Mac to access the desktop."
        }
        .into());
    }
    read_settings(std::fs::read(Settings::path()))
}

// A new installation has no settings file. A damaged or unreadable one must
// not silently replace the user's exclusions or approval policy with defaults.
pub(crate) fn read_settings(file: std::io::Result<Vec<u8>>) -> Result<Settings, String> {
    const ERROR: &str = if cfg!(windows) {
        "Could not verify this PC's privacy settings."
    } else {
        "Could not verify the Mac's privacy settings."
    };
    match file {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| ERROR.into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(_) => Err(ERROR.into()),
    }
}

// Discard the whole result on a lock, user switch or policy change mid-read.
pub(crate) fn revalidate(excluded: &[String]) -> Result<(), String> {
    if settings()?.excluded_apps != excluded {
        return Err(if cfg!(windows) {
            "App exclusions changed. Refresh to try again."
        } else {
            "Mac app exclusions changed. Refresh to try again."
        }
        .into());
    }
    Ok(())
}

pub(crate) fn allowed_name(name: &str, excluded: &[String]) -> bool {
    const MUSIC: [&str; 3] = ["Music", "Apple Music", "AppleMusic"];
    let permitted = |s: &str| safety::check_app(s, excluded).is_ok();
    if MUSIC.iter().any(|alias| alias.eq_ignore_ascii_case(name)) {
        return MUSIC.into_iter().all(permitted);
    }
    !name.chars().any(char::is_control) && permitted(name)
}

pub(crate) fn allowed_app(name: &str, bundle: Option<&str>, excluded: &[String]) -> bool {
    allowed_name(name, excluded) && bundle.is_none_or(|id| allowed_name(id, excluded))
}

// An excluded instance still counts against live name uniqueness. Never serialize this type.
pub(crate) struct Running {
    pub(crate) pid: u32,
    pub(crate) name: String,
    pub(crate) allowed: bool,
}

impl Running {
    pub(crate) fn new(pid: u32, name: String, bundle: Option<&str>, excluded: &[String]) -> Self {
        let allowed = allowed_app(&name, bundle, excluded);
        Self { pid, name, allowed }
    }

    // The caller holds a live NSRunningApplication in an autorelease pool.
    #[cfg(target_os = "macos")]
    pub(crate) unsafe fn from_application(
        app: *mut AnyObject,
        excluded: &[String],
    ) -> Option<Self> {
        Self::read(app, excluded, None)
    }

    #[cfg(target_os = "macos")]
    unsafe fn read(
        app: *mut AnyObject,
        excluded: &[String],
        records: Option<&mut Records>,
    ) -> Option<Self> {
        let pid: libc::pid_t = msg_send![app, processIdentifier];
        let pid = u32::try_from(pid).ok()?;
        // Withhold this PID and its descendants unless we can verify the
        // application, including non-regular apps with bundle-ID exclusions.
        let record = if let Some(table) = records {
            let record = table.get_mut(&pid)?;
            record.app_allowed = Some(false);
            Some(record)
        } else {
            None
        };
        let stamp = process::stamp(pid)?;
        let path = macos::executable_path(pid)?;
        let name = path
            .split('/')
            .find_map(|part| part.strip_suffix(".app"))
            .unwrap_or_else(|| process::executable(&path));
        let bundle: *mut AnyObject = msg_send![app, bundleIdentifier];
        let id = if bundle.is_null() {
            None
        } else {
            let value: *const libc::c_char = msg_send![bundle, UTF8String];
            if value.is_null() {
                return None;
            }
            Some(CStr::from_ptr(value).to_str().ok()?)
        };
        let terminated: bool = msg_send![app, isTerminated];
        if terminated || process::stamp(pid)? != stamp {
            return None;
        }
        let mut running = Self::new(pid, name.to_owned(), id, excluded);
        running.allowed &= process::allowed_path(&path, excluded);
        if let Some(record) = record {
            record.app_allowed = Some(running.allowed && record.matches(Some(stamp), Some(&path)));
        }
        Some(running)
    }
}

#[cfg(target_os = "macos")]
pub(super) fn enumerate(
    excluded: &[String],
    mut records: Option<&mut Records>,
) -> Result<Vec<Running>, String> {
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
            let regular = policy == 0; // NSApplicationActivationPolicyRegular
            if !regular && records.is_none() {
                continue;
            }
            let Some(candidate) = Running::read(app, excluded, records.as_deref_mut()) else {
                continue;
            };
            if regular && candidate.pid != std::process::id() {
                running.push(candidate);
            }
        }
        Ok(running)
    })
}

#[cfg(windows)]
pub(super) fn enumerate(
    excluded: &[String],
    mut records: Option<&mut Records>,
) -> Result<Vec<Running>, String> {
    if !workspace::interactive() {
        return Err("Unlock this PC to access the desktop.".into());
    }
    let windows = workspace::windows();
    let mut seen = std::collections::BTreeSet::new();
    let mut running = Vec::new();
    for window in &windows {
        if window.pid == 0 || window.pid == std::process::id() || !seen.insert(window.pid) {
            continue;
        }
        let Some(path) = process::image_path(window.pid) else {
            if let Some(table) = records.as_mut() {
                if let Some(record) = table.get_mut(&window.pid) {
                    record.app_allowed = Some(false);
                }
            }
            continue;
        };
        let name = window.process_name.clone();
        let allowed = allowed_app(&name, None, excluded) && process::allowed_path(&path, excluded);
        if let Some(table) = records.as_mut() {
            let Some(record) = table.get_mut(&window.pid) else {
                continue;
            };
            record.app_allowed = Some(false);
            let stamp = process::stamp(window.pid);
            record.app_allowed = Some(
                allowed && stamp.is_some_and(|stamp| record.matches(Some(stamp), Some(&path))),
            );
        }
        if allowed {
            running.push(Running::new(window.pid, name, None, excluded));
        }
    }
    Ok(running)
}

#[cfg(windows)]
fn frontmost() -> Option<u32> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    (pid != 0).then_some(pid)
}

#[cfg(target_os = "macos")]
fn front_pid() -> Option<u32> {
    macos::frontmost_pid()
}

#[cfg(windows)]
fn front_pid() -> Option<u32> {
    frontmost()
}

pub(crate) fn running_apps(excluded: &[String]) -> Result<Vec<Running>, String> {
    enumerate(excluded, None)
}

/// Only verified, permitted identities leave this snapshot. No windows or process table.
pub(crate) fn permitted_apps() -> Result<impl Iterator<Item = (u32, String)>, String> {
    let excluded = settings()?.excluded_apps;
    let apps = running_apps(&excluded)?;
    revalidate(&excluded)?;
    Ok(apps
        .into_iter()
        .filter(|app| app.allowed && app.pid != 0)
        .map(|app| (app.pid, app.name)))
}

pub(crate) fn app_names() -> Result<Vec<String>, String> {
    Ok(permitted_apps()?.map(|(_, name)| name).collect())
}

pub(crate) struct Desktop {
    pub(crate) apps: Vec<Running>,
    pub(crate) frontmost: Option<u32>,
    pub(crate) screens: Vec<workspace::Display>,
    pub(crate) windows: Vec<workspace::Window>,
}

impl Desktop {
    pub(crate) fn capture(excluded: &[String]) -> Result<Self, String> {
        Self::read(excluded, None)
    }

    pub(super) fn read(excluded: &[String], records: Option<&mut Records>) -> Result<Self, String> {
        let apps = enumerate(excluded, records)?;
        let mut screens = Vec::new();
        let windows = workspace::window_snapshot(None, Some(&mut screens));
        Ok(Self {
            apps,
            frontmost: front_pid(),
            screens,
            windows,
        })
    }
}
