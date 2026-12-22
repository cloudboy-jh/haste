//! Resolve a spoken app slot to a discovered identity, never to a command line.

use crate::error::{Error, Result};
use crate::storage::Settings;

#[cfg(any(windows, target_os = "macos", test))]
mod index;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as platform;
#[cfg(windows)]
use win as platform;

const APPS: &[(&str, &str, &[&str])] = &[
    (
        "brave.exe",
        "Brave Browser",
        &["brave", "brave web browser"],
    ),
    (
        "chrome.exe",
        "Google Chrome",
        &["chrome", "chrome browser", "google chrome browser"],
    ),
    (
        "msedge.exe",
        "Microsoft Edge",
        &["edge", "edge browser", "microsoft edge browser"],
    ),
    (
        "firefox.exe",
        "Mozilla Firefox",
        &["firefox", "firefox browser", "mozilla firefox browser"],
    ),
    (
        "code.exe",
        "Visual Studio Code",
        &["vs code", "v s code", "vscode"],
    ),
    ("notepad.exe", "Notepad", &["note pad", "windows notepad"]),
    ("spotify.exe", "Spotify", &["spotify music", "spot ify"]),
    ("steam.exe", "Steam", &["steam client", "valve steam"]),
];

pub(crate) fn application(name: &str) -> Option<(&'static str, &'static str)> {
    let name = name.trim();
    APPS.iter().find_map(|&(exe, display, aliases)| {
        (name.eq_ignore_ascii_case(exe)
            || name.eq_ignore_ascii_case(display)
            || aliases.iter().any(|alias| name.eq_ignore_ascii_case(alias)))
        .then_some((exe, display))
    })
}

/// Apply one whole-slot vocabulary rule, never a substring or a recursive
/// rewrite. Canonical tool inputs and the window-only "copy" alias are reserved.
pub(crate) fn spoken_name<'a>(name: &'a str, vocabulary: &'a [String]) -> Result<&'a str> {
    if name.eq_ignore_ascii_case("copy")
        || name
            .rsplit_once('.')
            .is_some_and(|(_, s)| s.eq_ignore_ascii_case("exe"))
        || application(name).is_some()
    {
        return Ok(name);
    }
    let mut found: Option<&str> = None;
    for entry in vocabulary {
        let Some((from, to)) = entry.split_once('=') else {
            continue;
        };
        if !from.trim().eq_ignore_ascii_case(name) || entry.chars().any(char::is_control) {
            continue;
        }
        let to = to.trim();
        if to.is_empty() || to.contains('=') {
            continue;
        }
        #[cfg(any(windows, target_os = "macos", test))]
        {
            index::query_key(name)?;
            index::query_key(to)?;
        }
        if found.is_some_and(|old| !old.eq_ignore_ascii_case(to)) {
            return Err(Error::new(
                "ambiguous: this spoken name has conflicting vocabulary entries. Say the exact app name.",
            ));
        }
        found = Some(to);
    }
    Ok(found.unwrap_or(name))
}

/// Resolve an app label or canonical basename, never an arbitrary path.
pub fn resolve(name: &str) -> Result<(String, String)> {
    #[cfg(any(windows, target_os = "macos"))]
    return platform::catalog(|index| index.resolve(name));
    #[cfg(not(any(windows, target_os = "macos")))]
    application(name)
        .map(|(exe, display)| (exe.into(), display.into()))
        .ok_or_else(|| Error::new("Application discovery is not available on this platform."))
}

// Grammar-only aliases are not evidence that the target is available.
pub(crate) fn resolve_target(name: &str) -> Result<String> {
    #[cfg(any(windows, target_os = "macos"))]
    return platform::catalog(|index| index.resolve_target(name, false));
    #[cfg(not(any(windows, target_os = "macos")))]
    resolve(name).map(|(exe, _)| exe)
}

/// Match exactly the identity emitted by workspace::windows.
pub(crate) fn window_target(name: &str) -> Result<String> {
    #[cfg(windows)]
    return win::catalog(|index| index.resolve_target(name, true));
    #[cfg(target_os = "macos")]
    return mac::catalog(|index| mac::window_target(index, name));
    #[cfg(not(any(windows, target_os = "macos")))]
    resolve_target(name)
}

// Kept out of ToolRegistry. Only an explicit local instruction (or a paired
// device with its separate app grant) may ask the OS to switch applications.
pub(crate) struct Show {
    pub(crate) exe: String,
    #[cfg(any(windows, target_os = "macos"))]
    app: index::App,
}

