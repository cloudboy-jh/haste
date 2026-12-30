//! Independent of UIA and the executor. No window titles, key codes or field contents.
use super::wm;
use std::cell::Cell;
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};

// Thread-local to the disposable app, never a system-wide input hook. Veto
// activation *before* Windows transfers focus, including from inside a provider.
thread_local! {
    static ATTEMPTS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

unsafe extern "system" fn veto(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let (activate, focus) = ATTEMPTS.get();
    match code as u32 {
        wm::HCBT_ACTIVATE => ATTEMPTS.set((activate + 1, focus)),
        wm::HCBT_SETFOCUS if w != 0 => ATTEMPTS.set((activate, focus + 1)),
        _ => return unsafe { wm::CallNextHookEx(null_mut(), code, w, l) },
    }
    1
}

pub(super) struct FixtureGuard(wm::HHOOK);

impl FixtureGuard {
    pub(super) fn install(thread: u32) -> Self {
        let hook = unsafe { wm::SetWindowsHookExW(wm::WH_CBT, Some(veto), null_mut(), thread) };
        assert!(!hook.is_null(), "fixture guard unavailable");
        Self(hook)
    }

    pub(super) fn assert_passive(&self) {
        assert_eq!(ATTEMPTS.get(), (0, 0), "target attempted to take focus");
    }
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        unsafe { wm::UnhookWindowsHookEx(self.0) };
    }
}

#[derive(Clone, Copy, Default)]
struct Events {
    fixture: usize,
    shown: bool,
    hidden: bool,
    foreground: usize,
    focus: usize,
}

impl Events {
    fn record(&mut self, event: u32, hwnd: usize, object: i32) {
        match event {
            wm::EVENT_SYSTEM_FOREGROUND => self.foreground += 1,
            // Include virtual children: keyboard focus can move without an HWND change.
            wm::EVENT_OBJECT_FOCUS => self.focus += 1,
            _ if hwnd != self.fixture || object != wm::OBJID_WINDOW => (),
            wm::EVENT_OBJECT_SHOW => self.shown = true,
            wm::EVENT_OBJECT_HIDE => self.hidden = true,
            _ => (),
        }
    }
}

thread_local! {
    static EVENTS: Cell<Events> = Cell::new(Events::default());
}

unsafe extern "system" fn observe(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let mut events = EVENTS.get();
    events.record(event, hwnd as usize, object);
    EVENTS.set(events);
}

struct Hook(HWINEVENTHOOK);

impl Hook {
    fn install(first: u32, last: u32) -> Self {
        let hook = unsafe {
            SetWinEventHook(
                first,
                last,
                null_mut(),
                Some(observe),
                0,
                0,
                wm::WINEVENT_OUTOFCONTEXT,
            )
        };
        assert!(
            !hook.is_null(),
            "WinEvent hook unavailable: {}",
            std::io::Error::last_os_error()
        );
        Self(hook)
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe { UnhookWinEvent(self.0) };
    }
}

fn pump() -> Events {
    let mut msg = wm::MSG::default();
    unsafe {
        while wm::PeekMessageW(&mut msg, null_mut(), 0, 0, wm::PM_REMOVE) != 0 {
            wm::DispatchMessageW(&msg);
        }
    }
    EVENTS.get()
}

#[derive(PartialEq, Eq)]
struct Snapshot {
    foreground: HWND,
    focus: HWND,
    pointer: (i32, i32),
}

impl Snapshot {
    fn read() -> Self {
        let mut gui = wm::GUITHREADINFO {
            cbSize: size_of::<wm::GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let mut point = POINT::default();
        unsafe {
            assert_ne!(
                wm::GetGUIThreadInfo(0, &mut gui),
                0,
                "no foreground GUI thread"
            );
            assert!(
                !gui.hwndActive.is_null() && !gui.hwndFocus.is_null(),
                "no focused window"
            );
            assert_eq!(
                gui.hwndActive,
                wm::GetForegroundWindow(),
                "unstable foreground"
            );
            assert_ne!(
                wm::GetPhysicalCursorPos(&mut point),
                0,
                "pointer unavailable"
            );
        }
        Self {
            foreground: gui.hwndActive,
            focus: gui.hwndFocus,
            pointer: (point.x, point.y),
        }
    }

    fn disturbance(&self, now: &Self, events: Events) -> Option<&'static str> {
        if events.foreground != 0 || self.foreground != now.foreground {
            Some("foreground changed")
        } else if events.focus != 0 || self.focus != now.focus {
            Some("keyboard focus changed")
        } else if self.pointer != now.pointer {
            Some("pointer moved")
        } else {
            None
        }
    }
}

pub(super) struct Watch {
    before: Snapshot,
    _hooks: [Hook; 2],
}

impl Watch {
    pub(super) fn start() -> Self {
        // Don't arm mid-gesture. Only the last input time is needed; never
        // install a keyboard/mouse hook or restart a disturbed measurement.
        use windows_sys::Win32::System::SystemInformation::GetTickCount;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut input = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            assert_ne!(unsafe { GetLastInputInfo(&mut input) }, 0);
            let idle = unsafe { GetTickCount() }.wrapping_sub(input.dwTime);
            if idle >= 3000 {
                break;
            }
            assert!(Instant::now() < deadline, "desktop busy; no baseline taken");
            std::thread::sleep(Duration::from_millis((3000 - idle).into()));
        }
        EVENTS.set(Events::default());
        let hooks = [
            Hook::install(wm::EVENT_SYSTEM_FOREGROUND, wm::EVENT_SYSTEM_FOREGROUND),
            Hook::install(wm::EVENT_OBJECT_SHOW, wm::EVENT_OBJECT_FOCUS),
        ];
        Self {
            before: Snapshot::read(),
            _hooks: hooks,
        }
    }

    pub(super) fn check(&self, stage: &str, round: usize) {
        let events = pump();
        if let Some(reason) = self.before.disturbance(&Snapshot::read(), events) {
            panic!("{stage} round {round}: {reason} (foreground events={}, focus events={}); desktop must remain idle", events.foreground, events.focus);
        }
    }

    // Real fixture lifecycle events bracket the run. A missing callback is not
    // evidence of stable focus, even if both snapshots happen to agree.
    fn barrier(&self, stage: &str, ready: fn(Events) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !ready(pump()) {
            assert!(Instant::now() < deadline, "missing fixture {stage} event");
            std::thread::sleep(Duration::from_millis(2));
        }
        self.check(stage, 0);
    }

    pub(super) fn shown(&self, hwnd: u64) {
        EVENTS.set(Events {
            fixture: hwnd as usize,
            ..EVENTS.get()
        });
        self.barrier("show", |events| events.shown);
    }

    pub(super) fn hidden(self) {
        self.barrier("hide", |events| events.hidden);
    }
}

#[test]
fn detects_transient_activation_and_same_window_focus_even_after_restore() {
    let baseline = Snapshot {
        foreground: null_mut(),
        focus: null_mut(),
        pointer: (0, 0),
    };
    for (event, reason) in [
        (wm::EVENT_SYSTEM_FOREGROUND, "foreground changed"),
        (wm::EVENT_OBJECT_FOCUS, "keyboard focus changed"),
    ] {
        let mut events = Events::default();
        events.record(wm::EVENT_OBJECT_SHOW, 42, wm::OBJID_WINDOW);
        assert_eq!(baseline.disturbance(&baseline, events), None);
        events.record(event, 42, wm::OBJID_CLIENT);
        events.record(event, 0, wm::OBJID_CLIENT);
        assert_eq!(baseline.disturbance(&baseline, events), Some(reason));
    }
}
