//! macOS application discovery and background launch through `open -g`.
//! Only installed `.app` bundles are launched; names never become shell input.

use super::{application, Project};
use crate::error::{Error, Result};
use crate::macos;
use crate::storage::Settings;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

struct MacApp {
    key: String,
    display: String,
    bundle: PathBuf,
}

fn known(display: &str) -> Option<(&'static str, &'static str)> {
    let lower = display.to_ascii_lowercase();
    Some(match lower.as_str() {
        "brave browser" => ("brave.exe", "Brave Browser"),
        "google chrome" => ("chrome.exe", "Google Chrome"),
        "microsoft edge" => ("msedge.exe", "Microsoft Edge"),
        "firefox" | "mozilla firefox" => ("firefox.exe", "Mozilla Firefox"),
        "visual studio code" => ("code.exe", "Visual Studio Code"),
        "cursor" => ("cursor.exe", "Cursor"),
        "zed" => ("zed.exe", "Zed"),
        "spotify" => ("spotify.exe", "Spotify"),
        "steam" => ("steam.exe", "Steam"),
        "terminal" => ("terminal.exe", "Terminal"),
        "iterm2" => ("iterm2.exe", "iTerm2"),
        "compi" => ("compi.exe", "Compi"),
        _ => return None,
    })
}

fn scan_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/Applications/Utilities"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Applications"));
    }
    dirs
}

static CATALOG: LazyLock<Vec<MacApp>> = LazyLock::new(|| {
    let mut apps = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();
    for dir in scan_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let bundle = entry.path();
            if bundle.extension().and_then(|e| e.to_str()) != Some("app") || !bundle.is_dir() {
                continue;
            }
            if !seen_paths.insert(bundle.clone()) {
                continue;
            }
            let Some(name) = bundle
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty() && s.len() <= 120)
            else {
                continue;
            };
            let (key, display) = known(name)
                .map(|(key, display)| (key.to_string(), display.to_string()))
                .unwrap_or_else(|| (name.to_string(), name.to_string()));
            apps.push(MacApp {
                key,
                display,
                bundle,
            });
        }
    }
    apps.sort_by(|a, b| a.display.to_ascii_lowercase().cmp(&b.display.to_ascii_lowercase()));
    apps
});

fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn valid_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed == name
        && name.len() <= 100
        && !name.chars().any(|c| c.is_control())
        && !name.contains(['/', '\\', '\0'])
        && !name.contains("..")
}

fn catalog() -> &'static [MacApp] {
    &CATALOG
}

fn find_key(key: &str) -> Option<&'static MacApp> {
    catalog().iter().find(|app| app.key.eq_ignore_ascii_case(key))
}

pub(super) fn resolve(name: &str) -> Result<(String, String)> {
    if !valid_name(name) {
        return Err(Error::new(
            "Application discovery requires an exact installed app name.",
        ));
    }
    if let Some((exe, display)) = application(name) {
        let app = find_key(exe).ok_or_else(|| {
            Error::with_fix(
                format!("{display} is not installed."),
                format!("Install {display} in /Applications, then try again."),
            )
        })?;
        return Ok((app.key.clone(), app.display.clone()));
    }
    let target = normalize(name);
    let mut matches = catalog().iter().filter(|app| {
        app.key.eq_ignore_ascii_case(name)
            || app.display.eq_ignore_ascii_case(name)
            || normalize(&app.display) == target
    });
    let Some(first) = matches.next() else {
        return Err(Error::with_fix(
            format!("{name} is not installed in /Applications."),
            "Install the app or use its exact name from Applications.",
        ));
    };
    if matches.next().is_some() {
        return Err(Error::new(format!(
            "More than one installed app matches {name}. Use the exact app name."
        )));
    }
    Ok((first.key.clone(), first.display.clone()))
}

pub(super) fn resolve_target(name: &str) -> Result<String> {
    resolve(name).map(|(exe, _)| exe)
}

pub(super) fn count() -> usize {
    catalog().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_keys_match_gate_and_grammar_names() {
        assert_eq!(known("Google Chrome"), Some(("chrome.exe", "Google Chrome")));
        assert_eq!(known("Brave Browser"), Some(("brave.exe", "Brave Browser")));
        assert_eq!(known("Visual Studio Code"), Some(("code.exe", "Visual Studio Code")));
        assert_eq!(known("Finder"), None);
    }

    #[test]
    fn names_are_never_paths_or_commands() {
        for name in ["", " Brave", "Brave/Chrome", "../Brave", "Brave\\x", "Brave\0"] {
            assert!(!valid_name(name), "{name:?}");
        }
        assert!(valid_name("Visual Studio Code"));
        assert_eq!(normalize("VS Code"), "vscode");
    }
}