impl Show {
    pub(crate) fn prepare(name: &str, settings: &Settings) -> Result<Self> {
        let exe = resolve_target(name)?;
        crate::safety::check_app(&exe, &settings.excluded_apps).map_err(Error::new)?;
        #[cfg(any(windows, target_os = "macos"))]
        {
            let app = platform::catalog(|index| index.target(&exe).cloned())?;
            crate::safety::check_app(&app.display, &settings.excluded_apps).map_err(Error::new)?;
            platform::preflight_show(&exe, &app)?;
            Ok(Self { exe, app })
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        Err(Error::new(
            "Application switching is unavailable on this platform.",
        ))
    }

    pub(crate) fn execute(&self, before_write: &mut dyn FnMut() -> Result<()>) -> Result<String> {
        #[cfg(any(windows, target_os = "macos"))]
        {
            let app = &self.app;
            let exe = &self.exe;
            platform::show(exe, app, &mut || {
                let excluded = Settings::load().excluded_apps;
                crate::safety::check_app(exe, &excluded).map_err(Error::new)?;
                crate::safety::check_app(&app.display, &excluded).map_err(Error::new)?;
                if !crate::platform::workspace::interactive()
                    || !platform::catalog(|index| {
                        index.target(exe).is_ok_and(|a| a.path == app.path)
                    })
                {
                    return Err(Error::new("stale: The application or desktop changed."));
                }
                before_write()
            })
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = before_write;
            Err(Error::new(
                "Application switching is unavailable on this platform.",
            ))
        }
    }
}

/// A quit request targets the app, not an arbitrary one of its windows.
pub(crate) fn running_pid(name: &str, settings: &Settings) -> Result<u32> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let exe = platform::catalog(|index| index.resolve_target(name, true))?;
        crate::safety::check_app(&exe, &settings.excluded_apps).map_err(Error::new)?;
        let app = platform::catalog(|index| index.target(&exe).cloned())?;
        crate::safety::check_app(&app.display, &settings.excluded_apps).map_err(Error::new)?;
        platform::running_pid(&exe, &app)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (name, settings);
        Err(Error::new("App controls are unavailable on this platform."))
    }
}

pub(crate) fn quit(pid: u32, before_write: &mut dyn FnMut() -> Result<()>) -> Result<String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let settings = Settings::load();
        let name = crate::context::process_name_for_pid(pid)
            .ok_or_else(|| Error::new("stale: The app is no longer running."))?;
        if pid == std::process::id() || running_pid(&name, &settings)? != pid {
            return Err(Error::new("Blocked: The target app changed."));
        }
        platform::quit(pid, &name, before_write)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (pid, before_write);
        Err(Error::new("App controls are unavailable on this platform."))
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn phone(
    verb: &str,
    name: &str,
    settings: &Settings,
    mut before_write: impl FnMut() -> Result<()>,
) -> Result<String> {
    use crate::platform::workspace;
    use crate::safety::{Decision, DefaultGate, SafetyGate};
    use futures_util::FutureExt;
    use serde_json::json;

    if !matches!(verb, "open" | "show" | "minimize") || !crate::brain::application_name(name) {
        return Err(Error::new("Choose one app to open, show or minimize."));
    }
    let gate = DefaultGate::from_settings(settings);
    let authorize = |tool, args: &serde_json::Value| match gate.decide(tool, args) {
        Decision::Allow => Ok(()),
        Decision::Deny(reason) => Err(Error::new(reason)),
        Decision::Ask(_) => Err(Error::new("Run this command on the Mac to approve it.")),
    };
    let busy = || Error::new("The Mac is already working on this target.");
    let name = spoken_name(name, &settings.vocabulary)?;
    if verb == "minimize" {
        let pid = running_pid(name, settings)?;
        let _reservation = crate::control::reserve(pid).map_err(|_| busy())?;
        workspace::check_window_access(crate::platform::macos::accessibility_trusted())?;
        let windows = workspace::windows_for_pid(pid);
        let [window] = windows.as_slice() else {
            return Err(Error::new("Choose an app with one window to minimize."));
        };
        let id = window.window_id;
        let args = json!({"op":"minimize","pid":pid,"window_id":id});
        authorize("window_control", &args)?;
        return workspace::control_window(pid, id, workspace::WindowCommand::Minimize, &mut || {
            if running_pid(name, settings)? != pid {
                return Err(Error::new("stale: The target application changed."));
            }
            authorize("window_control", &args)?;
            before_write()
        });
    }
    let target = Show::prepare(name, settings)?;
    let args = json!({"name":target.exe});
    authorize("show_app", &args)?;
    let _reservation = crate::control::acquire("launch_app", &args)
        .now_or_never()
        .flatten()
        .ok_or_else(busy)?;
    let _starting = crate::control::starting(&target.exe)
        .now_or_never()
        .ok_or_else(busy)?;
    target.execute(&mut before_write)
}

