//! Chromium's scripting dictionary, addressed by process and session IDs only.
//! Nothing here asks Launch Services to open an application or resolves a name.
use super::{Browser, Error, Result};
use crate::platform::macos;
use core_foundation::{
    base::{CFType, TCFType},
    dictionary::CFDictionary,
    number::CFNumber,
    string::CFString,
};
use core_foundation_sys::{base::CFTypeRef, dictionary::CFDictionaryRef, string::CFStringRef};
use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::NSString;
use std::ptr;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

// A bundle identifier and matching process name alone are trivial to imitate.
#[link(name = "Security", kind = "framework")]
extern "C" {
    static kSecGuestAttributePid: CFStringRef;
    fn SecCodeCopyGuestWithAttributes(
        host: CFTypeRef,
        attributes: CFDictionaryRef,
        flags: u32,
        guest: *mut CFTypeRef,
    ) -> i32;
    fn SecRequirementCreateWithString(text: CFStringRef, flags: u32, out: *mut CFTypeRef) -> i32;
    fn SecCodeCheckValidity(code: CFTypeRef, flags: u32, requirement: CFTypeRef) -> i32;
}

fn signed(pid: i32, bundle: &str, team: &str) -> bool {
    let requirement = CFString::new(&format!(
        "anchor apple generic and identifier \"{bundle}\" and certificate leaf[subject.OU] = \"{team}\""
    ));
    // SAFETY: both successful Copy/Create calls return owned CF references.
    unsafe {
        let key = CFString::wrap_under_get_rule(kSecGuestAttributePid);
        let attributes = CFDictionary::from_CFType_pairs(&[(key, CFNumber::from(pid))]);
        let mut guest = ptr::null();
        let status = SecCodeCopyGuestWithAttributes(
            ptr::null(),
            attributes.as_concrete_TypeRef(),
            0,
            &mut guest,
        );
        if status != 0 {
            return false;
        }
        let guest = CFType::wrap_under_create_rule(guest);
        let mut rule = ptr::null();
        if SecRequirementCreateWithString(requirement.as_concrete_TypeRef(), 0, &mut rule) != 0 {
            return false;
        }
        let rule = CFType::wrap_under_create_rule(rule);
        SecCodeCheckValidity(guest.as_CFTypeRef(), 0, rule.as_CFTypeRef()) == 0
    }
}

// AEDataModel.h specifies two-byte packing and a descriptor-owned handle.
#[repr(C, packed(2))]
struct AEDesc {
    kind: u32,
    handle: *mut libc::c_void,
}

#[link(name = "CoreServices", kind = "framework")]
extern "C" {
    fn AECreateDesc(
        kind: u32,
        data: *const libc::c_void,
        size: libc::c_long,
        out: *mut AEDesc,
    ) -> i16;
    fn AEDisposeDesc(desc: *mut AEDesc) -> i16;
    fn AEDeterminePermissionToAutomateTarget(
        target: *const AEDesc,
        event_class: u32,
        event_id: u32,
        ask: u8,
    ) -> i32;
}

type Code = &'static [u8; 4];
fn code(bytes: Code) -> u32 {
    u32::from_be_bytes(*bytes)
}

pub(super) struct Session<'a> {
    app: Retained<AnyObject>,
    pub pid: i32,
    browser: Browser,
    stop: watch::Receiver<()>,
    cancel: Option<&'a CancellationToken>,
    deadline: Instant,
}

