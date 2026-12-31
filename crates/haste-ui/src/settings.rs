//! Haste desktop, settings and first-run setup.
mod connections;
pub(crate) mod controls;
pub(crate) mod data;
#[cfg(any(target_os = "macos", windows))]
pub(crate) mod devices;
pub(crate) mod home;
pub(crate) mod microphone;
pub(crate) mod pages;
mod projects;
pub(crate) mod receipt;
pub(crate) mod skills;
mod updates;

use crate::icons::hare_active_pixels;
use haste_core::auth::chatgpt::ChatGptSession;
use haste_core::overlay::SettingsPage;
use haste_core::storage::{DictationEntry, HistoryEntry, Settings, Theme};
use haste_core::voice::{MicrophoneMode, ModelStatus};
use rune::{
    col, el, icon, row, spacer, text, Anim, Color, Curve, Cx, Easing, El, Icon, TextEdit,
    TextStyle, Tx,
};
use rune_kit::{Kit, ShortcutRecorderState};
use rune_theme_opencode::icons;
use std::sync::Arc;

#[cfg(target_os = "macos")]
pub use connections::Player;
use controls::*;
pub(crate) use data::refresh_system;
pub(crate) use projects::add_project_root;
#[cfg(target_os = "macos")]
pub(crate) use updates::wait_for_previous_app;
pub use updates::UpdateAction;

pub const WINDOW_SIZE: (f32, f32) = (1280.0, 820.0);
pub const WINDOW_MIN_SIZE: (f32, f32) = (920.0, 560.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Home,
    #[cfg(any(windows, target_os = "macos"))]
    Activity,
    #[cfg(any(windows, target_os = "macos"))]
    Machines,
    History,
    Discover,
    General,
    Voice,
    Sound,
    #[cfg(not(target_os = "macos"))]
    Connections,
    Browser,
    #[cfg(any(target_os = "macos", windows))]
    Devices,
    #[cfg(target_os = "macos")]
    Media,
    Advanced,
    Projects,
    Skills,
    Appearance,
    Intelligence,
    Privacy,
    Profile,
}

impl Tab {
    const SIDEBAR: &'static [Tab] = &[
        Self::Home,
        #[cfg(any(windows, target_os = "macos"))]
        Self::Activity,
        #[cfg(any(windows, target_os = "macos"))]
        Self::Machines,
        Self::History,
        Self::Discover,
        Self::Profile,
    ];

    const SETTINGS: &'static [Tab] = &[
        Self::General,
        Self::Voice,
        Self::Intelligence,
        #[cfg(not(target_os = "macos"))]
        Self::Connections,
        #[cfg(any(target_os = "macos", windows))]
        Self::Devices,
        Self::Privacy,
    ];

    fn parent(self) -> Option<Self> {
        match self {
            Self::Sound => Some(Self::Voice),
            #[cfg(not(target_os = "macos"))]
            Self::Browser => Some(Self::Connections),
            #[cfg(target_os = "macos")]
            Self::Browser | Self::Media => Some(Self::Devices),
            Self::Appearance | Self::Advanced => Some(Self::General),
            Self::Skills | Self::Projects => Some(Self::Advanced),
            _ => None,
        }
    }

    fn category(self) -> Option<Self> {
        let mut tab = self;
        while let Some(parent) = tab.parent() {
            tab = parent;
        }
        Self::SETTINGS.contains(&tab).then_some(tab)
    }

    fn presentation(self) -> (&'static str, &'static Icon) {
        match self {
            Self::Home => ("Home", &HOME),
            #[cfg(any(windows, target_os = "macos"))]
            Self::Activity => ("Activity", &ACTIVITY),
            #[cfg(any(windows, target_os = "macos"))]
            Self::Machines => ("Machines", &MONITOR),
            Self::Discover => ("Discover", &SPARKLES),
            Self::General => ("General", &SLIDERS),
            Self::Appearance => ("Appearance", &APPEARANCE),
            Self::Voice => ("Voice", &MIC),
            Self::Sound => ("Sound effects", &SPEAKER),
            Self::Intelligence => ("Intelligence", &icons::CUBE),
            #[cfg(not(target_os = "macos"))]
            Self::Connections => ("Connections", &ROUTE),
            Self::Browser => ("Browser", &icons::GLOBE),
            #[cfg(any(target_os = "macos", windows))]
            Self::Devices => ("Devices", &PHONE),
            #[cfg(target_os = "macos")]
            Self::Media => ("Media", &MUSIC),
            Self::Advanced => ("Advanced", &SLIDERS),
            Self::Projects => ("Projects", &ROUTE),
            Self::Skills => ("Skills", &BOOK),
            Self::Privacy => ("Privacy & permissions", &icons::SHIELD),
            Self::Profile => ("Profile", &PROFILE),
            Self::History => ("History", &HISTORY),
        }
    }
}

pub enum SpeechAction {
    Check,
    Locate(String),
    Automatic,
    Download,
}

pub enum BrowserAction {
    Check,
    Pair(String),
    #[cfg(windows)]
    Connect,
}

pub enum UiAction {
    SaveSettings(Box<Settings>),
    PauseVoice(bool),
    TogglePin(bool),
    Position(f32, f32, Option<(i32, i32)>),
    Speech(SpeechAction),
    TestMicrophone(MicrophoneMode, u64),
    StopMicrophoneTest,
    RefreshMicrophones,
    Browser(String, BrowserAction),
    #[cfg(target_os = "macos")]
    BrowserAutomation {
        browser: String,
        prompt: bool,
    },
    #[cfg(target_os = "macos")]
    PasteboardAccess {
        prompt: bool,
    },
    #[cfg(any(target_os = "macos", windows))]
    Remote(haste_core::remote::Control),
    #[cfg(any(windows, target_os = "macos"))]
    Machine(crate::activity::MachineRequest),
    #[cfg(any(windows, target_os = "macos"))]
    WatchActivity {
        epoch: u64,
        closed: tokio::sync::oneshot::Receiver<()>,
    },
    #[cfg(any(windows, target_os = "macos"))]
    DismissActivity(Vec<[u8; 32]>),
    #[cfg(any(windows, target_os = "macos"))]
    ReadAnswer(crate::activity::AnswerRequest),
    #[cfg(target_os = "macos")]
    HomeSpeech {
        ticket: Arc<()>,
        words: tokio::sync::oneshot::Receiver<Result<String, String>>,
    },
    #[cfg(any(windows, target_os = "macos"))]
    Respond {
        id: String,
        revision: String,
        action: String,
        text: String,
    },
    #[cfg(target_os = "macos")]
    MediaAccess {
        player: Player,
        prompt: bool,
    },
    SignInChatGpt,
    SignOutChatGpt,
    SignInOpenRouterPkce,
    SaveOpenRouterKey(String),
    ClearOpenRouterKey,
    SendArtifactToCompi(String),
    RefreshHistory {
        traces: bool,
    },
    ResumePlayback {
        id: String,
        player: &'static str,
    },
    RefreshSystem(u64),
    Update(UpdateAction),
    AddProjectRoot(String),
    DeleteHistory(String),
    ClearHistory,
    DeleteDictation(String),
    ClearDictations,
}

