//! macOS global shortcuts via a CoreGraphics event tap on the HID stream.
//!
//! The tap observes physical key edges (including modifier sides), consumes
//! bound chords so apps do not also receive them, and leaves standalone voice
//! modifiers and all other typing untouched. The session state machine receives
//! the same events as Windows: hold, double-tap lock, kill, paste last.

use super::{Chord, Error, HotkeyEvent, Result, Role, Talk, DOUBLE_TAP_MS, RECORDER};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const SOLO_GRACE: Duration = Duration::from_millis(80);
const FLAG_CTRL: u64 = 0x0004_0000;
const FLAG_ALT: u64 = 0x0008_0000;
const FLAG_SHIFT: u64 = 0x0002_0000;
const FLAG_CMD: u64 = 0x0010_0000;

const KEYCODE_LEFT_OPTION: u16 = 58;
const KEYCODE_RIGHT_CONTROL: u16 = 62;

const EVENT_MASK: u64 = (1 << 10) | (1 << 11) | (1 << 12); // keyDown, keyUp, flagsChanged

type CFStringRef = *const c_void;
type CFRunLoopRef = *const c_void;
type CFMachPortRef = *const c_void;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events: u64,
        callback: unsafe extern "C" fn(*const c_void, u32, *const c_void, *mut c_void) -> *const c_void,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventGetIntegerValueField(event: *const c_void, field: u32) -> i64;
    fn CGEventGetFlags(event: *const c_void) -> u64;
    fn CGEventGetTimestamp(event: *const c_void) -> u64;
    fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopDefaultMode: CFStringRef;
    static kCFRunLoopCommonModes: CFStringRef;
    fn CFMachPortCreateRunLoopSource(
        allocator: *const c_void,
        port: CFMachPortRef,
        order: isize,
    ) -> *const c_void;
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopAddSource(loop_ref: CFRunLoopRef, source: *const c_void, mode: CFStringRef);
    fn CFRunLoopRunInMode(mode: CFStringRef, seconds: f64, handle: bool) -> i32;
    fn CFRunLoopStop(loop_ref: CFRunLoopRef);
    fn CFRunLoopWakeUp(loop_ref: CFRunLoopRef);
    fn CFRelease(object: *const c_void);
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct MacKey {
    flags: u64,
    code: u16,
}

fn keycode_for_token(token: &str) -> Option<u16> {
    Some(match token {
        "a" => 0x00,
        "s" => 0x01,
        "d" => 0x02,
        "f" => 0x03,
        "h" => 0x04,
        "g" => 0x05,
        "z" => 0x06,
        "x" => 0x07,
        "c" => 0x08,
        "v" => 0x09,
        "b" => 0x0B,
        "q" => 0x0C,
        "w" => 0x0D,
        "e" => 0x0E,
        "r" => 0x0F,
        "y" => 0x10,
        "t" => 0x11,
        "1" => 0x12,
        "2" => 0x13,
        "3" => 0x14,
        "4" => 0x15,
        "6" => 0x16,
        "5" => 0x17,
        "=" | "equals" => 0x18,
        "9" => 0x19,
        "7" => 0x1A,
        "-" | "minus" => 0x1B,
        "8" => 0x1C,
        "0" => 0x1D,
        "]" | "rightbracket" => 0x1E,
        "o" => 0x1F,
        "u" => 0x20,
        "[" | "leftbracket" => 0x21,
        "i" => 0x22,
        "p" => 0x23,
        "enter" | "return" => 0x24,
        "l" => 0x25,
        "j" => 0x26,
        "'" | "quote" => 0x27,
        "k" => 0x28,
        ";" | "semicolon" => 0x29,
        "\\" | "backslash" => 0x2A,
        "," | "comma" => 0x2B,
        "/" | "slash" => 0x2C,
        "n" => 0x2D,
        "m" => 0x2E,
        "." | "period" => 0x2F,
        "tab" => 0x30,
        "space" => 0x31,
        "`" | "backtick" => 0x32,
        "backspace" => 0x33,
        "escape" | "esc" => 0x35,
        "delete" | "del" => 0x75,
        "home" => 0x73,
        "end" => 0x77,
        "pageup" => 0x74,
        "pagedown" => 0x79,
        "left" => 0x7B,
        "right" => 0x7C,
        "down" => 0x7D,
        "up" => 0x7E,
        "leftalt" => KEYCODE_LEFT_OPTION,
        "rightctrl" | "rightcontrol" => KEYCODE_RIGHT_CONTROL,
        "f1" => 0x7A,
        "f2" => 0x78,
        "f3" => 0x63,
        "f4" => 0x76,
        "f5" => 0x60,
        "f6" => 0x61,
        "f7" => 0x62,
        "f8" => 0x64,
        "f9" => 0x65,
        "f10" => 0x6D,
        "f11" => 0x67,
        "f12" => 0x6F,
        "f13" => 0x69,
        "f14" => 0x6B,
        "f15" => 0x71,
        "f16" => 0x6A,
        "f17" => 0x40,
        "f18" => 0x4F,
        "f19" => 0x50,
        "f20" => 0x5A,
        _ => return None,
    })
}

