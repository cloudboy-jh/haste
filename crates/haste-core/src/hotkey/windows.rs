use super::{
    standalone, Chord, Error, HotkeyEvent, Result, Role, Talk, DOUBLE_TAP_MS, LEFT_ALT, LISTENING,
    RECORDER,
};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::{atomic::Ordering, mpsc, Arc, Mutex};
use std::thread;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, KillTimer, PeekMessageW, PostThreadMessageW, SetTimer,
    SetWindowsHookExW, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED,
    LLKHF_LOWER_IL_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_APP, WM_QUIT, WM_TIMER,
};

// Give native modifier chords time to form before opening the microphone.
// A slower chord can still discard the provisional recording before Up.
const SOLO_GRACE_MS: u32 = 80;

type Bindings = Vec<(Role, Key)>;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    modifiers: u32,
    vk: u32,
}

impl From<&Chord> for Key {
    fn from(chord: &Chord) -> Self {
        let mut modifiers = 0;
        if chord.ctrl {
            modifiers |= MOD_CONTROL;
        }
        if chord.alt {
            modifiers |= MOD_ALT;
        }
        if chord.shift {
            modifiers |= MOD_SHIFT;
        }
        if chord.win {
            modifiers |= MOD_WIN;
        }
        Self {
            modifiers,
            vk: chord.vk,
        }
    }
}

struct Registration {
    key: Key,
    id: i32,
}

impl Drop for Registration {
    fn drop(&mut self) {
        unsafe { UnregisterHotKey(null_mut(), self.id) };
    }
}

// Reserve regular shortcuts with Windows for conflict detection and native
// suppression. Keep all old bindings live until every registration succeeds.
// Standalone modifiers must still reach Windows to compose native chords.
fn replace(active: &mut Vec<Registration>, keys: &Bindings) -> Result<()> {
    let previous = active.len();
    for &(role, key) in keys {
        // A modifier pair has no trigger VK. Observe it in the hook, like solo Alt.
        if key.vk == 0 || standalone(key.vk) || active.iter().any(|r| r.key == key) {
            continue;
        }
        let id = (1..=active.len() as i32 + 1)
            .find(|id| active.iter().all(|r| r.id != *id))
            .unwrap();
        if unsafe { RegisterHotKey(null_mut(), id, key.modifiers | MOD_NOREPEAT, key.vk) } == 0 {
            let error = std::io::Error::last_os_error();
            active.truncate(previous);
            return Err(Error::with_fix(
                format!("Could not register the {} shortcut: {error}", role.name()),
                "Choose another shortcut or close the app that holds it",
            ));
        }
        active.push(Registration { key, id });
    }
    active.retain(|r| keys.iter().any(|(_, key)| *key == r.key));
    Ok(())
}

struct Solo {
    vk: u32,
    talk: Talk,
    listening: bool,
}

struct Keyboard {
    events: UnboundedSender<HotkeyEvent>,
    keys: Bindings,
    held: [bool; 256],
    pressed: Option<(u32, Talk)>,
    cancel_held: bool,
    solo: Option<Solo>,
    last_release: Option<(u32, u32)>,
    recorder: usize,
}

impl Keyboard {
    fn new(events: UnboundedSender<HotkeyEvent>) -> Self {
        Self {
            events,
            keys: Vec::new(),
            held: [false; 256],
            pressed: None,
            cancel_held: false,
            solo: None,
            last_release: None,
            recorder: 0,
        }
    }

    fn bind(&mut self, keys: Bindings) {
        self.discard_solo();
        self.last_release = None;
        self.keys = keys;
    }

    fn discard_solo(&mut self) {
        if let Some(Solo {
            talk,
            listening: true,
            ..
        }) = self.solo.take()
        {
            let _ = self.events.send(HotkeyEvent::Discard(talk));
        }
    }

    fn sync_recorder(&mut self, generation: usize) {
        if generation != self.recorder {
            self.discard_solo();
            self.last_release = None;
            self.recorder = generation;
        }
    }

