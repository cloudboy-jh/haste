//! Dedicated 4-tab Settings window modeled on Hex (`General`, `Model`,
//! `Safety`, `History`) plus the inline First-Run onboarding view.
//!
//! Styled directly off `assets/app-icon/icon-256.png`: deep obsidian surfaces,
//! pearl-chrome type, hairline borders, and `#22D3EE` cyan interactive controls.

use crate::icons::{app_icon_pixels, hare_active_pixels, hare_pearl_pixels};
use crate::palette::*;
use haste_core::auth::chatgpt::{ChatGptSession, MANAGE_USAGE_URL};
use haste_core::auth::open_browser;
use haste_core::clipboard;
use haste_core::storage::{ApprovalPolicy, HistoryEntry, ProviderKind, Settings};
use haste_core::voice::{list_microphones, model_status, ModelStatus};
use rune::tok::{radius, space, type_};
use rune::{
    col, el, hairline, row, spacer, text, text_input, Cx, El, Pixels, TextEdit, Tx,
};
use std::sync::Arc;

pub const WINDOW_SIZE: (f32, f32) = (960.0, 700.0);
pub const WINDOW_MIN_SIZE: (f32, f32) = (820.0, 540.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    General,
    Model,
    Safety,
    History,
}

/// Async actions triggered from Settings buttons and executed by the tokio runtime.
#[derive(Debug, Clone)]
pub enum UiAction {
    SaveSettings(Settings),
    TogglePin(bool),
    ResetPillPosition,
    DownloadSpeechModel,
    SignInChatGpt,
    SignOutChatGpt,
    SignInOpenRouterPkce,
    SaveOpenRouterKey(String),
    ClearOpenRouterKey,
    SelectChatGptModel(String),
    SendArtifactToCompi(String),
    DeleteHistory(String),
    ClearHistory,
    PreviewPillDemo,
    CompleteFirstRun,
}

#[derive(Clone)]
pub struct UiActions {
    pub dispatch: Arc<dyn Fn(UiAction) + Send + Sync>,
}

impl Default for UiActions {
    fn default() -> Self {
        Self {
            dispatch: Arc::new(|_| {}),
        }
    }
}

pub struct SettingsState {
    pub tab: Tab,
    pub settings: Settings,
    pub chatgpt: Option<ChatGptSession>,
    pub chatgpt_models: Vec<(String, String)>, // (slug, display_name)
    pub openrouter_configured: bool,
    pub openrouter_key_edit: TextEdit,
    pub openrouter_model_edit: TextEdit,
    pub talk_hotkey_edit: TextEdit,
    pub kill_hotkey_edit: TextEdit,
    pub allowlist_add_edit: TextEdit,
    pub excluded_add_edit: TextEdit,
    pub history_search_edit: TextEdit,
    pub history: Vec<HistoryEntry>,
    pub selected_history_id: Option<String>,
    pub microphones: Vec<String>,
    pub speech_model: ModelStatus,
    pub download_progress: Option<f32>,
    pub voice_level: f32,
    pub cua_status: String,
    pub compi_status: String,
    pub notice: Option<String>,
    pub app_icon: Pixels,
    pub hare_active: Pixels,
    pub hare_pearl: Pixels,
    pub actions: UiActions,
}

impl SettingsState {
    pub fn new(settings: Settings, history: Vec<HistoryEntry>, actions: UiActions) -> Self {
        let selected_history_id = history.first().map(|h| h.id.clone());
        let chatgpt = ChatGptSession::load().ok().flatten();
        let openrouter_configured = haste_core::auth::keychain::load_openrouter_key()
            .ok()
            .flatten()
            .is_some();
        let talk = settings.talk_hotkey.clone();
        let kill = settings.kill_hotkey.clone();
        let or_model = settings.openrouter_model.clone();
        Self {
            tab: Tab::General,
            settings,
            chatgpt,
            chatgpt_models: Vec::new(),
            openrouter_configured,
            openrouter_key_edit: TextEdit::new(""),
            openrouter_model_edit: TextEdit::new(&or_model),
            talk_hotkey_edit: TextEdit::new(&talk),
            kill_hotkey_edit: TextEdit::new(&kill),
            allowlist_add_edit: TextEdit::new(""),
            excluded_add_edit: TextEdit::new(""),
            history_search_edit: TextEdit::new(""),
            history,
            selected_history_id,
            microphones: list_microphones(),
            speech_model: model_status(),
            download_progress: None,
            voice_level: 0.0,
            cua_status: "Checking Cua Driver…".to_string(),
            compi_status: "Checking Compi daemon…".to_string(),
            notice: None,
            app_icon: app_icon_pixels(),
            hare_active: hare_active_pixels(),
            hare_pearl: hare_pearl_pixels(),
            actions,
        }
    }

    fn emit(&self, action: UiAction) {
        (self.actions.dispatch)(action);
    }
}

