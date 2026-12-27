//! macOS Accessibility (AXUIElement) dictation and background control.
//!
//! Dictation pins the focused element, rechecks all exposed draft evidence,
//! and verifies a single edit. Never post input to the global event stream.

use super::request::{check_invocation, Op, Request};
use super::text::{invalid_selection, Snapshot, LIMIT};
use super::Field;
use crate::clipboard;
use crate::error::{Error, Result};
use crate::platform::macos::{self, Ax, AxIdentity, WindowInfo};
use crate::safety::{Decision, DefaultGate, SafetyGate};
use crate::storage::Settings;
use core_graphics::event::{CGEvent, CGEventFlags, CGEventType, KeyCode};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const VERIFY: Duration = Duration::from_millis(500);
const PASTE_READ: Duration = Duration::from_secs(2);

fn changed() -> Error {
    Error::new(
        "The focused field, text or selection changed. Place the caret again before inserting",
    )
}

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

fn unsupported() -> Error {
    Error::new("Haste can’t insert text here. Click in a plain text field and try again.")
}

fn unavailable() -> Error {
    Error::new("unavailable: macOS Accessibility could not locate a usable control. Inspect the exact window and label")
}

fn accessibility_required() -> Error {
    Error::with_fix(
        "Accessibility access is required to read and edit the focused text field",
        "Grant Haste (or the terminal running it) access in System Settings → Privacy & Security → Accessibility, then try again",
    )
}

