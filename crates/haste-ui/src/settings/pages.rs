use super::*;
use haste_core::auth::{chatgpt::MANAGE_USAGE_URL, open_browser};
use haste_core::hotkey::shortcut_label;
use haste_core::storage::{ApprovalPolicy, ListeningStyle, ProviderKind};
#[cfg(target_os = "macos")]
use haste_core::platform::macos::{self, MicrophoneStatus};
use rune::ScrollSpec;
use rune_kit::{Button, ButtonVariant, SegmentedControl, Select, SelectOption};

fn shortcut_hint(cfg: &Settings) -> String {
    let primary = shortcut_label(&cfg.talk_hotkey);
    let dictate = shortcut_label(&cfg.dictation_hotkey);
    let gesture = if cfg.tap_to_talk { "Tap" } else { "Hold" };
    match cfg.activation_behavior {
        ActivationBehavior::CommandFirst => {
            format!("{gesture} {primary} for commands or {dictate} to dictate.")
        }
        ActivationBehavior::Smart => {
            format!("{gesture} {primary} for Smart routing or {dictate} to dictate.")
        }
    }
}

enum Voice<'a> {
    Paused,
    Active(&'static str),
    Preview,
    Permissions,
    Shortcut(&'a str),
    Checking,
    Unavailable(&'a str),
    Setup,
    Ready,
}

impl Voice<'_> {
    fn label(&self) -> &'static str {
        match self {
            Self::Paused => "Paused",
            Self::Active(activity) => activity,
            Self::Preview => "Preview mode",
            Self::Permissions => "Permissions needed",
            Self::Shortcut(_) => "Shortcut unavailable",
            Self::Checking => "Checking voice…",
            Self::Unavailable(_) => "Voice unavailable",
            Self::Setup => "Set up voice",
            Self::Ready => "Ready",
        }
    }
}

impl SettingsState {
    pub(crate) fn needs_permissions(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            !self.preview && !self.grants().ready()
        }
        #[cfg(windows)]
        {
            !self.preview && self.desktop.as_ref().is_some_and(|d| d.microphone_denied)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            false
        }
    }

    fn voice(&self) -> Voice<'_> {
        if self.paused {
            Voice::Paused
        } else if !self.activity.is_empty() {
            Voice::Active(self.activity)
        } else if self.preview {
            Voice::Preview
        } else if self.needs_permissions() {
            Voice::Permissions
        } else if let Some(error) = &self.hotkey_error {
            Voice::Shortcut(error)
        } else if self.speech_checking {
            Voice::Checking
        } else if let Some(error) = &self.speech_error {
            Voice::Unavailable(error)
        } else if !self.speech_model.installed {
            Voice::Setup
        } else {
            Voice::Ready
        }
    }

    pub(crate) fn voice_status(&self) -> &'static str {
        self.voice().label()
    }
}

pub(super) fn voice_card(s: &SettingsState, p: Paint) -> El {
    let k = p.k;
    let home = s.tab == Tab::Home;
    let voice = s.voice();
    let mut status = voice.label();
    let hint;
    let (message, action, color) = match voice {
        Voice::Paused => (
            "Voice shortcuts are off. Existing tasks can keep running.",
            p.button("Resume Haste", |s| s.pause_voice(false)),
            k.c.text_muted,
        ),
        Voice::Active(_) => ("Haste Voice", el(), k.c.text_accent),
        Voice::Preview => (
            "Try the pill and cursor without recording or running a task.",
            p.button("Appearance", |s| s.navigate(Tab::Appearance)),
            k.c.text_accent,
        ),
        #[cfg(windows)]
        Voice::Permissions => (
            "Allow microphone access for desktop apps in Windows Settings.",
            p.button("Review", |_| crate::tray::windows::open_microphone_settings()),
            k.c.text_accent,
        ),
        #[cfg(not(windows))]
        Voice::Permissions => (
            "Allow shortcuts and microphone access to talk to Haste.",
            review_shortcuts(p, home),
            k.c.text_accent,
        ),
        Voice::Shortcut(error) => (error, review_shortcuts(p, home), k.c.danger.fg),
        Voice::Checking => {
            let detail = if let Some(progress) = s.download_progress {
                hint = format!("Downloading speech model · {:.0}%", progress * 100.0);
                hint.as_str()
            } else {
                "Checking local speech models…"
            };
            (detail, el(), k.c.text_muted)
        }
        Voice::Unavailable(error) => (
            error,
            p.button("Review", |s| s.navigate(Tab::Dictation)),
            k.c.danger.fg,
        ),
        Voice::Setup => (
            "Locate an existing model or download one for offline use.",
            p.button("Set up voice", |s| s.navigate(Tab::Dictation)),
            k.c.text_accent,
        ),
        Voice::Ready if !home && !s.signed_in() && !s.openrouter_configured => {
            status = "Local commands ready";
            (
                "Connect a model for tasks that need reasoning.",
                p.button("Connect", |s| s.navigate(Tab::Model)),
                k.c.text_muted,
            )
        }
        Voice::Ready => {
            hint = shortcut_hint(&s.settings);
            let action = if home {
                p.button("Pause Haste", |s| s.pause_voice(true))
            } else {
                el()
            };
            (hint.as_str(), action, p.success())
        }
    };
    let lead = if home {
        el().size(42.0, 42.0)
            .radius(12.0)
            .fill(color.alpha(0.12))
            .center()
            .child(icon(&SPEECH, 24.0).color(color))
    } else {
        el().size(8.0, 8.0).radius(4.0).fill(color)
    };
    p.row(lead.a11y_hidden(), status, message, action)
        .key("status")
        .role("status")
        .min_h(if home { 84.0 } else { 68.0 })
        .fill(k.c.layer_02)
        .radius(12.0)
}