#[cfg(any(windows, target_os = "macos"))]
fn unsafe_start(label: &str) -> Error {
    Error::new(format!(
        "unavailable: starting {label} could take focus. Open it manually first."
    ))
}

/// Read-only check for every member of a sequence, before its first mutation.
/// open() independently repeats live checks while holding the per-image lock.
pub(crate) fn preflight(exe: &str) -> Result<()> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        // Preflight can run before the normal approval gate in a sequence.
        crate::safety::check_app(exe, &crate::storage::Settings::load().excluded_apps)
            .map_err(Error::new)?;
        let app = platform::catalog(|index| index.target(exe).cloned())?;
        platform::preflight(exe, &app)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    Err(Error::new(format!(
        "Background launch of {exe} is not available on this platform."
    )))
}

pub fn count() -> usize {
    #[cfg(any(windows, target_os = "macos"))]
    return platform::catalog(index::Index::count);
    #[cfg(not(any(windows, target_os = "macos")))]
    0
}

pub(crate) async fn open(exe: &str) -> Result<String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let reservation = crate::control::starting(exe).await;
        let exe = exe.to_owned();
        tokio::task::spawn_blocking(move || {
            let _guard = reservation;
            let app = platform::catalog(|index| index.target(&exe).cloned())?;
            platform::open(&exe, &app)
        })
        .await
        .map_err(|e| Error::new(format!("Application verification failed: {e}")))?
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    Err(Error::new(format!(
        "Background launch of {exe} is not available on this platform."
    )))
}

#[cfg(windows)]
pub(crate) use win::{installed_browser, spawn_isolated_browser};

