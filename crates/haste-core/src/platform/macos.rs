//! macOS platform helpers shared by context capture, dictation, hotkeys,
//! window placement, launch discovery, and the native tab bridge.
//!
//! Coordinates: CoreGraphics returns top-left global points. Rune and the
//! workspace use top-left physical pixels per display, so conversions multiply
//! the origin by the display backing scale.


use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use core_foundation::base::TCFType;
use core_foundation_sys::array::CFArrayRef;
use core_foundation_sys::base::{CFGetTypeID, CFRelease, CFRange, CFTypeRef};
use core_foundation_sys::number::{CFBooleanGetTypeID, CFBooleanGetValue, CFBooleanRef};
use core_foundation_sys::dictionary::CFDictionaryRef;
use core_foundation_sys::number::{CFNumberGetTypeID, CFNumberGetValue, CFNumberRef};
use core_foundation_sys::string::{CFStringGetCString, CFStringGetTypeID, CFStringRef};
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send, Encode, Encoding};
use sha2::{Digest, Sha256};
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::null;

const UTF8: u32 = 0x0800_0100;
const NULL_WINDOW: u32 = 0;
const ON_SCREEN_ONLY: u32 = 1 << 0;
const INCLUDING_WINDOW: u32 = 1 << 3;
const EXCLUDE_DESKTOP: u32 = 1 << 4;

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementCreateApplication(pid: libc::pid_t) -> CFTypeRef;
    fn AXUIElementCopyAttributeValue(
        element: CFTypeRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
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
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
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
    fn CGWindowListCopyWindowInfo(option: u32, relative: u32) -> CFArrayRef;
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(display: u32) -> CGRect;
    fn CGDisplayPixelsWide(display: u32) -> usize;
    fn CGDisplayPixelsHigh(display: u32) -> usize;
    fn CGDisplayIsMain(display: u32) -> u32;
    fn CGEventCreate(source: *const std::ffi::c_void) -> CFTypeRef;
    fn CGEventGetLocation(event: CFTypeRef) -> CGPoint;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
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
    pub fn intersects(&self, bounds: CGRect) -> bool {
        self.x < bounds.origin.x + bounds.size.width
            && self.x + self.width > bounds.origin.x
            && self.y < bounds.origin.y + bounds.size.height
            && self.y + self.height > bounds.origin.y
    }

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
    pub fn bounds(&self) -> CGRect {
        CGRect {
            origin: CGPoint {
                x: self.x,
                y: self.y,
            },
            size: CGSize {
                width: self.width,
                height: self.height,
            },
        }
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }
}

fn cf_string(value: &str) -> CFString {
    CFString::new(value)
}


fn cf_string_to_rust(value: CFStringRef) -> Option<String> {
    if value.is_null() || unsafe { CFGetTypeID(value as CFTypeRef) } != unsafe { CFStringGetTypeID() }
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
    Some(unsafe { CStr::from_ptr(buf.as_ptr().cast()) }.to_string_lossy().into_owned())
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
    let mut out = Vec::new();
    let array = unsafe { CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, NULL_WINDOW) };
    if array.is_null() {
        return out;
    }
    let count = unsafe { CFArrayGetCount(array) };
    for index in 0..count {
        let value = unsafe { CFArrayGetValueAtIndex(array, index) };
        if let Some(window) = window_from_dict(value as CFDictionaryRef, false) {
            out.push(window);
        }
    }
    unsafe { CFRelease(array.cast()) };
    out
}

pub(crate) fn window_info(id: u64) -> Option<WindowInfo> {
    lookup_window(id, None, true)
}

/// Check ownership and visibility before reading a placement target's title.
pub(crate) fn visible_window(pid: u32, id: u64, read_title: bool) -> Option<WindowInfo> {
    lookup_window(id, Some(pid), read_title)
}

fn lookup_window(id: u64, visible_owner: Option<u32>, read_title: bool) -> Option<WindowInfo> {
    let number = u32::try_from(id).ok()?;
    let array = unsafe { CGWindowListCopyWindowInfo(INCLUDING_WINDOW | EXCLUDE_DESKTOP, number) };
    if array.is_null() {
        return None;
    }
    let mut out = None;
    let count = unsafe { CFArrayGetCount(array) };
    for index in 0..count {
        let value = unsafe { CFArrayGetValueAtIndex(array, index) };
        let dict = value as CFDictionaryRef;
        if dict_i64(dict, "kCGWindowNumber") != Some(i64::from(number)) {
            continue;
        }
        if let Some(pid) = visible_owner {
            if dict_i64(dict, "kCGWindowOwnerPID") != Some(i64::from(pid))
                || dict_bool(dict, "kCGWindowIsOnscreen") != Some(true)
            {
                break;
            }
        }
        out = window_from_dict(dict, read_title);
        break;
    }
    unsafe { CFRelease(array.cast()) };
    out
}

