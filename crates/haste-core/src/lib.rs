//! Haste core: standalone Parakeet voice engine, window context, global
//! hotkeys, OS keychain auth (ChatGPT Responses API + OpenRouter PKCE),
//! CDP/Compi/Cua background loop, safety gate, and persisted history.

pub mod actions;
pub mod agent;
pub mod auth;
pub mod brain;
pub mod clipboard;
pub mod context;
pub mod control;
#[cfg(any(windows, target_os = "macos"))]
pub mod daemon;
pub mod dictation;
pub mod error;
pub mod hotkey;
pub mod integrations;
#[cfg(any(windows, target_os = "macos"))]
pub mod machines;
pub mod overlay;
pub mod platform;
pub mod projects;
 #[cfg(any(target_os = "macos", windows))]
 pub mod remote;
pub mod safety;
pub mod session;
pub mod skills;
pub mod sound;
pub mod storage;
pub mod timing;
pub mod trace;
pub mod voice;
pub mod which;

/// Local-only, potentially blocking inventory. Never include it wholesale in a prompt.
pub fn system_profile(settings: &storage::Settings) -> Vec<(String, String)> {
    use platform::{system, workspace};
    let mut rows = system::profile();
    let windows = workspace::windows();
    for (index, display) in workspace::displays().iter().enumerate() {
        let count = windows.iter().filter(|w| w.display == index).count();
        let primary = if display.primary { " (primary)" } else { "" };
        rows.push((
            format!("Display {}{primary}", index + 1),
            format!(
                "{} × {} at {:.0}% · origin {}, {} · {count} windows",
                display.width,
                display.height,
                display.scale * 100.0,
                display.x,
                display.y
            ),
        ));
    }
    rows.push((
        "Applications indexed".into(),
        actions::launch::count().to_string(),
    ));
    rows.push((
        "Repositories indexed".into(),
        projects::count(settings).to_string(),
    ));
    for sample in timing::summary() {
        rows.push((
            sample.label.to_owned(),
            format!(
                "Median {:.1} ms · p95 {:.1} ms · {} samples this session",
                sample.median_ms, sample.p95_ms, sample.count
            ),
        ));
    }
    rows
}
