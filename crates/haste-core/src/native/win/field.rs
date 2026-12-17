use super::edit::Edit;
use super::{owner, scoped, stale, uncertain, window_id, Automation, Element, Window};
use crate::error::{Error, Result};
use crate::native::text::{invalid_selection, Snapshot, LIMIT};
use crate::native::Field;
use crate::storage::Settings;
use std::time::{Duration, Instant};
use windows::core::BSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetElemsize,
    SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    IUIAutomationTextPattern, IUIAutomationTextRange, IUIAutomationValuePattern,
    SupportedTextSelection_None, TextPatternRangeEndpoint_End as END,
    TextPatternRangeEndpoint_Start as START, TextUnit_Character, TreeScope_Descendants,
    UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_TextPatternId, UIA_ValuePatternId, UIA_WindowControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GUITHREADINFO,
};

fn changed() -> Error {
    Error::new(
        "The focused field, text or selection changed. Place the caret again before inserting",
    )
}

fn unsupported() -> Error {
    Error::new("This editor does not expose a writable plain text value and selection. Use a standard Windows edit field")
}

pub fn focused_with(settings: &Settings) -> Result<Option<Field>> {
    scoped(|uia| {
        let Some(live) = Live::find(uia, settings, None)? else {
            return Ok(None);
        };
        let snapshot = live.read()?;
        live.validate(uia)?;
        Ok(Some(live.capture(&snapshot)))
    })
}

pub fn insert(field: &Field, text: &str) -> Result<()> {
    if text.is_empty() || text.len() > LIMIT || text.contains('\0') {
        return Err(Error::new(
            "Provide non-empty plain text without NUL characters",
        ));
    }
    scoped(|uia| {
        let live = Live::find(uia, &Settings::load(), Some(field))?.ok_or_else(changed)?;
        let before = live.read()?;
        if &live.capture(&before) != field {
            return Err(changed());
        }
        let recheck = || {
            live.validate(uia)?;
            if live.read()? != before {
                return Err(changed());
            }
            live.validate(uia)
        };
        let expected = match &live.editor {
            Editor::Native(edit) => edit.replace(&before, text, recheck)?,
            Editor::Plain(plain) => {
                let expected = before.replace(text)?;
                if before.value != expected.value {
                    let value = BSTR::from(expected.value.as_str());
                    recheck()?;
                    unsafe { plain.value.SetValue(&value) }.map_err(|_| uncertain())?;
                } else {
                    recheck()?;
                }
                let deadline = Instant::now() + Duration::from_millis(300);
                let result = loop {
                    live.validate(uia).map_err(|_| uncertain())?;
                    let current = plain.read().map_err(|_| uncertain())?;
                    if current.value == expected.value {
                        break current;
                    }
                    if Instant::now() >= deadline {
                        return Err(uncertain());
                    }
                    std::thread::sleep(Duration::from_millis(20));
                };
                if plain.text.is_some() && result.selection != expected.selection {
                    let caret = plain.caret(&expected).map_err(|_| uncertain())?;
                    live.validate(uia).map_err(|_| uncertain())?;
                    if plain.read().map_err(|_| uncertain())? != result {
                        return Err(uncertain());
                    }
                    live.check_focus().map_err(|_| uncertain())?;
                    unsafe { caret.Select() }.map_err(|_| uncertain())?;
                }
                expected
            }
        };
        live.validate(uia).map_err(|_| uncertain())?;
        if live.read().map_err(|_| uncertain())? != expected {
            return Err(uncertain());
        }
        Ok(())
    })
}

fn gui_focus(window: Window) -> Result<HWND> {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(window.thread, &mut info) }.map_err(|_| changed())?;
    if info.hwndActive != window.hwnd
        || !window.contains(info.hwndFocus)
        || !info.hwndMenuOwner.0.is_null()
    {
        return Err(changed());
    }
    Ok(info.hwndFocus)
}