impl MacKey {
    fn from_chord(chord: &Chord) -> Result<Self> {
        let code = keycode_for_token(&chord.key).ok_or_else(|| {
            Error::with_fix(
                format!("macOS cannot bind the {} key", chord.key),
                "choose another shortcut key",
            )
        })?;
        let mut flags = 0;
        if chord.ctrl {
            flags |= FLAG_CTRL;
        }
        if chord.alt {
            flags |= FLAG_ALT;
        }
        if chord.shift {
            flags |= FLAG_SHIFT;
        }
        if chord.win {
            flags |= FLAG_CMD;
        }
        Ok(Self { flags, code })
    }

    fn is_standalone(self) -> bool {
        matches!(self.code, KEYCODE_LEFT_OPTION | KEYCODE_RIGHT_CONTROL)
    }
}

type Bindings = Vec<(Role, MacKey)>;

struct Shared {
    keys: Mutex<(Bindings, u64)>,
}

struct Solo {
    code: u16,
    talk: Talk,
    listening: bool,
}

struct Keyboard {
    events: UnboundedSender<HotkeyEvent>,
    keys: Bindings,
    generation: u64,
    held: HashSet<u16>,
    pressed: Option<(u16, Talk)>,
    suppressed: Option<u16>,
    solo: Option<Solo>,
    solo_deadline: Option<Instant>,
    last_release: Option<(u16, u64)>,
    recorder: usize,
}

impl Keyboard {
    fn new(events: UnboundedSender<HotkeyEvent>) -> Self {
        Self {
            events,
            keys: Vec::new(),
            generation: 0,
            held: HashSet::new(),
            pressed: None,
            suppressed: None,
            solo: None,
            solo_deadline: None,
            last_release: None,
            recorder: 0,
        }
    }


    fn drop_solo(&mut self) {
        if let Some(solo) = self.solo.take() {
            self.solo_deadline = None;
            if solo.listening {
                let _ = self.events.send(HotkeyEvent::Discard(solo.talk));
            }
            wake();
        }
    }

    fn start_solo(&mut self) {
        let Some(solo) = self.solo.as_mut() else {
            return;
        };
        if !solo.listening {
            solo.listening = true;
            let talk = solo.talk;
            self.solo_deadline = None;
            let _ = self.events.send(HotkeyEvent::SoloDown(talk));
            wake();
        }
    }

    fn modifiers(&self) -> u64 {
        let mut flags = 0;
        for code in &self.held {
            match *code {
                59 | 62 => flags |= FLAG_CTRL,
                58 | 61 => flags |= FLAG_ALT,
                56 | 60 => flags |= FLAG_SHIFT,
                55 | 54 => flags |= FLAG_CMD,
                _ => {}
            }
        }
        flags
    }

    fn sync_generation(&mut self, shared: &Shared) {
        let guard = shared.keys.lock().unwrap();
        if guard.1 != self.generation {
            self.generation = guard.1;
            self.keys.clone_from(&guard.0);
            drop(guard);
            self.drop_solo();
            self.last_release = None;
        }
    }

