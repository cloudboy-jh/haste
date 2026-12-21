use super::*;
use objc2::{class, msg_send, rc::autoreleasepool, runtime::AnyObject};
use std::ptr;

pub(super) static PLAYERS: &[Player] = &[
    Player {
        label: "Spotify",
        aliases: &[],
        ids: &["com.spotify.client"],
    },
    Player {
        label: "Apple Music",
        aliases: &["Music", "AppleMusic"],
        ids: &["com.apple.Music"],
    },
];

fn code(bytes: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*bytes)
}

struct Running {
    app: *mut AnyObject,
    pid: i32,
    player: &'static Player,
}

impl Running {
    // All ObjC objects stay in playback's autorelease pool. The lookup only
    // returns running instances of the exact bundle ID; never launch by name.
    unsafe fn lookup(player: &'static Player) -> Result<Option<Self>> {
        let id = std::ffi::CString::new(player.ids[0]).expect("constant bundle identifier");
        let bundle: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String: id.as_ptr()];
        let apps: *mut AnyObject = msg_send![class!(NSRunningApplication),
            runningApplicationsWithBundleIdentifier: bundle];
        let count: usize = msg_send![apps, count];
        match count {
            0 => Ok(None),
            1 => {
                let app: *mut AnyObject = msg_send![apps, objectAtIndex: 0usize];
                let pid: i32 = msg_send![app, processIdentifier];
                Ok(Some(Self { app, pid, player }))
            }
            _ => Err(Error::new("Multiple copies of the player are running.")),
        }
    }

    unsafe fn send(&self, command: Option<Media>) -> Result<*mut AnyObject> {
        let spotify = self.player.label == "Spotify";
        let suffix = if spotify {
            "/Spotify.app/Contents/MacOS/Spotify"
        } else {
            "/Music.app/Contents/MacOS/Music"
        };
        let terminated: bool = msg_send![self.app, isTerminated];
        if terminated
            || self.pid <= 0
            || !crate::platform::macos::executable_path(self.pid as u32)
                .is_some_and(|p| p.ends_with(suffix))
        {
            return Err(Error::new("Cannot verify the running player."));
        }
        let class = match command {
            None => b"core",
            Some(_) if spotify => b"spfy",
            Some(_) => b"hook",
        };
        let action = match command {
            None => b"getd",
            Some(Media::Play) => b"Play",
            Some(Media::Pause) => b"Paus",
            Some(Media::Next) => b"Next",
            Some(Media::Previous) => b"Prev",
            _ => unreachable!(),
        };
        let descriptor = class!(NSAppleEventDescriptor);
        let address: *mut AnyObject =
            msg_send![descriptor, descriptorWithProcessIdentifier: self.pid];
        let event: *mut AnyObject = msg_send![descriptor, appleEventWithEventClass: code(class)
            eventID: code(action) targetDescriptor: address returnID: -1i16 transactionID: 0i32];
        if command.is_none() {
            // core/getd direct object: property 'pPlS' of the application.
            let record: *mut AnyObject = msg_send![descriptor, recordDescriptor];
            let prop: *mut AnyObject = msg_send![descriptor, descriptorWithTypeCode: code(b"prop")];
            let form: *mut AnyObject = msg_send![descriptor, descriptorWithEnumCode: code(b"prop")];
            let key: *mut AnyObject = msg_send![descriptor, descriptorWithTypeCode: code(b"pPlS")];
            let root: *mut AnyObject = msg_send![descriptor, nullDescriptor];
            for (field, value) in [
                (b"want", prop),
                (b"form", form),
                (b"seld", key),
                (b"from", root),
            ] {
                let _: () = msg_send![record, setDescriptor: value forKeyword: code(field)];
            }
            let object: *mut AnyObject = msg_send![record, coerceToDescriptorType: code(b"obj ")];
            if object.is_null() {
                return Err(Error::new("Cannot request player state."));
            }
            let _: () = msg_send![event, setParamDescriptor: object forKeyword: code(b"----")];
        }
        // kAEWaitReply | kAENeverInteract, without kAECanSwitchLayer.
        let reply: *mut AnyObject = msg_send![event, sendEventWithOptions: 0x13usize
            timeout: 3.0f64 error: ptr::null_mut::<*mut AnyObject>()];
        if !reply.is_null() {
            let error: *mut AnyObject = msg_send![reply, paramDescriptorForKeyword: code(b"errn")];
            let number: i32 = if error.is_null() {
                0
            } else {
                msg_send![error, int32Value]
            };
            if number == 0 {
                return Ok(reply);
            }
        }
        Err(Error::new(format!(
            "Cannot control {}. Check Automation permission.",
            self.player.label
        )))
    }

    unsafe fn playing(&self) -> Result<bool> {
        let reply = self.send(None)?;
        let state: *mut AnyObject = msg_send![reply, paramDescriptorForKeyword: code(b"----")];
        if state.is_null() {
            return Err(Error::new("Cannot determine player state."));
        }
        let value: u32 = msg_send![state, enumCodeValue];
        match &value.to_be_bytes() {
            b"kPSP" => Ok(true),
            b"kPSp" | b"kPSS" | b"kPSF" | b"kPSR" => Ok(false),
            _ => Err(Error::new("Unrecognized player state.")),
        }
    }
}

