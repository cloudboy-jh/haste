//! macOS platform helpers shared by context capture, dictation, hotkeys,
//! window placement, launch discovery, and the native tab bridge.
//!
//! Coordinates: CoreGraphics returns top-left global points. Rune and the
//! workspace use top-left physical pixels per display, so conversions multiply
//! the origin by the display backing scale.

use core_foundation::array::CFArray;
use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::string::CFString;
use core_foundation_sys::array::CFArrayRef;
use core_foundation_sys::base::{CFGetTypeID, CFRange, CFRelease, CFTypeRef};
use core_foundation_sys::dictionary::CFDictionaryRef;
use core_foundation_sys::number::{CFBooleanGetTypeID, CFBooleanGetValue, CFBooleanRef};
use core_foundation_sys::number::{CFNumberGetTypeID, CFNumberGetValue, CFNumberRef};
use core_foundation_sys::string::{CFStringGetCString, CFStringGetTypeID, CFStringRef};
use core_graphics::display::CGDisplay;
use core_graphics::window as cg_window;
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send, Encode, Encoding};
use sha2::{Digest, Sha256};
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::ptr::null;

const UTF8: u32 = 0x0800_0100;
const NULL_WINDOW: u32 = 0;
const ON_SCREEN_ONLY: u32 = 1 << 0;
const EXCLUDE_DESKTOP: u32 = 1 << 4;

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementCreateApplication(pid: libc::pid_t) -> CFTypeRef;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementSetMessagingTimeout(element: CFTypeRef, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: CFTypeRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementCopyParameterizedAttributeValue(
        element: CFTypeRef,
        attribute: CFStringRef,
        parameter: CFTypeRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXValueGetTypeID() -> usize;
    fn AXUIElementSetAttributeValue(
        element: CFTypeRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> i32;
    fn AXUIElementIsAttributeSettable(
        element: CFTypeRef,
        attribute: CFStringRef,
        settable: *mut bool,
    ) -> i32;
    fn AXUIElementPerformAction(element: CFTypeRef, action: CFStringRef) -> i32;
    fn AXUIElementGetPid(element: CFTypeRef, pid: *mut libc::pid_t) -> i32;
    fn AXValueCreate(kind: u32, value: *const std::ffi::c_void) -> CFTypeRef;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut std::ffi::c_void) -> bool;
    fn AXIsProcessTrusted() -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFArrayGetCount(array: CFArrayRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: isize) -> CFTypeRef;
    fn CFDictionaryGetValueIfPresent(
        dict: CFDictionaryRef,
        key: *const std::ffi::c_void,
        value: *mut *const std::ffi::c_void,
    ) -> u8;
    fn CFAttributedStringGetTypeID() -> usize;
    fn CFAttributedStringGetString(value: CFTypeRef) -> CFStringRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(display: u32) -> CGRect;
    fn CGDisplayIsMain(display: u32) -> u32;
    fn CGEventCreate(source: *const std::ffi::c_void) -> CFTypeRef;
    fn CGEventGetLocation(event: CFTypeRef) -> CGPoint;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGPreflightPostEventAccess() -> bool;
    fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
}

#[link(name = "System")]
extern "C" {
    fn proc_pidpath(pid: libc::c_int, buffer: *mut libc::c_char, size: u32) -> libc::c_int;
    fn proc_listallpids(buffer: *mut libc::c_int, buffersize: libc::c_int) -> libc::c_int;
    fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

// NSScreen returns NSRect, an alias for CGRect on 64-bit macOS. objc2 uses
// the encoding to select the correct message-return ABI on Intel and ARM.
unsafe impl Encode for CGRect {
    const ENCODING: Encoding = Encoding::Struct(
        "CGRect",
        &[
            Encoding::Struct("CGPoint", &[Encoding::Double, Encoding::Double]),
            Encoding::Struct("CGSize", &[Encoding::Double, Encoding::Double]),
        ],
    );
}

const AX_CG_POINT: u32 = 1;
const AX_CG_SIZE: u32 = 2;
const AX_CF_RANGE: u32 = 4;

#[derive(Clone, Debug)]
pub(crate) struct WindowInfo {
    pub pid: u32,
    pub id: u64,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl WindowInfo {
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.width * 0.5, self.y + self.height * 0.5)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Screen {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    pub primary: bool,
}

impl Screen {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }
}

fn cf_string(value: &str) -> CFString {
    CFString::new(value)
}

fn cf_string_to_rust(value: CFStringRef) -> Option<String> {
    if value.is_null()
        || unsafe { CFGetTypeID(value as CFTypeRef) } != unsafe { CFStringGetTypeID() }
    {
        return None;
    }
    // CFStringGetCString writes UTF-8 into a bounded buffer. The maximum size
    // for the string's length is an upper bound; convert with CStr afterward.
    let max = unsafe {
        core_foundation_sys::string::CFStringGetMaximumSizeForEncoding(
            core_foundation_sys::string::CFStringGetLength(value),
            UTF8,
        )
    } + 1;
    if max <= 0 || max > 8 * 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; max as usize];
    let ok = unsafe { CFStringGetCString(value, buf.as_mut_ptr().cast(), max, UTF8) };
    if ok == 0 {
        return None;
    }
    Some(
        unsafe { CStr::from_ptr(buf.as_ptr().cast()) }
            .to_string_lossy()
            .into_owned(),
    )
}

fn dict_get(dict: CFDictionaryRef, key: &str) -> Option<CFTypeRef> {
    if dict.is_null() {
        return None;
    }
    let key = cf_string(key);
    let mut value: *const std::ffi::c_void = null();
    let found = unsafe {
        CFDictionaryGetValueIfPresent(dict, key.as_concrete_TypeRef().cast(), &mut value)
    };
    (found != 0 && !value.is_null()).then_some(value)
}

fn dict_string(dict: CFDictionaryRef, key: &str) -> Option<String> {
    let value = dict_get(dict, key)?;
    cf_string_to_rust(value as CFStringRef)
}

fn dict_i64(dict: CFDictionaryRef, key: &str) -> Option<i64> {
    let value = dict_get(dict, key)?;
    if unsafe { CFGetTypeID(value) } != unsafe { CFNumberGetTypeID() } {
        return None;
    }
    let mut out = 0i64;
    let ok = unsafe { CFNumberGetValue(value as CFNumberRef, 4, (&mut out as *mut i64).cast()) };
    ok.then_some(out)
}

fn dict_bool(dict: CFDictionaryRef, key: &str) -> Option<bool> {
    let value = dict_get(dict, key)?;
    if unsafe { CFGetTypeID(value) } != unsafe { CFBooleanGetTypeID() } {
        return None;
    }
    Some(unsafe { CFBooleanGetValue(value as CFBooleanRef) })
}

/// Read only the built-in battery, not a UPS or connected accessory.
pub(crate) fn battery() -> Option<u8> {
    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
        fn IOPSCopyPowerSourcesList(info: CFTypeRef) -> CFArrayRef;
        fn IOPSGetPowerSourceDescription(info: CFTypeRef, source: CFTypeRef) -> CFDictionaryRef;
    }

    // SAFETY: Cf owns each non-null Copy result. Keep both alive while borrowing
    // entries and their descriptions, and only index inside the returned list.
    unsafe {
        let info = IOPSCopyPowerSourcesInfo();
        if info.is_null() {
            return None;
        }
        let info = Cf(info);
        let list = IOPSCopyPowerSourcesList(info.0);
        if list.is_null() {
            return None;
        }
        let _owner = Cf(list.cast());
        for index in 0..CFArrayGetCount(list) {
            let source = CFArrayGetValueAtIndex(list, index);
            let desc = IOPSGetPowerSourceDescription(info.0, source);
            if dict_string(desc, "Type").as_deref() != Some("InternalBattery") {
                continue;
            }
            let current = dict_i64(desc, "Current Capacity")?;
            let max = dict_i64(desc, "Max Capacity")?;
            if max > 0 && (0..=max).contains(&current) {
                return Some(((current * 100 + max / 2) / max) as u8);
            }
        }
    }
    None
}