pub fn view(s: &SettingsState, _cx: &mut Cx<SettingsState>) -> El {
    if !s.settings.first_run_complete {
        return first_run_view(s);
    }

    row()
        .key("settings-window")
        .w_full()
        .h_full()
        .fill(OBSIDIAN_BG)
        .child(sidebar(s))
        .child(
            col()
                .key("main-pane")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .padding(20.0)
                .gap(16.0)
                .child(
                    col()
                        .key("content-card")
                        .w_full()
                        .min_w(0.0)
                        .grow(1.0)
                        .radius(radius::LG)
                        .fill(OBSIDIAN_SIDEBAR)
                        .border(1.0, OBSIDIAN_BORDER)
                        .padding(space::S6)
                        .gap(20.0)
                        .child(match s.tab {
                            Tab::General => general_tab(s),
                            Tab::Model => model_tab(s),
                            Tab::Safety => safety_tab(s),
                            Tab::History => history_tab(s),
                        }),
                ),
        )
}

fn sidebar(s: &SettingsState) -> El {
    let nav_item = |key: &'static str, label: &'static str, tab: Tab| {
        let active = s.tab == tab;
        row()
            .key(key)
            .w_full()
            .h(34.0)
            .px(12.0)
            .radius(radius::MD)
            .center_y()
            .gap(10.0)
            .fill(if active { CYAN_SOFT } else { TRANSPARENT })
            .border(1.0, if active { CYAN_BORDER } else { TRANSPARENT })
            .on_press(move |st: &mut SettingsState, _: &mut Tx| st.tab = tab)
            .child(
                el().w(6.0)
                    .h(6.0)
                    .radius(3.0)
                    .fill(if active { CYAN } else { SLATE_DIM }),
            )
            .child(
                text(label)
                    .font(type_::LABEL)
                    .color(if active { PEARL_TEXT } else { SLATE_MUTED }),
            )
    };

    let plan_badge = s
        .chatgpt
        .as_ref()
        .is_some_and(|c| c.is_signed_in() && c.plan_usage_enabled());

    let mut side = col()
        .key("sidebar")
        .w(212.0)
        .h_full()
        .fill(OBSIDIAN_BG)
        .px(14.0)
        .py(18.0)
        .gap(6.0)
        .child(
            row()
                .key("brand-header")
                .w_full()
                .px(8.0)
                .py(6.0)
                .center_y()
                .gap(10.0)
                .child(el().w(26.0).h(26.0).radius(6.0).pixels(&s.app_icon))
                .child(
                    col()
                        .gap(1.0)
                        .child(text("Haste").font(type_::TITLE).color(PEARL_TEXT))
                        .child(
                            text("Skydive for devs")
                                .font(CAPTION)
                                .color(SLATE_DIM),
                        ),
                ),
        )
        .child(el().h(8.0))
        .child(nav_item("nav-general", "General", Tab::General))
        .child(nav_item("nav-model", "Model", Tab::Model))
        .child(nav_item("nav-safety", "Safety", Tab::Safety))
        .child(nav_item("nav-history", "History", Tab::History))
        .child(spacer());

    if plan_badge {
        side = side.child(
            row()
                .key("sidebar-plan-badge")
                .w_full()
                .px(10.0)
                .py(6.0)
                .radius(radius::MD)
                .fill(CYAN_SOFT)
                .border(1.0, CYAN_BORDER)
                .center_y()
                .gap(6.0)
                .on_press(|_: &mut SettingsState, _: &mut Tx| {
                    let _ = open_browser(MANAGE_USAGE_URL);
                })
                .child(el().w(6.0).h(6.0).radius(3.0).fill(CYAN))
                .child(text("Using ChatGPT plan").font(CAPTION).color(CYAN)),
        );
    }

    side.child(
        row()
            .key("sidebar-quit")
            .w_full()
            .h(30.0)
            .px(10.0)
            .radius(radius::MD)
            .center_y()
            .on_press(|_: &mut SettingsState, tx: &mut Tx| tx.quit())
            .child(text("Quit Haste").font(type_::BODY).color(SLATE_MUTED)),
    )
    .child(
        row()
            .key("sidebar-version")
            .w_full()
            .px(10.0)
            .child(
                text(format!("Version {}", env!("CARGO_PKG_VERSION")))
                    .font(CAPTION)
                    .color(SLATE_DIM),
            ),
    )
}

fn section_header(title: &'static str, hint: &'static str) -> El {
    row()
        .w_full()
        .center_y()
        .child(text(title).font(type_::LABEL).color(PEARL_TEXT))
        .child(spacer())
        .child(text(hint).font(CAPTION).color(SLATE_DIM))
}

fn card(key: &'static str) -> El {
    col()
        .key(key)
        .w_full()
        .radius(radius::MD)
        .fill(OBSIDIAN_CARD)
        .border(1.0, OBSIDIAN_BORDER)
        .padding(14.0)
        .gap(12.0)
}

