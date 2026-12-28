//! Per-target mutation ownership and per-dispatch receipts. No process-wide active task.
use crate::error::{Error, Result};
use crate::storage::events::Attempt;
use crate::storage::DevArtifacts;
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::Instant;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

pub type Reservation = OwnedMutexGuard<()>;
static TARGETS: LazyLock<Mutex<HashMap<String, Weak<AsyncMutex<()>>>>> =
    LazyLock::new(Default::default);

fn lock(key: String) -> Arc<AsyncMutex<()>> {
    let mut targets = TARGETS.lock().unwrap();
    if let Some(active) = targets.get(&key).and_then(Weak::upgrade) {
        return active;
    }
    targets.retain(|_, weak| weak.strong_count() != 0);
    let active = Arc::new(AsyncMutex::new(()));
    targets.insert(key, Arc::downgrade(&active));
    active
}

// Blocking process creation can outlive a cancelled dispatch. Hold a second,
// per-image reservation inside the worker until startup has been verified.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) async fn starting(exe: &str) -> Reservation {
    lock(format!("starting:{exe}")).lock_owned().await
}

fn app_key(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    format!("app:{}", name.trim_end_matches(".exe"))
}

fn process_key(pid: u32) -> String {
    crate::context::process_name_for_pid(pid).map_or_else(|| format!("pid:{pid}"), |s| app_key(&s))
}

pub fn reserve(pid: u32) -> Result<Reservation> {
    lock(process_key(pid)).try_lock_owned().map_err(|_| {
        Error::new("The target is busy. Try dictation again when the action finishes.")
    })
}

pub(crate) async fn acquire(tool: &str, args: &Value) -> Option<Reservation> {
    use crate::safety::READ_ONLY_TOOLS;
    if READ_ONLY_TOOLS.contains(&tool)
        || matches!(args["op"].as_str(), Some("inspect" | "list" | "localhost"))
            && matches!(tool, "browser_tabs" | "native_action")
    {
        return None;
    }
    let key = match tool {
        "browser_tabs" => app_key(args["browser"].as_str()?),
        "launch_app" => app_key(args["name"].as_str()?),
        "media_control" => "media".into(),
        "haste_settings" => "haste_settings".into(),
        "clipboard_read" | "clipboard_write" => "clipboard".into(),
        _ if tool.starts_with("compi_") => app_key("compi"),
        _ if tool.starts_with("cdp_") => "isolated-browser".into(),
        _ => process_key(
            args.get("target").unwrap_or(args)["pid"]
                .as_u64()?
                .try_into()
                .ok()?,
        ),
    };
    Some(lock(key).lock_owned().await)
}

struct Trace {
    artifacts: Arc<Mutex<DevArtifacts>>,
    action: String,
    recorded: std::cell::Cell<bool>,
}

tokio::task_local! { static TRACE: Trace; }

pub fn attempt(strategy: &str, requested: u32, completed: u32, ms: u64, code: &str) {
    let _ = TRACE.try_with(|trace| {
        trace.recorded.set(true);
        trace
            .artifacts
            .lock()
            .unwrap()
            .report
            .attempts
            .push(Attempt {
                action: trace.action.clone(),
                strategy: strategy.into(),
                requested,
                completed,
                ms,
                code: code.into(),
            });
    });
}

pub(crate) fn code(message: &str) -> &'static str {
    match message.split(':').next().unwrap_or_default() {
        "unavailable" => "unavailable",
        "invalid" => "invalid",
        "disconnected" => "disconnected",
        "partial" => "partial",
        "uncertain" => "uncertain",
        "ambiguous" => "ambiguous",
        "unverified" => "unverified",
        "timeout" => "timeout",
        "denied" => "denied",
        "stale" => "stale",
        "no_effect" => "no_effect",
        "unsupported" => "unsupported",
        "Blocked" | "blocked" => "blocked",
        _ => "failed",
    }
}

pub(crate) fn strategy(tool: &str) -> &'static str {
    match tool {
        "native_action" | "arrange_window" if cfg!(target_os = "macos") => "accessibility",
        "native_action" => "uia",
        "arrange_window" => "win32",
        "media_control" => "media",
        "haste_settings" | "desktop_report" => "haste",
        "list_apps" if cfg!(target_os = "macos") => "haste",
        "list_apps" if cfg!(windows) => "win32",
        "browser_tabs" => "cdp",
        "launch_app" => "launcher",
        "clipboard_write" | "clipboard_read" => "clipboard",
        "zoom" => "screenshot",
        _ if tool.starts_with("cdp_") => "cdp",
        _ if tool.starts_with("compi_") => "compi",
        _ => "cua",
    }
}

