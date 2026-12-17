//! One dispatch path for local commands and planner calls. Policy annotations
//! are derived from the target and never forwarded as tool arguments.
use super::*;
use crate::agent::direct;
use crate::agent::gate::Assessment;
use crate::agent::launch::Project;
use std::borrow::Cow;

enum Binding {
    Tool,
    Move(crate::workspace::Display),
    Editor(Project),
}

struct Prepared {
    binding: Binding,
    assessment: Assessment,
}

pub(super) enum Failure {
    Recover(String),
    Stop(RunOutcome),
    Steer(String),
}

impl From<crate::error::Error> for Failure {
    fn from(e: crate::error::Error) -> Self {
        Self::Recover(e.message)
    }
}

// Do not send excluded window titles, launcher command lines, or duplicate
// legacy listings to the model during discovery.
fn discovery(gate: &dyn SafetyGate, name: &str, text: &str) -> Result<String, Failure> {
    let key = if name == "list_apps" {
        "apps"
    } else {
        "windows"
    };
    let mut data: Value = serde_json::from_str(text)
        .map_err(|_| Failure::Recover("Could not read the app list.".into()))?;
    let rows = data
        .get_mut(key)
        .and_then(Value::as_array_mut)
        .ok_or_else(|| Failure::Recover("No app listing available.".into()))?;
    rows.retain_mut(|row| {
        let Some(pid) = row["pid"].as_u64().filter(|pid| *pid > 0) else {
            return false;
        };
        if gate.decide("list_windows", &json!({"pid":pid})) != Decision::Allow {
            return false;
        }
        if let Some(fields) = row.as_object_mut() {
            fields.retain(|k, _| {
                matches!(
                    k.as_str(),
                    "name" | "app_name" | "title" | "pid" | "window_id" | "minimized" | "bounds"
                )
            });
        }
        true
    });
    Ok(json!({(key):rows}).to_string())
}

impl AgentRun {
    fn record_denial(&self, args: &Value) {
        let count = args["count"]
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .unwrap_or(1);
        crate::control::attempt("policy", count, 0, 0, "denied");
    }

    pub(super) async fn authorize(&mut self, name: &str, args: &Value) -> Result<(), Failure> {
        let gate = self.gate.as_ref();
        match self.permissions.decide(gate, name, args) {
            Decision::Allow => Ok(()),
            Decision::Deny(reason) => Err(Failure::Recover(format!(
                "Blocked: {reason}. Do not repeat this call."
            ))),
            Decision::Ask(action) => {
                let (respond, decision) = oneshot::channel();
                self.events
                    .send(RunEvent::NeedsApproval { action, respond })
                    .map_err(|_| Failure::Stop(RunOutcome::Cancelled))?;
                let approved = tokio::select! {
                    biased;
                    msg = self.steer.recv() => {
                        return Err(match msg {
                            Some(SteerMsg::Steer(text)) => Failure::Steer(text),
                            _ => Failure::Stop(RunOutcome::Cancelled),
                        });
                    }
                    result = decision => result.unwrap_or(false),
                };
                let current = self.permissions.remember(gate, name, args, approved);
                if !approved {
                    self.record_denial(args);
                    self.steps.push(format!("Denied: {name}"));
                    return Err(Failure::Stop(RunOutcome::Cancelled));
                }
                if !current {
                    return Err(Failure::Stop(RunOutcome::Stuck {
                        note: "The target or permissions changed. Please try again.".into(),
                    }));
                }
                Ok(())
            }
        }
    }

