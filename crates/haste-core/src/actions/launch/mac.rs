//! Index app bundles without opening them, following symlinks or inspecting
//! window content. A discovered name is not authority to start the bundle.

use super::index::{App, Index};
use super::{unsafe_start, Error, Result};
use crate::platform::macos;
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

fn scan_dir(index: &mut Index, dir: &Path, depth: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir())
            || entry.file_name().as_bytes().starts_with(b".")
        {
            continue;
        }
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "app") {
            index.add_bundle(path, true);
        } else if depth > 0 {
            scan_dir(index, &path, depth - 1);
        }
    }
}

// Include ordinary running apps outside Applications, e.g. a portable app.
// Read only the bundle URL. Helpers must not become separate launch targets.
fn running_bundles(mut visit: impl FnMut(u32, &Path)) {
    autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return;
        }
        let apps: *mut AnyObject = msg_send![workspace, runningApplications];
        if apps.is_null() {
            return;
        }
        let count: usize = msg_send![apps, count];
        for i in 0..count {
            let app: *mut AnyObject = msg_send![apps, objectAtIndex: i];
            let policy: isize = msg_send![app, activationPolicy];
            if policy != 0 {
                continue;
            }
            let url: *mut AnyObject = msg_send![app, bundleURL];
            if url.is_null() {
                continue;
            }
            let path: *const libc::c_char = msg_send![url, fileSystemRepresentation];
            if !path.is_null() {
                let path = Path::new(OsStr::from_bytes(CStr::from_ptr(path).to_bytes()));
                if path.is_absolute() && path.extension().is_some_and(|e| e == "app") {
                    let pid: libc::pid_t = msg_send![app, processIdentifier];
                    if pid > 0 {
                        visit(pid as u32, path);
                    }
                }
            }
        }
    });
}

fn scan() -> Index {
    let mut index = Index::default();
    for dir in ["/Applications", "/System/Applications"] {
        scan_dir(&mut index, Path::new(dir), 2);
    }
    if let Some(home) = std::env::var_os("HOME") {
        scan_dir(&mut index, &PathBuf::from(home).join("Applications"), 2);
    }
    running_bundles(|_, path| index.add_bundle(path.to_owned(), false));
    index
}

pub(super) fn catalog<T>(read: impl FnOnce(&Index) -> T) -> T {
    static CACHE: Mutex<Option<(Instant, Index)>> = Mutex::new(None);
    let mut state = CACHE.lock().unwrap();
    if let Some((time, index)) = state.as_ref() {
        if time.elapsed() < Duration::from_secs(5) {
            return read(index);
        }
    }
    let (_, index) = state.insert((Instant::now(), scan()));
    read(index)
}

pub(super) fn window_target(index: &Index, name: &str) -> Result<String> {
    let key = index.resolve_target(name, true)?;
    Ok(macos::canonical_app_name(&index.target(&key)?.display))
}

fn owns_bundle(pid: u32, bundle: &Path) -> bool {
    macos::executable_path(pid).is_some_and(|path| {
        Path::new(&path).parent() == Some(bundle.join("Contents/MacOS").as_path())
    })
}

fn running(app: &App) -> Result<Option<u32>> {
    let mut found = None;
    let mut conflict = false;
    running_bundles(|pid, path| {
        if path == app.path {
            if pid == std::process::id() || found.replace(pid).is_some() || !owns_bundle(pid, path)
            {
                conflict = true;
            }
        } else if path
            .file_stem()
            .and_then(OsStr::to_str)
            .is_some_and(|label| label.eq_ignore_ascii_case(&app.display))
        {
            conflict = true;
        }
    });
    if conflict {
        return Err(Error::new(
            "ambiguous: I couldn't verify a unique running app.",
        ));
    }
    Ok(found)
}

pub(super) fn running_pid(_: &str, app: &App) -> Result<u32> {
    running(app)?.ok_or_else(|| Error::new(format!("{} is not running.", app.display)))
}

// Never pass a label, document, URL or user-supplied path to Launch Services.
// Require an actual app bundle and a main executable inside that bundle.
pub(super) fn preflight_show(_: &str, app: &App) -> Result<()> {
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;

    let invalid = || Error::new("Cannot verify the installed application bundle.");
    let path = &app.path;
    if !path.is_absolute()
        || !path.extension().is_some_and(|s| s == "app")
        || !std::fs::canonicalize(path).is_ok_and(|actual| actual == *path)
    {
        return Err(invalid());
    }
    let bundle_path = CFString::new(path.to_str().ok_or_else(invalid)?);
    let valid = autoreleasepool(|_| unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle),
            bundleWithPath: bundle_path.as_concrete_TypeRef() as *const AnyObject];
        if bundle.is_null() {
            return false;
        }
        let url: *mut AnyObject = msg_send![bundle, executableURL];
        if url.is_null() {
            return false;
        }
        let file: *const libc::c_char = msg_send![url, fileSystemRepresentation];
        if file.is_null() {
            return false;
        }
        let exe = Path::new(OsStr::from_bytes(CStr::from_ptr(file).to_bytes()));
        exe.parent() == Some(path.join("Contents/MacOS").as_path())
            && exe.is_file()
            && std::fs::canonicalize(exe).is_ok_and(|actual| actual == exe)
    });
    if !valid {
        return Err(invalid());
    }
    if !app.installed && running(app)?.is_none() {
        return Err(Error::new(
            "This app is no longer running and has no verified installation.",
        ));
    }
    Ok(())
}

