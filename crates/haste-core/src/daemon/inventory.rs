//! Ephemeral Machines observations, not Activity jobs or authority to control a process.
//! Capture synchronously on a background thread. Nothing here needs a focused window.

mod apps;
mod process;
#[cfg(unix)]
mod tmux;

use crate::safety;
#[cfg(any(test, windows))]
pub(crate) use apps::read_settings;
pub(crate) use apps::{
    allowed_app, allowed_name, app_names, permitted_apps, revalidate, running_apps, settings,
    Desktop, Running,
};
use serde::{Serialize, Serializer};
use std::fmt;
#[cfg(unix)]
pub(crate) use tmux::{bounded_output, tmux_client};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Inventory {
    pub apps: Vec<App>,
    pub processes: Vec<Process>,
    pub windows: Vec<Window>,
    pub terminals: Vec<Terminal>,
    pub agents: Vec<Agent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProcessId {
    pub boot: Uuid,
    pub pid: u32,
    pub started_us: u64,
}

impl fmt::Display for ProcessId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.boot, self.pid, self.started_us)
    }
}

impl Serialize for ProcessId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Process {
    pub id: ProcessId,
    /// Basename of the kernel-reported executable, never argv[0] or a path.
    pub executable: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct App {
    pub process: ProcessId,
    pub name: String,
    pub frontmost: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Window {
    pub process: ProcessId,
    pub id: u64,
    /// One-based, in the same desktop order as the phone projection.
    pub display: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Terminal {
    Host {
        process: ProcessId,
    },
    Shell {
        process: ProcessId,
    },
    TmuxPane {
        server: ProcessId,
        /// Desktop preview identity: a respawn can reuse the same pane ID.
        #[serde(skip)]
        child: ProcessId,
        session: u32,
        window: u32,
        pane: u32,
        attached: bool,
    },
}

/// Executable evidence only. This says nothing about a session, model, or active turn.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Agent {
    pub process: ProcessId,
    pub name: &'static str,
}

pub(crate) fn boot() -> Result<Uuid, String> {
    process::boot()
}

pub(crate) fn process_start_us(pid: u32) -> Option<u64> {
    process::stamp(pid).map(|stamp| stamp.started_us)
}

#[cfg(windows)]
pub(super) fn omp_parent(bridge: u32) -> Option<(u32, u64)> {
    let child = process::stamp(bridge)?;
    let parent = process::stamp(child.parent)?;
    let image = process::image_path(child.parent)?;
    (parent.started_us < child.started_us
        && process::executable(&image).eq_ignore_ascii_case("omp.exe"))
    .then_some((child.parent, parent.started_us))
}

// Check the extension's parent chain without enumerating windows, displays
// or terminal panes on every Activity refresh.
pub(super) fn omp_processes() -> Result<Vec<ProcessId>, String> {
    let excluded = settings()?.excluded_apps;
    let boot = process::boot()?;
    let mut records = process::records(&excluded)?;
    apps::enumerate(&excluded, Some(&mut records))?;
    records.retain(|&pid, record| record.current(pid));
    let owners = records
        .iter()
        .filter_map(|(&pid, record)| {
            if process::stem(&record.path) != "omp" {
                return None;
            }
            #[cfg(windows)]
            let allowed = record.permitted_extension(&records);
            #[cfg(unix)]
            let allowed = record.permitted(&records);
            allowed.then_some(ProcessId {
                boot,
                pid,
                started_us: record.stamp.started_us,
            })
        })
        .collect();
    revalidate(&excluded)?;
    Ok(owners)
}

fn agent_name(executable: &str) -> Option<&'static str> {
    Some(match executable {
        "omp" => "OMP",
        "codex" => "Codex",
        "claude" => "Claude Code",
        "opencode" => "OpenCode",
        "pi" => "Pi",
        _ => return None,
    })
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Pane {
    server: u32,
    session: u32,
    window: u32,
    pane: u32,
    attached: bool,
    child: u32,
}

impl Inventory {
    pub fn capture() -> Result<Self, String> {
        let excluded = settings()?.excluded_apps;
        let boot = process::boot()?;
        let mut records = process::records(&excluded)?;
        let desktop = Desktop::read(&excluded, Some(&mut records))?;
        #[cfg(unix)]
        let panes = tmux::panes(&records);
        #[cfg(windows)]
        let panes = Vec::new();
        // Bracket the other sources with process checks. PID reuse or exec
        // invalidates the app, all its windows and every derived observation.
        records.retain(|&pid, record| record.current(pid));
        let inventory = Self::project(boot, &records, desktop, panes);
        revalidate(&excluded)?;
        Ok(inventory)
    }

    fn project(boot: Uuid, records: &process::Records, desktop: Desktop, panes: Vec<Pane>) -> Self {
        let mut processes = Vec::with_capacity(records.len());
        let mut terminals = Vec::new();
        let mut agents = Vec::new();
        // Records are in PID order, so neither joins nor equality need a second index.
        for (&pid, record) in records {
            if !record.permitted(records) {
                continue;
            }
            let id = ProcessId {
                boot,
                pid,
                started_us: record.stamp.started_us,
            };
            let executable = process::executable(&record.path);
            let name = process::stem(&record.path);
            if matches!(
                name,
                "Terminal"
                    | "iTerm2"
                    | "ghostty"
                    | "Ghostty"
                    | "kitty"
                    | "alacritty"
                    | "wezterm-gui"
                    | "wezterm"
                    | "Compi"
                    | "compi"
                    | "Tern"
                    | "Rex"
                    | "Herdr"
                    | "tmux"
                    | "WindowsTerminal"
                    | "wt"
                    | "powershell"
                    | "pwsh"
                    | "cmd"
                    | "wsl"
            ) || matches!(
                name.to_ascii_lowercase().as_str(),
                "windowsterminal" | "wt" | "powershell" | "pwsh" | "cmd" | "wsl"
            ) {
                terminals.push(Terminal::Host { process: id });
            } else if matches!(name, "sh" | "bash" | "zsh" | "fish" | "nu" | "tcsh")
                && record.stamp.tty
            {
                terminals.push(Terminal::Shell { process: id });
            }
            if let Some(name) = agent_name(name) {
                agents.push(Agent { process: id, name });
            }
            processes.push(Process {
                id,
                executable: executable.to_owned(),
            });
        }
        let identity = |pid| {
            processes
                .binary_search_by_key(&pid, |p| p.id.pid)
                .ok()
                .map(|i| processes[i].id)
        };
        for pane in panes {
            if let (Some(server), Some(child)) = (identity(pane.server), identity(pane.child)) {
                terminals.push(Terminal::TmuxPane {
                    server,
                    child,
                    session: pane.session,
                    window: pane.window,
                    pane: pane.pane,
                    attached: pane.attached,
                });
            }
        }
        let mut apps: Vec<_> = desktop
            .apps
            .into_iter()
            .filter(|app| {
                app.allowed && records.get(&app.pid).and_then(|r| r.app_allowed) == Some(true)
            })
            .filter_map(|app| {
                Some(App {
                    process: identity(app.pid)?,
                    name: app.name,
                    frontmost: Some(app.pid) == desktop.frontmost,
                })
            })
            .collect();
        apps.sort_unstable_by_key(|app| app.process.pid);
        let windows = desktop
            .windows
            .into_iter()
            .filter_map(|window| {
                let index = apps
                    .binary_search_by_key(&window.pid, |app| app.process.pid)
                    .ok()?;
                let app = &apps[index];
                let owner = safety::canonical_name(&app.name).unwrap_or(&app.name);
                (owner == window.process_name).then_some(Window {
                    process: app.process,
                    id: window.window_id,
                    display: window.display + 1,
                })
            })
            .collect();
        Self {
            apps,
            processes,
            windows,
            terminals,
            agents,
        }
    }
}

#[cfg(test)]
mod tests;