// UIA owns no part of the returned SAFEARRAY after GetRuntimeId. Copy only
// the bounded I4 identity; no COM pointer survives the capture apartment.
fn identity(element: &Element) -> Result<Vec<i32>> {
    struct Array(*mut SAFEARRAY);
    impl Drop for Array {
        fn drop(&mut self) {
            let _ = unsafe { SafeArrayDestroy(self.0) };
        }
    }
    unsafe {
        let raw = element.GetRuntimeId().map_err(|_| stale())?;
        if raw.is_null() {
            return Err(stale());
        }
        let array = Array(raw);
        if SafeArrayGetDim(array.0) != 1 || SafeArrayGetElemsize(array.0) != 4 {
            return Err(stale());
        }
        let low = SafeArrayGetLBound(array.0, 1).map_err(|_| stale())?;
        let high = SafeArrayGetUBound(array.0, 1).map_err(|_| stale())?;
        if !(0..128).contains(&high.saturating_sub(low)) {
            return Err(stale());
        }
        let mut id = Vec::with_capacity((high - low + 1) as usize);
        for index in low..=high {
            let mut part = 0i32;
            SafeArrayGetElement(array.0, &index, (&mut part as *mut i32).cast())
                .map_err(|_| stale())?;
            id.push(part);
        }
        Ok(id)
    }
}

enum Editor {
    Native(Edit),
    Plain(Plain),
}

struct Live {
    window: Window,
    focus: HWND,
    element: Element,
    id: Vec<i32>,
    editor: Editor,
    window_fallback: bool,
}

impl Live {
    fn find(
        uia: &Automation,
        settings: &Settings,
        expected: Option<&Field>,
    ) -> Result<Option<Self>> {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() {
            if expected.is_none() {
                return Ok(None);
            }
            return Err(Error::new(
                "No active window. Select an app before speaking.",
            ));
        }
        let (pid, thread) = owner(hwnd);
        if expected
            .is_some_and(|f| f.pid != pid || f.window_id != window_id(hwnd) || f.thread != thread)
        {
            return Err(changed());
        }
        if expected.is_none() && (pid == 0 || pid == std::process::id()) {
            return Ok(None);
        }
        let window = Window::open(pid, window_id(hwnd), settings)?;
        let focus = gui_focus(window)?;
        if expected.is_some_and(|f| f.focus_handle != window_id(focus)) {
            return Err(changed());
        }
        let native = Edit::from_handle(focus);
        if let Some(edit) = native {
            edit.check_password()?;
        }
        let (element, handle, kind, window_fallback) =
            if expected.is_some_and(|f| f.window_fallback) {
                let root = window.root(uia)?;
                let Some(el) = find_single_edit(uia, window, &root, expected)? else {
                    return Ok(None);
                };
                let handle = window.bound(uia, &el)?;
                (el, handle, UIA_EditControlTypeId, true)
            } else {
                let element = unsafe { uia.GetFocusedElement() }.map_err(|_| changed())?;
                let handle = window.bound(uia, &element)?;
                let kind = unsafe { element.CurrentControlType() }.map_err(|_| stale())?;
                if kind == UIA_EditControlTypeId || kind == UIA_DocumentControlTypeId {
                    (element, handle, kind, false)
                } else if kind == UIA_WindowControlTypeId && expected.is_none() {
                    // GPU/AccessKit apps like Compi keep UIA focus on the root
                    // window while exposing one writable Edit control for input.
                    let Some(el) = find_single_edit(uia, window, &element, None)? else {
                        return Ok(None);
                    };
                    let handle = window.bound(uia, &el)?;
                    (el, handle, UIA_EditControlTypeId, true)
                } else {
                    return Ok(None);
                }
            };
        if !unsafe { element.CurrentIsEnabled() }
            .map_err(|_| stale())?
            .as_bool()
        {
            return Ok(None);
        }
        let id = identity(&element)?;
        if expected.is_some_and(|f| f.runtime_id != id) {
            return Err(changed());
        }
        let editor = match native {
            Some(edit) if handle == focus => Editor::Native(edit),
            Some(_) => return Err(changed()),
            None if kind == UIA_EditControlTypeId => Editor::Plain(Plain::new(&element)?),
            // Arbitrary Document controls (including browser pages) are not
            // plain text fields. Never round-trip rich content through SetValue.
            None => return Ok(None),
        };
        let live = Self {
            window,
            focus,
            element,
            id,
            editor,
            window_fallback,
        };
        live.validate(uia)?;
        Ok(Some(live))
    }

