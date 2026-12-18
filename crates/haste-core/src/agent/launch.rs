//! Exact app names only. Neither speech nor an App Paths value is a command line.

use crate::error::{Error, Result};

#[cfg(any(windows, target_os = "macos", test))]
mod index;
#[cfg(target_os = "macos")]
mod mac;
mod project;
pub(super) use project::Project;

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

/// Resolve an app label or canonical basename, never an arbitrary path.
pub fn resolve(name: &str) -> Result<(String, String)> {
    #[cfg(windows)]
    return win::catalog(|index| index.resolve(name));
    #[cfg(target_os = "macos")]
    return mac::resolve(name);
    #[cfg(not(any(windows, target_os = "macos")))]
    application(name)
        .map(|(exe, display)| (exe.into(), display.into()))
        .ok_or_else(|| Error::new("Application discovery is not available on this platform."))
}

// Grammar-only aliases are not evidence that the target is available.
pub(super) fn resolve_target(name: &str) -> Result<String> {
    #[cfg(windows)]
    {
        let key = index::query_key(name)?;
        win::catalog(|index| {
            let exe = index.executable(&key)?;
            index.target(exe)?;
            Ok(exe.to_owned())
        })
    }
    #[cfg(target_os = "macos")]
    return mac::resolve_target(name);
    #[cfg(not(any(windows, target_os = "macos")))]
    resolve(name).map(|(exe, _)| exe)
}

pub(super) async fn open_project(project: Project) -> Result<String> {
    #[cfg(windows)]
    {
        let reservation = crate::control::starting("code.exe").await;
        tokio::task::spawn_blocking(move || {
            let _guard = reservation;
            win::open_project(project)
        })
        .await
        .map_err(|_| Error::new("Could not verify the VS Code window."))?
    }
    #[cfg(target_os = "macos")]
    return mac::open_project(project).await;
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = project;
        Err(Error::new("Opening projects in VS Code is not available on this platform."))
    }
}

pub fn count() -> usize {
    #[cfg(windows)]
    return win::catalog(index::Index::count);
    #[cfg(target_os = "macos")]
    return mac::count();
    #[cfg(not(any(windows, target_os = "macos")))]
    0
}

pub(super) async fn open(exe: &str) -> Result<String> {
    #[cfg(windows)]
    return win::open(exe).await;
    #[cfg(target_os = "macos")]
    return mac::open(exe).await;
    #[cfg(not(any(windows, target_os = "macos")))]
    Err(Error::new(format!(
        "Background launch of {exe} is not available on this platform."
    )))
}

#[cfg(windows)]
pub(super) use win::{installed_browser, spawn_isolated_browser};

#[cfg(windows)]
mod win {
    use super::index::{App, Index, StoreApp};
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

    mod alias;
    mod discover;
    mod process;
    mod trust;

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

    fn installed(exe: &str) -> Option<PathBuf> {
        let dir = match exe {
            "spotify.exe" => {
                return folder(windows_sys::Win32::UI::Shell::CSIDL_APPDATA)
                    .map(|p| p.join(r"Spotify\Spotify.exe"))
                    .filter(|p| p.is_file())
            }
            "steam.exe" => "Steam",
            "brave.exe" => r"BraveSoftware\Brave-Browser\Application",
            "chrome.exe" => r"Google\Chrome\Application",
            "msedge.exe" => r"Microsoft\Edge\Application",
            "firefox.exe" => "Mozilla Firefox",
            "code.exe" => "Microsoft VS Code",
            "notepad.exe" => {
                return folder(CSIDL_SYSTEM)
                    .map(|p| p.join(exe))
                    .filter(|p| p.is_file())
            }
            _ => return None,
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

    pub(in crate::agent) fn installed_browser() -> Option<PathBuf> {
        BROWSERS.into_iter().find_map(installed)
    }

    pub(in crate::agent) fn spawn_isolated_browser(
        bin: &Path,
        profile: &Path,
        port: u16,
    ) -> Result<()> {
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
        Project(&'a Path),
        Launch,
    }

    fn spawn(bin: &Path, mode: Mode<'_>) -> Result<()> {
        if !local_path(bin) {
            return Err(Error::new("invalid application path"));
        }
        let mut command = OsString::from("\"");
        command.push(bin);
        command.push("\"");
        let show = match mode {
            Mode::Browser(profile, port) => {
                command.push(format!(" --remote-debugging-address=127.0.0.1 --remote-debugging-port={port} \"--user-data-dir="));
                command.push(profile);
                command.push("\" --no-first-run --no-default-browser-check --disable-background-timer-throttling --disable-renderer-backgrounding about:blank");
                SW_SHOWMINNOACTIVE
            }
            Mode::Project(folder) => {
                if !local_path(folder)
                    || !bin
                        .file_name()
                        .is_some_and(|exe| exe.eq_ignore_ascii_case("code.exe"))
                {
                    return Err(Error::new("Invalid editor or project path."));
                }
                command.push(" --new-window \"");
                command.push(folder);
                command.push("\"");
                SW_SHOWNOACTIVATE
            }
            Mode::Launch => SW_SHOWNOACTIVATE,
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

    pub(super) async fn open(exe: &str) -> Result<String> {
        let reservation = crate::control::starting(exe).await;
        let exe = exe.to_owned();
        tokio::task::spawn_blocking(move || {
            let _guard = reservation;
            let app = catalog(|index| index.target(&exe).cloned())?;
            process::open(&exe, &app)
        })
        .await
        .map_err(|e| Error::new(format!("Application verification failed: {e}")))?
    }

    pub(super) fn open_project(project: super::Project) -> Result<String> {
        let app = catalog(|index| index.target("code.exe").cloned())?;
        process::open_project(&app, &project)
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
                                trust::verify(&exe, &app).map(|_| "verified")
                            ),
                            Err(e) => println!("{label}: not discovered ({e})"),
                        }
                    }
                    Err(e) => println!("{name}: unresolved ({e})"),
                }
            }
        }

