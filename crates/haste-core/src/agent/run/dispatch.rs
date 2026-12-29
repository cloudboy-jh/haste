//! One dispatch path for local commands and planner calls. Policy annotations
//! are derived from the target and never forwarded as tool arguments.
use super::*;
use crate::actions;
use crate::actions::launch;
use crate::brain;
use crate::safety::Assessment;
use std::borrow::Cow;

enum Binding {
    Tool,
    Move(crate::platform::workspace::Display),
    Local(actions::Local),
    Explicit(desktop::Explicit),
}

impl Binding {
    fn policy<'a>(&self, tool: &'a str) -> &'a str {
        match self {
            Self::Explicit(command) => command.policy(),
            _ => tool,
        }
    }
}

struct Prepared {
    binding: Binding,
    assessment: Assessment,
}

pub(super) enum Failure {
    Recover(String),
    Cancelled,
    Stuck(String),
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
        .map_err(|_| Failure::Recover(format!("invalid: Could not read the {key} listing.")))?;
    let rows = data
        .get_mut(key)
        .and_then(Value::as_array_mut)
        .ok_or_else(|| Failure::Recover(format!("unavailable: No {key} listing available.")))?;
    rows.retain_mut(|row| {
        let Some(pid) = row["pid"]
            .as_u64()
            .and_then(|pid| u32::try_from(pid).ok())
            .filter(|pid| *pid > 0)
        else {
            return false;
        };
        let mut target = json!({"pid":pid});
        if name == "list_apps" {
            let Some(app) = row["name"].as_str().filter(|s| !s.trim().is_empty()) else {
                return false;
            };
            target["process_name"] = json!(app);
        }
        if gate.decide(name, &target) != Decision::Allow {
            return false;
        }
        if let Some(fields) = row.as_object_mut() {
            fields.retain(|k, _| {
                matches!(k.as_str(), "name" | "pid")
                    || name == "list_windows"
                        && matches!(
                            k.as_str(),
                            "app_name" | "title" | "window_id" | "minimized" | "bounds"
                        )
            });
        }
        true
    });
    let mut listing = json!({});
    listing[key] = data[key].take();
    Ok(listing.to_string())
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
        match self.permissions.decide(self.gate.as_ref(), name, args) {
            Decision::Allow => Ok(()),
            Decision::Deny(reason) => Err(Failure::Recover(format!(
                "Blocked: {reason}. Do not repeat this call."
            ))),
            Decision::Ask(action) => {
                let approved = self
                    .approval(|respond| RunEvent::NeedsApproval { action, respond })
                    .await
                    .map_err(|msg| match msg {
                        SteerMsg::Steer(text) => Failure::Steer(text),
                        SteerMsg::Cancel => Failure::Cancelled,
                    })?;
                let current = self
                    .permissions
                    .remember(self.gate.as_ref(), name, args, approved);
                if !approved {
                    self.record_denial(args);
                    self.steps.push(format!("Denied: {name}"));
                    return Err(Failure::Cancelled);
                }
                if !current {
                    return Err(Failure::Stuck(
                        "The target or permissions changed. Please try again.".into(),
                    ));
                }
                Ok(())
            }
        }
    }

    // Validate targets and collect all approvals before the first mutation.
    // Keep resolved identities, not names to look up again after the prompt.
    pub(super) async fn sequence(&mut self, commands: &[Direct]) -> Result<String, Failure> {
        self.run_commands(commands, false).await
    }

    pub(super) async fn run_commands(
        &mut self,
        commands: &[Direct],
        app_list: bool,
    ) -> Result<String, Failure> {
        if let [command] = commands {
            let (name, args) = command.call();
            let result = self.dispatch(name, args, true).await?;
            return Ok(command.summary(&result)?);
        }
        let mut ready: Vec<(&Direct, &str, Value, Prepared)> = Vec::with_capacity(commands.len());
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
                if let Err(error) = crate::integrations::browser::check_access(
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
            if app_list
                && ready
                    .iter()
                    .any(|(_, _, prior, _)| prior["name"] == args["name"])
            {
                continue;
            }
            let assessment = self.gate.assess(binding.policy(name), &args);
            ready.push((
                command,
                name,
                args,
                Prepared {
                    binding,
                    assessment,
                },
            ));
        }
        for (_, name, args, prepared) in &ready {
            if let Err(failure) = self.authorize(prepared.binding.policy(name), args).await {
                if let Failure::Recover(note) = &failure {
                    self.record_miss(name, args["count"].as_u64().unwrap_or(1) as u32, note)
                        .await;
                }
                return Err(failure);
            }
        }
        let mut summary = String::new();
        let count = ready.len();
        for (index, (command, name, args, prepared)) in ready.into_iter().enumerate() {
            let result = self
                .traced(name, args, true, Some(prepared))
                .await
                .and_then(|result| command.summary(&result).map_err(Failure::from));
            let step = match result {
                Ok(step) => step,
                Err(Failure::Recover(note)) if index > 0 => {
                    return Err(Failure::Recover(format!(
                        "Verified {index} of {count} steps. {note} Check the result before retrying."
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
        let action = if self.tools.has(name) || actions::local_only(name) {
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
                Err(Failure::Cancelled | Failure::Steer(_)) => "cancelled",
                Err(Failure::Stuck(_)) => "blocked",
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
        if actions::local_only(name) {
            if !direct || self.isolated {
                return Err(Failure::Recover(
                    "Blocked: this requires an explicit local command.".into(),
                ));
            }
            let display = if name == "arrange_window" {
                desktop::native_target(args, &self.context, &self.settings, direct).await?
            } else {
                None
            };
            return Ok(Binding::Local(actions::Local::bind(name, args, display)?));
        }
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
                return Err(Failure::Recover(
                    "Blocked: opening a project in VS Code can take focus. Nothing was opened."
                        .into(),
                ));
            }
            let name = args["name"]
                .as_str()
                .ok_or_else(|| Failure::Recover("Name the app to open.".into()))?;
            if direct {
                let app = desktop::named_app(launch::named::Op::Show, name).await?;
                app.args(args);
                return Ok(Binding::Explicit(desktop::Explicit::App(app)));
            }
            args["name"] = json!(desktop::application(name, self.gate.as_ref()).await?);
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
            if direct
                && matches!(
                    args["op"].as_str(),
                    Some("move" | "minimize" | "close" | "quit")
                )
            {
                return desktop::explicit_window(args, &self.context, &self.settings)
                    .await
                    .map(Binding::Explicit);
            }
            if matches!(args["op"].as_str(), Some("close" | "quit")) {
                return Err(Failure::Recover(
                    "Blocked: this requires an explicit local command.".into(),
                ));
            }
            if args["op"] == "focus" {
                return Err(Failure::Recover(
                    "Blocked: Haste never takes focus. Switch windows yourself.".into(),
                ));
            }
            if direct || args["op"] == "move" {
                if let Some(display) =
                    desktop::native_target(args, &self.context, &self.settings, direct).await?
                {
                    return Ok(Binding::Move(display));
                }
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
            None => {
                let binding = self
                    .resolve_tool(name, &mut args, direct)
                    .await
                    .inspect_err(|e| {
                        if matches!(name, "native_action" | "arrange_window") {
                            if let Failure::Recover(note) = e {
                                desktop::record_resolution_failure(name, 1, note);
                            }
                        }
                    })?;
                (binding, None)
            }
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
        let policy_name = binding.policy(name);
        let assessed = if let Some(assessment) = approval {
            assessment
        } else {
            let assessment = self.gate.assess(policy_name, &policy);
            self.authorize(policy_name, &policy).await?;
            assessment
        };
        let _reservations = loop {
            self.wait_running().await;
            let guard = match &binding {
                Binding::Explicit(desktop::Explicit::App(app)) => app.reserve(&policy).await?,
                _ => (crate::control::acquire(name, &policy).await, None),
            };
            if !self
                .pause
                .as_ref()
                .is_some_and(|rx| *rx.borrow() && !self.cancel.is_cancelled())
            {
                break guard;
            }
        };
        if let Some(pid) = playback_target(policy_name, &policy) {
            let playing =
                tokio::task::spawn_blocking(move || crate::platform::system::playing(pid))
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
        if assessed != self.gate.assess(policy_name, &policy) {
            return Err(Failure::Stuck(
                "The target or permissions changed while waiting.".into(),
            ));
        }
        if let Some(app) = match name {
            "browser_tabs" => args["browser"].as_str().map(str::to_owned),
            "launch_app" => args["name"].as_str().map(str::to_owned),
            "media_control" => Some(args["player"].as_str().unwrap_or("audio").to_owned()),
            "haste_settings" => Some("haste".into()),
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
            return Err(Failure::Cancelled);
        }
        // Access can be revoked while waiting for approval or another task.
        #[cfg(target_os = "macos")]
        if direct && matches!(name, "native_action" | "arrange_window") && args["op"] != "quit" {
            crate::platform::workspace::check_window_access(
                crate::platform::macos::accessibility_trusted(),
            )?;
        }
        let activity = brain::activity(name, &args);
        self.overlay.set(PillState::ToolRunning {
            tool: name.to_owned(),
            activity,
        });
        let point = cursor_position(name, &args, self.tools.cua().map(Arc::as_ref));
        if let Some((x, y)) = point {
            self.overlay.cursor_to(x, y);
        }
        self.first_action.get_or_insert_with(Instant::now);
        self.steps.push(match (&binding, name) {
            (Binding::Local(actions::Local::Report(about)), _) => {
                let mut step = format!("Check: {about:?}");
                step["Check: ".len()..].make_ascii_lowercase();
                step
            }
            (_, "arrange_window") => format!("Target: {}", self.app),
            (_, "media_control") => "Send playback or speaker command".into(),
            (_, "haste_settings") => "Show Settings without activating Haste".into(),
            (_, "launch_app") => format!("Open {}", self.app),
            _ => name.to_owned(),
        });
        let result = match binding {
            Binding::Explicit(command) => {
                let gate = self.gate.clone();
                let cancel = self.cancel.child_token();
                let _on_drop = cancel.clone().drop_guard();
                let policy_name = command.policy();
                command
                    .execute(_reservations, move || {
                        if cancel.is_cancelled() || gate.assess(policy_name, &args) != assessed {
                            return Err(crate::error::Error::new(
                                "Blocked: task or permissions changed.",
                            ));
                        }
                        Ok(())
                    })
                    .await?
            }
            Binding::Move(display) => desktop::move_window(&args, display).await?,
            Binding::Local(action) => action.execute(args, self.overlay.as_ref()).await?,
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

    struct AppGate;

    impl SafetyGate for AppGate {
        fn decide(&self, tool: &str, args: &Value) -> Decision {
            if tool == "list_apps" && args["pid"] == 7 && args["process_name"] == "Editor" {
                Decision::Allow
            } else {
                Decision::Deny("Excluded".into())
            }
        }
    }

    #[test]
    fn list_apps_rechecks_processes_and_only_returns_permitted_identities() {
        let listing = json!({"apps":[
            {"pid":7,"name":"Editor","title":"private document","command":"secret"},
            {"pid":8,"name":"Editor"},
            {"pid":7,"name":"Other"}
        ],"text":"unfiltered output"});
        let Ok(filtered) = discovery(&AppGate, "list_apps", &listing.to_string()) else {
            panic!("Expected a structured app listing");
        };
        assert_eq!(
            serde_json::from_str::<Value>(&filtered).unwrap(),
            json!({"apps":[{"pid":7,"name":"Editor"}]})
        );
    }

    #[test]
    fn list_apps_failures_are_classified_without_echoing_the_listing() {
        for (raw, expected) in [
            ("1 app running: Private.", "invalid"),
            (r#"{"text":"Private"}"#, "unavailable"),
        ] {
            let Err(Failure::Recover(note)) = discovery(&AppGate, "list_apps", raw) else {
                panic!("Expected an unreadable listing to fail");
            };
            assert_eq!(crate::control::code(&note), expected);
            assert!(!note.contains("Private"));
        }
    }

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