    fn check_focus(&self) -> Result<()> {
        if unsafe { GetForegroundWindow() } != self.window.hwnd
            || gui_focus(self.window)? != self.focus
        {
            return Err(changed());
        }
        Ok(())
    }

    fn validate(&self, uia: &Automation) -> Result<()> {
        self.check_focus()?;
        unsafe {
            if self.window_fallback {
                if identity(&self.element)? != self.id
                    || !self
                        .element
                        .CurrentIsEnabled()
                        .map_err(|_| changed())?
                        .as_bool()
                    || self
                        .element
                        .CurrentIsOffscreen()
                        .map_err(|_| changed())?
                        .as_bool()
                {
                    return Err(changed());
                }
                return Ok(());
            }
            let active = uia.GetFocusedElement().map_err(|_| changed())?;
            let handle = self.window.element(&active)?;
            if !uia
                .CompareElements(&self.element, &active)
                .map_err(|_| changed())?
                .as_bool()
                || identity(&active)? != self.id
                || !active
                    .CurrentHasKeyboardFocus()
                    .map_err(|_| changed())?
                    .as_bool()
                || !active.CurrentIsEnabled().map_err(|_| changed())?.as_bool()
                || active
                    .CurrentIsOffscreen()
                    .map_err(|_| changed())?
                    .as_bool()
                || (matches!(self.editor, Editor::Native(_)) && handle != self.focus)
            {
                return Err(changed());
            }
        }
        Ok(())
    }

    fn read(&self) -> Result<Snapshot> {
        match &self.editor {
            Editor::Native(edit) => edit.read(),
            Editor::Plain(plain) => plain.read(),
        }
    }

    fn capture(&self, snapshot: &Snapshot) -> Field {
        snapshot.capture(
            self.window.pid,
            window_id(self.window.hwnd),
            self.window.thread,
            window_id(self.focus),
            self.id.clone(),
            self.window_fallback,
        )
    }
}

fn find_single_edit(
    uia: &Automation,
    window: Window,
    root: &Element,
    expected: Option<&Field>,
) -> Result<Option<Element>> {
    unsafe {
        let condition = uia
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_EditControlTypeId.0),
            )
            .map_err(|_| stale())?;
        let found = root
            .FindAll(TreeScope_Descendants, &condition)
            .map_err(|_| stale())?;
        let count = found.Length().map_err(|_| stale())?;
        let mut candidate = None;
        for index in 0..count.min(256) {
            let Ok(el) = found.GetElement(index) else {
                continue;
            };
            if el.CurrentProcessId().ok() != Some(window.pid as i32)
                || !el.CurrentIsEnabled().ok().is_some_and(|b| b.as_bool())
                || el.CurrentIsOffscreen().ok().is_some_and(|b| b.as_bool())
            {
                continue;
            }
            let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            else {
                continue;
            };
            if vp.CurrentIsReadOnly().ok().is_some_and(|b| b.as_bool()) {
                continue;
            }
            if let Some(target) = expected {
                if identity(&el).ok().as_deref() == Some(target.runtime_id.as_slice()) {
                    return Ok(Some(el));
                }
            } else {
                if candidate.is_some() {
                    return Ok(None);
                }
                candidate = Some(el);
            }
        }
        Ok(candidate)
    }
}

struct Plain {
    value: IUIAutomationValuePattern,
    text: Option<IUIAutomationTextPattern>,
}