        #[tokio::test]
        #[ignore = "starts installed Microsoft Store Spotify minimized; leaves it running"]
        async fn store_spotify_background_launch() {
            let (exe, _) = super::super::resolve("Spotify").unwrap();
            let app = catalog(|index| index.target(&exe).cloned()).unwrap();
            assert!(app.store.is_some());
            let result = super::super::open(&exe).await.unwrap();
            assert!(process::observe(&exe, &app.path).unwrap().is_some());
            eprintln!("{result}");
        }

        #[tokio::test]
        #[ignore = "HASTE_TEST_SPOTIFY_STEAM=1: starts both apps quietly and leaves them running"]
        async fn open_spotify_and_steam_from_unknown_context() {
            use crate::agent::{
                gate::DefaultGate,
                run::{AgentRun, RunChannels, RunConfig, RunOutcome},
                tools::ToolRegistry,
            };
            use crate::context::WindowContext;
            use crate::overlay::ConsoleOverlay;
            use crate::storage::Settings;
            use std::sync::Arc;
            use tokio::sync::mpsc;
            use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

            assert_eq!(
                std::env::var("HASTE_TEST_SPOTIFY_STEAM").as_deref(),
                Ok("1")
            );
            let targets = ["spotify.exe", "steam.exe"].map(|exe| {
                let app = catalog(|index| index.target(exe).cloned()).unwrap();
                let prior = process::observe(exe, &app.path).unwrap();
                (exe, app, prior)
            });
            let (_tx, steer) = mpsc::unbounded_channel();
            // No interactive approval responder: a prompt must stop the run.
            let (events, _) = mpsc::unbounded_channel();
            let mut run = AgentRun::new(
                None,
                Arc::new(ToolRegistry::empty()),
                Arc::new(DefaultGate::from_settings(&Settings::load())),
                Arc::new(ConsoleOverlay::new(false)),
                RunConfig::default(),
                "Open Spotify and Steam".into(),
                WindowContext::unknown(),
                RunChannels {
                    steer,
                    events,
                    cancel: Default::default(),
                },
            );
            run.settings.local_model.clear();
            let before = unsafe { GetForegroundWindow() };
            let outcome = run.run().await;
            assert_eq!(unsafe { GetForegroundWindow() }, before);
            let RunOutcome::Done { summary, artifacts } = outcome else {
                panic!("{outcome:?}")
            };
            assert_eq!(artifacts.report.model_calls, 0);
            assert_eq!(artifacts.report.attempts.len(), targets.len());
            for attempt in artifacts.report.attempts {
                assert_eq!(attempt.action, "launch_app");
                assert_eq!(attempt.strategy, "launcher");
                assert_eq!((attempt.requested, attempt.completed), (1, 1));
                assert_eq!(attempt.code, "ok");
            }
            for (exe, app, _prior) in targets {
                assert!(summary.contains(&app.display), "{summary}");
                process::observe(exe, &app.path)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{exe} is not running"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::application;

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