fn review_shortcuts(p: Paint, home: bool) -> El {
    if home {
        p.button("Review", |s| s.navigate(Tab::General))
    } else {
        el()
    }
}

pub(super) fn general(s: &SettingsState, p: Paint, layer: &mut Vec<El>) -> El {
    let k = p.k;
    let mode = SegmentedControl::new(&["Hold", "Tap"], Some(usize::from(s.settings.tap_to_talk)))
        .label("Shortcut mode")
        .width(Some(136.0))
        .on_pick(|s: &mut SettingsState, i, _| {
            s.settings.tap_to_talk = i == 1;
            s.save();
        })
        .build(k);
    let smart = s.settings.activation_behavior == ActivationBehavior::Smart;
    let behavior = p.select(
        s,
        layer,
        "Activation behavior",
        Select::options(
            "activation-behavior",
            [
                SelectOption::new("command_first", "Command first"),
                SelectOption::new("smart", "Smart"),
            ],
        ),
        if smart { "smart" } else { "command_first" },
        |cfg, v| {
            cfg.activation_behavior = if v == "smart" {
                ActivationBehavior::Smart
            } else {
                ActivationBehavior::CommandFirst
            };
        },
    );
    let mut primary = col().child(p.shortcut(s, Binding::Talk));
    if smart || !s.settings.agent_hotkey.is_empty() {
        primary = primary.child(
            col().key("agent-shortcut")
                .child(p.divider())
                .child(p.shortcut(s, Binding::Agent)),
        );
    }
    let activation = p.group(
        "activation",
        [
            p.item(
                &SPEECH,
                "Activation behavior",
                if smart {
                    "Use the focused field to choose between dictation and commands."
                } else {
                    "The primary shortcut always starts a command, even in a text field."
                },
                behavior,
            ),
            primary,
            p.item(
                &HAND,
                "Shortcut mode",
                if s.settings.tap_to_talk {
                    "Tap once to start and again to send."
                } else {
                    "Release to send. Double-tap to talk hands-free."
                },
                mode,
            ),
            p.shortcut(s, Binding::Dictate),
            p.shortcut(s, Binding::Paste),
            p.shortcut(s, Binding::Stop),
        ],
    );
    let desktop = if std::env::var_os("HASTE_INSTANCE").is_some() {
        p.caption("Launch at login is managed by the installed app.")
    } else {
        p.group(
            "startup",
            [p.switch(
                &POWER,
                "Launch at login",
                "",
                s.settings.launch_at_startup,
                |cfg| cfg.launch_at_startup ^= true,
            )],
        )
    };
    let page = p.page("general").child(voice_card(s, p));
    #[cfg(target_os = "macos")]
    let page = if s.preview { page } else { page.child(mac_permissions(s, p)) };
    page.child(p.section("Shortcuts", activation))
        .child(updates::section(s, p))
        .child(p.section("Startup", desktop))
        .child(data::diagnostics(p))
}

pub(super) fn dictation(s: &SettingsState, p: Paint, layer: &mut Vec<El>) -> El {
    let mics = std::iter::once(SelectOption::new("", "Automatic")).chain(
        s.microphones
            .iter()
            .map(|name| SelectOption::new(name, name)),
    );
    let mic = p.select(
        s,
        layer,
        "Microphone",
        Select::options("mic", mics),
        s.settings.microphone.as_deref().unwrap_or(""),
        |cfg, v| cfg.microphone = (!v.is_empty()).then(|| v.to_owned()),
    );
    let device = p.select(
        s,
        layer,
        "Speech device",
        Select::options(
            "speech-device",
            [
                SelectOption::new("auto", "Automatic"),
                SelectOption::new("cpu", "CPU"),
                SelectOption::new("gpu", "GPU"),
            ],
        ),
        &s.settings.speech_device,
        |cfg, v| cfg.speech_device = v.into(),
    );
    let audio = p.group("audio", [
        p.item(&MIC, "Microphone", "", mic),
        p.switch(&SPEECH, "Use another mic instead of Bluetooth",
            "Automatic uses the only verified wired or built-in mic if the default isn’t safe. Turn this off to use a Bluetooth mic.",
            s.settings.avoid_bluetooth, |cfg| cfg.avoid_bluetooth ^= true),
        microphone::level(s, p),
        p.item(&icons::CUBE, "Speech device", "Automatic can fall back to CPU. GPU requires a supported build and graphics device.", device),
    ]);
    let mode = p.select(
        s,
        layer,
        "Dictation style",
        Select::options(
            "dictation-style",
            [
                SelectOption::new("raw", "Raw"),
                SelectOption::new("smart", "Smart"),
                SelectOption::new("polished", "Polished"),
            ],
        ),
        &s.settings.dictation_mode,
        |cfg, v| cfg.dictation_mode = v.into(),
    );
    let detail = match s.settings.dictation_mode.as_str() {
        "raw" => "Use the transcript as heard, without vocabulary replacements.",
        "polished" if s.settings.local_model.is_empty() => "Apply Smart rules and local cleanup. Add an Ollama model in Intelligence for extra editing.",
        "polished" => "Apply Smart rules and send the text to the local Ollama model for editing.",
        _ => "Adjust spacing, punctuation and spoken line breaks. Apply your vocabulary.",
    };
    p.page("dictation")
        .child(p.section("Haste Voice", speech(s, p)))
        .child(p.section(
            "Voice input",
            col().gap(12.0).child(audio).child(microphone::isolation(s, p)),
        ))
        .child(p.section(
            "Text insertion",
            p.group("insert", [p.item(&BOOK, "Dictation style", detail, mode)]),
        ))
        .child(data::vocabulary(s, p))
}