pub(crate) fn frontmost_window(pid: u32) -> Option<WindowInfo> {
    windows()
        .into_iter()
        .find(|window| window.pid == pid)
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
            let pixels = unsafe { CGDisplayPixelsWide(id) } as f64;
            let scale = if pixels > 0.0 {
                pixels / bounds.size.width
            } else {
                1.0
            };
            Some(Screen {
                id,
                x: bounds.origin.x,
                y: bounds.origin.y,
                width: bounds.size.width,
                height: bounds.size.height,
                scale: if scale.is_finite() && scale > 0.0 {
                    scale
                } else {
                    1.0
                },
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
            y: screen.y + frame.origin.y + frame.size.height - visible.origin.y - visible.size.height,
        },
        size: visible.size,
    }
}

pub(crate) fn work_area(screen: &Screen) -> Option<CGRect> {
    autoreleasepool(|_| unsafe {
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        let count: usize = msg_send![screens, count];
        for index in 0..count {
            let candidate: *mut AnyObject = msg_send![screens, objectAtIndex: index];
            let description: *mut AnyObject = msg_send![candidate, deviceDescription];
            if dict_i64(description.cast(), "NSScreenNumber") != Some(i64::from(screen.id)) {
                continue;
            }
            let frame: CGRect = msg_send![candidate, frame];
            let visible: CGRect = msg_send![candidate, visibleFrame];
            return Some(visible_bounds(screen, frame, visible));
        }
        None
    })
}