    fn start_solo(&mut self) {
        if let Some(solo) = self.solo.as_mut().filter(|s| !s.listening) {
            solo.listening = true;
            let _ = self.events.send(HotkeyEvent::SoloDown(solo.talk));
        }
    }

    fn modifiers(&self) -> u32 {
        let mut flags = 0;
        for (left, right, flag) in [
            (VK_LCONTROL, VK_RCONTROL, MOD_CONTROL),
            (VK_LMENU, VK_RMENU, MOD_ALT),
            (VK_LSHIFT, VK_RSHIFT, MOD_SHIFT),
            (VK_LWIN, VK_RWIN, MOD_WIN),
        ] {
            if self.held[left as usize] || self.held[right as usize] {
                flags |= flag;
            }
        }
        flags
    }

    // Observe physical edges, not WM_HOTKEY: that message loses the side,
    // injection flags and release, and can mistake AltGr for Ctrl+Alt.
    // RegisterHotKey suppresses normal bindings. Only an active Escape
    // cancellation needs to be consumed directly by the hook.
    fn input(&mut self, event: &KBDLLHOOKSTRUCT, listening: bool) -> bool {
        if event.flags & (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED) != 0 {
            return false;
        }
        let vk = if event.vkCode == LEFT_ALT && event.flags & LLKHF_EXTENDED != 0 {
            VK_RMENU as u32
        } else {
            event.vkCode
        };
        let up = event.flags & LLKHF_UP != 0;
        let alone = standalone(vk) && !up && !self.held.contains(&true);
        let escape = vk == VK_ESCAPE as u32;
        let Some(held) = self.held.get_mut(vk as usize) else {
            return false;
        };
        if *held != up {
            return escape && self.cancel_held; // Auto-repeat.
        }
        *held = !up;

        // Complete an ordinary gesture on its trigger's release even when
        // a modifier was released first or the binding has since changed.
        if up {
            if let Some((_, talk)) = self.pressed.filter(|(key, _)| *key == vk) {
                self.pressed = None;
                let _ = self.events.send(HotkeyEvent::Up(talk));
            }
            // A pair stores its Win key. Lifting either half finishes it once.
            if self.solo.as_ref().is_some_and(|s| {
                s.vk == vk || (vk == LEFT_ALT && matches!(s.vk as u16, VK_LWIN | VK_RWIN))
            }) {
                self.start_solo(); // A clean quick tap beat the grace timer.
                let talk = self.solo.take().unwrap().talk;
                self.last_release = Some((vk, event.time));
                let _ = self.events.send(HotkeyEvent::Up(talk));
            }
            return escape && std::mem::take(&mut self.cancel_held);
        }
        if self.recorder & 1 != 0 {
            return false;
        }
        if escape && listening {
            let modifiers = self.modifiers();
            let key = Key { modifiers, vk };
            if (modifiers == 0 || self.solo.is_some() || self.pressed.is_some())
                && !self.keys.iter().any(|(_, candidate)| *candidate == key)
            {
                self.cancel_held = true;
                self.solo = None;
                self.pressed = None;
                self.last_release = None;
                let _ = self.events.send(HotkeyEvent::Cancel);
                return true;
            }
        }
        // Observe both modifiers without swallowing them: native Win shortcuts
        // and Alt+Tab must still get balanced edges if another key follows.
        if matches!(vk as u16, VK_LMENU | VK_LWIN | VK_RWIN)
            && self.held[VK_LMENU as usize]
            && self.held[VK_LWIN as usize] != self.held[VK_RWIN as usize]
            && self.held.iter().filter(|&&down| down).count() == 2
            && self
                .keys
                .iter()
                .any(|(role, key)| *role == Role::Voice(Talk::Command) && key.vk == 0)
        {
            let win = if self.held[VK_LWIN as usize] {
                VK_LWIN
            } else {
                VK_RWIN
            };
            self.solo = Some(Solo {
                vk: win as u32,
                talk: Talk::Command,
                listening: false,
            });
            self.start_solo();
            self.last_release = None;
            return false;
        }
        self.discard_solo();
        if standalone(vk) {
            if alone {
                if let Some(&(Role::Voice(talk), _)) =
                    self.keys.iter().find(|(_, key)| key.vk == vk)
                {
                    self.solo = Some(Solo {
                        vk,
                        talk,
                        listening: false,
                    });
                    // Don't let the first tap's deadline win while waiting
                    // to disambiguate a second press of the same key.
                    if self.last_release.take().is_some_and(|(last_key, last)| {
                        last_key == vk && event.time.wrapping_sub(last) < DOUBLE_TAP_MS as u32
                    }) {
                        self.start_solo();
                    }
                }
            }
            return false;
        }
        if !self.keys.iter().any(|(_, key)| key.vk == vk) {
            return false;
        }
        let modifiers = self.modifiers();
        if self.held[VK_RMENU as usize] && modifiers & MOD_CONTROL != 0 {
            return false; // AltGr may synthesize a left Ctrl press.
        }
        let key = Key { modifiers, vk };
        match self.keys.iter().find(|(_, candidate)| *candidate == key) {
            Some((Role::Kill, _)) => {
                self.pressed = None;
                self.last_release = None;
                let _ = self.events.send(HotkeyEvent::Kill);
            }
            Some((Role::Voice(talk), _)) if self.pressed.is_none() => {
                self.pressed = Some((vk, *talk));
                let _ = self.events.send(HotkeyEvent::Down(*talk));
            }
            Some((Role::Paste, _)) if self.pressed.is_none() => {
                let _ = self.events.send(HotkeyEvent::PasteLast);
            }
            _ => {}
        }
        false
    }
}