fn speech(s: &SettingsState, p: Paint) -> El {
    let model = &s.speech_model;
    let mut body = p.surface("speech").padding(16.0).gap(10.0);
    if let Some(f) = s.download_progress {
        return body.child(p.value(&format!("Downloading model · {:.0}%", f * 100.0)));
    }
    if s.speech_checking {
        return body.child(p.caption("Checking local speech models…").role("status"));
    }
    let mut actions = row().gap(8.0).center_y().flex_wrap();
    let detail = if model.installed {
        format!("{} · {}", model.name, model.source)
    } else {
        format!("{} · About 731 MB", haste_core::voice::MODEL_DISPLAY_NAME)
    };
    let title = if model.installed {
        if s.speech_error.is_some() {
            "Model found · Couldn’t start recognition"
        } else {
            "Ready · On-device recognition"
        }
    } else {
        actions = actions.child(p.button("Download model", |s| s.speech(SpeechAction::Download)));
        if model.source.is_empty() {
            "Choose a local model or download one"
        } else {
            model.source.as_str()
        }
    };
    actions = actions.child(p.button(
        if s.locating {
            "Cancel"
        } else if model.installed {
            "Manage model"
        } else {
            "Locate model"
        },
        |s| s.locating ^= true,
    ));
    body = body.child(
        row()
            .center_y()
            .gap(8.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(p.value(title))
                    .child(p.caption(&detail)),
            )
            .child(actions),
    );
    if let Some(error) = &s.speech_error {
        body = body.child(p.caption(error));
    }
    if s.locating {
        if model.installed {
            body = body.child(p.caption(&model.path));
        }
        body = body
            .child(p.caption("Use an existing GGUF file in place. Haste won’t copy or change it."))
            .child(
                row()
                    .center_y()
                    .gap(8.0)
                    .child(
                        p.field("Path to GGUF file", &s.speech_path, |s| &mut s.speech_path)
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(p.button("Use file", |s| {
                        let path = s.speech_path.text.trim().trim_matches('"').to_owned();
                        s.speech(SpeechAction::Locate(path));
                    })),
            )
            .child(row().child(p.button("Use automatic discovery", |s| {
                s.speech(SpeechAction::Automatic)
            })));
    }
    body
}

pub(super) fn sound(s: &SettingsState, p: Paint, layer: &mut Vec<El>) -> El {
    let sound = &s.settings.sound;
    const PROFILES: [&str; 3] = ["minimal", "standard", "silent"];
    let profile = SegmentedControl::new(
        &["Minimal", "Standard", "Silent"],
        PROFILES.iter().position(|&name| name == sound.profile),
    )
    .label("Sound profile")
    .width(Some(292.0))
    .on_pick(|s: &mut SettingsState, index, _| {
        s.settings.sound.profile = PROFILES[index].into();
        s.save();
    })
    .build(p.k);
    let levels = (0..=100u8)
        .filter(|&n| n % 5 == 0 || n == sound.volume)
        .map(|n| SelectOption::new(n.to_string(), format!("{n}%")));
    let volume = p.select(
        s,
        layer,
        "Effects volume",
        Select::options("effects-volume", levels),
        &sound.volume.to_string(),
        |cfg, level| {
            if let Ok(percent) = level.parse() {
                cfg.sound.volume = percent;
            }
        },
    );
    let status = if !sound.enabled {
        "Off. Your profile and indicator settings are saved."
    } else if sound.profile == "silent" {
        "The Silent profile mutes all sounds."
    } else if sound.volume == 0 {
        "Raise the effects volume to hear sounds."
    } else {
        "Play brief tones without changing other apps’ volume."
    };
    let effects = p.group(
        "sound-effects",
        [
            p.switch(&SPEAKER, "Sound effects", status, sound.enabled, |cfg| {
                cfg.sound.enabled ^= true
            }),
            p.item(
                &SPEECH,
                "Sound profile",
                "Standard adds task start and cancel tones.",
                profile,
            ),
            p.item(&SLIDERS, "Effects volume", "Applies only to Haste.", volume),
            p.switch(
                &icons::SHIELD,
                "Mute during meetings",
                "Stay quiet during detected meetings and when meeting status is unknown.",
                sound.suppress_meetings,
                |cfg| cfg.sound.suppress_meetings ^= true,
            ),
        ],
    );
    let indicators = p.group(
        "sound-indicators",
        [
            p.switch(
                &MIC,
                "Listening",
                "When listening starts and stops.",
                sound.listening,
                |cfg| cfg.sound.listening ^= true,
            ),
            p.switch(
                &ROUTE,
                "Completion",
                "When a task finishes or dictation is inserted.",
                sound.completion,
                |cfg| cfg.sound.completion ^= true,
            ),
            p.switch(
                &HAND,
                "Errors and approvals",
                "When a task fails or needs your approval.",
                sound.alerts,
                |cfg| cfg.sound.alerts ^= true,
            ),
        ],
    );
    p.page("sound")
        .child(p.section("Feedback", effects))
        .child(p.section("Indicators", indicators))
}

pub(super) fn automation(s: &SettingsState, p: Paint, layer: &mut Vec<El>) -> El {
    let cfg = &s.settings;
    let browser = p.select(
        s,
        layer,
        "Preferred browser",
        Select::options(
            "browser",
            [
                SelectOption::new("brave", "Brave"),
                SelectOption::new("chrome", "Chrome"),
            ],
        ),
        &cfg.browser,
        |cfg, v| {
            if cfg.browser != v {
                cfg.browser = v.into();
                cfg.browser_access = false;
            }
        },
    );
    let mut rows = vec![
        p.item(&icons::GLOBE, "Preferred browser", "Used when a command doesn’t name a browser.", browser),
        p.switch(&icons::LOCK, "Allow existing profile access",
            "Use Haste Tabs or an approved debugging connection. Changing browsers turns access off.",
            cfg.browser_access, |cfg| cfg.browser_access ^= true),
    ];
    if cfg.browser_access {
        let status = s
            .browser_status
            .as_ref()
            .filter(|(browser, _)| *browser == cfg.browser)
            .map(|(_, status)| status.as_str())
            .unwrap_or("Check whether this profile is connected.");
        rows.push(p.item(
            &icons::GLOBE,
            "Connection",
            status,
            if s.browser_busy {
                p.value("Checking…")
            } else {
                p.button("Refresh", |s| s.browser(BrowserAction::Check))
            },
        ));
        rows.push(col().padding(16.0).gap(8.0)
            .child(p.value("Pair Haste Tabs"))
            .child(p.caption("In your browser’s Extensions page, enable Developer mode and load the unpacked Haste Tabs folder. Paste its extension ID here, then reload the extension after pairing."))
            .child(row().center_y().gap(8.0)
                .child(p.field("Extension ID", &s.extension_id, |s| &mut s.extension_id).grow(1.0).min_w(0.0))
                .child(p.button("Pair extension", |s| {
                    s.browser(BrowserAction::Pair(s.extension_id.text.trim().to_owned()));
                }))));
        rows.push(p.item(&ROUTE, "Connect via debugging instead",
            "Enable remote debugging at brave://inspect/#remote-debugging or chrome://inspect/#remote-debugging, then connect and approve in the browser.",
            p.button("Connect", |s| s.browser(BrowserAction::Connect))));
    }
    let limits = (1..=16).map(|n| {
        let value = n.to_string();
        SelectOption::new(value.clone(), value)
    });
    let tasks = p.select(
        s,
        layer,
        "Concurrent tasks",
        Select::options("concurrency", limits),
        &cfg.max_tasks.to_string(),
        |cfg, v| {
            if let Ok(n) = v.parse() {
                cfg.max_tasks = n;
            }
        },
    );
    p.page("automation")
        .child(p.section("Browser control", p.group("browsers", rows)))
        .child(projects::roots(s, p))
        .child(projects::aliases(s, p))
        .child(p.section(
            "Background work",
            p.group(
                "work",
                [
                    p.item(
                        &SLIDERS,
                        "Concurrent tasks",
                        "Limit how many tasks can run at once.",
                        tasks,
                    ),
                    p.item(
                        &icons::SHIELD,
                        "Permissions",
                        "Manage approvals and excluded apps.",
                        p.button("Review", |s| s.navigate(Tab::Safety)),
                    ),
                ],
            ),
        ))
}

pub(super) fn theme_picker(s: &SettingsState, p: Paint) -> El {
    const THEMES: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];
    SegmentedControl::new(
        &["System", "Light", "Dark"],
        THEMES.iter().position(|&theme| theme == s.settings.theme),
    )
    .label("Theme")
    .icons(&[Some(&MONITOR), Some(&SUN), Some(&MOON)])
    .icon_size(15.0)
    .width(Some(282.0))
    .on_pick(|s: &mut SettingsState, index, _| {
        s.settings.theme = THEMES[index];
        s.save();
    })
    .build(p.k)
}

