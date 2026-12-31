//! Haste Rune desktop UI:
//! - Bottom-center moving-holographic `wgpu` pill overlay (draggable & pinnable)
//! - Click-through gliding agent cursor overlay with iridescent ribbon trail
//! - Tray controls, desktop companion, Settings and first-run setup
//! - Headless GPU PNG renderer (`headless::render_all_snapshots`)

// The dev runner and the installed app can use the same binary.
static DEV: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var_os("HASTE_INSTANCE").is_some());

// Keep labels static even in views that redraw every frame.
macro_rules! app_label {
    ($prefix:literal $(, $suffix:expr)*) => {
        if *crate::DEV {
            concat!($prefix, "Haste Dev" $(, $suffix)*)
        } else {
            concat!($prefix, "Haste" $(, $suffix)*)
        }
    };
}

#[cfg(any(windows, target_os = "macos"))]
mod activity;
pub mod cursor;
mod dev_display;
mod hare;
pub mod headless;
pub mod holo_painter;
pub mod icons;
#[cfg(target_os = "macos")]
mod macos_permissions;
pub mod palette;
pub mod pill;
#[cfg(windows)]
mod pointing;
mod preview;
pub mod settings;
mod startup;
mod tray;
mod voice_setup;

use crate::cursor::CursorOverlayState;
use crate::pill::{PillCallbacks, PillOverlayState};
use crate::settings::{
    BrowserAction, SettingsState, SpeechAction, Tab, UiAction, UiActions, WINDOW_MIN_SIZE,
    WINDOW_SIZE,
};
use haste_core::agent::model::{ModelClient, OpenRouterClient};
use haste_core::agent::tools::ToolRegistry;
use haste_core::auth::chatgpt::{ChatGptAuth, ChatGptSession};
use haste_core::auth::keychain;
use haste_core::auth::openrouter;
use haste_core::auth::responses::ChatGptResponsesClient;
use haste_core::error::Result;
use haste_core::hotkey::{HotkeyEvent, Hotkeys};
use haste_core::integrations::cdp::CdpHandle;
use haste_core::integrations::compi;
use haste_core::integrations::cua::CuaClient;
use haste_core::overlay::{Overlay, PillState, SettingsPage, TaskView};
use haste_core::safety::DefaultGate;
use haste_core::session::{self, SessionCommand, SessionControls, SessionDeps};
use haste_core::storage::{DevArtifacts, DictationStore, HistoryStore, ProviderKind, Settings};
use haste_core::voice::LocalVoiceEngine;
use rune::{App, AppHandle, AppSpec, OverlayHandle};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::mpsc;

/// Bridge from `haste_core::overlay::Overlay` into the live Rune desktop.
pub struct RuneOverlay {
    #[cfg(target_os = "macos")]
    remote_tasks: tokio::sync::watch::Sender<Vec<haste_core::remote::TaskInfo>>,
    app: AppHandle<SettingsState>,
    pill: OverlayHandle<PillOverlayState>,
    cursor: OverlayHandle<CursorOverlayState>,
    #[cfg(windows)]
    command_hold: Option<tokio::sync::watch::Sender<bool>>,
}

impl Overlay for RuneOverlay {
    #[cfg(windows)]
    fn command_held(&self, held: bool) {
        if let Some(signal) = &self.command_hold {
            signal.send_replace(held);
        }
    }
    fn set(&self, state: PillState) {
        let activity = match &state {
            PillState::Listening { command: true, .. } => "Recording a command",
            PillState::Listening { locked: true, .. } => "Recording hands-free",
            PillState::Listening { .. } => "Recording",
            PillState::Thinking => "Thinking…",
            PillState::NeedsApproval { .. } => "Approval needed",
            _ => "",
        };
        let recording = match &state {
            PillState::Listening {
                locked, command, ..
            } => Some(settings::home::Recording {
                locked: *locked,
                command: *command,
            }),
            _ => None,
        };
        let pose = hare::Pose::for_state(&state);
        self.app.update_if(move |s, tx| {
            #[cfg(target_os = "macos")]
            let finished_dispatch =
                activity.is_empty() && std::mem::take(&mut s.mercury.dispatching);
            #[cfg(not(target_os = "macos"))]
            let finished_dispatch = false;
            // Never replay a completion that happened off screen.
            let pose = if pose == hare::Pose::Success
                && (!settings::home::mounted(s) || !s.mercury.visible() || !tx.window_visible())
            {
                hare::Pose::Idle
            } else {
                pose
            };
            if !finished_dispatch
                && s.activity == activity
                && s.mercury.recording == recording
                && s.mercury.pose == pose
            {
                return false;
            }
            if recording.is_none() {
                s.mercury.level = Default::default();
            }
            s.mercury.recording = recording;
            s.mercury.pose = pose;
            s.activity = activity;
            s.sync_tray();
            true
        });

        self.pill.update(move |st, _| {
            if st.callbacks.preview {
                st.set_tasks(preview::example_tasks(&state));
            }
            st.set_pill_state(state);
            st.sync_visibility();
        });
    }