// WH_KEYBOARD_LL runs on the installing message-loop thread. No lock, IO,
// or cross-thread round trip is needed to decide whether to pass a key on.
struct Hook {
    keyboard: Keyboard,
    timer: usize,
}

thread_local! {
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

impl Hook {
    fn update<T>(&mut self, change: impl FnOnce(&mut Keyboard) -> T) -> T {
        self.keyboard
            .sync_recorder(RECORDER.load(Ordering::Relaxed));
        let result = change(&mut self.keyboard);
        if self.keyboard.solo.as_ref().is_some_and(|s| !s.listening) {
            if self.timer == 0 {
                self.timer = unsafe { SetTimer(null_mut(), 0, SOLO_GRACE_MS, None) };
                if self.timer == 0 {
                    self.keyboard.start_solo();
                }
            }
        } else if self.timer != 0 {
            unsafe { KillTimer(null_mut(), self.timer) };
            self.timer = 0;
        }
        result
    }
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: usize, lparam: isize) -> isize {
    if code == 0 {
        // HC_ACTION guarantees a KBDLLHOOKSTRUCT for the duration of the call.
        let event = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let consume = HOOK.with_borrow_mut(|slot| {
            slot.as_mut().is_some_and(|hook| {
                let listening =
                    event.vkCode == VK_ESCAPE as u32 && LISTENING.load(Ordering::Relaxed);
                hook.update(|kb| kb.input(event, listening))
            })
        });
        if consume {
            return 1;
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

pub struct Hotkeys {
    thread_id: u32,
    pending: Arc<Mutex<Option<Bindings>>>,
    replies: mpsc::Receiver<Result<()>>,
    join: Option<thread::JoinHandle<()>>,
}

impl Hotkeys {
    /// Start an unbound listener so a conflict at launch can be fixed in Settings.
    pub fn listen() -> Result<(Self, UnboundedReceiver<HotkeyEvent>)> {
        let (events, rx) = unbounded_channel();
        let (ready, started) = mpsc::channel();
        let (reply, replies) = mpsc::channel();
        let pending = Arc::new(Mutex::new(None));
        let requests = pending.clone();
        let join = thread::Builder::new()
            .name("haste-hotkeys".into())
            .spawn(move || listen(events, ready, requests, reply))
            .map_err(|e| Error::new(format!("Could not start the hotkey thread: {e}")))?;
        let thread_id = started.recv().map_err(|_| listener_stopped())??;
        Ok((
            Self {
                thread_id,
                pending,
                replies,
                join: Some(join),
            },
            rx,
        ))
    }

    pub(super) fn bind(&mut self, bindings: &[(Role, &Chord)]) -> Result<()> {
        let keys = bindings
            .iter()
            .map(|&(role, chord)| (role, Key::from(chord)))
            .collect();
        // RegisterHotKey and UnregisterHotKey must run on the owning thread.
        // &mut self permits only one request in flight.
        {
            let mut pending = self.pending.lock().unwrap();
            *pending = Some(keys);
            if unsafe { PostThreadMessageW(self.thread_id, WM_APP, 0, 0) } == 0 {
                *pending = None;
                return Err(listener_stopped());
            }
        }
        self.replies.recv().map_err(|_| listener_stopped())?
    }
}

fn listener_stopped() -> Error {
    Error::new("Could not contact the hotkey listener")
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        if unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) } != 0 {
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }
}

fn listen(
    events: UnboundedSender<HotkeyEvent>,
    ready: mpsc::Sender<Result<u32>>,
    pending: Arc<Mutex<Option<Bindings>>>,
    reply: mpsc::Sender<Result<()>>,
) {
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // Force creation of the message queue before the first PostThreadMessageW.
    unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE) };
    let mut keyboard = Keyboard::new(events);
    for vk in [
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LMENU,
        VK_RMENU,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LWIN,
        VK_RWIN,
    ] {
        keyboard.held[vk as usize] = unsafe { GetAsyncKeyState(vk as i32) } < 0;
    }
    let handle = unsafe {
        SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(keyboard_hook),
            GetModuleHandleW(null()),
            0,
        )
    };
    if handle.is_null() {
        let error = std::io::Error::last_os_error();
        let _ = ready.send(Err(Error::new(format!(
            "Could not listen for shortcuts: {error}"
        ))));
        return;
    }
    let mut active = Vec::with_capacity(8);
    HOOK.set(Some(Hook { keyboard, timer: 0 }));
    let connected = ready.send(Ok(unsafe { GetCurrentThreadId() })).is_ok();
    while connected && unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        match msg.message {
            WM_APP => {
                let request = pending.lock().unwrap().take();
                if let Some(keys) = request {
                    let result = replace(&mut active, &keys);
                    if result.is_ok() {
                        HOOK.with_borrow_mut(|slot| {
                            slot.as_mut().unwrap().update(|kb| kb.bind(keys));
                        });
                    }
                    if reply.send(result).is_err() {
                        break;
                    }
                }
            }
            WM_TIMER => HOOK.with_borrow_mut(|slot| {
                let hook = slot.as_mut().unwrap();
                if msg.wParam == hook.timer {
                    hook.update(Keyboard::start_solo);
                }
            }),
            _ => {}
        }
    }
    unsafe { UnhookWindowsHookEx(handle) };
    if let Some(hook) = HOOK.take() {
        if hook.timer != 0 {
            unsafe { KillTimer(null_mut(), hook.timer) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkey::{configured, parse_chord};
    use crate::storage::Settings;
    use HotkeyEvent::*;

    const ALT: u16 = VK_LMENU;
    const K: u16 = b'K' as u16;

    fn pair(talk: &str, kill: &str) -> Bindings {
        vec![
            (
                Role::Voice(Talk::Dictation),
                Key::from(&parse_chord(talk).unwrap()),
            ),
            (Role::Kill, Key::from(&parse_chord(kill).unwrap())),
        ]
    }

    fn listener() -> (Keyboard, UnboundedReceiver<HotkeyEvent>) {
        let (tx, rx) = unbounded_channel();
        let mut kb = Keyboard::new(tx);
        kb.bind(pair("leftalt", "ctrl+alt+k"));
        (kb, rx)
    }

    fn key(kb: &mut Keyboard, vk: u16, flags: u32) {
        kb.input(
            &KBDLLHOOKSTRUCT {
                vkCode: vk as u32,
                flags,
                ..Default::default()
            },
            false,
        );
    }

    fn drain(rx: &mut UnboundedReceiver<HotkeyEvent>) -> Vec<HotkeyEvent> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    fn rebind(kb: &mut Keyboard, settings: &Settings) {
        configured(settings, |keys| {
            kb.bind(
                keys.iter()
                    .map(|&(role, key)| (role, Key::from(key)))
                    .collect(),
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn rebind_moves_voice_and_discards_the_old_provisional_press() {
        let (mut kb, mut rx) = listener();
        let mut settings = Settings::default();
        rebind(&mut kb, &settings);
        key(&mut kb, ALT, 0);
        key(&mut kb, ALT, LLKHF_UP);
        key(&mut kb, ALT, 0);
        assert_eq!(
            drain(&mut rx),
            [
                SoloDown(Talk::Dictation),
                Up(Talk::Dictation),
                SoloDown(Talk::Dictation)
            ]
        );
        settings.talk_hotkey = "rightctrl".into();
        rebind(&mut kb, &settings);
        key(&mut kb, ALT, LLKHF_UP);
        key(&mut kb, ALT, 0);
        key(&mut kb, ALT, LLKHF_UP);
        key(&mut kb, VK_RCONTROL, LLKHF_EXTENDED);
        key(&mut kb, VK_RCONTROL, LLKHF_EXTENDED | LLKHF_UP);
        assert_eq!(
            drain(&mut rx),
            [
                Discard(Talk::Dictation),
                SoloDown(Talk::Dictation),
                Up(Talk::Dictation)
            ]
        );
    }

    #[test]
    fn old_voice_keys_do_not_activate_after_rebinding() {
        let (mut kb, mut rx) = listener();
        let settings: Settings = serde_json::from_str(
            r#"{"talk_hotkey":"f8","agent_hotkey":"f9","dictation_hotkey":"rightctrl"}"#,
        )
        .unwrap();
        rebind(&mut kb, &settings);
        key(&mut kb, 0x78, 0);
        key(&mut kb, 0x78, LLKHF_UP);
        key(&mut kb, VK_RCONTROL, LLKHF_EXTENDED);
        key(&mut kb, VK_RCONTROL, LLKHF_EXTENDED | LLKHF_UP);
        key(&mut kb, 0x77, 0);
        key(&mut kb, 0x77, LLKHF_UP);
        assert_eq!(drain(&mut rx), [Down(Talk::Dictation), Up(Talk::Dictation)]);
    }

    #[test]
    fn clean_tap_then_hold_beats_the_lock_deadline_and_ignores_repeat() {
        let (mut kb, mut rx) = listener();
        key(&mut kb, ALT, 0);
        key(&mut kb, ALT, LLKHF_UP);
        key(&mut kb, ALT, 0);
        key(&mut kb, ALT, 0);
        assert_eq!(
            drain(&mut rx),
            [
                SoloDown(Talk::Dictation),
                Up(Talk::Dictation),
                SoloDown(Talk::Dictation)
            ]
        );
        kb.start_solo();
        key(&mut kb, ALT, LLKHF_UP);
        assert_eq!(drain(&mut rx), [Up(Talk::Dictation)]);
    }

    #[test]
    fn fast_and_delayed_native_chords_pass_through_without_a_talk_release() {
        for vk in [0x09, 0x73, b'F' as u16] {
            // Tab, F4, menu mnemonic
            for delayed in [false, true] {
                let (mut kb, mut rx) = listener();
                key(&mut kb, ALT, 0);
                if delayed {
                    kb.start_solo();
                }
                key(&mut kb, vk, 0);
                key(&mut kb, vk, LLKHF_UP);
                key(&mut kb, ALT, 0);
                kb.start_solo();
                key(&mut kb, ALT, LLKHF_UP);
                if delayed {
                    assert_eq!(
                        drain(&mut rx),
                        [SoloDown(Talk::Dictation), Discard(Talk::Dictation)]
                    );
                } else {
                    assert!(drain(&mut rx).is_empty());
                }
            }
        }
    }

    #[test]
    fn modifier_command_works_in_either_order_including_repeated_taps_and_promotion() {
        for win in [VK_LWIN, VK_RWIN] {
            for down in [[ALT, win], [win, ALT]] {
                for up in [[ALT, win], [win, ALT]] {
                    let (mut kb, mut rx) = listener();
                    rebind(&mut kb, &Settings::default());
                    for _ in 0..2 {
                        for vk in down {
                            key(&mut kb, vk, 0);
                        }
                        key(&mut kb, down[1], 0);
                        for vk in up {
                            key(&mut kb, vk, LLKHF_UP);
                        }
                        let events = drain(&mut rx);
                        assert!(
                            events.ends_with(&[SoloDown(Talk::Command), Up(Talk::Command)]),
                            "{events:?}"
                        );
                        assert!(!events.contains(&Up(Talk::Dictation)));
                    }
                }
            }
        }
        let (mut kb, mut rx) = listener();
        rebind(&mut kb, &Settings::default());
        key(&mut kb, ALT, 0);
        kb.start_solo();
        key(&mut kb, VK_LWIN, 0);
        key(&mut kb, K, 0);
        key(&mut kb, ALT, LLKHF_UP);
        key(&mut kb, VK_LWIN, LLKHF_UP);
        assert_eq!(
            drain(&mut rx),
            [
                SoloDown(Talk::Dictation),
                SoloDown(Talk::Command),
                Discard(Talk::Command)
            ]
        );
    }

    #[test]
    fn command_completes_once_on_trigger_release_even_after_modifier_release() {
        let (mut kb, mut rx) = listener();
        rebind(
            &mut kb,
            &Settings {
                command_hotkey: "ctrl+shift+space".into(),
                ..Default::default()
            },
        );
        key(&mut kb, VK_LCONTROL, 0);
        key(&mut kb, VK_LSHIFT, 0);
        key(&mut kb, 0x20, 0);
        key(&mut kb, 0x20, 0);
        key(&mut kb, VK_LCONTROL, LLKHF_UP);
        key(&mut kb, VK_LSHIFT, LLKHF_UP);
        assert_eq!(drain(&mut rx), [Down(Talk::Command)]);
        key(&mut kb, 0x20, LLKHF_UP);
        assert_eq!(drain(&mut rx), [Up(Talk::Command)]);
    }

    #[test]
    fn escape_cancels_only_live_voice_and_suppresses_its_own_release() {
        let (mut kb, mut rx) = listener();
        let escape = |kb: &mut Keyboard, flags, listening| {
            kb.input(
                &KBDLLHOOKSTRUCT {
                    vkCode: VK_ESCAPE as u32,
                    flags,
                    ..Default::default()
                },
                listening,
            )
        };
        assert!(!escape(&mut kb, 0, false));
        assert!(!escape(&mut kb, LLKHF_UP, false));
        assert!(!escape(&mut kb, LLKHF_INJECTED, true));
        assert!(escape(&mut kb, 0, true)); // Hands-free.
        assert!(escape(&mut kb, 0, false));
        assert!(escape(&mut kb, LLKHF_UP, false));
        key(&mut kb, ALT, 0);
        kb.start_solo();
        assert!(escape(&mut kb, 0, true));
        assert!(escape(&mut kb, LLKHF_UP, false));
        key(&mut kb, ALT, LLKHF_UP);
        // A native Ctrl+Shift+Escape remains usable while locked.
        key(&mut kb, VK_LCONTROL, 0);
        key(&mut kb, VK_LSHIFT, 0);
        assert!(!escape(&mut kb, 0, true));
        assert!(!escape(&mut kb, LLKHF_UP, true));
        assert_eq!(drain(&mut rx), [Cancel, SoloDown(Talk::Dictation), Cancel]);
    }

    #[test]
    fn emergency_stop_wins_in_either_modifier_order() {
        for order in [[ALT, VK_LCONTROL], [VK_LCONTROL, ALT]] {
            let (mut kb, mut rx) = listener();
            for vk in order {
                key(&mut kb, vk, 0);
            }
            key(&mut kb, K, 0);
            key(&mut kb, K, 0);
            key(&mut kb, K, LLKHF_UP);
            key(&mut kb, VK_LCONTROL, LLKHF_UP);
            key(&mut kb, ALT, LLKHF_UP);
            assert_eq!(drain(&mut rx), [Kill]);
        }
    }

    #[test]
    fn altgr_and_injected_input_never_activate_shortcuts() {
        let (mut kb, mut rx) = listener();
        for (ctrl, alt, flags) in [
            (VK_LCONTROL, VK_RMENU, 0),
            (VK_LCONTROL, ALT, LLKHF_INJECTED),
        ] {
            for vk in [ctrl, alt, K] {
                key(&mut kb, vk, flags);
            }
            for vk in [K, alt, ctrl] {
                key(&mut kb, vk, flags | LLKHF_UP);
            }
        }
        key(&mut kb, ALT, LLKHF_INJECTED);
        key(&mut kb, ALT, LLKHF_INJECTED | LLKHF_UP);
        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn recording_or_rebinding_invalidates_only_the_provisional_hold() {
        let (mut kb, mut rx) = listener();
        key(&mut kb, ALT, 0);
        kb.start_solo();
        kb.sync_recorder(1);
        key(&mut kb, VK_LCONTROL, 0);
        key(&mut kb, K, 0);
        key(&mut kb, K, LLKHF_UP);
        key(&mut kb, VK_LCONTROL, LLKHF_UP);
        kb.sync_recorder(2);
        key(&mut kb, ALT, LLKHF_UP);
        assert_eq!(
            drain(&mut rx),
            [SoloDown(Talk::Dictation), Discard(Talk::Dictation)]
        );

        key(&mut kb, ALT, 0);
        kb.start_solo();
        kb.bind(pair("alt+space", "f9"));
        key(&mut kb, ALT, LLKHF_UP);
        key(&mut kb, ALT, 0);
        key(&mut kb, 0x20, 0);
        key(&mut kb, ALT, LLKHF_UP);
        key(&mut kb, 0x20, LLKHF_UP);
        key(&mut kb, 0x78, 0);
        assert_eq!(
            drain(&mut rx),
            [
                SoloDown(Talk::Dictation),
                Discard(Talk::Dictation),
                Down(Talk::Dictation),
                Up(Talk::Dictation),
                Kill
            ]
        );
    }

    #[test]
    fn right_control_can_activate_voice_or_be_part_of_a_paste_chord() {
        let (mut kb, mut rx) = listener();
        let settings = Settings {
            talk_hotkey: "rightctrl".into(),
            paste_hotkey: "ctrl+shift+v".into(),
            ..Settings::default()
        };
        rebind(&mut kb, &settings);
        key(&mut kb, VK_RCONTROL, LLKHF_EXTENDED);
        key(&mut kb, VK_RCONTROL, LLKHF_UP | LLKHF_EXTENDED);
        assert_eq!(
            drain(&mut rx),
            [SoloDown(Talk::Dictation), Up(Talk::Dictation)]
        );

        key(&mut kb, VK_RCONTROL, LLKHF_EXTENDED);
        kb.start_solo();
        key(&mut kb, VK_LSHIFT, 0);
        key(&mut kb, b'V' as u16, 0);
        key(&mut kb, b'V' as u16, 0);
        key(&mut kb, VK_RCONTROL, LLKHF_UP | LLKHF_EXTENDED);
        key(&mut kb, b'V' as u16, LLKHF_UP);
        assert_eq!(
            drain(&mut rx),
            [
                SoloDown(Talk::Dictation),
                Discard(Talk::Dictation),
                PasteLast
            ]
        );
    }
}