pub(super) fn appearance(s: &SettingsState, p: Paint, layer: &mut Vec<El>) -> El {
    let cfg = &s.settings.pill;
    let style = p.select(
        s,
        layer,
        "While listening",
        Select::options(
            "listening-style",
            [
                SelectOption::new("matrix", "Voice matrix"),
                SelectOption::new("both", "Matrix + live transcript"),
                SelectOption::new("transcript", "Live transcript"),
            ],
        ),
        match cfg.listening {
            ListeningStyle::Matrix => "matrix",
            ListeningStyle::Both => "both",
            ListeningStyle::Transcript => "transcript",
        },
        |cfg, value| {
            cfg.pill.listening = match value {
                "both" => ListeningStyle::Both,
                "transcript" => ListeningStyle::Transcript,
                _ => ListeningStyle::Matrix,
            };
        },
    );
    let pill = p.group(
        "pill",
        [
            p.switch(
                &PIN,
                "Always show pill",
                "Click to start or stop listening. Right-click for Settings or Auto-hide.",
                cfg.pinned,
                |c| c.pill.pinned ^= true,
            ),
            p.item(
                &icons::LAYOUT_BOTTOM,
                "Position",
                "Starts at bottom center on the screen under your pointer. Drag to move during a session.",
                p.button("Reset", |s| {
                    s.settings.pill.custom_x = None;
                    s.settings.pill.custom_y = None;
                    s.settings.pill.custom_display = None;
                    s.save();
                }),
            ),
        ],
    );
    let cursor = p.group(
        "cursor",
        [p.switch(
            &CURSOR,
            "Show agent cursor",
            "Follow Haste without moving your pointer.",
            cfg.show_cursor,
            |c| c.pill.show_cursor ^= true,
        )],
    );
    let effects = p.group(
        "effects",
        [
            p.switch(
                &icons::MODELS,
                "Holographic effects",
                "Show the voice matrix and an iridescent rim on the pill and cursor.",
                cfg.holographic,
                |c| c.pill.holographic ^= true,
            ),
            p.switch(
                &SPEECH,
                "Reduce motion",
                "Keep the dots still. Speech changes only their brightness.",
                cfg.reduce_motion,
                |c| c.pill.reduce_motion ^= true,
            ),
        ],
    );
    let mut page = p
        .page("appearance")
        .child(p.section("Status pill", pill))
        .child(p.section("Agent cursor", cursor))
        .child(p.section("Effects", effects));
    page = page.child(p.section(
        "Listening",
        p.group(
            "listening",
            [
                p.item(
                    &SPEECH,
                    "While listening",
                    "Show your voice as dots, live words, or both.",
                    style,
                ),
                microphone::level(s, p),
            ],
        ),
    ));
    if s.preview {
        page = page.child(p.caption(
            "In the preview terminal, enter p to cycle pill states or c to preview the cursor.",
        ));
    }
    page
}

