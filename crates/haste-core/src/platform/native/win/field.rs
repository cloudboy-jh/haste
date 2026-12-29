use super::edit::Edit;
use super::{apartment, owner, scoped, stale, uncertain, window_id, Automation, Element, Window};
use crate::error::{Error, Result};
use crate::platform::native::text::{invalid_selection, strip_range, Snapshot, LIMIT};
use crate::platform::native::Field;
use crate::storage::Settings;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use windows::core::{BOOL, BSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetElemsize,
    SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::System::Variant::{VARIANT, VT_BOOL};
use windows::Win32::UI::Accessibility::{
    IUIAutomationTextPattern, IUIAutomationTextPattern2, IUIAutomationTextRange,
    IUIAutomationValuePattern, SupportedTextSelection_None, TextPatternRangeEndpoint_End as END,
    TextPatternRangeEndpoint_Start as START, TextUnit_Character, TextUnit_Line,
    TreeScope_Descendants, UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId,
    UIA_CustomControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_GroupControlTypeId, UIA_IsPasswordPropertyId, UIA_IsReadOnlyAttributeId,
    UIA_IsTextPatternAvailablePropertyId, UIA_IsValuePatternAvailablePropertyId,
    UIA_PaneControlTypeId, UIA_TextControlTypeId, UIA_TextPattern2Id, UIA_TextPatternId,
    UIA_ValuePatternId, UIA_WindowControlTypeId, UIA_CONTROLTYPE_ID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, SendMessageTimeoutW, GUITHREADINFO,
    SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT, WM_CHAR,
};

fn changed() -> Error {
    Error::new("The text or selection changed. Click where you want to dictate and try again.")
}

fn unsupported() -> Error {
    Error::new("Haste can’t type in this editor. Try a plain text box instead.")
}

pub fn focused_with(settings: &Settings) -> Result<Option<Field>> {
    scoped(|uia| {
        let Some(live) = Live::find(uia, settings, None)? else {
            return Ok(None);
        };
        let snapshot = live.read();
        live.validate(uia)?;
        let snapshot = snapshot.map_err(|error| {
            // Only an already validated, unprotected editor can keep a draft.
            if matches!(live.editor, Editor::Plain(_))
                && error.message == invalid_selection().message
            {
                Error::new(crate::context::UNCERTAIN_EDITOR)
            } else {
                error
            }
        })?;
        Ok(Some(live.capture(&snapshot)))
    })
}

pub fn insert(field: &Field, text: &str, cancel: &CancellationToken) -> Result<()> {
    if text.is_empty() || text.len() > LIMIT || text.contains('\0') {
        return Err(Error::new("Try dictating a shorter passage of plain text."));
    }
    // The caller owns a blocking worker through verification, even on cancel.
    apartment(|uia| {
        if !crate::platform::workspace::interactive() {
            return Err(changed());
        }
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
            live.validate(uia)?;
            if !crate::platform::workspace::interactive() {
                return Err(changed());
            }
            if cancel.is_cancelled() {
                return Err(Error::new("Dictation cancelled"));
            }
            Ok(())
        };
        let expected = match &live.editor {
            Editor::Native(edit) => edit.replace(&before, text, recheck)?,
            Editor::Plain(plain) => {
                let expected = before.replace(text)?;
                if before.value != expected.value && live.chromium_editor()? {
                    // A whole-value write bypasses the editor's input event and can
                    // replace its DOM without changing the application's document.
                    recheck()?;
                    send_text(live.focus, text, || {
                        if cancel.is_cancelled() {
                            return Err(Error::new("Dictation cancelled"));
                        }
                        live.check_focus()?;
                        if !has_edit_focus(&live.element, false)? {
                            return Err(changed());
                        }
                        Ok(())
                    })?;
                    return verify_text(plain, &before, &expected, || live.validate(uia));
                } else if before.value != expected.value {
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
                if result.selection != expected.selection {
                    let caret = plain.caret(&expected).map_err(|_| uncertain())?;
                    live.validate(uia).map_err(|_| uncertain())?;
                    if plain.read().map_err(|_| uncertain())? != result {
                        return Err(uncertain());
                    }
                    live.validate(uia).map_err(|_| uncertain())?;
                    if cancel.is_cancelled() || !crate::platform::workspace::interactive() {
                        return Err(uncertain());
                    }
                    unsafe { caret.Select() }.map_err(|_| uncertain())?;
                    return verify_text(plain, &before, &expected, || live.validate(uia));
                }
                expected
            }
        };
        live.validate(uia).map_err(|_| uncertain())?;
        if live.read().map_err(|_| uncertain())? != expected {
            return Err(uncertain());
        }
        live.validate(uia).map_err(|_| uncertain())
    })
}

// Only send printable Unicode to the already verified renderer, never a
// global key, accelerator, clipboard shortcut, Tab or Enter. No retry once
// any part may have reached the editor.
fn send_text(hwnd: HWND, text: &str, check: impl Fn() -> Result<()>) -> Result<()> {
    if !crate::dictation::single_line(text) {
        return Err(Error::new(
            "This editor needs a single line. Copy the full text from History → Dictation.",
        ));
    }
    let mut started = false;
    for ch in text.chars() {
        check().map_err(|error| if started { uncertain() } else { error })?;
        for unit in ch.encode_utf16(&mut [0; 2]) {
            let sent = unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    WM_CHAR,
                    WPARAM(*unit as usize),
                    LPARAM(1),
                    SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                    300,
                    None,
                )
            };
            if sent.0 == 0 {
                return Err(uncertain());
            }
            started = true;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::w;
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;

    #[test]
    fn chromium_blank_line_is_not_the_end_of_the_previous_line() {
        // ValuePattern, caret and resulting text from Electron / CodeMirror.
        for (value, pos, result, caret) in [
            ("\n", 0, "word", 4),
            ("first\n", 5, "first\nword", 10),
            ("first\nlast", 5, "first\nword\nlast", 10),
            ("first\n\n", 5, "first\nword\n", 10),
            ("first\n\n", 6, "first\nword", 10),
            ("\nlast", 0, "word\nlast", 4),
        ] {
            let mut line = Snapshot::uia(value.into(), &value[..pos], "", &value[pos..]).unwrap();
            let end = line.capture(1, 2, 3, 4, vec![5], false);
            project_blank_line(&mut line);
            let blank = line.capture(1, 2, 3, 4, vec![5], false);
            if pos == 5 {
                assert_ne!(end, blank);
                assert_eq!(blank.adjacent().0, Some('\n'));
            }
            let written = line.replace("word").unwrap();
            assert_eq!(written.value, result);
            assert_eq!(written.selection, caret..caret);
        }
    }

    #[test]
    fn targeted_text_replaces_selection_without_shortcuts_or_replay() {
        unsafe {
            let hwnd = wm::CreateWindowExW(
                wm::WS_EX_NOACTIVATE,
                w!("EDIT"),
                w!("left OLD right"),
                wm::WS_POPUP,
                0,
                0,
                250,
                40,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            assert!(!hwnd.is_null());
            let edit = Edit::from_handle(HWND(hwnd)).unwrap();
            wm::SendMessageW(hwnd, windows::Win32::UI::Controls::EM_SETSEL, 5, 8);
            for input in ["submit\r", "new\nline", "tab\t", "\u{1b}"] {
                assert!(send_text(HWND(hwnd), input, || Ok(())).is_err());
            }
            assert_eq!(edit.read().unwrap().value, "left OLD right");
            send_text(HWND(hwnd), "café 𐐀", || Ok(())).unwrap();
            assert_eq!(edit.read().unwrap().value, "left café 𐐀 right");
            let sent = std::cell::Cell::new(false);
            let err = send_text(HWND(hwnd), "xy", || {
                if sent.replace(true) {
                    Err(changed())
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
            assert_eq!(crate::control::code(&err.message), "uncertain");
            assert_eq!(edit.read().unwrap().value, "left café 𐐀x right");
            wm::DestroyWindow(hwnd);
        }
    }
}

// Chromium and AccessKit can publish the value and the selection in
// separate updates. Wait for both without ever writing a second time.
fn verify_text(
    plain: &Plain,
    before: &Snapshot,
    expected: &Snapshot,
    validate: impl Fn() -> Result<()>,
) -> Result<()> {
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        validate().map_err(|_| uncertain())?;
        let current = plain.read();
        if current.as_ref().is_ok_and(|snapshot| snapshot == expected) {
            return validate().map_err(|_| uncertain());
        }
        if Instant::now() >= deadline {
            validate().map_err(|_| uncertain())?;
            return Err(match current {
                Ok(snapshot) if snapshot == *before => {
                    Error::new("no_effect: the editor reported no change")
                }
                Ok(_) => {
                    Error::new("unverified: the edit or caret differed from the expected result")
                }
                Err(_) => uncertain(),
            });
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn gui_focus(window: Window) -> Result<HWND> {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(window.thread, &mut info) }.map_err(|_| changed())?;
    if (info.hwndActive != window.hwnd && info.hwndActive != info.hwndFocus)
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
        let active = unsafe { uia.GetFocusedElement() }.map_err(|_| changed())?;
        let handle = window.bound(uia, &active)?;
        let kind = unsafe { active.CurrentControlType() }.map_err(|_| stale())?;
        let (element, handle, window_fallback) = if kind == UIA_WindowControlTypeId {
            // Some AccessKit providers report the root here, but still mark
            // their focused composer. A lone *unfocused* edit is not consent.
            if handle != hwnd {
                return Err(changed());
            }
            let Some(edit) = focused_child(uia, &active)? else {
                if native.is_some() || editor_host(pid)? {
                    return Err(unsupported());
                }
                return non_editor(uia, window, focus, &active);
            };
            let handle = window.bound(uia, &edit)?;
            (edit, handle, true)
        } else {
            if native.is_none() && !plain_edit(&active, kind, pid)? {
                return non_editor(uia, window, focus, &active);
            }
            (active, handle, false)
        };
        if !unsafe { element.CurrentIsEnabled() }
            .map_err(|_| stale())?
            .as_bool()
        {
            return Err(unsupported());
        }
        let id = identity(&element)?;
        if expected.is_some_and(|f| f.runtime_id != id) {
            return Err(changed());
        }
        let editor = match native {
            Some(edit) if handle == focus => Editor::Native(edit),
            Some(_) => return Err(changed()),
            None => {
                ensure_unprotected(&element)?;
                Editor::Plain(Plain::new(&element)?)
            }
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

    fn chromium_editor(&self) -> Result<bool> {
        let framework = unsafe { self.element.CurrentFrameworkId() }.map_err(|_| stale())?;
        if framework.to_string() != "Chrome" {
            return Ok(false);
        }
        let mut class = [0u16; 64];
        let n = unsafe { GetClassNameW(self.focus, &mut class) } as usize;
        match String::from_utf16_lossy(&class[..n]).as_str() {
            "Chrome_RenderWidgetHostHWND" | "Chrome_WidgetWin_1" => Ok(true),
            _ => Err(unsupported()),
        }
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
            let active = uia.GetFocusedElement().map_err(|_| changed())?;
            let active = if self.window_fallback {
                if self.window.element(&active)? != self.window.hwnd
                    || active.CurrentControlType().map_err(|_| changed())?
                        != UIA_WindowControlTypeId
                {
                    return Err(changed());
                }
                focused_child(uia, &active)?.ok_or_else(changed)?
            } else {
                active
            };
            let handle = self.window.bound(uia, &active)?;
            if matches!(self.editor, Editor::Plain(_)) {
                ensure_unprotected(&active)?;
            }
            if !uia
                .CompareElements(&self.element, &active)
                .map_err(|_| changed())?
                .as_bool()
                || identity(&active)? != self.id
                || !has_edit_focus(&active, self.window_fallback)?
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
        self.check_focus()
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

// A negative probe authorizes command routing. In a browser the HWND can
// stay unchanged while UIA focus moves from a button into a text field.
fn non_editor(
    uia: &Automation,
    window: Window,
    focus: HWND,
    original: &Element,
) -> Result<Option<Live>> {
    unsafe {
        let active = uia.GetFocusedElement().map_err(|_| changed())?;
        window.bound(uia, &active)?;
        if !uia
            .CompareElements(original, &active)
            .map_err(|_| changed())?
            .as_bool()
            || !active
                .CurrentHasKeyboardFocus()
                .map_err(|_| changed())?
                .as_bool()
            || !active.CurrentIsEnabled().map_err(|_| changed())?.as_bool()
            || active
                .CurrentIsOffscreen()
                .map_err(|_| changed())?
                .as_bool()
            || gui_focus(window)? != focus
            || GetForegroundWindow() != window.hwnd
        {
            return Err(changed());
        }
    }
    Ok(None)
}

fn editor_host(pid: u32) -> Result<bool> {
    let name = crate::context::process_name_for_pid(pid).ok_or_else(stale)?;
    Ok(crate::platform::native::terminal(&name)
        || ["Code.exe", "Code - Insiders.exe", "Cursor.exe", "Compi.exe"]
            .iter()
            .any(|host| name.eq_ignore_ascii_case(host)))
}

// UIA defaults an unsupported IsPassword property to false. Require
// explicit evidence before reading text or allowing local draft recovery.
fn ensure_unprotected(element: &Element) -> Result<()> {
    let password = unsafe { element.GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true) }
        .map_err(|_| super::protected())?;
    if boolean(&password) == Some(false) {
        Ok(())
    } else {
        Err(super::protected())
    }
}

fn boolean(value: &VARIANT) -> Option<bool> {
    unsafe {
        let attr = &value.Anonymous.Anonymous;
        (attr.vt == VT_BOOL).then(|| attr.Anonymous.boolVal.0 != 0)
    }
}

/// ValuePattern alone doesn't establish editable text (e.g. a slider), and
/// TextPattern alone doesn't authorize rewriting a rich document or terminal.
fn plain_edit(element: &Element, kind: UIA_CONTROLTYPE_ID, pid: u32) -> Result<bool> {
    if kind == UIA_EditControlTypeId {
        return Ok(true);
    }
    if ![
        UIA_DocumentControlTypeId,
        UIA_CustomControlTypeId,
        UIA_PaneControlTypeId,
        UIA_GroupControlTypeId,
        UIA_TextControlTypeId,
        UIA_ComboBoxControlTypeId,
    ]
    .contains(&kind)
    {
        return Ok(false);
    }
    unsafe {
        let role = element.CurrentAriaRole().map_err(|_| stale())?.to_string();
        if matches!(role.as_str(), "textbox" | "searchbox") {
            if kind == UIA_DocumentControlTypeId {
                return Err(unsupported());
            }
            return Ok(true);
        }
        // In a terminal even a read-only document can be a live shell prompt.
        if editor_host(pid)? || kind == UIA_ComboBoxControlTypeId {
            return Err(unsupported());
        }
        let available = |property| {
            let status = element
                .GetCurrentPropertyValue(property)
                .map_err(|_| stale())?;
            boolean(&status).ok_or_else(unsupported)
        };
        if available(UIA_IsValuePatternAvailablePropertyId)? {
            let value: IUIAutomationValuePattern = element
                .GetCurrentPatternAs(UIA_ValuePatternId)
                .map_err(|_| stale())?;
            if !value.CurrentIsReadOnly().map_err(|_| stale())?.as_bool() {
                return Err(unsupported());
            }
        }
        if available(UIA_IsTextPatternAvailablePropertyId)? {
            let text: IUIAutomationTextPattern = element
                .GetCurrentPatternAs(UIA_TextPatternId)
                .map_err(|_| stale())?;
            let read_only = text
                .DocumentRange()
                .and_then(|doc| doc.GetAttributeValue(UIA_IsReadOnlyAttributeId))
                .map_err(|_| unsupported())?;
            if boolean(&read_only) != Some(true) {
                return Err(unsupported());
            }
        } else if kind == UIA_DocumentControlTypeId {
            return Err(unsupported());
        }
    }
    Ok(false)
}

fn has_edit_focus(element: &Element, root_reported: bool) -> Result<bool> {
    unsafe {
        if element
            .CurrentHasKeyboardFocus()
            .map_err(|_| changed())?
            .as_bool()
        {
            return Ok(true);
        }
        if !root_reported {
            return Ok(false);
        }
        // An AccessKit root may own keyboard focus while its input exposes
        // the active system caret. A stored selection alone isn't evidence.
        let text: IUIAutomationTextPattern2 = element
            .GetCurrentPatternAs(UIA_TextPattern2Id)
            .map_err(|_| unsupported())?;
        let mut active = BOOL(0);
        text.GetCaretRange(&mut active).map_err(|_| unsupported())?;
        Ok(active.as_bool())
    }
}

fn focused_child(uia: &Automation, root: &Element) -> Result<Option<Element>> {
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
        if !(0..=256).contains(&count) {
            return Err(unsupported());
        }
        if count == 1 {
            // Only a candidate: validate() requires positive keyboard or caret
            // focus on every access, after checking ownership and protection.
            return found.GetElement(0).map(Some).map_err(|_| stale());
        }
        let mut candidate = None;
        for index in 0..count {
            let el = found.GetElement(index).map_err(|_| stale())?;
            if el.CurrentHasKeyboardFocus().map_err(|_| stale())?.as_bool()
                && candidate.replace(el).is_some()
            {
                return Err(invalid_selection());
            }
        }
        if count != 0 && candidate.is_none() {
            return Err(unsupported());
        }
        Ok(candidate)
    }
}

struct Plain {
    value: IUIAutomationValuePattern,
    text: IUIAutomationTextPattern,
    codemirror: bool,
}

// Chromium represents an empty CodeMirror line as a <br>. When that line
// gains text, the <br> disappears and adjacent text blocks gain separators.
// Project only the UIA snapshot, never write this value back to the editor.
fn project_blank_line(snapshot: &mut Snapshot) {
    let pos = snapshot.selection.start;
    let left = &snapshot.value[..pos];
    let right = &snapshot.value[pos + 1..];
    let leading = !left.is_empty() && !left.ends_with('\n');
    let trailing = !right.is_empty() && !right.starts_with('\n');
    match (leading, trailing) {
        (false, false) => {
            snapshot.value.remove(pos);
        }
        (true, true) => snapshot.value.insert(pos, '\n'),
        _ => {}
    }
    let caret = pos + usize::from(leading);
    snapshot.selection = caret..caret;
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
                })
                .ok_or_else(|| Error::new(crate::context::UNCERTAIN_EDITOR))?;
            let codemirror = element.CurrentFrameworkId().is_ok_and(|id| id == "Chrome")
                && element.CurrentClassName().is_ok_and(|class| {
                    class
                        .to_string()
                        .split_ascii_whitespace()
                        .any(|c| c == "cm-content")
                });
            Ok(Self {
                value,
                text,
                codemirror,
            })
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
                return Err(Error::new(
                    "This document is too large. Try a smaller text box.",
                ));
            }
            let value = String::from_utf16(&value).map_err(|_| unsupported())?;
            let text = &self.text;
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
            let mut snapshot = Snapshot::uia(
                value,
                &range_text(&before)?,
                &range_text(&selected)?,
                &range_text(&after)?,
            )?;
            // The same exposed byte offset can mean either side of a line
            // boundary. Only the actual line range distinguishes them.
            if self.codemirror
                && snapshot.selection.is_empty()
                && snapshot.value[snapshot.selection.start..].starts_with('\n')
            {
                let line = selected.Clone().map_err(|_| invalid_selection())?;
                line.ExpandToEnclosingUnit(TextUnit_Line)
                    .map_err(|_| invalid_selection())?;
                if selected
                    .CompareEndpoints(START, &line, START)
                    .map_err(|_| invalid_selection())?
                    == 0
                    && range_text(&line)? == "\n"
                {
                    project_blank_line(&mut snapshot);
                }
            }
            Ok(snapshot)
        }
    }

    /// TextUnit_Character may mean a grapheme, Unicode scalar or UTF-16 unit.
    /// Locate the exact prefix before selecting; never guess a caret offset.
    fn caret(&self, expected: &Snapshot) -> Result<IUIAutomationTextRange> {
        let text = &self.text;
        let prefix = &expected.value[..expected.selection.start];
        unsafe {
            let document = text.DocumentRange().map_err(|_| invalid_selection())?;
            if !strip_range(&expected.value, &range_text(&document)?)?.is_empty() {
                return Err(changed());
            }
            let mut low = 0;
            let mut high = (prefix.encode_utf16().count() + prefix.matches('\n').count()) as i32;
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
                let offset = expected.value.len() - strip_range(&expected.value, &actual)?.len();
                if offset == prefix.len() {
                    let point = candidate.Clone().map_err(|_| invalid_selection())?;
                    point
                        .MoveEndpointByRange(START, &candidate, END)
                        .map_err(|_| invalid_selection())?;
                    return Ok(point);
                }
                if offset < prefix.len() {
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
