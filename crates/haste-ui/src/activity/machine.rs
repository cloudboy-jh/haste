//! One live destination. Selection changes invalidate both in-flight reads and voice reviews.
use super::*;
#[cfg(target_os = "macos")]
use haste_core::machines::mac as desktop;
#[cfg(windows)]
use haste_core::machines::win as desktop;
use haste_core::{
    daemon::inventory::{ProcessId, Terminal, Window},
    machines::{self, files, ssh::Host, terminal::Pane, System},
};
#[cfg(target_os = "macos")]
use haste_core::{machines::terminal, session::SessionCommand};
use rune::Pixels;
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum InventoryPage {
    #[default]
    Overview,
    Apps,
    Files,
    Terminals,
    Agents,
    System,
}

#[derive(Default)]
pub(super) struct Dashboard {
    pub target: Option<Host>,
    pub data: Option<Result<Computer, String>>,
    pub page: InventoryPage,
    pub query: TextEdit,
    pub adding: bool,
    pub alias: TextEdit,
    pub windows: bool,
    pub menu: bool,
    pub picking: bool,
    pub expanded: Option<String>,
    pub preview: Option<(Pane, Option<Result<String, String>>)>,
    pub full: bool,
    pub files: Option<(String, Option<Result<files::Results, String>>)>,
    pub review: Option<String>,
    pub note: Option<String>,
    pub busy: bool,
    pub more: usize,
    pub local_name: String,
    pub names: HashMap<String, String>,
    refresh: Option<watch::Sender<InventoryPage>>,
    ticket: u64,
    voice_blocked: bool,
}

pub(super) struct Application {
    pub name: String,
    pub process: Option<ProcessId>,
    pub windows: Vec<Window>,
    pub frontmost: bool,
    pub icon: Option<Pixels>,
}

#[derive(Default)]
pub(super) struct Computer {
    pub name: String,
    pub description: String,
    pub apps: Vec<Application>,
    pub terminals: Vec<(String, String)>,
    pub panes: Vec<Pane>,
    pub compi_icon: Option<Pixels>,
    pub agents: Vec<String>,
    pub sessions: Vec<Item>,
    pub system: System,
    pub displays: Vec<String>,
    pub playback: Option<desktop::Playback>,
}

impl Computer {
    pub fn local(inv: &Inventory) -> Self {
        let mut windows: HashMap<_, Vec<_>> = HashMap::new();
        for window in &inv.windows {
            windows
                .entry(window.process)
                .or_default()
                .push(window.clone());
        }
        let apps = inv
            .apps
            .iter()
            .map(|a| Application {
                name: a.name.clone(),
                process: Some(a.process),
                windows: windows.remove(&a.process).unwrap_or_default(),
                frontmost: a.frontmost,
                icon: None,
            })
            .collect();
        let terminals = inv
            .terminals
            .iter()
            .filter_map(|term| {
                let (pid, kind) = match term {
                    Terminal::Host { process } => (process.pid, "Host"),
                    Terminal::Shell { process } => (process.pid, "Shell"),
                    Terminal::TmuxPane { .. } => return None,
                };
                let index = inv
                    .processes
                    .binary_search_by_key(&pid, |p| p.id.pid)
                    .ok()?;
                Some((
                    inv.processes[index].executable.clone(),
                    format!("{kind} · PID {pid}"),
                ))
            })
            .collect();
        let agents = inv
            .agents
            .iter()
            .map(|agent| format!("{} · PID {}", agent.name, agent.process.pid))
            .collect();
        Self {
            apps,
            terminals,
            agents,
            ..Default::default()
        }
    }
}

#[derive(Default)]
struct LocalCache {
    identity: Option<(String, String)>,
    #[cfg(target_os = "macos")]
    icons: HashMap<ProcessId, Pixels>,
}
impl LocalCache {
    fn read(&mut self, page: InventoryPage) -> Result<Computer, String> {
        let inv = Inventory::capture()?;
        let mut data = Computer::local(&inv);
        (data.name, data.description) =
            self.identity.get_or_insert_with(machines::identity).clone();
        #[cfg(target_os = "macos")]
        {
            self.icons
                .retain(|id, _| inv.apps.iter().any(|app| app.process == *id));
            let missing: Vec<_> = inv
                .apps
                .iter()
                .filter(|a| !self.icons.contains_key(&a.process))
                .cloned()
                .collect();
            if !missing.is_empty() {
                let mut icons = desktop::icons(&missing);
                for app in missing {
                    if let Some(image) = icons
                        .remove(&app.process.pid)
                        .and_then(|bytes| rune::image::png_rgba8(&bytes).ok())
                    {
                        self.icons.insert(
                            app.process,
                            Pixels::from_rgba(image.width(), image.height(), image.into_raw()),
                        );
                    }
                }
            }
            for app in &mut data.apps {
                app.icon = app.process.and_then(|id| self.icons.get(&id).cloned());
            }
        }
        data.displays = desktop::displays();
        match page {
            InventoryPage::Overview => data.playback = desktop::playback(),
            #[cfg(target_os = "macos")]
            InventoryPage::Terminals => data.panes = terminal::panes(&inv),
            InventoryPage::System => data.system = machines::local_system(&inv),
            _ => (),
        }
        Ok(data)
    }
}

