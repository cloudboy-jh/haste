//! Global voice, paste and kill shortcuts. The session handles holds,
//! tap-to-toggle, double-press lock and steering. Modifier-only gestures
//! remain provisional until release: they may still become native shortcuts.

use crate::error::{Error, Result};
use crate::storage::Settings;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::mpsc;

/// How long after key-up a second press still counts as a double-tap.
pub const DOUBLE_TAP_MS: u64 = 320;

const LEFT_ALT: u32 = 0xA4; // VK_LMENU, not the side-independent VK_MENU.
const RIGHT_CTRL: u32 = 0xA3;

fn standalone(vk: u32) -> bool {
    matches!(vk, LEFT_ALT | RIGHT_CTRL)
}

pub fn solo_label(key: &str) -> Option<&'static str> {
    let key = key.trim();
    if key.eq_ignore_ascii_case("leftalt") {
        Some(if cfg!(target_os = "macos") {
            "Left Option"
        } else {
            "Left Alt"
        })
    } else if key.eq_ignore_ascii_case("rightctrl") || key.eq_ignore_ascii_case("rightcontrol") {
        Some(if cfg!(target_os = "macos") {
            "Right Control"
        } else {
            "Right Ctrl"
        })
    } else {
        None
    }
}

pub fn shortcut_label(key: &str) -> std::borrow::Cow<'_, str> {
    if let Some(label) = solo_label(key) {
        return label.into();
    }
    #[cfg(windows)]
    if key.eq_ignore_ascii_case("alt+win") {
        return "Left Alt+Win".into();
    }
    {
        let mut label = String::with_capacity(key.len() + 8);
        for token in key.split('+').map(str::trim).filter(|s| !s.is_empty()) {
            if !label.is_empty() {
                label.push('+');
            }
            let start = label.len();
            label.push_str(token);
            label[start..].make_ascii_lowercase();
            let name = match &label[start..] {
                "ctrl" | "control" => {
                    if cfg!(target_os = "macos") {
                        "Control"
                    } else {
                        "Ctrl"
                    }
                }
                "alt" | "option" => {
                    if cfg!(target_os = "macos") {
                        "Option"
                    } else {
                        "Alt"
                    }
                }
                "shift" => "Shift",
                "cmd" | "command" | "win" | "meta" | "super" => {
                    if cfg!(target_os = "macos") {
                        "Command"
                    } else {
                        "Win"
                    }
                }
                _ => {
                    label[start..].make_ascii_uppercase();
                    continue;
                }
            };
            label.truncate(start);
            label.push_str(name);
        }
        label.into()
    }
}

// Odd while Settings owns the keyboard. A generation change also invalidates
// a hold that spans the entire recorder interaction, even between key events.
static RECORDER: AtomicUsize = AtomicUsize::new(0);

// Only the session knows about locked, hands-free and rejected captures.
// Don't reserve Escape globally or wait on the session from a keyboard hook.
static LISTENING: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_listening(listening: bool) {
    LISTENING.store(listening, Ordering::Relaxed);
}

/// Suspend global shortcut activation while Settings records a binding.
pub fn set_recording_shortcut(recording: bool) {
    let _ = RECORDER.try_update(Ordering::Relaxed, Ordering::Relaxed, |generation| {
        (generation & 1 != recording as usize).then(|| generation.wrapping_add(1))
    });
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Empty for a modifier-only pair; both flags describe the gesture.
    pub key: String,
    #[serde(skip)]
    pub vk: u32,
}