fn dict_double(dict: CFDictionaryRef, key: &str) -> Option<f64> {
    let value = dict_get(dict, key)?;
    if unsafe { CFGetTypeID(value) } != unsafe { CFNumberGetTypeID() } {
        return None;
    }
    let mut out = 0f64;
    let ok = unsafe { CFNumberGetValue(value as CFNumberRef, 13, (&mut out as *mut f64).cast()) };
    ok.then_some(out)
}

fn window_bounds(dict: CFDictionaryRef) -> Option<(f64, f64, f64, f64)> {
    let bounds = dict_get(dict, "kCGWindowBounds")? as CFDictionaryRef;
    Some((
        dict_double(bounds, "X")?,
        dict_double(bounds, "Y")?,
        dict_double(bounds, "Width")?,
        dict_double(bounds, "Height")?,
    ))
}

fn window_from_dict(dict: CFDictionaryRef, read_title: bool) -> Option<WindowInfo> {
    let layer = dict_i64(dict, "kCGWindowLayer")?;
    if layer != 0 {
        return None;
    }
    let pid = dict_i64(dict, "kCGWindowOwnerPID")?;
    let id = dict_i64(dict, "kCGWindowNumber")?;
    if pid <= 0 || id <= 0 {
        return None;
    }
    let (x, y, width, height) = window_bounds(dict)?;
    if width < 1.0 || height < 1.0 {
        return None;
    }
    Some(WindowInfo {
        pid: pid as u32,
        id: id as u64,
        title: if read_title {
            dict_string(dict, "kCGWindowName").unwrap_or_default()
        } else {
            String::new()
        },
        x,
        y,
        width,
        height,
    })
}

/// Geometry only: inventory and press capture precede app exclusion checks.
pub(crate) fn windows() -> Vec<WindowInfo> {
    collect_windows(ON_SCREEN_ONLY, |dict| window_from_dict(dict, false))
}

// Only a direct command bound to this PID can ask for offscreen windows.
// Offscreen also includes other Spaces; the caller must confirm AXMinimized.
pub(crate) fn app_windows(pid: u32) -> Vec<(WindowInfo, bool)> {
    let on_screen = std::cell::OnceCell::new();
    collect_windows(0, |dict| {
        if dict_i64(dict, "kCGWindowOwnerPID") != Some(i64::from(pid)) {
            return None;
        }
        let window = window_from_dict(dict, false)?;
        // kCGWindowIsOnscreen is optional. Missing is not proof of minimization.
        let visible = dict_bool(dict, "kCGWindowIsOnscreen").unwrap_or_else(|| {
            on_screen
                .get_or_init(|| {
                    cg_window::create_window_list(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, NULL_WINDOW)
                })
                .as_ref()
                .is_some_and(|ids| ids.iter().any(|id| u64::from(*id) == window.id))
        });
        Some((window, visible))
    })
}

fn collect_windows<T>(options: u32, read: impl Fn(CFDictionaryRef) -> Option<T>) -> Vec<T> {
    let Some(list) = cg_window::copy_window_info(options | EXCLUDE_DESKTOP, NULL_WINDOW) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|value| read((*value).cast()))
        .collect()
}

pub(crate) fn window_info(id: u64) -> Option<WindowInfo> {
    lookup_window(id, None)
}

pub(crate) fn owned_window(pid: u32, id: u64) -> Option<WindowInfo> {
    lookup_window(id, Some(pid))
}

// IncludingWindow modifies an above/below query, not a lookup by ID. Ask
// WindowServer for this exact number, including a potentially minimized window.
fn lookup_window(id: u64, owner: Option<u32>) -> Option<WindowInfo> {
    let number = u32::try_from(id).ok()?;
    // Quartz stores CGWindowIDs directly in pointer-sized slots, not CFNumbers.
    let ids = CFArray::from_copyable(&[number as usize]);
    let list =
        unsafe { cg_window::CGWindowListCreateDescriptionFromArray(ids.as_concrete_TypeRef()) };
    if list.is_null() {
        return None;
    }
    // SAFETY: the Create result is an owned array of window dictionaries.
    let list = unsafe { CFArray::wrap_under_create_rule(list) };
    find_window(&list, owner, Some(id), true)
}

/// Membership in the on-screen list proves visibility independently of z-order.
/// Never substitute the current front window for an absent captured number.
pub(crate) fn visible_window(pid: u32, id: u64, read_title: bool) -> Option<WindowInfo> {
    let list = cg_window::copy_window_info(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, NULL_WINDOW)?;
    find_window(&list, Some(pid), Some(id), read_title)
}

pub(crate) fn frontmost_window(pid: u32) -> Option<WindowInfo> {
    let list = cg_window::copy_window_info(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, NULL_WINDOW)?;
    find_window(&list, Some(pid), None, false)
}

fn find_window(
    list: &CFArray,
    owner: Option<u32>,
    id: Option<u64>,
    read_title: bool,
) -> Option<WindowInfo> {
    let id = id.map(i64::try_from).transpose().ok()?;
    list.iter().find_map(|value| {
        let dict = (*value).cast();
        if owner.is_some_and(|pid| dict_i64(dict, "kCGWindowOwnerPID") != Some(i64::from(pid)))
            || id.is_some_and(|id| dict_i64(dict, "kCGWindowNumber") != Some(id))
        {
            return None;
        }
        window_from_dict(dict, read_title)
    })
}

pub(crate) fn screens() -> Vec<Screen> {
    let mut ids = [0u32; 16];
    let mut count = 0u32;
    let status = unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) };
    if status != 0 {
        return Vec::new();
    }
    ids.iter()
        .take(count as usize)
        .filter_map(|&id| {
            let bounds = unsafe { CGDisplayBounds(id) };
            if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
                return None;
            }
            // CGDisplayPixelsWide reports points on Retina. Rune hit testing
            // needs backing pixels; compare both widths from the same mode.
            let scale = CGDisplay::new(id)
                .display_mode()
                .map(|mode| mode.pixel_width() as f64 / mode.width() as f64)
                .filter(|scale| scale.is_finite() && *scale > 0.0)
                .unwrap_or(1.0);
            Some(Screen {
                id,
                x: bounds.origin.x,
                y: bounds.origin.y,
                width: bounds.size.width,
                height: bounds.size.height,
                scale,
                primary: unsafe { CGDisplayIsMain(id) } != 0,
            })
        })
        .collect()
}

/// AppKit excludes the Dock and menu bar. Convert from its bottom-left
/// coordinates relative to this screen, not the main or focused screen.
fn visible_bounds(screen: &Screen, frame: CGRect, visible: CGRect) -> CGRect {
    CGRect {
        origin: CGPoint {
            x: screen.x + visible.origin.x - frame.origin.x,
            y: screen.y + frame.origin.y + frame.size.height
                - visible.origin.y
                - visible.size.height,
        },
        size: visible.size,
    }
}

fn with_screen<T>(screen: &Screen, read: impl FnOnce(*mut AnyObject) -> Option<T>) -> Option<T> {
    autoreleasepool(|_| unsafe {
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        let count: usize = msg_send![screens, count];
        for index in 0..count {
            let candidate: *mut AnyObject = msg_send![screens, objectAtIndex: index];
            let description: *mut AnyObject = msg_send![candidate, deviceDescription];
            if dict_i64(description.cast(), "NSScreenNumber") != Some(i64::from(screen.id)) {
                continue;
            }
            return read(candidate);
        }
        None
    })
}

pub(crate) fn work_area(screen: &Screen) -> Option<CGRect> {
    with_screen(screen, |candidate| unsafe {
        let frame: CGRect = msg_send![candidate, frame];
        let visible: CGRect = msg_send![candidate, visibleFrame];
        Some(visible_bounds(screen, frame, visible))
    })
}

pub(crate) fn screen_name(screen: &Screen) -> Option<String> {
    with_screen(screen, |candidate| unsafe {
        let name: *const objc2_foundation::NSString = msg_send![candidate, localizedName];
        Some(name.as_ref()?.to_string())
    })
}

pub(crate) fn pointer_cg_point() -> Option<(f64, f64)> {
    let event = unsafe { CGEventCreate(null()) };
    if event.is_null() {
        return None;
    }
    let point = unsafe { CGEventGetLocation(event) };
    unsafe { CFRelease(event) };
    Some((point.x, point.y))
}