#[derive(Clone)]
pub struct UiActions {
    pub dispatch: Arc<dyn Fn(UiAction) + Send + Sync>,
}

pub(crate) fn background<T: Send + 'static>(
    app: rune::AppHandle<SettingsState>,
    activity: Option<tokio::sync::mpsc::Sender<()>>,
    read: impl FnOnce() -> T + Send + 'static,
    finish: impl FnOnce(&mut SettingsState, Option<T>) + Send + 'static,
) {
    tokio::spawn(async move {
        let _activity = activity;
        let result = tokio::task::spawn_blocking(read).await.ok();
        app.update(move |s, _| finish(s, result));
    });
}

pub struct SettingsState {
    pub tab: Tab,
    pub settings: Settings,
    pub chatgpt: Option<ChatGptSession>,
    pub chatgpt_models: Vec<(String, String)>,
    pub openrouter_configured: bool,
    pub history: Vec<HistoryEntry>,
    pub(crate) traces: Option<haste_core::error::Result<Vec<haste_core::trace::Trace>>>,
    pub(crate) expanded_receipt: Option<String>,
    pub(crate) mercury: home::Mercury,
    pub(crate) dictated: Vec<DictationEntry>,
    #[cfg(not(target_os = "macos"))]
    pub(crate) show_dictated: bool,
    #[cfg(not(target_os = "macos"))]
    selected_dictation: Option<String>,
    pub(crate) collapsed: bool,
    pub(crate) tasks: Vec<haste_core::overlay::TaskView>,
    pub(crate) paused: bool,
    pub(crate) activity: &'static str,
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) workspace: crate::activity::Workspace,
    pub(crate) desktop: Option<crate::tray::DesktopLink>,
    pub selected_history_id: Option<String>,
    pub microphones: Vec<String>,
    pub speech_model: ModelStatus,
    pub speech_checking: bool,
    pub speech_error: Option<String>,
    pub locating: bool,
    pub(crate) mic: microphone::Preview,
    pub(crate) browser_status:
        Option<haste_core::error::Result<haste_core::integrations::browser::Status>>,
    pub(crate) browser_busy: bool,
    browser_setup: connections::Setup,
    #[cfg(target_os = "macos")]
    background_tabs: bool,
    #[cfg(target_os = "macos")]
    automation: connections::Access,
    #[cfg(target_os = "macos")]
    pasteboard: pages::Pasteboard,
    #[cfg(target_os = "macos")]
    media: [connections::Access; 2],
    #[cfg(any(target_os = "macos", windows))]
    pub(crate) remote: haste_core::remote::Status,
    #[cfg(any(target_os = "macos", windows))]
    code_confirmed: bool,
    #[cfg(any(target_os = "macos", windows))]
    device_options: devices::Options,
    model_options: bool,
    speech_path: TextEdit,
    extension_id: TextEdit,
    pub download_progress: Option<f32>,
    pub notice: Option<String>,
    pub preview: bool,
    pub hotkey_error: Option<String>,
    pub permission_rev: u64,
    #[cfg(target_os = "macos")]
    permissions: std::cell::Cell<Option<(u64, pages::Grants)>>,
    wordmark_hovered: bool,
    actions: UiActions,
    shortcuts: [ShortcutRecorderState; Binding::ALL.len()],
    pending_modifier: Option<&'static str>,
    menu: Option<&'static str>,
    key: TextEdit,
    model: TextEdit,
    local_model: TextEdit,
    input_price: TextEdit,
    output_price: TextEdit,
    vocabulary: TextEdit,
    retention: TextEdit,
    library: skills::Library,
    system: data::System,
    update: updates::State,
    projects: projects::Editor,
    confirm: Option<data::Erase>,
    allow: TextEdit,
    exclude: TextEdit,
    #[cfg(not(target_os = "macos"))]
    search: TextEdit,
    #[cfg(not(target_os = "macos"))]
    clear_pending: bool,
}

