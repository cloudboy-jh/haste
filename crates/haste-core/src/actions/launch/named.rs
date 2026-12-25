//! Explicit app controls only. A planner's background launch never binds one of these.
#[cfg(target_os = "macos")]
use super::mac;
#[cfg(any(windows, target_os = "macos"))]
use super::{index::App, platform};
use super::{Error, Result, Settings};
use crate::{control, platform::workspace};
use serde_json::{json, Value};

#[derive(Debug, PartialEq)]
pub(crate) enum Op {
    Show,
    #[cfg(target_os = "macos")]
    Minimize(Selection),
}

#[cfg(target_os = "macos")]
impl Op {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Show => "open",
            Self::Minimize(_) => "minimize",
        }
    }
}

#[cfg(target_os = "macos")]
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Selection {
    pub(crate) captured: Option<(u32, u64, String)>,
    pub(crate) monitor: Option<(String, Option<usize>)>,
}

// Only a desktop press can break a tie. Never consult the current foreground.
pub(crate) fn choose_window<'a>(
    mut matches: impl Iterator<Item = &'a workspace::Window>,
    captured: impl Fn(&workspace::Window) -> bool,
    named: bool,
) -> Result<&'a workspace::Window> {
    let first = matches.next().ok_or_else(|| {
        if named {
            Error::new(
                "unavailable: No matching app window is available. Open the window or name another app.",
            )
        } else {
            Error::new(
                "stale: I couldn't verify the original window. Bring it to the front and repeat the command.",
            )
        }
    })?;
    let Some(second) = matches.next() else {
        return Ok(first);
    };
    [first, second]
        .into_iter()
        .chain(matches)
        .find(|w| captured(w))
        .ok_or_else(|| Error::new(
            "ambiguous: Which window? Bring it to the front and repeat the command with “this window”.",
        ))
}

#[cfg(target_os = "macos")]
impl Selection {
    fn window(&self, pid: u32, app: &App) -> Result<u64> {
        workspace::check_window_access(crate::platform::macos::accessibility_trusted())?;
        let mut displays = Vec::new();
        let output = self.monitor.as_ref().map(|_| &mut displays);
        let windows = workspace::command_snapshot(pid, None, output);
        self.select(
            pid,
            crate::safety::executable(&app.display),
            &windows,
            &displays,
        )
    }

    fn select(
        &self,
        pid: u32,
        process: &str,
        windows: &[workspace::Window],
        displays: &[workspace::Display],
    ) -> Result<u64> {
        let filter = self
            .monitor
            .as_ref()
            .map(|(label, current)| workspace::resolve(displays, label, *current))
            .transpose()?;
        let matches = windows.iter().filter(|w| {
            w.pid == pid
                && w.window_id != 0
                && w.process_name.eq_ignore_ascii_case(process)
                && filter.is_none_or(|d| displays.get(w.display) == Some(&d))
        });
        let captured = |w: &workspace::Window| {
            self.captured.as_ref().is_some_and(|(owner, id, name)| {
                w.pid == *owner && w.window_id == *id && w.process_name.eq_ignore_ascii_case(name)
            })
        };
        choose_window(matches, captured, true).map(|w| w.window_id)
    }
}

pub(crate) fn settings() -> Result<Settings> {
    #[cfg(target_os = "macos")]
    return crate::daemon::inventory::settings().map_err(Error::new);
    #[cfg(not(target_os = "macos"))]
    Ok(Settings::load())
}

pub(crate) struct Prepared {
    exe: String,
    #[cfg(any(windows, target_os = "macos"))]
    app: App,
    #[cfg(target_os = "macos")]
    approval: crate::storage::ApprovalPolicy,
    #[cfg(target_os = "macos")]
    target: mac::Target,
    #[cfg(target_os = "macos")]
    window: Option<(Selection, u64)>,
}

impl Prepared {
    pub(crate) fn bind(op: Op, name: &str, settings: &Settings) -> Result<Self> {
        let label = super::spoken_name(name, &settings.vocabulary)?;
        #[cfg(any(windows, target_os = "macos"))]
        {
            let (exe, app) = platform::catalog(|index| {
                let exe = index.resolve_target(label, op != Op::Show)?;
                let app = index.target(&exe)?.clone();
                Ok::<_, Error>((exe, app))
            })?;
            check_names(&exe, &app, settings)?;
            #[cfg(windows)]
            {
                platform::preflight_show(&exe, &app)?;
                Ok(Self { exe, app })
            }
            #[cfg(target_os = "macos")]
            {
                let target = mac::live_target(&app)?;
                target.check(&app, &settings.excluded_apps)?;
                let window = match op {
                    Op::Show => None,
                    Op::Minimize(selection) => {
                        let pid = target.pid().ok_or_else(|| {
                            Error::new(format!("{} is not running.", app.display))
                        })?;
                        let id = selection.window(pid, &app)?;
                        Some((selection, id))
                    }
                };
                Ok(Self {
                    exe,
                    app,
                    approval: settings.approval_policy,
                    target,
                    window,
                })
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = op;
            super::resolve_target(label)?;
            Err(Error::new(
                "Application switching is unavailable on this platform.",
            ))
        }
    }

    pub(crate) fn showing(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.window.is_none();
        #[cfg(not(target_os = "macos"))]
        true
    }

    pub(crate) fn policy(&self) -> &'static str {
        if self.showing() {
            "show_app"
        } else {
            "window_control"
        }
    }