    fn sync_recorder(&mut self) -> bool {
        let current = RECORDER.load(Ordering::Relaxed);
        let changed = current != self.recorder;
        if changed {
            self.recorder = current;
            self.drop_solo();
            self.last_release = None;
        }
        changed
    }

    /// Returns true when the tap must consume the event.
    fn input(
        &mut self,
        event_type: u32,
        code: u16,
        flags: u64,
        timestamp_ms: u64,
        injected: bool,
        shared: &Shared,
    ) -> bool {
        if injected {
            return false;
        }
        self.sync_generation(shared);
        self.sync_recorder();

        let up = event_type == 11;
        let flags_changed = event_type == 12;
        let mask = match code {
            56 | 60 => FLAG_SHIFT,
            59 | 62 => FLAG_CTRL,
            58 | 61 => FLAG_ALT,
            55 | 54 => FLAG_CMD,
            57 => return false, // caps lock never clears its flag
            _ => 0,
        };

        if flags_changed {
            if mask == 0 {
                return false;
            }
            // A set flag means the modifier is down on at least one side. If
            // this side was not held, it is a press; if it was held, the
            // physical key state distinguishes its release while the other
            // side keeps the shared flag bit set.
            let was_down = self.held.contains(&code);
            let flag_on = flags & mask != 0;
            let down = flag_on && (!was_down || unsafe { CGEventSourceKeyState(1, code) });
            if !down {
                self.held.remove(&code);
                if let Some(solo) = self.solo.as_ref().filter(|s| s.code == code) {
                    let talk = solo.talk;
                    let listening = solo.listening;
                    self.solo = None;
                    self.solo_deadline = None;
                    if !listening {
                        // A clean quick tap beat the grace timer.
                        let _ = self.events.send(HotkeyEvent::SoloDown(talk));
                    }
                    self.last_release = Some((code, timestamp_ms));
                    let _ = self.events.send(HotkeyEvent::Up(talk));
                    wake();
                }
                return false;
            }
            if !self.held.insert(code) {
                return false; // repeat flags change
            }
            if self.recorder & 1 != 0 {
                return false;
            }
            let alone = self.held.len() == 1;
            self.drop_solo();
            if alone && self.is_standalone(code) {
                if let Some(&(Role::Voice(talk), _)) =
                    self.keys.iter().find(|(_, key)| key.code == code && key.is_standalone())
                {
                    self.solo = Some(Solo {
                        code,
                        talk,
                        listening: false,
                    });
                    if let Some((last_code, last)) = self.last_release.take() {
                        if last_code == code && timestamp_ms.saturating_sub(last) < DOUBLE_TAP_MS {
                            self.start_solo();
                        }
                    }
                    if self.solo.as_ref().is_some_and(|s| !s.listening) {
                        self.solo_deadline = Some(Instant::now() + SOLO_GRACE);
                        wake();
                    }
                }
            }
            return false;
        }

        // Ordinary key down/up.
        if up {
            self.held.remove(&code);
            if let Some((_, talk)) = self.pressed.filter(|(pressed, _)| *pressed == code) {
                self.pressed = None;
                let _ = self.events.send(HotkeyEvent::Up(talk));
                return true;
            }
            if self.suppressed == Some(code) {
                self.suppressed = None;
                return true;
            }
            return false;
        }

        let repeat = false;
        if !self.held.insert(code) {
            // Key repeat: keep the held state without re-arming a cancelled modifier.
            return false;
        }
        if repeat || self.recorder & 1 != 0 {
            return false;
        }
        self.drop_solo();
        let modifiers = self.modifiers()
            | (flags & (FLAG_CTRL | FLAG_ALT | FLAG_SHIFT | FLAG_CMD));
        let key = MacKey { flags: modifiers, code };
        let binding = self.keys.iter().find(|(_, candidate)| *candidate == key);
        match binding {
            Some((Role::Kill, _)) => {
                self.pressed = None;
                self.last_release = None;
                self.suppressed = Some(code);
                let _ = self.events.send(HotkeyEvent::Kill);
                true
            }
            Some((Role::Voice(talk), _)) if self.pressed.is_none() => {
                self.pressed = Some((code, *talk));
                let _ = self.events.send(HotkeyEvent::Down(*talk));
                true
            }
            Some((Role::Paste, _)) if self.pressed.is_none() => {
                self.suppressed = Some(code);
                let _ = self.events.send(HotkeyEvent::PasteLast);
                true
            }
            _ => false,
        }
    }