    fn tasks(&self, tasks: Vec<TaskView>) {
        #[cfg(target_os = "macos")]
        self.remote_tasks.send_modify(|current| {
            current.clear();
            current.extend(tasks.iter().map(haste_core::remote::TaskInfo::from));
        });
        #[cfg(target_os = "macos")]
        let selected = tasks
            .iter()
            .find(|t| t.selected)
            .map(|t| (t.id, haste_core::daemon::feed::task_id(t.id)));
        #[cfg(target_os = "macos")]
        let target = selected.as_ref().and_then(|(_, receipt)| receipt.clone());
        let live = tasks.clone();
        self.app.update(move |s, _| {
            #[cfg(target_os = "macos")]
            if live.is_empty() && !s.tasks.is_empty() {
                s.mercury.tasks_finished();
            }
            #[cfg(target_os = "macos")]
            if s.mercury.dispatching && s.tab == Tab::Home && live.len() > s.tasks.len() {
                // Capture the receipt before posting to Rune: a quick command
                // can finish before this frame, removing its live view ID.
                if let Some((id, receipt)) =
                    selected.filter(|(id, _)| !s.tasks.iter().any(|old| old.id == *id))
                {
                    s.mercury.dispatching = false;
                    s.workspace.focus_home(receipt, id);
                }
            }
            s.tasks = live;
            s.sync_tray();
        });
        self.pill.update(move |st, _| {
            #[cfg(target_os = "macos")]
            st.set_activity_target(target);
            st.set_tasks(tasks);
            st.sync_visibility();
        });
    }

    fn history_changed(&self) {
        self.app.update_if(|s, _| {
            let refresh = s.tab == Tab::History;
            #[cfg(target_os = "macos")]
            let refresh = refresh || matches!(s.tab, Tab::Home | Tab::Activity);
            #[cfg(windows)]
            let refresh = refresh || s.tab == Tab::Activity;
            if refresh && s.desktop.as_ref().is_some_and(|d| d.app.is_visible()) {
                s.refresh_history();
            }
            false
        });
    }

    fn open_settings(&self, page: SettingsPage) -> Result<()> {
        settings::show_page(&self.app, page)
    }

    fn set_level(&self, level: haste_core::voice::VoiceLevel) {
        if self.app.is_visible() {
            self.app.update_if(move |s, tx| {
                if !settings::home::mounted(s)
                    || s.mercury.recording.is_none()
                    || s.mercury.level == level
                {
                    return false;
                }
                s.mercury.level = level;
                if !s.mercury.visible() || !tx.window_visible() {
                    return false;
                }
                tx.live_only();
                true
            });
        }
        self.pill.update_if(move |st, tx| {
            if st.voice_level == level {
                return false;
            }
            st.voice_level = level;
            tx.live_only();
            st.is_visible()
        });
    }

    fn cursor_to(&self, x: i64, y: i64) {
        cursor::move_to(&self.cursor, x as f32, y as f32);
    }

    fn cursor_click(&self, x: i64, y: i64) {
        cursor::click_at(&self.cursor, x as f32, y as f32);
    }
}