/// Pointer in the physical desktop coordinates Rune overlays use.
pub fn pointer_position() -> Option<(i32, i32)> {
    let (px, py) = pointer_cg_point()?;
    let screens = screens();
    let screen = screens
        .iter()
        .find(|s| s.contains(px, py))
        .or_else(|| screens.iter().find(|s| s.primary))
        .or_else(|| screens.first())?;
    Some((
        (px * screen.scale).round() as i32,
        (py * screen.scale).round() as i32,
    ))
}

pub(crate) fn executable_path(pid: u32) -> Option<String> {
    executable_bytes(pid, &mut [0; 4096]).map(|path| String::from_utf8_lossy(path).into_owned())
}

fn executable_bytes(pid: u32, buf: &mut [u8; 4096]) -> Option<&[u8]> {
    let len = unsafe {
        proc_pidpath(
            pid as libc::c_int,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
        )
    };
    if len <= 0 {
        return None;
    }
    Some(&buf[..len as usize])
}

/// Resolve one live instance of the exact main executable. An incomplete
/// process list can't establish uniqueness, even if we found one match.
pub(crate) fn executable_pid(executable: &Path) -> crate::error::Result<Option<u32>> {
    use crate::error::Error;
    use std::os::unix::ffi::OsStrExt;

    const PROC_UID_ONLY: u32 = 4;
    let mut pids = [0i32; 4096];
    let bytes = unsafe {
        libc::proc_listpids(
            PROC_UID_ONLY,
            libc::geteuid(),
            pids.as_mut_ptr().cast(),
            std::mem::size_of_val(&pids) as i32,
        )
    };
    if bytes <= 0 || bytes as usize >= std::mem::size_of_val(&pids) {
        return Err(Error::new("Could not read the running apps on this Mac."));
    }
    let count = bytes as usize / std::mem::size_of::<i32>();
    let mut buf = [0; 4096];
    let mut found = None;
    let expected = executable.as_os_str().as_bytes();
    for &pid in &pids[..count] {
        if pid <= 0 || executable_bytes(pid as u32, &mut buf) != Some(expected) {
            continue;
        }
        if pid as u32 == std::process::id() || found.replace(pid as u32).is_some() {
            return Err(Error::new(
                "ambiguous: I couldn't verify a unique running app.",
            ));
        }
    }
    Ok(found)
}

/// Prefer the `.app` bundle name over a helper executable name.
pub(crate) fn raw_app_name(pid: u32) -> Option<String> {
    if let Some(path) = executable_path(pid) {
        let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        if let Some(app) = parts.iter().find(|part| part.ends_with(".app")) {
            return Some(app.trim_end_matches(".app").to_string());
        }
        if let Some(last) = parts.pop() {
            return Some(last.to_string());
        }
    }
    None
}

pub(crate) fn canonical_app_name(raw: &str) -> String {
    crate::safety::canonical_name(raw).unwrap_or(raw).to_owned()
}

pub(crate) fn process_name_for_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    raw_app_name(pid).map(|name| canonical_app_name(&name))
}

/// The outermost `.app` bundle containing `path`, if any.
fn bundle_of_path(path: &Path) -> Option<PathBuf> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component.as_os_str());
        if component
            .as_os_str()
            .to_str()
            .is_some_and(|name| name.ends_with(".app"))
        {
            return Some(current);
        }
    }
    None
}

/// The process TCC holds responsible for this one (Terminal, Compi, Haste.app,
/// or itself when launched by LaunchServices).
fn responsible_pid() -> u32 {
    let mut pid = std::process::id() as libc::pid_t;
    for _ in 0..8 {
        let next = unsafe { responsibility_get_pid_responsible_for_pid(pid) };
        if next <= 1 || next == pid {
            break;
        }
        pid = next;
    }
    pid as u32
}

// `cargo dev` runs a staged binary as a child of the stable Haste Dev.app
// launcher. Never offer a raw binary or guess an unrelated parent app.
fn permission_bundle() -> Option<PathBuf> {
    permission_bundle_for(std::env::current_exe().ok().as_deref(), || {
        executable_path(responsible_pid())
    })
}