    fn is_standalone(&self, code: u16) -> bool {
        matches!(code, KEYCODE_LEFT_OPTION | KEYCODE_RIGHT_CONTROL)
    }
}

struct ListenerState {
    keyboard: Keyboard,
    shared: Arc<Shared>,
    tap: CFMachPortRef,
}

thread_local! {
    static STATE: RefCell<Option<ListenerState>> = const { RefCell::new(None) };
    static LOOP: Cell<CFRunLoopRef> = const { Cell::new(null()) };
}

fn wake() {
    LOOP.with(|loop_ref| {
        let ptr = loop_ref.get();
        if !ptr.is_null() {
            unsafe { CFRunLoopStop(ptr) };
        }
    });
}

unsafe extern "C" fn tap_callback(
    _proxy: *const c_void,
    event_type: u32,
    event: *const c_void,
    _user_info: *mut c_void,
) -> *const c_void {
    if event_type == 0xFFFF_FFFE || event_type == 0xFFFF_FFFF {
        // Tap disabled by timeout or user input: re-enable it.
        STATE.with(|state| {
            if let Some(state) = state.borrow().as_ref() {
                unsafe { CGEventTapEnable(state.tap, true) };
            }
        });
        return event;
    }
    if event.is_null() {
        return event;
    }
    let result = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(state) = slot.as_mut() else {
            return false;
        };
        let code = unsafe { CGEventGetIntegerValueField(event, 9) } as u16;
        let flags = unsafe { CGEventGetFlags(event) };
        let timestamp_ms = unsafe { CGEventGetTimestamp(event) } / 1_000_000;
        let injected = unsafe { CGEventGetIntegerValueField(event, 41) } != 0;
        let consume = state.keyboard.input(
            event_type,
            code,
            flags,
            timestamp_ms,
            injected,
            &state.shared,
        );
        // Solo timers live on the run loop; wake it so the timeout is recomputed.
        if state.keyboard.solo.is_some() || state.keyboard.solo_deadline.is_some() {
            wake();
        }
        consume
    });
    if result {
        null()
    } else {
        event
    }
}

pub struct Hotkeys {
    shared: Arc<Shared>,
    loop_ref: AtomicUsize,
    stop: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
}

