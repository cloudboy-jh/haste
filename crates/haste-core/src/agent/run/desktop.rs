use super::*;
use crate::actions::launch::{self, named};
use crate::error::Error;
use crate::platform::workspace;
use workspace::WindowCommand;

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

pub(super) async fn named_app(op: named::Op, name: &str) -> Result<named::Prepared, Failure> {
    #[cfg(target_os = "macos")]
    if let Some(ticket) = crate::daemon::current() {
        ticket.kind(op.label());
    }
    let label = name.to_owned();
    tokio::task::spawn_blocking(move || named::Prepared::bind(op, &label, &named::settings()?))
        .await
        .map_err(|_| Failure::Recover("Application discovery failed.".into()))?
        .map_err(|e| Failure::Recover(format!("{name}: {}", e.message)))
}

pub(super) enum Explicit {
    App(named::Prepared),
    Window(u32, u64, WindowCommand),
    Quit(u32),
    Move(u32, u64, workspace::Display),
}

impl Explicit {
    pub(super) fn policy(&self) -> &'static str {
        match self {
            Self::App(app) => app.policy(),
            _ => "window_control",
        }
    }

    pub(super) async fn execute(
        self,
        reservations: named::Reservations,
        mut before_write: impl FnMut() -> Result<(), Error> + Send + 'static,
    ) -> Result<String, Error> {
        #[cfg(target_os = "macos")]
        let ticket = crate::daemon::current();
        let moving = matches!(self, Self::Move(..));
        let start = Instant::now();
        let result = tokio::task::spawn_blocking(move || {
            let _reservations = reservations;
            if !matches!(self, Self::App(_)) {
                before_write()?;
            }
            let summary = match self {
                Self::App(app) => {
                    let showing = app.showing();
                    let summary = app.execute(
                        #[cfg(target_os = "macos")]
                        ticket,
                        |_, _| before_write(),
                    )?;
                    if showing {
                        return Ok(summary);
                    }
                    summary
                }
                Self::Window(pid, id, command) => {
                    workspace::control_window(pid, id, command, &mut before_write)?
                }
                Self::Quit(pid) => launch::quit(pid, &mut before_write)?,
                Self::Move(pid, id, display) => {
                    #[cfg(target_os = "macos")]
                    let summary = workspace::move_checked(pid, id, display, &mut before_write)?;
                    #[cfg(not(target_os = "macos"))]
                    let summary = workspace::move_window(pid, id, display)?;
                    summary
                }
            };
            Ok(json!({"requested":1,"completed":1,"summary":summary}).to_string())
        })
        .await
        .map_err(|_| Error::new("unverified: Check the app before retrying."))?;
        if moving {
            record_move(start, &result);
        }
        result
    }
}

pub(super) async fn explicit_window(
    args: &mut Value,
    context: &WindowContext,
    settings: &Settings,
) -> Result<Explicit, Failure> {
    #[cfg(target_os = "macos")]
    if args["op"] == "minimize" {
        if let Some(name) = args["application"].as_str() {
            let op = named::Op::Minimize(named::Selection {
                captured: (context.pid != 0 && context.window_id != 0)
                    .then(|| (context.pid, context.window_id, context.process_name.clone())),
                monitor: args["monitor"]
                    .as_str()
                    .map(|m| (m.to_owned(), context.display)),
            });
            let app = named_app(op, name).await?;
            app.args(args);
            return Ok(Explicit::App(app));
        }
    }
    if args["op"] == "quit" {
        let name = if let Some(name) = args["application"].as_str() {
            launch::spoken_name(name, &settings.vocabulary)?
        } else {
            if context.pid == 0
                || context.pid == std::process::id()
                || context.process_name.is_empty()
            {
                return Err(Error::new("Name the app you want to quit.").into());
            }
            &context.process_name
        };
        let name = name.to_owned();
        let pid =
            tokio::task::spawn_blocking(move || launch::running_pid(&name, &Settings::load()))
                .await
                .map_err(|_| Error::new("Could not verify the running app."))??;
        if args["application"].is_null() && pid != context.pid {
            return Err(Error::new("stale: The original app changed.").into());
        }
        *args = json!({"op":"quit","pid":pid});
        return Ok(Explicit::Quit(pid));
    }
    let destination = native_target(args, context, settings, true).await?;
    let (pid, id) = window_ids(args)?;
    match args["op"].as_str() {
        Some("move") => Ok(Explicit::Move(
            pid,
            id,
            destination.ok_or_else(|| Error::new("Choose a destination display."))?,
        )),
        Some("minimize") => Ok(Explicit::Window(pid, id, WindowCommand::Minimize)),
        Some("close") => Ok(Explicit::Window(pid, id, WindowCommand::Close)),
        _ => Err(Error::new("Invalid window command.").into()),
    }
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
    record_move(start, &result);
    result.map(|summary| json!({"requested":1,"completed":1,"summary":summary}).to_string())
}