fn button(
    key: &'static str,
    label: &str,
    primary: bool,
    f: impl Fn(&mut SettingsState, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .h(32.0)
        .px(14.0)
        .center()
        .radius(radius::MD)
        .fill(if primary { CYAN_SOFT } else { OBSIDIAN_INPUT })
        .border(1.0, if primary { CYAN_BORDER } else { OBSIDIAN_BORDER })
        .on_press(f)
        .child(
            text(label.to_string())
                .font(type_::LABEL)
                .color(if primary { CYAN } else { PEARL_TEXT }),
        )
}

fn switch_pill(
    key: &'static str,
    on: bool,
    f: impl Fn(&mut SettingsState, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .w(42.0)
        .h(24.0)
        .px(3.0)
        .radius(12.0)
        .center_y()
        .fill(if on { CYAN_SOFT } else { OBSIDIAN_INPUT })
        .border(1.0, if on { CYAN_BORDER } else { OBSIDIAN_BORDER })
        .on_press(f)
        .child(if on { spacer() } else { el().w(0.0) })
        .child(
            el().w(16.0)
                .h(16.0)
                .radius(8.0)
                .fill(if on { CYAN } else { SLATE_MUTED }),
        )
}

fn notice_banner(s: &SettingsState) -> El {
    if let Some(msg) = &s.notice {
        row()
            .key("notice-banner")
            .w_full()
            .px(12.0)
            .py(8.0)
            .radius(radius::MD)
            .fill(CYAN_SOFT)
            .border(1.0, CYAN_BORDER)
            .center_y()
            .child(text(msg.as_str()).font(CAPTION).color(CYAN))
            .child(spacer())
            .child(
                row()
                    .px(6.0)
                    .on_press(|st: &mut SettingsState, _: &mut Tx| st.notice = None)
                    .child(text("Dismiss").font(CAPTION).color(SLATE_MUTED)),
            )
    } else {
        el().h(0.0)
    }
}

fn general_tab(s: &SettingsState) -> El {
    let model_detail = if s.speech_model.installed {
        let mb = s.speech_model.size_bytes.unwrap_or(0) / (1024 * 1024);
        format!("{} · installed ({mb} MB, offline)", s.speech_model.name)
    } else if let Some(p) = s.download_progress {
        format!("Downloading {}… {:.0}%", s.speech_model.name, p * 100.0)
    } else {
        format!("{} · not downloaded yet", s.speech_model.name)
    };

    let mic_label = s
        .settings
        .microphone
        .as_deref()
        .unwrap_or("System default microphone");

    col()
        .key("tab-general")
        .w_full()
        .gap(16.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text("General").font(type_::TITLE).color(PEARL_TEXT))
                .child(spacer())
                .child(button(
                    "btn-preview-pill",
                    "Preview Pill States",
                    false,
                    |st, _| st.emit(UiAction::PreviewPillDemo),
                )),
        )
        .child(notice_banner(s))
        .child(section_header("Hotkeys & Pill", "Hold to talk, double-tap to lock"))
        .child(
            card("card-hotkeys")
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(12.0)
                        .child(
                            col()
                                .grow(1.0)
                                .gap(2.0)
                                .child(text("Talk hotkey").font(type_::BODY).color(PEARL_TEXT))
                                .child(
                                    text("Hold to dictate; press while working to steer")
                                        .font(CAPTION)
                                        .color(SLATE_MUTED),
                                ),
                        )
                        .child(
                            el().w(180.0)
                                .h(30.0)
                                .px(10.0)
                                .radius(radius::SM)
                                .fill(OBSIDIAN_INPUT)
                                .border(1.0, OBSIDIAN_BORDER)
                                .center_y()
                                .child(
                                    text_input(&s.talk_hotkey_edit, type_::BODY)
                                        .key("talk-hotkey-in")
                                        .color(PEARL_TEXT)
                                        .on_edit(|st: &mut SettingsState| &mut st.talk_hotkey_edit),
                                ),
                        )
                        .child(button("save-hotkeys", "Save", true, |st, _| {
                            st.settings.talk_hotkey = st.talk_hotkey_edit.text.trim().to_string();
                            st.settings.kill_hotkey = st.kill_hotkey_edit.text.trim().to_string();
                            st.notice = Some("Saved hotkeys (restart to rebind chords)".into());
                            st.emit(UiAction::SaveSettings(st.settings.clone()));
                        })),
                )
                .child(hairline(OBSIDIAN_BORDER))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(12.0)
                        .child(
                            col()
                                .grow(1.0)
                                .gap(2.0)
                                .child(text("Kill hotkey").font(type_::BODY).color(PEARL_TEXT))
                                .child(
                                    text("Stops dictation and the background agent immediately")
                                        .font(CAPTION)
                                        .color(SLATE_MUTED),
                                ),
                        )
                        .child(
                            el().w(180.0)
                                .h(30.0)
                                .px(10.0)
                                .radius(radius::SM)
                                .fill(OBSIDIAN_INPUT)
                                .border(1.0, OBSIDIAN_BORDER)
                                .center_y()
                                .child(
                                    text_input(&s.kill_hotkey_edit, type_::BODY)
                                        .key("kill-hotkey-in")
                                        .color(PEARL_TEXT)
                                        .on_edit(|st: &mut SettingsState| &mut st.kill_hotkey_edit),
                                ),
                        ),
                )
                .child(hairline(OBSIDIAN_BORDER))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(12.0)
                        .child(
                            col()
                                .grow(1.0)
                                .gap(2.0)
                                .child(text("Pin floating pill").font(type_::BODY).color(PEARL_TEXT))
                                .child(
                                    text("Keep the pill visible and clickable without stealing focus")
                                        .font(CAPTION)
                                        .color(SLATE_MUTED),
                                ),
                        )
                        .child(button("reset-pill", "Reset position", false, |st, _| {
                            st.settings.pill.custom_x = None;
                            st.settings.pill.custom_y = None;
                            st.emit(UiAction::ResetPillPosition);
                        }))
                        .child(switch_pill("sw-pin", s.settings.pill.pinned, |st, _| {
                            st.settings.pill.pinned = !st.settings.pill.pinned;
                            st.emit(UiAction::TogglePin(st.settings.pill.pinned));
                        })),
                ),
        )
        .child(section_header("On-Device Voice", "Audio never leaves your machine"))
        .child(
            card("card-voice")
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(12.0)
                        .child(
                            col()
                                .grow(1.0)
                                .gap(2.0)
                                .child(text("Speech model").font(type_::BODY).color(PEARL_TEXT))
                                .child(text(model_detail).font(CAPTION).color(SLATE_MUTED)),
                        )
                        .child(button(
                            "btn-download-stt",
                            if s.speech_model.installed {
                                "Installed"
                            } else {
                                "Download Model"
                            },
                            !s.speech_model.installed,
                            |st, _| st.emit(UiAction::DownloadSpeechModel),
                        )),
                )
                .child(hairline(OBSIDIAN_BORDER))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(12.0)
                        .child(
                            col()
                                .grow(1.0)
                                .gap(2.0)
                                .child(text("Microphone").font(type_::BODY).color(PEARL_TEXT))
                                .child(text(mic_label).font(CAPTION).color(SLATE_MUTED)),
                        )
                        .child(
                            text(format!("{} input(s) found", s.microphones.len()))
                                .font(CAPTION)
                                .color(SLATE_DIM),
                        ),
                ),
        )
        .child(section_header("Dev Surfaces & Drivers", "Direct control first"))
        .child(
            card("card-health")
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(text("Cua Driver (fallback)").font(type_::BODY).color(PEARL_TEXT))
                        .child(spacer())
                        .child(text(s.cua_status.as_str()).font(CAPTION).color(CYAN)),
                )
                .child(hairline(OBSIDIAN_BORDER))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(text("Compi daemon").font(type_::BODY).color(PEARL_TEXT))
                        .child(spacer())
                        .child(
                            text(s.compi_status.as_str())
                                .font(CAPTION)
                                .color(SLATE_MUTED),
                        ),
                ),
        )
}

