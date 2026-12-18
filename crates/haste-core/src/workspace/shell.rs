//! A global voice press is not a request to target the window under the mouse.
//! Only sample the actual foreground on the user's input desktop.

use crate::context::{Focus, Press, Surface};
use crate::error::{Error, Result};
use std::{
    mem::{size_of, size_of_val},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::{
        RemoteDesktop::{
            WTSActive, WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW,
            WTS_CURRENT_SESSION, WTS_SESSIONSTATE_UNLOCK,
        },
        StationsAndDesktops::{
            CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
            DESKTOP_READOBJECTS, HDESK, UOI_NAME,
        },
        Threading::GetCurrentThreadId,
    },
    UI::WindowsAndMessaging::{
        GetAncestor, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetShellWindow,
        GetWindowThreadProcessId, GA_ROOT, GUITHREADINFO,
    },
};

fn default_desktop(desktop: HDESK) -> bool {
    let mut name = [0u16; 8];
    let mut needed = 0;
    !desktop.is_null()
        && unsafe {
            GetUserObjectInformationW(
                desktop,
                UOI_NAME,
                name.as_mut_ptr().cast(),
                size_of_val(&name) as u32,
                &mut needed,
            )
        } != 0
        && name
            .iter()
            .zip(b"default\0")
            .all(|(&unit, expected)| unit <= 127 && (unit as u8).eq_ignore_ascii_case(expected))
}

fn on_input_desktop() -> bool {
    let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    if input.is_null() {
        return false;
    }
    let valid = default_desktop(input)
        && default_desktop(unsafe { GetThreadDesktop(GetCurrentThreadId()) });
    unsafe { CloseDesktop(input) };
    valid
}

pub(crate) fn interactive() -> bool {
    let mut data = null_mut();
    let mut bytes = 0;
    if unsafe {
        WTSQuerySessionInformationW(
            null_mut(),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut data,
            &mut bytes,
        )
    } == 0
        || data.is_null()
    {
        return false;
    }
    // The input desktop alone cannot distinguish a disconnected RDP session.
    let unlocked = bytes as usize >= size_of::<WTSINFOEXW>()
        && unsafe {
            let info = &*data.cast::<WTSINFOEXW>();
            info.Level == 1
                && info.Data.WTSInfoExLevel1.SessionState == WTSActive
                && info.Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_UNLOCK as i32
        };
    unsafe { WTSFreeMemory(data.cast()) };
    unlocked && on_input_desktop()
}

fn class(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let count = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..count.max(0) as usize])
}

pub(super) fn shell_class(hwnd: HWND) -> Option<Surface> {
    Surface::from_class(&class(hwnd))
}

fn owner(hwnd: HWND) -> (u32, u32) {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    (pid, thread)
}

fn gui_info(thread: u32) -> Option<GUITHREADINFO> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    (unsafe { GetGUIThreadInfo(thread, &mut info) } != 0).then_some(info)
}

fn shell_focus(surface: Surface, root: HWND, pid: u32, shell: HWND, focus: HWND) -> bool {
    if focus == root {
        return true;
    }
    if owner(focus).0 != pid || !surface.idle_child(&class(focus)) {
        return false;
    }
    let host = unsafe { GetAncestor(focus, GA_ROOT) };
    // Explorer can parent the desktop list under WorkerW rather than Progman.
    host == root
        || (surface == Surface::Desktop
            && owner(host).0 == pid
            && (host == shell || class(host) == "WorkerW"))
}

fn focus(info: &GUITHREADINFO, idle_shell: impl FnOnce(HWND) -> bool) -> Focus {
    let handle = info.hwndFocus;
    if !info.hwndCaret.is_null() {
        Focus::Caret(handle as u64)
    } else if handle.is_null() || idle_shell(handle) {
        Focus::Idle
    } else {
        Focus::Control(handle as u64)
    }
}

pub(crate) fn command_press() -> Result<Option<Press>> {
    press(false)
}

pub(crate) fn voice_press() -> Result<Option<Press>> {
    press(true)
}

fn press(inspect_focus: bool) -> Result<Option<Press>> {
    if !on_input_desktop() {
        return Err(Error::new("Unlock Windows before speaking."));
    }
    foreground(unsafe { GetForegroundWindow() }, inspect_focus)
}

fn foreground(root: HWND, inspect_focus: bool) -> Result<Option<Press>> {
    if root.is_null() {
        return Ok(None);
    }
    let (pid, thread) = owner(root);
    if pid == 0 || thread == 0 {
        return Err(Error::new("Cannot verify the active app."));
    }
    let shell = shell_class(root).and_then(|surface| {
        let shell = unsafe { GetShellWindow() };
        (!shell.is_null() && owner(shell).0 == pid).then_some((surface, shell))
    });
    // A fullscreen window can have no keyboard focus. Conversely a focused
    // root can host a virtual editor, even when it has no native child HWND.
    let focus = if inspect_focus {
        gui_info(thread).map_or(Focus::Control(0), |info| {
            focus(&info, |handle| {
                shell.is_some_and(|(surface, shell)| shell_focus(surface, root, pid, shell, handle))
            })
        })
    } else {
        Focus::Idle
    };
    Ok(Some(Press {
        window_id: root as u64,
        pid,
        thread,
        surface: shell.map_or(Surface::App, |(surface, _)| surface),
        focus,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_field_in_fullscreen_or_idle_shell_but_a_caret_always_requires_verification() {
        let mut info = GUITHREADINFO {
            hwndActive: 1usize as HWND,
            ..Default::default()
        };
        assert_eq!(focus(&info, |_| false), Focus::Idle);
        info.hwndFocus = info.hwndActive;
        assert_eq!(focus(&info, |_| false), Focus::Control(1));
        info.hwndCapture = info.hwndActive;
        assert_eq!(focus(&info, |_| true), Focus::Idle);
        info.hwndCaret = 2usize as HWND;
        assert_eq!(focus(&info, |_| true), Focus::Caret(1));
        info.hwndFocus = null_mut();
        assert_eq!(focus(&info, |_| false), Focus::Caret(0));
    }

    #[test]
    fn a_null_foreground_is_a_windowless_press_without_a_pointer_target() {
        for inspect_focus in [false, true] {
            assert_eq!(foreground(null_mut(), inspect_focus).unwrap(), None);
        }
    }
}