pub(crate) async fn trace<T>(
    artifacts: Arc<Mutex<DevArtifacts>>,
    action: &str,
    requested: u32,
    operation: impl Future<Output = T>,
    outcome: impl FnOnce(&T) -> &'static str,
) -> T {
    struct Receipt {
        start: Instant,
        requested: u32,
        code: &'static str,
    }
    impl Drop for Receipt {
        fn drop(&mut self) {
            TRACE.with(|trace| {
                if trace.recorded.get() {
                    return;
                }
                // User refusals record a policy attempt at the approval prompt.
                // A platform denial belongs to the driver that required access.
                let via = if self.code == "blocked" {
                    "policy"
                } else {
                    strategy(&trace.action)
                };
                attempt(
                    via,
                    self.requested,
                    if self.code == "ok" { self.requested } else { 0 },
                    self.start.elapsed().as_millis() as u64,
                    self.code,
                );
            });
        }
    }
    TRACE
        .scope(
            Trace {
                artifacts,
                action: action.into(),
                recorded: std::cell::Cell::new(false),
            },
            async move {
                let mut receipt = Receipt {
                    start: Instant::now(),
                    requested,
                    code: "cancelled",
                };
                let result = operation.await;
                receipt.code = outcome(&result);
                result
            },
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[tokio::test]
    async fn dictation_blocks_only_conflicting_mutations() {
        let pid = std::process::id();
        let held = reserve(pid).unwrap();
        let args = json!({"target":{"pid":pid,"window_id":12}});
        assert!(reserve(pid).is_err());
        assert!(acquire("get_window_state", &args).await.is_none());
        let mut waiting = Box::pin(acquire("click", &args));
        assert!(futures_util::poll!(&mut waiting).is_pending());
        let other = acquire("clipboard_write", &json!({})).await.unwrap();
        drop(held);
        assert!(waiting.await.is_some());
        drop(other);
    }

    #[tokio::test]
    async fn missing_window_access_is_not_a_policy_refusal_or_execution_failure() {
        let artifacts = Arc::new(Mutex::new(DevArtifacts::default()));
        let result = trace(
            artifacts.clone(),
            "arrange_window",
            1,
            async { crate::platform::workspace::check_window_access(false) },
            |result| result.as_ref().err().map_or("ok", |e| code(&e.message)),
        )
        .await;
        let error = result.unwrap_err();
        assert!(error.message.contains("Privacy & Security → Accessibility"));
        let data = artifacts.lock().unwrap();
        let receipt = &data.report.attempts[0];
        assert_eq!(receipt.code, "denied");
        assert_ne!(receipt.strategy, "policy");
        assert_eq!(receipt.completed, 0);
    }

    #[tokio::test]
    async fn a_cancelled_action_preserves_counts_without_an_invented_success() {
        let artifacts = Arc::new(Mutex::new(DevArtifacts::default()));
        let mut action = Box::pin(trace(
            artifacts.clone(),
            "browser_tabs",
            3,
            std::future::pending::<()>(),
            |_| "ok",
        ));
        assert!(futures_util::poll!(&mut action).is_pending());
        drop(action);
        let data = artifacts.lock().unwrap();
        let receipt = &data.report.attempts[0];
        assert_eq!(
            (receipt.requested, receipt.completed, receipt.code.as_str()),
            (3, 0, "cancelled")
        );
    }

    #[tokio::test]
    async fn parallel_launches_keep_individual_receipts_in_one_task() {
        let artifacts = Arc::new(Mutex::new(DevArtifacts::default()));
        tokio::join!(
            trace(
                artifacts.clone(),
                "launch_app",
                1,
                tokio::task::yield_now(),
                |_| "ok"
            ),
            trace(artifacts.clone(), "launch_app", 1, async {}, |_| {
                "unavailable"
            })
        );
        let data = artifacts.lock().unwrap();
        let attempts = &data.report.attempts;
        assert_eq!(attempts.len(), 2);
        assert!(attempts.iter().any(|a| a.completed == 1 && a.code == "ok"));
        assert!(attempts
            .iter()
            .any(|a| a.completed == 0 && a.code == "unavailable"));
    }

    #[tokio::test]
    async fn strategies_do_not_leak_between_concurrent_tasks_or_double_count() {
        let first = Arc::new(Mutex::new(DevArtifacts::default()));
        let other = Arc::new(Mutex::new(DevArtifacts::default()));
        tokio::join!(
            trace(
                first.clone(),
                "browser_tabs",
                3,
                async {
                    attempt("cdp", 3, 0, 1, "unavailable");
                    tokio::task::yield_now().await;
                    attempt("extension", 3, 2, 9, "partial");
                },
                |_| "failed"
            ),
            trace(other.clone(), "native_action", 1, async {}, |_| "blocked")
        );
        let a = first.lock().unwrap();
        let b = other.lock().unwrap();
        assert_eq!(
            a.report
                .attempts
                .iter()
                .map(|a| (a.strategy.as_str(), a.completed))
                .collect::<Vec<_>>(),
            [("cdp", 0), ("extension", 2)]
        );
        assert_eq!(b.report.attempts.len(), 1);
        assert_eq!(b.report.attempts[0].code, "blocked");
    }
}