fn permission_bundle_for(
    executable: Option<&Path>,
    responsible: impl FnOnce() -> Option<String>,
) -> Option<PathBuf> {
    executable
        .and_then(bundle_of_path)
        .or_else(|| bundle_of_path(Path::new(&responsible()?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lazy_accessibility_waits_for_a_responder_without_guessing_from_a_container() {
        let mut reports = [None, Some("AXGroup"), Some("AXTextArea")].into_iter();
        let result = settled_focus(
            || match reports.next().unwrap() {
                Some(role) => responder(role, role, |_| Ok(None)),
                None => Ok(None),
            },
            || Ok(Some(())),
            |_, _| Ok(true),
        );
        assert_eq!(result, Ok(Some("AXTextArea")));

        for role in [
            "AXWindow",
            "AXWebArea",
            "AXGroup",
            "AXUnknown",
            "AXStaticText",
        ] {
            let result = settled_focus(
                || responder(role, role, |_| Ok(None)),
                || Ok(Some(())),
                |_, _| Ok(false),
            );
            assert_eq!(result, Ok(None), "{role} is not a confirmed non-editor");
        }
        assert_eq!(
            settled_focus(|| Ok(Some("AXButton")), || panic!(), |_: &(), _| panic!()),
            Ok(Some("AXButton"))
        );
        assert_eq!(
            settled_focus(
                || Err::<Option<()>, _>(()),
                || panic!(),
                |_: &(), _| panic!()
            ),
            Err(())
        );
    }

    #[test]
    fn text_descendants_resolve_only_to_the_focused_editor() {
        for role in ["AXStaticText", "AXGroup", "AXLink"] {
            assert_eq!(
                responder(role, "child", |_| Ok(Some("composer"))),
                Ok(Some("composer"))
            );
        }
        assert_eq!(responder("AXStaticText", "child", |_| Ok(None)), Ok(None));
        assert_eq!(responder("AXGroup", "child", |_| Err(())), Err(()));
        assert_eq!(
            responder("AXButton", "send", |_| panic!()),
            Ok(Some("send"))
        );
    }

    #[test]
    fn window_only_provider_can_publish_focus_after_several_frames() {
        let mut focus = [false, false, false, true].into_iter();
        let result = settled_focus(
            || {
                responder("AXWindow", 0, |window| {
                    window_field(
                        window,
                        |_| Ok(vec![1]),
                        |_| Ok(("AXTextArea", focus.next().unwrap())),
                    )
                })
            },
            || Ok(Some(())),
            |_, _| Ok(true),
        );
        assert_eq!(result, Ok(Some(1)));
    }

    #[test]
    fn a_late_ax_failure_cannot_be_retried_into_a_command() {
        let mut reports = [Ok(None), Err(()), Ok(Some("AXButton"))].into_iter();
        let result = settled_focus(|| reports.next().unwrap(), || Ok(Some(())), |_, _| Ok(true));
        assert!(result.is_err());
        assert_eq!(reports.next(), Some(Ok(Some("AXButton"))));
    }

    #[test]
    fn window_focus_requires_one_explicitly_focused_control() {
        // The content view has two drafts and a separate web view.
        let run = |focused: &[u8]| {
            window_field(
                &0,
                |node| match node {
                    0 => Ok(vec![1, 2]),
                    1 => Ok(vec![3, 4]),
                    _ => panic!("must not search inside a field or web page"),
                },
                |node| {
                    let role = match node {
                        1 => "AXGroup",
                        2 => "AXWebArea",
                        3 => "AXTextField",
                        _ => "AXTextArea",
                    };
                    Ok((role, focused.contains(node)))
                },
            )
        };
        assert_eq!(run(&[4]), Ok(Some(4)));
        assert_eq!(run(&[3]), Ok(Some(3)));
        assert_eq!(run(&[]), Ok(None));
        assert_eq!(run(&[2]), Ok(None));
        assert!(run(&[3, 4]).is_err());
        assert!(run(&[2, 4]).is_err());
        for (role, focused, expected) in [
            ("AXTextArea", false, Ok(None)),
            ("AXButton", true, Ok(Some(1))),
            ("AXCustomEditor", true, Ok(None)),
            ("AXLink", true, Ok(None)),
            ("AXSecureTextField", true, Err(())),
            ("AXTextArea", true, Ok(Some(1))),
        ] {
            assert_eq!(
                window_field(&0, |_| Ok(vec![1]), |_| Ok((role, focused))),
                expected
            );
        }
    }

    #[test]
    fn incomplete_window_walks_never_return_a_partial_match() {
        for blocked in [false, true] {
            let result = window_field(
                &0,
                |node| match node {
                    0 => Ok(vec![2, 1]), // pop the draft before the unreadable subtree
                    _ if blocked => Err(()),
                    _ => Ok(vec![2]), // a cycle in the accessibility tree
                },
                |node| match node {
                    1 => Ok(("AXTextField", true)),
                    _ => Ok(("AXGroup", false)),
                },
            );
            assert!(result.is_err());
        }
    }

    #[test]
    fn browser_handoff_cannot_pick_up_another_windows_editor() {
        let mut reports = [None, Some("AXTextArea")].into_iter();
        let result = settled_focus(
            || Ok(reports.next().unwrap()),
            || Ok(Some(())),
            |_, _| Err(()),
        );
        assert!(result.is_err());
        assert_eq!(reports.next(), Some(Some("AXTextArea")));
    }

    #[test]
    #[ignore = "requires an unlocked Mac with an allowed background window"]
    fn live_background_window_is_addressable_without_activation() {
        let front = frontmost_pid().unwrap();
        let windows = crate::platform::workspace::window_snapshot(None, None);
        let target = windows
            .iter()
            .find(|w| w.pid != front && !w.minimized)
            .expect("leave a second app window on screen");
        let (pid, id) = (target.pid, target.window_id);
        let visible = visible_window(pid, id, false).unwrap();
        let exact = owned_window(pid, id).unwrap();
        assert_eq!((visible.pid, visible.id), (pid, id));
        assert_eq!((exact.pid, exact.id), (pid, id));
        assert!(visible_window(front, id, false).is_none());
        assert_eq!(frontmost_pid(), Some(front));
    }

    #[test]
    fn window_lookup_finds_the_exact_background_window_without_an_onscreen_flag() {
        use core_foundation::dictionary::CFDictionary;
        use core_foundation::number::CFNumber;

        let bounds = CFDictionary::from_CFType_pairs(&[
            (cf_string("X"), CFNumber::from(25)),
            (cf_string("Y"), CFNumber::from(50)),
            (cf_string("Width"), CFNumber::from(800)),
            (cf_string("Height"), CFNumber::from(600)),
        ]);
        let window = |pid: i32, id: i32, layer: i32| {
            CFDictionary::from_CFType_pairs(&[
                (
                    cf_string("kCGWindowOwnerPID"),
                    CFNumber::from(pid).as_CFType(),
                ),
                (cf_string("kCGWindowNumber"), CFNumber::from(id).as_CFType()),
                (
                    cf_string("kCGWindowLayer"),
                    CFNumber::from(layer).as_CFType(),
                ),
                (cf_string("kCGWindowBounds"), bounds.as_CFType()),
                (
                    cf_string("kCGWindowName"),
                    cf_string("Same title").as_CFType(),
                ),
            ])
        };
        // The foreground, a floating panel and two coincident app windows.
        let list = CFArray::from_CFTypes(&[
            window(9, 80, 0),
            window(7, 70, 1),
            window(7, 71, 0),
            window(7, 72, 0),
        ])
        .into_untyped();
        let captured = find_window(&list, Some(7), None, false).unwrap();
        assert_eq!(captured.id, 71);
        assert!(captured.title.is_empty());
        let behind = find_window(&list, Some(7), Some(72), true).unwrap();
        assert_eq!((behind.pid, behind.id), (7, 72));
        assert_eq!(behind.title, "Same title");
        for id in [70, 73, 80, u64::MAX] {
            assert!(find_window(&list, Some(7), Some(id), true).is_none());
        }
    }

    #[test]
    fn work_area_on_a_retina_screen_above_the_primary_stays_in_points() {
        let screen = Screen {
            id: 2,
            x: -400.0,
            y: -900.0,
            width: 1440.0,
            height: 900.0,
            scale: 2.0,
            primary: false,
        };
        let frame = CGRect {
            origin: CGPoint {
                x: -400.0,
                y: 1080.0,
            },
            size: CGSize {
                width: screen.width,
                height: screen.height,
            },
        };
        let visible = CGRect {
            origin: CGPoint {
                x: -340.0,
                y: 1080.0,
            },
            size: CGSize {
                width: 1380.0,
                height: 875.0,
            },
        };
        let work = visible_bounds(&screen, frame, visible);
        assert_eq!((work.origin.x, work.origin.y), (-340.0, -875.0));
        assert_eq!((work.size.width, work.size.height), (1380.0, 875.0));
    }

    #[test]
    fn permission_guide_targets_the_dev_launcher_but_not_the_installed_apps_parent() {
        let stage = Path::new("/tmp/haste-dev/bin/haste");
        let launcher = || Some("/tmp/haste-dev/Haste Dev.app/Contents/MacOS/launcher".into());
        assert_eq!(
            permission_bundle_for(Some(stage), launcher).as_deref(),
            Some(Path::new("/tmp/haste-dev/Haste Dev.app"))
        );
        let installed = Path::new("/Applications/Haste.app/Contents/MacOS/haste");
        assert_eq!(
            permission_bundle_for(Some(installed), launcher).as_deref(),
            Some(Path::new("/Applications/Haste.app"))
        );
        assert_eq!(permission_bundle_for(Some(stage), || None), None);
    }

    #[test]
    fn app_bundles_are_found_from_nested_executables() {
        let terminal =
            Path::new("/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal");
        assert_eq!(
            bundle_of_path(terminal),
            Some(PathBuf::from("/System/Applications/Utilities/Terminal.app"))
        );
        let code_helper = Path::new(
            "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/Code Helper",
        );
        assert_eq!(
            bundle_of_path(code_helper),
            Some(PathBuf::from("/Applications/Visual Studio Code.app"))
        );
        assert_eq!(bundle_of_path(Path::new("/usr/bin/zsh")), None);
    }
}

/// Whether any process is running an executable from the given `.app` bundle.
pub(crate) fn app_running(bundle: &std::path::Path) -> bool {
    let prefix = format!("{}/Contents/MacOS/", bundle.display());
    let mut pids = [0i32; 4096];
    let bytes = (pids.len() * std::mem::size_of::<i32>()) as i32;
    let count = unsafe { proc_listallpids(pids.as_mut_ptr(), bytes) };
    if count <= 0 {
        return false;
    }
    for &pid in pids.iter().take(count as usize) {
        if pid > 0 && executable_path(pid as u32).is_some_and(|path| path.starts_with(&prefix)) {
            return true;
        }
    }
    false
}

pub(crate) fn frontmost_pid() -> Option<u32> {
    autoreleasepool(|_| {
        let pid = unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            if workspace.is_null() {
                return None;
            }
            let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
            if app.is_null() {
                return None;
            }
            let pid: libc::pid_t = msg_send![app, processIdentifier];
            pid
        };
        if pid <= 0 {
            return None;
        }
        let pid = pid as u32;
        Some(pid)
    })
}

pub(crate) fn interactive() -> bool {
    let dict = unsafe { CGSessionCopyCurrentDictionary() };
    if dict.is_null() {
        return false;
    }
    let on_console = dict_bool(dict, "kCGSSessionOnConsoleKey").unwrap_or(false);
    let login_done = dict_bool(dict, "kCGSessionLoginDoneKey").unwrap_or(true);
    let locked = dict_bool(dict, "CGSSessionScreenIsLocked").unwrap_or(false);
    unsafe { CFRelease(dict.cast()) };
    on_console && login_done && !locked
}

// ---- Accessibility --------------------------------------------------------

pub(crate) struct Cf(CFTypeRef);

impl Drop for Cf {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

impl Cf {
    fn type_id(&self) -> usize {
        unsafe { CFGetTypeID(self.0) }
    }

    fn string(&self) -> Option<String> {
        let id = self.type_id();
        if id == unsafe { CFStringGetTypeID() } {
            return cf_string_to_rust(self.0 as CFStringRef);
        }
        if id == unsafe { CFAttributedStringGetTypeID() } {
            let text = unsafe { CFAttributedStringGetString(self.0) };
            if !text.is_null() {
                return cf_string_to_rust(text);
            }
        }
        None
    }

    fn i64(&self) -> Option<i64> {
        if self.type_id() != unsafe { CFNumberGetTypeID() } {
            return None;
        }
        let mut out = 0i64;
        let ok =
            unsafe { CFNumberGetValue(self.0 as CFNumberRef, 4, (&mut out as *mut i64).cast()) };
        ok.then_some(out)
    }

    fn bool(&self) -> Option<bool> {
        if self.type_id() != unsafe { CFBooleanGetTypeID() } {
            return None;
        }
        Some(unsafe { CFBooleanGetValue(self.0 as CFBooleanRef) })
    }

    fn array(&self) -> Option<Vec<CFTypeRef>> {
        let count = unsafe { CFArrayGetCount(self.0 as CFArrayRef) };
        if !(0..=8192).contains(&count) {
            return None;
        }
        Some(
            (0..count)
                .map(|i| unsafe { CFArrayGetValueAtIndex(self.0 as CFArrayRef, i) })
                .collect(),
        )
    }
}

pub(crate) struct Ax(CFTypeRef);

impl Clone for Ax {
    fn clone(&self) -> Self {
        Self(unsafe { core_foundation_sys::base::CFRetain(self.0) })
    }
}

impl Drop for Ax {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

impl Ax {
    pub(crate) fn same_element(&self, other: &Self) -> bool {
        // Both handles own live AXUIElement references. Geometry can change
        // during a multiline edit without the underlying control changing.
        unsafe { core_foundation_sys::base::CFEqual(self.0, other.0) != 0 }
    }

    fn from_owned(ptr: CFTypeRef) -> Option<Self> {
        (!ptr.is_null()).then_some(Self(ptr))
    }
}

/// A retained identifier, not a handle for dispatching AX requests off-thread.
/// Only CFEqual, CFRetain and CFRelease operate on this immutable reference.
#[derive(Clone)]
pub(crate) struct AxIdentity(Ax);

// SAFETY: Core Foundation's immutable references support concurrent comparison
// and reference counting. Never expose the contained Ax to callers.
unsafe impl Send for AxIdentity {}
unsafe impl Sync for AxIdentity {}

impl AxIdentity {
    pub(crate) fn new(element: &Ax) -> Self {
        Self(element.clone())
    }

    pub(crate) fn matches(&self, element: &Ax) -> bool {
        self.0.same_element(element)
    }
}

impl PartialEq for AxIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.matches(&other.0)
    }
}

impl Eq for AxIdentity {}

// Distinguish an absent attribute from an interrupted read. Only the former
// may justify using a less capable editor path.
fn ax_attribute(element: &Ax, attribute: &str) -> Result<Option<Cf>, ()> {
    let attr = cf_string(attribute);
    let mut value: CFTypeRef = null();
    let err =
        unsafe { AXUIElementCopyAttributeValue(element.0, attr.as_concrete_TypeRef(), &mut value) };
    match err {
        0 if !value.is_null() => Ok(Some(Cf(value))),
        // Unsupported or no value. Neither proves the absence of an editor.
        -25205 | -25212 => Ok(None),
        _ => Err(()),
    }
}

fn ax_copy(element: &Ax, attribute: &str) -> Option<Cf> {
    ax_attribute(element, attribute).ok().flatten()
}

fn ax_set(element: &Ax, attribute: &str, value: CFTypeRef) -> bool {
    let attr = cf_string(attribute);
    unsafe { AXUIElementSetAttributeValue(element.0, attr.as_concrete_TypeRef(), value) == 0 }
}

pub(crate) fn ax_settable(element: &Ax, attribute: &str) -> bool {
    let attr = cf_string(attribute);
    let mut settable = false;
    let err = unsafe {
        AXUIElementIsAttributeSettable(element.0, attr.as_concrete_TypeRef(), &mut settable)
    };
    err == 0 && settable
}

pub(crate) fn ax_application(pid: u32) -> Option<Ax> {
    let ptr = unsafe { AXUIElementCreateApplication(pid as libc::pid_t) };
    Ax::from_owned(ptr)
}

/// Outer edges of the first and last Dock tiles in global screen points.
/// The Dock's compositing window spans the entire screen, not its visible strip.
pub fn dock_tile_span() -> Option<(f64, f64, f64)> {
    if !accessibility_trusted() {
        return None;
    }
    let pid = autoreleasepool(|_| unsafe {
        let bundle = cf_string("com.apple.dock");
        let apps: *mut AnyObject = msg_send![class!(NSRunningApplication),
            runningApplicationsWithBundleIdentifier: bundle.as_concrete_TypeRef() as *const AnyObject];
        let app: *mut AnyObject = msg_send![apps, firstObject];
        (!app.is_null()).then(|| -> libc::pid_t { msg_send![app, processIdentifier] })
    })?;
    let app = ax_application(pid as u32)?;
    let children = |element: &Ax| {
        unsafe { AXUIElementSetMessagingTimeout(element.0, 0.05) };
        ax_copy(element, "AXChildren")
    };
    let at = |array: &Cf, index: isize| {
        let ptr = unsafe { CFArrayGetValueAtIndex(array.0 as CFArrayRef, index) };
        Ax::from_owned(unsafe { core_foundation_sys::base::CFRetain(ptr) })
    };
    let lists = children(&app)?;
    if unsafe { CFArrayGetCount(lists.0 as CFArrayRef) } == 0 {
        return None;
    }
    let tiles = children(&at(&lists, 0)?)?;
    let count = unsafe { CFArrayGetCount(tiles.0 as CFArrayRef) };
    if count < 2 {
        return None;
    }
    let tile = |item: &Ax| {
        unsafe { AXUIElementSetMessagingTimeout(item.0, 0.05) };
        let (x, y) = ax_position(item)?;
        let (w, h) = ax_size(item)?;
        (w > 0.0 && h > 0.0).then_some((x, x + w, y + h))
    };
    let a = tile(&at(&tiles, 0)?)?;
    let b = tile(&at(&tiles, count - 1)?)?;
    Some((a.0.min(b.0), a.1.max(b.1), a.2.max(b.2)))
}

pub(crate) fn ax_pid(element: &Ax) -> Option<u32> {
    let mut pid: libc::pid_t = 0;
    let err = unsafe { AXUIElementGetPid(element.0, &mut pid) };
    (err == 0 && pid > 0).then_some(pid as u32)
}

pub(crate) fn ax_string(element: &Ax, attribute: &str) -> Option<String> {
    ax_copy(element, attribute)?.string()
}

pub(crate) fn ax_role(element: &Ax) -> Option<String> {
    ax_string(element, "AXRole")
}

pub(crate) fn ax_subrole(element: &Ax) -> Option<String> {
    ax_string(element, "AXSubrole")
}

pub(crate) fn ax_title(element: &Ax) -> Option<String> {
    ax_string(element, "AXTitle")
        .filter(|s| !s.is_empty())
        .or_else(|| ax_string(element, "AXDescription").filter(|s| !s.is_empty()))
}

pub(crate) fn ax_value_string(element: &Ax) -> Option<String> {
    ax_copy(element, "AXValue")?.string()
}

pub(crate) fn ax_bool_value(element: &Ax) -> Option<bool> {
    ax_copy(element, "AXValue")?.bool()
}

pub(crate) fn ax_bool_attr(element: &Ax, attribute: &str) -> Option<bool> {
    ax_copy(element, attribute)?.bool()
}

pub(crate) fn ax_role_description(element: &Ax) -> Option<String> {
    ax_string(element, "AXRoleDescription").filter(|s| !s.is_empty())
}

pub(crate) fn ax_identifier_string(element: &Ax) -> Option<String> {
    ax_identifier(element).filter(|s| !s.is_empty())
}

pub(crate) fn ax_enabled(element: &Ax) -> Option<bool> {
    ax_copy(element, "AXEnabled")?.bool()
}

pub(crate) fn ax_editable_root(element: &Ax) -> Result<bool, ()> {
    Ok(ax_attribute(element, "AXEditableAncestor")?
        .is_some_and(|root| unsafe { core_foundation_sys::base::CFEqual(root.0, element.0) != 0 }))
}

pub(crate) fn ax_bool_checked(element: &Ax, attribute: &str) -> Result<Option<bool>, ()> {
    ax_attribute(element, attribute)?
        .map(|value| value.bool().ok_or(()))
        .transpose()
}

/// A timeout while querying protection is not evidence of an ordinary field.
pub(crate) fn ax_unprotected(element: &Ax) -> bool {
    let Ok(subrole) = ax_attribute(element, "AXSubrole") else {
        return false;
    };
    if subrole.is_some_and(|s| s.string().is_none_or(|name| name == "AXSecureTextField")) {
        return false;
    }
    match ax_attribute(element, "AXProtectedContent") {
        Ok(None) => true,
        Ok(Some(value)) => value.bool() == Some(false),
        Err(()) => false,
    }
}

pub(crate) fn can_post_events() -> bool {
    // Preflight only. Never put up a permission prompt during dictation.
    unsafe { CGPreflightPostEventAccess() }
}

pub(crate) fn ax_menu_bar(app: &Ax) -> Option<Ax> {
    let value = ax_copy(app, "AXMenuBar")?;
    Ax::from_owned(unsafe { core_foundation_sys::base::CFRetain(value.0) })
}

pub(crate) fn ax_number(element: &Ax, attribute: &str) -> Option<i64> {
    ax_copy(element, attribute)?.i64()
}

pub(crate) fn ax_focused_window(app: &Ax) -> Option<Ax> {
    focus_reference(app, "AXFocusedWindow").ok().flatten()
}

pub(crate) fn ax_close_button(window: &Ax) -> Option<Ax> {
    let value = ax_copy(window, "AXCloseButton")?;
    let button = Ax::from_owned(unsafe { core_foundation_sys::base::CFRetain(value.0) })?;
    (ax_pid(&button) == ax_pid(window)
        && ax_subrole(&button).as_deref() == Some("AXCloseButton")
        && ax_enabled(&button) == Some(true))
    .then_some(button)
}

pub(crate) fn ax_window_closed(pid: u32, element: &Ax) -> bool {
    let attr = cf_string("AXRole");
    let mut value = null();
    let result =
        unsafe { AXUIElementCopyAttributeValue(element.0, attr.as_concrete_TypeRef(), &mut value) };
    if !value.is_null() {
        unsafe { CFRelease(value) };
    }
    if result == -25202 {
        // kAXErrorInvalidUIElement
        return true;
    }
    // Some apps retain the document when its window is closed. An observed
    // absence from AXWindows counts, but an AX timeout does not.
    let Some(windows) = ax_application(pid).and_then(|app| ax_copy(&app, "AXWindows")) else {
        return false;
    };
    windows.array().is_some_and(|items| {
        !items
            .into_iter()
            .any(|item| unsafe { core_foundation_sys::base::CFEqual(item, element.0) != 0 })
    })
}

pub(crate) fn ax_windows(app: &Ax) -> Vec<Ax> {
    let Some(array) = ax_copy(app, "AXWindows") else {
        return Vec::new();
    };
    array
        .array()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|ptr| Ax::from_owned(unsafe { core_foundation_sys::base::CFRetain(ptr) }))
        .collect()
}

pub(crate) fn ax_children(element: &Ax) -> Vec<Ax> {
    checked_children(element, 8192).unwrap_or_default()
}

fn checked_children(element: &Ax, limit: isize) -> Result<Vec<Ax>, ()> {
    let Some(array) = ax_attribute(element, "AXChildren")? else {
        return Ok(Vec::new());
    };
    if array.type_id() != unsafe { core_foundation_sys::array::CFArrayGetTypeID() } {
        return Err(());
    }
    let children = array.0 as CFArrayRef;
    let count = unsafe { CFArrayGetCount(children) };
    if !(0..=limit).contains(&count) {
        return Err(());
    }
    (0..count)
        .map(|i| {
            let ptr = unsafe { CFArrayGetValueAtIndex(children, i) };
            if ptr.is_null() || unsafe { CFGetTypeID(ptr) != AXUIElementGetTypeID() } {
                return Err(());
            }
            Ax::from_owned(unsafe { core_foundation_sys::base::CFRetain(ptr) }).ok_or(())
        })
        .collect()
}

pub(crate) fn ax_position(element: &Ax) -> Option<(f64, f64)> {
    let value = ax_copy(element, "AXPosition")?;
    let mut point = CGPoint::default();
    let ok = unsafe { AXValueGetValue(value.0, AX_CG_POINT, (&mut point as *mut CGPoint).cast()) };
    ok.then_some((point.x, point.y))
}

pub(crate) fn ax_size(element: &Ax) -> Option<(f64, f64)> {
    let value = ax_copy(element, "AXSize")?;
    let mut size = CGSize::default();
    let ok = unsafe { AXValueGetValue(value.0, AX_CG_SIZE, (&mut size as *mut CGSize).cast()) };
    ok.then_some((size.width, size.height))
}

pub(crate) fn ax_string_for_range(element: &Ax, start: usize, len: usize) -> Option<String> {
    let range = CFRange {
        location: start.try_into().ok()?,
        length: len.try_into().ok()?,
    };
    let parameter = unsafe { AXValueCreate(AX_CF_RANGE, (&range as *const CFRange).cast()) };
    if parameter.is_null() {
        return None;
    }
    let parameter = Cf(parameter);
    let attr = cf_string("AXStringForRange");
    let mut value = null();
    let err = unsafe {
        AXUIElementCopyParameterizedAttributeValue(
            element.0,
            attr.as_concrete_TypeRef(),
            parameter.0,
            &mut value,
        )
    };
    if err != 0 || value.is_null() {
        return None;
    }
    Cf(value).string()
}

fn range_of(value: CFTypeRef) -> Option<(usize, usize)> {
    if value.is_null() || unsafe { CFGetTypeID(value) != AXValueGetTypeID() } {
        return None;
    }
    let mut range = CFRange {
        location: 0,
        length: 0,
    };
    let ok = unsafe { AXValueGetValue(value, AX_CF_RANGE, (&mut range as *mut CFRange).cast()) };
    if ok && range.location >= 0 && range.length >= 0 {
        Some((range.location as usize, range.length as usize))
    } else {
        None
    }
}

/// A multi-selection is never a single caret. Providers may implement only
/// the plural attribute, or return an empty array when there is no selection.
pub(crate) fn ax_selected_range(element: &Ax) -> Result<Option<(usize, usize)>, ()> {
    let single = ax_attribute(element, "AXSelectedTextRange")?
        .map(|value| range_of(value.0).ok_or(()))
        .transpose()?;
    let Some(ranges) = ax_attribute(element, "AXSelectedTextRanges")? else {
        return Ok(single);
    };
    if ranges.type_id() != unsafe { core_foundation_sys::array::CFArrayGetTypeID() } {
        return Err(());
    }
    let array = ranges.0 as CFArrayRef;
    match unsafe { CFArrayGetCount(array) } {
        0 => Ok(single),
        1 => {
            let range = range_of(unsafe { CFArrayGetValueAtIndex(array, 0) }).ok_or(())?;
            if single.is_some_and(|one| one != range) {
                return Err(());
            }
            Ok(Some(range))
        }
        _ => Err(()),
    }
}

pub(crate) fn ax_set_selected_range(element: &Ax, location: usize, length: usize) -> bool {
    let range = CFRange {
        location: location as isize,
        length: length as isize,
    };
    let value = unsafe { AXValueCreate(AX_CF_RANGE, (&range as *const CFRange).cast()) };
    if value.is_null() {
        return false;
    }
    let ok = ax_set(element, "AXSelectedTextRange", value);
    unsafe { CFRelease(value) };
    ok
}

pub(crate) fn ax_set_string(element: &Ax, attribute: &str, text: &str) -> bool {
    let value = cf_string(text);
    ax_set(element, attribute, value.as_concrete_TypeRef() as CFTypeRef)
}

pub(crate) fn ax_set_bool(element: &Ax, attribute: &str, value: bool) -> bool {
    let value = if value {
        CFBoolean::true_value()
    } else {
        CFBoolean::false_value()
    };
    ax_set(element, attribute, value.as_CFTypeRef())
}

pub(crate) fn ax_settable_string(element: &Ax, attribute: &str) -> bool {
    ax_settable(element, attribute)
}

pub(crate) fn ax_settable_bool(element: &Ax, attribute: &str) -> bool {
    ax_settable(element, attribute)
}

pub(crate) fn ax_set_position(element: &Ax, x: f64, y: f64) -> bool {
    let point = CGPoint { x, y };
    let value = unsafe { AXValueCreate(AX_CG_POINT, (&point as *const CGPoint).cast()) };
    if value.is_null() {
        return false;
    }
    let ok = ax_set(element, "AXPosition", value);
    unsafe { CFRelease(value) };
    ok
}

pub(crate) fn ax_set_size(element: &Ax, width: f64, height: f64) -> bool {
    let size = CGSize { width, height };
    let value = unsafe { AXValueCreate(AX_CG_SIZE, (&size as *const CGSize).cast()) };
    if value.is_null() {
        return false;
    }
    let ok = ax_set(element, "AXSize", value);
    unsafe { CFRelease(value) };
    ok
}

pub(crate) fn ax_minimized(element: &Ax) -> Option<bool> {
    ax_copy(element, "AXMinimized")?.bool()
}

pub(crate) fn ax_set_minimized(element: &Ax, minimized: bool) -> bool {
    ax_set_bool(element, "AXMinimized", minimized)
}

pub(crate) fn ax_action(element: &Ax, action: &str) -> bool {
    let action = cf_string(action);
    unsafe { AXUIElementPerformAction(element.0, action.as_concrete_TypeRef()) == 0 }
}

pub(crate) fn ax_identifier(element: &Ax) -> Option<String> {
    ax_string(element, "AXIdentifier")
}

pub(crate) fn ax_identity(element: &Ax) -> Option<u64> {
    let mut hash = Sha256::new();
    hash.update(ax_pid(element).unwrap_or(0).to_le_bytes());
    hash.update(unsafe { core_foundation_sys::base::CFHash(element.0) }.to_le_bytes());
    for attr in [
        "AXRole",
        "AXSubrole",
        "AXIdentifier",
        "AXTitle",
        "AXDescription",
    ] {
        hash.update([attr.len() as u8]);
        if let Some(value) = ax_string(element, attr) {
            hash.update(value.as_bytes());
        }
        hash.update([0]);
    }
    if let Some((x, y)) = ax_position(element) {
        hash.update(x.to_bits().to_le_bytes());
        hash.update(y.to_bits().to_le_bytes());
    }
    if let Some((w, h)) = ax_size(element) {
        hash.update(w.to_bits().to_le_bytes());
        hash.update(h.to_bits().to_le_bytes());
    }
    let digest = hash.finalize();
    Some(u64::from_le_bytes(digest[..8].try_into().ok()?))
}

/// A title alone can't identify a window: multiple documents can share one.
/// Prefer a matching title among coincident frames and refuse ties.
pub(crate) fn ax_window_by_info(app: &Ax, info: &WindowInfo) -> Option<Ax> {
    ax_match_window(&ax_windows(app), info).cloned()
}

pub(crate) fn ax_match_window<'a>(windows: &'a [Ax], info: &WindowInfo) -> Option<&'a Ax> {
    let mut best = None;
    let mut ambiguous = false;
    let mut titled = false;
    for window in windows {
        let Some((x, y)) = ax_position(window) else {
            continue;
        };
        if (x - info.x).abs() > 4.0 || (y - info.y).abs() > 4.0 {
            continue;
        }
        let Some((width, height)) = ax_size(window) else {
            continue;
        };
        if (width - info.width).abs() > 4.0 || (height - info.height).abs() > 4.0 {
            continue;
        }
        let matches = !info.title.is_empty() && ax_title(window).as_ref() == Some(&info.title);
        if best.is_none() || (matches && !titled) {
            best = Some(window);
            titled = matches;
            ambiguous = false;
        } else if matches == titled {
            ambiguous = true;
        }
    }
    if ambiguous {
        None
    } else {
        best
    }
}