fn model_tab(s: &SettingsState) -> El {
    let chatgpt_signed_in = s.chatgpt.as_ref().is_some_and(|c| c.is_signed_in());
    let chatgpt_email = s
        .chatgpt
        .as_ref()
        .and_then(|c| c.email.as_deref())
        .unwrap_or("ChatGPT account");

    let chatgpt_card = if chatgpt_signed_in {
        card("card-chatgpt-signed")
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(10.0)
                    .child(el().w(8.0).h(8.0).radius(4.0).fill(CYAN))
                    .child(
                        col()
                            .grow(1.0)
                            .gap(2.0)
                            .child(
                                text("Using ChatGPT plan")
                                    .font(type_::LABEL)
                                    .color(PEARL_TEXT),
                            )
                            .child(
                                text(format!(
                                    "{chatgpt_email} · Responses API (stored in OS keychain)"
                                ))
                                .font(CAPTION)
                                .color(SLATE_MUTED),
                            ),
                    )
                    .child(button("btn-manage-usage", "Manage usage", true, |_: &mut SettingsState, _: &mut Tx| {
                        let _ = open_browser(MANAGE_USAGE_URL);
                    }))
                    .child(button("btn-chatgpt-out", "Sign out", false, |st, _| {
                        st.emit(UiAction::SignOutChatGpt);
                    })),
            )
    } else {
        card("card-chatgpt").child(
            row()
                .w_full()
                .center_y()
                .gap(12.0)
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(
                            text("ChatGPT Plan (Primary)")
                                .font(type_::LABEL)
                                .color(PEARL_TEXT),
                        )
                        .child(
                            text("Uses your Plus, Pro, Go, or Business allowance — no API key required")
                                .font(CAPTION)
                                .color(SLATE_MUTED),
                        ),
                )
                .child(button(
                    "btn-siwc",
                    "Continue with ChatGPT",
                    true,
                    |st, _| {
                        st.notice = Some("Opening browser for Continue with ChatGPT…".into());
                        st.emit(UiAction::SignInChatGpt);
                    },
                )),
        )
    };

    let or_status = if s.openrouter_configured {
        "API key stored in OS keychain"
    } else {
        "Not configured — sign in via PKCE or paste a key"
    };

    col()
        .key("tab-model")
        .w_full()
        .gap(16.0)
        .child(text("Model").font(type_::TITLE).color(PEARL_TEXT))
        .child(notice_banner(s))
        .child(section_header("Sign in with ChatGPT", "Official local open-source loopback"))
        .child(chatgpt_card)
        .child(section_header("OpenRouter (Fallback)", "Claude, Gemini, GPT — paid per token"))
        .child(
            card("card-openrouter")
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(10.0)
                        .child(
                            col()
                                .grow(1.0)
                                .gap(2.0)
                                .child(text("OpenRouter").font(type_::LABEL).color(PEARL_TEXT))
                                .child(text(or_status).font(CAPTION).color(SLATE_MUTED)),
                        )
                        .child(button(
                            "btn-or-pkce",
                            "Sign in with OpenRouter",
                            !s.openrouter_configured,
                            |st, _| {
                                st.notice = Some("Opening OpenRouter OAuth in browser…".into());
                                st.emit(UiAction::SignInOpenRouterPkce);
                            },
                        ))
                        .child(if s.openrouter_configured {
                            button("btn-or-clear", "Remove key", false, |st, _| {
                                st.emit(UiAction::ClearOpenRouterKey);
                            })
                        } else {
                            el().w(0.0)
                        }),
                )
                .child(hairline(OBSIDIAN_BORDER))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(10.0)
                        .child(
                            el().grow(1.0)
                                .h(30.0)
                                .px(10.0)
                                .radius(radius::SM)
                                .fill(OBSIDIAN_INPUT)
                                .border(1.0, OBSIDIAN_BORDER)
                                .center_y()
                                .child(
                                    text_input(&s.openrouter_key_edit, type_::BODY)
                                        .key("or-key-input")
                                        .color(PEARL_TEXT)
                                        .on_edit(|st: &mut SettingsState| {
                                            &mut st.openrouter_key_edit
                                        }),
                                ),
                        )
                        .child(button("btn-or-save", "Save Key", false, |st, _| {
                            let k = st.openrouter_key_edit.text.trim().to_string();
                            if !k.is_empty() {
                                st.emit(UiAction::SaveOpenRouterKey(k));
                                st.openrouter_key_edit = TextEdit::new("");
                            }
                        })),
                )
                .child(hairline(OBSIDIAN_BORDER))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(10.0)
                        .child(text("OpenRouter model id").font(type_::BODY).color(PEARL_TEXT))
                        .child(spacer())
                        .child(
                            el().w(260.0)
                                .h(30.0)
                                .px(10.0)
                                .radius(radius::SM)
                                .fill(OBSIDIAN_INPUT)
                                .border(1.0, OBSIDIAN_BORDER)
                                .center_y()
                                .child(
                                    text_input(&s.openrouter_model_edit, type_::BODY)
                                        .key("or-model-input")
                                        .color(PEARL_TEXT)
                                        .on_edit(|st: &mut SettingsState| {
                                            &mut st.openrouter_model_edit
                                        }),
                                ),
                        )
                        .child(button("btn-or-model", "Apply", false, |st, _| {
                            st.settings.openrouter_model =
                                st.openrouter_model_edit.text.trim().to_string();
                            st.settings.provider = Some(ProviderKind::OpenRouter);
                            st.notice = Some("Updated OpenRouter model".into());
                            st.emit(UiAction::SaveSettings(st.settings.clone()));
                        })),
                ),
        )
        .child(section_header("Per-Task Limits", "Tight loop defaults"))
        .child(
            card("card-limits").child(
                row()
                    .w_full()
                    .center_y()
                    .gap(16.0)
                    .child(
                        text(format!(
                            "Max {} turns · {} s wall time · {}k output token cap",
                            s.settings.limits.max_turns,
                            s.settings.limits.max_wall_secs,
                            s.settings.limits.max_output_tokens / 1000
                        ))
                        .font(type_::BODY)
                        .color(SLATE_MUTED),
                    ),
            ),
        )
}

