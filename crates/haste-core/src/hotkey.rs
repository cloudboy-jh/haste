//! Global talk and kill shortcuts. The session handles holds, tap-to-toggle,
//! double-press lock and steering. A standalone modifier is provisional until
//! release: it may still become part of a native Windows shortcut.

use crate::error::{Error, Result};
use crate::storage::Settings;
use serde::Serialize;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;

/// How long after key-up a second press still counts as a double-tap.
pub const DOUBLE_TAP_MS: u64 = 320;

const LEFT_ALT: u32 = 0xA4; // VK_LMENU, not the side-independent VK_MENU.
const RIGHT_CTRL: u32 = 0xA3;

fn standalone(vk: u32) -> bool {
    matches!(vk, LEFT_ALT | RIGHT_CTRL)
}

// Odd while Settings owns the keyboard. A generation change also invalidates
// a hold that spans the entire recorder interaction, even between key events.
static RECORDER: AtomicUsize = AtomicUsize::new(0);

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
            parts.push("win");
        }
        parts.push(&self.key);
        parts.join("+")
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
    Smart,
    Agent,
    Dictation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyEvent {
    Down(Talk),
    /// Begin listening, but don't commit a lock or stop until a clean Up.
    SoloDown(Talk),
    /// The provisional press became a chord. Leave any running task alone.
    Discard(Talk),
    Up(Talk),
    PasteLast,
    Kill,
}

/// Bare letters steal typing everywhere. Only F-keys and the two
/// side-specific standalone voice modifiers can be used without a chord.
pub fn parse_chord(s: &str) -> Result<Chord> {
    let tokens: Vec<String> = s
        .split('+')
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return Err(chord_error(s));
    }

    let mut chord = Chord {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        key: String::new(),
        vk: 0,
    };
    let mut key_token: Option<String> = None;
    for (i, token) in tokens.iter().enumerate() {
        let is_modifier = match token.as_str() {
            "ctrl" | "control" => {
                chord.ctrl = true;
                true
            }
            "alt" | "option" => {
                chord.alt = true;
                true
            }
            "shift" => {
                chord.shift = true;
                true
            }
            "win" | "meta" | "super" | "cmd" | "command" => {
                chord.win = true;
                true
            }
            _ => false,
        };
        if !is_modifier {
            if i != tokens.len() - 1 {
                return Err(chord_error(s));
            }
            key_token = Some(token.clone());
        }
    }

    let Some(key_token) = key_token else {
        return Err(Error::with_fix(
            format!("hotkey `{s}` has no key, only modifiers"),
            "try something like `ctrl+alt+space`",
        ));
    };
    let vk = vk_for_key(&key_token).ok_or_else(|| {
        Error::with_fix(
            format!("unknown key `{key_token}` in hotkey `{s}`"),
            "supported keys: a–z, 0–9, f1–f24, leftalt, rightctrl, space, tab, enter, esc, arrows, punctuation",
        )
    })?;
    chord.key = key_token;
    chord.vk = vk;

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
        "`" | "backtick" => 0xC0,
        "-" | "minus" => 0xBD,
        "=" | "equals" => 0xBB,
        "[" | "leftbracket" => 0xDB,
        "]" | "rightbracket" => 0xDD,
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
            Self::Voice(Talk::Smart) => "talk",
            Self::Voice(Talk::Agent) => "agent",
            Self::Voice(Talk::Dictation) => "dictation",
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
        if let Some((other, _)) = bindings[..i].iter().find(|(_, c)| {
            (c.ctrl, c.alt, c.shift, c.win, c.vk) == (key.ctrl, key.alt, key.shift, key.win, key.vk)
        }) {
            return Err(Error::new(format!(
                "Choose different shortcuts for {} and {}.",
                other.name(),
                role.name()
            )));
        }
    }
    Ok(())
}

impl Hotkeys {
    /// Register a fixed pair for the shortcut diagnostic.
    pub fn spawn(
        talk: &Chord,
        kill: &Chord,
    ) -> Result<(Self, mpsc::UnboundedReceiver<HotkeyEvent>)> {
        let (mut listener, rx) = Self::listen()?;
        listener.apply(&[(Role::Voice(Talk::Smart), talk), (Role::Kill, kill)])?;
        Ok((listener, rx))
    }

    pub fn spawn_configured(
        talk: &Chord,
        kill: &Chord,
        settings: &Settings,
    ) -> Result<(Self, mpsc::UnboundedReceiver<HotkeyEvent>)> {
        let (mut listener, rx) = Self::listen()?;
        listener.configure(talk, kill, settings)?;
        Ok((listener, rx))
    }

    /// Keep the previous bindings and session channel intact on any error.
    pub fn rebind_configured(&mut self, settings: &Settings) -> Result<()> {
        self.configure(
            &parse_chord(&settings.talk_hotkey)?,
            &parse_chord(&settings.kill_hotkey)?,
            settings,
        )
    }

    fn configure(&mut self, talk: &Chord, kill: &Chord, settings: &Settings) -> Result<()> {
        self.apply(&[
            (Role::Voice(Talk::Smart), talk),
            (Role::Kill, kill),
            (
                Role::Voice(Talk::Agent),
                &parse_chord(&settings.agent_hotkey)?,
            ),
            (
                Role::Voice(Talk::Dictation),
                &parse_chord(&settings.dictation_hotkey)?,
            ),
            (Role::Paste, &parse_chord(&settings.paste_hotkey)?),
        ])
    }

    fn apply(&mut self, bindings: &[(Role, &Chord)]) -> Result<()> {
        validate(bindings)?;
        self.bind(bindings)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub struct Hotkeys;

#[cfg(not(any(windows, target_os = "macos")))]
impl Hotkeys {
    pub fn listen() -> Result<(Self, mpsc::UnboundedReceiver<HotkeyEvent>)> {
        Err(Error::new("Global hotkeys are not available on this platform"))
    }

    fn bind(&mut self, _bindings: &[(Role, &Chord)]) -> Result<()> {
        Err(Error::new("Global hotkeys are not available on this platform"))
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
        assert!(validate(&[(Role::Voice(Talk::Agent), &ctrl)]).is_ok());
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