impl<'a> Session<'a> {
    pub fn open(
        browser: Browser,
        stop: watch::Receiver<()>,
        cancel: Option<&'a CancellationToken>,
        prompt: bool,
    ) -> Result<Self> {
        browser.check_access(&crate::storage::Settings::load())?;
        let (bundle, team) = match browser {
            Browser::Brave => ("com.brave.Browser", "KL8N8XSYF4"),
            Browser::Chrome => ("com.google.Chrome", "EQHXZ8M8AV"),
        };
        let identity = NSString::from_str(bundle);
        // SAFETY: NSRunningApplication returns an NSArray of running applications.
        // Retain the exact instance to detect termination even if a PID is reused.
        let (app, pid) = unsafe {
            let apps: Retained<AnyObject> = msg_send![class!(NSRunningApplication),
                runningApplicationsWithBundleIdentifier: &*identity];
            let count: usize = msg_send![&*apps, count];
            match count {
                0 => return Err(failure(browser, -600)),
                1 => (),
                _ => {
                    return Err(Error::new(
                        "ambiguous: Multiple copies of this browser are running.",
                    ))
                }
            }
            let app: Retained<AnyObject> = msg_send![&*apps, objectAtIndex: 0usize];
            let actual: Option<Retained<NSString>> = msg_send![&*app, bundleIdentifier];
            let pid: i32 = msg_send![&*app, processIdentifier];
            if actual.as_deref() != Some(&*identity) || pid <= 0 || !signed(pid, bundle, team) {
                return Err(Error::new(
                    "blocked: Cannot verify the running browser's identity.",
                ));
            }
            (app, pid)
        };
        let session = Self {
            app,
            pid,
            browser,
            stop,
            cancel,
            deadline: Instant::now() + Duration::from_secs(7),
        };
        session.check()?;
        // SAFETY: the PID is copied into a typeKernelProcessID descriptor. The
        // permission check is read-only unless explicitly requested in Settings.
        let status = unsafe {
            let mut target = AEDesc {
                kind: 0,
                handle: ptr::null_mut(),
            };
            let status = AECreateDesc(
                code(b"kpid"),
                ptr::addr_of!(pid).cast(),
                size_of::<i32>() as libc::c_long,
                &mut target,
            );
            if status != 0 {
                return Err(failure(browser, status.into()));
            }
            let wildcard = code(b"****");
            let status =
                AEDeterminePermissionToAutomateTarget(&target, wildcard, wildcard, prompt.into());
            AEDisposeDesc(&mut target);
            status
        };
        if status != 0 {
            return Err(failure(browser, status as isize));
        }
        session.check_access()?;
        Ok(session)
    }

    fn check(&self) -> Result<()> {
        if !matches!(self.stop.has_changed(), Ok(false))
            || self.cancel.is_some_and(CancellationToken::is_cancelled)
        {
            return Err(Error::new("blocked: Browser request cancelled."));
        }
        let terminated: bool = unsafe { msg_send![&*self.app, isTerminated] };
        if terminated {
            return Err(failure(self.browser, -600));
        }
        Ok(())
    }

    pub fn check_access(&self) -> Result<()> {
        self.browser
            .check_access(&crate::storage::Settings::load())?;
        self.check()
    }

    pub fn in_front(&self) -> bool {
        macos::frontmost_pid() == Some(self.pid as u32)
    }

    pub fn get(&self, object: Object, property: Code) -> Result<Descriptor> {
        let direct = object.descriptor()?.property(property)?;
        self.send(b"core", b"getd", direct, None)?.value()
    }

    pub fn select(&self, window: i32, id: i32) -> Result<()> {
        // Pass a tab specifier, never a mutable strip position or window index.
        let direct = Object::Window(window).descriptor()?.property(b"acTa")?;
        let tab = Object::Tab(window, id).descriptor()?;
        self.send(b"core", b"setd", direct, Some((b"data", tab)))?;
        Ok(())
    }

    pub fn command(&self, tab: Object, command: Code) -> Result<()> {
        self.send(b"CrSu", command, tab.descriptor()?, None)?;
        Ok(())
    }

    pub fn script(&self, tab: Object, script: &str) -> Result<String> {
        let argument = Descriptor::string(script);
        let reply = self.send(
            b"CrSu",
            b"ExJa",
            tab.descriptor()?,
            Some((b"JvSc", argument)),
        )?;
        reply
            .value()
            .and_then(|value| value.text())
            .map_err(|_| uncertain())
    }

