use super::*;
use crate::actions::launch;
use crate::error::Error;
use crate::platform::workspace;
use futures_util::stream;

pub(super) async fn application(name: &str, policy: &dyn SafetyGate) -> Result<String, Failure> {
    let name = name.to_owned();
    let exe = tokio::task::spawn_blocking(move || launch::resolve_target(&name))
        .await
        .map_err(|_| Failure::Recover("Application discovery failed.".into()))??;
    // Check the resolved identity before probing the running process. The
    // normal approval and live recheck still happen before any mutation.
    if let Decision::Deny(reason) = policy.decide("launch_app", &json!({"name":exe})) {
        return Err(Failure::Recover(format!("Blocked: {reason}.")));
    }
    tokio::task::spawn_blocking(move || launch::preflight(&exe).map(|_| exe))
        .await
        .map_err(|_| Failure::Recover("Application preflight failed.".into()))?
        .map_err(Failure::from)
}

fn window_ids(args: &Value) -> Result<(u32, u64), Error> {
    let pid = args["pid"].as_u64().and_then(|n| u32::try_from(n).ok());
    match (pid, args["window_id"].as_u64()) {
        (Some(pid), Some(id)) if pid != 0 && id != 0 => Ok((pid, id)),
        _ => Err(Error::new("invalid: Select a specific app window to move.")),
    }
}

pub(super) async fn move_window(
    args: &Value,
    display: workspace::Display,
) -> Result<String, Error> {
    let (pid, window) = window_ids(args)?;
    let start = Instant::now();
    let result = tokio::task::spawn_blocking(move || workspace::move_window(pid, window, display))
        .await
        .map_err(|_| Error::new("unverified: Check the window's position before retrying."))?;
    crate::control::attempt(
        if cfg!(target_os = "macos") {
            "accessibility"
        } else {
            "win32"
        },
        1,
        u32::from(result.is_ok()),
        start.elapsed().as_millis() as u64,
        result
            .as_ref()
            .err()
            .map_or("ok", |e| crate::control::code(&e.message)),
    );
    result.map(|summary| json!({"requested":1,"completed":1,"summary":summary}).to_string())
}

fn geometry(display: &workspace::Display) -> Value {
    json!({"x":display.x,"y":display.y,"width":display.width,"height":display.height,
        "scale":display.scale,"primary":display.primary})
}

// Resolve spoken display labels locally. The model never supplies physical
// geometry, and a stale or ambiguous display must not become the default.
pub(super) fn browser_location(args: &mut Value, current: Option<usize>) -> Result<(), Error> {
    let Some(selector) = args.as_object_mut().and_then(|a| a.remove("monitor")) else {
        return Ok(());
    };
    let displays = workspace::displays();
    let display = workspace::resolve(&displays, selector.as_str().unwrap_or_default(), current)?;
    args["display"] = geometry(&display);
    args["displays"] = Value::Array(displays.iter().map(geometry).collect());
    Ok(())
}

enum WindowTarget {
    Captured,
    Named(String),
    Explicit(u32, u64),
}

fn select_window<'a>(
    target: &WindowTarget,
    context: &WindowContext,
    windows: &'a [workspace::Window],
    displays: &[workspace::Display],
    selector: Option<&str>,
    placement: bool,
) -> Result<(&'a workspace::Window, Option<workspace::Display>), Error> {
    // A move or layout names the destination. Never use that monitor to
    // choose between two source windows belonging to the same app.
    let filter = selector
        .filter(|_| !placement)
        .map(|label| workspace::resolve(displays, label, context.display))
        .transpose()?;
    let mut matches = windows.iter().filter(|w| {
        let identity = match target {
            WindowTarget::Named(exe) => w.process_name.eq_ignore_ascii_case(exe),
            WindowTarget::Captured => {
                w.pid == context.pid
                    && w.window_id == context.window_id
                    && w.process_name.eq_ignore_ascii_case(&context.process_name)
            }
            WindowTarget::Explicit(pid, id) => w.pid == *pid && w.window_id == *id,
        };
        identity && filter.is_none_or(|d| displays.get(w.display) == Some(&d))
    });
    let window = matches.next().ok_or_else(|| match target {
        WindowTarget::Named(_) => Error::new(
            "unavailable: No matching app window is available. Open the window or name another app.",
        ),
        _ => Error::new(
            "stale: I couldn't verify the original window. Bring it to the front and repeat the command.",
        ),
    })?;
    if matches.next().is_some() {
        return Err(Error::new(
            "ambiguous: Which window? Bring it to the front and repeat the command with “this window”.",
        ));
    }
    let destination = selector
        .filter(|_| placement)
        .map(|label| {
            workspace::resolve_destination(
                displays,
                label,
                context.pointer_display,
                Some(window.display),
            )
        })
        .transpose()?;
    Ok((window, destination))
}

