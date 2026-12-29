use super::*;
use crate::pill::Permission;
use haste_core::auth::{chatgpt::MANAGE_USAGE_URL, open_browser};
use haste_core::hotkey::shortcut_label;
#[cfg(target_os = "macos")]
use haste_core::platform::macos::{self, MicrophoneStatus};
use haste_core::storage::{ApprovalPolicy, ListeningStyle, ProviderKind};
use rune::ScrollSpec;
use rune_kit::{Button, ButtonVariant, SegmentedControl, Select, SelectOption};

fn shortcut_hint(cfg: &Settings) -> String {
    let talk = shortcut_label(&cfg.talk_hotkey);
    let command = shortcut_label(&cfg.command_hotkey);
    let gesture = if cfg.tap_to_talk { "Tap" } else { "Hold" };
    format!("{gesture} {talk} to dictate or {command} to give a command. Choose where to type before you finish dictating.")
}

fn gesture_hint(cfg: &Settings) -> &'static str {
    if cfg.tap_to_talk {
        "Tap to start and again to finish. Escape cancels without submitting."
    } else {
        "Release to finish. Double-tap either shortcut for hands-free recording, then tap once to finish. Escape cancels."
    }
}

enum Voice<'a> {
    Paused,
    Active(&'static str),
    Preview,
    Access(Permission),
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
            Self::Access(Permission::Microphone) => "Microphone blocked",
            Self::Access(Permission::Accessibility) => "Shortcuts off",
            Self::Shortcut(_) => "Shortcut unavailable",
            Self::Checking => "Checking voice…",
            Self::Unavailable(_) => "Voice unavailable",
            Self::Setup => "Set up voice",
            Self::Ready => "Ready",
        }
    }
}

impl SettingsState {
    pub(crate) fn permission_needed(&self) -> Option<Permission> {
        if self.preview {
            return None;
        }
        #[cfg(target_os = "macos")]
        {
            self.grants().missing_access()
        }
        #[cfg(windows)]
        {
            self.desktop
                .as_ref()
                .filter(|d| d.microphone_denied)
                .map(|_| Permission::Microphone)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            None
        }
    }

    fn voice(&self) -> Voice<'_> {
        if self.paused {
            Voice::Paused
        } else if !self.activity.is_empty()
            && !(cfg!(target_os = "macos")
                && self.tab == Tab::Home
                && !self.tasks.is_empty()
                && self.mercury.recording.is_none())
        {
            Voice::Active(self.activity)
        } else if self.preview {
            Voice::Preview
        } else if self.speech_checking {
            Voice::Checking
        } else if let Some(error) = &self.speech_error {
            Voice::Unavailable(error)
        } else if !self.speech_model.installed {
            Voice::Setup
        } else if let Some(permission) = self.permission_needed() {
            Voice::Access(permission)
        } else if let Some(error) = &self.hotkey_error {
            Voice::Shortcut(error)
        } else {
            Voice::Ready
        }
    }

    pub(super) fn voice_ready(&self) -> bool {
        matches!(
            self.voice(),
            Voice::Ready
                | Voice::Preview
                | Voice::Shortcut(_)
                | Voice::Access(Permission::Accessibility)
        )
    }

    pub(crate) fn voice_status(&self) -> &'static str {
        self.voice().label()
    }
}