impl Chord {
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("ctrl");
        }
        if self.alt {
            parts.push("alt");
        }
        if self.shift {
            parts.push("shift");
        }
        if self.win {
            parts.push(if cfg!(target_os = "macos") {
                "cmd"
            } else {
                "win"
            });
        }
        if !self.key.is_empty() {
            parts.push(&self.key);
        }
        parts.join("+")
    }

    /// Compare physical shortcuts, including aliases such as Return and Enter.
    pub fn same_key(&self, other: &Self) -> bool {
        (self.ctrl, self.alt, self.shift, self.win, self.vk)
            == (other.ctrl, other.alt, other.shift, other.win, other.vk)
    }

    fn modifier_count(&self) -> usize {
        [self.ctrl, self.alt, self.shift, self.win]
            .iter()
            .filter(|b| **b)
            .count()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Talk {
    Dictation,
    Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyEvent {
    Down(Talk),
    /// Begin listening, but don't commit a lock or stop until a clean Up.
    /// Adding the command modifier promotes the same held recording.
    SoloDown(Talk),
    /// The provisional press became a chord. Leave any running task alone.
    Discard(Talk),
    Up(Talk),
    /// Escape cancels only the unsubmitted recording, not running tasks.
    Cancel,
    PasteLast,
    Kill,
    /// A detached listener can no longer deliver the end of a gesture.
    #[cfg(target_os = "macos")]
    Unavailable,
}

/// Bare letters steal typing everywhere. Only F-keys and the two
/// side-specific standalone voice modifiers can be used without a chord.
pub fn parse_chord(s: &str) -> Result<Chord> {
    parse(s, false)
}

/// Only Command accepts the Alt+Win or Option+Command modifier pair.
pub fn parse_command_chord(s: &str) -> Result<Chord> {
    parse(s, cfg!(any(windows, target_os = "macos")))
}

fn parse(s: &str, allow_option_command: bool) -> Result<Chord> {
    let mut chord = Chord {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        key: String::new(),
        vk: 0,
    };
    let mut count = 0;
    for token in s.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        if !chord.key.is_empty() {
            return Err(chord_error(s));
        }
        count += 1;
        let token = token.to_ascii_lowercase();
        match token.as_str() {
            "ctrl" | "control" => chord.ctrl = true,
            "alt" | "option" => chord.alt = true,
            "shift" => chord.shift = true,
            "win" | "meta" | "super" | "cmd" | "command" => chord.win = true,
            _ => chord.key = token,
        }
    }
    if count == 0 {
        return Err(chord_error(s));
    }
    if chord.key.is_empty() {
        if allow_option_command && count == 2 && chord.alt && chord.win {
            return Ok(chord);
        }
        return Err(Error::with_fix(
            format!("hotkey `{s}` has no key, only modifiers"),
            "try something like `ctrl+alt+space`",
        ));
    }
    let vk = vk_for_key(&chord.key).ok_or_else(|| {
        Error::with_fix(
            format!("unknown key `{}` in hotkey `{s}`", chord.key),
            "supported keys: a–z, 0–9, f1–f24, leftalt, rightctrl, space, tab, enter, esc, arrows, punctuation",
        )
    })?;
    chord.vk = vk;
    #[cfg(target_os = "macos")]
    if chord.win
        && !chord.ctrl
        && !chord.shift
        && matches!((chord.alt, vk), (true, 0x1B) | (false, 0x09 | 0x20))
    {
        return Err(Error::new(
            "Choose a shortcut that isn’t reserved by macOS.",
        ));
    }

    let is_fkey = (0x70..=0x87).contains(&vk);
    if standalone(vk) {
        if chord.modifier_count() != 0 {
            return Err(Error::new(format!("{} must be used on its own", chord.key)));
        }
    } else if chord.modifier_count() == 0 && !is_fkey {
        return Err(Error::with_fix(
            format!("hotkey `{s}` needs a modifier"),
            "use a modifier, an F-key, `leftalt` or `rightctrl`",
        ));
    }
    Ok(chord)
}

fn chord_error(s: &str) -> Error {
    Error::with_fix(
        format!("could not parse hotkey `{s}`"),
        "use `ctrl+alt+space`-style chords: modifiers first, one key last",
    )
}

fn vk_for_key(key: &str) -> Option<u32> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        match c {
            'a'..='z' => return Some(0x41 + (c as u32 - 'a' as u32)),
            '0'..='9' => return Some(0x30 + (c as u32 - '0' as u32)),
            _ => {}
        }
    }
    let vk = match key {
        "leftalt" => LEFT_ALT,
        "rightctrl" | "rightcontrol" => RIGHT_CTRL,
        "space" => 0x20,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "escape" | "esc" => 0x1B,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "`" | "backtick" | "backquote" => 0xC0,
        "-" | "minus" => 0xBD,
        "=" | "equals" | "equal" => 0xBB,
        "[" | "leftbracket" | "bracketleft" => 0xDB,
        "]" | "rightbracket" | "bracketright" => 0xDD,
        "\\" | "backslash" => 0xDC,
        ";" | "semicolon" => 0xBA,
        "'" | "quote" => 0xDE,
        "," | "comma" => 0xBC,
        "." | "period" => 0xBE,
        "/" | "slash" => 0xBF,
        _ => {
            let f = key.strip_prefix('f')?.parse::<u32>().ok()?;
            if (1..=24).contains(&f) {
                0x70 + (f - 1)
            } else {
                return None;
            }
        }
    };
    Some(vk)
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Hotkeys;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::Hotkeys;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Voice(Talk),
    Kill,
    Paste,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Voice(Talk::Dictation) => "talk",
            Self::Voice(Talk::Command) => "command",
            Self::Kill => "kill",
            Self::Paste => "paste last",
        }
    }
}