    // Validate targets and collect all approvals before the first mutation.
    // Keep resolved identities, not names to look up again after the prompt.
    pub(super) async fn sequence(&mut self, commands: &[Direct]) -> Result<String, Failure> {
        if let [command] = commands {
            let (name, args) = command.call();
            let result = self.dispatch(name, args, true).await?;
            return Ok(command.summary(&result)?);
        }
        let mut ready = Vec::with_capacity(commands.len());
        for command in commands {
            let (name, mut args) = command.call();
            let binding = match self.resolve_tool(name, &mut args, true).await {
                Ok(binding) => binding,
                Err(Failure::Recover(note)) => {
                    self.record_miss(name, args["count"].as_u64().unwrap_or(1) as u32, &note)
                        .await;
                    return Err(Failure::Recover(note));
                }
                Err(stop) => return Err(stop),
            };
            if name == "browser_tabs" {
                if let Err(error) = crate::agent::browser::check_access(
                    args["browser"].as_str().unwrap_or_default(),
                    &self.settings,
                ) {
                    self.record_miss(
                        name,
                        args["count"].as_u64().unwrap_or(1) as u32,
                        &error.message,
                    )
                    .await;
                    return Err(error.into());
                }
            }
            let assessment = self.gate.assess(name, &args);
            ready.push((
                name,
                args,
                Prepared {
                    binding,
                    assessment,
                },
            ));
        }
        for (name, args, _) in &ready {
            if let Err(failure) = self.authorize(name, args).await {
                if let Failure::Recover(note) = &failure {
                    self.record_miss(name, args["count"].as_u64().unwrap_or(1) as u32, note)
                        .await;
                }
                return Err(failure);
            }
        }
        let mut summary = String::new();
        for (index, (command, (name, args, prepared))) in commands.iter().zip(ready).enumerate() {
            let result = self
                .traced(name, args, true, Some(prepared))
                .await
                .and_then(|result| command.summary(&result).map_err(Failure::from));
            let step = match result {
                Ok(step) => step,
                Err(Failure::Recover(note)) if index > 0 => {
                    return Err(Failure::Recover(format!(
                        "Verified {index} of {} steps. {note} Check the result before retrying.",
                        commands.len()
                    )));
                }
                Err(failure) => return Err(failure),
            };
            if !summary.is_empty() {
                summary.push(' ');
            }
            summary.push_str(&step);
        }
        Ok(summary)
    }

    pub(super) async fn dispatch(
        &mut self,
        name: &str,
        args: Value,
        direct: bool,
    ) -> Result<String, Failure> {
        self.traced(name, args, direct, None).await
    }

    async fn traced(
        &mut self,
        name: &str,
        args: Value,
        direct: bool,
        prepared: Option<Prepared>,
    ) -> Result<String, Failure> {
        self.wait_running().await;
        let count = args["count"]
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .or_else(|| args["steps"].as_array().map(|items| items.len() as u32))
            .unwrap_or(1);
        let action = if self.tools.has(name) {
            name
        } else {
            "unknown"
        };
        crate::control::trace(
            self.artifacts.clone(),
            action,
            count,
            self.dispatch_inner(name, args, direct, prepared),
            |result| match result {
                Ok(_) => "ok",
                Err(Failure::Recover(note)) => crate::control::code(note),
                Err(Failure::Stop(RunOutcome::Cancelled)) | Err(Failure::Steer(_)) => "cancelled",
                Err(Failure::Stop(_)) => "blocked",
            },
        )
        .await
    }