pub(super) async fn native_target(
    args: &mut Value,
    context: &WindowContext,
    settings: &Settings,
    direct: bool,
) -> Result<Option<workspace::Display>, Failure> {
    let moving = args["op"] == "move";
    let selector = args["monitor"].as_str();
    if moving && selector.is_none() {
        return Err(Error::new("invalid: Choose a destination monitor by number.").into());
    }
    let target = if !direct {
        // A planner move requires explicit IDs. It cannot claim voice context.
        let (pid, id) = window_ids(args)?;
        WindowTarget::Explicit(pid, id)
    } else if !args["application"].is_null() {
        let name = args["application"]
            .as_str()
            .ok_or_else(|| Error::new("invalid: Say the exact name of the app to use."))?;
        let label = launch::spoken_name(name, &settings.vocabulary)?.to_owned();
        let exe = tokio::task::spawn_blocking(move || launch::window_target(&label))
            .await
            .map_err(|_| Error::new("unavailable: I couldn't check open apps. Try again."))?
            .map_err(|e| {
                if crate::control::code(&e.message) == "ambiguous" {
                    e
                } else {
                    Error::new(format!(
                        "unavailable: {} Open the app and say its exact name.",
                        e.message
                    ))
                }
            })?;
        WindowTarget::Named(exe)
    } else {
        if context.pid == std::process::id() {
            return Err(Error::new(
                "Blocked: Haste is in front. Name the app or bring its window to the front and try again.",
            ).into());
        }
        if context.pid == 0 || context.window_id == 0 || context.process_name.is_empty() {
            return Err(Error::new(
                "unavailable: Name the app or bring its window to the front and try again.",
            ).into());
        }
        WindowTarget::Captured
    };
    let only = match target {
        WindowTarget::Captured => Some((context.pid, context.window_id)),
        WindowTarget::Explicit(pid, id) => Some((pid, id)),
        WindowTarget::Named(_) => None,
    };
    let need_displays = selector.is_some();
    let (windows, displays) = tokio::task::spawn_blocking(move || {
        let mut displays = Vec::new();
        let windows = workspace::window_snapshot(only, need_displays.then_some(&mut displays));
        (windows, displays)
    })
    .await
    .map_err(|_| Error::new("unavailable: I couldn't check open windows. Try again."))?;
    let (window, destination) = select_window(
        &target,
        context,
        &windows,
        &displays,
        selector,
        moving || args.get("layout").is_some(),
    )?;
    #[cfg(target_os = "macos")]
    workspace::check_window_access(crate::platform::macos::accessibility_trusted())?;
    args["pid"] = json!(window.pid);
    args["window_id"] = json!(window.window_id);
    if let Some(map) = args.as_object_mut() {
        map.remove("application");
        map.remove("monitor");
    }
    Ok(destination)
}

pub(super) fn record_resolution_failure(action: &str, count: u32, message: &str) {
    let code = crate::control::code(message);
    let strategy = match code {
        "blocked" => "policy",
        "denied" => crate::control::strategy(action),
        _ => "routing",
    };
    crate::control::attempt(strategy, count, 0, 0, code);
}

pub(super) fn interrupted(failure: Failure) -> RunOutcome {
    match failure {
        Failure::Stop(outcome) => outcome,
        Failure::Steer(_) => RunOutcome::Cancelled,
        Failure::Recover(note) => RunOutcome::Stuck { note },
    }
}