impl SettingsState {
    pub fn new(settings: Settings, history: Vec<HistoryEntry>, actions: UiActions) -> Self {
        let preview = std::env::var_os("HASTE_PREVIEW").is_some();
        Self {
            tab: Tab::Home,
            collapsed: false,
            mercury: Default::default(),
            dictated: Vec::new(),
            traces: None,
            expanded_receipt: None,
            #[cfg(not(target_os = "macos"))]
            show_dictated: false,
            #[cfg(not(target_os = "macos"))]
            selected_dictation: None,
            tasks: Vec::new(),
            paused: false,
            activity: "",
            #[cfg(any(windows, target_os = "macos"))]
            workspace: Default::default(),
            desktop: None,
            shortcuts: Binding::recorders(&settings),
            pending_modifier: None,
            local_model: TextEdit::new(&settings.local_model),
            input_price: TextEdit::new(settings.input_price.to_string()),
            output_price: TextEdit::new(settings.output_price.to_string()),
            retention: TextEdit::new(settings.retention_days.to_string()),
            vocabulary: TextEdit::new(""),
            library: skills::Library::new(),
            system: data::System::default(),
            update: updates::State::initial(),
            projects: projects::Editor::new(),
            confirm: None,
            model: TextEdit::new(&settings.openrouter_model),
            settings,
            selected_history_id: history.first().map(|e| e.id.clone()),
            history,
            actions,
            chatgpt: None,
            chatgpt_models: Vec::new(),
            openrouter_configured: false,
            key: TextEdit::new("").secure(),
            allow: TextEdit::new(""),
            exclude: TextEdit::new(""),
            #[cfg(not(target_os = "macos"))]
            search: TextEdit::new(""),
            microphones: Vec::new(),
            speech_model: ModelStatus::default(),
            speech_checking: !preview,
            speech_error: None,
            locating: false,
            mic: microphone::Preview::default(),
            browser_status: None,
            browser_busy: false,
            browser_setup: Default::default(),
            #[cfg(target_os = "macos")]
            background_tabs: false,
            #[cfg(target_os = "macos")]
            automation: Default::default(),
            #[cfg(target_os = "macos")]
            pasteboard: Default::default(),
            #[cfg(target_os = "macos")]
            media: Default::default(),
            #[cfg(any(target_os = "macos", windows))]
            remote: Default::default(),
            #[cfg(any(target_os = "macos", windows))]
            code_confirmed: false,
            #[cfg(any(target_os = "macos", windows))]
            device_options: Default::default(),
            model_options: false,
            speech_path: TextEdit::new(""),
            extension_id: TextEdit::new(""),
            download_progress: None,
            preview,
            hotkey_error: None,
            permission_rev: 0,
            #[cfg(target_os = "macos")]
            permissions: Default::default(),
            notice: None,
            menu: None,
            #[cfg(not(target_os = "macos"))]
            clear_pending: false,
            wordmark_hovered: false,
        }
    }

    pub(crate) fn restore_shortcuts(&mut self, settings: &Settings) {
        self.cancel_recording();
        self.shortcuts = Binding::recorders(settings);
    }

    pub(crate) fn speech(&mut self, action: SpeechAction) {
        if !self.speech_checking {
            if !matches!(action, SpeechAction::Check) {
                self.stop_preview();
            }
            self.speech_checking = true;
            self.emit(UiAction::Speech(action));
        }
    }

    fn browser(&mut self, action: BrowserAction) {
        if !self.browser_busy {
            self.browser_busy = true;
            self.emit(UiAction::Browser(self.settings.browser.clone(), action));
        }
    }

    pub(crate) fn navigate(&mut self, tab: Tab) {
        self.cancel_recording();
        if self.tab != tab {
            self.stop_preview();
            self.model_options = false;
            #[cfg(any(target_os = "macos", windows))]
            {
                self.device_options = Default::default();
            }
            #[cfg(target_os = "macos")]
            if self.tab == Tab::Home {
                self.mercury.leave_home();
            }
        }
        if self.tab == Tab::History && tab != Tab::History {
            #[cfg(target_os = "macos")]
            self.close_history();
            self.traces = None;
            self.expanded_receipt = None;
        }
        if self.tab == Tab::Profile && tab != Tab::Profile {
            self.system.forget();
        }
        self.tab = tab;
        #[cfg(any(windows, target_os = "macos"))]
        self.observe(self.workspace.visible);
        self.menu = None;
        #[cfg(not(target_os = "macos"))]
        {
            self.clear_pending = false;
        }
        self.confirm = None;
        match tab {
            Tab::Voice if !self.preview => {
                self.emit(UiAction::RefreshMicrophones);
                self.speech(SpeechAction::Check);
                #[cfg(target_os = "macos")]
                self.read_pasteboard(false);
            }
            #[cfg(target_os = "macos")]
            Tab::Browser => self.read_automation(false),
            #[cfg(target_os = "macos")]
            Tab::Media => self.refresh_media(),
            #[cfg(not(target_os = "macos"))]
            Tab::Connections => self.check_extension(),
            #[cfg(not(target_os = "macos"))]
            Tab::Browser if self.browser_status.is_none() => self.check_extension(),
            Tab::History => self.refresh_history(),
            Tab::Profile => self.request_system(),
            Tab::Skills => self.library.refresh(),
            _ => {}
        }
    }

    pub(crate) fn refresh_history(&self) {
        // Home and Activity on Mac only need the original history stores.
        self.emit(UiAction::RefreshHistory {
            traces: self.tab == Tab::History,
        });
    }

    fn open_history(&mut self, dictated: bool) {
        #[cfg(target_os = "macos")]
        self.history_filter(dictated);
        #[cfg(not(target_os = "macos"))]
        {
            self.show_dictated = dictated;
        }
        self.navigate(Tab::History);
    }

    pub(crate) fn pause_voice(&mut self, paused: bool) {
        self.paused = paused;
        self.emit(UiAction::PauseVoice(paused));
        self.sync_tray();
    }

    pub(crate) fn emit(&self, action: UiAction) {
        (self.actions.dispatch)(action);
    }
    pub(crate) fn save(&mut self) {
        self.stop_preview();
        self.emit(UiAction::SaveSettings(Box::new(self.settings.clone())));
    }
    fn signed_in(&self) -> bool {
        self.chatgpt
            .as_ref()
            .is_some_and(ChatGptSession::is_signed_in)
    }
}

pub(crate) fn show_page(
    app: &rune::AppHandle<SettingsState>,
    page: SettingsPage,
) -> haste_core::error::Result<()> {
    app.update(move |s, tx| {
        // An explicit deep link should never land behind optional setup.
        if !s.settings.first_run_complete {
            s.settings.first_run_complete = true;
            s.save();
        }
        match page {
            SettingsPage::General => s.navigate(Tab::General),
            SettingsPage::Intelligence => s.navigate(Tab::Intelligence),
            SettingsPage::History => s.navigate(Tab::History),
            SettingsPage::Microphone => {
                s.navigate(Tab::Voice);
                tx.scroll_into_view("mic-trigger");
            }
        }
    });
    // Rune's open() would restore a minimized window but also activate Haste.
    if app.is_minimized() == Some(true) {
        return Err(haste_core::error::Error::new(
            "Haste Settings is minimized. Restore the window to see this page.",
        ));
    }
    app.set_dock_icon(true);
    app.show();
    Ok(())
}

