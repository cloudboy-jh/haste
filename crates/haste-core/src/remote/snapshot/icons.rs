use super::{App, Running};
use base64::{engine::general_purpose::STANDARD, Engine};
use objc2::{
    class, msg_send,
    rc::{autoreleasepool, Allocated, Retained},
    runtime::AnyObject,
};
use objc2_foundation::{ns_string, NSPoint, NSRect, NSSize};

const MAX_ICONS: usize = 8;
const MAX_PNG: usize = 42 * 1024;
const SIDE: isize = 96;

// Only the Mac's filtered inventory supplies candidates. The caller rechecks
// the lock and exclusions after this batch, before sending any of its bytes.
pub(in crate::remote) fn icons(apps: &[App], known: &[u32]) -> Vec<(u32, String)> {
    let mut missing = apps
        .iter()
        .filter(|app| !known.contains(&app.pid))
        .peekable();
    if missing.peek().is_none() {
        return Vec::new();
    }
    let Ok(settings) = super::settings() else {
        return Vec::new();
    };
    missing
        .filter_map(|app| {
            app_icon(app.pid, &app.name, &settings.excluded_apps, |png| {
                (app.pid, STANDARD.encode(png))
            })
        })
        .take(MAX_ICONS)
        .collect()
}

fn matches_app(pid: u32, name: &str, live: &Running) -> bool {
    live.allowed && live.pid == pid && live.name == name
}

// Consume the PNG inside the autorelease pool: the phone encodes directly
// from NSData, while the desktop keeps a single owned copy of the bytes.
pub(crate) fn app_icon<T>(
    pid: u32,
    name: &str,
    excluded: &[String],
    encode: impl FnOnce(&[u8]) -> T,
) -> Option<T> {
    let native_pid = libc::pid_t::try_from(pid).ok()?;
    if native_pid <= 0 || pid == std::process::id() {
        return None;
    }
    autoreleasepool(|_| unsafe {
        let process: *mut AnyObject = msg_send![
            class!(NSRunningApplication),
            runningApplicationWithProcessIdentifier: native_pid
        ];
        if process.is_null() {
            return None;
        }
        let policy: isize = msg_send![process, activationPolicy];
        if policy != 0 {
            return None;
        }
        let live = Running::from_application(process, excluded)?;
        if !matches_app(pid, name, &live) {
            return None;
        }
        let icon: *mut AnyObject = msg_send![process, icon];
        if icon.is_null() {
            return None;
        }
        // NSImage can cache while drawing; never draw the shared instance.
        let image: Retained<AnyObject> = msg_send![icon, copy];
        render(&image, encode)
    })
}

// Fixed bundle icons without enumerating running applications.
pub(crate) fn bundle_icon(bundle: &str) -> Option<Vec<u8>> {
    autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let id = objc2_foundation::NSString::from_str(bundle);
        let url: *mut AnyObject = msg_send![workspace, URLForApplicationWithBundleIdentifier:&*id];
        if url.is_null() {
            return None;
        }
        let path: *mut AnyObject = msg_send![url, path];
        if path.is_null() {
            return None;
        }
        let icon: *mut AnyObject = msg_send![workspace,iconForFile:path];
        if icon.is_null() {
            return None;
        }
        let image: Retained<AnyObject> = msg_send![icon, copy];
        render(&image, <[u8]>::to_vec)
    })
}

// The caller owns a private NSImage and an autorelease pool. Use a fixed
// RGBA bitmap rather than lockFocus, whose scale depends on the display.
unsafe fn render<T>(image: &AnyObject, encode: impl FnOnce(&[u8]) -> T) -> Option<T> {
    let alloc: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
    let bitmap: Option<Retained<AnyObject>> = msg_send![
        alloc,
        initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
        pixelsWide: SIDE,
        pixelsHigh: SIDE,
        bitsPerSample: 8isize,
        samplesPerPixel: 4isize,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: ns_string!("NSDeviceRGBColorSpace"),
        bytesPerRow: SIDE * 4,
        bitsPerPixel: 32isize
    ];
    let bitmap = bitmap?;
    let pixels: *mut u8 = msg_send![&*bitmap, bitmapData];
    if pixels.is_null() {
        return None;
    }
    pixels.write_bytes(0, (SIDE * SIDE * 4) as usize);
    let graphics = class!(NSGraphicsContext);
    let context: *mut AnyObject = msg_send![graphics, graphicsContextWithBitmapImageRep: &*bitmap];
    if context.is_null() {
        return None;
    }
    let origin = NSPoint::new(0.0, 0.0);
    let target = NSRect::new(origin, NSSize::new(SIDE as f64, SIDE as f64));
    let source = NSRect::new(origin, NSSize::new(0.0, 0.0)); // NSZeroRect: whole image
    let _: () = msg_send![context, setImageInterpolation: 3usize]; // NSImageInterpolationHigh
    let _: () = msg_send![graphics, saveGraphicsState];
    let _: () = msg_send![graphics, setCurrentContext: context];
    let _: () = msg_send![
        image,
        drawInRect: target,
        fromRect: source,
        operation: 1usize, // NSCompositingOperationCopy
        fraction: 1.0f64
    ];
    let _: () = msg_send![graphics, restoreGraphicsState];

    let properties: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
    let data: *mut AnyObject = msg_send![
        &*bitmap,
        representationUsingType: 4usize, // NSBitmapImageFileTypePNG
        properties: properties
    ];
    if data.is_null() {
        return None;
    }
    let len: usize = msg_send![data, length];
    if !(1..=MAX_PNG).contains(&len) {
        return None;
    }
    // The immutable NSData remains alive in the pool through the encode.
    let bytes: *const libc::c_void = msg_send![data, bytes];
    Some(encode(std::slice::from_raw_parts(bytes.cast::<u8>(), len)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_replaced_or_newly_excluded_app() {
        let live = |pid, name: &str, excluded: &[String]| {
            Running::new(pid, name.into(), Some("com.example.editor"), excluded)
        };
        assert!(matches_app(73, "Editor", &live(73, "Editor", &[])));
        assert!(!matches_app(73, "Editor", &live(74, "Editor", &[])));
        assert!(!matches_app(73, "Editor", &live(73, "editor", &[])));
        assert!(!matches_app(
            73,
            "Editor",
            &live(73, "Editor", &["com.example.editor".into()])
        ));
    }
}