    // Preserve other fields for the safety gate; replacing the whole object
    // could silently discard a forbidden foreground or command-line option.
    pub(crate) fn args(&self, args: &mut Value) {
        #[cfg(target_os = "macos")]
        if let Some((_, id)) = &self.window {
            args["op"] = json!("minimize");
            args["pid"] = json!(self.target.pid());
            args["window_id"] = json!(id);
            if let Some(fields) = args.as_object_mut() {
                fields.remove("application");
                fields.remove("monitor");
            }
            return;
        }
        args["name"] = json!(self.exe);
    }

    // Keep both guards in the blocking worker, even if the caller disconnects.
    // Desktop waits; the paired client polls this once and fails busy.
    pub(crate) async fn reserve(&self, args: &Value) -> Result<Reservations> {
        let tool = if self.showing() {
            "launch_app"
        } else {
            "native_action"
        };
        let target = control::acquire(tool, args).await.ok_or_else(stale)?;
        #[cfg(any(windows, target_os = "macos"))]
        let starting = if self.showing() {
            Some(control::starting(&self.exe).await)
        } else {
            None
        };
        #[cfg(not(any(windows, target_os = "macos")))]
        let starting = None;
        Ok((Some(target), starting))
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn revalidate(&self, live: &Settings) -> Result<()> {
        check_names(&self.exe, &self.app, live)?;
        if !workspace::interactive()
            || !platform::catalog(|index| {
                index
                    .target(&self.exe)
                    .is_ok_and(|app| app.path == self.app.path)
            })
        {
            return Err(stale());
        }
        #[cfg(target_os = "macos")]
        {
            if live.approval_policy != self.approval {
                return Err(Error::new("Blocked: App approval policy changed."));
            }
            self.target.check(&self.app, &live.excluded_apps)?;
            if mac::live_target(&self.app)? != self.target {
                return Err(stale());
            }
        }
        Ok(())
    }

    pub(crate) fn execute(
        self,
        #[cfg(target_os = "macos")] mut ticket: Option<crate::daemon::Ticket>,
        mut authorize: impl FnMut(&Settings, bool) -> Result<()>,
    ) -> Result<String> {
        #[cfg(any(windows, target_os = "macos"))]
        {
            // Check even on the already-minimized path, where AX needs no write.
            let live = settings()?;
            self.revalidate(&live)?;
            authorize(&live, false)?;
            // After a wait, the named selection must still resolve to the same
            // window. The native driver then pins the exact AX element at write.
            #[cfg(target_os = "macos")]
            if let Some((selection, id)) = &self.window {
                if selection.window(self.target.pid().ok_or_else(stale)?, &self.app)? != *id {
                    return Err(stale());
                }
            }
            let mut before_write = || {
                let live = settings()?;
                self.revalidate(&live)?;
                authorize(&live, true)?;
                #[cfg(target_os = "macos")]
                if let Some(ticket) = ticket.take() {
                    let op = if self.showing() { "open" } else { "minimize" };
                    ticket.dispatched(op, &self.exe);
                }
                Ok(())
            };
            #[cfg(target_os = "macos")]
            return if let Some((_, id)) = &self.window {
                workspace::control_window(
                    self.target.pid().ok_or_else(stale)?,
                    *id,
                    workspace::WindowCommand::Minimize,
                    &mut before_write,
                )
            } else {
                mac::show(&self.app, &self.target, &mut before_write)
            };
            #[cfg(windows)]
            platform::show(&self.exe, &self.app, &mut before_write)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = &mut authorize;
            Err(Error::new(
                "Application switching is unavailable on this platform.",
            ))
        }
    }
}

pub(crate) type Reservations = (Option<control::Reservation>, Option<control::Reservation>);

#[cfg(any(windows, target_os = "macos"))]
fn check_names(exe: &str, app: &App, settings: &Settings) -> Result<()> {
    crate::safety::check_app(exe, &settings.excluded_apps).map_err(Error::new)?;
    crate::safety::check_app(&app.display, &settings.excluded_apps).map_err(Error::new)
}

fn stale() -> Error {
    Error::new("stale: The application, window or desktop changed.")
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn named_minimize_never_borrows_a_different_instance_or_current_focus() {
        let window = |pid, window_id| workspace::Window {
            pid,
            window_id,
            display: 0,
            process_name: "Reader".into(),
            minimized: false,
        };
        let windows = [window(32, 7), window(32, 8)];
        let phone = Selection::default();
        assert!(phone.select(21, "Reader", &windows[..1], &[]).is_err());
        assert!(phone.select(32, "Other", &windows[..1], &[]).is_err());
        assert_eq!(phone.select(32, "reader", &windows[..1], &[]).unwrap(), 7);
        assert!(phone.select(32, "Reader", &windows, &[]).is_err());
        let captured = |pid, name: &str| Selection {
            captured: Some((pid, 8, name.into())),
            monitor: None,
        };
        let pick = |s: Selection| s.select(32, "Reader", &windows, &[]);
        assert!(pick(captured(21, "Reader")).is_err());
        assert!(pick(captured(32, "Other")).is_err());
        assert_eq!(pick(captured(32, "Reader")).unwrap(), 8);
    }
}
