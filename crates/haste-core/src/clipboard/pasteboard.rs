use super::{Error, Result};
use core_foundation_sys::base::{CFEqual, CFRelease};
use core_foundation_sys::runloop::{
    kCFRunLoopDefaultMode, CFRunLoopCopyCurrentMode, CFRunLoopGetMain,
};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_app_kit::{
    NSPasteboard, NSPasteboardAccessBehavior, NSPasteboardContentsOptions, NSPasteboardItem,
    NSPasteboardItemDataProvider, NSPasteboardType, NSPasteboardTypeString, NSPasteboardWriting,
};
use objc2_foundation::{ns_string, NSArray, NSString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

pub(crate) const PERMISSION: &str =
    "For this editor, allow clipboard access in Haste Settings → Voice on your Mac.";
pub(crate) const UNREAD: &str = "uncertain: no clipboard read observed";
static PASTE: Mutex<()> = Mutex::new(());

type Items = NSArray<ProtocolObject<dyn NSPasteboardWriting>>;

struct OfferedText {
    text: Retained<NSString>,
    supplied: AtomicBool,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[ivars = OfferedText]
    struct HastePasteProvider;

    unsafe impl NSObjectProtocol for HastePasteProvider {}

    unsafe impl NSPasteboardItemDataProvider for HastePasteProvider {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn supply(
            &self,
            _board: Option<&NSPasteboard>,
            item: &NSPasteboardItem,
            kind: &NSPasteboardType,
        ) {
            let offer = self.ivars();
            if item.setString_forType(&offer.text, kind) {
                offer.supplied.store(true, Ordering::Relaxed);
            }
        }
    }
);

impl HastePasteProvider {
    fn offer(item: &NSPasteboardItem, text: Retained<NSString>) -> Option<Retained<Self>> {
        let allocated = Self::alloc().set_ivars(OfferedText {
            text,
            supplied: AtomicBool::new(false),
        });
        let provider: Retained<Self> = unsafe { msg_send![super(allocated), init] };
        let types = NSArray::from_slice(&[unsafe { NSPasteboardTypeString }]);
        item.setDataProvider_forTypes(ProtocolObject::from_ref(&*provider), &types)
            .then_some(provider)
    }
}

// AppKit serves promised data on the main run loop. Use eager text in the
// console runner or while a menu or modal is tracking events.
fn can_serve_reads() -> bool {
    unsafe {
        let mode = CFRunLoopCopyCurrentMode(CFRunLoopGetMain());
        if mode.is_null() {
            return false;
        }
        let ready = CFEqual(mode.cast(), kCFRunLoopDefaultMode.cast()) != 0;
        CFRelease(mode.cast());
        ready
    }
}

fn allowed(board: &NSPasteboard) -> bool {
    !objc2::available!(macos = 15.4)
        || board.accessBehavior() == NSPasteboardAccessBehavior::AlwaysAllow
}

/// Observe the preference without reading anything on the clipboard.
pub fn pasteboard_allowed() -> bool {
    autoreleasepool(|_| allowed(&NSPasteboard::generalPasteboard()))
}

/// Called only by the explicit Settings action. A one-time allowance is not
/// enough: dictation must never put up a pasteboard access alert.
pub fn request_pasteboard_access() -> bool {
    autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        if !allowed(&board) {
            let _ = board.dataForType(unsafe { NSPasteboardTypeString });
        }
        allowed(&board)
    })
}

fn restorable(kind: &str) -> bool {
    // Materializing a file promise can itself write a file. A copied secret
    // must not outlive its owner's automatic expiration, either.
    !kind.starts_with("com.apple.pasteboard.promised-")
        && !matches!(
            kind,
            "com.apple.NSFilePromiseItemMetaData"
                | "NSFilesPromisePboardType"
                | "org.nspasteboard.ConcealedType"
                | "org.nspasteboard.TransientType"
        )
}

fn snapshot(board: &NSPasteboard) -> Option<Retained<Items>> {
    let items = board.pasteboardItems()?;
    let mut copies = Vec::with_capacity(items.count());
    for item in items.iter() {
        let types = item.types();
        if types.count() == 0 || types.iter().any(|kind| !restorable(&kind.to_string())) {
            return None;
        }
        // A pasteboard-owned item can't be reused after clearing the board.
        // Preserve item boundaries, type order and the original binary data.
        let copy = NSPasteboardItem::new();
        for kind in types.iter() {
            let data = item.dataForType(&kind)?;
            if !copy.setData_forType(&data, &kind) {
                return None;
            }
        }
        copies.push(ProtocolObject::from_retained(copy));
    }
    Some(NSArray::from_retained_slice(&copies))
}

struct Restore<'a> {
    board: &'a NSPasteboard,
    saved: Retained<Items>,
    generation: Option<isize>,
}

impl Restore<'_> {
    fn unchanged(&self) -> bool {
        self.generation == Some(self.board.changeCount())
    }

    fn restore(&mut self) -> bool {
        let Some(generation) = self.generation.take() else {
            return true;
        };
        if self.board.changeCount() != generation {
            return true; // A newer copy wins, even if its text is identical.
        }
        let cleared = self
            .board
            .prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
        self.saved.count() == 0
            || self.board.changeCount() != cleared
            || self.board.writeObjects(&self.saved)
    }
}

