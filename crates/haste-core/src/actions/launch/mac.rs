//! Index app bundles without opening them or inspecting window content.
//! A discovered name is not authority to start the bundle.

use super::index::{App, Index};
use super::{unsafe_start, Error, Result};
use crate::platform::macos;
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SAFARI: &str = "/Applications/Safari.app";
const SAFARI_CRYPTEX: &str = "/System/Cryptexes/App/System/Applications/Safari.app";
const SAFARI_MOUNT: &str = "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app";

// Recent macOS exposes Safari through two links. Keep the physical bundle
// for both Launch Services and proc_pidpath. Never follow arbitrary app links
// or trust a different destination just because its basename matches.
fn safari_alias(path: &Path) -> Option<PathBuf> {
    if path != Path::new(SAFARI) && path != Path::new(SAFARI_CRYPTEX) {
        return None;
    }
    let physical = path.canonicalize().ok()?;
    matches!(physical.to_str(), Some(SAFARI_CRYPTEX | SAFARI_MOUNT)).then_some(physical)
}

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
                        let physical = safari_alias(path);
                        visit(pid as u32, physical.as_deref().unwrap_or(path));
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
    if let Some(bundle) = safari_alias(Path::new(SAFARI)) {
        index.add_bundle(bundle, true);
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

#[derive(PartialEq, Eq)]
struct Image {
    executable: PathBuf,
    bundle_id: Option<String>,
    file: (u64, u64, i64, i64),
}

#[derive(PartialEq, Eq)]
pub(super) struct Target {
    image: Image,
    instance: Option<(u32, u64)>,
}

fn instance(pid: u32) -> Result<(u32, u64)> {
    crate::daemon::inventory::process_start_us(pid)
        .map(|start| (pid, start))
        .ok_or_else(|| Error::new("stale: Could not verify the running application."))
}

impl Target {
    pub(super) fn pid(&self) -> Option<u32> {
        self.instance.map(|(pid, _)| pid)
    }

    pub(super) fn check(&self, app: &App, excluded: &[String]) -> Result<()> {
        if !crate::daemon::inventory::allowed_app(
            &app.display,
            self.image.bundle_id.as_deref(),
            excluded,
        ) {
            return Err(Error::new("This app is excluded or protected."));
        }
        crate::safety::check_app(&self.image.executable.to_string_lossy(), excluded)
            .map_err(Error::new)
    }

    fn confirm(&self, image: &Image, running: (u32, u64)) -> Result<()> {
        if self.instance.is_some_and(|expected| expected != running) || self.image != *image {
            return Err(Error::new(
                "unverified: The application changed while opening.",
            ));
        }
        Ok(())
    }
}

// AppKit's list may still contain a previous instance. Use it to reject
// conflicting bundles, never to choose a process for a window action.
pub(super) fn live_target(app: &App) -> Result<Target> {
    let image = main_executable(app)?;
    let mut conflict = false;
    running_bundles(|pid, path| {
        if path != app.path
            && path
                .file_stem()
                .and_then(OsStr::to_str)
                .is_some_and(|label| {
                    crate::safety::executable(label)
                        .eq_ignore_ascii_case(crate::safety::executable(&app.display))
                })
            && owns_bundle(pid, path)
        {
            conflict = true;
        }
    });
    if conflict {
        return Err(Error::new(
            "ambiguous: I couldn't verify a unique running app.",
        ));
    }
    let pid = macos::executable_pid(&image.executable)?;
    if !app.installed && pid.is_none() {
        return Err(Error::new(
            "This app is no longer running and has no verified installation.",
        ));
    }
    Ok(Target {
        image,
        instance: pid.map(instance).transpose()?,
    })
}

pub(super) fn running_pid(_: &str, app: &App) -> Result<u32> {
    live_target(app)?
        .pid()
        .ok_or_else(|| Error::new(format!("{} is not running.", app.display)))
}

// Never pass a label, document, URL or user-supplied path to Launch Services.
// Require an actual app bundle and a main executable inside that bundle.
fn main_executable(app: &App) -> Result<Image> {
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;

    let safari = app.display.eq_ignore_ascii_case("Safari");
    let invalid = || {
        if safari {
            Error::new(
                "unverified: I couldn't verify Apple's Safari. Check the original app in Applications before retrying.",
            )
        } else {
            Error::new("Cannot verify the installed application bundle.")
        }
    };
    let path = &app.path;
    if !path.is_absolute()
        || !path.extension().is_some_and(|s| s == "app")
        || !std::fs::canonicalize(path).is_ok_and(|actual| actual == *path)
    {
        return Err(invalid());
    }
    let bundle_path = CFString::new(path.to_str().ok_or_else(invalid)?);
    autoreleasepool(|_| unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle),
            bundleWithPath: bundle_path.as_concrete_TypeRef() as *const AnyObject];
        if bundle.is_null() {
            return None;
        }
        let url: *mut AnyObject = msg_send![bundle, executableURL];
        if url.is_null() {
            return None;
        }
        let file: *const libc::c_char = msg_send![url, fileSystemRepresentation];
        if file.is_null() {
            return None;
        }
        let exe = Path::new(OsStr::from_bytes(CStr::from_ptr(file).to_bytes()));
        let metadata = exe.metadata().ok()?;
        if exe.parent() != Some(path.join("Contents/MacOS").as_path())
            || !metadata.is_file()
            || std::fs::canonicalize(exe).ok()? != exe
        {
            return None;
        }
        let identifier: *mut AnyObject = msg_send![bundle, bundleIdentifier];
        let bundle_id = if identifier.is_null() {
            None
        } else {
            let value: *const libc::c_char = msg_send![identifier, UTF8String];
            if value.is_null() {
                return None;
            }
            Some(CStr::from_ptr(value).to_str().ok()?.to_owned())
        };
        if safari
            && (!matches!(
                path.to_str(),
                Some(SAFARI | "/System/Applications/Safari.app" | SAFARI_CRYPTEX | SAFARI_MOUNT)
            ) || bundle_id.as_deref() != Some("com.apple.Safari")
                || exe.file_name() != Some(OsStr::new("Safari"))
                || metadata.uid() != 0)
        {
            return None;
        }
        Some(Image {
            executable: exe.to_owned(),
            bundle_id,
            file: (
                metadata.dev(),
                metadata.ino(),
                metadata.mtime(),
                metadata.mtime_nsec(),
            ),
        })
    })
    .ok_or_else(invalid)
}

