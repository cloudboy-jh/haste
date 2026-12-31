use super::super::pointing::Target;
use super::{apartment, edit::Edit, owner, stale, window_id, Automation, Element, Window};
use crate::context::{process_name_for_pid, Surface};
use crate::platform::workspace::{interactive, Physical};
use crate::storage::Settings;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetShellWindow, GetWindowRect, IsIconic, WindowFromPhysicalPoint,
    GA_ROOT,
};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowDisplayAffinity;

pub(in crate::platform::native) fn resolve(
    point: (i32, i32),
    settings: &Settings,
) -> Option<Target> {
    let _physical = Physical::enter()?;
    if !interactive() {
        return None;
    }
    let pos = POINT {
        x: point.0,
        y: point.1,
    };
    let hit = unsafe { WindowFromPhysicalPoint(pos) };
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    let (pid, thread) = owner(hit);
    let window = Window::open(pid, window_id(root), settings).ok()?;
    let mut class = [0; 256];
    let n = unsafe { GetClassNameW(root, &mut class) } as usize;
    if n == 0
        || unsafe { GetShellWindow() } == root
        || shell(&String::from_utf16(&class[..n]).ok()?)
    {
        return None;
    }
    let image = process_name_for_pid(pid)?;
    let app = crate::safety::executable(&image);
    if app.eq_ignore_ascii_case("haste") || app.eq_ignore_ascii_case("haste-ui") {
        return None;
    }
    if let Some(edit) = Edit::from_handle(hit) {
        edit.check_password().ok()?;
    }
    let current = || {
        window.validate().ok()?;
        if unsafe { WindowFromPhysicalPoint(pos) } != hit
            || owner(hit) != (pid, thread)
            || !window.contains(hit)
            || unsafe { IsIconic(root) }.as_bool()
        {
            return None;
        }
        // Non-layered windows need not expose a display affinity.
        let mut affinity = 0;
        if unsafe { GetWindowDisplayAffinity(root.0, &mut affinity) } != 0 && affinity != 0 {
            return None;
        }
        let mut cloaked = 0u32;
        if unsafe {
            DwmGetWindowAttribute(
                root.0,
                DWMWA_CLOAKED as u32,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            )
        } < 0
            || cloaked != 0
        {
            return None;
        }
        let mut rect = RECT::default();
        unsafe { GetWindowRect(root, &mut rect) }.ok()?;
        Some(rect)
    };
    let frame = current()?;
    let (bounds, role) = apartment(|uia| unsafe {
        let element = uia.ElementFromPoint(pos).map_err(|_| stale())?;
        let description = describe(uia, window, &element, point, frame).ok_or_else(stale)?;
        // Virtual children can change under a stationary point without changing HWND.
        let latest = uia.ElementFromPoint(pos).map_err(|_| stale())?;
        if !uia
            .CompareElements(&element, &latest)
            .map_err(|_| stale())?
            .as_bool()
        {
            return Err(stale());
        }
        Ok(description)
    })
    .ok()?;
    if current()? != frame || !interactive() {
        return None;
    }
    Some(Target {
        point,
        bounds,
        app: app.chars().take(32).collect(),
        role: role.into(),
    })
}

fn shell(class: &str) -> bool {
    Surface::from_class(class).is_some()
        || matches!(
            class,
            "TrayNotifyWnd" | "NotifyIconOverflowWindow" | "TopLevelWindowForOverflowXamlIsland"
        )
}

pub(super) fn describe(
    uia: &Automation,
    window: Window,
    element: &Element,
    point: (i32, i32),
    frame: RECT,
) -> Option<([i32; 4], &'static str)> {
    window.bound(uia, element).ok()?;
    unsafe {
        if element.CurrentIsOffscreen().ok()?.as_bool() {
            return None;
        }
        let bounds = clipped(point, element.CurrentBoundingRectangle().ok()?, frame)?;
        Some((bounds, role(element.CurrentControlType().ok()?)))
    }
}

fn clipped((x, y): (i32, i32), rect: RECT, frame: RECT) -> Option<[i32; 4]> {
    let left = rect.left.max(frame.left);
    let top = rect.top.max(frame.top);
    let right = rect.right.min(frame.right);
    let bottom = rect.bottom.min(frame.bottom);
    (left <= x && x < right && top <= y && y < bottom).then_some([left, top, right, bottom])
}

// Use only standard IDs: even a provider's localized role can contain arbitrary text.
#[allow(non_upper_case_globals)]
fn role(kind: UIA_CONTROLTYPE_ID) -> &'static str {
    match kind {
        UIA_ButtonControlTypeId | UIA_SplitButtonControlTypeId => "button",
        UIA_CheckBoxControlTypeId => "checkbox",
        UIA_RadioButtonControlTypeId => "radio button",
        UIA_ComboBoxControlTypeId => "combo box",
        UIA_EditControlTypeId => "text field",
        UIA_DocumentControlTypeId => "document",
        UIA_HyperlinkControlTypeId => "link",
        UIA_ImageControlTypeId => "image",
        UIA_ListControlTypeId => "list",
        UIA_ListItemControlTypeId => "list item",
        UIA_MenuItemControlTypeId => "menu item",
        UIA_TabItemControlTypeId => "tab",
        UIA_TextControlTypeId => "text",
        UIA_TreeItemControlTypeId => "tree item",
        UIA_SliderControlTypeId => "slider",
        UIA_WindowControlTypeId => "window",
        UIA_PaneControlTypeId => "pane",
        _ => "control",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipping_keeps_negative_coordinates_and_rejects_stale_hits() {
        let frame = RECT {
            left: -900,
            top: -80,
            right: -100,
            bottom: 400,
        };
        let rect = RECT {
            left: -920,
            top: -10,
            right: -500,
            bottom: 420,
        };
        assert_eq!(
            clipped((-900, -10), rect, frame),
            Some([-900, -10, -500, 400])
        );
        for point in [(-901, 0), (-500, 0), (-700, 400), (-700, -11)] {
            assert_eq!(clipped(point, rect, frame), None);
        }
    }

    #[test]
    fn explorer_windows_are_not_the_desktop_or_tray() {
        for class in [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "NotifyIconOverflowWindow",
            "TopLevelWindowForOverflowXamlIsland",
        ] {
            assert!(shell(class));
        }
        assert!(!shell("CabinetWClass"));
    }
}