#[cfg(target_os = "macos")]
pub(super) fn known_icon(name: &str, excluded: &[String]) -> Option<Pixels> {
    let bytes = desktop::known_app_icon(name, excluded)?;
    let image = rune::image::png_rgba8(&bytes).ok()?;
    Some(Pixels::from_rgba(
        image.width(),
        image.height(),
        image.into_raw(),
    ))
}

fn remote(host: &Host, excluded: &[String]) -> Result<Computer, String> {
    let snap = host.inspect(excluded)?;
    let apps = snap
        .apps
        .into_iter()
        .map(|name| Application {
            #[cfg(windows)]
            icon: None,
            #[cfg(target_os = "macos")]
            icon: known_icon(&name, excluded),
            name,
            process: None,
            windows: vec![],
            frontmost: false,
        })
        .collect();
    let terminals = snap
        .system
        .processes
        .iter()
        .filter_map(|process| {
            let name = process.split([' ', '·']).next()?;
            matches!(
                name.to_ascii_lowercase().trim_end_matches(".exe"),
                "windowsterminal"
                    | "powershell"
                    | "pwsh"
                    | "cmd"
                    | "bash"
                    | "zsh"
                    | "fish"
                    | "tmux"
                    | "wezterm"
                    | "compi"
            )
            .then(|| (name.into(), "Running".into()))
        })
        .collect();
    Ok(Computer {
        name: snap.name,
        description: format!("{} · SSH: {}", snap.description, host.alias),
        #[cfg(windows)]
        compi_icon: None,
        #[cfg(target_os = "macos")]
        compi_icon: if snap.panes.iter().any(|pane| pane.app == "Compi") {
            known_icon("Compi", excluded)
        } else {
            None
        },
        apps,
        terminals,
        panes: snap.panes,
        agents: snap.agents,
        sessions: snap.sessions,
        system: snap.system,
        displays: snap.displays,
        playback: None,
    })
}

impl Dashboard {
    pub fn computer(&self) -> Option<&Computer> {
        self.data.as_ref()?.as_ref().ok()
    }
    pub fn name(&self) -> &str {
        if let Some(host) = &self.target {
            self.names.get(&host.alias).unwrap_or(&host.alias)
        } else if self.local_name.is_empty() {
            crate::activity::this_computer()
        } else {
            &self.local_name
        }
    }
    fn clear_private(&mut self) {
        self.preview = None;
        self.files = None;
        self.full = false;
        self.review = None;
        self.busy = false;
        self.ticket += 1;
    }
    pub(super) fn accept(&mut self, result: Result<Computer, String>) {
        if let Ok(data) = &result {
            if let Some(host) = &self.target {
                self.names.insert(host.alias.clone(), data.name.clone());
            } else {
                self.local_name.clone_from(&data.name);
            }
            if self
                .preview
                .as_ref()
                .is_some_and(|(pane, _)| !data.panes.contains(pane))
            {
                self.preview = None;
                self.full = false;
            }
        } else {
            self.clear_private();
        }
        self.data = Some(result);
    }
    pub fn switch(&mut self, page: InventoryPage) {
        self.clear_private();
        self.page = page;
        self.query = Default::default();
        self.expanded = None;
        self.more = 0;
        self.note = None;
        self.menu = false;
        if let Some(refresh) = &self.refresh {
            refresh.send_replace(page);
        }
    }
    pub fn toggle(&mut self, key: &str) {
        self.preview = None;
        self.full = false;
        if self.page == InventoryPage::System {
            self.more = 0;
        }
        self.expanded = (self.expanded.as_deref() != Some(key)).then(|| key.to_owned());
    }
}

