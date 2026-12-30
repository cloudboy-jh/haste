use super::{stale, uncertain, window_for, window_id, Automation, Element, Window};
use crate::error::{Error, Result};
use crate::platform::native::request::{check_invocation, Op, Request};
use crate::storage::Settings;
use serde_json::json;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::time::{Duration, Instant};
use windows::core::{implement, Ref, BSTR};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, IsIconic};

const VERIFY: Duration = Duration::from_millis(500);

fn unavailable() -> Error {
    Error::new("unavailable: Windows UI Automation could not locate a usable control. Inspect the exact window and label")
}

fn unsupported() -> Error {
    Error::new("The control does not expose that operation. Inspect the window and choose a supported control")
}

fn verify(mut observe: impl FnMut() -> windows::core::Result<bool>) -> Result<()> {
    let deadline = Instant::now() + VERIFY;
    loop {
        if observe().map_err(|_| uncertain())? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(uncertain());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub(super) fn run(uia: &Automation, req: Request, cancelled: impl Fn() -> bool) -> Result<String> {
    let id = match req.window_id {
        Some(id) => id,
        None => window_for(req.pid)?,
    };
    let window = Window::open(req.pid, id, &Settings::load())?;
    let root = window.root(uia)?;
    if req.op == Op::Inspect {
        return inspect(uia, window, &root, &req);
    }
    let element = if req.op == Op::Minimize {
        root
    } else {
        find(uia, &root, &req)?
    };
    let foreground = unsafe { GetForegroundWindow() };
    let check = || {
        let handle = window.bound(uia, &element)?;
        // The Win32 BUTTON provider can focus the control during its click,
        // even with UIA AutoSetFocus disabled. A post-check is too late.
        if !handle.0.is_null()
            && matches!(req.op, Op::Toggle | Op::Invoke | Op::Shortcut | Op::Select)
        {
            let mut name = [0u16; 256];
            let len = unsafe { GetClassNameW(handle, &mut name) } as usize;
            if len == 0 {
                return Err(stale());
            }
            if name[..len].iter().copied().eq("Button".encode_utf16()) {
                return Err(Error::new(
                    "Blocked: this Windows control can take keyboard focus. Use it directly.",
                ));
            }
        }
        if !unsafe { element.CurrentIsEnabled() }
            .map_err(|_| stale())?
            .as_bool()
        {
            return Err(Error::new("The requested control is disabled"));
        }
        if req.op == Op::Minimize {
            if foreground == window.hwnd {
                return Err(Error::new(
                    "Minimizing the active window would move focus. Minimize it yourself",
                ));
            }
        } else {
            let selector = unsafe {
                if req.op == Op::Shortcut {
                    element.CurrentAcceleratorKey()
                } else {
                    element.CurrentName()
                }
            }
            .map_err(|_| stale())?;
            if !selector.to_string().eq_ignore_ascii_case(&req.selector) {
                return Err(stale());
            }
            if req.op != Op::Shortcut
                && unsafe { element.CurrentIsOffscreen() }
                    .map_err(|_| stale())?
                    .as_bool()
            {
                return Err(Error::new(
                    "The control is offscreen. Make it visible and retry",
                ));
            }
        }
        if cancelled() {
            return Err(Error::new("Native action cancelled before dispatch"));
        }
        if unsafe { GetForegroundWindow() } != foreground {
            return Err(stale());
        }
        Ok(())
    };
    check()?;
    // Never return an `unavailable:` error after crossing a mutation boundary.
    // HRESULT success alone is not evidence that the requested state changed.
    let summary = unsafe {
        match req.op {
            Op::Minimize => {
                let pattern: IUIAutomationWindowPattern = element
                    .GetCurrentPatternAs(UIA_WindowPatternId)
                    .map_err(|_| unsupported())?;
                if !IsIconic(window.hwnd).as_bool() {
                    if !pattern.CurrentCanMinimize().map_err(|_| stale())?.as_bool() {
                        return Err(unsupported());
                    }
                    check()?;
                    pattern
                        .SetWindowVisualState(WindowVisualState_Minimized)
                        .map_err(|_| uncertain())?;
                }
                verify(|| {
                    Ok(IsIconic(window.hwnd).as_bool()
                        && pattern.CurrentWindowVisualState()? == WindowVisualState_Minimized)
                })?;
                "Window minimized."
            }
            Op::Toggle => {
                let pattern: IUIAutomationTogglePattern = element
                    .GetCurrentPatternAs(UIA_TogglePatternId)
                    .map_err(|_| unsupported())?;
                let before = pattern.CurrentToggleState().map_err(|_| stale())?;
                check()?;
                pattern.Toggle().map_err(|_| uncertain())?;
                verify(|| Ok(pattern.CurrentToggleState()? != before))?;
                "Control toggled."
            }
            Op::Select => {
                let pattern: IUIAutomationSelectionItemPattern = element
                    .GetCurrentPatternAs(UIA_SelectionItemPatternId)
                    .map_err(|_| unsupported())?;
                if !pattern.CurrentIsSelected().map_err(|_| stale())?.as_bool() {
                    check()?;
                    pattern.Select().map_err(|_| uncertain())?;
                }
                verify(|| Ok(pattern.CurrentIsSelected()?.as_bool()))?;
                "Item selected."
            }
            Op::SetValue => {
                if element.CurrentControlType().map_err(|_| stale())? != UIA_EditControlTypeId {
                    return Err(unsupported());
                }
                let pattern: IUIAutomationValuePattern = element
                    .GetCurrentPatternAs(UIA_ValuePatternId)
                    .map_err(|_| unsupported())?;
                if pattern.CurrentIsReadOnly().map_err(|_| stale())?.as_bool() {
                    return Err(Error::new("The field is read-only"));
                }
                let value = BSTR::from(req.value.as_str());
                if pattern.CurrentValue().map_err(|_| stale())? != value {
                    check()?;
                    pattern.SetValue(&value).map_err(|_| uncertain())?;
                }
                window.element(&element).map_err(|_| uncertain())?;
                verify(|| Ok(pattern.CurrentValue()? == value))?;
                "Field value verified."
            }
            Op::Invoke | Op::Shortcut => {
                invoke(uia, &element, check)?;
                "Control invocation confirmed."
            }
            Op::Inspect => unreachable!(),
        }
    };
    if unsafe { GetForegroundWindow() } != foreground {
        return Err(uncertain());
    }
    Ok(
        json!({"pid":req.pid,"window_id":id,"requested":1,"completed":1,"summary":summary})
            .to_string(),
    )
}

// Scope the query at the window *and* filter by process: a hosted provider
// can otherwise expose child controls owned by another (possibly excluded) app.
fn condition(uia: &Automation, req: &Request) -> Result<IUIAutomationCondition> {
    unsafe {
        let mut filter = uia
            .CreatePropertyCondition(UIA_ProcessIdPropertyId, &VARIANT::from(req.pid as i32))
            .map_err(|_| unsupported())?;
        let mut add = |condition: windows::core::Result<IUIAutomationCondition>| -> Result<()> {
            filter = uia
                .CreateAndCondition(&filter, &condition.map_err(|_| unsupported())?)
                .map_err(|_| unsupported())?;
            Ok(())
        };
        add(uia.CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(false)))?;
        if !req.selector.is_empty() {
            let key = if req.op == Op::Shortcut {
                UIA_AcceleratorKeyPropertyId
            } else {
                UIA_NamePropertyId
            };
            add(uia.CreatePropertyConditionEx(
                key,
                &VARIANT::from(req.selector.as_str()),
                PropertyConditionFlags_IgnoreCase,
            ))?;
        }
        let property = match req.op {
            Op::Invoke | Op::Shortcut => UIA_IsInvokePatternAvailablePropertyId,
            Op::Toggle => UIA_IsTogglePatternAvailablePropertyId,
            Op::Select => UIA_IsSelectionItemPatternAvailablePropertyId,
            Op::SetValue => UIA_IsValuePatternAvailablePropertyId,
            Op::Inspect => UIA_IsControlElementPropertyId,
            Op::Minimize => unreachable!(),
        };
        add(uia.CreatePropertyCondition(property, &VARIANT::from(true)))?;
        Ok(filter)
    }
}

fn find(uia: &Automation, root: &Element, req: &Request) -> Result<Element> {
    unsafe {
        let filter = condition(uia, req)?;
        let elements = root
            .FindAll(TreeScope_Descendants, &filter)
            .map_err(|_| stale())?;
        match elements.Length().map_err(|_| stale())? {
            0 if req.op == Op::Invoke => Err(unavailable()),
            0 if req.op == Op::Shortcut => Err(Error::new(
                "No invokable control advertises this exact accelerator. Name the control instead",
            )),
            0 => Err(unsupported()),
            1 => elements.GetElement(0).map_err(|_| stale()),
            _ => Err(Error::new(
                "Multiple controls match this label or accelerator. Choose a unique control",
            )),
        }
    }
}

fn inspect(uia: &Automation, window: Window, root: &Element, req: &Request) -> Result<String> {
    unsafe {
        let filter = condition(uia, req)?;
        let cache = uia.CreateCacheRequest().map_err(|_| unavailable())?;
        for key in [
            UIA_NamePropertyId,
            UIA_LocalizedControlTypePropertyId,
            UIA_IsEnabledPropertyId,
            UIA_AcceleratorKeyPropertyId,
            UIA_IsPasswordPropertyId,
            UIA_ProcessIdPropertyId,
            UIA_NativeWindowHandlePropertyId,
        ] {
            cache.AddProperty(key).map_err(|_| unavailable())?;
        }
        let elements = root
            .FindAllBuildCache(TreeScope_Descendants, &filter, &cache)
            .map_err(|_| unavailable())?;
        let count = elements.Length().map_err(|_| stale())?;
        if count == 0 {
            return Err(unavailable());
        }
        let mut controls = Vec::new();
        let mut scanned = 0;
        for index in 0..count.min(512) {
            let el = elements.GetElement(index).map_err(|_| stale())?;
            scanned += 1;
            if el.CachedProcessId().map_err(|_| stale())? as u32 != window.pid
                || el.CachedIsPassword().map_err(|_| stale())?.as_bool()
            {
                continue;
            }
            let handle = el.CachedNativeWindowHandle().map_err(|_| stale())?;
            if !handle.0.is_null() {
                if !window.contains(handle) {
                    continue;
                }
                if let Some(edit) = super::edit::Edit::from_handle(handle) {
                    if edit.check_password().is_err() {
                        continue;
                    }
                }
            }
            let label = el.CachedName().map_err(|_| stale())?;
            if label.is_empty() || label.len() > 160 {
                continue;
            }
            let role = el.CachedLocalizedControlType().map_err(|_| stale())?;
            let keys = el.CachedAcceleratorKey().map_err(|_| stale())?;
            if role.len() > 80 || keys.len() > 64 {
                continue;
            }
            controls.push(json!({"label":label.to_string(),"role":role.to_string(),"enabled":el.CachedIsEnabled().map_err(|_| stale())?.as_bool(),"keys":keys.to_string()}));
            if controls.len() >= 64 {
                break;
            }
        }
        window.validate()?;
        if controls.is_empty() {
            return Err(Error::new(
                "No safely named controls are available in this window",
            ));
        }
        let summary = format!("Found {} named controls.", controls.len());
        Ok(json!({"pid":window.pid,"window_id":window_id(window.hwnd),"requested":1,"completed":1,"summary":summary,"controls":controls,"truncated":scanned < count}).to_string())
    }
}

#[implement(IUIAutomationEventHandler)]
struct Invoked {
    tx: SyncSender<()>,
}

impl IUIAutomationEventHandler_Impl for Invoked_Impl {
    fn HandleAutomationEvent(
        &self,
        _sender: Ref<'_, Element>,
        id: UIA_EVENT_ID,
    ) -> windows::core::Result<()> {
        if id == UIA_Invoke_InvokedEventId {
            let _ = self.tx.try_send(());
        }
        Ok(())
    }
}

fn invoke(uia: &Automation, el: &Element, check: impl FnOnce() -> Result<()>) -> Result<()> {
    unsafe {
        // Do not route links, launcher controls, dialogs or activation commands
        // through Invoke. AutoSetFocus is disabled on this client as well.
        let role = el.CurrentControlType().map_err(|_| stale())?;
        check_invocation(&el.CurrentName().map_err(|_| stale())?.to_string())?;
        if role != UIA_ButtonControlTypeId && role != UIA_MenuItemControlTypeId {
            return Err(Error::new("Only buttons and menu items can be invoked without opening a link or activating another window"));
        }
        let pattern: IUIAutomationInvokePattern = el
            .GetCurrentPatternAs(UIA_InvokePatternId)
            .map_err(|_| unsupported())?;
        let (tx, rx) = sync_channel(1);
        let handler: IUIAutomationEventHandler = Invoked { tx }.into();
        uia.AddAutomationEventHandler(
            UIA_Invoke_InvokedEventId,
            el,
            TreeScope_Element,
            None,
            &handler,
        )
        .map_err(|_| unsupported())?;
        let result = (|| {
            check()?;
            if rx.try_recv().is_ok() {
                return Err(stale());
            }
            pattern.Invoke().map_err(|_| uncertain())?;
            rx.recv_timeout(VERIFY).map_err(|_| uncertain())
        })();
        let _ = uia.RemoveAutomationEventHandler(UIA_Invoke_InvokedEventId, el, &handler);
        result
    }
}