fn accounts(s: &SettingsState, p: Paint) -> El {
    let mut rows = Vec::new();
    if s.signed_in() {
        let email = s
            .chatgpt
            .as_ref()
            .and_then(|a| a.email.as_deref())
            .unwrap_or("Connected");
        let actions = row()
            .gap(8.0)
            .child(p.button("Manage usage", |s| {
                if let Err(e) = open_browser(MANAGE_USAGE_URL) {
                    s.notice = Some(e.to_string());
                }
            }))
            .child(p.button("Sign out", |s| s.emit(UiAction::SignOutChatGpt)));
        rows.push(p.item(&icons::MODELS, "ChatGPT", email, actions));
    } else {
        rows.push(p.item(
            &icons::MODELS,
            "ChatGPT",
            "Uses your plan allowance.",
            p.button("Continue with ChatGPT", |s| {
                s.notice = Some("Finish signing in through your browser.".into());
                s.emit(UiAction::SignInChatGpt);
            }),
        ));
    }
    let action = if s.openrouter_configured {
        p.button("Remove key", |s| s.emit(UiAction::ClearOpenRouterKey))
    } else {
        p.button("Sign in with OpenRouter", |s| {
            s.notice = Some("Finish signing in through your browser.".into());
            s.emit(UiAction::SignInOpenRouterPkce);
        })
    };
    rows.push(p.item(
        &icons::GLOBE,
        "OpenRouter",
        if s.openrouter_configured {
            "Key stored in your system keychain."
        } else {
            "Pay per token through OpenRouter."
        },
        action,
    ));
    if !s.openrouter_configured {
        let input = row()
            .center_y()
            .gap(8.0)
            .child(
                p.field("OpenRouter API key", &s.key, |s| &mut s.key)
                    .w(214.0),
            )
            .child(p.button("Save key", |s| {
                if s.key.text.trim().is_empty() {
                    s.notice = Some("Enter an OpenRouter key first.".into());
                    return;
                }
                s.emit(UiAction::SaveOpenRouterKey(s.key.text.trim().to_owned()));
                s.key = TextEdit::new("").secure();
            }));
        rows.push(p.item(&icons::LOCK, "Use an API key", "", input));
    }
    p.group("accounts", rows)
}