fn validate(bindings: &[(Role, &Chord)]) -> Result<()> {
    for (i, &(role, key)) in bindings.iter().enumerate() {
        if standalone(key.vk) && !matches!(role, Role::Voice(_)) {
            return Err(Error::new(format!(
                "Choose a chord or F-key for {}. Standalone modifiers are only available for voice.",
                role.name()
            )));
        }
        if let Some((other, _)) = bindings[..i].iter().find(|(_, c)| c.same_key(key)) {
            return Err(Error::new(format!(
                "Choose different shortcuts for {} and {}.",
                other.name(),
                role.name()
            )));
        }
    }
    Ok(())
}

fn configured(
    settings: &Settings,
    bind: impl FnOnce(&[(Role, &Chord)]) -> Result<()>,
) -> Result<()> {
    let keys = [
        (
            Role::Voice(Talk::Dictation),
            &parse_chord(&settings.talk_hotkey)?,
        ),
        (
            Role::Voice(Talk::Command),
            &parse_command_chord(&settings.command_hotkey)?,
        ),
        (Role::Paste, &parse_chord(&settings.paste_hotkey)?),
        (Role::Kill, &parse_chord(&settings.kill_hotkey)?),
    ];
    validate(&keys)?;
    bind(&keys)
}

/// Check shortcut syntax, physical key support and conflicts even when the
/// OS listener is detached. Registration conflicts still require a live bind.
pub fn validate_configured(settings: &Settings) -> Result<()> {
    #[cfg(target_os = "macos")]
    let check = macos::validate_bindings;
    #[cfg(not(target_os = "macos"))]
    let check = |_: &[(Role, &Chord)]| Ok(());
    configured(settings, check)
}

impl Hotkeys {
    pub fn spawn_configured(
        settings: &Settings,
    ) -> Result<(Self, mpsc::UnboundedReceiver<HotkeyEvent>)> {
        let (mut listener, rx) = Self::listen()?;
        listener.rebind_configured(settings)?;
        Ok((listener, rx))
    }

