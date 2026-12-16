//! Haste Rune desktop UI:
//! - Bottom-center moving-holographic `wgpu` pill overlay (draggable & pinnable)
//! - Click-through gliding agent cursor overlay with iridescent ribbon trail
//! - System tray (`hare-active` cyan / monochrome pearl hare)
//! - Dedicated 4-tab Hex-style Settings window (`General`, `Model`, `Safety`, `History`)
//!   plus inline First-Run onboarding
//! - Headless GPU PNG renderer (`headless::render_all_snapshots`)

pub mod cursor;
pub mod headless;
pub mod holo_painter;
pub mod icons;
pub mod palette;
pub mod pill;
pub mod settings;
pub mod tray;

use crate::cursor::CursorOverlayState;
use crate::pill::{PillCallbacks, PillOverlayState};
use crate::settings::{SettingsState, Tab, UiAction, UiActions, WINDOW_MIN_SIZE, WINDOW_SIZE};
use crate::tray::{TrayCallbacks, TrayController};
use haste_core::agent::cdp::CdpHandle;
use haste_core::agent::cua::CuaClient;
use haste_core::agent::gate::DefaultGate;
use haste_core::agent::model::{ModelClient, OpenRouterClient};
use haste_core::agent::tools::ToolRegistry;
use haste_core::auth::chatgpt::{ChatGptAuth, ChatGptSession};
use haste_core::auth::keychain;
use haste_core::auth::openrouter;
use haste_core::auth::responses::ChatGptResponsesClient;
use haste_core::compi;
use haste_core::error::Result;
use haste_core::hotkey::{parse_chord, Hotkeys};
use haste_core::overlay::{Overlay, PillState};
use haste_core::session::{self, SessionCommand, SessionDeps};
use haste_core::storage::{DevArtifacts, HistoryStore, ProviderKind, Settings};
use haste_core::voice::{ensure_model_downloaded, model_status, LocalVoiceEngine};
use rune::{App, AppHandle, AppSpec, OverlayHandle};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::mpsc;

/// Bridge from `haste_core::overlay::Overlay` into the live Rune pill,
/// gliding agent cursor, and tray icon.
pub struct RuneOverlay {
    pill: OverlayHandle<PillOverlayState>,
    cursor: OverlayHandle<CursorOverlayState>,
    tray: Arc<TrayController>,
}

impl Overlay for RuneOverlay {
    fn set(&self, state: PillState) {
        let active = matches!(
            state,
            PillState::Listening { .. } | PillState::Thinking | PillState::ToolRunning { .. }
        );
        let status = match &state {
            PillState::Idle => "Idle".to_string(),
            PillState::Listening { .. } => "Listening…".to_string(),
            PillState::Thinking => "Thinking…".to_string(),
            PillState::ToolRunning { tool } => format!("Working ({tool})"),
            PillState::NeedsApproval { .. } => "Approval needed".to_string(),
            PillState::Done { .. } => "Done".to_string(),
            PillState::Cancelled => "Cancelled".to_string(),
            PillState::Stuck { .. } => "Stuck".to_string(),
            PillState::Limit { .. } => "Limit reached".to_string(),
            PillState::Error { .. } => "Error".to_string(),
        };
        self.tray.set_active(active, &status);

        let show = !matches!(state, PillState::Idle);
        let pill = self.pill.clone();
        self.pill.update(move |st, _| {
            st.set_pill_state(state);
            if show || st.pinned {
                pill.show();
            } else {
                pill.hide();
            }
        });
    }

    fn set_level(&self, level: f32) {
        self.pill.update(move |st, _| {
            st.voice_level = level.clamp(0.0, 1.0);
        });
    }

    fn cursor_to(&self, x: i64, y: i64) {
        let cursor = self.cursor.clone();
        self.cursor.update(move |st, _| {
            st.glide_to(x as f32, y as f32);
            cursor.show();
        });
    }
}