fn range_text(range: &IUIAutomationTextRange) -> Result<String> {
    let value = unsafe { range.GetText(LIMIT as i32 + 1) }.map_err(|_| invalid_selection())?;
    if value.len() > LIMIT {
        return Err(invalid_selection());
    }
    String::from_utf16(&value).map_err(|_| invalid_selection())
}

impl Plain {
    fn new(element: &Element) -> Result<Self> {
        unsafe {
            let value: IUIAutomationValuePattern = element
                .GetCurrentPatternAs(UIA_ValuePatternId)
                .map_err(|_| unsupported())?;
            if value
                .CurrentIsReadOnly()
                .map_err(|_| unsupported())?
                .as_bool()
            {
                return Err(unsupported());
            }
            let text = element
                .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                .ok()
                .filter(|tp| {
                    tp.SupportedTextSelection()
                        .is_ok_and(|sel| sel != SupportedTextSelection_None)
                });
            Ok(Self { value, text })
        }
    }

    fn read(&self) -> Result<Snapshot> {
        unsafe {
            if self
                .value
                .CurrentIsReadOnly()
                .map_err(|_| unsupported())?
                .as_bool()
            {
                return Err(unsupported());
            }
            let value = self.value.CurrentValue().map_err(|_| unsupported())?;
            if value.len() > LIMIT {
                return Err(Error::new("The field is too large to verify safely"));
            }
            let value = String::from_utf16(&value).map_err(|_| unsupported())?;
            let Some(text) = &self.text else {
                let end = value.len();
                return Ok(Snapshot {
                    value,
                    selection: end..end,
                });
            };
            let selections = text.GetSelection().map_err(|_| invalid_selection())?;
            if selections.Length().map_err(|_| invalid_selection())? != 1 {
                return Err(invalid_selection());
            }
            let selected = selections.GetElement(0).map_err(|_| invalid_selection())?;
            let before = text.DocumentRange().map_err(|_| invalid_selection())?;
            let after = before.Clone().map_err(|_| invalid_selection())?;
            before
                .MoveEndpointByRange(END, &selected, START)
                .map_err(|_| invalid_selection())?;
            after
                .MoveEndpointByRange(START, &selected, END)
                .map_err(|_| invalid_selection())?;
            Snapshot::uia(
                value,
                &range_text(&before)?,
                &range_text(&selected)?,
                &range_text(&after)?,
            )
        }
    }

    /// TextUnit_Character may mean a grapheme, Unicode scalar or UTF-16 unit.
    /// Locate the exact prefix before selecting; never guess a caret offset.
    fn caret(&self, expected: &Snapshot) -> Result<IUIAutomationTextRange> {
        let text = self.text.as_ref().ok_or_else(invalid_selection)?;
        let prefix = &expected.value[..expected.selection.start];
        unsafe {
            let document = text.DocumentRange().map_err(|_| invalid_selection())?;
            if range_text(&document)? != expected.value {
                return Err(changed());
            }
            let mut low = 0;
            let mut high = prefix.encode_utf16().count() as i32;
            let mut count = prefix.chars().count() as i32;
            while low <= high {
                let candidate = document.Clone().map_err(|_| invalid_selection())?;
                candidate
                    .MoveEndpointByRange(END, &document, START)
                    .map_err(|_| invalid_selection())?;
                if count > 0 {
                    candidate
                        .MoveEndpointByUnit(END, TextUnit_Character, count)
                        .map_err(|_| invalid_selection())?;
                }
                let actual = range_text(&candidate)?;
                if actual == prefix {
                    let point = candidate.Clone().map_err(|_| invalid_selection())?;
                    point
                        .MoveEndpointByRange(START, &candidate, END)
                        .map_err(|_| invalid_selection())?;
                    return Ok(point);
                }
                if actual.len() < prefix.len() {
                    low = count + 1;
                } else {
                    high = count - 1;
                }
                count = low + (high - low) / 2;
            }
        }
        Err(invalid_selection())
    }
}