fn poll(mut check: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if check() {
            return true;
        }
        if start.elapsed() >= VERIFY {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn secure(element: &Ax, role: &str) -> bool {
    role == "AXSecureTextField"
        || macos::ax_subrole(element).is_some_and(|s| s == "AXSecureTextField")
        || macos::ax_bool_attr(element, "AXProtectedContent") == Some(true)
}

fn editor(element: &Ax, pid: u32) -> Result<bool> {
    if macos::ax_pid(element) != Some(pid) {
        return Err(changed());
    }
    let role = macos::ax_role(element).ok_or_else(changed)?;
    if role == "AXSecureTextField" || !macos::ax_unprotected(element) {
        return Err(protected());
    }
    let flag = |key| macos::ax_bool_checked(element, key).map_err(|_| changed());
    if flag("AXFocused")? == Some(false) {
        return Err(changed());
    }
    let editable = flag("AXEditable")?;
    let editable_group = role == "AXGroup"
        && (editable == Some(true) || macos::ax_editable_root(element).map_err(|_| changed())?);
    if !editor_role(&role, editable, editable_group)? {
        return Ok(false);
    }
    if editable == Some(false)
        || flag("AXReadOnly")? == Some(true)
        || flag("AXEnabled")? == Some(false)
    {
        return Err(unsupported());
    }
    Ok(true)
}

// A negative answer releases ordinary speech as a command. An unfamiliar
// role, or an editability flag contradicting the role, is not that answer.
fn editor_role(role: &str, editable: Option<bool>, editable_group: bool) -> Result<bool> {
    if macos::editable_role(role) || editable_group {
        Ok(true)
    } else if macos::non_editor_role(role) && editable != Some(true) {
        Ok(false)
    } else {
        Err(Error::new(crate::context::UNCERTAIN_EDITOR))
    }
}

fn snapshot_from_ax(value: String, start: usize, length: usize) -> Result<Snapshot> {
    let end = start.checked_add(length).ok_or_else(invalid_selection)?;
    Snapshot::utf16_range(value, start, end)
}

fn read_value(element: &Ax) -> Result<String> {
    let value = if let Some(value) = macos::ax_value_string(element) {
        value
    } else {
        let units = macos::ax_number(element, "AXNumberOfCharacters")
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n <= LIMIT)
            .ok_or_else(unsupported)?;
        if units == 0 {
            return Ok(String::new());
        }
        macos::ax_string_for_range(element, 0, units)
            .filter(|s| s.encode_utf16().count() == units)
            .ok_or_else(unsupported)?
    };
    if value.len() > LIMIT {
        return Err(Error::new("The document is too large to verify safely"));
    }
    Ok(value)
}

#[derive(PartialEq, Eq)]
enum Draft {
    Exact(Snapshot),
    // No range means the app, not Haste, owns the insertion point. Retain
    // all available evidence (including selected text) only as a digest.
    Opaque {
        value: String,
        selected: Option<String>,
    },
}

impl Draft {
    fn read(element: &Ax) -> Result<Self> {
        let value = read_value(element)?;
        if let Some((start, length)) =
            macos::ax_selected_range(element).map_err(|_| invalid_selection())?
        {
            return snapshot_from_ax(value, start, length).map(Self::Exact);
        }
        let selected = macos::ax_string(element, "AXSelectedText");
        if let Some(text) = selected.as_deref().filter(|s| !s.is_empty()) {
            unique_selection(&value, text)?;
        }
        Ok(Self::Opaque { value, selected })
    }

    fn capture(&self, pid: u32, window: u64, identity: u64, element: &Ax) -> Field {
        let mut field = match self {
            Self::Exact(snapshot) => snapshot.capture(pid, window, 0, identity, Vec::new(), false),
            Self::Opaque { value, selected } => {
                let mut digest = Sha256::new();
                digest.update(value.as_bytes());
                if let Some(selection) = selected {
                    digest.update([0xff]); // not a UTF-8 byte
                    digest.update(selection.as_bytes());
                }
                Field {
                    pid,
                    window_id: window,
                    thread: 0,
                    focus_handle: identity,
                    runtime_id: Vec::new(),
                    digest: digest.finalize().into(),
                    selection: None,
                    original: None,
                    adjacent: (None, None),
                    window_fallback: false,
                }
            }
        };
        field.original = Some(AxIdentity::new(element));
        field
    }
}

fn unique_selection(value: &str, selected: &str) -> Result<std::ops::Range<usize>> {
    let start = value.find(selected).ok_or_else(invalid_selection)?;
    // rfind also catches overlapping matches, e.g. "aa" in "aaa".
    if value.rfind(selected) != Some(start) {
        return Err(invalid_selection());
    }
    Ok(start..start + selected.len())
}

// Without a caret offset, prove that *only* the transcript was inserted.
// Common prefix/suffix can overlap for repeated text, so allow every splice
// point in their intersection, not merely the first occurrence of the words.
fn inserted_once(before: &str, after: &str, text: &str) -> bool {
    if after.len() != before.len() + text.len() {
        return false;
    }
    let prefix: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let suffix: usize = before
        .chars()
        .rev()
        .zip(after.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let start = before.len() - suffix;
    start <= prefix
        && after[start..]
            .find(text)
            .is_some_and(|i| start + i <= prefix)
}

fn verifies_opaque(before: &str, selected: Option<&str>, after: &str, text: &str) -> bool {
    let Some(selected) = selected.filter(|s| !s.is_empty()) else {
        return inserted_once(before, after, text);
    };
    let Ok(range) = unique_selection(before, selected) else {
        return false;
    };
    before != after
        && after
            .strip_prefix(&before[..range.start])
            .and_then(|s| s.strip_prefix(text))
            == Some(&before[range.end..])
}

// A web composer may append a separator to a paste at the end of the draft.
// Require the entire expected value and the collapsed caret after that one
// space. Never trim the draft, move the browser's caret, or paste again.
fn expected_caret(method: Method, expected: &Snapshot, utf16: usize, after: &str) -> Option<usize> {
    if after == expected.value {
        return Some(utf16);
    }
    if method != Method::BrowserPaste || expected.selection.start != expected.value.len() {
        return None;
    }
    // Chromium contenteditable uses a non-breaking space at the end of a line.
    let body = after.strip_suffix([' ', '\u{a0}'])?;
    if let Some(prefix) = expected.value.strip_suffix(' ') {
        return (body == prefix).then_some(utf16);
    }
    (body == expected.value && !body.ends_with(char::is_whitespace)).then_some(utf16 + 1)
}

fn focused_editor(pid: u32, window_id: u64) -> Result<Ax> {
    if !macos::interactive() {
        return Err(changed());
    }
    if macos::frontmost_pid() != Some(pid) {
        return Err(changed());
    }
    let window = macos::frontmost_window(pid).ok_or_else(changed)?;
    if window.id != window_id {
        return Err(changed());
    }
    let element = macos::ax_focused_for_pid(pid).map_err(|_| changed())?;
    if !editor(&element, pid)? {
        return Err(changed());
    }
    Ok(element)
}

fn validate_focus(pid: u32, window_id: u64, identity: u64) -> Result<Ax> {
    let element = focused_editor(pid, window_id)?;
    if macos::ax_identity(&element) != Some(identity) {
        return Err(changed());
    }
    Ok(element)
}

fn validate_target_window(pid: u32, window_id: u64, settings: &Settings) -> Result<()> {
    if pid == 0 || pid == std::process::id() || window_id == 0 {
        return Err(Error::new("Choose a window belonging to another app"));
    }
    if !macos::interactive() {
        return Err(Error::new("Unlock your Mac before dictating."));
    }
    // Dictation needs ownership, never a title (including before exclusions).
    if macos::visible_window(pid, window_id, false).is_none()
        || macos::process_name_for_pid(pid).is_none()
    {
        return Err(stale());
    }
    match DefaultGate::from_settings(settings).decide(
        "get_window_state",
        &json!({"pid": pid, "window_id": window_id}),
    ) {
        Decision::Allow => Ok(()),
        Decision::Deny(reason) => {
            if reason.contains("excluded") || reason.contains("protected") {
                Err(Error::new("Dictation is disabled for this app"))
            } else {
                Err(Error::new(reason))
            }
        }
        Decision::Ask(_) => Err(Error::new("The target app requires permission")),
    }
}

pub fn focused_with(settings: &Settings) -> Result<Option<Field>> {
    if !macos::accessibility_trusted() {
        return Err(accessibility_required());
    }
    if !macos::interactive() {
        return Err(Error::new("Unlock your Mac before dictating."));
    }
    // Losing a previously authorized destination during the probe is not
    // evidence that the user was speaking outside an editor.
    let pid = macos::frontmost_pid().ok_or_else(changed)?;
    let window = macos::frontmost_window(pid).ok_or_else(changed)?;
    validate_target_window(pid, window.id, settings)?;
    let element = macos::ax_focused_for_pid(pid)?;
    let editable = editor(&element, pid)?;
    let dev = std::env::var_os("HASTE_DEV_RUNNER").is_some();
    if dev {
        let role = macos::ax_role(&element);
        let role = match role.as_deref() {
            Some(role) if macos::editable_role(role) || role == "AXGroup" => role,
            _ => "other",
        };
        eprintln!("Haste: dictation pid={pid} role={role} editor={editable}");
    }
    if !editable {
        return Ok(None);
    }
    // This is an authorized, unprotected editor. A missing draft or an
    // ambiguous selection should leave the words available for recovery.
    let draft = Draft::read(&element).map_err(|_| Error::new(crate::context::UNCERTAIN_EDITOR))?;
    let identity = macos::ax_identity(&element)
        .filter(|&id| id != 0)
        .ok_or_else(changed)?;
    let field = draft.capture(pid, window.id, identity, &element);
    let method = method(&element, &field)?;
    if dev {
        eprintln!(
            "Haste: dictation pid={pid} range={} method={method:?}",
            field.has_selection()
        );
    }
    if matches!(method, Method::Paste | Method::BrowserPaste) {
        paste_menu(pid)?;
        if !clipboard::pasteboard_allowed() {
            return Err(Error::new(clipboard::PERMISSION));
        }
    }
    if !validate_focus(pid, window.id, identity)?.same_element(&element) {
        return Err(changed());
    }
    Ok(Some(field))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Method {
    SelectedText,
    Value,
    Paste,
    BrowserPaste,
}

fn method(element: &Ax, field: &Field) -> Result<Method> {
    let app = macos::process_name_for_pid(field.pid).ok_or_else(changed)?;
    // Chromium can acknowledge a closed menu's AXPress or an AX string
    // setter without delivering an edit to the page. Use its normal paste
    // shortcut, addressed only to the verified browser process.
    if macos::chromium_editor(field.pid, &app) {
        return Ok(if macos::can_post_events() {
            Method::BrowserPaste
        } else {
            Method::Paste
        });
    }
    if field.has_selection() {
        if macos::ax_settable_string(element, "AXSelectedText") {
            return Ok(Method::SelectedText);
        }
        // Whole-value writes bypass the site's draft model.
        let web = matches!(app.as_str(), "safari" | "firefox")
            || app.eq_ignore_ascii_case("discord")
            || macos::ax_role(element).as_deref() == Some("AXGroup");
        if !web && macos::ax_settable_string(element, "AXValue") {
            return Ok(Method::Value);
        }
    }
    if super::terminal(&app) {
        return Err(unsupported());
    }
    Ok(Method::Paste)
}

fn paste_shortcut(key: &str, modifiers: Option<i64>) -> bool {
    // AX uses zero for Command alone; Shift, Option, Control and NoCommand
    // are independent bits. Never press Paste and Match Style or another key.
    key.eq_ignore_ascii_case("v") && modifiers == Some(0)
}

fn browser_paste_events() -> Result<[CGEvent; 4]> {
    // Build the complete chord before sending anything. A private source
    // keeps held talk modifiers out of the browser's shortcut.
    let source = CGEventSource::new(CGEventSourceStateID::Private).map_err(|_| unsupported())?;
    let key = |code, down| {
        let event =
            CGEvent::new_keyboard_event(source.clone(), code, down).map_err(|_| unsupported())?;
        if code == KeyCode::COMMAND {
            event.set_type(CGEventType::FlagsChanged);
        }
        event.set_flags(if code == KeyCode::COMMAND && !down {
            CGEventFlags::empty()
        } else {
            CGEventFlags::CGEventFlagCommand
        });
        Ok::<_, Error>(event)
    };
    const ANSI_V: u16 = 0x09;
    Ok([
        key(KeyCode::COMMAND, true)?,
        key(ANSI_V, true)?,
        key(ANSI_V, false)?,
        key(KeyCode::COMMAND, false)?,
    ])
}

fn is_paste(item: &Ax, pid: u32) -> bool {
    macos::ax_string(item, "AXMenuItemCmdChar").is_some_and(|key| {
        key.eq_ignore_ascii_case("v")
            && paste_shortcut(&key, macos::ax_number(item, "AXMenuItemCmdModifiers"))
            && macos::ax_pid(item) == Some(pid)
            && macos::ax_role(item).as_deref() == Some("AXMenuItem")
    })
}

fn paste_menu(pid: u32) -> Result<Ax> {
    let app = macos::ax_application(pid).ok_or_else(changed)?;
    let bar = macos::ax_menu_bar(&app).ok_or_else(unsupported)?;
    let headings = macos::ax_children(&bar);
    // Prefer Edit; on localized systems require a unique Command-V among
    // top-level menus. Never open a menu or traverse submenus.
    let mut edits = headings
        .iter()
        .filter(|heading| macos::ax_title(heading).is_some_and(|t| t.eq_ignore_ascii_case("Edit")));
    let edit = edits.next();
    if edits.next().is_some() {
        return Err(unsupported());
    }
    let mut found = None;
    for heading in &headings {
        if edit.is_some_and(|edit| !heading.same_element(edit)) {
            continue;
        }
        for menu in macos::ax_children(heading) {
            for item in macos::ax_children(&menu) {
                if is_paste(&item, pid) && found.replace(item).is_some() {
                    return Err(unsupported());
                }
            }
        }
    }
    found.ok_or_else(unsupported)
}

// Web editors rewrite their own contents, so matching the draft afterwards
// can fail on a good paste. Paste went to the verified field; once the text is
// read, it was delivered. Only a paste nobody picked up is a failure.
fn paste_result(seen: Result<()>, read: Option<bool>) -> Result<()> {
    if read == Some(true) {
        return Ok(());
    }
    seen
}

pub fn insert(field: &Field, text: &str, cancel: &CancellationToken) -> Result<()> {
    insert_checked(field, text, cancel, |_| Ok(()))
}

// Remote edits also keep the original AX object and must reauthorize each
// mutation, including a separate caret correction after the text lands.
pub(crate) fn insert_checked(
    field: &Field,
    text: &str,
    cancel: &CancellationToken,
    before_write: impl Fn(&Ax) -> Result<()>,
) -> Result<()> {
    if text.is_empty() || text.len() > LIMIT || text.contains('\0') {
        return Err(Error::new(
            "Provide non-empty plain text without NUL characters",
        ));
    }
    if cancel.is_cancelled() {
        return Err(Error::new("Dictation cancelled"));
    }
    validate_target_window(field.pid, field.window_id, &Settings::load())?;
    let element = validate_focus(field.pid, field.window_id, field.focus_handle)?;
    if !field
        .original
        .as_ref()
        .is_some_and(|id| id.matches(&element))
    {
        return Err(changed());
    }
    let before = Draft::read(&element)?;
    if before.capture(field.pid, field.window_id, field.focus_handle, &element) != *field {
        return Err(changed());
    }
    let method = method(&element, field)?;
    let expected = match &before {
        Draft::Exact(snapshot) => Some(snapshot.replace(text)?),
        Draft::Opaque { value, selected } => {
            if value.len() - selected.as_deref().map_or(0, str::len) + text.len() > LIMIT {
                return Err(unsupported());
            }
            None
        }
    };
    let authorize = |element: &Ax| -> Result<()> {
        before_write(element)?;
        // An app-wide menu action needs the same live responder, not just an
        // editor that was focused before the (possibly slow) draft queries.
        if macos::frontmost_pid() != Some(field.pid)
            || !macos::ax_focused_for_pid(field.pid)
                .is_ok_and(|current| current.same_element(element))
        {
            return Err(changed());
        }
        // AX queries can block long enough for the owner to disappear.
        if cancel.is_cancelled() {
            return Err(Error::new("Dictation cancelled"));
        }
        Ok(())
    };
    let recheck = || -> Result<()> {
        validate_target_window(field.pid, field.window_id, &Settings::load())?;
        let current = validate_focus(field.pid, field.window_id, field.focus_handle)?;
        if !current.same_element(&element) || Draft::read(&current)? != before {
            return Err(changed());
        }
        authorize(&current)
    };

    let verify = |supplied: Option<&AtomicBool>| -> Result<()> {
        let caret = expected.as_ref().map(|snapshot| {
            snapshot.value[..snapshot.selection.start]
                .encode_utf16()
                .count()
        });
        let mut requested_caret = false;
        // Give the editor time to show the text after the clipboard is read.
        let mut deadline = Instant::now()
            + if matches!(method, Method::Paste | Method::BrowserPaste) {
                PASTE_READ
            } else {
                VERIFY
            };
        let mut waiting = supplied.is_some();
        loop {
            if waiting && supplied.is_some_and(|read| read.load(Ordering::Relaxed)) {
                waiting = false;
                deadline = Instant::now() + VERIFY;
            }
            let current = focused_editor(field.pid, field.window_id).map_err(|_| uncertain())?;
            if cancel.is_cancelled() || !current.same_element(&element) {
                return Err(uncertain());
            }
            if let Ok(after) = read_value(&current) {
                let observed = expected
                    .as_ref()
                    .zip(caret)
                    .and_then(|(draft, offset)| expected_caret(method, draft, offset, &after));
                match (&before, observed) {
                    (Draft::Opaque { value, selected }, None)
                        if verifies_opaque(value, selected.as_deref(), &after, text) =>
                    {
                        break;
                    }
                    (_, Some(caret)) => {
                        let range = macos::ax_selected_range(&current).map_err(|_| uncertain())?;
                        if range == Some((caret, 0)) {
                            break;
                        }
                        // Correct a direct whole-value edit only once and only
                        // after it lands. Paste owns its own caret and undo.
                        if method == Method::Value
                            && !requested_caret
                            && macos::ax_settable_string(&current, "AXSelectedTextRange")
                        {
                            requested_caret = true;
                            authorize(&current).map_err(|_| uncertain())?;
                            if !macos::ax_set_selected_range(&current, caret, 0) {
                                return Err(uncertain());
                            }
                        }
                    }
                    _ => {}
                }
            }
            if Instant::now() >= deadline {
                return Err(if waiting {
                    Error::new(clipboard::UNREAD)
                } else {
                    uncertain()
                });
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        validate_target_window(field.pid, field.window_id, &Settings::load())
            .map_err(|_| uncertain())?;
        Ok(())
    };

    // Choose the transport before the first mutation. Even a failed AX call
    // may have reached the app; never fall through to another write.
    if matches!(method, Method::Paste | Method::BrowserPaste) {
        let events = (method == Method::BrowserPaste)
            .then(browser_paste_events)
            .transpose()?;
        return clipboard::with_pasteboard(text, recheck, |unchanged, supplied| {
            let item = paste_menu(field.pid)?;
            if macos::ax_enabled(&item) != Some(true) {
                return Err(unsupported());
            }
            recheck()?;
            if !unchanged() || cancel.is_cancelled() {
                return Err(changed());
            }
            if let Some(events) = events {
                // Keep event order, including the final modifier release.
                // Never post to the system-wide keyboard stream.
                for (i, event) in events.iter().enumerate() {
                    if i != 0 {
                        std::thread::sleep(Duration::from_millis(3));
                    }
                    event.post_to_pid(field.pid as libc::pid_t);
                }
            } else {
                // AXPress can time out after delivery. The actual field
                // change, not the return code, is the receipt.
                macos::ax_action(&item, "AXPress");
            }
            let sent = Instant::now();
            let seen = verify(supplied);
            let read = supplied.map(|read| {
                if seen.is_err() {
                    // Leaving the field ends the check early. Keep the text on
                    // the clipboard until the app has had time to take it.
                    while !read.load(Ordering::Relaxed) && sent.elapsed() < PASTE_READ {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    std::thread::sleep(VERIFY.saturating_sub(sent.elapsed()));
                }
                read.load(Ordering::Relaxed)
            });
            if std::env::var_os("HASTE_DEV_RUNNER").is_some() {
                eprintln!(
                    "Haste: dictation {method:?} clipboard_read={read:?} seen={}",
                    seen.is_ok()
                );
            }
            paste_result(seen, read)
        });
    }
    recheck()?;
    let applied = match method {
        Method::SelectedText => macos::ax_set_string(&element, "AXSelectedText", text),
        Method::Value => {
            let expected = expected.as_ref().ok_or_else(invalid_selection)?;
            macos::ax_set_string(&element, "AXValue", &expected.value)
        }
        Method::Paste | Method::BrowserPaste => unreachable!(),
    };
    if !applied {
        return Err(uncertain());
    }
    verify(None)
}

// ---- Background native_action ---------------------------------------------

struct Window {
    pid: u32,
    info: WindowInfo,
    root: Ax,
}

impl Window {
    fn open(pid: u32, id: Option<u64>, settings: &Settings) -> Result<Self> {
        if !macos::accessibility_trusted() {
            return Err(Error::with_fix(
                "unavailable: macOS Accessibility access is required for native control",
                "Grant Haste (or the terminal running it) access in System Settings → Privacy & Security → Accessibility",
            ));
        }
        let info = match id {
            Some(id) => macos::window_info(id)
                .filter(|window| window.pid == pid)
                .ok_or_else(stale)?,
            None => macos::frontmost_window(pid).ok_or_else(stale)?,
        };
        // The gate resolves the app from its PID and refuses app labels.
        match DefaultGate::from_settings(settings).decide(
            "get_window_state",
            &json!({"pid": pid, "window_id": info.id}),
        ) {
            Decision::Allow => {}
            Decision::Deny(reason) => return Err(Error::new(reason)),
            Decision::Ask(_) => return Err(Error::new("The target app requires permission")),
        }
        let app = macos::ax_application(pid).ok_or_else(unavailable)?;
        let root = macos::ax_window_by_info(&app, &info).ok_or_else(unavailable)?;
        Ok(Self { pid, info, root })
    }

    fn validate(&self) -> Result<()> {
        if !macos::interactive() {
            return Err(stale());
        }
        let info = macos::window_info(self.info.id)
            .filter(|window| window.pid == self.pid)
            .ok_or_else(stale)?;
        if (info.x - self.info.x).abs() > 4.0 || (info.y - self.info.y).abs() > 4.0 {
            return Err(stale());
        }
        Ok(())
    }
}

fn foreground_pid() -> Option<u32> {
    macos::frontmost_pid()
}

pub fn window_for(pid: u32) -> Result<u64> {
    if !macos::accessibility_trusted() {
        return Err(Error::with_fix(
            "unavailable: macOS Accessibility access is required for native control",
            "Grant Haste access in System Settings → Privacy & Security → Accessibility",
        ));
    }
    if pid == 0 || pid == std::process::id() {
        return Err(Error::new("Choose a window belonging to another app"));
    }
    macos::frontmost_window(pid)
        .map(|window| window.id)
        .ok_or_else(stale)
}

pub fn verify_window(pid: u32, window_id: u64) -> Result<()> {
    let settings = Settings::load();
    if !macos::interactive() {
        return Err(Error::new("Unlock your Mac before acting."));
    }
    Window::open(pid, Some(window_id), &settings)
        .map(|_| ())
        .map_err(|e| {
            if e.message.starts_with("unavailable:") {
                e
            } else {
                stale()
            }
        })
}

pub async fn execute(args: &Value) -> Result<String> {
    let req = Request::parse(args)?;
    let settings = Settings::load();
    let window = Window::open(req.pid, req.window_id, &settings)?;
    if req.op == Op::Inspect {
        return inspect(&window, &req);
    }
    let foreground = foreground_pid();
    let check = || -> Result<()> {
        window.validate()?;
        if foreground_pid() != foreground {
            return Err(stale());
        }
        Ok(())
    };
    check()?;

    let target = if req.op == Op::Minimize {
        window.root.clone()
    } else {
        if req.op == Op::Shortcut {
            return Err(Error::new(
                "unavailable: keyboard accelerators are not available through macOS Accessibility. Invoke the control by its label instead",
            ));
        }
        find(&window.root, &req)?
    };
    if macos::ax_enabled(&target) == Some(false) {
        return Err(Error::new("The requested control is disabled"));
    }
    if req.op == Op::Minimize {
        let active = macos::frontmost_window(req.pid).map(|window| window.id);
        if active == Some(window.info.id) {
            return Err(Error::new(
                "Minimizing the active window would move focus. Minimize it yourself",
            ));
        }
    }
    let summary = match req.op {
        Op::Inspect | Op::Shortcut => unreachable!(),
        Op::Minimize => {
            if macos::ax_minimized(&window.root) != Some(true) {
                check()?;
                if !macos::ax_set_minimized(&window.root, true) {
                    return Err(uncertain());
                }
            }
            if !poll(|| macos::ax_minimized(&window.root) == Some(true)) {
                return Err(uncertain());
            }
            "Window minimized."
        }
        Op::Toggle => {
            let before = macos::ax_bool_value(&target).ok_or_else(unsupported)?;
            check()?;
            if !macos::ax_action(&target, "AXPress")
                && !macos::ax_set_bool(&target, "AXValue", !before)
            {
                return Err(uncertain());
            }
            if !poll(|| macos::ax_bool_value(&target) == Some(!before)) {
                return Err(uncertain());
            }
            "Control toggled."
        }
        Op::Select => {
            if macos::ax_bool_attr(&target, "AXSelected") == Some(true) {
                "Item selected."
            } else {
                if !macos::ax_settable_bool(&target, "AXSelected") {
                    return Err(unsupported());
                }
                check()?;
                if !macos::ax_set_bool(&target, "AXSelected", true)
                    && !macos::ax_action(&target, "AXPress")
                {
                    return Err(uncertain());
                }
                if !poll(|| macos::ax_bool_attr(&target, "AXSelected") == Some(true)) {
                    return Err(uncertain());
                }
                "Item selected."
            }
        }
        Op::SetValue => {
            let role = macos::ax_role(&target).unwrap_or_default();
            if !macos::editable_role(&role) {
                return Err(unsupported());
            }
            if secure(&target, &role) {
                return Err(protected());
            }
            if !macos::ax_settable_string(&target, "AXValue") {
                return Err(Error::new("The field is read-only"));
            }
            if macos::ax_value_string(&target).as_deref() != Some(req.value.as_str()) {
                check()?;
                if !macos::ax_set_string(&target, "AXValue", &req.value) {
                    return Err(uncertain());
                }
            }
            if !poll(|| macos::ax_value_string(&target).as_deref() == Some(req.value.as_str())) {
                return Err(uncertain());
            }
            "Field value verified."
        }
        Op::Invoke => {
            let role = macos::ax_role(&target).unwrap_or_default();
            check_invocation(&req.selector)?;
            if !matches!(role.as_str(), "AXButton" | "AXMenuItem") {
                return Err(Error::new(
                    "Only buttons and menu items can be invoked without opening a link or activating another window",
                ));
            }
            check()?;
            if !macos::ax_action(&target, "AXPress") {
                return Err(uncertain());
            }
            "Control invocation confirmed."
        }
    };
    if foreground_pid() != foreground {
        return Err(uncertain());
    }
    Ok(
        json!({"pid":req.pid,"window_id":window.info.id,"requested":1,"completed":1,"summary":summary})
            .to_string(),
    )
}

fn label_of(element: &Ax) -> Option<String> {
    if let Some(title) = macos::ax_title(element) {
        if !title.trim().is_empty() && title.len() <= 160 {
            return Some(title);
        }
    }
    if let Some(identifier) = macos::ax_identifier_string(element) {
        if identifier.len() <= 160 {
            return Some(identifier);
        }
    }
    None
}

fn role_of(element: &Ax) -> String {
    macos::ax_role_description(element)
        .or_else(|| macos::ax_role(element).map(|role| role.trim_start_matches("AX").to_owned()))
        .unwrap_or_default()
}

fn walk(root: &Ax, mut visit: impl FnMut(&Ax) -> bool) {
    let mut stack = vec![(root.clone(), 0usize)];
    let mut visited = 0usize;
    while let Some((element, depth)) = stack.pop() {
        if visited >= 600 {
            break;
        }
        visited += 1;
        if !visit(&element) {
            continue;
        }
        if depth >= 10 {
            continue;
        }
        let children = macos::ax_children(&element);
        for child in children.into_iter().rev() {
            stack.push((child, depth + 1));
        }
    }
}

fn inspect(window: &Window, req: &Request) -> Result<String> {
    let mut controls = Vec::new();
    let mut scanned = 0usize;
    walk(&window.root, |element| {
        scanned += 1;
        let role = macos::ax_role(element).unwrap_or_default();
        if role == "AXWindow" || role == "AXApplication" {
            return true;
        }
        if secure(element, &role) {
            return true;
        }
        let Some(label) = label_of(element) else {
            return true;
        };
        if !req.selector.is_empty() && !label.eq_ignore_ascii_case(&req.selector) {
            return true;
        }
        let role_label = role_of(element);
        if role_label.len() > 80 {
            return true;
        }
        controls.push(json!({
            "label": label,
            "role": role_label,
            "enabled": macos::ax_enabled(element).unwrap_or(false),
            "keys": "",
        }));
        controls.len() < 64
    });
    window.validate()?;
    if controls.is_empty() {
        return Err(unavailable());
    }
    let truncated = scanned >= 600 || controls.len() >= 64;
    let summary = format!("Found {} named controls.", controls.len());
    Ok(json!({
        "pid": window.pid,
        "window_id": window.info.id,
        "requested": 1,
        "completed": 1,
        "summary": summary,
        "controls": controls,
        "truncated": truncated,
    })
    .to_string())
}

fn find(root: &Ax, req: &Request) -> Result<Ax> {
    let mut found: Vec<Ax> = Vec::new();
    walk(root, |element| {
        if found.len() > 1 {
            return false;
        }
        let role = macos::ax_role(element).unwrap_or_default();
        if role == "AXWindow" || role == "AXApplication" {
            return true;
        }
        if secure(element, &role) {
            return true;
        }
        let matching =
            label_of(element).is_some_and(|label| label.eq_ignore_ascii_case(&req.selector));
        if matching {
            found.push(element.clone());
            return false;
        }
        true
    });
    match found.len() {
        0 if req.op == Op::Invoke => Err(unavailable()),
        0 => Err(unsupported()),
        1 => Ok(found.pop().unwrap()),
        _ => Err(Error::new(
            "Multiple controls match this label. Choose a unique control",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paste_the_app_read_succeeds_even_if_the_editor_rewrote_it() {
        assert!(paste_result(Err(uncertain()), Some(true)).is_ok());
        assert!(paste_result(Ok(()), Some(false)).is_ok());
        for read in [Some(false), None] {
            assert!(paste_result(Err(Error::new(clipboard::UNREAD)), read).is_err());
        }
    }

    #[test]
    fn only_confirmed_non_editors_can_release_speech_as_a_command() {
        assert!(editor_role("AXTextArea", None, false).unwrap());
        assert!(editor_role("AXGroup", None, true).unwrap());
        assert!(!editor_role("AXButton", None, false).unwrap());
        assert!(!editor_role("AXCheckBox", Some(false), false).unwrap());
        assert!(editor_role("AXButton", Some(true), false).is_err());
        for role in ["AXSecureTextField", "AXGroup", "AXWindow", "AXCustomEditor"] {
            assert!(editor_role(role, None, false).is_err());
        }
    }

    #[test]
    fn ax_utf16_ranges_map_to_utf8_selections() {
        // "𐐀" is two UTF-16 units; replacing the middle selection must keep
        // both the surrogate pair and following text intact.
        let snap = snapshot_from_ax("a𐐀b".into(), 1, 2).unwrap();
        let edit = snap.replace("X").unwrap();
        assert_eq!(edit.value, "aXb");
        assert_eq!(edit.selection, 2..2);
        assert!(snapshot_from_ax("a𐐀b".into(), 2, 1).is_err());
        assert!(snapshot_from_ax("abc".into(), 2, 2).is_err());
        assert!(snapshot_from_ax("abc".into(), usize::MAX, 2).is_err());
    }

    #[test]
    fn only_plain_command_v_can_dispatch_a_paste() {
        assert!(paste_shortcut("V", Some(0)));
        assert!(paste_shortcut("v", Some(0)));
        for modifiers in [None, Some(1), Some(2), Some(3), Some(4), Some(8)] {
            assert!(!paste_shortcut("v", modifiers));
        }
        assert!(!paste_shortcut("x", Some(0)));
    }

    #[test]
    fn browser_paste_is_one_command_v_without_talk_modifiers() {
        use core_graphics::event::EventField;
        let [press, down, up, release] = browser_paste_events().unwrap();
        assert!(matches!(press.get_type(), CGEventType::FlagsChanged));
        assert!(matches!(down.get_type(), CGEventType::KeyDown));
        assert!(matches!(up.get_type(), CGEventType::KeyUp));
        assert!(matches!(release.get_type(), CGEventType::FlagsChanged));
        for event in [&press, &down, &up] {
            assert_eq!(event.get_flags(), CGEventFlags::CGEventFlagCommand);
        }
        assert!(release.get_flags().is_empty());
        for (event, key) in [(press, 55), (down, 9), (up, 9), (release, 55)] {
            assert_eq!(
                event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE),
                key
            );
        }
    }

    #[test]
    fn browser_separator_requires_one_complete_paste_at_the_end() {
        let empty = snapshot_from_ax(String::new(), 0, 0).unwrap();
        let expected = empty.replace("Dictation test").unwrap();
        let paste = |after| expected_caret(Method::BrowserPaste, &expected, 14, after);
        assert_eq!(paste("Dictation test"), Some(14));
        assert_eq!(paste("Dictation test "), Some(15));
        assert_eq!(paste("Dictation test\u{a0}"), Some(15));
        assert_eq!(
            expected_caret(Method::Value, &expected, 14, "Dictation test "),
            None
        );
        for after in [
            "",
            " ",
            "Dictation ",
            "Dictation test  ",
            "Dictation test\n",
            "Dictation testDictation test ",
            " Dictation test ",
        ] {
            assert_eq!(paste(after), None);
        }
        let browser = Method::BrowserPaste;
        let middle = snapshot_from_ax("a𐐀b".into(), 1, 2)
            .unwrap()
            .replace("X")
            .unwrap();
        assert_eq!(expected_caret(browser, &middle, 2, "aXb "), None);
        let spaced = empty.replace("X ").unwrap();
        assert_eq!(expected_caret(browser, &spaced, 2, "X  "), None);
        assert_eq!(expected_caret(browser, &spaced, 2, "X\u{a0}"), Some(2));
        let unicode = empty.replace("𐐀").unwrap();
        assert_eq!(expected_caret(browser, &unicode, 2, "𐐀 "), Some(3));
    }

    #[test]
    fn opaque_caret_requires_one_exact_insertion_with_unchanged_surroundings() {
        for (before, after, text) in [
            ("", "words", "words"),
            ("𐐀b", "𐐀abcab", "abca"),
            ("aaa", "aaaa", "a"),
            ("a𐐀", "a𐐀a𐐀", "a𐐀"),
        ] {
            assert!(verifies_opaque(before, None, after, text));
        }
        for after in ["ab", "aXXb", "aX", "aXc", "Xba"] {
            assert!(!verifies_opaque("ab", Some(""), after, "X"));
        }
    }

    #[test]
    fn opaque_selection_must_be_unique_and_replaced_in_place() {
        assert!(verifies_opaque("a𐐀b", Some("𐐀"), "aXb", "X"));
        assert!(!verifies_opaque("abc", Some("b"), "abX", "X"));
        assert!(!verifies_opaque("abc", Some("b"), "abc", "b"));
        assert!(unique_selection("aaa", "aa").is_err());
        assert!(unique_selection("abc", "missing").is_err());
    }
}