pub(super) fn playback(
    command: Media,
    target: Option<&Player>,
    settings: &Settings,
) -> Result<String> {
    autoreleasepool(|_| unsafe {
        let running = select(PLAYERS.iter().filter_map(|player| {
            if target.is_some_and(|p| !ptr::eq(p, player)) || !player.allowed(settings) {
                return None;
            }
            Running::lookup(player)
                .and_then(|app| {
                    if let Some(app) = app {
                        if target.is_some() || app.playing()? {
                            return Ok(Some(app));
                        }
                    }
                    Ok(None)
                })
                .transpose()
        }))?;
        running.send(Some(command))?;
        Ok(format!(
            "Playback command sent to {}.",
            running.player.label
        ))
    })
}

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const libc::c_void,
        size: *mut u32,
        data: *mut libc::c_void,
    ) -> i32;
    fn AudioObjectSetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const libc::c_void,
        size: u32,
        data: *const libc::c_void,
    ) -> i32;
}

// The only properties used here are AudioObjectID, UInt32 and Float32.
fn read(object: u32, address: &Address) -> Result<u32> {
    let mut bits = 0u32;
    let mut size = 4;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            address,
            0,
            ptr::null(),
            &mut size,
            ptr::addr_of_mut!(bits).cast(),
        )
    };
    if status != 0 || size != 4 {
        return Err(Error::new("Cannot read the default output device."));
    }
    Ok(bits)
}

pub(super) fn output(command: Media) -> Result<String> {
    // kAudioObjectSystemObject / kAudioHardwarePropertyDefaultOutputDevice.
    let device = read(
        1,
        &Address {
            selector: code(b"dOut"),
            scope: code(b"glob"),
            element: 0,
        },
    )?;
    let mute = matches!(command, Media::Mute | Media::Unmute);
    let address = Address {
        selector: code(if mute { b"mute" } else { b"vmvc" }), // VirtualMainVolume
        scope: code(b"outp"),
        element: 0,
    };
    let bits = if mute {
        u32::from(matches!(command, Media::Mute))
    } else {
        level(command, || read(device, &address).map(f32::from_bits))?.to_bits()
    };
    let status = unsafe {
        AudioObjectSetPropertyData(
            device,
            &address,
            0,
            ptr::null(),
            4,
            ptr::addr_of!(bits).cast(),
        )
    };
    if status != 0 {
        return Err(Error::new(
            "This output device did not accept the volume change.",
        ));
    }
    Ok(output_message(command, f32::from_bits(bits)))
}