pub fn view(s: &SettingsState, cx: &mut Cx<SettingsState>) -> El {
    if s.settings.pill.reduce_motion {
        cx.reduced_motion(true);
    }
    let p = Paint::new(cx.env(), s.settings.theme);
    let k = p.k;
    let mut layer = Vec::new();
    let brand = wordmark(s, k, cx.is_reduced_motion());
    if !s.settings.first_run_complete {
        return rune_kit::root(
            pages::onboarding(s, p, brand, cx.window_size().1, &mut layer),
            layer,
        );
    }
    #[cfg(any(windows, target_os = "macos"))]
    if matches!(s.tab, Tab::Activity | Tab::Machines)
        || (cfg!(target_os = "macos") && s.tab == Tab::History)
    {
        let panes = crate::activity::view(s, cx);
        let window = row()
            .w_full()
            .h_full()
            .fill(k.c.bg_deep)
            .child(sidebar(s, k, cx, brand))
            .child(col().grow(1.0).min_w(0.0).h_full().child(panes));
        return rune_kit::root(window, layer);
    }
    let title = s.tab.presentation().0;
    let category = s.tab.category();
    let compact = cx.window_size().0 - sidebar_width(s) < 930.0;
    let mut header = row()
        .key("header")
        .h(if category.is_some() && compact {
            56.0
        } else {
            76.0
        })
        .px(32.0)
        .gap(10.0)
        .center_y();
    if let Some(parent) = s.tab.parent() {
        header = header
            .child(
                p.button(parent.presentation().0, move |s| s.navigate(parent))
                    .key("settings-parent")
                    .label(format!("Back to {}", parent.presentation().0)),
            )
            .child(icon(&NEXT, 14.0).color(k.c.icon_muted).a11y_hidden());
    }
    let home = cfg!(target_os = "macos") && s.tab == Tab::Home;
    if home {
        header = header.pl(38.0);
    }
    header = header.child(
        text(title)
            .role("heading")
            .font(if home {
                TextStyle::new(27.0, 660.0).tracking(-0.85).lh(34.0)
            } else {
                TextStyle::new(20.0, 640.0).lh(28.0)
            })
            .color(k.c.text_base),
    );
    if s.tab == Tab::Home {
        #[cfg(target_os = "macos")]
        let status = home::target(s, p, &mut layer);
        #[cfg(not(target_os = "macos"))]
        let status = home::status(s, p);
        header = header.child(spacer()).child(status);
    }
    if s.tab == Tab::General {
        header = header
            .child(spacer())
            .child(p.button("Appearance", |s| s.navigate(Tab::Appearance)))
            .child(p.button("Advanced", |s| s.navigate(Tab::Advanced)));
    } else if s.tab == Tab::Voice {
        header = header
            .child(spacer())
            .child(p.button("Sound effects", |s| s.navigate(Tab::Sound)));
    } else if s.tab == Tab::Appearance {
        header = header
            .child(spacer())
            .gap(12.0)
            .child(text("Theme").font(k.ty.ui_medium).color(k.c.text_base))
            .child(pages::theme_picker(s, p));
    }
    #[cfg(target_os = "macos")]
    if s.tab == Tab::Devices {
        header = header
            .child(spacer())
            .child(p.button("Browser", |s| s.navigate(Tab::Browser)))
            .child(p.button("Media", |s| s.navigate(Tab::Media)));
    }
    let mut panel = col()
        .key("panel")
        .role("main")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .fill(k.c.bg_base)
        .child(header);
    if let Some(note) = &s.notice {
        panel = panel.child(p.notice(note));
    }
    let body = match s.tab {
        Tab::Home => home::page(s, p, cx.is_reduced_motion(), cx.window_size()),
        Tab::Discover => home::discover(s, p),
        #[cfg(target_os = "macos")]
        Tab::Activity | Tab::Machines | Tab::History => unreachable!(),
        #[cfg(windows)]
        Tab::Activity | Tab::Machines => unreachable!(),
        Tab::General => pages::general(s, p),
        Tab::Voice => pages::dictation(s, p, &mut layer),
        Tab::Sound => pages::sound(s, p, &mut layer),
        #[cfg(not(target_os = "macos"))]
        Tab::Connections => connections::page(s, p),
        Tab::Browser => connections::browser(s, p),
        #[cfg(target_os = "macos")]
        Tab::Media => connections::media(s, p),
        Tab::Advanced => pages::advanced(s, p, &mut layer),
        Tab::Projects => p
            .page("projects")
            .child(projects::roots(s, p))
            .child(projects::aliases(s, p)),
        #[cfg(any(target_os = "macos", windows))]
        Tab::Devices => devices::page(s, p),
        Tab::Skills => skills::page(s, p),
        Tab::Profile => data::profile(s, p),
        Tab::Appearance => pages::appearance(s, p, &mut layer),
        Tab::Intelligence => pages::models(s, p, &mut layer),
        Tab::Privacy => pages::safety(s, p, &mut layer),
        #[cfg(not(target_os = "macos"))]
        Tab::History => pages::history(s, p),
    };
    let mut panel = panel.child(body);
    if let Some(category) = category {
        let categories = settings_navigation(category, k, compact);
        let layout = if compact {
            col().child(categories).child(panel)
        } else {
            row().child(categories).child(panel.pt(56.0))
        };
        panel = layout.grow(1.0).min_h(0.0).min_w(0.0).fill(k.c.bg_base);
        #[cfg(target_os = "macos")]
        {
            panel = col().grow(1.0).min_w(0.0).fill(k.c.bg_base).child(panel);
        }
    }
    #[cfg(target_os = "macos")]
    let panel = if s.tab == Tab::Home {
        panel
    } else {
        panel.child(mercury_slot(s, p, cx))
    };
    let window = row()
        .w_full()
        .h_full()
        .fill(k.c.bg_deep)
        .child(sidebar(s, k, cx, brand))
        .child(panel);
    rune_kit::root(window, layer)
}

