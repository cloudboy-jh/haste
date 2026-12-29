//! Local usage and routing evidence. Unlike task history, events never carry
//! transcripts, window titles, tool arguments, results or provider error text.

mod store;
mod usage;

pub use crate::control::attempt;
pub use usage::{ModelCall, Usage};

use crate::error::{Error, Result};
use crate::safety;
use crate::storage::{data_dir, Settings};
use serde::{Deserialize, Serialize, Serializer};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use store::Store;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub attempts: Vec<Attempt>,
    pub model_calls: u32,
    /// Subset of model_calls executed entirely on this device.
    pub local_calls: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Attempt {
    #[serde(serialize_with = "write_action")]
    pub action: String,
    #[serde(serialize_with = "write_strategy")]
    pub strategy: String,
    pub requested: u32,
    pub completed: u32,
    pub ms: u64,
    #[serde(serialize_with = "write_code")]
    pub code: String,
}

impl Attempt {
    /// Never include tool output, app identities or provider errors in diagnostics.
    pub fn explanation(&self) -> Option<&'static str> {
        Some(match (self.action.as_str(), self.code.as_str()) {
            ("list_apps", "invalid") => "Haste couldn’t read the format of the app list.",
            ("list_apps", "unavailable") => "The running app list wasn’t available.",
            ("list_apps", "failed") => "Haste couldn’t verify the running app list.",
            ("list_windows", "invalid") => "Haste couldn’t read the format of the window list.",
            ("list_windows", "unavailable") => "The window list wasn’t available.",
            ("launch_app", "ambiguous") => "More than one app matched that name.",
            ("launch_app", "unavailable") => "Haste couldn’t find a verified copy of the app.",
            ("launch_app", "unverified") => "Haste couldn’t verify the app or confirm it opened.",
            ("desktop_report", "failed" | "unavailable") => "Haste couldn’t verify this reading.",
            (_, "blocked") => "Haste blocked this action before it ran.",
            (_, "denied") => "Permission was denied.",
            (_, "timeout") => "The action timed out. Check the result before retrying.",
            (_, "unsupported") => "This action isn’t supported on this computer.",
            (_, "stale") => "The target changed before Haste could finish.",
            (_, "uncertain" | "unverified") => "Check the result before retrying.",
            _ => return None,
        })
    }
}

// Tool names originate in part from the model and external drivers. Even an
// identifier-looking string could contain user data. Only persist known labels.
fn known_action(value: &str) -> bool {
    matches!(
        value,
        "browser_tabs"
            | "native_action"
            | "arrange_window"
            | "media_control"
            | "haste_settings"
            | "desktop_report"
            | "clipboard_write"
            | "clipboard_read"
            | "launch_app"
            | "compi_send_message"
            | "cdp_navigate"
            | "cdp_eval"
            | "kill_app"
            | "browser_dialog"
            | "browser_set_input_files"
            | "browser_download"
            | "hotkey"
            | "press_key"
            | "check_field"
            | "type_text"
            | "set_value"
            | "cdp_type"
            | "browser_type"
            | "invoke_menu"
            | "browser_click"
            | "browser_pointer"
            | "click"
            | "double_click"
            | "right_click"
            | "cdp_click"
            | "browser_select"
            | "drag"
            | "scroll"
            | "batch"
            | "run_steps"
    ) || safety::READ_ONLY_TOOLS.contains(&value)
        || safety::VISUAL_TOOLS.contains(&value)
}

fn known_strategy(value: &str) -> bool {
    matches!(
        value,
        "cdp"
            | "extension"
            | "uia"
            | "accessibility"
            | "media"
            | "haste"
            | "win32"
            | "cua"
            | "screenshot"
            | "clipboard"
            | "launcher"
            | "policy"
            | "compi"
            | "routing"
    )
}

fn write_action<S: Serializer>(value: &str, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(if known_action(value) { value } else { "other" })
}

fn write_strategy<S: Serializer>(value: &str, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(if known_strategy(value) {
        value
    } else {
        "other"
    })
}