fn focus_reference(app: &Ax, attribute: &str) -> Result<Option<Ax>, ()> {
    let Some(value) = ax_attribute(app, attribute)? else {
        return Ok(None);
    };
    if value.type_id() != unsafe { AXUIElementGetTypeID() } {
        return Err(());
    }
    Ax::from_owned(unsafe { core_foundation_sys::base::CFRetain(value.0) })
        .map(Some)
        .ok_or(())
}

pub(crate) fn chromium(app: &str) -> bool {
    matches!(app, "brave" | "chrome" | "msedge")
}

// Electron embeds Chromium under the host app's name. Use the runtime, not a
// list of editor names, for both accessibility activation and paste delivery.
pub(crate) fn chromium_editor(pid: u32, app: &str) -> bool {
    chromium(app)
        || executable_path(pid)
            .and_then(|path| bundle_of_path(Path::new(&path)))
            .is_some_and(|bundle| {
                bundle
                    .join("Contents/Frameworks/Electron Framework.framework")
                    .is_dir()
            })
}

pub(crate) fn editable_role(role: &str) -> bool {
    matches!(
        role,
        "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField"
    )
}

// Containers can conceal an editor. Only a concrete control with a known
// non-text role can establish that ordinary speech is a command.
pub(crate) fn non_editor_role(role: &str) -> bool {
    matches!(
        role,
        "AXButton"
            | "AXCheckBox"
            | "AXRadioButton"
            | "AXSwitch"
            | "AXPopUpButton"
            | "AXMenuButton"
            | "AXMenuItem"
            | "AXMenuBarItem"
            | "AXSlider"
            | "AXIncrementor"
            | "AXDisclosureTriangle"
            | "AXTab"
            | "AXLink"
    )
}