/// A login launch has no destination; explicit launches open the companion or Settings.
pub fn run_desktop_app(page: Option<Tab>) -> Result<()> {
    #[cfg(target_os = "macos")]
    settings::wait_for_previous_app();
    if std::env::var_os("HASTE_INSTANCE").is_none() && !rune::single_instance("dev.haste.app") {
        return Ok(());
    }
    let preview = std::env::var_os("HASTE_PREVIEW").is_some();
    let live_runner = (!preview && std::env::var_os("HASTE_DEV_RUNNER").is_some())
        .then(|| mpsc::channel::<()>(1));
    let dev_activity = live_runner.as_ref().map(|(tx, _)| tx.downgrade());
    let mut initial_settings = Settings::load();
    if preview {
        initial_settings.first_run_complete = true;
    }
    let show_window_now = page.is_some() || !initial_settings.first_run_complete;
    let history_store = Arc::new(HistoryStore::default_store());

    let (ui_action_tx, mut ui_action_rx) = mpsc::unbounded_channel();
    let (session_cmd_tx, mut session_cmd_rx) = mpsc::unbounded_channel::<SessionCommand>();

    let actions = UiActions {
        dispatch: Arc::new({
            let dev_activity = dev_activity.clone();
            move |act| {
                let activity = if let Some(dev) = &dev_activity {
                    let Some(lease) = dev.upgrade() else { return };
                    Some(lease)
                } else {
                    None
                };
                let _ = ui_action_tx.send((act, activity));
            }
        }),
    };
    let dispatch = actions.dispatch.clone();

    let mut spec =
        AppSpec::<SettingsState>::without_init(app_label!(""), WINDOW_SIZE, settings::view);
    spec.min_size = Some(WINDOW_MIN_SIZE);
    spec.fonts = pill::FONTS;
    spec.families = rune_theme_opencode::FAMILIES;
    spec.on_key = Some(tray::desktop_key);
    spec.poll = Some(settings::home::poll);

    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    // Set the running companion's Dock icon independently of the stable
    // launcher. Older signed launchers keep their original resources.
    #[cfg(target_os = "macos")]
    {
        let icon: &[u8] = if *DEV {
            include_bytes!("../../../assets/app-icon/dev.icns")
        } else {
            include_bytes!("../../../assets/app-icon/icon.icns")
        };
        let _ = rune::set_app_icon(icon);
    }
    let config = initial_settings.clone();
    let home_commands = session_cmd_tx.clone();
    let mut app = App::new_with(spec, move || {
        let mut state = SettingsState::new(initial_settings, Vec::new(), actions);
        state.mercury.commands = Some(home_commands);
        #[cfg(any(windows, target_os = "macos"))]
        {
            state.workspace.visible = show_window_now;
        }
        if state.settings.first_run_complete {
            if let Some(page) = page {
                state.navigate(page);
            }
        }
        state
    })
    .standard_menus()
    .srgb_blend(true)
    .compositor(pill::HoloPillCompositor::new())
    .on_focus(|s, focused, _tx| {
        s.mercury.focused = focused;
        #[cfg(target_os = "macos")]
        settings::home::sync_host(s, _tx.window_visible());
    })
    .on_visibility(|_s, _visible, _| {
        #[cfg(target_os = "macos")]
        settings::home::sync_host(_s, _visible);
        #[cfg(any(windows, target_os = "macos"))]
        _s.observe(_visible);
    })
    .on_close(|s, _| {
        s.cancel_recording();
        s.stop_preview();
        s.mercury.focused = false;
        #[cfg(target_os = "macos")]
        {
            s.mercury.leave_home();
            settings::home::sync_host(s, false);
        }
        #[cfg(any(windows, target_os = "macos"))]
        s.observe(false);
        if let Some(link) = &s.desktop {
            link.app.set_dock_icon(false);
        }
    })
    .on_reopen(|s, visible, _| {
        if !visible {
            s.open_desktop(Tab::Home);
        }
        !visible
    })
    .on_open_args(|s, launch, _| {
        let tab = if launch.args().iter().any(|arg| arg == "--settings") {
            Tab::General
        } else {
            Tab::Home
        };
        s.open_desktop(tab);
    })
    .keep_running()
    .release_gpu_when_closed();
    if !show_window_now {
        app = app.windowless().accessory();
    }

    let app_handle: AppHandle<SettingsState> = app.handle();
    app_handle.set_dock_icon(show_window_now);

    let commands = session_cmd_tx.clone();
    let pill_callbacks = PillCallbacks {
        preview,
        #[cfg(target_os = "macos")]
        on_request_permission: Some(Arc::new(haste_core::platform::macos::request_permission)),
        #[cfg(not(target_os = "macos"))]
        on_request_permission: None,
        on_command: Arc::new(move |command| {
            let _ = session_cmd_tx.send(command);
        }),
        #[cfg(target_os = "macos")]
        on_open_activity: Arc::new({
            let h = app_handle.clone();
            move |task| {
                h.update(move |s, _| {
                    s.open_desktop(Tab::Activity);
                    s.workspace.show_task(task);
                })
            }
        }),
        on_open_settings: Arc::new({
            let h = app_handle.clone();
            move || h.update(|s, _| s.open_desktop(Tab::General))
        }),
        on_pin_changed: Arc::new({
            let send = dispatch.clone();
            move |pinned| {
                send(UiAction::TogglePin(pinned));
            }
        }),
        on_position: Arc::new({
            let send = dispatch.clone();
            move |x, y, display| {
                send(UiAction::Position(x, y, display));
            }
        }),
    };

    // A tray-only launch warms the pill for the first hotkey. With Settings
    // open let Rune paint that window first and bring up the GPU in parallel.
    let pill_handle = pill::install(&mut app, pill_callbacks, !cfg!(windows) || !show_window_now);
    let cursor_handle = cursor::install(&mut app);
    pill::configure(&pill_handle, None, &config.pill, config.theme);
    cursor::configure(&cursor_handle, &config.pill);

    tray::install(&mut app);
    #[cfg(target_os = "macos")]
    {
        let pill = pill_handle.clone();
        app_handle.update(move |s, tx| {
            s.mercury.floating = Some(pill);
            settings::home::sync_host(s, tx.window_visible());
        });
    }

    #[cfg(target_os = "macos")]
    let (remote_tasks, task_state) = tokio::sync::watch::channel(Vec::new());
    #[cfg(windows)]
    let (command_hold, picker) = (*DEV && !preview)
        .then(|| {
            let (send, receive) = tokio::sync::watch::channel(false);
            (send, (receive, pointing::install(&mut app)))
        })
        .unzip();
    let overlay: Arc<dyn Overlay> = Arc::new(RuneOverlay {
        #[cfg(target_os = "macos")]
        remote_tasks,
        app: app_handle.clone(),
        pill: pill_handle.clone(),
        cursor: cursor_handle.clone(),
        #[cfg(windows)]
        command_hold,
    });

    if preview {
        preview::start(app_handle.clone(), overlay.clone(), cursor_handle.clone());
    }
    let voice = LocalVoiceEngine::new(config.microphone.clone());
    let mut runtime = Desktop {
        gate: Arc::new(DefaultGate::from_settings(&config)),
        model: Arc::default(),
        settings: Arc::new(RwLock::new(config)),
        app: app_handle,
        pill: pill_handle,
        cursor: cursor_handle,
        history: history_store,
        dictations: Arc::new(HistoryStore::dictations()),
        voice: Arc::new(voice),
        hotkeys: Arc::new(Mutex::new(None)),
        #[cfg(any(target_os = "macos", windows))]
        remote: None,
        commands,
        preview,
    };

    #[cfg(target_os = "macos")]
    if !preview {
        haste_core::daemon::start(runtime.settings.clone())?;
    }

    std::thread::Builder::new()
        .name("haste-runtime".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(async move {
                #[cfg(windows)]
                tokio::spawn(tray::windows::watch(runtime.app.clone()));
                #[cfg(windows)]
                if let Some((holds, handle)) = picker {
                    tokio::spawn(haste_core::platform::native::pointing::track(
                        holds,
                        runtime.settings.clone(),
                        move |target, foil, reduced| pointing::show(&handle, target, foil, reduced),
                    ));
                }
                if !preview {
                    #[cfg(any(target_os = "macos", windows))]
                    {
                        #[cfg(windows)]
                        let (controls, mut updates) = haste_core::daemon::host::attach();
                        #[cfg(target_os = "macos")]
                        let (controls, mut updates) = haste_core::remote::start(
                            task_state,
                            runtime.commands.clone(),
                            runtime.model.clone(),
                            runtime.settings.clone(),
                        );
                        runtime.remote = Some(controls);
                        let app = runtime.app.clone();
                        tokio::spawn(async move {
                            while updates.changed().await.is_ok() {
                                let status = updates.borrow_and_update().clone();
                                app.update(move |s, _| s.set_remote(status));
                            }
                        });
                    }
                    let startup = live_runner.map(|(tx, rx)| {
                        let startup = tx.clone();
                        preview::watch(runtime.app.clone(), tx, rx);
                        startup
                    });
                    runtime.speech(SpeechAction::Check, startup.clone());
                    runtime.refresh_models(startup);
                    let deps = runtime.session_deps(overlay).await;
                    let controls = SessionControls {
                        commands: session_cmd_rx,
                        dev_activity,
                    };
                    let (hotkey_tx, hotkey_rx) = mpsc::unbounded_channel::<HotkeyEvent>();
                    tokio::spawn(session::run(deps, hotkey_rx, Some(controls)));
                    #[cfg(target_os = "macos")]
                    {
                        // The focused window can still discard a recording if
                        // macOS has not granted global shortcut access.
                        let escape = hotkey_tx.downgrade();
                        runtime
                            .app
                            .update(move |s, _| s.mercury.escape = Some(escape));
                        macos_permissions::watch(&runtime, hotkey_tx);
                    }
                    #[cfg(not(target_os = "macos"))]
                    if let Some(mut input) =
                        attach_hotkeys(&runtime.hotkeys, &runtime.settings, &runtime.app)
                    {
                        tokio::spawn(async move {
                            while let Some(event) = input.recv().await {
                                if hotkey_tx.send(event).is_err() {
                                    break;
                                }
                            }
                        });
                    }
                } else {
                    tokio::spawn(async move {
                        while let Some(command) = session_cmd_rx.recv().await {
                            overlay.set(match command {
                                SessionCommand::StartListening { .. } => PillState::Listening {
                                    locked: true,
                                    command: true,
                                    partial: String::new(),
                                },
                                SessionCommand::StopListening => PillState::Idle,
                                #[cfg(target_os = "macos")]
                                SessionCommand::RecordTask(_) => PillState::Listening {
                                    locked: true,
                                    command: true,
                                    partial: String::new(),
                                },
                                #[cfg(target_os = "macos")]
                                SessionCommand::Dispatch(text) => PillState::Reply {
                                    text: format!("Preview: {text}"),
                                },
                                SessionCommand::Example(_, phrase) => PillState::Reply {
                                    text: format!("Preview: {phrase}"),
                                },
                                SessionCommand::Approve(true) | SessionCommand::Decide(_, true) => {
                                    PillState::Done {
                                        summary: "Approved in preview".into(),
                                        artifacts: DevArtifacts::default(),
                                    }
                                }
                                _ => PillState::Cancelled,
                            });
                        }
                    });
                }
                while let Some((action, activity)) = ui_action_rx.recv().await {
                    runtime.handle(action, activity).await;
                }
            });
        })
        .expect("spawn runtime thread");

    dev_display::run(app);
    Ok(())
}