fn safety_tab(s: &SettingsState) -> El {
    let standard = s.settings.approval_policy == ApprovalPolicy::Standard;
    let allowlist_preview = s
        .settings
        .app_allowlist
        .iter()
        .take(12)
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ");
    let excluded_preview = s.settings.excluded_apps.join(" · ");

    col()
        .key("tab-safety")
        .w_full()
        .gap(16.0)
        .child(text("Safety").font(type_::TITLE).color(PEARL_TEXT))
        .child(notice_banner(s))
        .child(section_header("Approval Policy", "Hard-to-undo actions always ask"))
        .child(
            card("card-policy").child(
                row()
                    .w_full()
                    .center_y()
                    .gap(12.0)
                    .child(
                        col()
                            .grow(1.0)
                            .gap(2.0)
                            .child(
                                text("Act freely inside allowlisted dev surfaces")
                                    .font(type_::BODY)
                                    .color(PEARL_TEXT),
                            )
                            .child(
                                text("Off = ask by voice before every single click or keystroke")
                                    .font(CAPTION)
                                    .color(SLATE_MUTED),
                            ),
                    )
                    .child(switch_pill("sw-policy", standard, |st, _| {
                        st.settings.approval_policy =
                            if st.settings.approval_policy == ApprovalPolicy::Standard {
                                ApprovalPolicy::AlwaysAsk
                            } else {
                                ApprovalPolicy::Standard
                            };
                        st.emit(UiAction::SaveSettings(st.settings.clone()));
                    })),
            ),
        )
        .child(section_header(
            "App Allowlist",
            "Browser, Compi, editor, terminals, file explorer",
        ))
        .child(
            card("card-allowlist")
                .child(
                    text(allowlist_preview)
                        .font(CAPTION)
                        .color(SLATE_MUTED)
                        .wrap(),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(10.0)
                        .child(
                            el().grow(1.0)
                                .h(30.0)
                                .px(10.0)
                                .radius(radius::SM)
                                .fill(OBSIDIAN_INPUT)
                                .border(1.0, OBSIDIAN_BORDER)
                                .center_y()
                                .child(
                                    text_input(&s.allowlist_add_edit, type_::BODY)
                                        .key("allowlist-input")
                                        .color(PEARL_TEXT)
                                        .on_edit(|st: &mut SettingsState| {
                                            &mut st.allowlist_add_edit
                                        }),
                                ),
                        )
                        .child(button("btn-add-allow", "Add Process", false, |st, _| {
                            let val = st.allowlist_add_edit.text.trim().to_ascii_lowercase();
                            if !val.is_empty() && !st.settings.app_allowlist.contains(&val) {
                                st.settings.app_allowlist.push(val);
                                st.allowlist_add_edit = TextEdit::new("");
                                st.emit(UiAction::SaveSettings(st.settings.clone()));
                            }
                        })),
                ),
        )
        .child(section_header(
            "Excluded Apps",
            "Never captured and never acted upon",
        ))
        .child(
            card("card-excluded")
                .child(
                    text(excluded_preview)
                        .font(CAPTION)
                        .color(CORAL)
                        .wrap(),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(10.0)
                        .child(
                            el().grow(1.0)
                                .h(30.0)
                                .px(10.0)
                                .radius(radius::SM)
                                .fill(OBSIDIAN_INPUT)
                                .border(1.0, OBSIDIAN_BORDER)
                                .center_y()
                                .child(
                                    text_input(&s.excluded_add_edit, type_::BODY)
                                        .key("excluded-input")
                                        .color(PEARL_TEXT)
                                        .on_edit(|st: &mut SettingsState| {
                                            &mut st.excluded_add_edit
                                        }),
                                ),
                        )
                        .child(button("btn-add-excl", "Exclude Process", false, |st, _| {
                            let val = st.excluded_add_edit.text.trim().to_ascii_lowercase();
                            if !val.is_empty() && !st.settings.excluded_apps.contains(&val) {
                                st.settings.excluded_apps.push(val);
                                st.excluded_add_edit = TextEdit::new("");
                                st.emit(UiAction::SaveSettings(st.settings.clone()));
                            }
                        })),
                ),
        )
}