pub(super) fn models(s: &SettingsState, p: Paint, layer: &mut Vec<El>) -> El {
    let cfg = &s.settings;
    let mut rows = Vec::new();
    if s.signed_in() && s.openrouter_configured {
        let preferred = if cfg.provider == Some(ProviderKind::OpenRouter) {
            "OpenRouter"
        } else {
            "ChatGPT"
        };
        let provider = p.select(
            s,
            layer,
            "Provider",
            Select::new("provider", &["ChatGPT", "OpenRouter"]),
            preferred,
            |cfg, v| {
                cfg.provider = Some(if v == "OpenRouter" {
                    ProviderKind::OpenRouter
                } else {
                    ProviderKind::ChatGpt
                })
            },
        );
        rows.push(p.item(&icons::GLOBE, "Provider", "", provider));
    }
    if s.signed_in() {
        let current = cfg.chatgpt_model.as_deref().unwrap_or("gpt-6.1-sol");
        let control = if s.chatgpt_models.is_empty() {
            p.value(current)
        } else {
            let options = s
                .chatgpt_models
                .iter()
                .map(|(id, name)| SelectOption::new(id, name));
            p.select(
                s,
                layer,
                "ChatGPT model",
                Select::options("chatgpt-model", options),
                current,
                |cfg, value| cfg.chatgpt_model = Some(value.to_owned()),
            )
        };
        rows.push(p.item(&icons::MODELS, "ChatGPT model", "", control));
    }
    let model = row()
        .gap(8.0)
        .center_y()
        .child(p.field("Model ID", &s.model, |s| &mut s.model).w(230.0))
        .child(p.button("Apply", |s| {
            let model = s.model.text.trim();
            if model.is_empty() {
                s.notice = Some("Enter a model ID.".into());
                return;
            }
            s.settings.openrouter_model = model.to_owned();
            s.save();
        }));
    rows.push(p.item(&icons::CUBE, "OpenRouter model", "", model));
    let local = row()
        .gap(8.0)
        .center_y()
        .child(
            p.field("Ollama model", &s.local_model, |s| &mut s.local_model)
                .w(198.0),
        )
        .child(p.button("Set model", |s| {
            let model = s.local_model.text.trim();
            if model.contains("://")
                || model.contains(char::is_whitespace)
                || model.contains(char::is_control)
            {
                s.notice = Some("Enter an installed model name, not an address.".into());
                return;
            }
            s.settings.local_model = model.to_owned();
            s.save();
        }));
    rows.push(p.item(
        &icons::CUBE,
        "Local model",
        "Optional Ollama model for dictation cleanup. Voice commands use Haste’s built-in model.",
        local,
    ));
    let limits = &cfg.limits;
    p.page("models")
        .child(p.section("Accounts", accounts(s, p)))
        .child(p.section("Model selection", p.group("selection", rows)))
        .child(data::prices(s, p))
        .child(p.section(
            "Per-task limits",
            p.group(
                "limits",
                [p.item(
                    &SLIDERS,
                    "Usage limits",
                    "",
                    p.value(&format!(
                        "{} turns · {} s · {} tokens",
                        limits.max_turns, limits.max_wall_secs, limits.max_output_tokens
                    )),
                )],
            ),
        ))
}

pub(super) fn safety(s: &SettingsState, p: Paint, layer: &mut Vec<El>) -> El {
    let (mode, detail) = match s.settings.approval_policy {
        ApprovalPolicy::Autonomous => (
            "Autonomous",
            "Ask before sensitive actions like sending or deleting.",
        ),
        ApprovalPolicy::Balanced => (
            "Balanced",
            "Also ask once per task for apps outside the list below.",
        ),
        ApprovalPolicy::Strict => ("Strict", "Ask before every action that changes something."),
    };
    let approvals = p.select(
        s,
        layer,
        "Approval policy",
        Select::new("approval", &["Autonomous", "Balanced", "Strict"]),
        mode,
        |cfg, v| {
            cfg.approval_policy = match v {
                "Autonomous" => ApprovalPolicy::Autonomous,
                "Balanced" => ApprovalPolicy::Balanced,
                _ => ApprovalPolicy::Strict,
            }
        },
    );
    let policy = p.group(
        "safety-settings",
        [
            p.shortcut(s, Binding::Stop),
            p.item(&icons::SHIELD, "Approval policy", detail, approvals),
        ],
    );
    let page = p.page("safety").child(policy);
    let page = if s.settings.approval_policy == ApprovalPolicy::Balanced {
        page.child(apps(s, p, false))
    } else {
        page
    };
    page.child(apps(s, p, true)).child(data::privacy(s, p))
}

fn apps(s: &SettingsState, p: Paint, excluded: bool) -> El {
    let (title, detail, label, names) = if excluded {
        (
            "Excluded apps",
            "Haste must not interact with these apps.",
            "Exclude process",
            &s.settings.excluded_apps,
        )
    } else {
        (
            "Allowed apps",
            "Enter the process name, for example code.exe.",
            "Allow process",
            &s.settings.app_allowlist,
        )
    };
    let field = if excluded {
        p.field(label, &s.exclude, |s| &mut s.exclude)
    } else {
        p.field(label, &s.allow, |s| &mut s.allow)
    };
    let add = p.button("Add", move |s| {
        let (edit, list) = if excluded {
            (&mut s.exclude, &mut s.settings.excluded_apps)
        } else {
            (&mut s.allow, &mut s.settings.app_allowlist)
        };
        let name = edit.text.trim().to_ascii_lowercase();
        if name.is_empty() || list.iter().any(|item| item.eq_ignore_ascii_case(&name)) {
            return;
        }
        list.push(name);
        *edit = TextEdit::new("");
        s.save();
    });
    let mut tags = row().flex_wrap().gap(6.0);
    for (index, name) in names.iter().enumerate() {
        tags = tags.child(
            p.button(&format!("{name}  ×"), move |s| {
                let list = if excluded {
                    &mut s.settings.excluded_apps
                } else {
                    &mut s.settings.app_allowlist
                };
                list.remove(index);
                s.save();
            })
            .key(name.as_str())
            .label(format!("Remove {name}")),
        );
    }
    let group = p
        .surface(title)
        .padding(16.0)
        .gap(12.0)
        .child(p.caption(detail))
        .child(tags)
        .child(row().center_y().gap(8.0).child(field.grow(1.0)).child(add));
    p.section(title, group)
}

// Activation and routing errors intentionally carry no transcript.
pub(super) fn history_title(e: &HistoryEntry) -> &str {
    if e.transcript.is_empty() {
        &e.summary
    } else {
        &e.transcript
    }
}