fn wordmark(s: &SettingsState, k: &Kit, reduced: bool) -> El {
    let letters = crate::icons::wordmark_pixels();
    let (w, h) = letters.size();
    let width = if s.settings.first_run_complete {
        100.0
    } else {
        152.0
    };
    let height = width * h as f32 / w as f32;
    let side = if s.settings.first_run_complete {
        35.2
    } else {
        51.2
    };
    let mut typeface = el().size(width, height).pixels(letters).a11y_hidden();
    if !reduced {
        // Equal and opposite offsets keep the letters still as the soft clip passes.
        let band = width * 0.32;
        let x = if s.wordmark_hovered { width } else { -band };
        let sweep = if s.wordmark_hovered {
            Anim::from(Curve::tween(0.85, Easing::EASE_IN_OUT))
        } else {
            Anim::INSTANT
        };
        typeface = typeface.child(
            el().key("wordmark-sweep")
                .pin(Some(0.0), Some(0.0), None, None)
                .size(band, height)
                .clip_fade_x(band * 0.5)
                .offset(x, 0.0)
                .offset_motion(sweep)
                .child(
                    el().key("wordmark-highlight")
                        .pin(Some(0.0), Some(0.0), None, None)
                        .size(width, height)
                        .pixels(letters)
                        .pixels_tint(Color::WHITE.alpha(if k.dark { 0.72 } else { 0.35 }))
                        .offset(-x, 0.0)
                        .offset_motion(sweep),
                ),
        );
    }
    if s.settings.first_run_complete && !k.dark {
        typeface = typeface.pixels_tint(Color::srgb(0x515369));
    }
    let mut brand = row()
        .key("wordmark")
        .role("img")
        .label(app_label!(""))
        .w_fit()
        .center_y()
        .gap(height * 0.25)
        .on_hover_change(|s: &mut SettingsState, inside, tx| {
            s.wordmark_hovered = inside;
            if inside {
                tx.animated();
            }
        });
    if !s.settings.first_run_complete {
        brand = brand.child(
            el().size(side, side)
                .pixels(&hare_active_pixels())
                .a11y_hidden(),
        );
    }
    let brand = brand.child(typeface);
    if !*crate::DEV {
        return brand;
    }
    brand.child(
        row()
            .h(20.0)
            .px(5.0)
            .center_y()
            .radius(k.radius.sm)
            .fill(k.c.bg_accent.alpha(0.16))
            .child(
                text("Dev")
                    .font(TextStyle::new(11.0, 650.0))
                    .color(k.c.text_accent),
            )
            .a11y_hidden(),
    )
}