pub(super) fn show(
    app: &App,
    target: &Target,
    before_write: &mut dyn FnMut() -> Result<()>,
) -> Result<String> {
    // Reopening an app with only minimized documents can create a new untitled
    // document. Restore the existing window first, without synthetic input.
    if let Some(pid) = target.pid().filter(|_| macos::accessibility_trusted()) {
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
    // A successful reopen and a live main process are enough. The user may
    // switch away immediately, and some apps don't create a window at all.
    let start = Instant::now();
    loop {
        if let Some(pid) = macos::executable_pid(&target.image.executable)? {
            target.confirm(&main_executable(app)?, instance(pid)?)?;
            return Ok(format!("Opened {}.", app.display));
        }
        if start.elapsed() >= Duration::from_secs(5) {
            return Err(Error::new(format!(
                "unverified: I couldn't confirm that {} started.",
                app.display
            )));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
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
    fn a_reopen_cannot_be_verified_by_a_replacement_process_or_image() {
        let image = |inode| Image {
            executable: "/Applications/Reader.app/Contents/MacOS/Reader".into(),
            bundle_id: Some("org.example.reader".into()),
            file: (1, inode, 3, 4),
        };
        let mut target = Target {
            image: image(2),
            instance: None,
        };
        assert!(target.confirm(&image(2), (11, 12)).is_ok());
        assert!(target.confirm(&image(5), (11, 12)).is_err());
        let mut other = image(2);
        other.executable.set_file_name("Helper");
        assert!(target.confirm(&other, (11, 12)).is_err());
        target.instance = Some((11, 12));
        assert!(target.confirm(&image(2), (11, 13)).is_err());
        assert!(target.confirm(&image(2), (21, 12)).is_err());
        assert!(target.confirm(&image(2), (11, 12)).is_ok());

        let app = App {
            path: "/Applications/Reader.app".into(),
            display: "Reader".into(),
            installed: true,
        };
        assert!(target.check(&app, &["org.example.reader".into()]).is_err());
        assert!(target.check(&app, &["Reader.app".into()]).is_err());
    }

    #[test]
    fn safari_requires_a_discovered_bundle_and_rejects_lookalike_links() {
        let mut index = Index::default();
        index.add_bundle("/Applications/Safary.app".into(), true);
        let error = index.resolve_target("Safari", false).unwrap_err();
        assert!(error.message.contains("Safari"));
        assert!(error.message.contains("Applications"));

        let root = std::env::temp_dir().join(format!("haste-apps-{}", getrandom::u64().unwrap()));
        let fake = root.join("Hidden/Safari.app");
        std::fs::create_dir_all(&fake).unwrap();
        let link = root.join("Safari.app");
        std::os::unix::fs::symlink(&fake, &link).unwrap();
        assert!(safari_alias(&link).is_none());
        scan_dir(&mut index, &root, 0);
        std::fs::remove_dir_all(root).unwrap();
        assert!(index.resolve_target("Safari", false).is_err());

        index.add_bundle(SAFARI_MOUNT.into(), true);
        index.add_bundle(SAFARI_MOUNT.into(), false);
        assert_eq!(index.resolve_target("Safari", false).unwrap(), "safari.exe");
        index.add_bundle("/Volumes/Other/Safari.app".into(), false);
        let error = index.resolve_target("Safari", false).unwrap_err();
        assert!(error.message.starts_with("ambiguous:"));
    }

    #[test]
    #[ignore = "read-only: requires the system Safari installation on this Mac"]
    fn installed_safari_resolves_and_binds_without_opening_it() {
        use super::super::named::{Op, Prepared};
        use crate::storage::Settings;

        let exe = super::super::resolve_target("Safari").unwrap();
        assert_eq!(exe, "safari.exe");
        let app = catalog(|index| index.target(&exe).cloned()).unwrap();
        assert!(app.installed);
        assert_eq!(app.path, Path::new(SAFARI).canonicalize().unwrap());
        let target = live_target(&app).unwrap();
        assert_eq!(target.image.bundle_id.as_deref(), Some("com.apple.Safari"));
        assert_eq!(
            target.image.executable,
            app.path.join("Contents/MacOS/Safari")
        );
        assert!(needs_start(&app, false)
            .unwrap_err()
            .message
            .contains("focus"));

        let mut settings = Settings::default();
        Prepared::bind(Op::Show, "Safari", &settings).unwrap();
        for excluded in ["Safari.app", "safari.exe", "com.apple.Safari"] {
            settings.excluded_apps = vec![excluded.into()];
            assert!(Prepared::bind(Op::Show, "Safari", &settings).is_err());
        }
    }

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
    fn launch_confirmation_tracks_a_windowless_process_and_its_exit() {
        use std::process::{Command, Stdio};

        // NSBundle rewrites /private/var temporary paths to the /var symlink.
        // Use the test output directory to exercise a canonical bundle path.
        let dir = std::env::current_exe()
            .unwrap()
            .with_file_name(format!("haste-launch-{}", getrandom::u64().unwrap()));
        let bundle = dir.join("Reader.app");
        std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
        std::fs::write(
            bundle.join("Contents/Info.plist"),
            r#"<plist version="1.0"><dict>
                <key>CFBundleExecutable</key><string>Reader</string>
                <key>CFBundlePackageType</key><string>APPL</string>
            </dict></plist>"#,
        )
        .unwrap();
        let app = App {
            path: bundle.canonicalize().unwrap(),
            display: "Reader".into(),
            installed: true,
        };
        let executable = app.path.join("Contents/MacOS/Reader");
        let source = dir.join("reader.c");
        std::fs::write(
            &source,
            "#include <stdio.h>\nint main(void) { return getchar() != EOF; }\n",
        )
        .unwrap();
        assert!(Command::new("/usr/bin/cc")
            .arg(source)
            .arg("-o")
            .arg(&executable)
            .status()
            .unwrap()
            .success());
        let start = || {
            Command::new(&executable)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap()
        };
        assert!(running_pid("reader.exe", &app).is_err());
        let mut first = start();
        assert_eq!(running_pid("reader.exe", &app).unwrap(), first.id());
        let mut second = start();
        assert!(running_pid("reader.exe", &app).is_err());
        assert!(first.wait().unwrap().success());
        assert_eq!(running_pid("reader.exe", &app).unwrap(), second.id());
        assert!(second.wait().unwrap().success());
        assert!(running_pid("reader.exe", &app).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "requires Spotify running on a Mac desktop"]
    fn spotify_launch_confirmation_does_not_require_focus_or_a_window() {
        let exe = super::super::resolve_target("Spotify").unwrap();
        let app = catalog(|index| index.target(&exe).cloned()).unwrap();
        let pid = running_pid(&exe, &app).unwrap();
        assert!(owns_bundle(pid, &app.path));
        assert_eq!(macos::process_name_for_pid(pid).as_deref(), Some("spotify"));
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