impl AgentRun {
    // Resolve and authorize all members first. Approval prompts must never
    // compete for one task's reply channel. Only independent starts overlap.
    pub(super) async fn open_apps(&mut self, names: Vec<String>) -> RunOutcome {
        let mut prepared = Vec::with_capacity(names.len());
        let mut failures = Vec::new();
        for name in names {
            let label = match launch::spoken_name(&name, &self.settings.vocabulary) {
                Ok(label) => label,
                Err(error) => return interrupted(error.into()),
            };
            let exe = match application(label, self.gate.as_ref()).await {
                Ok(exe) => exe,
                Err(Failure::Recover(note)) => {
                    self.record_miss("launch_app", 1, &note).await;
                    return RunOutcome::Stuck {
                        note: format!("{name}: {note} Nothing was opened."),
                    };
                }
                Err(e) => return interrupted(e),
            };
            if prepared
                .iter()
                .any(|(args, _): &(Value, _)| args["name"] == exe)
            {
                continue;
            }
            let args = json!({"name":exe});
            let assessed = self.gate.assess("launch_app", &args);
            prepared.push((args, assessed));
        }
        for (args, _) in &prepared {
            match self.authorize("launch_app", args).await {
                Ok(()) => {}
                Err(Failure::Recover(note)) => {
                    self.record_miss("launch_app", 1, &note).await;
                    return RunOutcome::Stuck { note };
                }
                Err(e) => return interrupted(e),
            }
        }
        self.wait_running().await;
        if self.cancel.is_cancelled() {
            return RunOutcome::Cancelled;
        }
        if !prepared.is_empty() {
            self.first_action.get_or_insert_with(Instant::now);
            let count = prepared.len();
            let activity = if count == 1 {
                "Opening one app…".into()
            } else {
                format!("Opening {count} apps…")
            };
            self.overlay.set(PillState::ToolRunning {
                tool: "launch_app".into(),
                activity,
            });
        }
        self.app = "applications".into();
        let tools = &self.tools;
        let gate = &self.gate;
        let cancel = &self.cancel;
        let artifacts = &self.artifacts;
        let pause = &self.pause;
        let mut opened = Vec::new();
        let starts = stream::iter(prepared)
            .map(|(args, assessed)| async move {
                let result = crate::control::trace(
                    artifacts.clone(),
                    "launch_app",
                    1,
                    async {
                        let mut paused = pause.clone();
                        let _guard = loop {
                            if let Some(rx) = &mut paused {
                                rx.wait_for(|p| !*p)
                                    .await
                                    .map_err(|_| Error::new("cancelled: task stopped"))?;
                            }
                            let guard = crate::control::acquire("launch_app", &args).await;
                            if paused.as_ref().is_none_or(|rx| !*rx.borrow()) {
                                break guard;
                            }
                        };
                        if cancel.is_cancelled() || gate.assess("launch_app", &args) != assessed {
                            return Err(Error::new("blocked: task or permissions changed"));
                        }
                        tools.run("launch_app", args.clone()).await
                    },
                    |result| {
                        result
                            .as_ref()
                            .err()
                            .map_or("ok", |e| crate::control::code(&e.message))
                    },
                )
                .await;
                (args, result)
            })
            .buffered(4);
        tokio::pin!(starts);
        while let Some((args, result)) = starts.next().await {
            let app = args["name"].as_str().unwrap_or_default();
            self.steps.push(format!("launch_app: {app}"));
            match result {
                Ok(summary) => opened.push(summary),
                Err(error) => failures.push(format!("{app}: {}", error.message)),
            }
        }
        if failures.is_empty() {
            return self.done(opened.join(" "));
        }
        opened.extend(failures);
        RunOutcome::Stuck {
            note: opened.join(" "),
        }
    }

    pub(super) async fn record_miss(&self, action: &str, count: u32, message: &str) {
        crate::control::trace(
            self.artifacts.clone(),
            action,
            count,
            async { record_resolution_failure(action, count, message) },
            |_| "failed",
        )
        .await;
    }