    /// Keep the previous bindings and session channel intact on any error.
    pub fn rebind_configured(&mut self, settings: &Settings) -> Result<()> {
        configured(settings, |keys| self.bind(keys))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub struct Hotkeys;

#[cfg(not(any(windows, target_os = "macos")))]
impl Hotkeys {
    pub fn listen() -> Result<(Self, mpsc::UnboundedReceiver<HotkeyEvent>)> {
        Err(Error::new(
            "Global hotkeys are not available on this platform",
        ))
    }

    fn bind(&mut self, _bindings: &[(Role, &Chord)]) -> Result<()> {
        Err(Error::new(
            "Global hotkeys are not available on this platform",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_chords() {
        let chord = parse_chord("ctrl+alt+space").unwrap();
        assert!(chord.ctrl && chord.alt && !chord.shift && !chord.win);
        assert_eq!(chord.key, "space");
        assert_eq!(chord.vk, 0x20);
        assert_eq!(chord.label(), "ctrl+alt+space");

        let chord = parse_chord("Ctrl + Alt + K").unwrap();
        assert_eq!(chord.vk, 0x4B);

        let chord = parse_chord("win+shift+f5").unwrap();
        assert_eq!(chord.vk, 0x74);
    }

    #[test]
    fn left_alt_is_a_distinct_standalone_binding() {
        let chord = parse_chord(" LeftAlt ").unwrap();
        assert_eq!(chord.label(), "leftalt");
        assert_eq!(chord.vk, 0xA4);
        for invalid in [
            "alt",
            "rightalt",
            "ctrl+leftalt",
            "leftalt+k",
            "alt+leftalt",
        ] {
            assert!(parse_chord(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn modifiers_are_voice_only_and_aliases_cannot_shadow_another_role() {
        let ctrl = parse_chord("RightCtrl").unwrap();
        assert!(parse_chord("alt+rightctrl").is_err());
        assert!(validate(&[(Role::Voice(Talk::Dictation), &ctrl)]).is_ok());
        for role in [Role::Kill, Role::Paste] {
            assert!(validate(&[(role, &ctrl)]).is_err());
        }
        let first = parse_chord("ctrl+return").unwrap();
        let second = parse_chord("control+enter").unwrap();
        assert!(validate(&[
            (Role::Voice(Talk::Dictation), &first),
            (Role::Kill, &second)
        ])
        .is_err());
    }

    #[test]
    fn talk_and_command_are_independent_of_legacy_voice_shortcuts() {
        let mut settings: Settings = serde_json::from_str(
            r#"{
                "activation_behavior": "smart",
                "talk_hotkey": "Shift+Control+Option+A",
                "command_hotkey": "Control+Shift+Return",
                "agent_hotkey": "f8",
                "dictation_hotkey": "rightctrl"
            }"#,
        )
        .unwrap();
        configured(&settings, |keys| {
            let mut voice = keys
                .iter()
                .filter(|(role, _)| matches!(role, Role::Voice(_)));
            let (role, key) = voice.next().unwrap();
            assert!(*role == Role::Voice(Talk::Dictation));
            assert_eq!(key.label(), "ctrl+alt+shift+a");
            let (role, key) = voice.next().unwrap();
            assert!(*role == Role::Voice(Talk::Command));
            assert!(key.same_key(&parse_chord("shift+ctrl+enter").unwrap()));
            assert!(voice.next().is_none());
            Ok(())
        })
        .unwrap();
        settings.paste_hotkey = "ctrl+alt+shift+a".into();
        assert!(configured(&settings, |_| panic!("conflicting rebind reached the OS")).is_err());
    }

    #[test]
    fn command_cannot_shadow_talk_paste_or_kill() {
        let mut settings = Settings {
            talk_hotkey: "ctrl+return".into(),
            paste_hotkey: "ctrl+shift+v".into(),
            kill_hotkey: "alt+esc".into(),
            ..Settings::default()
        };
        for alias in ["control+enter", "Shift+Control+V", "Option+Escape"] {
            settings.command_hotkey = alias.into();
            assert!(configured(&settings, |_| panic!("conflict reached the OS")).is_err());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn force_quit_app_switching_and_spotlight_stay_with_macos() {
        for key in ["option+cmd+escape", "command+tab", "cmd+space"] {
            assert!(parse_command_chord(key).is_err());
            assert!(parse_chord(key).is_err());
        }
    }

    #[test]
    fn only_command_accepts_the_platform_modifier_pair() {
        for alias in [
            "alt+cmd",
            "Command + Option",
            "alt+win",
            "meta+ALT",
            "option+super",
        ] {
            assert!(parse_chord(alias).is_err());
            #[cfg(target_os = "macos")]
            {
                let chord = parse_command_chord(alias).unwrap();
                assert_eq!(chord.label(), "alt+cmd");
                assert_eq!(parse_command_chord(&chord.label()).unwrap(), chord);
            }
            #[cfg(windows)]
            {
                let chord = parse_command_chord(alias).unwrap();
                assert_eq!(chord.label(), "alt+win");
                assert_eq!(shortcut_label(&chord.label()), "Left Alt+Win");
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            assert!(parse_command_chord(alias).is_err());
        }
        for invalid in [
            "alt",
            "cmd",
            "alt+ctrl",
            "alt+shift+cmd",
            "option+alt+cmd",
            "a",
        ] {
            assert!(parse_command_chord(invalid).is_err());
        }
        for key in [
            "ctrl+shift+space",
            "Command+Option+K",
            "leftalt",
            "rightctrl",
            "f9",
        ] {
            let chord = parse_command_chord(key).unwrap();
            assert_eq!(parse_command_chord(&chord.label()).unwrap(), chord);
        }
    }

    #[test]
    fn recorder_punctuation_aliases_bind_and_cannot_shadow_another_shortcut() {
        for (alias, symbol) in [
            ("backquote", "`"),
            ("equal", "="),
            ("bracketleft", "["),
            ("bracketright", "]"),
        ] {
            let mut settings = Settings {
                command_hotkey: format!("ctrl+{alias}"),
                ..Settings::default()
            };
            validate_configured(&settings).unwrap();
            settings.paste_hotkey = format!("ctrl+{symbol}");
            assert!(validate_configured(&settings).is_err());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn detached_validation_checks_mac_keys_and_the_pair_has_a_readable_label() {
        let settings = Settings {
            command_hotkey: "f24".into(),
            ..Settings::default()
        };
        assert!(validate_configured(&settings).is_err());
        assert_eq!(shortcut_label("alt+cmd"), "Option+Command");
    }

    #[test]
    fn rejects_invalid_chords() {
        assert!(parse_chord("").is_err());
        assert!(parse_chord("ctrl+alt").is_err()); // modifiers only
        assert!(parse_chord("a").is_err()); // no modifier
        assert!(parse_chord("ctrl+notakey").is_err());
        assert!(parse_chord("space+ctrl").is_err()); // modifier after key
        assert!(parse_chord("ctrl+f25").is_err());
    }

    #[test]
    fn fkeys_pass_without_modifiers() {
        let chord = parse_chord("f9").unwrap();
        assert_eq!(chord.vk, 0x78);
    }
}