/// Launch the full Rune desktop companion (tray + holo pill + agent cursor +
/// Settings window + background hotkey/voice/agent session).
pub fn run_desktop_app(open_settings: bool) -> Result<()> {
    let initial_settings = Settings::load();
    let show_window_now = open_settings || !initial_settings.first_run_complete;
    let initial_pinned = initial_settings.pill.pinned;
    let history_store = Arc::new(HistoryStore::default_store());
    let initial_history = history_store.list();

    let (ui_action_tx, mut ui_action_rx) = mpsc::unbounded_channel::<UiAction>();
    let (session_cmd_tx, session_cmd_rx) = mpsc::unbounded_channel::<SessionCommand>();

    let actions = UiActions {
        dispatch: Arc::new({
            let tx = ui_action_tx.clone();
            move |act| {
                let _ = tx.send(act);
            }
        }),
    };

    let settings_for_init = initial_settings.clone();
    let actions_for_init = actions.clone();
    let history_for_init = initial_history.clone();

    let mut spec = AppSpec::<SettingsState>::without_init("Haste", WINDOW_SIZE, settings::view);
    spec.min_size = Some(WINDOW_MIN_SIZE);
    spec.fonts = rune_theme_opencode::FONTS;
    spec.families = rune_theme_opencode::FAMILIES;

    let mut app = App::new_with(spec, move || {
        SettingsState::new(
            settings_for_init.clone(),
            history_for_init.clone(),
            actions_for_init.clone(),
        )
    })
    .keep_running()
    .release_gpu_when_closed();
    if !show_window_now {
        app = app.windowless();
    }

    let app_handle: AppHandle<SettingsState> = app.handle();

    let pill_callbacks = PillCallbacks {
        on_cancel: Arc::new({
            let tx = session_cmd_tx.clone();
            move || {
                let _ = tx.send(SessionCommand::Cancel);
            }
        }),
        on_approve: Arc::new({
            let tx = session_cmd_tx.clone();
            move |yes| {
                let _ = tx.send(SessionCommand::Approve(yes));
            }
        }),
        on_open_settings: Arc::new({
            let h = app_handle.clone();
            move || h.open()
        }),
        on_pin_changed: Arc::new({
            let tx = ui_action_tx.clone();
            move |pinned| {
                let _ = tx.send(UiAction::TogglePin(pinned));
            }
        }),
    };

    let pill_handle = pill::install(&mut app, initial_pinned, pill_callbacks);
    let cursor_handle = cursor::install(&mut app);

    let tray = Arc::new(TrayController::install(
        initial_pinned,
        TrayCallbacks {
            on_open_settings: Arc::new({
                let h = app_handle.clone();
                move || {
                    h.update(|s, _| s.tab = Tab::General);
                    h.open();
                }
            }),
            on_open_history: Arc::new({
                let h = app_handle.clone();
                move || {
                    h.update(|s, _| s.tab = Tab::History);
                    h.open();
                }
            }),
            on_toggle_pin: Arc::new({
                let p = pill_handle.clone();
                let tx = ui_action_tx.clone();
                let cur = Arc::new(Mutex::new(initial_pinned));
                move || {
                    let mut g = cur.lock().unwrap();
                    *g = !*g;
                    let next = *g;
                    let p2 = p.clone();
                    p.update(move |st, _| {
                        st.pinned = next;
                        if next {
                            p2.show();
                        } else if matches!(st.state, PillState::Idle) {
                            p2.hide();
                        }
                    });
                    let _ = tx.send(UiAction::TogglePin(next));
                    next
                }
            }),
            on_demo_cycle: Arc::new({
                let tx = ui_action_tx.clone();
                move || {
                    let _ = tx.send(UiAction::PreviewPillDemo);
                }
            }),
            on_quit: Arc::new({
                let h = app_handle.clone();
                move || h.quit()
            }),
        },
    ));

    let overlay: Arc<dyn Overlay> = Arc::new(RuneOverlay {
        pill: pill_handle.clone(),
        cursor: cursor_handle.clone(),
        tray: tray.clone(),
    });

    // Background tokio runtime: hotkeys + embedded voice + agent session + async UI actions.
    let bg_settings = Arc::new(RwLock::new(initial_settings.clone()));
    let bg_gate = Arc::new(DefaultGate::from_settings(&initial_settings));
    let bg_artifacts = Arc::new(Mutex::new(DevArtifacts::default()));
    let bg_model: Arc<RwLock<Option<Arc<dyn ModelClient>>>> =
        Arc::new(RwLock::new(resolve_initial_model(&initial_settings)));

    let app_for_bg = app_handle.clone();
    let pill_for_bg = pill_handle.clone();
    let cursor_for_bg = cursor_handle.clone();
    let tray_for_bg = tray.clone();
    let history_for_bg = history_store.clone();
    let overlay_for_bg = overlay.clone();

    std::thread::Builder::new()
        .name("haste-runtime".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(async move {
                // Assemble direct control (CDP + Compi) + Cua fallback tools.
                let mut registry = match CuaClient::connect().await {
                    Ok(cua) => {
                        let count = cua.tools().len();
                        app_for_bg.update(move |s, _| {
                            s.cua_status = format!("Connected · {count} background tools");
                        });
                        ToolRegistry::from_cua(cua)
                    }
                    Err(e) => {
                        let msg = e.message;
                        app_for_bg.update(move |s, _| {
                            s.cua_status = format!("Unavailable ({msg})");
                        });
                        ToolRegistry::empty()
                    }
                };
                let cdp_port = bg_settings.read().unwrap().cdp_port;
                let cdp = CdpHandle::new(cdp_port, bg_artifacts.clone());
                for tool in cdp.tools() {
                    registry.add_local(tool);
                }
                for tool in compi::compi_tools() {
                    registry.add_local(tool);
                }
                let tools = Arc::new(registry);

                // Probe Compi daemon status for Settings → General.
                {
                    let app_h = app_for_bg.clone();
                    tokio::spawn(async move {
                        let status = match compi::CompiClient::connect().await {
                            Ok(mut c) => match c.list_threads().await {
                                Ok(t) => format!("Connected · {} thread(s)", t.len()),
                                Err(_) => "Connected (protocol v50)".to_string(),
                            },
                            Err(_) => "Not running (launch Compi to send artifacts)".to_string(),
                        };
                        app_h.update(move |s, _| s.compi_status = status);
                    });
                }

                // Voice engine (embedded Parakeet via cpal + transcribe-cpp).
                let preferred_mic = bg_settings.read().unwrap().microphone.clone();
                let voice = Arc::new(LocalVoiceEngine::new(preferred_mic));

                // Spawn async UI action handler.
                let settings_act = bg_settings.clone();
                let gate_act = bg_gate.clone();
                let model_act = bg_model.clone();
                let app_act = app_for_bg.clone();
                let pill_act = pill_for_bg.clone();
                let cursor_act = cursor_for_bg.clone();
                let tray_act = tray_for_bg.clone();
                let hist_act = history_for_bg.clone();
                let overlay_act = overlay_for_bg.clone();
                tokio::spawn(async move {
                    while let Some(action) = ui_action_rx.recv().await {
                        handle_ui_action(
                            action,
                            &settings_act,
                            &gate_act,
                            &model_act,
                            &app_act,
                            &pill_act,
                            &cursor_act,
                            &tray_act,
                            &hist_act,
                            &overlay_act,
                        )
                        .await;
                    }
                });

                // Register global talk + kill hotkeys and run session loop.
                let (talk_str, kill_str) = {
                    let s = bg_settings.read().unwrap();
                    (s.talk_hotkey.clone(), s.kill_hotkey.clone())
                };
                match (parse_chord(&talk_str), parse_chord(&kill_str)) {
                    (Ok(talk), Ok(kill)) => match Hotkeys::spawn(&talk, &kill) {
                        Ok((_hotkeys_guard, rx)) => {
                            let deps = SessionDeps {
                                voice,
                                overlay: overlay_for_bg,
                                model: bg_model,
                                tools,
                                gate: bg_gate,
                                settings: bg_settings,
                                artifacts: bg_artifacts,
                                history: history_for_bg,
                            };
                            let _ = session::run(deps, rx, Some(session_cmd_rx)).await;
                        }
                        Err(e) => {
                            let msg = e.message;
                            app_for_bg.update(move |s, _| {
                                s.notice = Some(format!("Hotkey error: {msg}"));
                            });
                        }
                    },
                    _ => {
                        app_for_bg.update(|s, _| {
                            s.notice = Some("Invalid hotkey chord in settings".into());
                        });
                    }
                }
            });
        })
        .expect("spawn runtime thread");

    app.run();
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handle_ui_action(
    action: UiAction,
    settings: &Arc<RwLock<Settings>>,
    gate: &Arc<DefaultGate>,
    model: &Arc<RwLock<Option<Arc<dyn ModelClient>>>>,
    app: &AppHandle<SettingsState>,
    pill: &OverlayHandle<PillOverlayState>,
    cursor: &OverlayHandle<CursorOverlayState>,
    tray: &Arc<TrayController>,
    history: &Arc<HistoryStore>,
    overlay: &Arc<dyn Overlay>,
) {
    match action {
        UiAction::SaveSettings(next) => {
            let _ = next.save();
            gate.sync_from_settings(&next);
            *settings.write().unwrap() = next.clone();
            *model.write().unwrap() = resolve_initial_model(&next);
        }
        UiAction::TogglePin(pinned) => {
            {
                let mut s = settings.write().unwrap();
                s.pill.pinned = pinned;
                let _ = s.save();
            }
            tray.set_pinned(pinned);
            let p2 = pill.clone();
            pill.update(move |st, _| {
                st.pinned = pinned;
                if pinned {
                    p2.show();
                } else if matches!(st.state, PillState::Idle) {
                    p2.hide();
                }
            });
            app.update(move |s, _| s.settings.pill.pinned = pinned);
        }
        UiAction::ResetPillPosition => {
            {
                let mut s = settings.write().unwrap();
                s.pill.custom_x = None;
                s.pill.custom_y = None;
                let _ = s.save();
            }
            pill.update(|st, _| st.drag_offset = (0.0, 0.0));
        }
        UiAction::DownloadSpeechModel => {
            let app_p = app.clone();
            let res = ensure_model_downloaded(move |dl, total| {
                let frac = total.map(|t| (dl as f32 / t.max(1) as f32).clamp(0.0, 1.0));
                app_p.update(move |s, _| s.download_progress = frac);
            })
            .await;
            let status = model_status();
            app.update(move |s, _| {
                s.download_progress = None;
                s.speech_model = status;
                s.notice = Some(match res {
                    Ok(_) => "Parakeet Unified English downloaded and ready offline".into(),
                    Err(e) => format!("Download failed: {}", e.message),
                });
            });
        }
        UiAction::SignInChatGpt => {
            let Ok(auth) = ChatGptAuth::new() else {
                return;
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
            if let Ok(auth) = ChatGptAuth::new() {
                let _ = auth.sign_out().await;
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
            let _ = keychain::clear_openrouter_key();
            let next = settings.read().unwrap().clone();
            *model.write().unwrap() = resolve_initial_model(&next);
            app.update(|s, _| {
                s.openrouter_configured = false;
                s.notice = Some("Removed OpenRouter key from keychain".into());
            });
        }
        UiAction::SelectChatGptModel(slug) => {
            let mut next = settings.read().unwrap().clone();
            next.provider = Some(ProviderKind::ChatGpt);
            next.chatgpt_model = Some(slug);
            let _ = next.save();
            *settings.write().unwrap() = next.clone();
            *model.write().unwrap() = resolve_initial_model(&next);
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
            let _ = history.clear();
            app.update(|s, _| {
                s.history.clear();
                s.selected_history_id = None;
            });
        }
        UiAction::CompleteFirstRun => {
            let mut next = settings.read().unwrap().clone();
            next.first_run_complete = true;
            let _ = next.save();
            *settings.write().unwrap() = next;
        }
        UiAction::PreviewPillDemo => {
            let ov = overlay.clone();
            let cur = cursor.clone();
            tokio::spawn(async move {
                ov.set(PillState::Listening {
                    locked: false,
                    partial: "Reproduce the checkout bug in Chrome…".into(),
                });
                for step in 0..16 {
                    let lvl = 0.25 + 0.65 * ((step as f32 * 0.6).sin().abs());
                    ov.set_level(lvl);
                    tokio::time::sleep(std::time::Duration::from_millis(85)).await;
                }
                ov.set_level(0.0);
                ov.set(PillState::ToolRunning {
                    tool: "cdp_logs".into(),
                });
                let cur_copy = cur.clone();
                cur.update(move |st, _| {
                    st.glide_to(520.0, 260.0);
                    cur_copy.show();
                });
                tokio::time::sleep(std::time::Duration::from_millis(900)).await;
                ov.set(PillState::NeedsApproval {
                    action: "Submit OAuth App form in Chrome".into(),
                });
                tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
                ov.set(PillState::Done {
                    summary: "Copied 2 console errors + screenshot".into(),
                    artifacts: DevArtifacts {
                        console_errors: vec!["TypeError: undefined".into()],
                        ..Default::default()
                    },
                });
            });
        }
    }
}

fn resolve_initial_model(settings: &Settings) -> Option<Arc<dyn ModelClient>> {
    // Prefer ChatGPT plan when configured & signed in.
    if settings.provider != Some(ProviderKind::OpenRouter) {
        if let Ok(Some(sess)) = ChatGptSession::load() {
            if sess.is_signed_in() {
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
        }
    }
    if let Ok(Some(key)) = keychain::load_openrouter_key() {
        if let Ok(client) = OpenRouterClient::new(
            key,
            settings.openrouter_model.clone(),
            settings.limits.max_output_tokens,
        ) {
            return Some(Arc::new(client));
        }
    }
    None
}

