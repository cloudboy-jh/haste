use super::*;
use haste_core::integrations::browser::Status;
use rune_kit::SegmentedControl;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Setup {
    #[default]
    Start,
    Install,
    Pair,
    #[cfg(windows)]
    Debugging,
}

impl SettingsState {
    pub(crate) fn snapshot_connections(&mut self) {
        match self.tab {
            #[cfg(target_os = "macos")]
            Tab::Media => {
                self.media = [
                    Access::Ready("Spotify is connected.".into()),
                    Access::Unavailable("Choose Request access to allow playback controls.".into()),
                ];
            }
            #[cfg(target_os = "macos")]
            Tab::Browser => {
                self.settings.browser_access = true;
                self.automation = Access::Ready("Connected via macOS Automation".into());
            }
            #[cfg(not(target_os = "macos"))]
            Tab::Connections | Tab::Browser => {
                self.settings.browser_access = true;
                self.finish_browser(Ok(if self.tab == Tab::Browser {
                    Status::NotPaired
                } else {
                    Status::Tabs
                }));
            }
            _ => {}
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn refresh_media(&mut self) {
        for player in Player::ALL {
            self.read_access(player, false);
        }
    }

    pub(crate) fn check_extension(&mut self) {
        #[cfg(target_os = "macos")]
        if !self.background_tabs {
            return;
        }
        if !self.preview
            && self.settings.browser_access
            && !self.settings.is_excluded(&self.settings.browser)
        {
            self.browser(BrowserAction::Check);
        }
    }

    #[cfg(target_os = "macos")]
    fn connect_browser(&mut self) {
        if self.preview || self.settings.is_excluded(&self.settings.browser) {
            return;
        }
        if !self.settings.browser_access {
            self.set_browser_access(true);
        }
        self.read_automation(true);
    }

    #[cfg(target_os = "macos")]
    pub(super) fn read_automation(&mut self, prompt: bool) {
        if self.preview
            || !self.settings.browser_access
            || self.settings.is_excluded(&self.settings.browser)
            || matches!(self.automation, Access::Checking)
        {
            return;
        }
        self.automation = Access::Checking;
        self.emit(UiAction::BrowserAutomation {
            browser: self.settings.browser.clone(),
            prompt,
        });
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn finish_automation(
        &mut self,
        browser: &str,
        result: Option<haste_core::error::Result<()>>,
    ) {
        if self.settings.browser != browser || !self.settings.browser_access {
            return;
        }
        self.automation = match result {
            Some(Ok(())) => Access::Ready("Connected via macOS Automation".into()),
            Some(Err(error)) => Access::Unavailable(crate::error_text(error)),
            None => Access::Unavailable("Access check interrupted. Try again.".into()),
        };
    }

    fn set_browser_access(&mut self, allowed: bool) {
        #[cfg(target_os = "macos")]
        {
            self.automation = Access::Unchecked;
            self.background_tabs = false;
        }
        self.browser_setup = Setup::Start;
        self.browser_status = None;
        self.extension_id = TextEdit::new("");
        self.settings.browser_access = allowed;
        self.save();
        #[cfg(not(target_os = "macos"))]
        if allowed {
            self.check_extension();
        }
    }

    pub(crate) fn finish_browser(&mut self, result: haste_core::error::Result<Status>) {
        if matches!(
            result,
            Ok(Status::Tabs | Status::Debugging | Status::NeedsAttention(_))
        ) {
            self.browser_setup = Setup::Start;
            self.extension_id = TextEdit::new("");
        }
        self.browser_status = Some(result);
    }

    #[cfg(not(target_os = "macos"))]
    fn browser_summary(&self) -> (&'static str, &'static str) {
        if self.settings.is_excluded(&self.settings.browser) {
            return ("Excluded in Privacy & permissions", "Review");
        }
        if !self.settings.browser_access {
            return ("Not connected", "Connect");
        }
        match self.browser_status {
            _ if self.browser_busy => ("Checking…", "Manage"),
            Some(Ok(Status::Tabs | Status::Debugging)) => ("Connected", "Manage"),
            Some(Ok(Status::NeedsAttention(_)) | Err(_)) => ("Needs attention", "Review"),
            _ => ("Not connected", "Connect"),
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn page(s: &SettingsState, p: Paint) -> El {
    let (detail, action) = s.browser_summary();
    let (name, glyph) = if s.settings.browser == "chrome" {
        ("Chrome", &CHROME)
    } else {
        ("Brave", &BRAVE)
    };
    p.page("connections").child(p.section(
        "Brave & Chrome",
        p.surface("browser-summary").child(p.item(
            glyph,
            name,
            detail,
            p.button(action, |s| s.navigate(Tab::Browser)),
        )),
    ))
}

#[cfg(target_os = "macos")]
pub(super) fn media(s: &SettingsState, p: Paint) -> El {
    p.page("media")
        .child(p.caption("Open the player and choose Request access here. macOS adds each player to Automation when Haste asks."))
        .child(p.section(
            "Playback controls",
            p.group("players", Player::ALL.map(|player| player.row(s, p))),
        ))
}

pub(super) fn browser(s: &SettingsState, p: Paint) -> El {
    let cfg = &s.settings;
    let chrome = cfg.browser == "chrome";
    let picker = SegmentedControl::new(&["Brave", "Chrome"], Some(usize::from(chrome)))
        .label("Preferred browser")
        .icons(&[Some(&BRAVE), Some(&CHROME)])
        .icon_size(15.0)
        .width(Some(220.0))
        .on_pick(|s: &mut SettingsState, index, _| {
            let name = if index == 0 { "brave" } else { "chrome" };
            if s.settings.browser != name {
                s.settings.browser = name.into();
                s.set_browser_access(false);
            }
        })
        .build(p.k);
    let preferred = p.item(
        &icons::GLOBE,
        "Preferred browser",
        "Changing browsers turns tab access off.",
        picker,
    );
    let excluded = cfg.is_excluded(&cfg.browser);
    #[cfg(target_os = "macos")]
    let page = p.page("browser").child(p.caption(
        "Dictation needs no browser setup. Click a text field and speak to type without sending.",
    ));
    #[cfg(not(target_os = "macos"))]
    let page = p.page("browser");
    let access = if excluded && !cfg.browser_access {
        p.item(
            &icons::SHIELD,
            "Browser excluded",
            "Review your excluded apps before connecting.",
            p.button("Review privacy", |s| s.navigate(Tab::Privacy)),
        )
    } else {
        #[cfg(target_os = "macos")]
        {
            automation(s, p, excluded)
        }
        #[cfg(not(target_os = "macos"))]
        {
            p.action_switch(
                &icons::LOCK,
                "Allow tab control",
                "Let Haste read and manage tabs in the profile you connect.",
                cfg.browser_access,
                |s| s.set_browser_access(!s.settings.browser_access),
            )
        }
    };
    let page = page.child(p.group("profile", [preferred, access]));
    if !cfg.browser_access || (cfg!(target_os = "macos") && excluded) {
        return page;
    }
    #[cfg(not(target_os = "macos"))]
    if excluded {
        return page
            .child(p.caption("Access is blocked by your excluded apps in Privacy & permissions."));
    }
    #[cfg(target_os = "macos")]
    let page = {
        let page = page
            .child(p.section(
                "Grok and ChatGPT commands",
                col().gap(6.0)
                    .child(p.caption("For these commands only, turn on View → Developer → Allow JavaScript from Apple Events in your browser. Other apps with Automation access can then run scripts on your pages."))
                    .child(p.caption("Sending or clearing a draft needs approval. For iPhone requests, also allow Desktop intelligence in iPhone settings on this Mac.")),
            ))
            .child(p.section(
                "Advanced",
                p.surface("background-tabs").child(p.item(
                    &icons::CUBE,
                    "Background tabs",
                    "Optional: Haste Tabs opens new tabs without selecting them. You don’t need it to find tabs or use Grok or ChatGPT.",
                    p.button(if s.background_tabs { "Hide" } else { "Show" }, |s| {
                        s.background_tabs ^= true;
                        if s.background_tabs {
                            s.check_extension();
                        }
                    }),
                )),
            ));
        if !s.background_tabs {
            return page;
        }
        page
    };
    if s.browser_busy {
        let checking = if cfg!(target_os = "macos") {
            "Checking Haste Tabs…"
        } else {
            "Checking connection…"
        };
        return page.child(p.caption(checking).role("status"));
    }
    let mut page = page;
    let mut install = true;
    if let Some(result) = &s.browser_status {
        let (title, detail) = match result {
            Ok(Status::Tabs) => ("Haste Tabs connected", "The extension is ready."),
            Ok(Status::Debugging) => ("Connected", "Using the approved browser session."),
            Ok(Status::NotPaired) => (
                "Haste Tabs not paired",
                "Set up the extension in one profile.",
            ),
            Ok(Status::NeedsAttention(detail)) => ("Check Haste Tabs", *detail),
            #[cfg(target_os = "macos")]
            Err(e) => ("Couldn’t connect to Haste Tabs", e.message.as_str()),
            #[cfg(not(target_os = "macos"))]
            Err(e) => ("Couldn’t connect", e.message.as_str()),
        };
        install = matches!(result, Ok(Status::NotPaired) | Err(_));
        page = page.child(
            p.surface("browser-status").child(
                p.item(
                    &ROUTE,
                    title,
                    detail,
                    p.button("Refresh", SettingsState::check_extension),
                )
                .role("status"),
            ),
        );
    }
    let page = match s.browser_setup {
        Setup::Start if !install => page.child(row().child(p.button("Set up again", |s| {
            s.browser_setup = Setup::Install;
        }))),
        Setup::Start | Setup::Install => page.child(install_guide(p, chrome)),
        Setup::Pair => page.child(pair(s, p)),
        #[cfg(windows)]
        Setup::Debugging => {
            let url = if chrome {
                "chrome://inspect/#remote-debugging"
            } else {
                "brave://inspect/#remote-debugging"
            };
            return page.child(p.section("Advanced", p.surface("debugging").child(p.item(
                &ROUTE,
                "Use remote debugging instead",
                &format!("Enable remote debugging at {url}, then connect and approve in your browser."),
                p.button("Connect", |s| s.browser(BrowserAction::Connect)),
            )))).child(row().child(p.button("Use Haste Tabs", |s| s.browser_setup = Setup::Install)));
        }
    };
    #[cfg(windows)]
    let page =
        page.child(row().child(p.button("Advanced", |s| s.browser_setup = Setup::Debugging)));
    page
}

#[cfg(target_os = "macos")]
fn automation(s: &SettingsState, p: Paint, excluded: bool) -> El {
    if !s.settings.browser_access {
        return p.item(
            &icons::LOCK,
            "Not connected",
            "Open the browser and click Connect. macOS will ask to let Haste read and control normal tabs across profiles.",
            p.button("Connect", SettingsState::connect_browser),
        );
    }
    let (title, detail, action) = match &s.automation {
        _ if excluded => (
            "Browser excluded",
            "Review your excluded apps in Privacy & permissions.",
            p.button("Review privacy", |s| s.navigate(Tab::Privacy)),
        ),
        Access::Unchecked => (
            "Automation not checked",
            "Check access to this browser.",
            p.button("Check again", |s| s.read_automation(false)),
        ),
        Access::Checking => ("Checking macOS Automation…", "", el()),
        Access::Ready(message) => (
            message.as_str(),
            "Haste can read and control normal tabs across profiles.",
            p.button("Check again", |s| s.read_automation(false)),
        ),
        Access::Unavailable(message) => (
            "macOS Automation unavailable",
            message.as_str(),
            p.button("Connect", SettingsState::connect_browser),
        ),
    };
    let off = if !excluded && matches!(s.automation, Access::Ready(_)) {
        "Disconnect"
    } else {
        "Turn off"
    };
    let controls = row()
        .gap(8.0)
        .center_y()
        .child(action)
        .child(p.button(off, |s| s.set_browser_access(false)));
    p.item(&icons::LOCK, title, detail, controls).role("status")
}

fn install_guide(p: Paint, chrome: bool) -> El {
    let url = if chrome {
        "chrome://extensions"
    } else {
        "brave://extensions"
    };
    p.section(
        "Set up Haste Tabs",
        p.group(
            "setup",
            [
                p.item(
                    &icons::CUBE,
                    "1. Get the extension",
                    "Download the tabs-extension.zip file from Releases. Unzip it somewhere you’ll keep it.",
                    p.button("Open releases", |s| {
                        if !s.preview {
                            if let Err(e) = haste_core::auth::open_browser("https://github.com/cloudboy-jh/haste/releases") {
                                s.notice = Some(e.message);
                            }
                        }
                    }),
                ),
                p.item(
                    &icons::GLOBE,
                    "2. Add it to your browser",
                    &format!("Open {url} in your profile. Turn on Developer mode, choose Load unpacked and select the unzipped folder."),
                    p.button("Continue", |s| s.browser_setup = Setup::Pair),
                ),
            ],
        ),
    )
}

fn pair(s: &SettingsState, p: Paint) -> El {
    p.section(
        "3. Pair this profile",
        p.surface("pair").padding(16.0).gap(10.0)
            .child(p.caption("Copy the ID under Haste Tabs on the Extensions page. Only pair an extension you installed from Haste’s release."))
            .child(row().center_y().gap(8.0)
                .child(p.field("Extension ID", &s.extension_id, |s| &mut s.extension_id).grow(1.0).min_w(0.0))
                .child(p.button("Back", |s| s.browser_setup = Setup::Install))
                .child(p.button("Pair extension", |s| {
                    s.browser(BrowserAction::Pair(s.extension_id.text.trim().to_owned()));
                }))),
    )
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Player {
    Spotify,
    Music,
}

#[cfg(target_os = "macos")]
#[derive(Default)]
pub(super) enum Access {
    #[default]
    Unchecked,
    Checking,
    Ready(String),
    Unavailable(String),
}

#[cfg(target_os = "macos")]
impl SettingsState {
    fn read_access(&mut self, player: Player, prompt: bool) {
        let access = &mut self.media[player as usize];
        if !self.preview && !matches!(access, Access::Checking) {
            *access = Access::Checking;
            self.emit(UiAction::MediaAccess { player, prompt });
        }
    }
}

#[cfg(target_os = "macos")]
impl Player {
    const ALL: [Self; 2] = [Self::Spotify, Self::Music];

    fn name(self) -> &'static str {
        match self {
            Self::Spotify => "Spotify",
            Self::Music => "Apple Music",
        }
    }

    pub(crate) fn check_access(
        self,
        prompt: bool,
        app: rune::AppHandle<SettingsState>,
        activity: Option<tokio::sync::mpsc::Sender<()>>,
    ) {
        background(
            app,
            activity,
            move || haste_core::actions::media_access(self.name(), prompt),
            move |s, result| {
                s.media[self as usize] = match result {
                    Some(Ok(message)) => Access::Ready(message),
                    Some(Err(error)) => Access::Unavailable(error.message),
                    None => Access::Unavailable("Access check interrupted. Try again.".into()),
                };
            },
        );
    }

    fn row(self, s: &SettingsState, p: Paint) -> El {
        let glyph = match self {
            Self::Spotify => &SPOTIFY,
            Self::Music => &MUSIC,
        };
        let (detail, control) = match &s.media[self as usize] {
            Access::Unchecked => ("Access not checked", el()),
            Access::Checking => ("Checking access…", el()),
            Access::Ready(message) => (
                message.as_str(),
                p.button("Refresh", move |s| s.read_access(self, false))
                    .label(format!("Refresh {}", self.name())),
            ),
            Access::Unavailable(message) => (
                message.as_str(),
                p.button("Request access", move |s| s.read_access(self, true))
                    .label(format!("Request access for {}", self.name())),
            ),
        };
        p.item(glyph, self.name(), detail, control).role("status")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};
    use std::sync::mpsc;

    fn window(tab: Tab) -> (Runtime<SettingsState>, mpsc::Receiver<UiAction>) {
        let (tx, rx) = mpsc::channel();
        let mut state = SettingsState::new(
            Settings {
                first_run_complete: true,
                ..Settings::default()
            },
            vec![],
            UiActions {
                dispatch: Arc::new(move |action| tx.send(action).unwrap()),
            },
        );
        state.preview = false;
        state.tab = tab;
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_SIZE,
            Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        (rt, rx)
    }

    #[test]
    fn disabling_tab_access_clears_the_pairing_form_and_new_access_checks_first() {
        let (mut rt, rx) = window(Tab::Privacy);
        #[cfg(not(target_os = "macos"))]
        {
            rt.click("Connections");
            rt.click_by_role("button", "Connect");
            rt.click("Allow tab control");
        }
        #[cfg(target_os = "macos")]
        {
            rt.click_by_role("button", "Devices");
            rt.click_by_role("button", "Browser");
            assert!(rx.try_recv().is_err());
            rt.click_by_role("button", "Connect");
        }
        assert!(matches!(rx.try_recv(), Ok(UiAction::SaveSettings(cfg)) if cfg.browser_access));
        #[cfg(target_os = "macos")]
        {
            assert!(matches!(
                rx.try_recv(),
                Ok(UiAction::BrowserAutomation { prompt: true, .. })
            ));
            rt.update(|s, _| s.automation = Access::Ready("Connected via macOS Automation".into()));
            rt.frame(0.0);
            assert!(rt.find("Continue").is_none());
            assert!(rx.try_recv().is_err());
            rt.click_by_role("button", "Show");
        }
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Browser(_, BrowserAction::Check))
        ));
        rt.update(|s, _| {
            s.browser_busy = false;
            s.finish_browser(Ok(Status::NotPaired));
        });
        rt.frame(0.0);
        assert!(rt.find("Extension ID").is_none());
        #[cfg(target_os = "macos")]
        {
            rt.update(|_, tx| tx.scroll_into_view("setup"));
            rt.frame(0.0);
        }
        rt.click_by_role("button", "Continue");
        assert!(rt.find("Extension ID").is_some());
        rt.update(|s, tx| {
            s.extension_id = TextEdit::new("abcdefghijklmnopabcdefghijklmnop");
            tx.scroll_into_view("profile");
        });
        rt.frame(0.0);
        #[cfg(target_os = "macos")]
        rt.click_by_role("button", "Disconnect");
        #[cfg(not(target_os = "macos"))]
        rt.click("Allow tab control");
        assert!(matches!(rx.try_recv(), Ok(UiAction::SaveSettings(cfg)) if !cfg.browser_access));
        assert!(rt.state.extension_id.text.is_empty());
        assert!(rt.find("Extension ID").is_none());
        assert!(rx.try_recv().is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn saved_access_checks_automation_without_prompting_or_contacting_the_extension() {
        let (mut rt, rx) = window(Tab::Privacy);
        rt.update(|s, _| s.settings.browser_access = true);
        rt.frame(0.0);
        rt.click_by_role("button", "Devices");
        rt.click_by_role("button", "Browser");
        let target = rt.state.settings.browser.clone();
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::BrowserAutomation { browser, prompt: false }) if browser == target
        ));
        assert!(rx.try_recv().is_err());
        rt.update(|s, _| {
            s.automation = Access::Unavailable("Permission required".into());
        });
        rt.frame(0.0);
        rt.click_by_role("button", "Connect");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::BrowserAutomation { browser, prompt: true }) if browser == target
        ));
        rt.update(move |s, _| s.finish_automation(&target, Some(Ok(()))));
        rt.frame(0.0);
        assert!(rt.find("Connect").is_none());
        rt.click_by_role("button", "Check again");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::BrowserAutomation { prompt: false, .. })
        ));
        rt.update(|s, _| {
            s.settings.excluded_apps.push(s.settings.browser.clone());
            s.automation = Access::Unchecked;
            s.navigate(Tab::Browser);
        });
        rt.frame(0.0);
        assert!(rt.find("Connect").is_none());
        assert!(rx.try_recv().is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn preview_never_checks_automation_or_the_clipboard() {
        let (mut rt, rx) = window(Tab::Browser);
        rt.update(|s, _| {
            s.preview = true;
            s.settings.browser_access = true;
            s.navigate(Tab::Browser);
            s.navigate(Tab::Voice);
        });
        rt.frame(0.0);
        assert!(rt.find("Allow clipboard access").is_none());
        assert!(rx.try_recv().is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_the_selected_player_can_request_permission() {
        let (mut rt, rx) = window(Tab::Privacy);
        rt.click_by_role("button", "Devices");
        rt.click_by_role("button", "Media");
        for expected in Player::ALL {
            assert!(matches!(
                rx.try_recv(),
                Ok(UiAction::MediaAccess { player, prompt: false }) if player == expected
            ));
        }
        rt.update(|s, _| {
            s.media = Player::ALL.map(|_| Access::Unavailable("Access required".into()));
        });
        rt.frame(0.0);
        rt.frame(0.1);
        rt.click_by_role("button", "Request access for Apple Music");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::MediaAccess {
                player: Player::Music,
                prompt: true
            })
        ));
        assert!(rx.try_recv().is_err());
    }
}