#[cfg(windows)]
mod win {
    use super::index::{App, Index};
    use super::{Error, Result};
    use std::ffi::{OsStr, OsString};
    use std::mem::{size_of, size_of_val};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Component, Path, PathBuf, Prefix};
    use std::ptr::{null, null_mut};
    use std::sync::{LazyLock, Mutex};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, MAX_PATH};
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
        RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY,
    };
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, CREATE_NO_WINDOW, PROCESS_INFORMATION, STARTF_FORCEOFFFEEDBACK,
        STARTF_USESHOWWINDOW, STARTUPINFOW,
    };
    use windows_sys::Win32::UI::Shell::{
        SHGetFolderPathW, CSIDL_LOCAL_APPDATA, CSIDL_PROGRAM_FILES, CSIDL_PROGRAM_FILESX86,
        CSIDL_SYSTEM,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE};

    mod discover;
    mod process;
    mod trust;
    pub(super) use process::{open, preflight, preflight_show, quit, running_pid, show};

    struct Cache {
        index: Index,
        updated: Instant,
        refreshing: bool,
    }

    // Shell and WinRT run on their own apartment, even on the first scan.
    // Readers during a rescan see a complete old snapshot.
    pub(super) fn catalog<T>(read: impl FnOnce(&Index) -> T) -> T {
        static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| {
            let index = std::thread::spawn(discover::scan).join().unwrap();
            Mutex::new(Cache {
                index,
                updated: Instant::now(),
                refreshing: false,
            })
        });
        let mut state = CACHE.lock().unwrap();
        if !state.refreshing && state.updated.elapsed() >= Duration::from_secs(30) {
            state.refreshing = true;
            std::thread::spawn(|| {
                let index = discover::scan();
                *CACHE.lock().unwrap() = Cache {
                    index,
                    updated: Instant::now(),
                    refreshing: false,
                };
            });
        }
        read(&state.index)
    }

    fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
        value.as_ref().encode_wide().chain([0]).collect()
    }

    fn folder(id: u32) -> Option<PathBuf> {
        let mut buf = [0u16; MAX_PATH as usize];
        let hr =
            unsafe { SHGetFolderPathW(null_mut(), id as i32, null_mut(), 0, buf.as_mut_ptr()) };
        if hr != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0)?;
        Some(OsString::from_wide(&buf[..end]).into())
    }

    // Only ordinary drive paths that can be enclosed in a single pair of quotes.
    fn local_path(path: &Path) -> bool {
        let bytes = path.as_os_str().as_encoded_bytes();
        path.is_absolute()
            && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            && !bytes[2..]
                .iter()
                .any(|&b| b < 32 || matches!(b, b'"' | b':' | b'<' | b'>' | b'|' | b'?' | b'*'))
            && !path.components().any(|c| matches!(c, Component::ParentDir))
            && !bytes.ends_with(b"\\")
    }

    fn app_path(value: &str, exe: &str) -> Option<PathBuf> {
        let value = value.trim();
        let path = Path::new(
            value
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(value),
        );
        (local_path(path) && path.file_name()?.eq_ignore_ascii_case(exe)).then(|| path.to_owned())
    }

    fn registered(exe: &str) -> Option<PathBuf> {
        let key = wide(format!(
            r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}"
        ));
        let mut buf = [0u16; 32768];
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [RRF_SUBKEY_WOW6464KEY, RRF_SUBKEY_WOW6432KEY] {
                let mut bytes = size_of_val(&buf) as u32;
                let status = unsafe {
                    RegGetValueW(
                        hive,
                        key.as_ptr(),
                        null(),
                        view | RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                        null_mut(),
                        buf.as_mut_ptr().cast(),
                        &mut bytes,
                    )
                };
                if status != 0 {
                    continue;
                }
                let data = &buf[..bytes as usize / 2];
                if let Some(path) = data
                    .strip_suffix(&[0])
                    .and_then(|s| String::from_utf16(s).ok())
                    .and_then(|s| app_path(&s, exe))
                    .filter(|p| p.is_file())
                {
                    return Some(path);
                }
            }
        }
        None
    }

    fn browser_dir(exe: &str) -> Option<&'static str> {
        match exe {
            "brave.exe" => Some(r"BraveSoftware\Brave-Browser\Application"),
            "chrome.exe" => Some(r"Google\Chrome\Application"),
            "msedge.exe" => Some(r"Microsoft\Edge\Application"),
            _ => None,
        }
    }

    fn installed(exe: &str) -> Option<PathBuf> {
        let dir = match exe {
            "spotify.exe" => {
                return folder(windows_sys::Win32::UI::Shell::CSIDL_APPDATA)
                    .map(|p| p.join(r"Spotify\Spotify.exe"))
                    .filter(|p| p.is_file())
            }
            "steam.exe" => "Steam",
            "firefox.exe" => "Mozilla Firefox",
            "code.exe" => "Microsoft VS Code",
            "notepad.exe" => {
                return folder(CSIDL_SYSTEM)
                    .map(|p| p.join(exe))
                    .filter(|p| p.is_file())
            }
            _ => browser_dir(exe)?,
        };
        [
            CSIDL_PROGRAM_FILES,
            CSIDL_PROGRAM_FILESX86,
            CSIDL_LOCAL_APPDATA,
        ]
        .into_iter()
        .filter_map(|id| {
            let mut path = folder(id)?;
            if id == CSIDL_LOCAL_APPDATA && exe == "code.exe" {
                path.push("Programs");
            }
            path.push(dir);
            path.push(exe);
            Some(path)
        })
        .find(|p| p.is_file())
        .or_else(|| registered(exe))
    }

    const BROWSERS: [&str; 3] = ["brave.exe", "chrome.exe", "msedge.exe"];

    pub(crate) fn installed_browser() -> Option<PathBuf> {
        BROWSERS.into_iter().find_map(installed)
    }

    pub(crate) fn spawn_isolated_browser(bin: &Path, profile: &Path, port: u16) -> Result<()> {
        if !BROWSERS.iter().any(|name| {
            bin.file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case(name))
        }) || !local_path(profile)
        {
            return Err(Error::new("invalid isolated browser or profile path"));
        }
        spawn(bin, Mode::Browser(profile, port))
    }

    enum Mode<'a> {
        Browser(&'a Path, u16),
        BackgroundBrowser,
        Visible,
    }

    fn spawn(bin: &Path, mode: Mode<'_>) -> Result<()> {
        if !local_path(bin) {
            return Err(Error::new("invalid application path"));
        }
        let mut command = OsString::from("\"");
        command.push(bin);
        command.push("\"");
        let show = match mode {
            Mode::Visible => windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            Mode::Browser(profile, port) => {
                command.push(format!(" --remote-debugging-address=127.0.0.1 --remote-debugging-port={port} \"--user-data-dir="));
                command.push(profile);
                command.push("\" --headless=new --no-first-run --no-default-browser-check --disable-background-timer-throttling --disable-renderer-backgrounding about:blank");
                SW_SHOWMINNOACTIVE
            }
            Mode::BackgroundBrowser => {
                command.push(" --no-startup-window --no-first-run --no-default-browser-check");
                SW_SHOWNOACTIVATE
            }
        };
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USESHOWWINDOW | STARTF_FORCEOFFFEEDBACK,
            wShowWindow: show as u16,
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        let mut command = wide(command);
        // Explicit image and working directory; no shell, PATH lookup, or inherited handles.
        unsafe {
            if CreateProcessW(
                wide(bin).as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_NO_WINDOW,
                null(),
                wide(bin.parent().unwrap()).as_ptr(),
                &startup,
                &mut process,
            ) == 0
            {
                let error = std::io::Error::last_os_error();
                return Err(Error::new(format!(
                    "could not launch {}: {error}",
                    bin.file_name().unwrap().to_string_lossy()
                )));
            }
            CloseHandle(process.hThread);
            CloseHandle(process.hProcess);
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn app_paths_are_local_images_not_commands() {
            assert_eq!(
                app_path(r#""D:\Apps With Spaces\Brave.exe""#, "brave.exe"),
                Some(PathBuf::from(r"D:\Apps With Spaces\Brave.exe"))
            );
            for value in [
                r"brave.exe",
                r"D:brave.exe",
                r"\\server\share\brave.exe",
                r"D:\cmd.exe",
                r"D:\brave.exe --flag",
                r#""D:\cmd.exe" /c "D:\brave.exe""#,
                "D:\\cmd.exe\0\\brave.exe",
            ] {
                assert_eq!(app_path(value, "brave.exe"), None, "{value:?}");
            }
        }

        #[test]
        #[ignore = "read-only: scans this Windows user's application registrations and processes"]
        fn discover_spotify_and_steam() {
            println!("Indexed {} applications", super::super::count());
            for name in ["Spotify", "Steam"] {
                match super::super::resolve(name) {
                    Ok((exe, label)) => {
                        let app = catalog(|index| index.target(&exe).cloned());
                        match app {
                            Ok(app) => println!(
                                "{label}: resolved={exe}, running={:?}, quiet-start={:?}",
                                process::observe(&exe, &app.path),
                                preflight(&exe, &app)
                            ),
                            Err(e) => println!("{label}: not discovered ({e})"),
                        }
                    }
                    Err(e) => println!("{name}: unresolved ({e})"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{application, spoken_name};

    #[test]
    fn vocabulary_is_literal_nonrecursive_and_cannot_retarget_a_basename() {
        let words = [
            "my notes = Field Notes",
            "field notes=Steam",
            "copy=Compi",
            "compi.exe=Spotify",
            "bad=program.exe --run",
        ]
        .map(String::from);
        assert_eq!(spoken_name("MY NOTES", &words).unwrap(), "Field Notes");
        assert_eq!(
            spoken_name("open my notes", &words).unwrap(),
            "open my notes"
        );
        assert_eq!(spoken_name("copy", &words).unwrap(), "copy");
        assert_eq!(spoken_name("compi.exe", &words).unwrap(), "compi.exe");
        assert!(spoken_name("bad", &words).is_err());
        assert!(spoken_name("app", &["app=Steam".into(), "APP=Spotify".into()]).is_err());
    }

    #[test]
    fn spoken_names_resolve_to_gate_basenames() {
        assert_eq!(
            application(" BRAVE browser "),
            Some(("brave.exe", "Brave Browser"))
        );
        for (name, exe) in [
            ("Brave", "brave.exe"),
            ("Google Chrome", "chrome.exe"),
            ("Edge", "msedge.exe"),
            ("Firefox", "firefox.exe"),
            ("VS Code", "code.exe"),
            ("Notepad", "notepad.exe"),
        ] {
            assert_eq!(application(name).unwrap().0, exe);
            assert_eq!(application(exe), application(name));
        }
    }

    #[test]
    fn commands_and_partial_matches_are_not_app_names() {
        for name in [
            "",
            "Open Brave Browser",
            "brave.exe --incognito",
            r"C:\brave.exe",
            "code.exe & calc",
            "Chrome and Edge",
            "cmd.exe",
            "visual studio",
        ] {
            assert_eq!(application(name), None, "{name}");
        }
    }
}
