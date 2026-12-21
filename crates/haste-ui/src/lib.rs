//! Haste Rune desktop UI:
//! - Bottom-center moving-holographic `wgpu` pill overlay (draggable & pinnable)
//! - Click-through gliding agent cursor overlay with iridescent ribbon trail
//! - Native tray and Hex-style Settings window with inline first-run setup
//! - Headless GPU PNG renderer (`headless::render_all_snapshots`)

pub mod cursor;
mod dev_display;
pub mod headless;
pub mod holo_painter;
pub mod icons;
#[cfg(target_os = "macos")]
mod macos_tray;
pub mod palette;
pub mod pill;
mod preview;
pub mod settings;
mod startup;
pub mod tray;
mod voice_setup;

use crate::cursor::CursorOverlayState;
use crate::pill::{PillCallbacks, PillOverlayState};
use crate::settings::{
    BrowserAction, SettingsState, SpeechAction, Tab, UiAction, UiActions, WINDOW_MIN_SIZE,
    WINDOW_SIZE,
};
use crate::tray::{TrayCallbacks, TrayController};
use haste_core::integrations::cdp::CdpHandle;
use haste_core::integrations::cua::CuaClient;
use haste_core::safety::DefaultGate;
use haste_core::agent::model::{ModelClient, OpenRouterClient};
use haste_core::agent::tools::ToolRegistry;
use haste_core::auth::chatgpt::{ChatGptAuth, ChatGptSession};
use haste_core::auth::keychain;
use haste_core::auth::openrouter;
use haste_core::auth::responses::ChatGptResponsesClient;
use haste_core::integrations::compi;
use haste_core::error::Result;
use haste_core::hotkey::{HotkeyEvent, Hotkeys};
use haste_core::overlay::{Overlay, PillState, SettingsPage, TaskView};
use haste_core::session::{self, SessionCommand, SessionControls, SessionDeps};
use haste_core::storage::{DevArtifacts, HistoryStore, ProviderKind, Settings};
use haste_core::voice::LocalVoiceEngine;
use rune::{App, AppHandle, AppSpec, OverlayHandle};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::mpsc;

/// Bridge from `haste_core::overlay::Overlay` into the live Rune desktop.
pub struct RuneOverlay {
    app: AppHandle<SettingsState>,
    pill: OverlayHandle<PillOverlayState>,
    cursor: OverlayHandle<CursorOverlayState>,
    tray: Arc<TrayController>,
}

impl Overlay for RuneOverlay {
    fn set(&self, state: PillState) {
        let status = match &state {
            PillState::Idle
            | PillState::Reply { .. }
            | PillState::Answer { .. }
            | PillState::Discover => "Idle".to_string(),
            PillState::Listening { .. } => "Listening…".to_string(),
            PillState::Thinking => "Thinking…".to_string(),
            PillState::ToolRunning { activity, .. } => activity.clone(),
            PillState::NeedsApproval { .. } => "Approval needed".to_string(),
            PillState::Done { .. } => "Done".to_string(),
            PillState::Cancelled => "Cancelled".to_string(),
            PillState::Stuck { .. } => "Stuck".to_string(),
            PillState::Limit { .. } => "Limit reached".to_string(),
            PillState::Error { .. } => "Error".to_string(),
        };
        self.tray.set_status(&status);

        self.pill.update(move |st, _| {
            if st.callbacks.preview {
                st.set_tasks(preview::approval_tasks(&state));
            }
            st.set_pill_state(state);
            st.sync_visibility();
        });
    }

    fn tasks(&self, tasks: Vec<TaskView>) {
        self.pill.update(move |st, _| {
            st.set_tasks(tasks);
            st.sync_visibility();
        });
    }

    fn open_settings(&self, page: SettingsPage) -> Result<()> {
        settings::show_page(&self.app, page)
    }

    fn set_level(&self, level: haste_core::voice::VoiceLevel) {
        self.pill.update_if(move |st, tx| {
            if st.voice_level == level {
                return false;
            }
            st.voice_level = level;
            tx.live_only();
            true
        });
    }