fn write_code<S: Serializer>(value: &str, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(match value {
        "ok" | "unavailable" | "partial" | "timeout" | "failed" | "error" | "unverified"
        | "uncertain" | "ambiguous" | "blocked" | "denied" | "cancelled" | "unsupported"
        | "invalid" | "not_found" | "disconnected" | "stale" | "no_effect" => value,
        _ => "error",
    })
}

/// Only an executable basename, never a path or the foreground window title.
pub(crate) fn application(app: &str, settings: &Settings) -> Option<String> {
    let app = app.trim();
    let stem = safety::executable(app);
    if stem.is_empty()
        || stem.len() > 64
        || app.contains("://")
        || settings.is_excluded(stem)
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_+.".contains(&b))
    {
        return None;
    }
    let exe = app
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("exe"));
    if !exe
        && !settings.is_allowlisted(stem)
        && !["notepad", "brave", "chrome"]
            .iter()
            .any(|n| stem.eq_ignore_ascii_case(n))
    {
        return None;
    }
    let mut name = stem.to_ascii_lowercase();
    if exe {
        name.push_str(".exe");
    }
    Some(name)
}

#[derive(Debug, Default)]
pub struct Profile {
    pub words: u64,
    pub dictations: u64,
    pub tasks: u64,
    pub successes: u64,
    pub actions: u64,
    pub local_tasks: u64,
    pub model_calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost: Option<f64>,
    pub apps: Vec<(String, u64, u64)>,
    pub strategies: Vec<StrategyStats>,
}

#[derive(Debug, Default)]
pub struct StrategyStats {
    pub strategy: String,
    pub attempts: u64,
    pub verified: u64,
    pub elapsed_ms: u64,
}

#[derive(Serialize, Deserialize)]
struct Entry<'a> {
    at_ms: u64,
    event: Event<'a>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Event<'a> {
    Trace(Box<crate::trace::Trace>),
    Dictation {
        words: u64,
        ms: u64,
    },
    Task {
        app: Option<String>,
        ok: bool,
        learn: bool,
        report: Cow<'a, Report>,
    },
}