impl Drop for Restore<'_> {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Keep the transcript available until the caller has verified the paste.
/// The caller checks ownership again immediately before pressing Paste.
pub(crate) fn with_pasteboard(
    text: &str,
    before_stage: impl FnOnce() -> Result<()>,
    paste: impl FnOnce(&dyn Fn() -> bool, Option<&AtomicBool>) -> Result<()>,
) -> Result<()> {
    let _guard = PASTE
        .try_lock()
        .map_err(|_| Error::new("Another paste is in progress"))?;
    autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        if !allowed(&board) {
            return Err(Error::new(PERMISSION));
        }
        let initial = board.changeCount();
        let saved = snapshot(&board).ok_or_else(|| {
            Error::new("Cannot safely preserve this clipboard. Copy plain text and try again.")
        })?;
        let failed = || Error::new("The clipboard changed or could not be prepared for dictation");
        let ticket = NSString::from_str(&getrandom::u64().map_err(|_| failed())?.to_string());
        let item = NSPasteboardItem::new();
        let transient = ns_string!("org.nspasteboard.TransientType");
        let concealed = ns_string!("org.nspasteboard.ConcealedType");
        let text = NSString::from_str(text);
        let provider = if can_serve_reads() {
            Some(HastePasteProvider::offer(&item, text).ok_or_else(failed)?)
        } else {
            if !item.setString_forType(&text, unsafe { NSPasteboardTypeString }) {
                return Err(failed());
            }
            None
        };
        if !item.setString_forType(&ticket, transient)
            || !item.setString_forType(ns_string!(""), concealed)
        {
            return Err(failed());
        }
        let items = Items::from_retained_slice(&[ProtocolObject::from_retained(item)]);
        before_stage()?;
        if board.changeCount() != initial {
            return Err(failed());
        }
        let generation =
            board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
        let mut restore = Restore {
            board: &board,
            saved,
            generation: Some(generation),
        };
        if !restore.unchanged() || !board.writeObjects(&items) {
            return Err(failed());
        }
        // Never adopt a racing writer's change count as our own.
        let written = board.changeCount();
        if !allowed(&board) || board.stringForType(transient).as_deref() != Some(&*ticket) {
            return Err(failed());
        }
        restore.generation = Some(written);
        let supplied = provider.as_ref().map(|p| &p.ivars().supplied);
        let result = paste(&|| restore.unchanged(), supplied);
        if !restore.restore() {
            return Err(Error::with_fix(
                "uncertain: could not restore the clipboard",
                "Check your clipboard too",
            ));
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checking_clipboard_ownership_does_not_count_as_reading_the_draft() {
        autoreleasepool(|_| {
            let item = NSPasteboardItem::new();
            let provider = HastePasteProvider::offer(&item, NSString::from_str("a𐐀b")).unwrap();
            let marker = ns_string!("org.nspasteboard.TransientType");
            assert!(item.setString_forType(ns_string!("ticket"), marker));
            assert_eq!(item.stringForType(marker).unwrap().to_string(), "ticket");
            assert!(!provider.ivars().supplied.load(Ordering::Relaxed));
            let text = item
                .stringForType(unsafe { NSPasteboardTypeString })
                .unwrap();
            assert_eq!(text.to_string(), "a𐐀b");
            assert!(provider.ivars().supplied.load(Ordering::Relaxed));
        });
    }

    #[test]
    fn restore_preserves_binary_flavors_and_never_replaces_a_new_copy() {
        use objc2_foundation::NSData;

        // Private pasteboard: never touch the user's clipboard or permissions.
        autoreleasepool(|_| {
            let board = NSPasteboard::pasteboardWithUniqueName();
            let plain = unsafe { NSPasteboardTypeString };
            let custom = ns_string!("org.example.haste-test");
            let data = NSData::with_bytes(&[0xff, 0x00, 0x01]);
            let first = NSPasteboardItem::new();
            let second = NSPasteboardItem::new();
            assert!(first.setString_forType(ns_string!("first"), plain));
            assert!(first.setData_forType(&data, custom));
            assert!(second.setString_forType(ns_string!("second"), plain));
            let items = Items::from_retained_slice(&[
                ProtocolObject::from_retained(first),
                ProtocolObject::from_retained(second),
            ]);
            board.clearContents();
            assert!(board.writeObjects(&items));

            let saved = snapshot(&board).unwrap();
            board.clearContents();
            assert!(board.setString_forType(ns_string!("draft"), plain));
            let mut guard = Restore {
                board: &board,
                saved,
                generation: Some(board.changeCount()),
            };
            assert!(guard.restore());
            let restored = board.pasteboardItems().unwrap();
            assert_eq!(restored.count(), 2);
            let first = restored.objectAtIndex(0);
            assert_eq!(first.stringForType(plain).unwrap().to_string(), "first");
            assert_eq!(first.dataForType(custom).unwrap(), data);
            let second = restored.objectAtIndex(1);
            assert_eq!(second.stringForType(plain).unwrap().to_string(), "second");

            let saved = snapshot(&board).unwrap();
            board.clearContents();
            assert!(board.setString_forType(ns_string!("draft"), plain));
            let guard = Restore {
                board: &board,
                saved,
                generation: Some(board.changeCount()),
            };
            board.clearContents();
            assert!(board.setString_forType(ns_string!("draft"), plain));
            assert!(!guard.unchanged());
            drop(guard);
            assert_eq!(board.stringForType(plain).unwrap().to_string(), "draft");
            let _: () = unsafe { objc2::msg_send![&*board, releaseGlobally] };
        });
    }

    #[test]
    fn file_promises_and_expiring_secrets_are_not_materialized() {
        for kind in [
            "com.apple.pasteboard.promised-file-url",
            "com.apple.NSFilePromiseItemMetaData",
            "org.nspasteboard.ConcealedType",
            "org.nspasteboard.TransientType",
        ] {
            assert!(!restorable(kind));
        }
        for kind in [
            "public.file-url",
            "public.rtf",
            "public.png",
            "public.utf8-plain-text",
        ] {
            assert!(restorable(kind));
        }
    }
}