struct Desktop {
    settings: Arc<RwLock<Settings>>,
    gate: Arc<DefaultGate>,
    model: Arc<RwLock<Option<Arc<dyn ModelClient>>>>,
    app: AppHandle<SettingsState>,
    pill: OverlayHandle<PillOverlayState>,
    cursor: OverlayHandle<CursorOverlayState>,
    history: Arc<HistoryStore>,
    dictations: Arc<DictationStore>,
    voice: Arc<LocalVoiceEngine>,
    hotkeys: Arc<Mutex<Option<Hotkeys>>>,
    #[cfg(target_os = "macos")]
    remote: Option<mpsc::UnboundedSender<haste_core::remote::Control>>,
    #[cfg(windows)]
    remote: Option<haste_core::daemon::host::Controls>,
    commands: mpsc::UnboundedSender<SessionCommand>,
    preview: bool,
}

fn error_text(error: haste_core::error::Error) -> String {
    match error.fix {
        Some(fix) => format!("{} {fix}", error.message),
        None => error.message,
    }
}

fn attach_hotkeys(
    slot: &Mutex<Option<Hotkeys>>,
    settings: &RwLock<Settings>,
    app: &AppHandle<SettingsState>,
) -> Option<mpsc::UnboundedReceiver<HotkeyEvent>> {
    let (mut listener, input) = match Hotkeys::listen() {
        Ok(pair) => pair,
        Err(error) => {
            let message = error_text(error);
            app.update(move |s, _| {
                s.hotkey_error = Some(message);
                s.sync_tray();
            });
            return None;
        }
    };
    // Use the latest shortcuts after a grant. Keep a working listener even
    // with invalid bindings so Settings can repair them without a restart.
    let settings = settings.read().unwrap();
    let error = listener.rebind_configured(&settings).err().map(error_text);
    *slot.lock().unwrap() = Some(listener);
    app.update(move |s, _| {
        s.hotkey_error = error;
        s.sync_tray();
    });
    Some(input)
}