pub(super) fn show(
    exe: &str,
    app: &App,
    before_write: &mut dyn FnMut() -> Result<()>,
) -> Result<String> {
    preflight_show(exe, app)?;
    let original = running(app)?;
    // Reopening an app with only minimized documents can create a new untitled
    // document. Restore the existing window first, without synthetic input.
    if let Some(pid) = original.filter(|_| macos::accessibility_trusted()) {
        if let Some(application) = macos::ax_application(pid) {
            let windows = macos::ax_windows(&application);
            let mut minimized = None;
            for window in &windows {
                match macos::ax_minimized(window) {
                    Some(true) if minimized.is_none() => minimized = Some(window),
                    Some(false)
                        if macos::ax_subrole(window).as_deref() == Some("AXStandardWindow") =>
                    {
                        minimized = None;
                        break;
                    }
                    _ => {}
                }
            }
            if let Some(window) = minimized {
                if macos::ax_pid(window) != Some(pid) || !owns_bundle(pid, &app.path) {
                    return Err(Error::new("stale: The app changed before restoration."));
                }
                before_write()?;
                if !macos::ax_set_minimized(window, false) {
                    return Err(Error::new(
                        "unverified: Could not restore the minimized window.",
                    ));
                }
                let start = Instant::now();
                while macos::ax_minimized(window) != Some(false) {
                    if start.elapsed() >= Duration::from_secs(2) {
                        return Err(Error::new(
                            "unverified: Could not confirm window restoration.",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
            }
        }
    }
    before_write()?;
    // Opening the exact bundle URL sends the normal native reopen event, even
    // to a running or hidden app. Do not retry if the user switches away.
    let status = std::process::Command::new("/usr/bin/open")
        .arg(&app.path)
        .status()
        .map_err(|e| Error::new(format!("Could not open {}: {e}", app.display)))?;
    if !status.success() {
        return Err(Error::new(format!("Could not open {}.", app.display)));
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if let Some(pid) = macos::frontmost_pid() {
            if original.is_none_or(|expected| expected == pid)
                && owns_bundle(pid, &app.path)
                && macos::frontmost_window(pid).is_some()
                && macos::frontmost_pid() == Some(pid)
            {
                return Ok(format!("Showing {}.", app.display));
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(Error::new(format!(
        "unverified: I couldn't confirm a visible {} window in front.",
        app.display
    )))
}

pub(super) fn quit(
    pid: u32,
    name: &str,
    before_write: &mut dyn FnMut() -> Result<()>,
) -> Result<String> {
    autoreleasepool(|_| unsafe {
        let app: *mut AnyObject = msg_send![class!(NSRunningApplication),
            runningApplicationWithProcessIdentifier: pid as libc::pid_t];
        if app.is_null() || name.eq_ignore_ascii_case("finder") || !macos::interactive() {
            return Err(Error::new("Blocked: Cannot quit this application."));
        }
        before_write()?;
        let sent: bool = msg_send![app, terminate];
        if !sent {
            return Err(Error::new(format!(
                "Could not request a normal quit from {name}."
            )));
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            let ended: bool = msg_send![app, isTerminated];
            if ended {
                return Ok(format!("Quit {name}."));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(Error::new(format!(
            "unverified: {name} may be waiting for you to save changes. I didn't force quit."
        )))
    })
}

// `open -g` alone cannot prevent an application from activating itself. Use
// Launch Services' hidden, non-activating mode only for sealed system utilities
// with no document handoff, never a third-party bundle with the same name.
fn background_bundle(path: &Path) -> bool {
    matches!(
        path.to_str(),
        Some(
            "/System/Applications/Calculator.app"
                | "/System/Applications/Utilities/Activity Monitor.app"
                | "/System/Applications/Utilities/Console.app"
        )
    )
}

fn needs_start(app: &App, running: bool) -> Result<bool> {
    if running {
        return Ok(false);
    }
    if !app.installed || !background_bundle(&app.path) {
        return Err(unsafe_start(&app.display));
    }
    if !app.path.is_dir() || !std::fs::canonicalize(&app.path).is_ok_and(|p| p == app.path) {
        return Err(Error::new("Cannot verify the system application bundle."));
    }
    Ok(true)
}

pub(super) fn preflight(_: &str, app: &App) -> Result<()> {
    needs_start(app, macos::app_running(&app.path)).map(|_| ())
}

pub(super) fn open(_: &str, app: &App) -> Result<String> {
    if !needs_start(app, macos::app_running(&app.path))? {
        return Ok(format!("{} is already running.", app.display));
    }
    if !crate::platform::workspace::interactive() {
        return Err(Error::new(
            "Unlock your Mac before starting an application.",
        ));
    }
    let before = macos::frontmost_pid()
        .ok_or_else(|| Error::new("Cannot verify which app has focus. Nothing was opened."))?;
    if macos::app_running(&app.path) {
        return Ok(format!("{} is already running.", app.display));
    }
    let status = std::process::Command::new("/usr/bin/open")
        .args(["-g", "-j", "-a"])
        .arg(&app.path)
        .status()
        .map_err(|e| Error::new(format!("Could not start {}: {e}", app.display)))?;
    if !status.success() {
        return Err(Error::new(format!("Could not start {}.", app.display)));
    }
    let start = Instant::now();
    let mut running_since = None;
    while start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(100));
        if macos::frontmost_pid() != Some(before) {
            return Err(Error::new(
                "uncertain: focus changed during startup. No further action was taken.",
            ));
        }
        if macos::app_running(&app.path) {
            if running_since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(2) {
                return Ok(format!("Started {} in the background.", app.display));
            }
        } else {
            running_since = None;
        }
    }
    Err(Error::new(format!(
        "unverified: could not confirm {} is running. Check the app before retrying.",
        app.display
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_finds_nested_apps_but_not_helpers_or_linked_directories() {
        let root = std::env::temp_dir().join(format!("haste-apps-{}", getrandom::u64().unwrap()));
        let bundle = root.join("Vendor/Example App.app");
        std::fs::create_dir_all(bundle.join("Contents/Helper.app")).unwrap();
        std::fs::create_dir_all(root.join(".hidden/Other.app")).unwrap();
        std::os::unix::fs::symlink(root.join(".hidden"), root.join("Alias")).unwrap();
        let mut index = Index::default();
        scan_dir(&mut index, &root, 2);
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(window_target(&index, "exampleapp").unwrap(), "Example App");
        for invalid in [
            "Helper",
            "Other",
            " Example App",
            "Example App --run",
            "../Example App",
            "Example App\\x",
            "Example App\0",
        ] {
            assert!(window_target(&index, invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn window_identity_comes_from_the_bundle_not_the_gate_basename() {
        let mut index = Index::default();
        for label in [
            "Compi",
            "Visual Studio Code",
            "Google Chrome",
            "Field Notes",
        ] {
            index.add_bundle(format!("/Applications/{label}.app").into(), true);
        }
        for (name, expected) in [
            ("compy", "compi"),
            ("compi.exe", "compi"),
            ("copy", "compi"),
            ("VS Code", "code"),
            ("Chrome", "chrome"),
            ("FieldNotes", "Field Notes"),
        ] {
            assert_eq!(window_target(&index, name).unwrap(), expected);
        }
        assert!(index.resolve_target("copy", false).is_err());
        assert_eq!(index.resolve_target("compy", false).unwrap(), "compi.exe");
        index.add_bundle("/Users/me/Applications/Compi.app".into(), true);
        assert!(window_target(&index, "compy").is_err());
        assert!(index.resolve_target("compi.exe", false).is_err());
    }

    #[test]
    fn seeing_a_portable_app_does_not_make_it_an_installation() {
        let mut index = Index::default();
        let path = PathBuf::from("/Volumes/Example/Notes.app");
        index.add_bundle(path.clone(), false);
        assert!(!index.target("notes.exe").unwrap().installed);
        index.add_bundle(path.clone(), true);
        index.add_bundle(path, false);
        assert!(index.target("notes.exe").unwrap().installed);
    }

    #[test]
    #[ignore = "requires a Mac desktop with Spotify installed"]
    fn spotify_request_preserves_the_foreground_application() {
        let before = macos::frontmost_pid().expect("foreground app");
        let exe = super::super::resolve_target("Spotify").unwrap();
        let app = catalog(|index| index.target(&exe).cloned()).unwrap();
        assert!(!background_bundle(&app.path));
        match open(&exe, &app) {
            Ok(note) => assert!(note.contains("already running")),
            Err(error) => assert!(error.message.contains("could take focus")),
        }
        assert_eq!(macos::frontmost_pid(), Some(before));
    }

    #[test]
    fn existing_apps_are_not_reopened_and_unsafe_cold_starts_are_refused() {
        for label in [
            "Spotify",
            "Visual Studio Code",
            "Calculator",
            "Something New",
        ] {
            let app = App {
                path: format!("/Applications/{label}.app").into(),
                display: label.into(),
                installed: true,
            };
            assert!(!needs_start(&app, true).unwrap());
            assert!(needs_start(&app, false)
                .unwrap_err()
                .message
                .contains("focus"));
        }
        assert!(background_bundle(Path::new(
            "/System/Applications/Calculator.app"
        )));
    }
}
