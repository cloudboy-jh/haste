use super::request::Request;
use crate::safety::{Decision, DefaultGate, SafetyGate};
use crate::error::{Error, Result};
use crate::storage::Settings;
use serde_json::{json, Value};
use std::thread;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation2 as Automation, IUIAutomationElement as Element,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetWindowThreadProcessId, IsWindowVisible, GA_ROOT,
};

mod control;
mod edit;
mod field;
pub(super) mod point;
#[cfg(test)]
mod tests;
pub use field::{focused_with, insert};

fn stale() -> Error {
    Error::new(
        "stale: the target window or control changed. Inspect the window again before retrying",
    )
}

fn protected() -> Error {
    Error::new("Password fields and protected controls cannot be inspected or modified")
}

fn uncertain() -> Error {
    Error::new("uncertain: the app may have acted, but the result could not be verified. Check the target before retrying")
}

fn worker_error() -> Error {
    Error::new("uncertain: the Windows automation worker stopped. Check the target before retrying")
}

// UIA belongs on a non-window-owning MTA. A caller may already be STA, and
// neither Tokio workers nor the thread resuming dictation own the capture's COM objects.
fn apartment<T>(work: impl FnOnce(&Automation) -> Result<T>) -> Result<T> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    let unavailable =
        |_| Error::new("Windows UI Automation is not responding. Try a standard Windows control");
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(unavailable)?;
        let _apartment = Apartment;
        let automation: Automation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).map_err(unavailable)?;
        automation.SetAutoSetFocus(false).map_err(unavailable)?;
        automation.SetConnectionTimeout(500).map_err(unavailable)?;
        automation
            .SetTransactionTimeout(1000)
            .map_err(unavailable)?;
        work(&automation)
    }
}

fn scoped<T: Send>(work: impl FnOnce(&Automation) -> Result<T> + Send) -> Result<T> {
    thread::scope(|scope| {
        thread::Builder::new()
            .spawn_scoped(scope, move || apartment(work))
            .map_err(|_| worker_error())?
            .join()
            .map_err(|_| worker_error())?
    })
}

pub async fn execute(args: &Value) -> Result<String> {
    let request = Request::parse(args)?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    thread::Builder::new()
        .spawn(move || {
            let result = apartment(|uia| control::run(uia, request, || tx.is_closed()));
            let _ = tx.send(result);
        })
        .map_err(|_| worker_error())?;
    rx.await.map_err(|_| worker_error())?
}

fn owner(hwnd: HWND) -> (u32, u32) {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid, thread)
}

fn window_id(hwnd: HWND) -> u64 {
    hwnd.0 as usize as u64
}

/// Resolve a PID only if there is no choice to make. Foreground and z-order
/// are not evidence that a particular window was authorized.
pub fn window_for(pid: u32) -> Result<u64> {
    struct Search {
        pid: u32,
        found: Option<HWND>,
        ambiguous: bool,
    }
    unsafe extern "system" fn visit(hwnd: HWND, arg: LPARAM) -> BOOL {
        // EnumWindows calls this synchronously on the enumerating thread.
        let search = unsafe { &mut *(arg.0 as *mut Search) };
        if unsafe { IsWindowVisible(hwnd) }.as_bool() && owner(hwnd).0 == search.pid {
            if search.found.replace(hwnd).is_some() {
                search.ambiguous = true;
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut search = Search {
        pid,
        found: None,
        ambiguous: false,
    };
    let result = unsafe { EnumWindows(Some(visit), LPARAM((&mut search as *mut Search) as isize)) };
    if search.ambiguous {
        return Err(Error::new(
            "Multiple windows belong to this app. Choose one by window ID",
        ));
    }
    result.map_err(|_| stale())?;
    let id = window_id(
        search
            .found
            .ok_or_else(|| Error::new("No visible window belongs to this app"))?,
    );
    verify_window(pid, id)?;
    Ok(id)
}

pub fn verify_window(pid: u32, window_id: u64) -> Result<()> {
    Window::open(pid, window_id, &Settings::load()).map(|_| ())
}

#[derive(Clone, Copy)]
struct Window {
    hwnd: HWND,
    pid: u32,
    thread: u32,
}

impl Window {
    fn open(pid: u32, id: u64, settings: &Settings) -> Result<Self> {
        let handle = usize::try_from(id).map_err(|_| stale())?;
        if pid == 0 || pid == std::process::id() || handle == 0 {
            return Err(Error::new("Choose a window belonging to another app"));
        }
        let hwnd = HWND(handle as *mut _);
        let window = Self {
            hwnd,
            pid,
            thread: owner(hwnd).1,
        };
        window.validate()?;
        // Use the same system-process denylist and executable normalization as
        // agent dispatch, including for dictation, before reading UI metadata.
        match DefaultGate::from_settings(settings)
            .decide("get_window_state", &json!({"pid":pid,"window_id":id}))
        {
            Decision::Allow => Ok(window),
            Decision::Deny(reason) => Err(Error::new(reason)),
            Decision::Ask(_) => Err(Error::new("The target app requires permission")),
        }
    }

    fn validate(&self) -> Result<()> {
        if self.thread == 0
            || owner(self.hwnd) != (self.pid, self.thread)
            || unsafe { GetAncestor(self.hwnd, GA_ROOT) } != self.hwnd
            || !unsafe { IsWindowVisible(self.hwnd) }.as_bool()
        {
            return Err(stale());
        }
        Ok(())
    }

    fn contains(&self, handle: HWND) -> bool {
        owner(handle).0 == self.pid && unsafe { GetAncestor(handle, GA_ROOT) } == self.hwnd
    }

    fn element(&self, element: &Element) -> Result<HWND> {
        self.validate()?;
        unsafe {
            if element.CurrentProcessId().map_err(|_| stale())? as u32 != self.pid {
                return Err(stale());
            }
            if element
                .CurrentIsPassword()
                .map_err(|_| protected())?
                .as_bool()
            {
                return Err(protected());
            }
            let hwnd = element.CurrentNativeWindowHandle().map_err(|_| stale())?;
            if !hwnd.0.is_null() {
                if !self.contains(hwnd) {
                    return Err(stale());
                }
                if let Some(edit) = edit::Edit::from_handle(hwnd) {
                    edit.check_password()?;
                }
            }
            Ok(hwnd)
        }
    }

    fn root(&self, uia: &Automation) -> Result<Element> {
        self.validate()?;
        let root = unsafe { uia.ElementFromHandle(self.hwnd) }.map_err(|_| stale())?;
        if self.element(&root)? != self.hwnd {
            return Err(stale());
        }
        Ok(root)
    }

    // Virtual elements have no HWND. Walk their UIA ancestry, not just the
    // process ID: another editor in the same process is not the same target.
    fn bound(&self, uia: &Automation, el: &Element) -> Result<HWND> {
        let handle = self.element(el)?;
        if !handle.0.is_null() {
            return Ok(handle);
        }
        unsafe {
            let walker = uia.RawViewWalker().map_err(|_| stale())?;
            let mut parent = el.clone();
            for _ in 0..64 {
                parent = walker.GetParentElement(&parent).map_err(|_| stale())?;
                if !self.element(&parent)?.0.is_null() {
                    return Ok(handle);
                }
            }
        }
        Err(stale())
    }
}