impl Desktop {
    async fn session_deps(&self, overlay: Arc<dyn Overlay>) -> SessionDeps {
        let mut registry = match CuaClient::connect().await {
            Ok(cua) => ToolRegistry::from_cua(cua),
            Err(e) => {
                eprintln!("Haste: desktop control unavailable: {}", e.message);
                ToolRegistry::empty()
            }
        };
        let artifacts = Arc::new(Mutex::new(DevArtifacts::default()));
        let cdp = CdpHandle::new(self.settings.read().unwrap().cdp_port, artifacts.clone());
        for tool in cdp.tools().into_iter().chain(compi::compi_tools()) {
            registry.add_local(tool);
        }
        SessionDeps {
            voice: self.voice.clone(),
            overlay,
            model: self.model.clone(),
            tools: Arc::new(registry),
            gate: self.gate.clone(),
            settings: self.settings.clone(),
            artifacts,
            history: self.history.clone(),
            dictations: self.dictations.clone(),
        }
    }

    fn refresh_models(&self, activity: Option<mpsc::Sender<()>>) {
        // Read credentials once on the runtime thread, before accepting commands.
        // Settings and the first session must agree on which accounts are available.
        let chatgpt = signed_in_session();
        let signed_in = chatgpt.is_some();
        let key = keychain::load_openrouter_key().ok().flatten();
        let openrouter_configured = key.is_some();
        if signed_in || openrouter_configured {
            self.app.update(move |s, _| {
                s.chatgpt = chatgpt;
                s.openrouter_configured = openrouter_configured;
            });
        }
        *self.model.write().unwrap() =
            model_client(&self.settings.read().unwrap(), signed_in, || key);
        if !signed_in {
            return;
        }
        let app = self.app.clone();
        tokio::spawn(async move {
            let _activity = activity;
            let Ok(auth) = ChatGptAuth::new() else { return };
            if let Ok(models) = ChatGptResponsesClient::list_models(&auth).await {
                app.update(move |s, _| {
                    if s.chatgpt.is_some() {
                        s.chatgpt_models = models
                            .into_iter()
                            .map(|m| (m.slug, m.display_name))
                            .collect();
                    }
                });
            }
        });
    }

    fn save(&mut self, next: Settings) -> std::result::Result<(), String> {
        let mut current = self.settings.write().unwrap();
        let rebind = !self.preview
            && (current.talk_hotkey != next.talk_hotkey
                || current.command_hotkey != next.command_hotkey
                || current.kill_hotkey != next.kill_hotkey
                || current.paste_hotkey != next.paste_hotkey);
        let login = !self.preview
            && std::env::var_os("HASTE_INSTANCE").is_none()
            && current.launch_at_startup != next.launch_at_startup;
        let rebound = if rebind {
            let mut slot = self.hotkeys.lock().unwrap();
            if let Some(listener) = slot.as_mut() {
                listener.rebind_configured(&next).map_err(error_text)?;
                true
            } else {
                #[cfg(not(target_os = "macos"))]
                return Err("Global shortcuts are unavailable".into());
                #[cfg(target_os = "macos")]
                {
                    haste_core::hotkey::validate_configured(&next).map_err(error_text)?;
                    false
                }
            }
        } else {
            false
        };
        let result = (|| {
            if login {
                startup::set_enabled(next.launch_at_startup)?;
            }
            next.save().map_err(|e| e.message)
        })();
        if let Err(e) = result {
            if login {
                let _ = startup::set_enabled(current.launch_at_startup);
            }
            if rebound {
                if let Some(h) = self.hotkeys.lock().unwrap().as_mut() {
                    let _ = h.rebind_configured(&current);
                }
            }
            return Err(e);
        }
        if rebound {
            self.app.update(|s, _| s.hotkey_error = None);
        }
        if current.microphone != next.microphone || current.avoid_bluetooth != next.avoid_bluetooth
        {
            self.voice.set_preferred_mic(next.microphone.clone());
        }
        if current.statistics != next.statistics {
            haste_core::timing::enable(next.statistics);
        }
        if !self.preview
            && (current.provider != next.provider
                || current.chatgpt_model != next.chatgpt_model
                || current.openrouter_model != next.openrouter_model)
        {
            *self.model.write().unwrap() = resolve_initial_model(&next);
        }
        if current.pill != next.pill || current.theme != next.theme {
            pill::configure(&self.pill, Some(&current.pill), &next.pill, next.theme);
        }
        if current.pill != next.pill {
            cursor::configure(&self.cursor, &next.pill);
        }
        if !self.preview
            && current.browser_access
            && (!next.browser_access || current.browser != next.browser)
        {
            let browser = current.browser.clone();
            self.app.update(|s, _| s.browser_status = None);
            tokio::spawn(async move {
                if let Err(e) = haste_core::integrations::browser::disconnect(&browser).await {
                    eprintln!("Haste: browser disconnect failed: {e}");
                }
            });
        }
        if !self.preview && current.speech_device != next.speech_device {
            self.app.update(|s, _| s.speech(SpeechAction::Check));
        }
        self.gate.sync_from_settings(&next);
        *current = next;
        #[cfg(windows)]
        if !self.preview {
            haste_core::daemon::prune();
        }
        Ok(())
    }