// Chromium can put focus on a text fragment inside a rich editor. Only follow
// its explicit editable relationship, never search the page for a text box.
fn responder<T>(
    role: &str,
    element: T,
    resolve: impl FnOnce(&T) -> Result<Option<T>, ()>,
) -> Result<Option<T>, ()> {
    if role == "AXWindow" {
        return resolve(&element);
    }
    if matches!(role, "AXStaticText" | "AXGroup" | "AXLink") {
        if let Some(root) = resolve(&element)? {
            return Ok(Some(root));
        }
    }
    Ok((editable_role(role) || non_editor_role(role)).then_some(element))
}

fn focused_ancestor(
    element: &Ax,
    pid: u32,
    deadline: std::time::Instant,
) -> Result<Option<Ax>, ()> {
    let Some(root) = focus_reference(element, "AXEditableAncestor")? else {
        return Ok(None);
    };
    focus_timeout(&root, deadline)?;
    if !root.same_element(element)
        && (ax_pid(&root) != Some(pid)
            || !ax_unprotected(&root)
            || ax_bool_checked(&root, "AXFocused")? != Some(true))
    {
        return Err(());
    }
    let role = ax_role(&root).ok_or(())?;
    if editable_role(&role) || role == "AXGroup" {
        Ok(Some(root))
    } else {
        Err(())
    }
}