fn history_tab(s: &SettingsState) -> El {
    let query = s.history_search_edit.text.trim().to_ascii_lowercase();
    let filtered: Vec<&HistoryEntry> = s
        .history
        .iter()
        .filter(|e| {
            query.is_empty()
                || e.transcript.to_ascii_lowercase().contains(&query)
                || e.summary.to_ascii_lowercase().contains(&query)
                || e.target_window.to_ascii_lowercase().contains(&query)
        })
        .collect();

    let selected = s
        .selected_history_id
        .as_deref()
        .and_then(|id| filtered.iter().copied().find(|e| e.id == id))
        .or_else(|| filtered.first().copied());

    let mut list_col = col().key("history-list").w(224.0).h_full().gap(6.0).child(
        el().w_full()
            .h(32.0)
            .px(10.0)
            .radius(radius::MD)
            .fill(OBSIDIAN_INPUT)
            .border(1.0, OBSIDIAN_BORDER)
            .center_y()
            .child(
                text_input(&s.history_search_edit, type_::BODY)
                    .key("history-search")
                    .color(PEARL_TEXT)
                    .on_edit(|st: &mut SettingsState| &mut st.history_search_edit),
            ),
    );

    if filtered.is_empty() {
        list_col = list_col.child(
            text("No voice runs yet — hold the hotkey to try one.")
                .font(CAPTION)
                .color(SLATE_DIM),
        );
    } else {
        for entry in filtered.iter().take(12) {
            let is_sel = selected.map(|sel| sel.id == entry.id).unwrap_or(false);
            let id = entry.id.clone();
            let badge_col = match entry.status.as_str() {
                "done" => CYAN,
                "cancelled" => SLATE_MUTED,
                _ => CORAL,
            };
            list_col = list_col.child(
                col()
                    .w_full()
                    .padding(10.0)
                    .radius(radius::MD)
                    .fill(if is_sel { OBSIDIAN_CARD } else { TRANSPARENT })
                    .border(1.0, if is_sel { CYAN_BORDER } else { TRANSPARENT })
                    .gap(3.0)
                    .on_press(move |st: &mut SettingsState, _: &mut Tx| {
                        st.selected_history_id = Some(id.clone());
                    })
                    .child(
                        text(truncate_line(&entry.transcript, 36))
                            .font(type_::LABEL)
                            .color(PEARL_TEXT),
                    )
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(6.0)
                            .child(el().w(6.0).h(6.0).radius(3.0).fill(badge_col))
                            .child(
                                text(format!(
                                    "{} · {:.1}s",
                                    entry.status,
                                    entry.duration_ms as f32 / 1000.0
                                ))
                                .font(CAPTION)
                                .color(SLATE_MUTED),
                            ),
                    ),
            );
        }
    }

    let detail = if let Some(entry) = selected {
        let md = entry
            .artifacts
            .to_markdown(&entry.transcript, &entry.summary);
        let md_for_copy = md.clone();
        let md_for_compi = md.clone();
        let id_for_del = entry.id.clone();

        let mut d = col()
            .key("history-detail")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .radius(radius::MD)
            .fill(OBSIDIAN_CARD)
            .border(1.0, OBSIDIAN_BORDER)
            .padding(16.0)
            .gap(12.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        text("Voice Task")
                            .font(type_::LABEL)
                            .color(CYAN),
                    )
                    .child(spacer())
                    .child(button("btn-hist-copy", "Copy", false, move |st, _| {
                        let _ = clipboard::copy_text(&md_for_copy);
                        st.notice = Some("Copied artifacts to clipboard".into());
                    }))
                    .child(button("btn-hist-compi", "Send to Compi", true, move |st, _| {
                        st.notice = Some("Sending artifacts to latest Compi session…".into());
                        st.emit(UiAction::SendArtifactToCompi(md_for_compi.clone()));
                    }))
                    .child(button("btn-hist-del", "Delete", false, move |st, _| {
                        st.emit(UiAction::DeleteHistory(id_for_del.clone()));
                    })),
            )
            .child(text(entry.transcript.as_str()).font(type_::TITLE).color(PEARL_TEXT).wrap())
            .child(text(entry.summary.as_str()).font(type_::BODY).color(SLATE_MUTED).wrap())
            .child(hairline(OBSIDIAN_BORDER))
            .child(meta_row("Target window", &entry.target_window))
            .child(meta_row("Model", &entry.model))
            .child(meta_row(
                "Steps",
                &if entry.steps.is_empty() {
                    "none".to_string()
                } else {
                    entry.steps.join(" → ")
                },
            ));

        if !entry.artifacts.console_errors.is_empty() {
            d = d.child(
                col()
                    .w_full()
                    .padding(10.0)
                    .radius(radius::SM)
                    .fill(CORAL_SOFT)
                    .gap(4.0)
                    .child(
                        text(format!(
                            "Console errors ({})",
                            entry.artifacts.console_errors.len()
                        ))
                        .font(type_::LABEL)
                        .color(CORAL),
                    )
                    .child(
                        text(entry.artifacts.console_errors.join("\n"))
                            .font(CAPTION)
                            .color(PEARL_TEXT)
                            .wrap(),
                    ),
            );
        }
        if !entry.artifacts.network_logs.is_empty() {
            d = d.child(
                col()
                    .w_full()
                    .padding(10.0)
                    .radius(radius::SM)
                    .fill(OBSIDIAN_INPUT)
                    .gap(4.0)
                    .child(
                        text(format!(
                            "Network logs ({})",
                            entry.artifacts.network_logs.len()
                        ))
                        .font(type_::LABEL)
                        .color(GOLD),
                    )
                    .child(
                        text(entry.artifacts.network_logs.join("\n"))
                            .font(CAPTION)
                            .color(PEARL_TEXT)
                            .wrap(),
                    ),
            );
        }
        d
    } else {
        col()
            .key("history-empty")
            .grow(1.0)
            .h_full()
            .radius(radius::MD)
            .fill(OBSIDIAN_CARD)
            .border(1.0, OBSIDIAN_BORDER)
            .center()
            .child(
                text("Select a run to inspect its dev artifacts")
                    .font(type_::BODY)
                    .color(SLATE_DIM),
            )
    };

    col()
        .key("tab-history")
        .w_full()
        .grow(1.0)
        .gap(14.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text("History").font(type_::TITLE).color(PEARL_TEXT))
                .child(spacer())
                .child(
                    text(format!("{} runs saved", s.history.len()))
                        .font(CAPTION)
                        .color(SLATE_DIM),
                ),
        )
        .child(notice_banner(s))
        .child(
            row()
                .w_full()
                .grow(1.0)
                .gap(14.0)
                .child(list_col)
                .child(detail),
        )
}