fn record_move(start: Instant, result: &Result<String, Error>) {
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

// Windows are listed front to back, so the first one outside Haste belongs to
// the app the user was in before opening Haste.
fn last_app(
    windows: Vec<workspace::Window>,
    pointer_display: Option<usize>,
) -> Option<WindowContext> {
    let own = std::process::id();
    windows
        .into_iter()
        .find(|w| w.pid != own && !w.minimized)
        .map(|w| WindowContext {
            pid: w.pid,
            window_id: w.window_id,
            display: Some(w.display),
            pointer_display,
            process_name: w.process_name,
            ..WindowContext::unknown()
        })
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
    let matches = windows.iter().filter(|w| {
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
    let window = named::choose_window(
        matches,
        |w| {
            w.pid == context.pid
                && w.window_id == context.window_id
                && w.process_name.eq_ignore_ascii_case(&context.process_name)
        },
        matches!(target, WindowTarget::Named(_)),
    )?;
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
    let behind;
    let context = if direct && args["application"].is_null() && context.pid == std::process::id() {
        // Closing can lose work, so never guess which window that means.
        if args["op"] == "close" {
            return Err(
                Error::new("Blocked: Haste is in front. Say which app’s window to close.").into(),
            );
        }
        let windows = tokio::task::spawn_blocking(workspace::windows)
            .await
            .map_err(|_| Error::new("unavailable: I couldn't check open windows. Try again."))?;
        behind = last_app(windows, context.pointer_display).ok_or_else(|| {
            Error::new("unavailable: No other app window is open. Open one and try again.")
        })?;
        &behind
    } else {
        context
    };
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
        if context.pid == 0 || context.window_id == 0 || context.process_name.is_empty() {
            return Err(Error::new(
                "unavailable: Name the app or bring its window to the front and try again.",
            )
            .into());
        }
        WindowTarget::Captured
    };
    let only = match target {
        WindowTarget::Captured => Some((context.pid, context.window_id)),
        WindowTarget::Explicit(pid, id) => Some((pid, id)),
        WindowTarget::Named(_) => None,
    };
    let need_displays = selector.is_some();
    #[cfg(target_os = "macos")]
    let include_minimized = direct
        && (moving
            || args.get("layout").is_some()
            || matches!(args["op"].as_str(), Some("minimize" | "close")));
    let (target, windows, displays) = tokio::task::spawn_blocking(move || {
        let mut displays = Vec::new();
        let output = need_displays.then_some(&mut displays);
        #[cfg(target_os = "macos")]
        let windows = if include_minimized {
            workspace::check_window_access(crate::platform::macos::accessibility_trusted())?;
            let pid = match &target {
                WindowTarget::Named(name) => launch::running_pid(name, &Settings::load())?,
                _ => only.ok_or_else(|| Error::new("Choose a specific app."))?.0,
            };
            workspace::command_snapshot(pid, only, output)
        } else {
            workspace::window_snapshot(only, output)
        };
        #[cfg(not(target_os = "macos"))]
        let windows = workspace::window_snapshot(only, output);
        Ok::<_, Error>((target, windows, displays))
    })
    .await
    .map_err(|_| Error::new("unavailable: I couldn't check open windows. Try again."))??;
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
        Failure::Cancelled | Failure::Steer(_) => RunOutcome::Cancelled,
        Failure::Stuck(note) | Failure::Recover(note) => RunOutcome::Stuck { note },
    }
}

impl AgentRun {
    // Verify one foreground transition at a time, in spoken order. The shared
    // sequence path still resolves and authorizes every app before opening any.
    pub(super) async fn open_apps(&mut self, names: Vec<String>) -> RunOutcome {
        let commands: Vec<_> = names
            .into_iter()
            .map(|name| Direct::Action("launch_app", json!({"name":name})))
            .collect();
        match self.run_commands(&commands, true).await {
            Ok(summary) => self.done(summary),
            Err(failure) => interrupted(failure),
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
    fn named_app_prefers_the_captured_window_but_can_target_a_single_minimized_window() {
        let context = WindowContext {
            pid: 11,
            window_id: 32,
            process_name: "Notes".into(),
            ..WindowContext::unknown()
        };
        let windows = [
            Window {
                minimized: true,
                ..window(31, 0)
            },
            window(32, 1),
        ];
        let target = WindowTarget::Named("notes".into());
        let selected = select_window(&target, &context, &windows, &[], None, true)
            .unwrap()
            .0;
        assert_eq!(selected.window_id, 32);
        let selected = select_window(
            &target,
            &WindowContext::unknown(),
            &windows[..1],
            &[],
            None,
            true,
        )
        .unwrap()
        .0;
        assert_eq!(selected.window_id, 31);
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
    fn named_placement_never_borrows_the_captured_window_or_retargets_this_window() {
        let windows = [
            Window {
                pid: 21,
                process_name: "Obsidian".into(),
                ..window(30, 0)
            },
            Window {
                process_name: "compi".into(),
                ..window(31, 1)
            },
        ];
        let mut context = WindowContext {
            pid: 21,
            window_id: 30,
            process_name: "Obsidian".into(),
            ..WindowContext::unknown()
        };
        let pick = |target, context: &WindowContext| {
            select_window(&target, context, &windows, &[], None, true)
                .map(|(w, _)| (w.pid, w.window_id))
        };
        let named = || WindowTarget::Named("Compi".into());
        assert_eq!(pick(named(), &context).unwrap(), (11, 31));
        assert_eq!(pick(WindowTarget::Captured, &context).unwrap(), (21, 30));
        context.window_id = 32;
        assert_eq!(pick(named(), &context).unwrap(), (11, 31));
        let error = pick(WindowTarget::Captured, &context).unwrap_err();
        assert_eq!(crate::control::code(&error.message), "stale");
        context.pid = std::process::id();
        context.process_name = "Haste Dev".into();
        assert_eq!(pick(named(), &context).unwrap(), (11, 31));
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

    #[test]
    fn commands_from_haste_use_the_last_app_window() {
        let own = Window {
            pid: std::process::id(),
            ..window(30, 0)
        };
        let hidden = Window {
            minimized: true,
            ..window(31, 0)
        };
        let context = last_app(vec![own, hidden, window(32, 1), window(33, 0)], Some(0)).unwrap();
        assert_eq!((context.pid, context.window_id), (11, 32));
        assert_eq!(
            (context.display, context.pointer_display),
            (Some(1), Some(0))
        );
        assert_eq!(context.process_name, "Notes");
        assert!(last_app(Vec::new(), None).is_none());
    }

    #[tokio::test]
    async fn closing_from_haste_requires_a_named_app() {
        let context = WindowContext {
            pid: std::process::id(),
            window_id: 42,
            process_name: "haste".into(),
            ..WindowContext::unknown()
        };
        let mut args = json!({"op":"close"});
        let result = native_target(&mut args, &context, &Settings::default(), true).await;
        assert!(matches!(result, Err(Failure::Recover(note))
            if note.contains("which app") && crate::control::code(&note) == "blocked"));
        assert!(args.get("pid").is_none());
    }
}