const FOCUS_SCAN_LIMIT: usize = 512;

// Some native views publish AXFocused on the control but leave the application's
// AXFocusedUIElement on its window. Never choose by position, label or count.
fn window_field<T, R: AsRef<str>>(
    window: &T,
    children: impl Fn(&T) -> Result<Vec<T>, ()>,
    mut inspect: impl FnMut(&T) -> Result<(R, bool), ()>,
) -> Result<Option<T>, ()> {
    let mut pending = children(window)?;
    let mut remaining = FOCUS_SCAN_LIMIT;
    let mut found = None;
    while let Some(node) = pending.pop() {
        if pending.len() >= remaining {
            return Err(());
        }
        remaining -= 1;
        let (role, focused) = inspect(&node)?;
        let role = role.as_ref();
        if matches!(
            role,
            "AXGroup" | "AXSplitGroup" | "AXScrollArea" | "AXLayoutArea"
        ) {
            pending.extend(children(&node)?);
        }
        if !focused {
            continue;
        }
        if role == "AXSecureTextField" || found.is_some() {
            return Err(());
        }
        // Some(None) records a competing focus claim even when we cannot
        // resolve it (e.g. a web view or a link inside a possible editor).
        let concrete = editable_role(role) || (role != "AXLink" && non_editor_role(role));
        found = Some(concrete.then_some(node));
    }
    Ok(found.flatten())
}