pub enum MachineRequest {
    Watch {
        epoch: u64,
        host: Option<Host>,
        pages: watch::Receiver<InventoryPage>,
        closed: oneshot::Receiver<()>,
    },
    Search {
        epoch: u64,
        ticket: u64,
        query: String,
    },
    Capture {
        epoch: u64,
        ticket: u64,
        host: Option<Host>,
        pane: Pane,
    },
    Control {
        epoch: u64,
        ticket: u64,
        control: Control,
    },
    #[cfg(target_os = "macos")]
    Speech {
        epoch: u64,
        ticket: u64,
        words: oneshot::Receiver<Result<String, String>>,
    },
}

pub enum Control {
    Minimize(ProcessId, u64),
    Media(String, &'static str),
}

impl MachineRequest {
    pub(crate) fn run(self, app: AppHandle<SettingsState>, activity: Option<mpsc::Sender<()>>) {
        use crate::settings::background;
        match self {
            Self::Watch {
                epoch,
                host,
                mut pages,
                mut closed,
            } => {
                tokio::spawn(async move {
                    let mut cache = LocalCache::default();
                    loop {
                        let page = *pages.borrow_and_update();
                        let target = host.clone();
                        let read = tokio::task::spawn_blocking(move || {
                            let result = machines::permitted(|settings| match target {
                                Some(host)
                                    if settings.machine_hosts.get(&host.alias)
                                        == Some(&host.windows) =>
                                {
                                    remote(&host, &settings.excluded_apps)
                                }
                                Some(_) => Err("This computer is no longer saved.".into()),
                                None => cache.read(page),
                            });
                            (cache, result)
                        });
                        let result =
                            tokio::select! {biased; _=&mut closed=>return, value=read=>value};
                        let (next, result) = result.unwrap_or_else(|_| {
                            (
                                Default::default(),
                                Err("Could not inspect this computer.".into()),
                            )
                        });
                        cache = next;
                        let offline = result.is_err();
                        app.update_if(move |s, _| {
                            if !s.workspace.inventory.current(epoch)
                                || s.workspace.machine.page != page
                            {
                                return false;
                            }
                            s.workspace.machine.accept(result);
                            true
                        });
                        tokio::select! {biased; _=&mut closed=>return,change=pages.changed()=>if change.is_err(){return}, _=tokio::time::sleep(Duration::from_secs(if host.is_some(){12}else{4})),if !offline || host.is_none()=>()}
                    }
                });
            }
            Self::Search {
                epoch,
                ticket,
                query,
            } => background(
                app,
                activity,
                move || files::search(&query),
                move |s, res| {
                    if let Some(d) = s.machine_reply(epoch, ticket) {
                        if let Some((_, slot)) = &mut d.files {
                            *slot = Some(res.unwrap_or_else(|| Err("Search stopped.".into())));
                        }
                    }
                },
            ),
            Self::Capture {
                epoch,
                ticket,
                host,
                pane,
            } => background(
                app,
                activity,
                move || {
                    machines::permitted(|settings| match host {
                        Some(host)
                            if settings.machine_hosts.get(&host.alias) == Some(&host.windows) =>
                        {
                            host.capture(&pane, &settings.excluded_apps)
                        }
                        Some(_) => Err("Computer removed.".into()),
                        #[cfg(windows)]
                        None => Err("Local terminal previews are unavailable on Windows.".into()),
                        #[cfg(target_os = "macos")]
                        None => terminal::capture(&pane),
                    })
                },
                move |s, res| {
                    if let Some(d) = s.machine_reply(epoch, ticket) {
                        if let Some((_, slot)) = &mut d.preview {
                            *slot = Some(res.unwrap_or_else(|| Err("Preview stopped.".into())));
                        }
                    }
                },
            ),
            Self::Control {
                epoch,
                ticket,
                control,
            } => background(
                app,
                activity,
                move || match control {
                    Control::Minimize(id, win) => desktop::minimize(id, win),
                    Control::Media(player, action) => desktop::media(&player, action),
                },
                move |s, res| {
                    if let Some(d) = s.machine_reply(epoch, ticket) {
                        d.note = Some(
                            res.unwrap_or_else(|| Err("Control unavailable.".into()))
                                .unwrap_or_else(|e| e),
                        );
                        if let Some(tx) = &d.refresh {
                            tx.send_replace(d.page);
                        }
                    }
                },
            ),
            #[cfg(target_os = "macos")]
            Self::Speech {
                epoch,
                ticket,
                words,
            } => {
                tokio::spawn(async move {
                    let result = words.await;
                    app.update(move |s, _| {
                        if let Some(d) = s.machine_reply(epoch, ticket) {
                            match result {
                                Ok(Ok(words)) if !words.trim().is_empty() => d.review = Some(words),
                                Ok(Err(e)) => d.note = Some(e),
                                _ => (),
                            }
                        }
                    });
                });
            }
        }
    }
}

impl SettingsState {
    fn machine_reply(&mut self, epoch: u64, ticket: u64) -> Option<&mut Dashboard> {
        let w = &mut self.workspace;
        if !w.inventory.current(epoch) || w.machine.ticket != ticket {
            return None;
        }
        w.machine.busy = false;
        Some(&mut w.machine)
    }
    pub(super) fn watch_machine(&mut self) {
        if self.preview || !self.workspace.visible {
            return;
        }
        let w = &mut self.workspace;
        let closed = w.inventory.start();
        let epoch = w.inventory.epoch;
        let host = w.machine.target.clone();
        let (tx, pages) = watch::channel(w.machine.page);
        w.machine.refresh = Some(tx);
        self.emit(UiAction::Machine(MachineRequest::Watch {
            epoch,
            host,
            pages,
            closed,
        }));
    }
    pub(super) fn close_machine(&mut self) {
        let w = &mut self.workspace;
        if w.inventory.stop.is_some() || w.machine.target.is_some() {
            w.inventory.stop = None;
            let target = if self.tab == Tab::Machines {
                w.machine.target.take()
            } else {
                None
            };
            w.machine = Dashboard {
                target,
                voice_blocked: w.machine.voice_blocked,
                ..Default::default()
            };
            self.sync_machine_voice(false);
        }
    }
    pub(super) fn choose_machine(&mut self, target: Option<Host>) {
        if self.preview || self.mercury.recording.is_some() {
            return;
        }
        let w = &mut self.workspace;
        w.select(None);
        w.machine.picking = false;
        w.machine.adding = false;
        if w.machine.target == target && w.machine.computer().is_some() {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            self.mercury.close_controls();
            self.mercury.feedback = None;
        }
        let d = &mut w.machine;
        *d = Dashboard {
            target,
            local_name: std::mem::take(&mut d.local_name),
            names: std::mem::take(&mut d.names),
            voice_blocked: d.voice_blocked,
            ..Default::default()
        };
        self.sync_machine_voice(self.mercury.focused);
        self.watch_machine();
    }
    pub(crate) fn sync_machine_voice(&mut self, active: bool) {
        let d = &mut self.workspace.machine;
        #[cfg(target_os = "macos")]
        if !active && self.mercury.embedded && self.tab == Tab::Machines {
            d.clear_private();
        }
        let block = active && self.tab == Tab::Machines && d.target.is_some();
        if block != d.voice_blocked {
            d.voice_blocked = block;
            #[cfg(target_os = "macos")]
            if let Some(tx) = &self.mercury.commands {
                let _ = tx.send(SessionCommand::MachineTarget(block));
            }
        }
    }
    pub(crate) fn remote_machine(&self) -> bool {
        self.tab == Tab::Machines && self.workspace.machine.target.is_some()
    }
    #[cfg(target_os = "macos")]
    pub(crate) fn machine_online(&self) -> bool {
        let d = &self.workspace.machine;
        d.computer().is_some() && !d.busy && d.review.is_none() && !d.picking
    }
    #[cfg(target_os = "macos")]
    pub(crate) fn machine_speech(&mut self) {
        let Some(tx) = &self.mercury.commands else {
            return;
        };
        let d = &mut self.workspace.machine;
        if !d.voice_blocked
            || self.preview
            || d.busy
            || d.computer().is_none()
            || d.review.is_some()
        {
            return;
        }
        let (result, words) = oneshot::channel();
        if tx.send(SessionCommand::MachineSpeech { result }).is_err() {
            d.note = Some("Voice is unavailable.".into());
            return;
        }
        d.busy = true;
        d.note = None;
        d.ticket += 1;
        let ticket = d.ticket;
        self.emit(UiAction::Machine(MachineRequest::Speech {
            epoch: self.workspace.inventory.epoch,
            ticket,
            words,
        }));
    }
    pub(super) fn machine_request(
        &mut self,
        make: impl FnOnce(u64, u64, &mut Dashboard) -> MachineRequest,
    ) {
        let w = &mut self.workspace;
        if self.preview
            || w.machine.busy
            || w.machine.computer().is_none()
            || w.inventory.stop.is_none()
        {
            return;
        }
        let d = &mut w.machine;
        d.note = None;
        d.busy = true;
        d.ticket += 1;
        let request = make(w.inventory.epoch, d.ticket, d);
        self.emit(UiAction::Machine(request));
    }
}