pub(crate) fn screen_index_for_point(x: f64, y: f64) -> Option<usize> {
    screens().iter().position(|s| s.contains(x, y))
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
    let mut buf = [0u8; 4096];
    let len = unsafe { proc_pidpath(pid as libc::c_int, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if len <= 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&buf[..len as usize]).into_owned())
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

pub(crate) fn parent_pid(pid: u32) -> Option<u32> {
    let output = std::process::Command::new("/bin/ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|parent| *parent > 1 && *parent != pid)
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

/// The app bundle a user should drag into System Settings to grant macOS
/// permissions to this process.
#[derive(Clone, Debug)]
pub struct PermissionDragTarget {
    pub name: String,
    pub path: PathBuf,
    pub is_bundle: bool,
    /// One-line explanation specific to this process (installed app vs a dev
    /// build running inside its terminal or editor).
    pub note: String,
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

fn bundle_target(bundle: PathBuf, dev: bool) -> PermissionDragTarget {
    let name = bundle
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("this app")
        .to_string();
    let note = if dev {
        format!(
            "Dev build: macOS attributes Accessibility to {name}, the app running cargo dev. Drag {name} into the Accessibility list (or click + and choose {name}); one grant lasts across Haste rebuilds."
        )
    } else {
        format!(
            "Open System Settings → Privacy & Security → Accessibility and drag {name} into the list. If the list has a + button, click + and drag {name} into the window that opens."
        )
    };
    PermissionDragTarget {
        note,
        name,
        path: bundle,
        is_bundle: true,
    }
}

/// Installed Haste drags its own `.app`. A dev server drags the app bundle TCC
/// holds responsible for it (Compi, Terminal, iTerm, VS Code, ...), so the
/// grant survives rebuilds; a bare binary falls back to the staged executable.
pub fn permission_drag_target() -> Option<PermissionDragTarget> {
    let exe = std::env::current_exe().ok()?;
    if let Some(bundle) = bundle_of_path(&exe) {
        return Some(bundle_target(bundle, false));
    }
    let responsible = responsible_pid();
    if responsible != std::process::id() {
        if let Some(path) = executable_path(responsible) {
            if let Some(bundle) = bundle_of_path(Path::new(&path)) {
                return Some(bundle_target(bundle, true));
            }
        }
    }
    let mut pid = std::process::id();
    for _ in 0..8 {
        let Some(parent) = parent_pid(pid) else {
            break;
        };
        pid = parent;
        let Some(path) = executable_path(pid) else {
            continue;
        };
        if let Some(bundle) = bundle_of_path(Path::new(&path)) {
            return Some(bundle_target(bundle, true));
        }
    }
    Some(PermissionDragTarget {
        note: "Dev build: open System Settings → Privacy & Security → Accessibility and drag this binary in (or drag the terminal app running cargo dev). Re-drag after rebuilding, or run tools/package-macos.sh for a stable Haste.app.".into(),
        name: "Haste (dev)".into(),
        path: exe,
        is_bundle: false,
    })
}

/// PNG bytes for a file's Finder icon (an app bundle shows its app icon).
pub fn permission_icon_png(path: &Path) -> Option<Vec<u8>> {
    let c_path = CString::new(path.to_string_lossy().as_bytes()).ok()?;
    autoreleasepool(|_| unsafe {
        let ns_path: *mut AnyObject =
            msg_send![class!(NSString), stringWithUTF8String: c_path.as_ptr()];
        if ns_path.is_null() {
            return None;
        }
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return None;
        }
        let image: *mut AnyObject = msg_send![workspace, iconForFile: ns_path];
        if image.is_null() {
            return None;
        }
        let tiff: *mut AnyObject = msg_send![image, TIFFRepresentation];
        if tiff.is_null() {
            return None;
        }
        let rep: *mut AnyObject =
            msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
        if rep.is_null() {
            return None;
        }
        let props: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
        let png: *mut AnyObject =
            msg_send![rep, representationUsingType: 4usize, properties: props];
        if png.is_null() {
            return None;
        }
        let len: usize = msg_send![png, length];
        let bytes: *mut std::ffi::c_void = msg_send![png, bytes];
        if bytes.is_null() || len == 0 || len > 8 * 1024 * 1024 {
            return None;
        }
        Some(std::slice::from_raw_parts(bytes.cast::<u8>(), len).to_vec())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
            origin: CGPoint { x: -400.0, y: 1080.0 },
            size: screen.bounds().size,
        };
        let visible = CGRect {
            origin: CGPoint { x: -340.0, y: 1080.0 },
            size: CGSize { width: 1380.0, height: 875.0 },
        };
        let work = visible_bounds(&screen, frame, visible);
        assert_eq!((work.origin.x, work.origin.y), (-340.0, -875.0));
        assert_eq!((work.size.width, work.size.height), (1380.0, 875.0));
    }

    #[test]
    fn app_bundles_are_found_from_nested_executables() {
        let terminal = Path::new(
            "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal",
        );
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
        if pid > 0 {
            if executable_path(pid as u32).is_some_and(|path| path.starts_with(&prefix)) {
                return true;
            }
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
        let ok = unsafe { CFNumberGetValue(self.0 as CFNumberRef, 4, (&mut out as *mut i64).cast()) };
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
        if count < 0 || count > 8192 {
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

fn ax_copy(element: &Ax, attribute: &str) -> Option<Cf> {
    let attr = cf_string(attribute);
    let mut value: CFTypeRef = null();
    let err = unsafe {
        AXUIElementCopyAttributeValue(element.0, attr.as_concrete_TypeRef(), &mut value)
    };
    (err == 0 && !value.is_null()).then(|| Cf(value))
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

pub(crate) fn ax_value(element: &Ax) -> Option<Cf> {
    ax_copy(element, "AXValue")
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

pub(crate) fn ax_help(element: &Ax) -> Option<String> {
    ax_string(element, "AXHelp").filter(|s| !s.is_empty())
}

pub(crate) fn ax_identifier_string(element: &Ax) -> Option<String> {
    ax_identifier(element).filter(|s| !s.is_empty())
}

pub(crate) fn ax_enabled(element: &Ax) -> Option<bool> {
    ax_copy(element, "AXEnabled")?.bool()
}

pub(crate) fn ax_focused(element: &Ax) -> Option<bool> {
    ax_copy(element, "AXFocused")?.bool()
}

pub(crate) fn ax_focused_element(app: &Ax) -> Option<Ax> {
    let value = ax_copy(app, "AXFocusedUIElement")?;
    Ax::from_owned(unsafe { core_foundation_sys::base::CFRetain(value.0) })
}

pub(crate) fn ax_focused_window(app: &Ax) -> Option<Ax> {
    let value = ax_copy(app, "AXFocusedWindow")?;
    Ax::from_owned(unsafe { core_foundation_sys::base::CFRetain(value.0) })
}

pub(crate) fn ax_windows(app: &Ax) -> Vec<Ax> {
    let Some(array) = ax_copy(app, "AXWindows") else {
        return Vec::new();
    };
    array
        .array()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|ptr| {
            Ax::from_owned(unsafe { core_foundation_sys::base::CFRetain(ptr) })
        })
        .collect()
}

pub(crate) fn ax_children(element: &Ax) -> Vec<Ax> {
    let Some(array) = ax_copy(element, "AXChildren") else {
        return Vec::new();
    };
    array
        .array()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|ptr| {
            Ax::from_owned(unsafe { core_foundation_sys::base::CFRetain(ptr) })
        })
        .collect()
}


pub(crate) fn ax_position(element: &Ax) -> Option<(f64, f64)> {
    let value = ax_copy(element, "AXPosition")?;
    let mut point = CGPoint::default();
    let ok = unsafe {
        AXValueGetValue(
            value.0,
            AX_CG_POINT,
            (&mut point as *mut CGPoint).cast(),
        )
    };
    ok.then_some((point.x, point.y))
}

pub(crate) fn ax_size(element: &Ax) -> Option<(f64, f64)> {
    let value = ax_copy(element, "AXSize")?;
    let mut size = CGSize::default();
    let ok = unsafe {
        AXValueGetValue(
            value.0,
            AX_CG_SIZE,
            (&mut size as *mut CGSize).cast(),
        )
    };
    ok.then_some((size.width, size.height))
}

pub(crate) fn ax_selected_range(element: &Ax) -> Option<(usize, usize)> {
    let value = ax_copy(element, "AXSelectedTextRange")?;
    let mut range = CFRange {
        location: 0,
        length: 0,
    };
    let ok = unsafe {
        AXValueGetValue(
            value.0,
            AX_CF_RANGE,
            (&mut range as *mut CFRange).cast(),
        )
    };
    if ok && range.location >= 0 && range.length >= 0 {
        Some((range.location as usize, range.length as usize))
    } else {
        None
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

pub(crate) fn ax_description(element: &Ax) -> Option<String> {
    ax_string(element, "AXDescription")
}

pub(crate) fn ax_identity(element: &Ax) -> Option<u64> {
    let mut hash = Sha256::new();
    hash.update(ax_pid(element).unwrap_or(0).to_le_bytes());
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
    let mut best = None;
    let mut ambiguous = false;
    let mut titled = false;
    for window in ax_windows(app) {
        let Some((x, y)) = ax_position(&window) else {
            continue;
        };
        if (x - info.x).abs() > 4.0 || (y - info.y).abs() > 4.0 {
            continue;
        }
        let Some((width, height)) = ax_size(&window) else {
            continue;
        };
        if (width - info.width).abs() > 4.0 || (height - info.height).abs() > 4.0 {
            continue;
        }
        let matches = !info.title.is_empty() && ax_title(&window).as_ref() == Some(&info.title);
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

pub(crate) fn ax_focused_for_pid(pid: u32) -> Option<Ax> {
    let app = ax_application(pid)?;
    ax_focused_element(&app)
}

/// Focused window title for a process, without requiring Screen Recording.
pub(crate) fn ax_focused_window_title(pid: u32) -> Option<String> {
    let app = ax_application(pid)?;
    let window = ax_focused_window(&app)?;
    ax_title(&window)
}

// ---- Permissions ----------------------------------------------------------

pub fn accessibility_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

pub fn input_monitoring_trusted() -> bool {
    unsafe { CGPreflightListenEventAccess() }
}

pub fn screen_recording_trusted() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

pub fn request_accessibility() -> bool {
    let key = cf_string("AXTrustedCheckOptionPrompt");
    let dict = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::true_value())]);
    unsafe { AXIsProcessTrustedWithOptions(dict.as_concrete_TypeRef().cast()) }
}

pub fn request_input_monitoring() -> bool {
    unsafe { CGRequestListenEventAccess() }
}

pub fn request_screen_recording() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}

pub fn request_permissions() {
    if !accessibility_trusted() {
        let _ = request_accessibility();
    }
}

/// Rows for onboarding, Settings, and `haste doctor`. Accessibility covers
/// global hotkeys and Accessibility control; Input Monitoring is not required
/// when Accessibility is granted. Screen Recording is optional for basic use.
pub fn permissions() -> Vec<(&'static str, bool, &'static str)> {
    vec![
        (
            "Accessibility",
            accessibility_trusted(),
            "System Settings → Privacy & Security → Accessibility",
        ),
        (
            "Screen Recording",
            screen_recording_trusted(),
            "System Settings → Privacy & Security → Screen Recording",
        ),
    ]
}

pub fn open_privacy_pane(anchor: &str) {
    let pane = match anchor {
        "accessibility" => "Privacy_Accessibility",
        "input" => "Privacy_ListenEvent",
        "screen" => "Privacy_ScreenCapture",
        _ => "Privacy_Accessibility",
    };
    // ExtensionKit URL used by macOS 13+ (same one Hex opens).
    let url = format!("x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?{pane}");
    if let Err(error) = crate::auth::open_browser(&url) {
        eprintln!("haste: {}", error.message);
    }
}

/// Trigger the system consent dialog (which registers this app in the list),
/// then open the right Privacy pane.
pub fn request_permission(anchor: &str) {
    match anchor {
        "accessibility" => {
            let _ = request_accessibility();
        }
        "screen" => {
            let _ = request_screen_recording();
        }
        "input" => {
            let _ = request_input_monitoring();
        }
        _ => {}
    }
    open_privacy_pane(anchor);
}


