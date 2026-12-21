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

pub(super) async fn move_window(
    args: &Value,
    display: workspace::Display,
) -> Result<String, Error> {
    let pid = args["pid"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&p| p != 0)
        .ok_or_else(|| Error::new("Select a process to move."))?;
    let window = args["window_id"]
        .as_u64()
        .filter(|&id| id != 0)
        .ok_or_else(|| Error::new("Select a window to move."))?;
    let start = Instant::now();
    let result = tokio::task::spawn_blocking(move || workspace::move_window(pid, window, display))
        .await
        .map_err(|_| Error::new("Could not verify window placement."))?;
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
    let display = workspace::resolve_display(selector.as_str().unwrap_or_default(), current)?;
    let displays = workspace::displays();
    args["display"] = geometry(&display);
    args["displays"] = Value::Array(displays.iter().map(geometry).collect());
    Ok(())
}

pub(super) async fn native_target(
    args: &mut Value,
    context: &WindowContext,
    settings: &Settings,
) -> Result<(), Failure> {
    let desired = args["monitor"]
        .as_str()
        .map(|label| workspace::resolve_display(label, context.display))
        .transpose()?;
    if let Some(name) = args["application"].as_str() {
        let label = launch::spoken_name(name, &settings.vocabulary)?.to_owned();
        let exe = tokio::task::spawn_blocking(move || launch::window_target(&label))
            .await
            .map_err(|_| Error::new("Could not identify the app."))??;
        let index = desired
            .as_ref()
            .map(|d| {
                workspace::displays()
                    .iter()
                    .position(|m| (m.x, m.y) == (d.x, d.y))
                    .ok_or_else(|| Error::new("The display layout changed. Repeat the command."))
            })
            .transpose()?;
        let windows = tokio::task::spawn_blocking(workspace::windows)
            .await
            .map_err(|_| Error::new("Could not identify the app window."))?;
        let mut candidates = windows.iter().filter(|w| {
            w.process_name.eq_ignore_ascii_case(&exe) && index.is_none_or(|i| w.display == i)
        });
        let window = candidates.next().ok_or_else(|| {
            Error::new(format!(
                "No open window matched {name}. Which app should I use?"
            ))
        })?;
        if candidates.next().is_some() {
            return Err(
                Error::new("Multiple windows match. Specify an app on a single display.").into(),
            );
        }
        args["pid"] = json!(window.pid);
        args["window_id"] = json!(window.window_id);
    } else {
        if context.pid == 0 || context.window_id == 0 {
            return Err(Error::new("Name the app to use from the desktop.").into());
        }
        if let Some(d) = desired {
            let displays = workspace::displays();
            let matches = workspace::windows().iter().any(|w| {
                w.window_id == context.window_id
                    && w.pid == context.pid
                    && displays
                        .get(w.display)
                        .is_some_and(|m| (m.x, m.y) == (d.x, d.y))
            });
            if !matches {
                return Err(Error::new("The original window isn't on that display.").into());
            }
        }
        args["pid"] = json!(context.pid);
        args["window_id"] = json!(context.window_id);
    }
    if let Some(map) = args.as_object_mut() {
        map.remove("application");
        map.remove("monitor");
    }
    Ok(())
}

pub(super) async fn move_destination(
    selector: &str,
    args: &Value,
    context: &WindowContext,
) -> Result<workspace::Display, Failure> {
    // "Here" means the pointer at capture, never the foreground app or primary
    // monitor. "Other" is relative to the actual source window.
    let reference = if selector.trim().eq_ignore_ascii_case("other") {
        let pid = args["pid"].as_u64();
        let window_id = args["window_id"].as_u64();
        tokio::task::spawn_blocking(workspace::windows)
            .await
            .map_err(|_| Error::new("Could not identify the source display."))?
            .iter()
            .find(|w| Some(u64::from(w.pid)) == pid && Some(w.window_id) == window_id)
            .map(|w| w.display)
    } else {
        context.pointer_display
    };
    Ok(workspace::resolve_display(selector, reference)?)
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
            async {
                let code = crate::control::code(message);
                crate::control::attempt(
                    if code == "blocked" {
                        "policy"
                    } else {
                        "routing"
                    },
                    count,
                    0,
                    0,
                    code,
                );
            },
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