    fn send(
        &self,
        class: Code,
        action: Code,
        direct: Descriptor,
        arg: Option<(Code, Descriptor)>,
    ) -> Result<Descriptor> {
        // SAFETY: these are NSAppleEventDescriptor objects. The NSError and
        // reply's error string can contain page data; read only numeric codes.
        unsafe {
            let descriptor = class!(NSAppleEventDescriptor);
            let address: Retained<AnyObject> =
                msg_send![descriptor, descriptorWithProcessIdentifier: self.pid];
            let event: Retained<AnyObject> = msg_send![descriptor, appleEventWithEventClass: code(class),
                eventID: code(action), targetDescriptor: &*address, returnID: -1i16, transactionID: 0i32];
            let _: () =
                msg_send![&*event, setParamDescriptor: &*direct.0, forKeyword: code(b"----")];
            if let Some((key, value)) = arg {
                let _: () =
                    msg_send![&*event, setParamDescriptor: &*value.0, forKeyword: code(key)];
            }
            let reading = action == b"getd";
            if reading {
                self.check()?;
            } else {
                self.check_access()?;
            }
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(failure(self.browser, -1712));
            }
            // Wait for reply, never interact, don't record the event (it can
            // carry a private message), and don't prompt for Automation access.
            const OPTIONS: usize = 0x03 | 0x10 | 0x1000 | 0x20000;
            let mut error: *mut AnyObject = ptr::null_mut();
            let reply: Option<Retained<AnyObject>> = msg_send![&*event, sendEventWithOptions: OPTIONS,
                timeout: remaining.as_secs_f64().min(3.0), error: ptr::addr_of_mut!(error)];
            let Some(reply) = reply else {
                if !reading {
                    return Err(uncertain());
                }
                let status = if error.is_null() {
                    0
                } else {
                    msg_send![error, code]
                };
                return Err(failure(self.browser, status));
            };
            let number: Option<Retained<AnyObject>> =
                msg_send![&*reply, paramDescriptorForKeyword: code(b"errn")];
            if let Some(number) = number {
                let status: i32 = msg_send![&*number, int32Value];
                if status != 0 {
                    if action == b"ExJa" && status == 12 {
                        return Err(Error::new(format!(
                            "denied: In {}, choose View → Developer → Allow JavaScript from Apple Events to use website commands.",
                            self.browser.name()
                        )));
                    }
                    if action == b"ExJa" && status == 13 {
                        return Err(Error::new(
                            "denied: The browser's developer tools policy blocks website commands.",
                        ));
                    }
                    return Err(if reading {
                        failure(self.browser, status as isize)
                    } else {
                        uncertain()
                    });
                }
            }
            Ok(Descriptor(reply))
        }
    }
}

pub(super) fn uncertain() -> Error {
    Error::new("uncertain: Could not verify the browser action. Check the tab before trying again.")
}

fn failure(browser: Browser, status: isize) -> Error {
    let name = browser.name();
    Error::new(match status {
        -1744 => format!("denied: Choose {name} in Haste Settings → Devices → Browser and click Connect."),
        -1743 | -1742 => format!(
            "denied: Allow Haste to control {name} in Mac System Settings → Privacy & Security → Automation."
        ),
        -600 | -609 => format!("unavailable: Open {name} on the Mac first."),
        -1712 => format!("timeout: {name} did not respond in time."),
        -1728 | -1730 => "stale: The browser window or tab changed.".into(),
        _ => format!("unavailable: Cannot read {name} (Apple event {status})."),
    })
}

fn invalid() -> Error {
    Error::new("stale: Cannot verify browser tab information.")
}

#[derive(Clone, Copy)]
pub(super) enum Object {
    Windows,
    Window(i32),
    Tabs(i32),
    Tab(i32, i32),
}

impl Object {
    fn descriptor(self) -> Result<Descriptor> {
        let root = Descriptor(unsafe { msg_send![class!(NSAppleEventDescriptor), nullDescriptor] });
        let window = match self {
            Self::Windows => return root.elements(b"cwin", None),
            Self::Window(id) | Self::Tabs(id) | Self::Tab(id, _) => {
                root.elements(b"cwin", Some(id))?
            }
        };
        match self {
            Self::Tabs(_) => window.elements(b"CrTb", None),
            Self::Tab(_, id) => window.elements(b"CrTb", Some(id)),
            _ => Ok(window),
        }
    }
}