    async fn resolve_tool(
        &self,
        name: &str,
        args: &mut Value,
        direct: bool,
    ) -> Result<Binding, Failure> {
        if !self.tools.has(name)
            || name == "cdp_inspect"
            || self.isolated != name.starts_with("cdp_")
            || !direct && matches!(name, "clipboard_read" | "clipboard_write")
            || name == "run_steps" && args.get("pid").is_none()
        {
            return Err(Failure::Recover(
                "Unavailable action. Use the advertised tools.".into(),
            ));
        }
        if name == "launch_app" {
            if args.get("project").is_some() {
                if !direct || args["project"] != true || args["name"] != "code.exe" {
                    return Err(Failure::Recover(
                        "Blocked: only Haste Direct can open the configured project.".into(),
                    ));
                }
                let roots = self.settings.project_roots.clone();
                let project = tokio::task::spawn_blocking(move || Project::bind(&roots))
                    .await
                    .map_err(|_| {
                        Failure::Recover("Could not identify the configured project.".into())
                    })??;
                desktop::application("code.exe").await?;
                return Ok(Binding::Editor(project));
            }
            let name = args["name"]
                .as_str()
                .ok_or_else(|| Failure::Recover("Name the app to open.".into()))?;
            args["name"] = json!(desktop::application(name).await?);
        }
        if name == "browser_tabs" {
            if args.get("display").is_some()
                || args.get("displays").is_some()
                || (!direct && args.get("_via").is_some())
            {
                return Err(Failure::Recover(
                    "Use a monitor name, not raw window geometry.".into(),
                ));
            }
            desktop::browser_location(args, self.context.display)?;
        }
        if name == "native_action" {
            if args["op"] == "focus" {
                return Err(Failure::Recover(
                    "Blocked: Haste never takes focus. Switch windows yourself.".into(),
                ));
            }
            let move_selector = if args["op"] == "move" {
                // For moves the monitor is a destination, not a filter on the source.
                let selector = args
                    .as_object_mut()
                    .and_then(|a| a.remove("monitor"))
                    .ok_or_else(|| Failure::Recover("Choose a destination monitor.".into()))?;
                Some(selector.as_str().unwrap_or_default().to_owned())
            } else {
                None
            };
            if direct {
                desktop::native_target(args, &self.context).await?;
            }
            if let Some(selector) = move_selector {
                let display = desktop::move_destination(&selector, args, &self.context).await?;
                return Ok(Binding::Move(display));
            }
        }
        Ok(Binding::Tool)
    }

