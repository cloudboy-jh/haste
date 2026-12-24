//! Haste desktop, settings and first-run setup.
mod connections;
pub(crate) mod controls;
mod data;
#[cfg(target_os = "macos")]
mod devices;
mod home;
pub(crate) mod microphone;
mod pages;
mod projects;
mod skills;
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

pub const WINDOW_SIZE: (f32, f32) = (980.0, 760.0);
pub const WINDOW_MIN_SIZE: (f32, f32) = (860.0, 560.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Home,
    History,
    General,
    Voice,
    Sound,
    #[cfg(not(target_os = "macos"))]
    Connections,
    Browser,
    #[cfg(target_os = "macos")]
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
        Self::History,
        Self::General,
        Self::Voice,
        Self::Intelligence,
        #[cfg(not(target_os = "macos"))]
        Self::Connections,
        #[cfg(target_os = "macos")]
        Self::Browser,
        #[cfg(target_os = "macos")]
        Self::Devices,
        #[cfg(target_os = "macos")]
        Self::Media,
        Self::Appearance,
        Self::Privacy,
        Self::Profile,
    ];

    fn parent(self) -> Option<Self> {
        match self {
            Self::Sound => Some(Self::Voice),
            #[cfg(not(target_os = "macos"))]
            Self::Browser => Some(Self::Connections),
            Self::Advanced => Some(Self::General),
            Self::Skills | Self::Projects => Some(Self::Advanced),
            _ => None,
        }
    }

    fn presentation(self) -> (&'static str, &'static Icon) {
        match self {
            Self::Home => ("Home", &HOME),
            Self::General => ("General", &SLIDERS),
            Self::Appearance => ("Appearance", &APPEARANCE),
            Self::Voice => ("Voice", &MIC),
            Self::Sound => ("Sound effects", &SPEAKER),
            Self::Intelligence => ("Intelligence", &icons::CUBE),
            #[cfg(not(target_os = "macos"))]
            Self::Connections => ("Connections", &ROUTE),
            Self::Browser => ("Browser", &icons::GLOBE),
            #[cfg(target_os = "macos")]
            Self::Devices => ("iPhone", &PHONE),
            #[cfg(target_os = "macos")]
            Self::Media => ("Media", &MUSIC),
            Self::Advanced => ("Advanced", &SLIDERS),
            Self::Projects => ("Projects", &ROUTE),
            Self::Skills => ("Skills", &BOOK),
            Self::Privacy => ("Privacy", &icons::SHIELD),
            Self::Profile => ("Profile", &CHART),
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
    #[cfg(target_os = "macos")]
    Remote(haste_core::remote::Control),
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
    RefreshHistory,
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
    /// Newest first, like history. Statistics contain only time and word count.
    pub(crate) dictations: Vec<(u64, u64)>,
    pub(crate) dictated: Vec<DictationEntry>,
    /// History shows dictated text instead of tasks.
    pub(crate) show_dictated: bool,
    selected_dictation: Option<String>,
    pub(crate) tasks: Vec<haste_core::overlay::TaskView>,
    pub(crate) paused: bool,
    pub(crate) activity: &'static str,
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
    #[cfg(target_os = "macos")]
    remote: haste_core::remote::Status,
    #[cfg(target_os = "macos")]
    code_confirmed: bool,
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
    search: TextEdit,
    clear_pending: bool,
}

impl SettingsState {
    pub fn new(settings: Settings, history: Vec<HistoryEntry>, actions: UiActions) -> Self {
        let preview = std::env::var_os("HASTE_PREVIEW").is_some();
        Self {
            tab: Tab::Home,
            dictations: Vec::new(),
            dictated: Vec::new(),
            show_dictated: false,
            selected_dictation: None,
            tasks: Vec::new(),
            paused: false,
            activity: "",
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
            #[cfg(target_os = "macos")]
            remote: Default::default(),
            #[cfg(target_os = "macos")]
            code_confirmed: false,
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
        }
        if self.tab == Tab::Profile && tab != Tab::Profile {
            self.system.forget();
        }
        self.tab = tab;
        self.menu = None;
        self.clear_pending = false;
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
            Tab::Home | Tab::History => self.emit(UiAction::RefreshHistory),
            Tab::Profile => self.request_system(),
            Tab::Skills => self.library.refresh(),
            _ => {}
        }
    }

    fn open_history(&mut self, dictated: bool) {
        self.show_dictated = dictated;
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
    app.update(move |s, tx| match page {
        SettingsPage::General => s.navigate(Tab::General),
        SettingsPage::History => s.navigate(Tab::History),
        SettingsPage::Microphone => {
            s.navigate(Tab::Voice);
            tx.scroll_into_view("mic-trigger");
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
        return rune_kit::root(pages::onboarding(s, p, brand), layer);
    }
    let title = s.tab.presentation().0;
    let mut header = row().key("header").h(76.0).px(32.0).gap(10.0).center_y();
    if let Some(parent) = s.tab.parent() {
        header = header
            .child(p.button(parent.presentation().0, move |s| s.navigate(parent)))
            .child(icon(&NEXT, 14.0).color(k.c.icon_muted).a11y_hidden());
    }
    header = header.child(
        text(title)
            .role("heading")
            .font(TextStyle::new(20.0, 640.0).lh(28.0))
            .color(k.c.text_base),
    );
    if s.tab == Tab::Home {
        header = header
            .child(spacer())
            .child(p.button("Settings", |s| s.navigate(Tab::General)));
    } else if s.tab == Tab::General {
        header = header
            .child(spacer())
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
    let mut panel = col()
        .key("panel")
        .role("main")
        .grow(1.0)
        .min_w(0.0)
        .fill(k.c.bg_base)
        .child(header);
    if let Some(note) = &s.notice {
        panel = panel.child(p.notice(note));
    }
    let body = match s.tab {
        Tab::Home => home::page(s, p),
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
        #[cfg(target_os = "macos")]
        Tab::Devices => devices::page(s, p),
        Tab::Skills => skills::page(s, p),
        Tab::Profile => data::profile(s, p),
        Tab::Appearance => pages::appearance(s, p, &mut layer),
        Tab::Intelligence => pages::models(s, p, &mut layer),
        Tab::Privacy => pages::safety(s, p, &mut layer),
        Tab::History => pages::history(s, p),
    };
    let window = row()
        .w_full()
        .h_full()
        .fill(k.c.bg_deep)
        .child(sidebar(s, k, cx, brand))
        .child(panel.child(body));
    rune_kit::root(window, layer)
}

fn wordmark(s: &SettingsState, k: &Kit, reduced: bool) -> El {
    let letters = crate::icons::wordmark_pixels();
    let (w, h) = letters.size();
    let width = match (s.settings.first_run_complete, *crate::DEV) {
        (false, _) => 152.0,
        (true, true) => 90.0,
        (true, false) => 116.0,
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
    let brand = row()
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
        })
        .child(
            el().size(side, side)
                .pixels(&hare_active_pixels())
                .a11y_hidden(),
        )
        .child(typeface);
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

fn sidebar(s: &SettingsState, k: &Kit, cx: &Cx<SettingsState>, brand: El) -> El {
    let compact = cx.window_size().1 < 650.0;
    // Balance the mark between the macOS window buttons and Home.
    let (top, below) = match (cx.titlebar_inset() > 0.0, compact) {
        (true, false) => (34.0, 7.0),
        (true, true) => (28.0, 4.0),
        (false, false) => (20.0, 21.0),
        (false, true) => (12.0, 10.0),
    };
    let mut side = col()
        .key("sidebar")
        .w(206.0)
        .h_full()
        .px(14.0)
        .pt(top)
        .pb(if compact { 12.0 } else { 16.0 })
        .gap(if compact { 2.0 } else { 4.0 })
        .child(row().px(4.0).pb(below).child(brand));
    let mut current = s.tab;
    while let Some(parent) = current.parent() {
        current = parent;
    }
    for &tab in Tab::SIDEBAR {
        if tab == Tab::General {
            side = side.child(
                text("Settings")
                    .role("heading")
                    .font(TextStyle::new(12.0, 560.0).lh(16.0))
                    .color(k.c.text_faint)
                    .px(10.0)
                    .pt(if compact { 8.0 } else { 14.0 }),
            );
        } else if tab == Tab::Profile {
            side = side.child(spacer()).child(
                el().h(1.0)
                    .ml(8.0)
                    .mr(8.0)
                    .fill(k.c.border_muted)
                    .a11y_hidden(),
            );
        }
        let (title, glyph) = tab.presentation();
        let selected = current == tab;
        let mut item = row()
            .key(title)
            .label(title)
            .role("button")
            .focusable(true)
            .focus_ring(1.5, 1.0, k.c.border_focus)
            .h(if compact { 32.0 } else { 36.0 })
            .px(10.0)
            .gap(10.0)
            .center_y()
            .radius(8.0)
            .hover(k.c.hover)
            .press(k.c.pressed)
            .on_press(move |s: &mut SettingsState, _: &mut Tx| s.navigate(tab))
            .child(
                icon(glyph, 16.0)
                    .color(if selected {
                        k.c.icon_accent
                    } else {
                        k.c.icon_muted
                    })
                    .a11y_hidden(),
            )
            .child(
                text(title)
                    .font(TextStyle::new(13.5, if selected { 580.0 } else { 465.0 }))
                    .color(if selected {
                        k.c.text_accent
                    } else {
                        k.c.text_muted
                    }),
            );
        if selected {
            item = item.fill(k.c.bg_accent.alpha(0.18));
        }
        side = side.child(item);
    }
    side.child(
        row()
            .center_y()
            .px(6.0)
            .child(
                text(concat!("v", env!("CARGO_PKG_VERSION")))
                    .font(k.ty.text_xsmall)
                    .color(k.c.text_faint),
            )
            .child(spacer())
            .child(
                row()
                    .key("quit")
                    .role("button")
                    .focusable(true)
                    .label(app_label!("Quit "))
                    .radius(k.radius.sm)
                    .px(6.0)
                    .h(26.0)
                    .gap(6.0)
                    .center_y()
                    .hover(k.c.hover)
                    .press(k.c.pressed)
                    .focus_ring(1.5, 1.0, k.c.border_focus)
                    .on_press(|_: &mut SettingsState, tx: &mut Tx| tx.quit())
                    .child(icon(&POWER, 14.0).color(k.c.icon_muted))
                    .child(
                        text(app_label!("Quit "))
                            .font(k.ty.text_xsmall)
                            .color(k.c.text_muted),
                    ),
            ),
    )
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
        assert!(matches!(received.try_recv(), Ok(UiAction::RefreshHistory)));

        show_page(&handle, SettingsPage::General).unwrap();
        rt.frame(0.0);
        assert!(rt.find("Talk shortcut").is_some());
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
        rt.click("General");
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
    fn home_opens_the_chosen_run_even_after_a_search_and_newer_dictation() {
        let (send, received) = std::sync::mpsc::channel();
        let run = |id: &str, timestamp_unix_ms| HistoryEntry {
            id: id.into(),
            timestamp_unix_ms,
            transcript: format!("Open {id}"),
            target_window: String::new(),
            model: String::new(),
            status: "done".into(),
            summary: "Opened".into(),
            duration_ms: 100,
            first_action_ms: None,
            steps: vec![],
            artifacts: Default::default(),
        };
        let mut state = SettingsState::new(
            Settings {
                first_run_complete: true,
                ..Default::default()
            },
            vec![run("editor", 300), run("browser", 100)],
            UiActions {
                dispatch: Arc::new(move |action| send.send(action).unwrap()),
            },
        );
        state.dictations = vec![(200, 8)];
        state.search = TextEdit::new("editor");
        state.paused = true;
        state.preview = true;
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_SIZE,
            Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click_by_role("button", app_label!("Resume "));
        assert!(matches!(
            received.try_recv(),
            Ok(UiAction::PauseVoice(false))
        ));
        let dictation = rt.find("dictation-200").unwrap().1;
        assert!(rt.find("editor").unwrap().1 < dictation);
        assert!(dictation < rt.find("browser").unwrap().1);
        rt.update(|s, _| s.show_dictated = true);
        rt.frame(0.0);
        rt.click_by_role("button", "Open browser");
        assert_eq!(rt.state.selected_history_id.as_deref(), Some("browser"));
        assert!(rt.state.search.text.is_empty());
        assert!(rt.find("Search history").is_some());
        assert!(matches!(received.try_recv(), Ok(UiAction::RefreshHistory)));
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
        assert!(rt.find("new").is_none());
        rt.click_by_role("radio", "Dictation");
        rt.frame(0.0);
        assert!(rt.find("new").is_some());
        rt.click_by_role("button", "Lost words");
        rt.frame(0.0);
        rt.click_by_role("button", "Delete");
        assert!(matches!(received.try_recv(), Ok(UiAction::DeleteDictation(id)) if id == "old"));
        rt.click_by_role("button", "Clear dictation");
        rt.frame(0.0);
        assert!(received.try_recv().is_err());
        rt.click_by_role("button", "Delete all");
        assert!(matches!(received.try_recv(), Ok(UiAction::ClearDictations)));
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
    fn command_recorder_rejects_conflicts_and_saves_independently_of_wake_word() {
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
        assert!(!cfg.wake_word);
        rt.click("Wake word");
        let cfg = saved();
        assert!(cfg.wake_word);
        assert_eq!(cfg.command_hotkey, "ctrl+shift+j");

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
        rt.click("General");
        rt.click("Talk shortcut");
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
        rt.click("Talk shortcut");
        rt.physical_input(chord(PhysicalKeyCode::KeyJ));
        rt.frame(0.0);
        let UiAction::SaveSettings(cfg) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(cfg.talk_hotkey, "ctrl+alt+j");
        rt.click("Talk shortcut");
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
        rt.click("Appearance");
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
        rt.click("Show agent cursor");
        assert!(rt.state.settings.pill.pinned);
        assert!(!rt.state.settings.pill.show_cursor);
        rt.click("Privacy");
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