pub(crate) fn sidebar_width(s: &SettingsState) -> f32 {
    if s.collapsed {
        72.0
    } else {
        182.0
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn mercury_height(height: f32) -> f32 {
    // Reserve the label above the hare even when idle so recording never
    // covers a choice or changes the scroll position.
    if height < 650.0 {
        118.0
    } else {
        134.0
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn mercury_slot(s: &SettingsState, p: Paint, cx: &Cx<SettingsState>) -> El {
    col()
        .w_full()
        .h(mercury_height(cx.window_size().1))
        .center()
        .child(home::mercury(s, p, cx.is_reduced_motion()))
}

fn settings_navigation(current: Tab, k: &Kit, compact: bool) -> El {
    let mut nav = if compact {
        row().pt(12.0).px(24.0).gap(4.0)
    } else {
        col().w(248.0).pl(24.0).gap(6.0).child(
            row().h(82.0).pl(10.0).center_y().child(
                text("Settings")
                    .role("heading")
                    .font(TextStyle::new(24.0, 650.0).tracking(-0.7))
                    .color(k.c.text_base),
            ),
        )
    };
    for &tab in Tab::SETTINGS {
        let (title, glyph) = tab.presentation();
        let selected = tab == current;
        let color = if selected {
            k.c.text_accent
        } else {
            k.c.text_base
        };
        let mut item = row()
            .key(title)
            .label(title)
            .role("button")
            .focusable(true)
            .focus_ring(1.5, -1.0, k.c.border_focus)
            .h(if compact { 34.0 } else { 40.0 })
            .px(12.0)
            .gap(10.0)
            .center_y()
            .radius(9.0)
            .hover(k.c.hover)
            .press(k.c.pressed)
            .on_press(move |s: &mut SettingsState, _: &mut Tx| s.navigate(tab));
        if !compact {
            item = item.child(icon(glyph, 17.0).color(color).a11y_hidden());
        }
        if selected {
            item = item.fill(k.c.bg_accent.alpha(if k.dark { 0.18 } else { 0.10 }));
        }
        nav = nav.child(
            item.child(
                text(title)
                    .font(TextStyle::new(14.0, if selected { 580.0 } else { 450.0 }))
                    .color(color),
            ),
        );
    }
    nav.key("settings-navigation")
        .role("navigation")
        .label("Settings categories")
}

fn sidebar(s: &SettingsState, k: &Kit, cx: &Cx<SettingsState>, brand: El) -> El {
    let settings = s.tab.category().is_some();
    let compact = cx.window_size().1 < 650.0;
    let collapsed = s.collapsed;
    let toggle = row()
        .key("toggle-sidebar")
        .size(34.0, 34.0)
        .center()
        .role("button")
        .label(if collapsed {
            "Expand sidebar"
        } else {
            "Collapse sidebar"
        })
        .focusable(true)
        .focus_ring(1.5, -1.0, k.c.border_focus)
        .radius(8.0)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .on_press(|s: &mut SettingsState, _: &mut Tx| s.collapsed = !s.collapsed)
        .child(icon(&SIDEBAR, 20.0).color(k.c.icon_muted).a11y_hidden());
    let mut side = col()
        .key("sidebar")
        .w(sidebar_width(s))
        .h_full()
        .px(12.0)
        .pb(if compact { 10.0 } else { 26.0 })
        .gap(if compact { 2.0 } else { 7.0 })
        .linear_gradient(
            std::f32::consts::PI,
            if k.dark {
                [(0.0, Color::srgb(0x17171e)), (1.0, Color::srgb(0x101015))]
            } else {
                [(0.0, Color::srgb(0xefeff5)), (1.0, Color::srgb(0xebedf4))]
            },
        );
    if collapsed {
        side = side.child(row().pt(34.0).pb(10.0).center().child(toggle));
    } else {
        side = side.child(row().h(48.0).center_y().child(spacer()).child(toggle));
        if !compact {
            side = side.child(row().h(62.0).pl(10.0).child(brand));
        }
    }
    for &tab in Tab::SIDEBAR.iter().chain(&[Tab::General]) {
        if tab == Tab::Profile {
            side = side.child(spacer()).child(
                el().h(1.0)
                    .ml(7.0)
                    .mr(7.0)
                    .fill(k.c.border_muted)
                    .a11y_hidden(),
            );
        }
        let (title, glyph) = if tab == Tab::General {
            ("Settings", &GEAR)
        } else {
            tab.presentation()
        };
        let selected = s.tab == tab || (settings && tab == Tab::General);
        let color = if selected {
            k.c.text_accent
        } else {
            k.c.text_base
        };
        let mut item = row()
            .key(title)
            .label(title)
            .role("button")
            .focusable(true)
            .focus_ring(1.5, -1.0, k.c.border_focus)
            .h(38.0)
            .gap(10.0)
            .center_y()
            .radius(11.0)
            .hover(k.c.hover)
            .press(k.c.pressed)
            .on_press(move |s: &mut SettingsState, _: &mut Tx| s.navigate(tab))
            .child(icon(glyph, 20.0).color(color).a11y_hidden());
        if collapsed {
            item = item.center();
        } else {
            item = item.px(12.0).child(
                text(title)
                    .font(TextStyle::new(15.0, if selected { 550.0 } else { 410.0 }))
                    .color(color),
            );
            #[cfg(any(windows, target_os = "macos"))]
            if tab == Tab::Activity && s.workspace.attention() > 0 {
                item = item.child(spacer()).child(
                    row()
                        .h(21.0)
                        .min_w(21.0)
                        .px(5.0)
                        .center()
                        .radius(11.0)
                        .fill(k.c.text_accent)
                        .child(
                            text(s.workspace.attention().to_string())
                                .font(TextStyle::new(12.0, 620.0))
                                .color(k.c.bg_base),
                        ),
                );
            }
        }
        if selected {
            item = item.fill(k.c.bg_accent.alpha(if k.dark { 0.18 } else { 0.10 }));
        }
        side = side.child(item);
    }
    side
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Mods, PhysicalInput, PhysicalKeyCode, Runtime};

    #[test]
    fn settings_requests_reveal_controls_and_refresh_live_data() {
        let (send, received) = std::sync::mpsc::channel();
        let mut spec = rune::AppSpec::without_init("Haste", WINDOW_MIN_SIZE, view);
        spec.fonts = rune_theme_opencode::FONTS;
        spec.families = rune_theme_opencode::FAMILIES;
        let app = rune::App::new_with(spec, move || {
            let mut state = SettingsState::new(
                Settings {
                    first_run_complete: true,
                    ..Default::default()
                },
                vec![],
                UiActions {
                    dispatch: Arc::new(move |action| send.send(action).unwrap()),
                },
            );
            state.preview = false;
            state.speech_checking = true;
            state
        });
        let handle = app.handle();
        let mut rt = app.headless_runtime(WINDOW_MIN_SIZE, Env::default());

        show_page(&handle, SettingsPage::Microphone).unwrap();
        rt.frame(0.0);
        assert!(rt.find("mic-trigger").is_some());
        assert!(matches!(
            received.try_recv(),
            Ok(UiAction::RefreshMicrophones)
        ));

        #[cfg(target_os = "macos")]
        {
            assert!(matches!(
                received.try_recv(),
                Ok(UiAction::PasteboardAccess { prompt: false })
            ));
            handle.update(|s, tx| {
                s.finish_pasteboard(false, Some(false));
                tx.scroll_into_view("insert");
            });
            rt.frame(0.0);
            rt.click_by_role("button", "Allow clipboard access");
            assert!(matches!(
                received.try_recv(),
                Ok(UiAction::PasteboardAccess { prompt: true })
            ));
            handle.update(|s, _| s.finish_pasteboard(true, Some(true)));
            rt.frame(0.0);
            assert!(rt.find("Allow clipboard access").is_none());
        }
        show_page(&handle, SettingsPage::History).unwrap();
        rt.frame(0.0);
        assert!(rt.find("Search history").is_some());
        assert!(matches!(
            received.try_recv(),
            Ok(UiAction::RefreshHistory { traces: true })
        ));

        show_page(&handle, SettingsPage::General).unwrap();
        rt.frame(0.0);
        assert!(rt.find("Dictation shortcut").is_some());

        show_page(&handle, SettingsPage::Intelligence).unwrap();
        rt.frame(0.0);
        assert!(rt.find("OpenRouter API key").is_none());
        rt.click_by_role("button", "Show advanced models");
        assert!(rt.find("OpenRouter API key").is_some());
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn listening_preferences_survive_other_changes_and_leaving_stops_the_audition() {
        let (send, received) = std::sync::mpsc::channel();
        let mut state = SettingsState::new(
            Settings {
                first_run_complete: true,
                ..Default::default()
            },
            vec![],
            UiActions {
                dispatch: Arc::new(move |action| send.send(action).unwrap()),
            },
        );
        state.tab = Tab::Appearance;
        state.preview = false;
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_SIZE,
            Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.update(|_, tx| tx.scroll_into_view("listening"));
        rt.frame(0.0);
        rt.click("listening-style-trigger");
        rt.click_by_role("option", "Voice matrix");
        rt.click("Reduce motion");
        let UiAction::SaveSettings(_) = received.try_recv().unwrap() else {
            panic!()
        };
        let UiAction::SaveSettings(updated) = received.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(
            updated.pill.listening,
            haste_core::storage::ListeningStyle::Matrix
        );
        assert!(updated.pill.reduce_motion);
        rt.click_by_role("button", "Test microphone");
        assert!(matches!(
            received.try_recv(),
            Ok(UiAction::TestMicrophone(MicrophoneMode::Level, _))
        ));
        rt.click("settings-parent");
        assert!(matches!(
            received.try_recv(),
            Ok(UiAction::StopMicrophoneTest)
        ));
    }

    #[test]
    fn history_uses_the_error_summary_when_no_transcript_was_saved() {
        let entry = |id: &str, summary: &str| HistoryEntry {
            id: id.into(),
            timestamp_unix_ms: 0,
            transcript: String::new(),
            target_window: String::new(),
            model: String::new(),
            status: "error".into(),
            summary: summary.into(),
            duration_ms: 10,
            first_action_ms: None,
            steps: vec![],
            artifacts: Default::default(),
        };
        let message = "Routing failed. Choose a supported text field.";
        let mut state = SettingsState::new(
            Settings {
                first_run_complete: true,
                ..Settings::default()
            },
            vec![
                entry("a", "Activation failed. Check the microphone."),
                entry("b", message),
            ],
            UiActions {
                dispatch: Arc::new(|_| unreachable!()),
            },
        );
        state.tab = Tab::History;
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click_by_role("button", message);
        assert_eq!(rt.state.selected_history_id.as_deref(), Some("b"));
    }

    #[test]
    fn dictation_history_is_separate_from_tasks() {
        let (send, received) = std::sync::mpsc::channel();
        let dictated = |id: &str, text: &str, inserted| DictationEntry {
            id: id.into(),
            timestamp_unix_ms: 100,
            text: text.into(),
            app: "brave".into(),
            duration_ms: 900,
            inserted,
        };
        let mut state = SettingsState::new(
            Settings {
                first_run_complete: true,
                ..Settings::default()
            },
            vec![],
            UiActions {
                dispatch: Arc::new(move |action| send.send(action).unwrap()),
            },
        );
        state.tab = Tab::History;
        state.dictated = vec![
            dictated("new", "Hello Grok", true),
            dictated("old", "Lost words", false),
        ];
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        #[cfg(not(target_os = "macos"))]
        assert!(rt.find("new").is_none());
        rt.click_by_role("radio", "Dictation");
        rt.frame(0.0);
        assert!(rt.find("new").is_some());
        rt.click_by_role("button", "Lost words");
        rt.frame(0.0);
        #[cfg(target_os = "macos")]
        rt.click_by_role("button", "History actions");
        rt.click_by_role("button", "Delete");
        assert!(matches!(received.try_recv(), Ok(UiAction::DeleteDictation(id)) if id == "old"));
        #[cfg(target_os = "macos")]
        rt.click_by_role("button", "History actions");
        rt.click_by_role("button", "Clear dictation");
        rt.frame(0.0);
        assert!(received.try_recv().is_err());
        rt.click_by_role("button", "Delete all");
        assert!(matches!(received.try_recv(), Ok(UiAction::ClearDictations)));
    }

    #[cfg(windows)]
    #[test]
    fn field_failure_is_visible_without_exposing_an_older_dictation() {
        use haste_core::trace::{Mode, Source, Status, Trace};
        let mut state = SettingsState::new(
            Settings {
                first_run_complete: true,
                ..Default::default()
            },
            vec![],
            UiActions {
                dispatch: Arc::new(|_| unreachable!()),
            },
        );
        state.tab = Tab::History;
        state.show_dictated = true;
        state.dictated.push(DictationEntry {
            id: "older".into(),
            timestamp_unix_ms: 10,
            text: "Older draft".into(),
            app: String::new(),
            duration_ms: 500,
            inserted: false,
        });
        state.traces = Some(Ok(vec![
            Trace {
                id: "field".into(),
                at_ms: 20,
                mode: Mode::Dictate,
                source: Source::Shortcut,
                status: Status::Field,
                ..Default::default()
            },
            Trace {
                id: "ignored".into(),
                mode: Mode::Dictate,
                status: Status::Silent,
                ..Default::default()
            },
        ]));
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.);
        assert!(rt.find("ignored").is_none());
        assert!(rt.find_all_by_role("button", "Paste again").is_empty());
        rt.click("receipt-toggle");
        assert_eq!(rt.state.expanded_receipt.as_deref(), Some("field"));
        rt.click("older");
        rt.frame(0.);
        assert_eq!(rt.find_all_by_role("button", "Paste again").len(), 1);
    }

    #[test]
    fn history_search_keeps_focus_when_a_notice_appears() {
        let settings = Settings {
            first_run_complete: true,
            ..Settings::default()
        };
        let actions = UiActions {
            dispatch: Arc::new(|_| unreachable!()),
        };
        let mut state = SettingsState::new(settings, vec![], actions);
        state.tab = Tab::History;
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.enable_key_warnings();
        rt.frame(0.0);
        rt.click("Search history");
        let focus = rt.presented_focus_key().unwrap().to_owned();
        rt.update(|s, _| s.notice = Some("Copied task and artifacts.".into()));
        rt.frame(0.0);
        assert_eq!(rt.presented_focus_key(), Some(focus.as_str()));
        assert!(rt.key_warnings().unwrap().is_empty());
    }

    #[test]
    fn command_recorder_rejects_conflicts_and_saves_chords_and_modifier_pairs() {
        let (send, actions) = std::sync::mpsc::channel();
        let mut state = SettingsState::new(
            Settings {
                first_run_complete: true,
                talk_hotkey: "leftalt".into(),
                command_hotkey: "f8".into(),
                ..Default::default()
            },
            vec![],
            UiActions {
                dispatch: Arc::new(move |action| send.send(action).unwrap()),
            },
        );
        state.preview = true;
        state.tab = Tab::General;
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_SIZE,
            Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        let key = |key, mods, pressed| PhysicalInput::Key {
            key,
            mods,
            pressed,
            repeat: false,
            text: None,
            consumed_mods: Default::default(),
        };
        let saved = || match actions.try_recv().unwrap() {
            UiAction::SaveSettings(s) => s,
            _ => panic!("expected a settings change"),
        };
        rt.frame(0.0);
        rt.click("Command shortcut");
        rt.physical_input(key(PhysicalKeyCode::AltLeft, Mods::ALT, true));
        rt.physical_input(key(PhysicalKeyCode::AltLeft, Mods::NONE, false));
        rt.frame(0.0);
        assert_eq!(
            rt.state.shortcuts[Binding::Command as usize].error(),
            Some(&rune::ShortcutError::Conflict)
        );
        assert!(actions.try_recv().is_err());
        rt.physical_input(key(PhysicalKeyCode::KeyJ, Mods::CTRL | Mods::SHIFT, true));
        rt.frame(0.0);
        let cfg = saved();
        assert_eq!(cfg.command_hotkey, "ctrl+shift+j");
        assert_eq!(cfg.talk_hotkey, "leftalt");
        #[cfg(windows)]
        {
            use PhysicalKeyCode::{AltLeft, SuperLeft};
            rt.click("Command shortcut");
            rt.physical_input(key(AltLeft, Mods::ALT, true));
            rt.physical_input(key(SuperLeft, Mods::ALT | Mods::LOGO, true));
            rt.physical_input(key(AltLeft, Mods::LOGO, false));
            rt.physical_input(key(SuperLeft, Mods::NONE, false));
            rt.frame(0.0);
            assert_eq!(saved().command_hotkey, "alt+win");
        }

        #[cfg(target_os = "macos")]
        {
            use PhysicalKeyCode::{AltLeft, AltRight, KeyK, SuperLeft, SuperRight};
            let cmd = Mods::CMD | Mods::LOGO;
            let both = Mods::ALT | cmd;
            // Physical edges can precede the corresponding macOS flags update.
            rt.click("Command shortcut");
            rt.physical_input(key(AltLeft, Mods::NONE, true));
            rt.physical_input(key(SuperRight, Mods::ALT, true));
            rt.frame(0.0);
            assert!(actions.try_recv().is_err());
            rt.physical_input(key(KeyK, both, true));
            rt.physical_input(key(KeyK, both, false));
            rt.physical_input(key(AltLeft, both, false));
            rt.physical_input(key(SuperRight, cmd, false));
            rt.frame(0.0);
            assert_eq!(saved().command_hotkey, "alt+cmd+k");
            assert!(actions.try_recv().is_err());

            rt.click("Command shortcut");
            rt.physical_input(key(SuperLeft, cmd, true));
            rt.physical_input(key(AltRight, both, true));
            rt.physical_input(key(SuperLeft, Mods::ALT, false));
            rt.physical_input(key(AltRight, Mods::NONE, false));
            rt.frame(0.0);
            assert_eq!(saved().command_hotkey, "alt+cmd");
            rt.click("Command shortcut");
            rt.physical_input(key(AltLeft, Mods::NONE, true));
            rt.physical_input(key(SuperLeft, Mods::ALT, true));
            rt.physical_input(PhysicalInput::FocusLost);
            rt.physical_input(key(SuperLeft, both, false));
            rt.frame(0.0);
            assert!(!rt.state.recording_shortcut());
            assert!(actions.try_recv().is_err());
        }
    }

    #[test]
    fn scaled_settings_keep_shortcuts_distinct_and_switches_interactive() {
        let (tx, rx) = std::sync::mpsc::channel();
        let actions = UiActions {
            dispatch: Arc::new(move |a| tx.send(a).unwrap()),
        };
        let cfg = Settings {
            first_run_complete: true,
            kill_hotkey: "ctrl+alt+k".into(),
            pill: haste_core::storage::PillConfig {
                custom_x: Some(50.0),
                custom_y: Some(-38.0),
                custom_display: Some((-3440, 0)),
                ..Default::default()
            },
            ..Settings::default()
        };
        let mut rt = Runtime::with_text(
            SettingsState::new(cfg, vec![], actions),
            view,
            WINDOW_MIN_SIZE,
            Env {
                system_dark: true,
                scale: 1.5,
            },
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("Settings");
        rt.click("Dictation shortcut");
        let chord = |key| PhysicalInput::Key {
            key,
            mods: Mods {
                ctrl: true,
                alt: true,
                ..Default::default()
            },
            pressed: true,
            repeat: false,
            text: None,
            consumed_mods: Default::default(),
        };
        rt.physical_input(chord(PhysicalKeyCode::KeyK));
        rt.frame(0.0);
        assert_eq!(
            rt.state.shortcuts[Binding::Talk as usize].error(),
            Some(&rune::ShortcutError::Conflict)
        );
        assert!(rx.try_recv().is_err());
        for pressed in [true, false] {
            rt.physical_input(PhysicalInput::Key {
                key: PhysicalKeyCode::ControlRight,
                mods: Mods {
                    ctrl: pressed,
                    ..Default::default()
                },
                pressed,
                repeat: false,
                text: None,
                consumed_mods: Default::default(),
            });
            rt.frame(0.0);
        }
        let UiAction::SaveSettings(cfg) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(cfg.talk_hotkey, "rightctrl");
        rt.click("Dictation shortcut");
        rt.physical_input(chord(PhysicalKeyCode::KeyJ));
        rt.frame(0.0);
        let UiAction::SaveSettings(cfg) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(cfg.talk_hotkey, "ctrl+alt+j");
        rt.click("Dictation shortcut");
        for pressed in [true, false] {
            rt.physical_input(PhysicalInput::Key {
                key: PhysicalKeyCode::AltLeft,
                mods: Mods {
                    alt: pressed,
                    ..Default::default()
                },
                pressed,
                repeat: false,
                text: None,
                consumed_mods: Default::default(),
            });
            rt.frame(0.0);
        }
        let UiAction::SaveSettings(cfg) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(cfg.talk_hotkey, "leftalt");
        rt.click_by_role("button", "Appearance");
        rt.click("Always show pill");
        let UiAction::SaveSettings(saved) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert!(saved.pill.pinned);
        assert_eq!(saved.pill.custom_display, Some((-3440, 0)));
        rt.click_by_role("button", "Reset");
        let UiAction::SaveSettings(reset) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert!(reset.pill.pinned);
        assert_eq!(reset.pill.custom_display, None);
        assert_eq!((reset.pill.custom_x, reset.pill.custom_y), (None, None));
        rt.update(|_, tx| tx.scroll_into_view("cursor"));
        rt.frame(0.0);
        rt.click("Show agent cursor");
        assert!(rt.state.settings.pill.pinned);
        assert!(!rt.state.settings.pill.show_cursor);
        rt.click("Privacy & permissions");
        rt.click("approval-trigger");
        rt.click_by_role("option", "Balanced");
        assert_eq!(
            rt.state.settings.approval_policy,
            haste_core::storage::ApprovalPolicy::Balanced
        );
        rt.click("approval-trigger");
        rt.click_by_role("option", "Strict");
        assert_eq!(
            rt.state.settings.approval_policy,
            haste_core::storage::ApprovalPolicy::Strict
        );
    }
}