    async fn dispatch_inner(
        &mut self,
        name: &str,
        mut args: Value,
        direct: bool,
        prepared: Option<Prepared>,
    ) -> Result<String, Failure> {
        let (binding, approval) = match prepared {
            Some(prepared) => (prepared.binding, Some(prepared.assessment)),
            None => (self.resolve_tool(name, &mut args, direct).await?, None),
        };
        let mut policy = Cow::Borrowed(&args);
        let mut expected = None;
        if matches!(name, "cdp_click" | "cdp_type") {
            if (name == "cdp_type") != args.get("text").is_some() {
                return Err(Failure::Recover(
                    "Invalid field input. Check the action and its arguments.".into(),
                ));
            }
            self.authorize("cdp_inspect", &args).await?;
            let raw = self.tools.run("cdp_inspect", args.clone()).await?;
            let mut target: Value = serde_json::from_str(&raw)
                .map_err(|_| Failure::Recover("Could not identify the page control.".into()))?;
            let info = policy.to_mut();
            info["element_label"] = target["label"].take();
            info["element_type"] = target["type"].take();
            expected = Some(target["expected_target"].take());
        } else if let Some(cua) = self.tools.cua().filter(|cua| cua.has_tool(name)) {
            cua.policy_context(name, policy.to_mut())?;
        }
        let assessed = if let Some(assessment) = approval {
            assessment
        } else {
            let assessment = self.gate.assess(name, &policy);
            self.authorize(name, &policy).await?;
            assessment
        };
        let _reservation = loop {
            self.wait_running().await;
            let guard = crate::control::acquire(name, &policy).await;
            if !self
                .pause
                .as_ref()
                .is_some_and(|rx| *rx.borrow() && !self.cancel.is_cancelled())
            {
                break guard;
            }
        };
        if let Some(pid) = playback_target(name, &policy) {
            let playing = tokio::task::spawn_blocking(move || crate::system::playing(pid))
                .await
                .ok()
                .flatten();
            if playing != Some(false) {
                return Err(Failure::Recover(if playing == Some(true) {
                    "Blocked: the target is playing audio. Use a separate background tab or window."
                        .into()
                } else {
                    "Blocked: couldn't verify that this action would leave playback alone.".into()
                }));
            }
        }
        if assessed != self.gate.assess(name, &policy) {
            return Err(Failure::Stop(RunOutcome::Stuck {
                note: "The target or permissions changed while waiting.".into(),
            }));
        }
        if let Some(app) = match name {
            "browser_tabs" => args["browser"].as_str().map(str::to_owned),
            "launch_app" => args["name"].as_str().map(str::to_owned),
            "clipboard_read" | "clipboard_write" => Some("clipboard".into()),
            _ if name.starts_with("compi_") => Some("compi".into()),
            _ => policy.get("target").unwrap_or(&policy)["pid"]
                .as_u64()
                .and_then(|pid| crate::context::process_name_for_pid(pid as u32)),
        } {
            self.app = app;
        }
        if let Some(token) = expected {
            args["expected_target"] = token;
        }
        if self.cancel.is_cancelled() {
            return Err(Failure::Stop(RunOutcome::Cancelled));
        }
        let activity = direct::activity(name, &args);
        self.overlay.set(PillState::ToolRunning {
            tool: name.to_owned(),
            activity,
        });
        let point = cursor_position(name, &args, self.tools.cua().map(Arc::as_ref));
        if let Some((x, y)) = point {
            self.overlay.cursor_to(x, y);
        }
        self.first_action.get_or_insert_with(Instant::now);
        self.steps.push(name.to_owned());
        let result = match binding {
            Binding::Move(display) => desktop::move_window(&args, display).await?,
            Binding::Editor(project) => crate::agent::launch::open_project(project).await?,
            Binding::Tool => self.tools.run(name, args).await?,
        };
        if matches!(
            name,
            "click"
                | "right_click"
                | "double_click"
                | "press_key"
                | "type_text"
                | "set_value"
                | "run_steps"
                | "browser_click"
                | "browser_type"
                | "browser_select"
                | "browser_pointer"
        ) && (detect_change(&result) == Some(false)
            || result.contains("suspected_noop")
            || result.contains("unverifiable"))
        {
            return Err(Failure::Recover("unverified: the background driver could not confirm an effect. Inspect the target before retrying.".into()));
        }
        if matches!(name, "list_windows" | "list_apps") {
            return discovery(self.gate.as_ref(), name, &result);
        }
        if matches!(name, "click" | "right_click" | "double_click") {
            if let Some((x, y)) = point {
                self.overlay.cursor_click(x, y);
            }
        }
        Ok(result)
    }
}

fn playback_target(tool: &str, args: &Value) -> Option<u32> {
    // Window placement and inspection do not send media controls.
    if (tool == "native_action"
        && !matches!(args["op"].as_str(), Some("inspect" | "minimize" | "move")))
        || matches!(
            tool,
            "kill_app"
                | "click"
                | "right_click"
                | "double_click"
                | "drag"
                | "press_key"
                | "hotkey"
                | "type_text"
                | "set_value"
                | "invoke_menu"
                | "run_steps"
                | "browser_click"
                | "browser_pointer"
                | "browser_select"
                | "browser_type"
        )
    {
        return args
            .get("target")
            .and_then(|t| t.get("pid"))
            .unwrap_or(&args["pid"])
            .as_u64()
            .and_then(|p| u32::try_from(p).ok());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protect_playback_without_blocking_independent_tabs_or_reading() {
        assert_eq!(
            playback_target("native_action", &json!({"pid":34,"op":"move"})),
            None
        );
        assert_eq!(
            playback_target("browser_tabs", &json!({"pid": 34, "op":"create"})),
            None
        );
        assert_eq!(
            playback_target("native_action", &json!({"pid": 34, "op":"inspect"})),
            None
        );
        assert_eq!(
            playback_target("native_action", &json!({"pid": 34, "op":"invoke"})),
            Some(34)
        );
        assert_eq!(
            playback_target("run_steps", &json!({"target":{"pid":77}})),
            Some(77)
        );
    }
}