pub(super) fn history(s: &SettingsState, p: Paint) -> El {
    let k = p.k;
    let query = s.search.text.trim().to_lowercase();
    let mut list = col()
        .key("runs")
        .grow(1.0)
        .min_h(0.0)
        .gap(4.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let mut selected = None;
    let matches = |e: &&HistoryEntry| {
        query.is_empty()
            || [&e.transcript, &e.summary, &e.target_window]
                .iter()
                .any(|x| x.to_lowercase().contains(&query))
            || e.artifacts.report.attempts.iter().any(|a| {
                [&a.strategy, &a.action, &a.code]
                    .iter()
                    .any(|v| v.to_lowercase().contains(&query))
            })
    };
    let mut filtered = s.history.iter().filter(matches);
    if let Some(first) = filtered.next() {
        let entry = std::iter::once(first)
            .chain(filtered.clone())
            .find(|e| Some(&e.id) == s.selected_history_id.as_ref())
            .unwrap_or(first);
        selected = Some(entry);
        for e in std::iter::once(first).chain(filtered) {
            let id = e.id.clone();
            let mut item = col()
                .key(id.as_str())
                .gap(3.0)
                .padding(10.0)
                .radius(k.radius.md)
                .role("button")
                .label(history_title(e))
                .focusable(true)
                .focus_ring(1.5, -1.0, k.c.border_focus)
                .hover(k.c.hover)
                .press(k.c.pressed)
                .on_press(move |s: &mut SettingsState, _: &mut Tx| {
                    s.selected_history_id = Some(id.clone())
                })
                .child(
                    text(history_title(e))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .truncate(),
                )
                .child(p.caption(&format!(
                    "{} · {:.1} s",
                    e.status,
                    e.duration_ms as f32 / 1000.0
                )));
            if entry.id == e.id {
                item = item.fill(k.c.layer_02);
            }
            list = list.child(item);
        }
    }
    let mut nav = col()
        .w(248.0)
        .gap(12.0)
        .child(
            p.field("Search history", &s.search, |s| &mut s.search)
                .w_full(),
        )
        .child(list);
    if !s.history.is_empty() {
        nav = nav.child(if s.clear_pending {
            row()
                .gap(8.0)
                .child(p.button("Cancel", |s| s.clear_pending = false))
                .child(p.button("Delete all runs", |s| {
                    s.clear_pending = false;
                    s.emit(UiAction::ClearHistory);
                }))
        } else {
            p.button("Clear history", |s| s.clear_pending = true)
        });
        nav = nav.child(p.button("Export history", data::export_history))
            .child(p.caption("JSON includes task text and artifact details. Clearing history also forgets the last dictation."));
    }
    let mut detail = col().grow(1.0).min_w(0.0).gap(14.0).padding(12.0);
    if let Some(e) = selected {
        let id = e.id.clone();
        let diagnostics_id = e.id.clone();
        let act = |send: bool| {
            let id = e.id.clone();
            move |s: &mut SettingsState| {
                let Some(e) = s.history.iter().find(|e| e.id == id) else {
                    return;
                };
                let md = if e.transcript.is_empty() && e.artifacts.is_empty() {
                    e.summary.clone()
                } else {
                    e.artifacts.to_markdown(&e.transcript, &e.summary)
                };
                if send {
                    s.emit(UiAction::SendArtifactToCompi(md));
                } else {
                    s.notice = Some(match haste_core::clipboard::copy_text(&md) {
                        Ok(()) => "Copied task and artifacts.".into(),
                        Err(e) => e.message,
                    });
                }
            }
        };
        detail = detail
            .key(e.id.as_str())
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(
                row()
                    .gap(8.0)
                    .flex_wrap()
                    .child(p.button("Copy", act(false)))
                    .child(p.button("Send to Compi", act(true)))
                    .child(p.button("Copy diagnostics", move |s| {
                        data::copy_report(s, &diagnostics_id)
                    }))
                    .child(p.button("Delete", move |s| {
                        s.emit(UiAction::DeleteHistory(id.clone()))
                    })),
            )
            .child(
                text(history_title(e))
                    .font(k.ty.body_medium)
                    .color(k.c.text_base)
                    .wrap(),
            );
        if !e.transcript.is_empty() {
            detail = detail.child(p.caption(&e.summary));
        }
        if e.status == "done" {
            let task = e.id.clone();
            detail = detail
                .child(p.button("Create skill from task", move |s| skills::promote(s, &task)));
        }
        if !e.transcript.is_empty() || !e.artifacts.is_empty() {
            detail = detail.child(data::strategies(&e.artifacts.report, p));
        }
        let artifacts = &e.artifacts;
        for (name, value) in [
            ("Target", e.target_window.clone()),
            ("Model", e.model.clone()),
            (
                "Time to first action",
                e.first_action_ms
                    .map(|ms| format!("{ms} ms"))
                    .unwrap_or_default(),
            ),
            ("Steps", e.steps.join(" → ")),
            ("Console errors", artifacts.console_errors.join("\n")),
            ("Network", artifacts.network_logs.join("\n")),
            (
                "Screenshots",
                artifacts
                    .screenshots
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            ("Reproduction steps", artifacts.repro_steps.join("\n")),
        ] {
            if !value.is_empty() {
                detail = detail
                    .child(p.section(name, text(value).font(k.ty.ui).color(k.c.text_base).wrap()));
            }
        }
    } else {
        detail = detail.center().child(p.caption(if s.history.is_empty() {
            "Your completed tasks will appear here."
        } else {
            "No matching tasks."
        }));
    }
    row()
        .key("history")
        .grow(1.0)
        .min_h(0.0)
        .px(28.0)
        .pb(24.0)
        .gap(12.0)
        .child(nav)
        .child(el().w(p.hair).fill(k.c.border_muted))
        .child(detail)
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy)]
pub(super) struct Grants {
    accessibility: bool,
    microphone: MicrophoneStatus,
    screen: bool,
}

#[cfg(target_os = "macos")]
impl Grants {
    fn ready(self) -> bool {
        self.accessibility && self.microphone == MicrophoneStatus::Authorized
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn permission_guide_does_not_require_screen_recording_for_voice() {
    let ready = Grants {
        accessibility: true,
        microphone: MicrophoneStatus::Authorized,
        screen: false,
    };
    assert!(ready.ready());
    assert!(!Grants { accessibility: false, ..ready }.ready());
    assert!(!Grants { microphone: MicrophoneStatus::Denied, screen: true, ..ready }.ready());
}

#[cfg(target_os = "macos")]
impl SettingsState {
    // Recheck on the permission watcher's signal, not every animation frame.
    fn grants(&self) -> Grants {
        if let Some((rev, grants)) = self.permissions.get() {
            if rev == self.permission_rev {
                return grants;
            }
        }
        let grants = Grants {
            accessibility: macos::accessibility_trusted(),
            microphone: macos::microphone_status(),
            screen: macos::screen_recording_trusted(),
        };
        self.permissions.set(Some((self.permission_rev, grants)));
        grants
    }
}

#[cfg(target_os = "macos")]
fn mac_permissions(s: &SettingsState, p: Paint) -> El {
    let grants = s.grants();
    let grant = |anchor: &'static str, label: &str| {
        p.button(label, move |s| {
            if !s.preview {
                macos::request_permission(anchor);
            }
        })
    };
    let control = |anchor, granted| {
        if granted {
            p.value("Granted")
        } else {
            grant(anchor, "Open Settings")
        }
    };
    let microphone = match grants.microphone {
        MicrophoneStatus::NotDetermined => grant("microphone", "Allow microphone"),
        MicrophoneStatus::Restricted => p.value("Restricted"),
        status => control("microphone", status == MicrophoneStatus::Authorized),
    };
    p.section(
        "macOS permissions",
        p.group(
            "mac-permissions",
            [
                p.item(
                    &HAND,
                    "Accessibility",
                    "Use global shortcuts, dictate into fields and control apps.",
                    control("accessibility", grants.accessibility),
                ),
                p.item(
                    &MIC,
                    "Microphone",
                    match grants.microphone {
                        MicrophoneStatus::Denied => "Access denied. Switch it on to use voice commands and dictation.",
                        MicrophoneStatus::Restricted => "Check Screen Time or ask your administrator to allow microphone access.",
                        _ => "Transcribe your speech on this Mac.",
                    },
                    microphone,
                ),
                p.item(
                    &icons::SHIELD,
                    "Screen Recording",
                    "Optional. Read window titles and take screenshots for tasks.",
                    control("screen", grants.screen),
                ),
            ],
        ),
    )
}

pub(super) fn onboarding(s: &SettingsState, p: Paint, brand: El) -> El {
    let k = p.k;
    let ready = s.speech_model.installed && s.speech_error.is_none() && !s.needs_permissions();
    let heading = if ready { "Your voice is ready" } else { "Set up your voice" };
    let content = col().w_full().max_w(640.0).px(24.0).gap(24.0).py(32.0)
        .child(brand)
        .child(
            col().gap(6.0)
                .child(text(heading).role("heading")
                    .font(TextStyle::new(24.0, 620.0).tracking(-0.7)).color(k.c.text_base))
                .child(text("Audio stays on this device. Dictation and direct commands work without an account.")
                    .font(k.ty.ui).color(k.c.text_muted).wrap()),
        )
        .child(col().gap(10.0)
            .child(speech(s, p))
            .child(text(shortcut_hint(&s.settings)).font(k.ty.ui).color(k.c.text_accent).wrap()));
    #[cfg(target_os = "macos")]
    let content = if s.preview { content } else { content.child(mac_permissions(s, p)) };
    #[cfg(windows)]
    let content = if s.needs_permissions() {
        content.child(voice_card(s, p))
    } else {
        content
    };
    let mut content = content.child(
        col().gap(10.0)
            .child(text("Connect a provider (optional)").role("heading")
                .font(TextStyle::new(17.0, 600.0).tracking(-0.3)).color(k.c.text_base))
            .child(p.caption("For questions and agent tasks, your provider may receive instructions, screenshots and app accessibility data."))
            .child(accounts(s, p)),
    );
    if let Some(note) = &s.notice {
        content = content.child(p.notice(note));
    }
    content = content.child(
        row().center_y().child(spacer()).child(
            Button::new(if ready {
                "Continue"
            } else {
                "Finish setup later"
            })
            .variant(ButtonVariant::Contrast)
            .on_press(|s: &mut SettingsState| {
                s.settings.first_run_complete = true;
                s.save();
                s.navigate(Tab::Home);
            })
            .build(k),
        ),
    );
    col()
        .w_full()
        .h_full()
        .fill(k.c.bg_base)
        .center_y()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content)
}
