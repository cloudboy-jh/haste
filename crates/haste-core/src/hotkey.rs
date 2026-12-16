//! Global hold-to-talk hotkeys. Haste registers its own chords (Hex's built-in
//! hotkey always pastes on Windows). The listener emits `Down`, `Up` and
//! `Kill`; the press state machine in `session` derives hold, double-tap lock
//! and steering from those.
//!
//! Windows: `RegisterHotKey` with `MOD_NOREPEAT` on the listener thread's
//! queue; key-up is detected by polling `GetAsyncKeyState` (Win32 has no
//! key-up event for registered hotkeys).

use crate::error::{Error, Result};
use serde::Serialize;
use tokio::sync::mpsc;

/// How long after key-up a second press still counts as a double-tap.
pub const DOUBLE_TAP_MS: u64 = 320;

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
pub enum HotkeyEvent {
    Down,
    Up,
    Kill,
}

/// Parse `ctrl+alt+space`-style chords. A chord needs at least one modifier
/// or an F-key: bare letters steal typing everywhere.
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
            "supported keys: a–z, 0–9, f1–f24, space, tab, enter, esc, arrows, punctuation",
        )
    })?;
    chord.key = key_token;
    chord.vk = vk;

    let is_fkey = (0x70..=0x87).contains(&vk);
    if chord.modifier_count() == 0 && !is_fkey {
        return Err(Error::with_fix(
            format!("hotkey `{s}` needs a modifier"),
            "hold-to-talk chords start with ctrl, alt, shift or win",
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
pub struct Hotkeys {
    thread_id: u32,
    join: Option<std::thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl Hotkeys {
    /// Register the talk and kill chords and start the listener thread.
    pub fn spawn(talk: &Chord, kill: &Chord) -> Result<(Self, mpsc::UnboundedReceiver<HotkeyEvent>)> {
        let (tx, rx) = mpsc::unbounded_channel();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<std::result::Result<u32, String>>();
        let talk = talk.clone();
        let kill = kill.clone();
        let join = std::thread::Builder::new()
            .name("haste-hotkeys".to_string())
            .spawn(move || listener_thread(&talk, &kill, tx, ready_tx))
            .map_err(|e| Error::new(format!("could not start the hotkey thread: {e}")))?;

        match ready_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(thread_id)) => Ok((
                Self {
                    thread_id,
                    join: Some(join),
                },
                rx,
            )),
            Ok(Err(message)) => {
                let _ = join.join();
                Err(Error::with_fix(
                    message,
                    "pick another chord with `--hotkey` / `--kill-hotkey`, or close the app that holds it",
                ))
            }
            Err(_) => Err(Error::new("the hotkey thread did not start")),
        }
    }
}

#[cfg(windows)]
impl Drop for Hotkeys {
    fn drop(&mut self) {
        // WM_QUIT on the listener's queue: it unregisters and exits its thread.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                self.thread_id,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT,
                0,
                0,
            );
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(windows)]
fn listener_thread(
    talk: &Chord,
    kill: &Chord,
    tx: mpsc::UnboundedSender<HotkeyEvent>,
    ready_tx: std::sync::mpsc::Sender<std::result::Result<u32, String>>,
) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMessageW, MSG, WM_HOTKEY,
    };

    const ID_TALK: i32 = 1;
    const ID_KILL: i32 = 2;

    fn mods(chord: &Chord) -> u32 {
        let mut m = MOD_NOREPEAT;
        if chord.ctrl {
            m |= MOD_CONTROL;
        }
        if chord.alt {
            m |= MOD_ALT;
        }
        if chord.shift {
            m |= MOD_SHIFT;
        }
        if chord.win {
            m |= MOD_WIN;
        }
        m
    }

    unsafe {
        if RegisterHotKey(std::ptr::null_mut(), ID_TALK, mods(talk), talk.vk) == 0 {
            let _ = ready_tx.send(Err(format!(
                "could not register talk hotkey `{}`: {}",
                talk.label(),
                last_error_text()
            )));
            return;
        }
        if RegisterHotKey(std::ptr::null_mut(), ID_KILL, mods(kill), kill.vk) == 0 {
            UnregisterHotKey(std::ptr::null_mut(), ID_TALK);
            let _ = ready_tx.send(Err(format!(
                "could not register kill hotkey `{}`: {}",
                kill.label(),
                last_error_text()
            )));
            return;
        }
        let thread_id = windows_sys::Win32::System::Threading::GetCurrentThreadId();
        let _ = ready_tx.send(Ok(thread_id));

        let mut msg: MSG = std::mem::zeroed();
        loop {
            let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if r <= 0 {
                break;
            }
            if msg.message == WM_HOTKEY {
                match msg.wParam as i32 {
                    ID_TALK => {
                        if tx.send(HotkeyEvent::Down).is_err() {
                            break;
                        }
                        watch_release(talk.clone(), tx.clone());
                    }
                    ID_KILL => {
                        if tx.send(HotkeyEvent::Kill).is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }

        UnregisterHotKey(std::ptr::null_mut(), ID_TALK);
        UnregisterHotKey(std::ptr::null_mut(), ID_KILL);
    }
}

#[cfg(windows)]
fn last_error_text() -> String {
    let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
    if code == 1409 {
        "already registered by another app (error 1409)".to_string()
    } else {
        format!("Windows error {code}")
    }
}

/// Poll until every key of the chord is up, then report `Up`.
#[cfg(windows)]
fn watch_release(chord: Chord, tx: mpsc::UnboundedSender<HotkeyEvent>) {
    let _ = std::thread::Builder::new()
        .name("haste-hotkey-up".to_string())
        .spawn(move || loop {
            if !chord_any_down(&chord) {
                let _ = tx.send(HotkeyEvent::Up);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        });
}

#[cfg(windows)]
fn chord_any_down(chord: &Chord) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    let mut vks: Vec<u32> = vec![chord.vk];
    if chord.ctrl {
        vks.push(VK_CONTROL as u32);
    }
    if chord.alt {
        vks.push(VK_MENU as u32);
    }
    if chord.shift {
        vks.push(VK_SHIFT as u32);
    }
    if chord.win {
        vks.push(VK_LWIN as u32);
        vks.push(VK_RWIN as u32);
    }
    vks.iter().any(|vk| {
        let state = unsafe { GetAsyncKeyState(*vk as i32) };
        (state as u16 & 0x8000) != 0
    })
}

#[cfg(not(windows))]
pub struct Hotkeys;

#[cfg(not(windows))]
impl Hotkeys {
    pub fn spawn(
        _talk: &Chord,
        _kill: &Chord,
    ) -> Result<(Self, mpsc::UnboundedReceiver<HotkeyEvent>)> {
        Err(Error::with_fix(
            "global hotkeys are not implemented on this platform yet",
            "macOS hotkeys land with the second-platform slice",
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