    async fn handle(&mut self, action: UiAction, activity: Option<mpsc::Sender<()>>) {
        let settings = &self.settings;
        let app = &self.app;
        let model = &self.model;
        let history = &self.history;
        match action {
            UiAction::SaveSettings(next) => {
                let refresh = {
                    let old = self.settings.read().unwrap();
                    old.statistics != next.statistics || old.retention_days != next.retention_days
                };
                if let Err(msg) = self.save(*next) {
                    let old = self.settings.read().unwrap().clone();
                    self.app.update(move |s, _| {
                        s.restore_shortcuts(&old);
                        s.settings = old;
                        s.notice = Some(msg);
                        s.sync_tray();
                    });
                } else {
                    #[cfg(target_os = "macos")]
                    if refresh {
                        haste_core::daemon::prune();
                    }
                    self.app.update_if(move |s, _| {
                        s.sync_tray();
                        if refresh {
                            s.refresh_history();
                        }
                        false
                    });
                }
            }
            UiAction::PauseVoice(paused) => {
                if !self.preview {
                    let _ = self.commands.send(SessionCommand::PauseVoice(paused));
                }
            }
            UiAction::TogglePin(pinned) => app.update(move |s, _| {
                s.settings.pill.pinned = pinned;
                s.save();
            }),
            UiAction::Position(x, y, display) => app.update(move |s, _| {
                s.settings.pill.custom_x = Some(x);
                s.settings.pill.custom_y = Some(y);
                s.settings.pill.custom_display = display;
                s.save();
            }),
            UiAction::RefreshHistory { traces } => {
                let fresh = history.list();
                let dictated = self.dictations.list();
                let traces = traces.then(haste_core::trace::list);
                #[cfg(any(windows, target_os = "macos"))]
                let links = haste_core::daemon::desktop_history().unwrap_or_default();
                app.update(move |s, _| {
                    #[cfg(any(windows, target_os = "macos"))]
                    {
                        s.workspace.links = links;
                    }
                    if s.tab == Tab::History && traces.is_some() {
                        s.traces = traces;
                    }
                    s.dictated = dictated;
                    if s.selected_history_id.is_none() {
                        s.selected_history_id = fresh.first().map(|e| e.id.clone());
                    }
                    s.history = fresh;
                });
            }
            UiAction::AddProjectRoot(path) => {
                settings::add_project_root(path, app.clone(), activity)
            }
            UiAction::RefreshSystem(id) => settings::refresh_system(
                id,
                settings.read().unwrap().clone(),
                app.clone(),
                activity,
            ),
            _ if self.preview
                && !matches!(
                    action,
                    UiAction::DeleteHistory(_)
                        | UiAction::ClearHistory
                        | UiAction::DeleteDictation(_)
                        | UiAction::ClearDictations
                ) =>
            {
                app.update(|s, _| {
                    s.download_progress = None;
                    s.speech_checking = false;
                    s.browser_busy = false;
                    s.notice = Some(
                        "Preview mode keeps downloads, accounts and external actions off.".into(),
                    );
                });
            }
            #[cfg(any(windows, target_os = "macos"))]
            UiAction::Machine(request) => request.run(app.clone(), activity),
            #[cfg(any(windows, target_os = "macos"))]
            UiAction::WatchActivity { epoch, closed } => {
                activity::watch(app.clone(), epoch, closed);
            }
            #[cfg(any(windows, target_os = "macos"))]
            UiAction::DismissActivity(keys) => activity::dismiss(app.clone(), keys),
            #[cfg(target_os = "macos")]
            UiAction::HomeSpeech { ticket, words } => {
                let app = app.clone();
                tokio::spawn(async move {
                    let words = words.await.ok();
                    app.update(move |s, tx| settings::home::review_speech(s, tx, ticket, words));
                });
            }
            #[cfg(any(windows, target_os = "macos"))]
            UiAction::Respond {
                id,
                revision,
                action,
                text,
            } => {
                let app = app.clone();
                tokio::spawn(async move {
                    let _activity = activity;
                    let result = haste_core::daemon::feed::respond(
                        haste_core::trace::Source::Activity,
                        id.clone(),
                        revision.clone(),
                        action,
                        text,
                    )
                    .await;
                    app.update(move |s, _| s.workspace.finish(id, revision, result));
                });
            }
            #[cfg(any(target_os = "macos", windows))]
            UiAction::Remote(control) => {
                if let Some(tx) = &self.remote {
                    if tx.send(control).is_err() {
                        app.update(|s, _| {
                            s.notice = Some("Device sharing stopped. Restart Haste.".into());
                        });
                    }
                }
            }
            UiAction::ResumePlayback { id, player } => settings::background(
                app.clone(),
                activity,
                #[cfg(target_os = "macos")]
                move || haste_core::actions::resume_playback(player),
                #[cfg(windows)]
                move || {
                    haste_core::machines::win::media(player, "play")
                        .map_err(haste_core::error::Error::new)
                },
                move |s, result| s.workspace.playback_result(id, result),
            ),
            #[cfg(target_os = "macos")]
            UiAction::MediaAccess { player, prompt } => {
                player.check_access(prompt, app.clone(), activity);
            }
            #[cfg(target_os = "macos")]
            UiAction::PasteboardAccess { prompt } => settings::background(
                app.clone(),
                activity,
                move || {
                    if prompt {
                        haste_core::clipboard::request_pasteboard_access()
                    } else {
                        haste_core::clipboard::pasteboard_allowed()
                    }
                },
                move |s, result| s.finish_pasteboard(prompt, result),
            ),
            #[cfg(target_os = "macos")]
            UiAction::BrowserAutomation { browser, prompt } => {
                let settings = settings.clone();
                let target = browser.clone();
                settings::background(
                    app.clone(),
                    activity,
                    move || {
                        let permitted = {
                            let cfg = settings.read().unwrap();
                            cfg.browser_access && cfg.browser == target && !cfg.is_excluded(&target)
                        };
                        if !permitted {
                            return Err(haste_core::error::Error::new(
                                "Enable access for a non-excluded browser first.",
                            ));
                        }
                        haste_core::integrations::browser::automation_access(&target, prompt)
                    },
                    move |s, result| s.finish_automation(&browser, result),
                );
            }
            UiAction::Browser(browser, action) => {
                let permitted = {
                    let cfg = settings.read().unwrap();
                    cfg.browser_access && cfg.browser == browser && !cfg.is_excluded(&browser)
                };
                if !permitted {
                    app.update(|s, _| {
                        s.browser_busy = false;
                        s.notice = Some("Enable access for a non-excluded browser first.".into())
                    });
                    return;
                }
                let app = app.clone();
                tokio::spawn(async move {
                    let _activity = activity;
                    let result = match action {
                        BrowserAction::Check => {
                            haste_core::integrations::browser::status(&browser).await
                        }
                        #[cfg(windows)]
                        BrowserAction::Connect => {
                            haste_core::integrations::browser::connect(&browser)
                                .await
                                .map(|_| haste_core::integrations::browser::Status::Debugging)
                        }
                        BrowserAction::Pair(id) => {
                            let target = browser.clone();
                            tokio::task::spawn_blocking(move || {
                                haste_core::integrations::extension::install(&id, &target)
                            })
                            .await
                            .unwrap_or_else(|_| Err(haste_core::error::Error::new("Pairing interrupted")))
                            .map(|()| haste_core::integrations::browser::Status::NeedsAttention(
                                "Paired. Reload Haste Tabs on the Extensions page, then choose Refresh.",
                            ))
                        }
                    };
                    app.update(move |s, _| {
                        s.browser_busy = false;
                        if s.settings.browser_access && s.settings.browser == browser {
                            s.finish_browser(result);
                        } else if s.settings.browser_access {
                            // Access changed browsers while the old check owned the busy flag.
                            match s.tab {
                                Tab::Browser => s.check_extension(),
                                #[cfg(not(target_os = "macos"))]
                                Tab::Connections => s.check_extension(),
                                _ => {}
                            }
                        }
                    });
                });
            }
            UiAction::Update(action) => action.run(app.clone()),
            UiAction::Speech(action) => self.speech(action, activity),
            UiAction::TestMicrophone(mode, request) => {
                self.test_microphone(mode, request, activity)
            }
            UiAction::StopMicrophoneTest => {
                let _ = self.commands.send(SessionCommand::StopMicrophoneTest);
            }
            UiAction::RefreshMicrophones => {
                let app = app.clone();
                tokio::spawn(async move {
                    let _activity = activity;
                    if let Ok(mics) =
                        tokio::task::spawn_blocking(haste_core::voice::list_microphones).await
                    {
                        app.update(move |s, _| {
                            s.microphones = mics;
                            s.sync_tray();
                        });
                    }
                });
            }
            UiAction::SignInChatGpt => {
                let auth = match ChatGptAuth::new() {
                    Ok(auth) => auth,
                    Err(e) => {
                        app.update(move |s, _| s.notice = Some(e.message));
                        return;
                    }
                };
                match auth.sign_in().await {
                    Ok(session) => {
                        let models = ChatGptResponsesClient::list_models(&auth)
                            .await
                            .unwrap_or_default();
                        let first_slug = models.first().map(|m| m.slug.clone());
                        let model_pairs: Vec<(String, String)> = models
                            .into_iter()
                            .map(|m| (m.slug, m.display_name))
                            .collect();
                        let mut next = settings.read().unwrap().clone();
                        next.provider = Some(ProviderKind::ChatGpt);
                        if next.chatgpt_model.is_none() {
                            next.chatgpt_model = first_slug;
                        }
                        let first_notice = !next.chatgpt_plan_notice_shown;
                        next.chatgpt_plan_notice_shown = true;
                        let _ = next.save();
                        *settings.write().unwrap() = next.clone();
                        *model.write().unwrap() = resolve_initial_model(&next);
                        app.update(move |s, _| {
                            s.chatgpt = Some(session);
                            s.chatgpt_models = model_pairs;
                            s.settings = next;
                            s.notice = Some(if first_notice {
                                "Signed in — Haste is now using your ChatGPT plan allowance.".into()
                            } else {
                                "Signed in with ChatGPT.".into()
                            });
                        });
                    }
                    Err(e) => {
                        let msg = e.message;
                        app.update(move |s, _| s.notice = Some(msg));
                    }
                }
            }
            UiAction::SignOutChatGpt => {
                let result = match ChatGptAuth::new() {
                    Ok(auth) => auth.sign_out().await,
                    Err(e) => Err(e),
                };
                if let Err(e) = result {
                    app.update(move |s, _| s.notice = Some(e.message));
                    return;
                }
                let next = settings.read().unwrap().clone();
                *model.write().unwrap() = resolve_initial_model(&next);
                app.update(|s, _| {
                    s.chatgpt = None;
                    s.chatgpt_models.clear();
                    s.notice = Some("Signed out of ChatGPT".into());
                });
            }
            UiAction::SignInOpenRouterPkce => match openrouter::sign_in_pkce().await {
                Ok(_) => {
                    let mut next = settings.read().unwrap().clone();
                    next.provider = Some(ProviderKind::OpenRouter);
                    let _ = next.save();
                    *settings.write().unwrap() = next.clone();
                    *model.write().unwrap() = resolve_initial_model(&next);
                    app.update(move |s, _| {
                        s.openrouter_configured = true;
                        s.settings = next;
                        s.notice = Some("OpenRouter key stored in OS keychain".into());
                    });
                }
                Err(e) => {
                    let msg = e.message;
                    app.update(move |s, _| s.notice = Some(msg));
                }
            },
            UiAction::SaveOpenRouterKey(key) => match openrouter::save_pasted_key(&key) {
                Ok(()) => {
                    let mut next = settings.read().unwrap().clone();
                    next.provider = Some(ProviderKind::OpenRouter);
                    let _ = next.save();
                    *settings.write().unwrap() = next.clone();
                    *model.write().unwrap() = resolve_initial_model(&next);
                    app.update(move |s, _| {
                        s.openrouter_configured = true;
                        s.settings = next;
                        s.notice = Some("Saved OpenRouter key in OS keychain".into());
                    });
                }
                Err(e) => {
                    let msg = e.message;
                    app.update(move |s, _| s.notice = Some(msg));
                }
            },
            UiAction::ClearOpenRouterKey => {
                if let Err(e) = keychain::clear_openrouter_key() {
                    app.update(move |s, _| s.notice = Some(e.message));
                    return;
                }
                let next = settings.read().unwrap().clone();
                *model.write().unwrap() = resolve_initial_model(&next);
                app.update(|s, _| {
                    s.openrouter_configured = false;
                    s.notice = Some("Removed OpenRouter key from keychain".into());
                });
            }
            UiAction::SendArtifactToCompi(md) => {
                match compi::send_to_latest_session(&md, &[], "queue").await {
                    Ok(title) => {
                        app.update(move |s, _| {
                            s.notice = Some(format!("Sent artifacts to Compi ({title})"));
                        });
                    }
                    Err(e) => {
                        let msg = e.message;
                        app.update(move |s, _| s.notice = Some(msg));
                    }
                }
            }
            UiAction::DeleteHistory(id) => {
                let result = history.delete(&id);
                #[cfg(any(windows, target_os = "macos"))]
                let result = result.and_then(|_| haste_core::daemon::forget(Some(id)));
                let fresh = history.list();
                app.update(move |s, _| {
                    if let Err(e) = result {
                        s.notice = Some(e.message);
                    }
                    s.history = fresh;
                    s.selected_history_id = s.history.first().map(|e| e.id.clone());
                });
            }
            UiAction::DeleteDictation(id) => {
                if haste_core::dictation::insert_pending(&id) {
                    haste_core::dictation::cancel_insert();
                }
                let result = self.dictations.delete(&id);
                let dictated = self.dictations.list();
                app.update(move |s, _| {
                    s.dictated = dictated;
                    if let Err(e) = result {
                        s.notice = Some(e.message);
                    }
                });
            }
            UiAction::ClearDictations => {
                haste_core::dictation::clear_last();
                let result = self.dictations.clear();
                app.update(move |s, _| match result {
                    Ok(()) => s.dictated.clear(),
                    Err(e) => s.notice = Some(e.message),
                });
            }
            UiAction::ClearHistory => {
                if let Err(e) = history.clear() {
                    app.update(move |s, _| s.notice = Some(e.message));
                    return;
                }
                #[cfg(any(windows, target_os = "macos"))]
                if let Err(e) = haste_core::daemon::forget(None) {
                    app.update(move |s, _| s.notice = Some(e.message));
                }
                app.update(|s, _| {
                    s.history.clear();
                    s.selected_history_id = None;
                });
            }
        }
    }
}

