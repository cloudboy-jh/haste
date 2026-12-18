//! Haste core: standalone Parakeet voice engine, window context, global
//! hotkeys, OS keychain auth (ChatGPT Responses API + OpenRouter PKCE),
//! CDP/Compi/Cua background loop, safety gate, and persisted history.

pub mod agent;
pub mod auth;
pub mod clipboard;
pub mod compi;
pub mod context;
pub mod control;
pub mod dictation;
pub mod error;
pub mod events;
pub mod hotkey;
pub mod intelligence;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod native;
pub mod overlay;
pub mod projects;
pub mod session;
pub mod skills;
pub mod sound;
pub mod storage;
pub mod system;
pub mod timing;
pub mod voice;
pub mod which;
pub mod workspace;

/// Local-only, potentially blocking inventory. Never include it wholesale in a prompt.
pub fn system_profile(settings: &storage::Settings) -> Vec<(String, String)> {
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
        agent::launch::count().to_string(),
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
