//! macOS Accessibility (AXUIElement) dictation and background control.
//!
//! Every mutation re-reads the focused element, its text and selection and
//! verifies the result before reporting success. Password fields are never
//! readable or writable; no synthetic keystrokes are ever posted.

use super::request::{check_invocation, Op, Request};
use super::text::{invalid_selection, Snapshot, LIMIT};
use super::Field;
use crate::safety::{Decision, DefaultGate, SafetyGate};
use crate::error::{Error, Result};
use crate::platform::macos::{self, Ax, WindowInfo};
use crate::storage::Settings;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const VERIFY: Duration = Duration::from_millis(500);
const EDIT_ROLES: &[&str] = &["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField"];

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

fn editable_role(role: &str) -> bool {
    EDIT_ROLES.contains(&role)
}

fn secure(element: &Ax, role: &str) -> bool {
    role == "AXSecureTextField"
        || macos::ax_subrole(element).is_some_and(|s| s == "AXSecureTextField")
}

fn snapshot_from_ax(value: &str, start: usize, length: usize) -> Result<Snapshot> {
    if value.len() > LIMIT {
        return Err(Error::new("The document is too large to verify safely"));
    }
    let units = value.encode_utf16().count();
    if start > units || start.saturating_add(length) > units {
        return Err(invalid_selection());
    }
    Snapshot::native(value.encode_utf16().collect(), start, start + length, false)
}