fn signed_in_session() -> Option<ChatGptSession> {
    ChatGptSession::load()
        .ok()
        .flatten()
        .filter(ChatGptSession::is_signed_in)
}

fn resolve_initial_model(settings: &Settings) -> Option<Arc<dyn ModelClient>> {
    let signed_in =
        settings.provider != Some(ProviderKind::OpenRouter) && signed_in_session().is_some();
    model_client(settings, signed_in, || {
        keychain::load_openrouter_key().ok().flatten()
    })
}

fn model_client(
    settings: &Settings,
    signed_in: bool,
    openrouter_key: impl FnOnce() -> Option<String>,
) -> Option<Arc<dyn ModelClient>> {
    if signed_in && settings.provider != Some(ProviderKind::OpenRouter) {
        if let Ok(auth) = ChatGptAuth::new() {
            let slug = settings
                .chatgpt_model
                .clone()
                .unwrap_or_else(|| "gpt-6.1-sol".to_string());
            if let Ok(client) = ChatGptResponsesClient::new(auth, slug) {
                return Some(Arc::new(client));
            }
        }
    }
    if let Ok(client) = OpenRouterClient::new(
        openrouter_key()?,
        settings.openrouter_model.clone(),
        settings.limits.max_output_tokens,
    ) {
        return Some(Arc::new(client));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_chatgpt_works_before_provider_setup_but_respects_openrouter() {
        let mut settings = Settings::default();
        assert!(model_client(&settings, true, || None).is_some());

        settings.provider = Some(ProviderKind::OpenRouter);
        assert!(model_client(&settings, true, || None).is_none());
    }
}