fn native_window_field(
    app: &Ax,
    window: &Ax,
    pid: u32,
    deadline: std::time::Instant,
) -> Result<Option<Ax>, ()> {
    let current = || {
        frontmost_pid() == Some(pid)
            && ax_focused_window(app).is_some_and(|active| active.same_element(window))
    };
    if frontmost_pid() != Some(pid) {
        return Err(());
    }
    let mut fields = 0;
    let field = window_field(
        window,
        |node| {
            if !ax_unprotected(node) {
                return Err(());
            }
            checked_children(node, FOCUS_SCAN_LIMIT as isize)
        },
        |node| {
            if ax_pid(node) != Some(pid) {
                return Err(());
            }
            focus_timeout(node, deadline)?;
            let role = ax_role(node).ok_or(())?;
            if editable_role(&role) || role == "AXSecureTextField" {
                fields += 1;
            }
            let focused = ax_bool_checked(node, "AXFocused")? == Some(true);
            if focused && !ax_unprotected(node) {
                return Err(());
            }
            Ok((role, focused))
        },
    )?;
    if std::env::var_os("HASTE_DEV_RUNNER").is_some() {
        eprintln!(
            "Haste: dictation pid={pid} window_fields={fields} focused={}",
            field.is_some()
        );
    }
    let Some(field) = field else {
        return Ok(None);
    };
    // During activation the app may start reporting this exact field directly.
    let responder = focus_reference(app, "AXFocusedUIElement")?.ok_or(())?;
    if !(responder.same_element(window) || responder.same_element(&field))
        || !focus_reference(&field, "AXWindow")?.is_some_and(|w| w.same_element(window))
        || !ax_unprotected(&field)
        || ax_bool_checked(&field, "AXFocused")? != Some(true)
        || !current()
    {
        return Err(());
    }
    Ok(Some(field))
}

// AX's default IPC timeout can outlast the entire gesture. Limit individual
// focus-probe handles, not the system-wide timeout or subsequent edits.
fn focus_timeout(element: &Ax, deadline: std::time::Instant) -> Result<(), ()> {
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    if remaining.is_zero() {
        return Err(());
    }
    match unsafe { AXUIElementSetMessagingTimeout(element.0, remaining.as_secs_f32()) } {
        0 => Ok(()),
        _ => Err(()),
    }
}

// A lazy accessibility tree can publish the window before its responder.
// Re-read the tree, not just AXFocusedUIElement: a native app can keep
// reporting AXWindow even after a child finally publishes AXFocused.
fn settled_focus<T, W>(
    mut read: impl FnMut() -> Result<Option<T>, ()>,
    request_tree: impl FnOnce() -> Result<Option<W>, ()>,
    mut wait_in_window: impl FnMut(&W, u64) -> Result<bool, ()>,
) -> Result<Option<T>, ()> {
    if let Some(element) = read()? {
        return Ok(Some(element));
    }
    let Some(window) = request_tree()? else {
        return Ok(None);
    };
    // Catch the next frame quickly and back off for expensive window walks.
    for delay_ms in [8, 16, 32, 48, 64, 64] {
        if !wait_in_window(&window, delay_ms)? {
            break;
        }
        if let Some(element) = read()? {
            return Ok(Some(element));
        }
    }
    Ok(None)
}

fn read_focus(pid: u32) -> Result<Option<Ax>, ()> {
    use std::time::{Duration, Instant};

    let app = ax_application(pid).ok_or(())?;
    let deadline = Instant::now() + Duration::from_millis(250);
    focus_timeout(&app, deadline)?;
    let window = focus_reference(&app, "AXFocusedWindow")?;
    if window.as_ref().is_some_and(|w| ax_pid(w) != Some(pid)) {
        return Err(());
    }
    let mut first = true;
    let result = settled_focus(
        || {
            let initial = std::mem::take(&mut first);
            let Some(element) = focus_reference(&app, "AXFocusedUIElement")? else {
                if initial && std::env::var_os("HASTE_DEV_RUNNER").is_some() {
                    eprintln!("Haste: dictation pid={pid} focus=missing");
                }
                return Ok(None);
            };
            if ax_pid(&element) != Some(pid) {
                return Err(());
            }
            focus_timeout(&element, deadline)?;
            let role = ax_role(&element).ok_or(())?;
            if role == "AXSecureTextField" || (role != "AXWindow" && !ax_unprotected(&element)) {
                return Err(());
            }
            let result =
                if role == "AXGroup" && ax_bool_checked(&element, "AXEditable")? == Some(true) {
                    Some(element)
                } else {
                    responder(&role, element, |element| {
                        if role != "AXWindow" {
                            return focused_ancestor(element, pid, deadline);
                        }
                        if !window.as_ref().is_some_and(|w| w.same_element(element)) {
                            return Err(());
                        }
                        native_window_field(&app, element, pid, deadline)
                    })?
                };
            // The window walk already requires an exact AXWindow match.
            // For a direct responder reject a contradictory window if exposed.
            if role != "AXWindow" {
                if let (Some(control), Some(active)) = (&result, &window) {
                    if focus_reference(control, "AXWindow")?
                        .is_some_and(|w| !w.same_element(active))
                    {
                        return Err(());
                    }
                }
            }
            if initial && result.is_none() && std::env::var_os("HASTE_DEV_RUNNER").is_some() {
                eprintln!("Haste: dictation pid={pid} incomplete={role}");
            }
            Ok(result)
        },
        || {
            let Some(window) = window.as_ref() else {
                return Ok(None);
            };
            focus_timeout(window, deadline)?;
            if !ax_unprotected(window) {
                return Err(());
            }
            if chromium_editor(pid, &process_name_for_pid(pid).ok_or(())?) {
                ax_set_bool(&app, "AXManualAccessibility", true);
            }
            // Asking for the content view activates lazy native providers.
            ax_attribute(window, "AXChildren")?;
            Ok(Some(window))
        },
        |window, delay_ms| {
            let delay = Duration::from_millis(delay_ms);
            if Instant::now() + delay >= deadline {
                return Ok(false);
            }
            std::thread::sleep(delay);
            if Instant::now() >= deadline {
                return Ok(false);
            }
            focus_timeout(&app, deadline)?;
            if frontmost_pid() != Some(pid)
                || !ax_focused_window(&app).is_some_and(|now| now.same_element(window))
            {
                return Err(());
            }
            Ok(true)
        },
    )?;
    if let Some(element) = &result {
        if frontmost_pid() != Some(pid) {
            return Err(());
        }
        unsafe { AXUIElementSetMessagingTimeout(element.0, 0.0) };
    }
    Ok(result)
}

/// Only a concrete responder can prove that speech belongs outside an editor.
pub(crate) fn ax_focused_for_pid(pid: u32) -> crate::error::Result<Ax> {
    use crate::error::Error;
    read_focus(pid)
        .map_err(|_| {
            Error::new(
                "Couldn’t verify the focused control. For commands, use the Command shortcut.",
            )
        })?
        .ok_or_else(|| {
            let browser = process_name_for_pid(pid).is_some_and(|app| chromium(&app));
            Error::new(if browser {
                crate::context::NO_TEXT_BOX
            } else {
                crate::context::UNCERTAIN_EDITOR
            })
        })
}

/// Without Screen Recording, only borrow a title from the original window.
/// Another document in the same process can acquire focus during capture.
pub(crate) fn ax_focused_window_title(info: &WindowInfo) -> Option<String> {
    if !accessibility_trusted() || frontmost_pid() != Some(info.pid) {
        return None;
    }
    let app = ax_application(info.pid)?;
    let window = ax_focused_window(&app)?;
    if ax_pid(&window) != Some(info.pid)
        || !ax_window_by_info(&app, info)?.same_element(&window)
        || frontmost_window(info.pid)?.id != info.id
    {
        return None;
    }
    ax_title(&window)
}

// ---- Permissions ----------------------------------------------------------

pub fn accessibility_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

pub fn input_monitoring_trusted() -> bool {
    unsafe { CGPreflightListenEventAccess() }
}

mod guide;
pub use guide::{
    microphone_status, permissions, request_permission, screen_recording_trusted, MicrophoneStatus,
};