fn meta_row(label: &str, value: &str) -> El {
    row()
        .w_full()
        .gap(12.0)
        .child(el().w(96.0).child(text(label.to_string()).font(CAPTION).color(SLATE_DIM)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text(value.to_string()).font(type_::BODY).color(PEARL_TEXT).wrap()),
        )
}

fn first_run_view(s: &SettingsState) -> El {
    let model_ready = s.speech_model.installed;
    let auth_ready = s.openrouter_configured
        || s.chatgpt.as_ref().is_some_and(|c| c.is_signed_in());

    col()
        .key("onboarding-root")
        .w_full()
        .h_full()
        .fill(OBSIDIAN_BG)
        .center()
        .child(
            col()
                .key("onboarding-card")
                .w(540.0)
                .radius(radius::LG)
                .fill(OBSIDIAN_SIDEBAR)
                .border(1.0, CYAN_BORDER)
                .padding(28.0)
                .gap(18.0)
                .child(
                    row()
                        .center_y()
                        .gap(14.0)
                        .child(el().w(56.0).h(56.0).radius(14.0).pixels(&s.app_icon))
                        .child(
                            col()
                                .gap(4.0)
                                .child(
                                    text("Welcome to Haste")
                                        .font(type_::TITLE)
                                        .color(PEARL_TEXT),
                                )
                                .child(
                                    text("Skydive for developers — hold a hotkey, keep your focus.")
                                        .font(type_::BODY)
                                        .color(SLATE_MUTED),
                                ),
                        ),
                )
                .child(
                    col()
                        .w_full()
                        .padding(12.0)
                        .radius(radius::MD)
                        .fill(OBSIDIAN_CARD)
                        .border(1.0, OBSIDIAN_BORDER)
                        .gap(4.0)
                        .child(text("Privacy").font(type_::LABEL).color(CYAN))
                        .child(
                            text("Voice stays 100% on-device (Parakeet). Screenshots and accessibility trees go only to the model you pick. Excluded apps (like password managers) are never captured.")
                                .font(CAPTION)
                                .color(SLATE_MUTED)
                                .wrap(),
                        ),
                )
                .child(
                    col()
                        .w_full()
                        .gap(8.0)
                        .child(
                            text("1. Choose how to reach a model")
                                .font(type_::LABEL)
                                .color(PEARL_TEXT),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(10.0)
                                .child(button(
                                    "onb-chatgpt",
                                    "Continue with ChatGPT",
                                    true,
                                    |st, _| st.emit(UiAction::SignInChatGpt),
                                ))
                                .child(button(
                                    "onb-openrouter",
                                    "Sign in with OpenRouter",
                                    false,
                                    |st, _| st.emit(UiAction::SignInOpenRouterPkce),
                                )),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .padding(12.0)
                        .radius(radius::MD)
                        .fill(OBSIDIAN_CARD)
                        .border(1.0, OBSIDIAN_BORDER)
                        .center_y()
                        .gap(10.0)
                        .child(
                            col()
                                .grow(1.0)
                                .gap(2.0)
                                .child(
                                    text("2. On-device speech (Parakeet Unified English)")
                                        .font(type_::LABEL)
                                        .color(PEARL_TEXT),
                                )
                                .child(
                                    text(if model_ready {
                                        "Ready offline"
                                    } else {
                                        "Downloads once (~650 MB), then runs offline"
                                    })
                                    .font(CAPTION)
                                    .color(SLATE_MUTED),
                                ),
                        )
                        .child(button(
                            "onb-download",
                            if model_ready { "Ready" } else { "Download" },
                            !model_ready,
                            |st, _| st.emit(UiAction::DownloadSpeechModel),
                        )),
                )
                .child(notice_banner(s))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(
                            text(if auth_ready {
                                "Model connected — ready to roll"
                            } else {
                                "You can also finish setup in Settings"
                            })
                            .font(CAPTION)
                            .color(SLATE_DIM),
                        )
                        .child(spacer())
                        .child(button(
                            "onb-finish",
                            "Start using Haste",
                            true,
                            |st, _| {
                                st.settings.first_run_complete = true;
                                st.emit(UiAction::CompleteFirstRun);
                            },
                        )),
                ),
        )
}

fn truncate_line(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}