// Unit sessions must not read or write the installed app's diagnostics.
#[cfg(test)]
thread_local! {
    pub(crate) static TRACE_DIR: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn trace_store() -> Option<(Store, Settings)> {
    #[cfg(test)]
    return TRACE_DIR.with_borrow(|path| {
        path.clone()
            .map(|dir| (Store::new(dir), Settings::default()))
    });
    #[cfg(not(test))]
    Some((Store::new(data_dir()), Settings::load()))
}

pub(crate) fn save_trace(trace: Box<crate::trace::Trace>) -> Result<()> {
    if let Some((store, settings)) = trace_store() {
        store.append(&settings, Event::Trace(trace))?;
    }
    Ok(())
}

pub(crate) fn traces() -> Result<Vec<crate::trace::Trace>> {
    let Some((store, settings)) = trace_store() else {
        return Ok(Vec::new());
    };
    Ok(store
        .load(&settings)?
        .into_iter()
        .rev()
        .filter_map(|entry| match entry.event {
            Event::Trace(trace) => Some(*trace),
            _ => None,
        })
        .collect())
}

pub(crate) fn dictation(words: usize, ms: u64) -> bool {
    let settings = Settings::load();
    Store::new(data_dir())
        .append(
            &settings,
            Event::Dictation {
                words: words as u64,
                ms,
            },
        )
        .is_ok()
        && settings.statistics
        && settings.retention_days != 0
}

pub fn record(app: &str, ok: bool, report: &Report, settings: &Settings) -> Result<()> {
    Store::new(data_dir()).append(
        settings,
        Event::Task {
            app: application(app, settings),
            ok,
            learn: settings.learning,
            report: Cow::Borrowed(report),
        },
    )
}

pub fn clear() -> Result<()> {
    crate::timing::clear();
    Store::new(data_dir()).clear()
}

pub fn export() -> Result<String> {
    let entries = Store::new(data_dir()).load(&Settings::load())?;
    serde_json::to_string_pretty(&entries)
        .map_err(|e| Error::new(format!("could not export statistics: {e}")))
}

pub fn profile(settings: &Settings) -> Result<Profile> {
    Ok(aggregate(&Store::new(data_dir()).load(settings)?))
}

fn aggregate(entries: &[Entry<'_>]) -> Profile {
    let mut stats = Profile::default();
    let mut apps = HashMap::<&str, (u64, u64)>::new();
    let mut strategies = HashMap::<&str, StrategyStats>::new();
    let mut cost = Some(0.0);
    for entry in entries {
        match &entry.event {
            Event::Trace(_) => continue,
            Event::Dictation { words, .. } => {
                stats.words = stats.words.saturating_add(*words);
                stats.dictations += 1;
            }
            Event::Task {
                app, ok, report, ..
            } => {
                stats.tasks += 1;
                stats.successes += u64::from(*ok);
                if let Some(app) = app {
                    let counts = apps.entry(safety::executable(app)).or_default();
                    counts.0 += 1;
                    counts.1 += u64::from(*ok);
                }
                for attempt in &report.attempts {
                    stats.actions += u64::from(attempt.completed.min(attempt.requested));
                    let row = strategies.entry(&attempt.strategy).or_default();
                    row.attempts += 1;
                    row.elapsed_ms = row.elapsed_ms.saturating_add(attempt.ms);
                    row.verified += u64::from(
                        attempt.requested > 0
                            && attempt.completed == attempt.requested
                            && attempt.code == "ok",
                    );
                }
                stats.input_tokens = stats.input_tokens.saturating_add(report.input_tokens);
                stats.output_tokens = stats.output_tokens.saturating_add(report.output_tokens);
                if report.model_calls == report.local_calls {
                    stats.local_tasks += 1;
                }
                if report.model_calls > 0 {
                    stats.model_calls += u64::from(report.model_calls);
                    cost = cost
                        .zip(report.cost)
                        .map(|(sum, n)| sum + n)
                        .filter(|n| n.is_finite() && *n >= 0.0);
                }
            }
        }
    }
    if stats.model_calls > 0 {
        stats.cost = cost;
    }
    stats.apps = apps
        .into_iter()
        .map(|(app, (tasks, successes))| (app.to_owned(), tasks, successes))
        .collect();
    stats
        .apps
        .sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    stats.strategies = strategies
        .into_iter()
        .map(|(name, row)| StrategyStats {
            strategy: name.into(),
            ..row
        })
        .collect();
    stats.strategies.sort_unstable_by(|a, b| {
        b.attempts
            .cmp(&a.attempts)
            .then(a.strategy.cmp(&b.strategy))
    });
    stats
}

pub fn preferred(app: &str, action: &str) -> Option<String> {
    let settings = Settings::load();
    if !settings.learning || !settings.statistics || !known_action(action) {
        return None;
    }
    let app = application(app, &settings)?;
    let entries = Store::new(data_dir()).load(&settings).ok()?;
    preference(&entries, safety::executable(&app), action).map(str::to_owned)
}

// A newer unsuccessful attempt invalidates that strategy's previous success.
// Never learn from a partial action, a policy check or an unverified task.
fn preference<'a>(entries: &'a [Entry<'_>], app: &str, action: &str) -> Option<&'a str> {
    let mut seen = HashSet::new();
    for entry in entries.iter().rev() {
        let Event::Task {
            app: Some(name),
            ok,
            learn: true,
            report,
        } = &entry.event
        else {
            continue;
        };
        if safety::executable(name) != app {
            continue;
        }
        for attempt in report.attempts.iter().rev() {
            let strategy = attempt.strategy.as_str();
            if attempt.action == action
                && known_strategy(strategy)
                && !matches!(strategy, "policy" | "routing")
                && seen.insert(strategy)
                && *ok
                && attempt.code == "ok"
                && attempt.requested > 0
                && attempt.completed == attempt.requested
            {
                return Some(strategy);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
