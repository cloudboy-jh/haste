use super::*;
use haste_core::hotkey::{
    parse_chord, parse_command_chord, set_recording_shortcut, shortcut_label, Chord,
};
use rune::{Color, PhysicalInput, PhysicalKeyCode, ScrollSpec, ShortcutError};
use rune_kit::{
    headless::shortcut::{decorate_control, ShortcutStep},
    Button, ButtonVariant, Select, Switch,
};
use std::sync::OnceLock;

macro_rules! glyph {
    ($name:ident, $path:literal) => {
        pub(crate) static $name: Icon = Icon {
            name: stringify!($name), view: 24.0,
            body: concat!("<path fill='none' stroke='currentColor' stroke-width='1.7' stroke-linecap='round' stroke-linejoin='round' d='", $path, "'/>")
        };
    };
}

glyph!(
    SLIDERS,
    "M3 5h11m4 0h3M15 2v6M3 12h4m4 0h10M8 9v6M3 19h10m4 0h4M14 16v6"
);
glyph!(
    APPEARANCE,
    "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18Zm0 0v18m3-16v14m3-12v10"
);
glyph!(
    MONITOR,
    "M4 4h16q2 0 2 2v9q0 2-2 2H4q-2 0-2-2V6q0-2 2-2ZM12 17v4m-4 0h8"
);
glyph!(
    SUN,
    "M17 12a5 5 0 1 1-10 0a5 5 0 1 1 10 0ZM12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.4 1.4m11.2 11.2L19 19M5 19l1.4-1.4M17.6 6.4L19 5"
);
glyph!(MOON, "M21 13.2A9 9 0 0 1 10.8 3A9.1 9.1 0 1 0 21 13.2Z");
glyph!(
    SIDEBAR,
    "M4 4h16q2 0 2 2v12q0 2-2 2H4q-2 0-2-2V6q0-2 2-2ZM9 4v16M5 8h1m-1 4h1"
);
glyph!(
    PROFILE,
    "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0ZM15 9a3 3 0 1 1-6 0 3 3 0 1 1 6 0ZM5 19q7-9 14 0"
);
glyph!(GEAR, "M10 2h4l.6 2.5 2 1.1L19 5l2 3.5-1.9 1.8v3.4l1.9 1.8-2 3.5-2.4-.6-2 1.1L14 22h-4l-.6-2.5-2-1.1L5 19l-2-3.5 1.9-1.8v-3.4L3 8.5 5 5l2.4.6 2-1.1ZM16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z");
glyph!(
    SPARKLES,
    "M14 7q0 8 7 8-7 0-7 8 0-8-7-8 7 0 7-8ZM7 2v7M4 5.5h6M18 3v2m-1-1h2"
);
glyph!(
    HOME,
    "M3 10l9-7 9 7v10a1 1 0 0 1-1 1h-5v-8H9v8H4a1 1 0 0 1-1-1Z"
);
#[cfg(any(windows, target_os = "macos"))]
glyph!(ACTIVITY, "M2 13h4l4-10 5 18 3-8h4");
glyph!(NEXT, "M9 6l6 6-6 6");
glyph!(HISTORY, "M3 4v6h6M4 9a9 9 0 1 1 2 10M12 7v6l4 2");
glyph!(KEYS, "M4 5h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V7q0-2 2-2ZM6 9h.1m3.9 0h.1m3.9 0h.1m3.9 0h.1M6 12h.1m3.9 0h.1m3.9 0h.1m3.9 0h.1M8 15h8");
glyph!(HAND, "M7 12V6a1.6 1.6 0 0 1 3.2 0v5-7a1.6 1.6 0 0 1 3.2 0v7-6a1.6 1.6 0 0 1 3.2 0v7-4a1.6 1.6 0 0 1 3.2 0v7a7 7 0 0 1-12 5l-5-6a1.8 1.8 0 0 1 2.5-2.5L7 13Z");
glyph!(
    MIC,
    "M9 5a3 3 0 0 1 6 0v7a3 3 0 0 1-6 0ZM5 10v2a7 7 0 0 0 14 0v-2M12 19v3"
);
glyph!(SPEECH, "M3 10v4m4-8v12m5-16v20m5-16v12m4-8v4");
glyph!(POWER, "M12 2v10M7 5a9 9 0 1 0 10 0");
glyph!(PIN, "M8 3h9l-1 7 3 4v1H5v-1l4-4ZM12 15v7");
glyph!(CURSOR, "M4 3l16 10-7 1-3 7Z");
glyph!(STOP, "M4 9l5-5h6l5 5v6l-5 5H9l-5-5ZM10 10h4v4h-4Z");
glyph!(
    SPEAKER,
    "M3 9h4l5-4v14l-5-4H3ZM16 9a4 4 0 0 1 0 6M19 6a8 8 0 0 1 0 12"
);
glyph!(
    ROUTE,
    "M4 4h6v6H4zM14 14h6v6h-6zM10 7h5q2 0 2 2v5M7 10v5q0 2 2 2h5"
);
glyph!(
    BOOK,
    "M6 3h13v18H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm-2 16a2 2 0 0 1 2-2h13M9 8h6m-6 4h4"
);
glyph!(CHART, "M4 4v16h17M9 15v-4m5 4V5m5 10V8");
glyph!(
    BRAVE,
    "M3 7l1-4 4 1 4-2 4 2 4-1 1 4-2 10-7 5-7-5ZM6 8l3 1 1 4-2 2 4 3 4-3-2-2 1-4 3-1M10 13h4"
);
glyph!(
    CHROME,
    "M12 2a10 10 0 1 0 0 20 10 10 0 1 0 0-20ZM12 8a4 4 0 1 0 0 8 4 4 0 1 0 0-8ZM12 8h9M8.5 14 4 6.2M15.5 14l-4.6 7.9"
);
#[cfg(target_os = "macos")]
glyph!(
    SPOTIFY,
    "M12 2a10 10 0 1 0 0 20 10 10 0 1 0 0-20ZM5.8 9q6.4-2 12.6 1M6.5 12q5.7-1.8 11 .9M7.5 15q4.6-1.3 8.6.8"
);
#[cfg(target_os = "macos")]
glyph!(
    MUSIC,
    "M9 17.5a3.5 2.5 0 1 1-7 0 3.5 2.5 0 1 1 7 0ZM21 15.5a3.5 2.5 0 1 1-7 0 3.5 2.5 0 1 1 7 0ZM9 17.5V5l12-2v12.5M9 9l12-2"
);
#[cfg(any(target_os = "macos", windows))]
glyph!(
    PHONE,
    "M7 2h10q2 0 2 2v16q0 2-2 2H7q-2 0-2-2V4q0-2 2-2ZM10 18.5h4"
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Binding {
    Talk,
    Command,
    Paste,
    Stop,
}

impl Binding {
    pub const ALL: [Self; 4] = [Self::Talk, Self::Command, Self::Paste, Self::Stop];

    fn value(self, cfg: &Settings) -> &str {
        match self {
            Self::Talk => &cfg.talk_hotkey,
            Self::Command => &cfg.command_hotkey,
            Self::Paste => &cfg.paste_hotkey,
            Self::Stop => &cfg.kill_hotkey,
        }
    }

    fn parse(self, key: &str) -> haste_core::error::Result<Chord> {
        match self {
            Self::Command => parse_command_chord(key),
            _ => parse_chord(key),
        }
    }

    pub fn recorders(cfg: &Settings) -> [ShortcutRecorderState; Self::ALL.len()] {
        Self::ALL.map(|b| ShortcutRecorderState::new(b.value(cfg).parse().ok()))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Paint {
    pub k: &'static Kit,
    pub hair: f32,
}

impl Paint {
    pub fn new(env: rune::Env, theme: Theme) -> Self {
        static KITS: [OnceLock<Kit>; 4] = [const { OnceLock::new() }; 4];
        let dark = match theme {
            Theme::System => env.system_dark,
            Theme::Light => false,
            Theme::Dark => true,
        };
        let index = 2 * dark as usize + rune::theme::blends_srgb() as usize;
        let k = KITS[index].get_or_init(|| {
            let mut k = rune_theme_opencode::kit(dark).clone();
            if dark {
                k.c.bg_deep = Color::srgb(0x131318);
                k.c.bg_base = Color::srgb(0x16161c);
                k.c.layer_01 = Color::srgb(0x202026);
                k.c.layer_02 = Color::srgb(0x292930);
                k.c.layer_03 = Color::srgb(0x36363f);
                k.c.bg_button_neutral = k.c.layer_03;
                k.c.border_muted = Color::srgb(0x313139);
                k.c.border_base = Color::srgb(0x42414c);
                k.c.text_base = Color::srgb(0xf7f7fc);
                k.c.text_muted = Color::srgb(0xb1b0bc);
                k.c.text_faint = Color::srgb(0x9594a4);
                k.c.icon_muted = k.c.text_faint;
                k.c.icon_base = Color::srgb(0xc3c2d0);
                k.c.text_accent = Color::srgb(0xcbbfff);
            } else {
                k.c.bg_deep = Color::srgb(0xf7f7fb);
                k.c.bg_base = Color::srgb(0xfdfdff);
                k.c.text_base = Color::srgb(0x191a28);
                k.c.text_muted = Color::srgb(0x55576a);
                k.c.text_faint = Color::srgb(0x656679);
                k.c.icon_muted = k.c.text_muted;
                k.c.border_muted = Color::srgb(0xe1e2eb);
                k.c.layer_01 = Color::srgb(0xffffff);
                k.c.layer_02 = Color::srgb(0xf1eff7);
                k.c.layer_03 = Color::srgb(0xe7e4f1);
                k.c.bg_button_neutral = k.c.layer_03;
                k.c.text_accent = Color::srgb(0x6542b8);
            }
            k.c.bg_accent = Color::srgb(0x8461dc);
            k.c.icon_accent = k.c.text_accent;
            k.c.border_focus = k.c.text_accent;
            k.ty.ui = TextStyle::new(13.5, 470.0).lh(19.0);
            k.ty.ui_medium = TextStyle::new(13.5, 545.0).lh(19.0);
            k.ty.mono = k.ty.text_xsmall;
            k
        });
        Self {
            k,
            hair: 1.0 / env.scale,
        }
    }

    pub fn success(self) -> Color {
        Color::srgb(if self.k.dark { 0x77dabc } else { 0x09755c })
    }

    pub fn page(self, key: &str) -> El {
        col()
            .key(key)
            .grow(1.0)
            .min_h(0.0)
            .px(32.0)
            .pb(32.0)
            .gap(26.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
    }

    pub fn section(self, label: &str, content: El) -> El {
        col()
            .gap(10.0)
            .child(
                text(label)
                    .font(TextStyle::new(14.0, 620.0).lh(20.0))
                    .color(self.k.c.text_base)
                    .role("heading"),
            )
            .child(content)
    }

    pub fn surface(self, key: &str) -> El {
        col().key(key).fill(self.k.c.layer_01).radius(12.0)
    }

    pub fn divider(self) -> El {
        el().h(self.hair)
            .ml(44.0)
            .mr(16.0)
            .fill(self.k.c.border_muted)
            .a11y_hidden()
    }

    pub fn group(self, key: &str, rows: impl IntoIterator<Item = El>) -> El {
        let mut group = self.surface(key);
        for (i, item) in rows.into_iter().enumerate() {
            if i != 0 {
                group = group.child(self.divider());
            }
            group = group.child(item);
        }
        group
    }

    pub fn caption(self, copy: &str) -> El {
        text(copy)
            .font(TextStyle::new(12.5, 410.0).lh(18.0))
            .color(self.k.c.text_muted)
            .wrap()
    }

    pub fn value(self, copy: &str) -> El {
        text(copy)
            .font(self.k.ty.ui_medium)
            .color(self.k.c.text_base)
            .max_w(300.0)
            .truncate()
    }

    pub fn item(self, glyph: &'static Icon, label: &str, detail: &str, control: El) -> El {
        self.row(
            icon(glyph, 16.0).color(self.k.c.icon_base).a11y_hidden(),
            label,
            detail,
            control,
        )
    }

    pub fn row(self, lead: El, label: &str, detail: &str, control: El) -> El {
        let mut copy = col().min_w(0.0).grow(1.0).gap(2.0).child(
            text(label)
                .font(TextStyle::new(14.0, 500.0).lh(20.0))
                .color(self.k.c.text_base)
                .wrap(),
        );
        if !detail.is_empty() {
            copy = copy.child(self.caption(detail));
        }
        row()
            .min_h(if detail.is_empty() { 54.0 } else { 68.0 })
            .px(16.0)
            .py(8.0)
            .gap(12.0)
            .center_y()
            .child(lead)
            .child(copy)
            .child(control)
    }

    pub fn switch(
        self,
        glyph: &'static Icon,
        label: &'static str,
        detail: &str,
        on: bool,
        flip: impl Fn(&mut Settings) + 'static,
    ) -> El {
        self.action_switch(glyph, label, detail, on, move |s| {
            flip(&mut s.settings);
            s.save();
        })
    }

    pub fn action_switch(
        self,
        glyph: &'static Icon,
        label: &'static str,
        detail: &str,
        on: bool,
        press: impl Fn(&mut SettingsState) + 'static,
    ) -> El {
        let control = Switch::new(on).build(self.k).focusable(false).a11y_hidden();
        self.item(glyph, label, detail, control)
            .key(label)
            .role("switch")
            .label(label)
            .checked(on)
            .focusable(true)
            .focus_ring(1.5, -1.0, self.k.c.border_focus)
            .radius(self.k.radius.md)
            .hover(self.k.c.hover)
            .press(self.k.c.pressed)
            .on_press(move |s: &mut SettingsState, _: &mut Tx| press(s))
    }

    pub fn button(self, label: &str, press: impl Fn(&mut SettingsState) + 'static) -> El {
        Button::new(label)
            .variant(ButtonVariant::Neutral)
            .on_press(press)
            .build(self.k)
    }

    pub fn select(
        self,
        s: &SettingsState,
        layer: &mut Vec<El>,
        label: &'static str,
        menu: Select,
        current: &str,
        apply: fn(&mut Settings, &str),
    ) -> El {
        menu.label(label)
            .current(Some(current))
            .placeholder(current)
            .open(s.menu == Some(label))
            .on_toggle(move |s: &mut SettingsState| {
                s.menu = (s.menu != Some(label)).then_some(label)
            })
            .on_close(|s: &mut SettingsState| s.menu = None)
            .on_choose(move |s: &mut SettingsState, v: &str, _: &mut Tx| {
                s.menu = None;
                apply(&mut s.settings, v);
                s.save();
            })
            .build(self.k, layer)
            .max_w(320.0)
    }

    pub fn notice(self, note: &str) -> El {
        row()
            .key("notice")
            .px(16.0)
            .py(8.0)
            .center_y()
            .gap(10.0)
            .role("status")
            .fill(self.k.c.layer_01)
            .child(self.caption(note).min_w(0.0).grow(1.0))
            .child(self.button("Dismiss", |s| s.notice = None))
    }

    pub fn field(
        self,
        label: &'static str,
        edit: &TextEdit,
        access: fn(&mut SettingsState) -> &mut TextEdit,
    ) -> El {
        let k = self.k;
        rune_kit::TextInput::new(edit)
            .label(label)
            .placeholder(label)
            .on_edit(access)
            .build(k)
            .key(label)
    }

    pub(super) fn keycap(self, key: &str) -> El {
        let k = self.k;
        el().radius(5.0)
            .fill(k.c.layer_03)
            .min_w(26.0)
            .h(25.0)
            .px(8.0)
            .center()
            .border(self.hair, k.c.border_base)
            .child(
                text(key)
                    .font(TextStyle::new(12.5, 560.0))
                    .color(k.c.text_base),
            )
    }

    pub(super) fn shortcut(self, s: &SettingsState, binding: Binding) -> El {
        let rec = &s.shortcuts[binding as usize];
        let (glyph, title, hint) = match binding {
            Binding::Talk => (
                &KEYS,
                "Dictation shortcut",
                "Start anywhere. Select a text box before you finish speaking.",
            ),
            Binding::Command => (
                &ROUTE,
                "Command shortcut",
                if cfg!(target_os = "macos") && rec.is_recording() {
                    "Press a shortcut, or hold Option and Command together and release."
                } else {
                    "Give a command or ask a question from any app."
                },
            ),
            Binding::Paste => (
                &BOOK,
                "Paste last dictation",
                "Insert the last dictation into a text field again.",
            ),
            Binding::Stop => (&STOP, "Emergency stop", "Cancel recording and stop work."),
        };
        let k = self.k;
        let mut tray = row()
            .gap(4.0)
            .padding(3.0)
            .radius(8.0)
            .fill(k.c.bg_deep)
            .focus_ring(1.5, 1.0, k.c.border_focus)
            .hover(k.c.hover)
            .press(k.c.pressed);
        // Rune accelerators require a non-modifier key. Use Haste’s own label
        // for standalone modifiers and Option+Command, including on restore.
        let custom = (!rec.is_recording() && rec.shortcut().is_none())
            .then(|| shortcut_label(binding.value(&s.settings)));
        let keys = if let Some(label) = &custom {
            label.split('+').map(str::to_owned).collect()
        } else {
            rec.keycaps()
        };
        if keys.is_empty() {
            tray = tray.child(
                text(if rec.is_recording() {
                    "Press shortcut…"
                } else {
                    "Record shortcut"
                })
                .px(6.0)
                .font(k.ty.ui)
                .color(k.c.text_accent),
            );
        }
        for key in keys {
            tray = tray.child(self.keycap(&key));
        }
        let recorder = decorate_control(
            tray,
            title,
            rec,
            Some(title.into()),
            (
                custom.as_deref().unwrap_or("Record shortcut"),
                "Press shortcut",
            ),
            "Press a shortcut. Escape cancels.",
            false,
        )
        .on_press(move |s: &mut SettingsState| {
            s.cancel_recording();
            s.shortcuts[binding as usize].begin();
            set_recording_shortcut(true);
        })
        .on_physical_input(move |s: &mut SettingsState, input, _| s.record_key(binding, input));
        let error = rec.error().map(ToString::to_string);
        self.item(glyph, title, error.as_deref().unwrap_or(hint), recorder)
    }
}

impl SettingsState {
    pub(crate) fn recording_shortcut(&self) -> bool {
        self.shortcuts.iter().any(|rec| rec.is_recording())
    }

    pub(crate) fn cancel_recording(&mut self) {
        if self.recording_shortcut() {
            for rec in &mut self.shortcuts {
                rec.cancel();
            }
            self.pending_modifier = None;
            set_recording_shortcut(false);
        }
    }

    fn record_key(&mut self, binding: Binding, event: &PhysicalInput) -> bool {
        let index = binding as usize;
        let recording = self.shortcuts[index].is_recording();
        // A modifier may start a chord. Only bind it after a clean release.
        if recording && matches!(binding, Binding::Talk | Binding::Command) {
            if let PhysicalInput::Key {
                key,
                mods,
                pressed,
                repeat: false,
                ..
            } = event
            {
                use PhysicalKeyCode::*;
                // macOS can send the physical edge before updating its flags.
                // Check the *other* modifier, not the one changing right now.
                let command = mods.logo || (cfg!(target_os = "macos") && mods.cmd);
                let pair = cfg!(any(windows, target_os = "macos"))
                    && binding == Binding::Command
                    && !mods.ctrl
                    && match key {
                        AltLeft => command,
                        AltRight => cfg!(target_os = "macos") && command,
                        SuperLeft | SuperRight => mods.alt,
                        _ => false,
                    };
                let candidate = match key {
                    _ if pair => Some(if cfg!(windows) { "alt+win" } else { "alt+cmd" }),
                    AltLeft if !mods.ctrl && !command => Some("leftalt"),
                    ControlRight if !mods.alt && !command => Some("rightctrl"),
                    _ => None,
                }
                .filter(|_| !mods.shift);
                if *pressed {
                    self.pending_modifier = candidate;
                } else if let Some(key) = self
                    .pending_modifier
                    .take()
                    .filter(|k| Some(*k) == candidate)
                {
                    let result = self.bind(binding, key);
                    self.shortcuts[index].finish_change(None, result);
                    if !self.shortcuts[index].is_recording() {
                        set_recording_shortcut(false);
                    }
                    return true;
                }
            }
        }
        let step = self.shortcuts[index].step_physical(event, false, true);
        match step {
            ShortcutStep::Pass => return false,
            ShortcutStep::Consumed => {}
            ShortcutStep::Propose(next) => {
                let result = next
                    .as_ref()
                    .ok_or_else(|| ShortcutError::InvalidAccelerator("Shortcut required".into()))
                    .and_then(|key| self.bind(binding, &key.to_string()));
                self.shortcuts[index].finish_change(next, result);
            }
        }
        if recording && !self.shortcuts[index].is_recording() {
            self.pending_modifier = None;
            set_recording_shortcut(false);
        }
        true
    }

    fn bind(&mut self, binding: Binding, key: &str) -> Result<(), ShortcutError> {
        let chord = binding
            .parse(key)
            .map_err(|e| ShortcutError::InvalidAccelerator(e.message))?;
        if Binding::ALL.into_iter().any(|other| {
            other != binding
                && other
                    .parse(other.value(&self.settings))
                    .is_ok_and(|existing| existing.same_key(&chord))
        }) {
            return Err(ShortcutError::Conflict);
        }
        let cfg = &mut self.settings;
        let slot = match binding {
            Binding::Talk => &mut cfg.talk_hotkey,
            Binding::Command => &mut cfg.command_hotkey,
            Binding::Paste => &mut cfg.paste_hotkey,
            Binding::Stop => &mut cfg.kill_hotkey,
        };
        *slot = chord.label();
        self.save();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_shortcut_conflicts_work_both_ways_and_use_physical_keys() {
        let mut s = SettingsState::new(
            Settings {
                talk_hotkey: "leftalt".into(),
                paste_hotkey: "alt+return".into(),
                kill_hotkey: "ctrl+esc".into(),
                command_hotkey: "shift+return".into(),
                ..Default::default()
            },
            vec![],
            UiActions {
                dispatch: Arc::new(|_| panic!("a conflict must not save")),
            },
        );
        for (other, key) in [
            (Binding::Talk, "leftalt"),
            (Binding::Paste, "alt+enter"),
            (Binding::Stop, "ctrl+escape"),
        ] {
            assert_eq!(s.bind(Binding::Command, key), Err(ShortcutError::Conflict));
            assert_eq!(s.bind(other, "shift+enter"), Err(ShortcutError::Conflict));
        }
    }
}