impl Hotkeys {
    pub fn listen() -> Result<(Self, UnboundedReceiver<HotkeyEvent>)> {
        let (events, rx) = unbounded_channel();
        let (ready, started) = mpsc::channel();
        let shared = Arc::new(Shared {
            keys: Mutex::new((Vec::new(), 0)),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let shared_thread = Arc::clone(&shared);
        let stop_thread = Arc::clone(&stop);
        let join = thread::Builder::new()
            .name("haste-hotkeys".into())
            .spawn(move || listen(events, ready, shared_thread, stop_thread))
            .map_err(|e| Error::new(format!("Could not start the hotkey thread: {e}")))?;
        let loop_ref = started.recv().map_err(|_| listener_stopped())??;
        Ok((
            Self {
                shared,
                loop_ref: AtomicUsize::new(loop_ref),
                stop,
                join: Some(join),
            },
            rx,
        ))
    }

    pub(super) fn bind(&mut self, bindings: &[(Role, &Chord)]) -> Result<()> {
        let mut keys = Vec::with_capacity(bindings.len());
        for &(role, chord) in bindings {
            keys.push((role, MacKey::from_chord(chord)?));
        }
        let mut guard = self.shared.keys.lock().unwrap();
        guard.0 = keys;
        guard.1 = guard.1.wrapping_add(1);
        Ok(())
    }
}

fn listener_stopped() -> Error {
    Error::new("Could not contact the hotkey listener")
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let ptr = self.loop_ref.load(Ordering::SeqCst) as CFRunLoopRef;
        if !ptr.is_null() {
            unsafe {
                CFRunLoopStop(ptr);
                CFRunLoopWakeUp(ptr);
            }
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn listen(
    events: UnboundedSender<HotkeyEvent>,
    ready: mpsc::Sender<Result<usize>>,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
) {
    let loop_ref = unsafe { CFRunLoopGetCurrent() };
    LOOP.with(|cell| cell.set(loop_ref));
    let tap = unsafe {
        CGEventTapCreate(
            0, // kCGHIDEventTap
            0, // head insert
            0, // active filter
            EVENT_MASK,
            tap_callback,
            null_mut(),
        )
    };
    if tap.is_null() {
        let _ = ready.send(Err(Error::with_fix(
            "Could not listen for shortcuts: grant Accessibility access",
            "Open Haste → Settings → macOS permissions → Open Settings (or System Settings → Privacy & Security → Accessibility), enable Haste or the app running cargo dev there, then try again",
        )));
        return;
    }
    let source = unsafe { CFMachPortCreateRunLoopSource(null(), tap, 0) };
    if source.is_null() {
        unsafe { CFRelease(tap) };
        let _ = ready.send(Err(Error::new(
            "Could not create the macOS shortcut listener",
        )));
        return;
    }
    // Use CoreFoundation's real mode singletons. Dynamically created equal
    // CFStrings do not register the source in common modes here, which leaves
    // CFRunLoopRunInMode returning immediately and drops every shortcut.
    let (mode, common) = unsafe { (kCFRunLoopDefaultMode, kCFRunLoopCommonModes) };
    unsafe {
        CFRunLoopAddSource(loop_ref, source, common);
        CGEventTapEnable(tap, true);
    }
    STATE.with(|slot| {
        *slot.borrow_mut() = Some(ListenerState {
            keyboard: Keyboard::new(events),
            shared: Arc::clone(&shared),
            tap,
        });
    });
    if ready.send(Ok(loop_ref as usize)).is_err() {
        STATE.with(|slot| {
            slot.borrow_mut().take();
        });
        unsafe {
            CFRelease(source);
            CFRelease(tap);
        }
        return;
    }

    while !stop.load(Ordering::SeqCst) {
        let timeout = STATE.with(|slot| {
            slot.borrow().as_ref().and_then(|state| {
                state.keyboard.solo_deadline.map(|deadline| {
                    deadline
                        .saturating_duration_since(Instant::now())
                        .as_secs_f64()
                        .max(0.001)
                })
            })
        });
        let _ = unsafe { CFRunLoopRunInMode(mode, timeout.unwrap_or(3600.0), false) };
        STATE.with(|slot| {
            let mut slot = slot.borrow_mut();
            if let Some(state) = slot.as_mut() {
                if let Some(deadline) = state.keyboard.solo_deadline {
                    if Instant::now() >= deadline {
                        // Rebinding or starting the recorder need not produce a key event.
                        state.keyboard.sync_generation(&state.shared);
                        state.keyboard.sync_recorder();
                        state.keyboard.start_solo();
                    }
                }
            }
        });
    }

    unsafe {
        CGEventTapEnable(tap, false);
        CFRelease(source);
        CFRelease(tap);
    }
    STATE.with(|slot| {
        slot.borrow_mut().take();
    });
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkey::{configured, parse_chord};
    use crate::storage::{ActivationBehavior, Settings};
    use HotkeyEvent::*;

    fn pair(talk: &str, kill: &str) -> Bindings {
        vec![
            (
                Role::Voice(Talk::Smart),
                MacKey::from_chord(&parse_chord(talk).unwrap()).unwrap(),
            ),
            (
                Role::Kill,
                MacKey::from_chord(&parse_chord(kill).unwrap()).unwrap(),
            ),
        ]
    }

    fn listener() -> (Keyboard, UnboundedReceiver<HotkeyEvent>, Arc<Shared>) {
        let (tx, rx) = unbounded_channel();
        let shared = Arc::new(Shared {
            keys: Mutex::new((pair("leftalt", "ctrl+alt+k"), 1)),
        });
        let kb = Keyboard::new(tx);
        (kb, rx, shared)
    }

    fn drain(rx: &mut UnboundedReceiver<HotkeyEvent>) -> Vec<HotkeyEvent> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    #[test]
    fn keycodes_cover_default_shortcuts() {
        for token in [
            "a", "k", "v", "space", "enter", "f1", "f12", "leftalt", "rightctrl",
        ] {
            assert!(keycode_for_token(token).is_some(), "{token}");
        }
        assert!(keycode_for_token("f24").is_none());
    }

    fn rebind(shared: &Shared, settings: &Settings) {
        configured(settings, |keys| {
            let mut guard = shared.keys.lock().unwrap();
            guard.0 = keys
                .iter()
                .map(|&(role, key)| (role, MacKey::from_chord(key).unwrap()))
                .collect();
            guard.1 += 1;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn rebind_changes_both_taps_and_discards_the_old_provisional_press() {
        let (mut kb, mut rx, shared) = listener();
        let mut settings = Settings::default();
        rebind(&shared, &settings);
        let alt = KEYCODE_LEFT_OPTION;
        kb.input(12, alt, FLAG_ALT, 10, false, &shared);
        kb.start_solo();
        kb.start_solo();
        kb.input(12, alt, 0, 100, false, &shared);
        kb.input(12, alt, FLAG_ALT, 200, false, &shared);
        assert_eq!(
            drain(&mut rx),
            [SoloDown(Talk::Agent), Up(Talk::Agent), SoloDown(Talk::Agent)]
        );
        settings.activation_behavior = ActivationBehavior::Smart;
        rebind(&shared, &settings);
        kb.input(12, alt, 0, 210, false, &shared);
        kb.input(12, alt, FLAG_ALT, 300, false, &shared);
        kb.input(12, alt, 0, 350, false, &shared);
        kb.input(12, KEYCODE_RIGHT_CONTROL, FLAG_CTRL, 400, false, &shared);
        kb.input(12, KEYCODE_RIGHT_CONTROL, 0, 410, false, &shared);
        assert_eq!(
            drain(&mut rx),
            [
                Discard(Talk::Agent),
                SoloDown(Talk::Smart),
                Up(Talk::Smart),
                SoloDown(Talk::Dictation),
                Up(Talk::Dictation),
            ]
        );
    }

    #[test]
    fn releasing_a_second_command_key_does_not_end_the_first_hold() {
        let (mut kb, mut rx, shared) = listener();
        let settings = Settings {
            talk_hotkey: "f8".into(),
            agent_hotkey: "f9".into(),
            ..Settings::default()
        };
        rebind(&shared, &settings);
        let first = keycode_for_token("f8").unwrap();
        let second = keycode_for_token("f9").unwrap();
        kb.input(10, first, 0, 10, false, &shared);
        kb.input(10, second, 0, 20, false, &shared);
        kb.input(11, second, 0, 30, false, &shared);
        assert_eq!(drain(&mut rx), [Down(Talk::Agent)]);
        kb.input(11, first, 0, 40, false, &shared);
        assert_eq!(drain(&mut rx), [Up(Talk::Agent)]);
    }

    #[test]
    fn chords_are_consumed_and_plain_keys_pass_through() {
        let (mut kb, mut rx, shared) = listener();
        // Ctrl+Alt+K (keycode 40 for K) triggers Kill and is consumed.
        kb.held.insert(59);
        kb.held.insert(58);
        assert!(kb.input(10, 40, FLAG_CTRL | FLAG_ALT, 10, false, &shared));
        assert_eq!(drain(&mut rx), [Kill]);
        assert!(kb.input(11, 40, FLAG_CTRL | FLAG_ALT, 11, false, &shared));
        // Unbound key passes.
        assert!(!kb.input(10, 0, 0, 12, false, &shared));
        assert!(!kb.input(11, 0, 0, 13, false, &shared));
    }
}