    pub(super) async fn open_projects(
        &mut self,
        names: Vec<String>,
        browser: Option<&str>,
        monitor: Option<String>,
    ) -> RunOutcome {
        let requested = names.len();
        let settings = self.settings.clone();
        let resolved =
            tokio::task::spawn_blocking(move || crate::projects::resolve(&names, &settings))
                .await
                .unwrap_or_else(|_| Err(Error::new("Repository lookup failed.")));
        let urls = match resolved {
            Ok(urls) => urls,
            Err(e) => {
                let note = match e.fix {
                    Some(fix) => format!("{} {fix}", e.message),
                    None => e.message,
                };
                self.record_miss("browser_tabs", requested as u32, &note)
                    .await;
                return RunOutcome::Stuck { note };
            }
        };
        let mut args =
            json!({"browser":browser.unwrap_or(&self.settings.browser),"op":"create","count":1});
        if let Some(selector) = monitor {
            args["monitor"] = json!(selector);
        }
        // Pin the connector too: extension window IDs and CDP window IDs are
        // separate namespaces. Never replay an uncertain creation on the other.
        for (n, url) in urls.into_iter().enumerate() {
            args["url"] = json!(url.as_str());
            let result = match self.dispatch("browser_tabs", args.clone(), true).await {
                Ok(result) => result,
                Err(Failure::Recover(reason)) => {
                    return RunOutcome::Stuck {
                        note: format!("Verified {n} of {requested} repository tabs. {reason}"),
                    }
                }
                Err(e) => return interrupted(e),
            };
            let receipt = serde_json::from_str::<Value>(&result).unwrap_or_default();
            let Some(window) = receipt["window_id"].as_i64().filter(|n| *n > 0) else {
                return RunOutcome::Stuck {
                    note:
                        "The browser lost the destination window. Check the tabs before retrying."
                            .into(),
                };
            };
            args["window_id"] = json!(window);
            args["_via"] = if receipt["ids"].is_array() {
                json!("extension")
            } else {
                json!("cdp")
            };
        }
        self.done(format!(
            "Opened {requested} repository {}.",
            if requested == 1 { "tab" } else { "tabs" }
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use workspace::{Display, Window};

    const LEFT: Display = Display {
        x: -1200,
        y: 0,
        width: 1200,
        height: 800,
        scale: 1.0,
        primary: false,
    };
    const RIGHT: Display = Display {
        x: 0,
        primary: true,
        ..LEFT
    };

    fn window(window_id: u64, display: usize) -> Window {
        Window {
            pid: 11,
            window_id,
            display,
            process_name: "Notes".into(),
            minimized: false,
        }
    }

    #[test]
    fn placement_requires_one_named_source_even_on_a_named_destination() {
        let windows = [window(31, 0), window(32, 1)];
        let context = WindowContext::unknown();
        let target = WindowTarget::Named("notes".into());
        for selector in [None, Some("left"), Some("other")] {
            let error = select_window(&target, &context, &windows, &[LEFT, RIGHT], selector, true)
                .unwrap_err();
            assert_eq!(crate::control::code(&error.message), "ambiguous");
            assert!(error.message.contains("this window"));
        }
        // A non-placement action can explicitly filter by source monitor.
        let (selected, destination) = select_window(
            &target,
            &context,
            &windows,
            &[LEFT, RIGHT],
            Some("left"),
            false,
        )
        .unwrap();
        assert_eq!(selected.window_id, 31);
        assert_eq!(destination, None);
        let error = select_window(&target, &context, &[], &[], None, true).unwrap_err();
        assert_eq!(crate::control::code(&error.message), "unavailable");
    }

    #[test]
    fn captured_target_must_still_match_the_app_pid_and_window() {
        let mut context = WindowContext {
            pid: 11,
            window_id: 32,
            process_name: "Notes".into(),
            ..WindowContext::unknown()
        };
        let windows = [window(31, 0), window(32, 1)];
        let pick = |ctx: &WindowContext| {
            select_window(&WindowTarget::Captured, ctx, &windows, &[], None, false)
                .map(|(w, _)| w.window_id)
        };
        assert_eq!(pick(&context).unwrap(), 32);
        context.window_id = 33;
        assert!(pick(&context).is_err());
        context.window_id = 32;
        context.pid = 22;
        assert!(pick(&context).is_err());
        context.pid = 11;
        context.process_name = "Other".into();
        assert!(pick(&context).is_err());
    }

    #[test]
    fn named_placement_uses_the_matched_window_not_the_foreground_display() {
        let context = WindowContext {
            display: Some(1),
            pointer_display: Some(1),
            ..WindowContext::unknown()
        };
        let windows = [window(31, 0)];
        let (_, destination) = select_window(
            &WindowTarget::Named("Notes".into()),
            &context,
            &windows,
            &[LEFT, RIGHT],
            Some("the other monitor"),
            true,
        )
        .unwrap();
        assert_eq!(destination, Some(RIGHT));
    }

    #[tokio::test]
    async fn implicit_native_commands_do_not_target_a_window_behind_haste() {
        let context = WindowContext {
            pid: std::process::id(),
            window_id: 42,
            process_name: "haste".into(),
            ..WindowContext::unknown()
        };
        for mut args in [
            json!({"op":"move","monitor":"other"}),
            json!({"op":"minimize"}),
            json!({"layout":"left","application":null}),
        ] {
            let result = native_target(&mut args, &context, &Settings::default(), true).await;
            assert!(matches!(result, Err(Failure::Recover(note))
                if note.contains("Name the app") && crate::control::code(&note) == "blocked"));
            assert!(args.get("pid").is_none());
        }
    }
}