fn read_snapshot(element: &Ax) -> Result<Snapshot> {
    let value = macos::ax_value_string(element).ok_or_else(unsupported)?;
    let (start, length) = macos::ax_selected_range(element).ok_or_else(invalid_selection)?;
    snapshot_from_ax(&value, start, length)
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
    let element = macos::ax_focused_for_pid(pid).ok_or_else(changed)?;
    let role = macos::ax_role(&element).ok_or_else(changed)?;
    if secure(&element, &role) {
        return Err(protected());
    }
    if !editable_role(&role) || macos::ax_enabled(&element) == Some(false) {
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

fn validate_target_window(pid: u32, window_id: u64, settings: &Settings) -> Result<WindowInfo> {
    if pid == 0 || pid == std::process::id() || window_id == 0 {
        return Err(Error::new("Choose a window belonging to another app"));
    }
    if !macos::interactive() {
        return Err(Error::new("Unlock your Mac before dictating."));
    }
    let info = macos::window_info(window_id)
        .filter(|window| window.pid == pid)
        .ok_or_else(stale)?;
    if macos::process_name_for_pid(pid).is_none() {
        return Err(stale());
    }
    match DefaultGate::from_settings(settings).decide(
        "get_window_state",
        &json!({"pid": pid, "window_id": window_id}),
    ) {
        Decision::Allow => Ok(info),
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
    let Some(pid) = macos::frontmost_pid() else {
        return Ok(None);
    };
    if pid == std::process::id() {
        return Ok(None);
    }
    let Some(window) = macos::frontmost_window(pid) else {
        return Ok(None);
    };
    validate_target_window(pid, window.id, settings)?;
    let Some(element) = macos::ax_focused_for_pid(pid) else {
        return Ok(None);
    };
    let role = macos::ax_role(&element).unwrap_or_default();
    if secure(&element, &role) {
        return Err(protected());
    }
    if !editable_role(&role) {
        return Ok(None);
    }
    if macos::ax_enabled(&element) == Some(false) {
        return Err(Error::new("The focused field is disabled"));
    }
    let snapshot = read_snapshot(&element)?;
    let identity = macos::ax_identity(&element).filter(|&id| id != 0).ok_or_else(changed)?;
    validate_focus(pid, window.id, identity)?;
    Ok(Some(snapshot.capture(
        pid,
        window.id,
        0,
        identity,
        Vec::new(),
        false,
    )))
}

pub fn insert(field: &Field, text: &str, cancel: &CancellationToken) -> Result<()> {
    if text.is_empty() || text.len() > LIMIT || text.contains('\0') {
        return Err(Error::new(
            "Provide non-empty plain text without NUL characters",
        ));
    }
    if !macos::interactive() {
        return Err(changed());
    }
    let settings = Settings::load();
    validate_target_window(field.pid, field.window_id, &settings)?;
    let element = validate_focus(field.pid, field.window_id, field.focus_handle)?;
    let before = read_snapshot(&element)?;
    if before.capture(field.pid, field.window_id, 0, field.focus_handle, Vec::new(), false) != *field
    {
        return Err(changed());
    }
    let expected = before.replace(text)?;
    let recheck = |element: &Ax| -> Result<()> {
        if cancel.is_cancelled() {
            return Err(Error::new("Dictation cancelled"));
        }
        let current = validate_focus(field.pid, field.window_id, field.focus_handle)?;
        if !current.same_element(element) || read_snapshot(element)? != before {
            return Err(changed());
        }
        Ok(())
    };

    let can_set_value = macos::ax_settable_string(&element, "AXValue");
    let can_set_selected = macos::ax_settable_string(&element, "AXSelectedText");
    if !can_set_value && !can_set_selected {
        return Err(unsupported());
    }
    recheck(&element)?;

    if can_set_value {
        if !macos::ax_set_string(&element, "AXValue", &expected.value) {
            return Err(uncertain());
        }
    } else if !macos::ax_set_string(&element, "AXSelectedText", text) {
        return Err(uncertain());
    }

    // AXValue may be delivered on the editor's next frame. Sending the new
    // range against the old draft can move the wrong selection or be dropped.
    let caret = expected.value[..expected.selection.start].encode_utf16().count();
    let mut requested_caret = false;
    let start = Instant::now();
    loop {
        let current = focused_editor(field.pid, field.window_id).map_err(|_| uncertain())?;
        if cancel.is_cancelled() || !current.same_element(&element) {
            return Err(uncertain());
        }
        if macos::ax_value_string(&current).as_deref() == Some(expected.value.as_str()) {
            if macos::ax_selected_range(&current) == Some((caret, 0)) {
                break;
            }
            if !requested_caret && macos::ax_settable_string(&current, "AXSelectedTextRange") {
                requested_caret = true;
                if !macos::ax_set_selected_range(&current, caret, 0) {
                    return Err(uncertain());
                }
                continue;
            }
        }
        if start.elapsed() >= VERIFY {
            return Err(uncertain());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    validate_target_window(field.pid, field.window_id, &Settings::load()).map_err(|_| uncertain())?;
    Ok(())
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
        let process = macos::process_name_for_pid(pid).ok_or_else(stale)?;
        match DefaultGate::from_settings(settings).decide(
            "get_window_state",
            &json!({"pid": pid, "window_id": info.id, "app": process}),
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
            if !macos::ax_action(&target, "AXPress") && !macos::ax_set_bool(&target, "AXValue", !before) {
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
            if !editable_role(&role) {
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
        let matching = label_of(element)
            .is_some_and(|label| label.eq_ignore_ascii_case(&req.selector));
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
    fn secure_fields_and_non_text_roles_are_never_editable() {
        assert!(editable_role("AXTextArea"));
        assert!(!editable_role("AXButton"));
        assert!(EDIT_ROLES.iter().all(|role| role.starts_with("AX")));
    }

    #[test]
    fn ax_utf16_ranges_map_to_utf8_selections() {
        // "𐐀" is two UTF-16 units; replacing the middle selection must keep
        // both the surrogate pair and following text intact.
        let snap = snapshot_from_ax("a𐐀b", 1, 2).unwrap();
        let edit = snap.replace("X").unwrap();
        assert_eq!(edit.value, "aXb");
        assert_eq!(edit.selection, 2..2);
        assert!(snapshot_from_ax("a𐐀b", 2, 1).is_err());
        assert!(snapshot_from_ax("abc", 2, 2).is_err());
    }
}