pub(super) fn voice_card(s: &SettingsState, p: Paint) -> El {
    let k = p.k;
    let home = s.tab == Tab::Home;
    let voice = s.voice();
    let status = voice.label();
    let hint;
    let (message, action, color) = match voice {
        Voice::Paused => (
            "Voice is paused. Existing tasks can keep running.",
            p.button(app_label!("Resume "), |s| s.pause_voice(false)),
            k.c.text_muted,
        ),
        Voice::Active(_) => ("Haste Voice", el(), k.c.text_accent),
        Voice::Preview => (
            "Try the pill and cursor without recording or running a task.",
            if home { p.button("Appearance", |s| s.navigate(Tab::Appearance)) } else { el() },
            k.c.text_accent,
        ),
        Voice::Access(Permission::Microphone) => (
            if cfg!(windows) {
                "Allow microphone access for desktop apps in Windows Settings."
            } else {
                "Allow microphone access to dictate and give voice commands."
            },
            p.button("Mic access", |s| s.review_access(Permission::Microphone)),
            k.c.text_accent,
        ),
        Voice::Access(Permission::Accessibility) => (
            "Click the pill for commands. Allow Accessibility for global shortcuts and typing into apps.",
            p.button("Enable shortcuts", |s| s.review_access(Permission::Accessibility)),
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
            p.button("Review", |s| s.navigate(Tab::Voice)),
            k.c.danger.fg,
        ),
        Voice::Setup => (
            "Locate an existing model or download one for offline use.",
            p.button("Set up voice", |s| s.navigate(Tab::Voice)),
            k.c.text_accent,
        ),
        Voice::Ready => {
            hint = shortcut_hint(&s.settings);
            let action = if home {
                p.button(app_label!("Pause "), |s| s.pause_voice(true))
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

pub(super) fn general(s: &SettingsState, p: Paint) -> El {
    let k = p.k;
    let gesture =
        SegmentedControl::new(&["Hold", "Tap"], Some(usize::from(s.settings.tap_to_talk)))
            .label("Shortcut gesture")
            .width(Some(136.0))
            .on_pick(|s: &mut SettingsState, i, _| {
                s.settings.tap_to_talk = i == 1;
                s.save();
            })
            .build(k);
    let activation = p.group(
        "activation",
        [
            p.shortcut(s, Binding::Talk),
            p.shortcut(s, Binding::Command),
            p.item(
                &HAND,
                "Shortcut gesture",
                gesture_hint(&s.settings),
                gesture,
            ),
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
    p.page("general")
        .child(voice_card(s, p))
        .child(p.section("Shortcuts", activation))
        .child(p.section("Startup", desktop))
        .child(updates::section(s, p))
}

#[cfg(target_os = "macos")]
#[derive(Default)]
pub(super) enum Pasteboard {
    #[default]
    Needed,
    Checking,
    Allowed,
    Denied,
}

#[cfg(target_os = "macos")]
impl SettingsState {
    pub(super) fn read_pasteboard(&mut self, prompt: bool) {
        if !self.preview && !matches!(self.pasteboard, Pasteboard::Checking) {
            self.pasteboard = Pasteboard::Checking;
            self.emit(UiAction::PasteboardAccess { prompt });
        }
    }

    pub(crate) fn finish_pasteboard(&mut self, prompt: bool, result: Option<bool>) {
        self.pasteboard = match result {
            Some(true) => Pasteboard::Allowed,
            Some(false) if prompt => Pasteboard::Denied,
            _ => Pasteboard::Needed,
        };
    }
}

#[cfg(target_os = "macos")]
fn pasteboard(s: &SettingsState, p: Paint) -> El {
    let detail = match s.pasteboard {
        Pasteboard::Denied => "Choose Always Allow for Haste in System Settings → Privacy & Security → Paste from Other Apps. If Haste isn’t listed, copy text in another app and try again.",
        Pasteboard::Needed if !s.preview => "Choose Always Allow so Haste can save and restore your clipboard when pasting into web editors. No extension needed.",
        _ => "For web editors that need paste, Haste saves and restores your clipboard. No extension needed.",
    };
    let control = match s.pasteboard {
        _ if s.preview => p.value("Unavailable in preview"),
        Pasteboard::Checking => p.value("Checking…"),
        Pasteboard::Allowed => p.value("Allowed"),
        Pasteboard::Needed | Pasteboard::Denied => {
            p.button("Allow clipboard access", |s| s.read_pasteboard(true))
        }
    };
    p.item(&icons::LOCK, "Clipboard for dictation", detail, control)
        .role("status")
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
    let audio = p.group("audio", [
        p.item(&MIC, "Microphone", "", mic),
        p.switch(&SPEECH, "Use another mic instead of Bluetooth",
            "Automatic uses the only verified wired or built-in mic if the default isn’t safe. Turn this off to use a Bluetooth mic or an unverified input.",
            s.settings.avoid_bluetooth, |cfg| cfg.avoid_bluetooth ^= true),
        microphone::level(s, p),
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
    p.page("voice")
        .child(p.section("Haste Voice", speech(s, p)))
        .child(p.section(
            "Voice input",
            col().gap(12.0).child(audio).child(microphone::isolation(s, p)),
        ))
        .child(p.section(
            "Text insertion",
            col().gap(10.0)
                .child(p.caption(&shortcut_hint(&s.settings)))
                .child(p.caption("Dictation never runs commands or presses Send. If no text box is selected, look in History → Dictation."))
                .child(p.group(
                    "insert",
                    [
                        #[cfg(target_os = "macos")]
                        pasteboard(s, p),
                        p.item(&BOOK, "Dictation style", detail, mode),
                    ],
                )),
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

pub(super) fn advanced(s: &SettingsState, p: Paint, layer: &mut Vec<El>) -> El {
    let cfg = &s.settings;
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
        &cfg.speech_device,
        |cfg, v| cfg.speech_device = v.into(),
    );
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
    let limits = &cfg.limits;
    p.page("advanced")
        .child(p.section(
            "Automation",
            p.group(
                "automation",
                [
                    p.item(&BOOK, "Skills", "Save a sequence of commands to run by name.",
                        p.button("Manage skills", |s| s.navigate(Tab::Skills))),
                    p.item(&ROUTE, "Projects", "Add project folders and spoken repository names.",
                        p.button("Manage projects", |s| s.navigate(Tab::Projects))),
                ],
            ),
        ))
        .child(p.section(
            "Processing",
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
                        &SLIDERS,
                        "Per-task limits",
                        "",
                        p.value(&format!(
                            "{} turns · {} s · {} tokens",
                            limits.max_turns, limits.max_wall_secs, limits.max_output_tokens
                        )),
                    ),
                    p.item(
                        &icons::CUBE,
                        "Speech device",
                        "Automatic can fall back to CPU. GPU requires a supported build and graphics device.",
                        device,
                    ),
                ],
            ),
        ))
        .child(data::prices(s, p))
        .child(data::diagnostics(p))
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
        "While dictating",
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
                "Click to start or stop listening. Click the chevron or right-click for Settings or Auto-hide.",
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
                    "While dictating",
                    "Choose Voice matrix to hide words. Commands never show words.",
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
    p.group("accounts", rows)
}

fn api_key(s: &SettingsState, p: Paint) -> El {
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
    p.item(&icons::LOCK, "Use an API key", "", input)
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
    let mut page = p.page("models")
        .child(p.caption("Dictation and local commands work without an account. For other tasks, a connected provider may receive instructions, screenshots and app accessibility data."))
        .child(p.section("Accounts", accounts(s, p)));
    if !rows.is_empty() {
        page = page.child(p.section("Model selection", p.group("selection", rows)));
    }
    page = page.child(
        p.item(
            &SLIDERS,
            "Advanced",
            if s.openrouter_configured {
                "OpenRouter model and local dictation cleanup."
            } else {
                "OpenRouter API key, model ID and local dictation cleanup."
            },
            p.button(if s.model_options { "Hide" } else { "Show" }, |s| {
                s.model_options ^= true;
                s.menu = None;
            })
            .label(if s.model_options {
                "Hide advanced models"
            } else {
                "Show advanced models"
            }),
        ),
    );
    if !s.model_options {
        return page;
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
    let key = (!s.openrouter_configured).then(|| api_key(s, p));
    page.child(p.group("advanced-models", key.into_iter().chain([
        p.item(&icons::CUBE, "OpenRouter model", "", model),
        p.item(
            &icons::CUBE,
            "Local model",
            "Optional Ollama model for dictation cleanup. Voice commands use Haste’s built-in model.",
            local,
        ),
    ])))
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
    #[cfg(target_os = "macos")]
    let page = if s.preview {
        page
    } else {
        page.child(mac_permissions(s, p))
            .child(p.section("Optional task access", p.surface("screen").child(p.item(
            &icons::SHIELD,
            "Screen Recording",
            "Lets tasks capture screenshots and read window titles. Dictation and shortcuts don’t need it.",
            access_control(p, "screen", s.grants().screen),
        ))))
    };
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

// Private phone tasks and voice errors from older versions carry no transcript.
pub(crate) fn history_title(e: &HistoryEntry) -> &str {
    if e.transcript.is_empty() {
        &e.summary
    } else {
        &e.transcript
    }
}

pub(crate) fn task_actions(p: Paint, e: &HistoryEntry) -> El {
    let transfer = |send: bool| {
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
                    Err(error) => error.message,
                });
            }
        }
    };
    let mut buttons = row()
        .gap(8.0)
        .flex_wrap()
        .child(p.button("Copy task with results", transfer(false)))
        .child(p.button("Send to Compi", transfer(true)));
    if e.status == "done" {
        let id = e.id.clone();
        buttons =
            buttons.child(p.button("Create skill from task", move |s| skills::promote(s, &id)));
    }
    buttons
}

#[cfg(not(target_os = "macos"))]
fn history_list(key: &'static str) -> El {
    col()
        .key(key)
        .grow(1.0)
        .min_h(0.0)
        .gap(4.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
}

#[cfg(not(target_os = "macos"))]
fn history_item(
    p: Paint,
    id: &str,
    title: &str,
    caption: &str,
    selected: bool,
    pick: impl Fn(&mut SettingsState) + 'static,
) -> El {
    let k = p.k;
    let item = col()
        .key(id)
        .gap(3.0)
        .padding(10.0)
        .radius(k.radius.md)
        .role("button")
        .label(title)
        .focusable(true)
        .focus_ring(1.5, -1.0, k.c.border_focus)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .on_press(move |s: &mut SettingsState, _: &mut Tx| pick(s))
        .child(
            text(title)
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .truncate(),
        )
        .child(p.caption(caption));
    if selected {
        item.fill(k.c.layer_02)
    } else {
        item
    }
}

#[cfg(not(target_os = "macos"))]
fn history_nav(s: &SettingsState, p: Paint, list: El) -> El {
    let kind = SegmentedControl::new(&["Tasks", "Dictation"], Some(usize::from(s.show_dictated)))
        .label("History type")
        .width(Some(248.0))
        .on_pick(|s: &mut SettingsState, index, _| {
            s.show_dictated = index == 1;
            s.clear_pending = false;
        })
        .build(p.k);
    col()
        .w(248.0)
        .gap(12.0)
        .child(kind)
        .child(
            p.field("Search history", &s.search, |s| &mut s.search)
                .w_full(),
        )
        .child(list)
}

#[cfg(not(target_os = "macos"))]
fn history_page(p: Paint, nav: El, detail: El) -> El {
    row()
        .key("history")
        .grow(1.0)
        .min_h(0.0)
        .px(28.0)
        .pb(24.0)
        .gap(12.0)
        .child(nav)
        .child(el().w(p.hair).fill(p.k.c.border_muted))
        .child(detail)
}

#[cfg(not(target_os = "macos"))]
fn dictated(s: &SettingsState, p: Paint) -> El {
    let k = p.k;
    let query = s.search.text.trim().to_lowercase();
    let matches = |e: &&haste_core::storage::DictationEntry| {
        query.is_empty()
            || e.text.to_lowercase().contains(&query)
            || e.app.to_lowercase().contains(&query)
    };
    use haste_core::trace::{Input, Mode, Source, Status};
    // These requests never created a dictation. Don't resurrect a deleted
    // transcript as an empty row or expose Copy/Paste for a private failure.
    let mut failures = s
        .traces
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .into_iter()
        .flatten()
        .filter(|t| {
            t.mode == Mode::Dictate
                && t.source != Source::Phone
                && t.failed()
                && (matches!(
                    t.status,
                    Status::Field | Status::Access | Status::Microphone | Status::Recognition
                ) || t.origin.is_some_and(|o| o.input == Input::Paste))
                && (query.is_empty() || t.status.to_string().to_lowercase().contains(&query))
        })
        .peekable();
    let mut entries = s.dictated.iter().filter(matches).peekable();
    let mut selected = None;
    let mut diagnostic = None;
    let now = haste_core::storage::now_unix_ms();
    let caption = |e: &haste_core::storage::DictationEntry| {
        let mut label = home::age_label(now, e.timestamp_unix_ms);
        if !e.app.is_empty() {
            label = format!("{} · {label}", e.app);
        }
        if !e.inserted {
            label.push_str(" · Not inserted");
        }
        label
    };
    let mut list = history_list("dictated");
    let selected_id = s.selected_dictation.as_deref().filter(|id| {
        s.dictated.iter().filter(matches).any(|e| e.id == *id)
            || failures.clone().any(|t| t.id == *id)
    });
    while entries.peek().is_some() || failures.peek().is_some() {
        let first = selected.is_none() && diagnostic.is_none();
        let choose = |id: &str| selected_id.map_or(first, |current| current == id);
        if failures.peek().is_some_and(|t| {
            entries
                .peek()
                .is_none_or(|e| t.at_ms >= e.timestamp_unix_ms)
        }) {
            let t = failures.next().unwrap();
            let id = t.id.clone();
            let active = choose(&id);
            if active {
                diagnostic = Some(t);
            }
            list = list.child(history_item(
                p,
                &t.id,
                &t.status.to_string(),
                &format!("{} · No text saved", home::age_label(now, t.at_ms)),
                active,
                move |s| s.selected_dictation = Some(id.clone()),
            ));
        } else {
            let e = entries.next().unwrap();
            let id = e.id.clone();
            let active = choose(&id);
            if active {
                selected = Some(e);
            }
            list = list.child(history_item(
                p,
                &e.id,
                &e.text,
                &caption(e),
                active,
                move |s| s.selected_dictation = Some(id.clone()),
            ));
        }
    }
    let mut nav = history_nav(s, p, list);
    if !s.dictated.is_empty() {
        nav = nav
            .child(if s.clear_pending {
                row()
                    .gap(8.0)
                    .child(p.button("Cancel", |s| s.clear_pending = false))
                    .child(p.button("Delete all", |s| {
                        s.clear_pending = false;
                        s.emit(UiAction::ClearDictations);
                    }))
            } else {
                p.button("Clear dictation", |s| s.clear_pending = true)
            })
            .child(p.button("Export dictation", data::export_dictated))
            .child(
                p.caption("Kept only on this device. Clearing also forgets the last dictation."),
            );
    }
    let detail = col().grow(1.0).min_w(0.0).gap(14.0).padding(12.0);
    let detail = if let Some(e) = selected {
        let (words, id) = (e.text.clone(), e.id.clone());
        let insert = id.clone();
        let pending = haste_core::dictation::insert_pending(&insert);
        detail
            .key(e.id.as_str())
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(
                row()
                    .gap(8.0)
                    .flex_wrap()
                    .child(p.button("Copy", move |s| {
                        s.notice = Some(match haste_core::clipboard::copy_text(&words) {
                            Ok(()) => "Copied dictation.".into(),
                            Err(e) => e.message,
                        });
                    }))
                    .child(p.button(
                        if pending {
                            "Cancel paste"
                        } else {
                            "Paste again"
                        },
                        move |s| {
                            if haste_core::dictation::insert_pending(&insert) {
                                haste_core::dictation::cancel_insert();
                                s.notice = None;
                            } else if let Some(entry) = s.dictated.iter().find(|e| e.id == insert) {
                                s.notice =
                                    Some(match haste_core::dictation::prepare_insert(entry) {
                                        Ok(()) => format!(
                                            "Select a text box and press {} within {} seconds.",
                                            shortcut_label(&s.settings.paste_hotkey),
                                            haste_core::dictation::INSERT_WINDOW.as_secs()
                                        ),
                                        Err(e) => e.message,
                                    });
                            }
                        },
                    ))
                    .child(p.button("Delete", move |s| {
                        s.emit(UiAction::DeleteDictation(id.clone()))
                    })),
            )
            .child(
                text(&e.text)
                    .font(k.ty.body_medium)
                    .color(k.c.text_base)
                    .wrap(),
            )
            .child(p.caption(&caption(e)))
            .child(receipt::view(s, p, &e.id, None))
    } else if let Some(t) = diagnostic {
        detail
            .key(t.id.as_str())
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(p.value(&t.status.to_string()))
            .child(
                p.caption(
                    "No text was saved for this attempt. The receipt contains diagnostics only.",
                )
                .wrap_anywhere(),
            )
            .child(receipt::view(s, p, &t.id, None))
    } else {
        detail
            .center()
            .child(p.caption(if s.dictated.is_empty() && query.is_empty() {
                "Your dictated words will appear here."
            } else {
                "No matching dictation."
            }))
    };
    history_page(p, nav, detail)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn history(s: &SettingsState, p: Paint) -> El {
    if s.show_dictated {
        return dictated(s, p);
    }
    let k = p.k;
    let query = s.search.text.trim().to_lowercase();
    let mut list = history_list("runs");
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
            list = list.child(history_item(
                p,
                &e.id,
                history_title(e),
                &format!("{} · {:.1} s", e.status, e.duration_ms as f32 / 1000.0),
                entry.id == e.id,
                move |s| s.selected_history_id = Some(id.clone()),
            ));
        }
    }
    let mut nav = history_nav(s, p, list);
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
        nav = nav
            .child(p.button("Export history", data::export_history))
            .child(p.caption("JSON includes task text and artifact details."));
    }
    let mut detail = col().grow(1.0).min_w(0.0).gap(14.0).padding(12.0);
    if let Some(e) = selected {
        let id = e.id.clone();
        detail = detail
            .key(e.id.as_str())
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(task_actions(p, e).child(p.button("Delete", move |s| {
                s.emit(UiAction::DeleteHistory(id.clone()))
            })))
            .child(
                text(history_title(e))
                    .font(k.ty.body_medium)
                    .color(k.c.text_base)
                    .wrap(),
            );
        if !e.transcript.is_empty() {
            detail = detail.child(p.caption(&e.summary));
        }
        let artifacts = &e.artifacts;
        detail = detail.child(receipt::view(s, p, &e.id, Some(&artifacts.report)));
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
    history_page(p, nav, detail)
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
    fn missing_access(self) -> Option<Permission> {
        if self.microphone.denied() {
            Some(Permission::Microphone)
        } else if !self.accessibility {
            Some(Permission::Accessibility)
        } else {
            None
        }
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
    assert_eq!(ready.missing_access(), None);
    let new = Grants {
        microphone: MicrophoneStatus::NotDetermined,
        ..ready
    };
    assert_eq!(new.missing_access(), None);
    let no_shortcuts = Grants {
        accessibility: false,
        ..new
    };
    assert_eq!(
        no_shortcuts.missing_access(),
        Some(Permission::Accessibility)
    );
    for microphone in [MicrophoneStatus::Denied, MicrophoneStatus::Restricted] {
        let blocked = Grants {
            microphone,
            screen: true,
            ..no_shortcuts
        };
        assert_eq!(blocked.missing_access(), Some(Permission::Microphone));
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn onboarding_can_finish_without_grants_and_screen_access_is_only_in_privacy() {
    let (send, actions) = std::sync::mpsc::channel();
    let mut state = SettingsState::new(
        Settings {
            first_run_complete: false,
            ..Default::default()
        },
        vec![],
        UiActions {
            dispatch: Arc::new(move |action| send.send(action).unwrap()),
        },
    );
    state.preview = false;
    state.speech_checking = false;
    state.speech_model.installed = true;
    state.permissions.set(Some((
        state.permission_rev,
        Grants {
            microphone: MicrophoneStatus::NotDetermined,
            accessibility: false,
            screen: false,
        },
    )));
    let mut rt = rune::Runtime::with_text(
        state,
        view,
        WINDOW_MIN_SIZE,
        rune::Env::default(),
        rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
    );
    rt.frame(0.0);
    assert!(rt.find("screen").is_none());
    rt.click("finish-setup");
    assert!(matches!(actions.try_recv(), Ok(UiAction::SaveSettings(s)) if s.first_run_complete));
    rt.click("Settings");
    rt.click("Privacy & permissions");
    assert!(rt.find("mac-permissions").is_some());
    assert!(rt.find("screen").is_some());
}

#[cfg(target_os = "macos")]
impl SettingsState {
    pub(crate) fn snapshot_voice_ready(&self) {
        self.permissions.set(Some((
            self.permission_rev,
            Grants {
                accessibility: true,
                microphone: MicrophoneStatus::Authorized,
                screen: false,
            },
        )));
    }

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
fn access_control(p: Paint, anchor: &'static str, granted: bool) -> El {
    if granted {
        p.value("Granted")
    } else {
        p.button("Open Settings", move |_| macos::request_permission(anchor))
    }
}

#[cfg(target_os = "macos")]
fn mac_permissions(s: &SettingsState, p: Paint) -> El {
    let grants = s.grants();
    let microphone = match grants.microphone {
        MicrophoneStatus::NotDetermined => p.button("Allow microphone", |_| {
            macos::request_permission("microphone")
        }),
        MicrophoneStatus::Restricted => p.value("Restricted"),
        status => access_control(p, "microphone", status == MicrophoneStatus::Authorized),
    };
    p.section(
        "Access for dictation",
        p.group(
            "mac-permissions",
            [
                p.item(
                    &MIC,
                    "Microphone",
                    match grants.microphone {
                        MicrophoneStatus::Denied => "Access denied. Switch it on to use voice commands and dictation.",
                        MicrophoneStatus::Restricted => "Check Screen Time or ask your administrator to allow microphone access.",
                        _ => "Record your voice for dictation and spoken commands.",
                    },
                    microphone,
                ),
                p.item(
                    &HAND,
                    "Accessibility",
                    "Use global shortcuts, type in text fields and control apps. You can still click the pill for commands.",
                    access_control(p, "accessibility", grants.accessibility),
                ),
            ],
        ),
    )
}

fn onboarding_keys(p: Paint, binding: &str) -> El {
    let mut keys = row().center_y().gap(4.0);
    for part in shortcut_label(binding).split('+') {
        keys = keys.child(p.keycap(part));
    }
    keys
}

pub(super) fn onboarding(
    s: &SettingsState,
    p: Paint,
    brand: El,
    height: f32,
    layer: &mut Vec<El>,
) -> El {
    let k = p.k;
    let ready = matches!(s.voice(), Voice::Ready);
    let mics = std::iter::once(SelectOption::new("", "Automatic")).chain(
        s.microphones
            .iter()
            .map(|name| SelectOption::new(name, name)),
    );
    let mic = p.select(
        s,
        layer,
        "Microphone",
        Select::options("onboarding-mic", mics),
        s.settings.microphone.as_deref().unwrap_or(""),
        |cfg, v| cfg.microphone = (!v.is_empty()).then(|| v.to_owned()),
    );
    let voice = col().gap(10.0).child(speech(s, p)).child(p.group(
        "onboarding-audio",
        [
            p.item(
                &MIC,
                "Microphone",
                "Choose which microphone Haste listens to.",
                mic,
            ),
            microphone::level(s, p),
        ],
    ));
    let gesture = if s.settings.tap_to_talk {
        "Tap"
    } else {
        "Hold"
    };
    let shortcuts = p.group(
        "onboarding-shortcuts",
        [
            p.item(
                &KEYS,
                "Dictate",
                &format!("{gesture} and speak. Select any text box before finishing."),
                onboarding_keys(p, &s.settings.talk_hotkey),
            ),
            p.item(
                &ROUTE,
                "Command",
                &format!(
                    "{gesture} anywhere to control apps, windows, or check your {}.",
                    if cfg!(windows) { "PC" } else { "Mac" }
                ),
                onboarding_keys(p, &s.settings.command_hotkey),
            ),
            p.item(
                &STOP,
                "Hands-free & cancel",
                if s.settings.tap_to_talk {
                    "Tap again to finish. Press Esc to discard without submitting."
                } else {
                    "Double-tap either shortcut to lock recording. Press Esc to discard."
                },
                p.keycap("Esc"),
            ),
        ],
    );
    let open = Button::new(if ready {
        "Open Haste"
    } else {
        "Continue without voice"
    })
    .variant(ButtonVariant::Submit)
    .on_press(|s: &mut SettingsState| {
        s.settings.first_run_complete = true;
        s.save();
        s.navigate(Tab::Home);
    })
    .build(k)
    .key("finish-setup");
    let header = col().gap(12.0).child(brand).child(
        col()
            .gap(4.0)
            .child(
                text(if ready {
                    "Your voice is ready"
                } else {
                    "Set up Haste Voice"
                })
                .role("heading")
                .font(TextStyle::new(26.0, 620.0).tracking(-0.7))
                .color(k.c.text_base),
            )
            .child(
                text("Audio stays on this device. Dictation and local commands need no account.")
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .wrap(),
            ),
    );
    let mut content = col()
        .w_full()
        .max_w(640.0)
        .px(28.0)
        .py(28.0)
        .gap(18.0)
        .child(header)
        .child(p.section("Voice", voice))
        .child(p.section("Shortcuts", shortcuts));
    #[cfg(target_os = "macos")]
    if !s.preview {
        content = content.child(mac_permissions(s, p));
    }
    #[cfg(windows)]
    if matches!(s.voice(), Voice::Access(_)) {
        content = content.child(voice_card(s, p));
    }
    content = content.child(p.section(
        "Intelligence · Optional",
        col()
            .gap(8.0)
            .child(accounts(s, p))
            .child(p.caption(
                "Only needed for multi-step agent tasks. You can connect or change providers anytime in Settings.",
            )),
    ));
    if let Some(note) = &s.notice {
        content = content.child(p.notice(note));
    }
    let footer = col()
        .w_full()
        .items_center()
        .fill(k.c.bg_base)
        .child(el().w_full().h(p.hair).fill(k.c.border_muted))
        .child(
            row()
                .w_full()
                .max_w(640.0)
                .px(28.0)
                .py(16.0)
                .center_y()
                .child(p.caption("You can change any of these later in Settings."))
                .child(spacer())
                .child(open),
        );
    col()
        .w_full()
        .h_full()
        .fill(k.c.bg_base)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    col()
                        .w_full()
                        .min_h((height - 68.0).max(0.0))
                        .items_center()
                        .justify_center()
                        .child(content),
                ),
        )
        .child(footer)
}