    fn cursor_to(&self, x: i64, y: i64) {
        cursor::move_to(&self.cursor, x as f32, y as f32);
    }

    fn cursor_click(&self, x: i64, y: i64) {
        cursor::click_at(&self.cursor, x as f32, y as f32);
    }
}

/// Launch the full Rune desktop companion (tray + holo pill + agent cursor +
/// Settings window + background hotkey/voice/agent session).
pub fn run_desktop_app(open_settings: bool) -> Result<()> {
    #[cfg(target_os = "macos")]
    settings::wait_for_previous_app();
    let preview = std::env::var_os("HASTE_PREVIEW").is_some();
    let live_runner = (!preview && std::env::var_os("HASTE_DEV_RUNNER").is_some())
        .then(|| mpsc::channel::<()>(1));
    let dev_activity = live_runner.as_ref().map(|(tx, _)| tx.downgrade());
    let mut initial_settings = Settings::load();
    if preview {
        initial_settings.first_run_complete = true;
    }
    let show_window_now = open_settings || !initial_settings.first_run_complete;
    #[cfg(target_os = "macos")]
    if !preview
        && (!initial_settings.first_run_complete
            || !haste_core::platform::macos::accessibility_trusted())
    {
        haste_core::platform::macos::request_permissions();
    }
    let initial_pinned = initial_settings.pill.pinned;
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

    let mut spec = AppSpec::<SettingsState>::without_init("Haste", WINDOW_SIZE, settings::view);
    spec.min_size = Some(WINDOW_MIN_SIZE);
    spec.fonts = pill::FONTS;
    spec.families = rune_theme_opencode::FAMILIES;

    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    // Bare macOS dev runs have no bundle Info.plist, so give the Dock and
    // app switcher the same Haste icon the packaged bundle carries.
    #[cfg(target_os = "macos")]
    let _ = rune::set_app_icon(include_bytes!("../../../assets/app-icon/icon.icns").as_slice());
    let config = initial_settings.clone();
    let mut app = App::new_with(spec, move || {
        SettingsState::new(initial_settings, Vec::new(), actions)
    })
    .color_scheme(rune::ColorScheme::Dark)
    .on_close(|s, _| {
        s.cancel_recording();
        s.stop_preview();
    })
    .keep_running()
    .release_gpu_when_closed();
    if !show_window_now {
        app = app.windowless();
    }

    let app_handle: AppHandle<SettingsState> = app.handle();

    let commands = session_cmd_tx.clone();
    let pill_callbacks = PillCallbacks {
        preview,
        on_command: Arc::new(move |command| {
            let _ = session_cmd_tx.send(command);
        }),
        on_open_settings: Arc::new({
            let h = app_handle.clone();
            move || h.open()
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
    pill::configure(&pill_handle, None, &config.pill);
    cursor::configure(&cursor_handle, &config.pill);

    let tray = Arc::new(TrayController::install(
        initial_pinned,
        TrayCallbacks {
            on_open_settings: Arc::new({
                let h = app_handle.clone();
                move || {
                    h.update(|s, _| s.navigate(Tab::General));
                    h.open();
                }
            }),
            on_open_history: Arc::new({
                let h = app_handle.clone();
                move || {
                    h.update(|s, _| s.navigate(Tab::History));
                    h.open();
                }
            }),
            on_toggle_pin: Arc::new(move |pinned| dispatch(UiAction::TogglePin(pinned))),
            on_quit: Arc::new({
                let h = app_handle.clone();
                move || h.quit()
            }),
        },
    ));

    let overlay: Arc<dyn Overlay> = Arc::new(RuneOverlay {
        app: app_handle.clone(),
        pill: pill_handle.clone(),
        cursor: cursor_handle.clone(),
        tray: tray.clone(),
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
        tray,
        history: history_store,
        voice: Arc::new(voice),
        hotkeys: Arc::new(Mutex::new(None)),
        commands,
        preview,
    };

    std::thread::Builder::new()
        .name("haste-runtime".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(async move {
                if !preview {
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
                    let hotkey_slot = runtime.hotkeys.clone();
                    match Hotkeys::listen() {
                        Ok((listener, rx)) => {
                            let status = {
                                let cfg = runtime.settings.read().unwrap();
                                attach_hotkeys(
                                    listener,
                                    rx,
                                    hotkey_tx.clone(),
                                    &hotkey_slot,
                                    &cfg,
                                )
                            };
                            if let Err(message) = status {
                                runtime
                                    .app
                                    .update(move |s, _| s.hotkey_error = Some(message));
                            }
                        }
                        Err(e) => {
                            let message = error_text(e);
                            runtime
                                .app
                                .update(move |s, _| s.hotkey_error = Some(message));
                            #[cfg(target_os = "macos")]
                            {
                                let slot = hotkey_slot.clone();
                                let settings_arc = runtime.settings.clone();
                                let app_handle = runtime.app.clone();
                                let tx = hotkey_tx.clone();
                                tokio::spawn(async move {
                                    // Keep the session's hotkey channel open until a
                                    // listener can be attached once Accessibility is granted.
                                    let _keep_open = tx.clone();
                                    loop {
                                        tokio::time::sleep(std::time::Duration::from_millis(500))
                                            .await;
                                        if slot.lock().unwrap().is_some() {
                                            break;
                                        }
                                        if !haste_core::platform::macos::accessibility_trusted() {
                                            continue;
                                        }
                                        match Hotkeys::listen() {
                                            Ok((listener, rx)) => {
                                                let status = {
                                                    let cfg = settings_arc.read().unwrap();
                                                    attach_hotkeys(
                                                        listener,
                                                        rx,
                                                        tx.clone(),
                                                        &slot,
                                                        &cfg,
                                                    )
                                                };
                                                match status {
                                                    Ok(()) => {
                                                        app_handle.update(|s, _| {
                                                            s.hotkey_error = None;
                                                            s.permission_rev =
                                                                s.permission_rev.wrapping_add(1);
                                                        });
                                                    }
                                                    Err(message) => {
                                                        let app = app_handle.clone();
                                                        app.update(move |s, _| {
                                                            s.hotkey_error = Some(message)
                                                        });
                                                    }
                                                }
                                                break;
                                            }
                                            Err(_) => break,
                                        }
                                    }
                                });
                            }
                        }
                    }
                    #[cfg(target_os = "macos")]
                    {
                        let app_handle = runtime.app.clone();
                        tokio::spawn(async move {
                            let snapshot = || {
                                (
                                    haste_core::platform::macos::accessibility_trusted(),
                                    haste_core::platform::macos::screen_recording_trusted(),
                                )
                            };
                            let mut last = snapshot();
                            loop {
                                tokio::time::sleep(std::time::Duration::from_millis(700)).await;
                                let now = snapshot();
                                if now != last {
                                    last = now;
                                    app_handle.update(|s, _| {
                                        s.permission_rev = s.permission_rev.wrapping_add(1);
                                    });
                                }
                            }
                        });
                    }
                } else {
                    tokio::spawn(async move {
                        while let Some(command) = session_cmd_rx.recv().await {
                            overlay.set(match command {
                                SessionCommand::Example(phrase) => PillState::Reply {
                                    text: format!("Preview: {phrase}"),
                                },
                                SessionCommand::Approve(true) | SessionCommand::Decide(_, true) => PillState::Done {
                                    summary: "Approved in preview".into(),
                                    artifacts: DevArtifacts::default(),
                                },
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
    tray: Arc<TrayController>,
    history: Arc<HistoryStore>,
    voice: Arc<LocalVoiceEngine>,
    hotkeys: Arc<Mutex<Option<Hotkeys>>>,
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
    mut listener: Hotkeys,
    mut rx: mpsc::UnboundedReceiver<HotkeyEvent>,
    events: mpsc::UnboundedSender<HotkeyEvent>,
    slot: &Arc<Mutex<Option<Hotkeys>>>,
    settings: &Settings,
) -> std::result::Result<(), String> {
    let result = listener
        .rebind_configured(settings)
        .map_err(error_text);
    *slot.lock().unwrap() = Some(listener);
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if events.send(event).is_err() {
                break;
            }
        }
    });
    result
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
            && (current.activation_behavior != next.activation_behavior
                || current.talk_hotkey != next.talk_hotkey
                || current.kill_hotkey != next.kill_hotkey
                || current.dictation_hotkey != next.dictation_hotkey
                || current.agent_hotkey != next.agent_hotkey
                || current.paste_hotkey != next.paste_hotkey);
        let login = !self.preview
            && std::env::var_os("HASTE_INSTANCE").is_none()
            && current.launch_at_startup != next.launch_at_startup;
        if rebind {
            let mut slot = self.hotkeys.lock().unwrap();
            slot.as_mut()
                .ok_or("Global shortcuts are unavailable")?
                .rebind_configured(&next)
                .map_err(error_text)?;
        }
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
            if rebind {
                if let Some(h) = self.hotkeys.lock().unwrap().as_mut() {
                    let _ = h.rebind_configured(&current);
                }
            }
            return Err(e);
        }
        if rebind {
            self.app.update(|s, _| s.hotkey_error = None);
        }
        if current.microphone != next.microphone || current.avoid_bluetooth != next.avoid_bluetooth
        {
            let _ = self.commands.send(SessionCommand::StopMicrophoneTest);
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
        if current.pill != next.pill {
            self.tray.set_pinned(next.pill.pinned);
            pill::configure(&self.pill, Some(&current.pill), &next.pill);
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
        Ok(())
    }

    async fn handle(&mut self, action: UiAction, activity: Option<mpsc::Sender<()>>) {
        let settings = &self.settings;
        let app = &self.app;
        let model = &self.model;
        let history = &self.history;
        match action {
            UiAction::SaveSettings(next) => {
                if let Err(msg) = self.save(next) {
                    let old = self.settings.read().unwrap().clone();
                    self.app.update(move |s, _| {
                        s.restore_shortcuts(&old);
                        s.settings = old;
                        s.notice = Some(msg);
                    });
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
            UiAction::RefreshHistory => {
                let fresh = history.list();
                app.update(move |s, _| {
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
                && !matches!(action, UiAction::DeleteHistory(_) | UiAction::ClearHistory) =>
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
                        BrowserAction::Check => haste_core::integrations::browser::status(&browser).await,
                        BrowserAction::Connect => {
                            haste_core::integrations::browser::connect(&browser).await
                        }
                        BrowserAction::Pair(id) => {
                            let target = browser.clone();
                            tokio::task::spawn_blocking(move || {
                                haste_core::integrations::extension::install(&id, &target)
                            })
                            .await
                            .unwrap_or_else(|_| Err(haste_core::error::Error::new("Pairing interrupted")))
                            .map(|()| "Paired. Reload Haste Tabs in this profile, then refresh the connection.".into())
                        }
                    };
                    app.update(move |s, _| {
                        s.browser_busy = false;
                        if s.settings.browser_access && s.settings.browser == browser {
                            s.browser_status =
                                Some((browser, result.unwrap_or_else(|e| e.message)));
                        }
                    });
                });
            }
            UiAction::Update(action) => action.run(app.clone()),
            UiAction::Speech(action) => self.speech(action, activity),
            UiAction::TestMicrophone(true) => self.test_microphone(activity),
            UiAction::TestMicrophone(false) => {
                let _ = self.commands.send(SessionCommand::StopMicrophoneTest);
            }
            UiAction::RefreshMicrophones => {
                let app = app.clone();
                tokio::spawn(async move {
                    let _activity = activity;
                    if let Ok(mics) =
                        tokio::task::spawn_blocking(haste_core::voice::list_microphones).await
                    {
                        app.update(move |s, _| s.microphones = mics);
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
                let _ = history.delete(&id);
                let fresh = history.list();
                app.update(move |s, _| {
                    s.history = fresh;
                    s.selected_history_id = s.history.first().map(|e| e.id.clone());
                });
            }
            UiAction::ClearHistory => {
                haste_core::dictation::clear_last();
                if let Err(e) = history.clear() {
                    app.update(move |s, _| s.notice = Some(e.message));
                    return;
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