pub(super) struct Descriptor(Retained<AnyObject>);

impl Descriptor {
    fn string(text: &str) -> Self {
        let text = NSString::from_str(text);
        Self(unsafe { msg_send![class!(NSAppleEventDescriptor), descriptorWithString: &*text] })
    }

    fn elements(&self, kind: Code, id: Option<i32>) -> Result<Self> {
        if let Some(id) = id {
            // Chromium's unique IDs are decimal NSStrings, not numeric indices.
            return self.specifier(kind, b"ID  ", Self::string(&id.to_string()));
        }
        let all = code(b"all ");
        let bytes: *const libc::c_void = ptr::addr_of!(all).cast();
        let key: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(NSAppleEventDescriptor), descriptorWithDescriptorType: code(b"abso"),
                bytes: bytes, length: size_of::<u32>()]
        };
        self.specifier(kind, b"indx", Self(key.ok_or_else(invalid)?))
    }

    fn property(&self, property: Code) -> Result<Self> {
        let key = unsafe {
            msg_send![class!(NSAppleEventDescriptor), descriptorWithTypeCode: code(property)]
        };
        self.specifier(b"prop", b"prop", Self(key))
    }

    fn specifier(&self, kind: Code, form: Code, key: Self) -> Result<Self> {
        unsafe {
            let descriptor = class!(NSAppleEventDescriptor);
            let record: Retained<AnyObject> = msg_send![descriptor, recordDescriptor];
            let want: Retained<AnyObject> =
                msg_send![descriptor, descriptorWithTypeCode: code(kind)];
            let form: Retained<AnyObject> =
                msg_send![descriptor, descriptorWithEnumCode: code(form)];
            for (field, value) in [
                (b"want", &*want),
                (b"form", &*form),
                (b"seld", &*key.0),
                (b"from", &*self.0),
            ] {
                let _: () = msg_send![&*record, setDescriptor: value, forKeyword: code(field)];
            }
            let object: Option<Retained<AnyObject>> =
                msg_send![&*record, coerceToDescriptorType: code(b"obj ")];
            object.map(Self).ok_or_else(invalid)
        }
    }

    fn value(&self) -> Result<Self> {
        let value: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*self.0, paramDescriptorForKeyword: code(b"----")] };
        value.map(Self).ok_or_else(invalid)
    }

    fn kind(&self) -> [u8; 4] {
        let kind: u32 = unsafe { msg_send![&*self.0, descriptorType] };
        kind.to_be_bytes()
    }

    pub fn boolean(&self) -> Result<bool> {
        if !matches!(&self.kind(), b"bool" | b"true" | b"fals") {
            return Err(invalid());
        }
        let flag: u8 = unsafe { msg_send![&*self.0, booleanValue] };
        Ok(flag != 0)
    }

    pub fn text(&self) -> Result<String> {
        // Don't coerce a missing-value sentinel or arbitrary object to text.
        if !matches!(&self.kind(), b"utxt" | b"utf8" | b"ut16" | b"TEXT") {
            return Err(invalid());
        }
        let value: Option<Retained<NSString>> = unsafe { msg_send![&*self.0, stringValue] };
        let value = value.ok_or_else(invalid)?;
        if value.len_utf16() > 1024 * 1024 {
            return Err(invalid());
        }
        Ok(value.to_string())
    }

    pub fn id(&self) -> Result<i32> {
        let id: i32 = match &self.kind() {
            b"long" | b"shor" | b"comp" => unsafe { msg_send![&*self.0, int32Value] },
            _ => self.text()?.parse().map_err(|_| invalid())?,
        };
        (id > 0).then_some(id).ok_or_else(invalid)
    }

    pub fn list<T>(&self, read: fn(&Self) -> Result<T>) -> Result<Vec<T>> {
        if &self.kind() != b"list" {
            return Err(invalid());
        }
        let count: isize = unsafe { msg_send![&*self.0, numberOfItems] };
        (1..=count)
            .map(|i| {
                let value: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&*self.0, descriptorAtIndex: i] };
                read(&Self(value.ok_or_else(invalid)?))
            })
            .collect()
    }
}