fn canonical_process(app: &MacApp) -> String {
    macos::canonical_app_name(&app.display)
}

fn launch_bundle(bundle: &std::path::Path, args: &[&std::ffi::OsStr]) -> Result<()> {
    if !bundle.is_dir() || bundle.extension().and_then(|e| e.to_str()) != Some("app") {
        return Err(Error::new("The selected application is no longer installed."));
    }
    let output = std::process::Command::new("/usr/bin/open")
        .arg("-g")
        .arg("-a")
        .arg(bundle)
        .args(args)
        .output()
        .map_err(|e| Error::new(format!("could not launch {}: {e}", bundle.display())))?;
    if !output.status.success() {
        return Err(Error::new(format!(
            "could not launch {}: {}",
            bundle.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

pub(super) async fn open(exe: &str) -> Result<String> {
    let exe = exe.to_owned();
    tokio::task::spawn_blocking(move || open_blocking(&exe))
        .await
        .map_err(|e| Error::new(format!("Application launch failed: {e}")))?
}

fn open_blocking(exe: &str) -> Result<String> {
    let app = find_key(exe).ok_or_else(|| {
        Error::new(format!(
            "Application discovery requires an installed app ({exe})."
        ))
    })?;
    if !crate::workspace::interactive() {
        return Err(Error::new("Unlock your Mac before starting an application."));
    }
    let before = macos::frontmost_pid();
    launch_bundle(&app.bundle, &[])?;
    let process = canonical_process(app);
    let start = Instant::now();
    let mut running_since = None;
    loop {
        if macos::frontmost_pid() != before
            && macos::frontmost_app().is_some_and(|front| front.name.eq_ignore_ascii_case(&process))
        {
            return Err(Error::new(format!(
                "unverified: launching {} took focus. Bring Haste forward again.",
                app.display
            )));
        }
        let window_found = crate::workspace::windows()
            .iter()
            .any(|window| window.process_name.eq_ignore_ascii_case(&process));
        if window_found {
            return Ok(format!("Opened {}.", app.display));
        }
        if macos::app_running(&app.bundle) {
            if running_since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(2)
            {
                return Ok(format!("Started {} in the background.", app.display));
            }
        } else {
            running_since = None;
        }
        if start.elapsed() >= Duration::from_secs(3) {
            return Err(Error::with_fix(
                format!("Started {}, but couldn't verify it running.", app.display),
                "Check that the app opens normally, then try again.",
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub(super) async fn open_project(project: Project) -> Result<String> {
    tokio::task::spawn_blocking(move || open_project_blocking(project))
        .await
        .map_err(|e| Error::new(format!("Project launch failed: {e}")))?
}

fn open_project_blocking(project: Project) -> Result<String> {
    let app = find_key("code.exe").ok_or_else(|| {
        Error::with_fix(
            "Visual Studio Code is not installed.",
            "Install Visual Studio Code in /Applications, then try again.",
        )
    })?;
    let folder = project
        .path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::new("Cannot identify the project folder."))?;
    let editor_windows = || {
        crate::workspace::windows()
            .into_iter()
            .filter(|window| window.process_name.eq_ignore_ascii_case("code"))
    };
    let matches_project = |window: &crate::workspace::Window| {
        macos::window_title(window.pid, window.window_id)
            .is_some_and(|title| super::project::code_title_matches(&title, folder))
    };
    let previous: Vec<_> = editor_windows().collect();
    if previous.iter().any(matches_project) {
        return Err(Error::new(
            "A VS Code window already has that project name. No duplicate was opened.",
        ));
    }
    project.revalidate(&Settings::load().project_roots)?;
    if !crate::workspace::interactive() {
        return Err(Error::new("Unlock your Mac before opening a project."));
    }
    let before = macos::frontmost_pid();
    launch_bundle(&app.bundle, &[project.path.as_os_str()])?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(150));
        if macos::frontmost_pid() != before
            && macos::frontmost_app().is_some_and(|front| front.name.eq_ignore_ascii_case("code"))
        {
            return Err(Error::new(
                "unverified: opening the project took focus. Bring Haste forward again.",
            ));
        }
        let matching: Vec<_> = editor_windows()
            .filter(|window| {
                !previous
                    .iter()
                    .any(|p| p.pid == window.pid && p.window_id == window.window_id)
                    && matches_project(window)
            })
            .collect();
        if matching.len() > 1 {
            break;
        }
        if let Some(window) = matching.first() {
            if window.process_name.eq_ignore_ascii_case("code") {
                return Ok("Opened the configured project in VS Code.".into());
            }
        }
    }
    Err(Error::new(
        "unverified: couldn't confirm the project in a new VS Code window. Check the editor before retrying.",
    ))
}
