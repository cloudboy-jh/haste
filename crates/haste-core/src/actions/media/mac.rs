use super::*;
use objc2::{class, msg_send, rc::autoreleasepool, runtime::AnyObject};
use std::ptr;
use std::time::{Duration, Instant};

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
    allow_prompt: bool,
}

enum Event {
    State,
    TrackId,
    Control(Media),
}

#[derive(PartialEq, Eq)]
enum State {
    Playing,
    Paused,
    Other,
}

impl Running {
    // All ObjC objects stay in playback's autorelease pool. The lookup only
    // returns running instances of the exact bundle ID; never launch by name.
    unsafe fn lookup(player: &'static Player, allow_prompt: bool) -> Result<Option<Self>> {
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
                Ok(Some(Self {
                    app,
                    pid,
                    player,
                    allow_prompt,
                }))
            }
            _ => Err(Error::new("Multiple copies of the player are running.")),
        }
    }

    unsafe fn send(&self, request: Event) -> Result<*mut AnyObject> {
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
        let (class, action, properties): (_, _, &[&[u8; 4]]) = match request {
            Event::State => (b"core", b"getd", &[b"pPlS"]),
            // Read only the stable ID of the current track, never its title.
            Event::TrackId if spotify => (b"core", b"getd", &[b"pTrk", b"ID  "]),
            Event::TrackId => (b"core", b"getd", &[b"pTrk", b"pPIS"]),
            Event::Control(command) => {
                let action = match command {
                    Media::Play => b"Play",
                    Media::Pause => b"Paus",
                    Media::Next => b"Next",
                    Media::Previous => b"Prev",
                    _ => unreachable!(),
                };
                (if spotify { b"spfy" } else { b"hook" }, action, &[])
            }
        };
        let descriptor = class!(NSAppleEventDescriptor);
        let address: *mut AnyObject =
            msg_send![descriptor, descriptorWithProcessIdentifier: self.pid];
        let event: *mut AnyObject = msg_send![descriptor, appleEventWithEventClass: code(class)
            eventID: code(action) targetDescriptor: address returnID: -1i16 transactionID: 0i32];
        let mut object: *mut AnyObject = ptr::null_mut();
        for property in properties {
            if object.is_null() {
                object = msg_send![descriptor, nullDescriptor];
            }
            let record: *mut AnyObject = msg_send![descriptor, recordDescriptor];
            let prop: *mut AnyObject = msg_send![descriptor, descriptorWithTypeCode: code(b"prop")];
            let form: *mut AnyObject = msg_send![descriptor, descriptorWithEnumCode: code(b"prop")];
            let key: *mut AnyObject = msg_send![descriptor, descriptorWithTypeCode: code(property)];
            for (field, value) in [
                (b"want", prop),
                (b"form", form),
                (b"seld", key),
                (b"from", object),
            ] {
                let _: () = msg_send![record, setDescriptor: value forKeyword: code(field)];
            }
            object = msg_send![record, coerceToDescriptorType: code(b"obj ")];
            if object.is_null() {
                return Err(Error::new("Cannot request player state."));
            }
        }
        if !object.is_null() {
            let _: () = msg_send![event, setParamDescriptor: object forKeyword: code(b"----")];
        }
        // kAEWaitReply | kAENeverInteract, without kAECanSwitchLayer.
        // Remote sends also set kAEDoNotPromptForUserConsent.
        let options = if self.allow_prompt { 0x13usize } else { 0x20013 };
        let reply: *mut AnyObject = msg_send![event, sendEventWithOptions: options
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

    unsafe fn state(&self) -> Result<State> {
        let reply = self.send(Event::State)?;
        let state: *mut AnyObject = msg_send![reply, paramDescriptorForKeyword: code(b"----")];
        if state.is_null() {
            return Err(Error::new("Cannot determine player state."));
        }
        let value: u32 = msg_send![state, enumCodeValue];
        match &value.to_be_bytes() {
            b"kPSP" => Ok(State::Playing),
            b"kPSp" => Ok(State::Paused),
            b"kPSS" | b"kPSF" | b"kPSR" => Ok(State::Other),
            _ => Err(Error::new("Unrecognized player state.")),
        }
    }

    // Both NSStrings remain in the same autorelease pool until comparison.
    unsafe fn track_id(&self) -> Result<*mut AnyObject> {
        let reply = self.send(Event::TrackId)?;
        let item: *mut AnyObject = msg_send![reply, paramDescriptorForKeyword: code(b"----")];
        let missing = || Error::new("Cannot verify the current track.");
        if item.is_null() {
            return Err(missing());
        }
        // `missing value` can itself be coerced to a string. Never count
        // that sentinel as a new track while a player is transitioning.
        let kind: u32 = msg_send![item, descriptorType];
        if !matches!(&kind.to_be_bytes(), b"utxt" | b"utf8" | b"ut16" | b"TEXT") {
            return Err(missing());
        }
        let id: *mut AnyObject = msg_send![item, stringValue];
        if id.is_null() {
            return Err(missing());
        }
        let length: usize = msg_send![id, length];
        if length == 0 {
            return Err(missing());
        }
        Ok(id)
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
            Running::lookup(player, true)
                .and_then(|app| {
                    if let Some(app) = app {
                        if target.is_some() || app.state()? == State::Playing {
                            return Ok(Some(app));
                        }
                    }
                    Ok(None)
                })
                .transpose()
        }))?;
        running.send(Event::Control(command))?;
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

fn default_output() -> Result<u32> {
    // kAudioObjectSystemObject / kAudioHardwarePropertyDefaultOutputDevice.
    read(
        1,
        &Address {
            selector: code(b"dOut"),
            scope: code(b"glob"),
            element: 0,
        },
    )
}

fn set_output(device: u32, address: &Address, bits: u32) -> Result<()> {
    let status = unsafe {
        AudioObjectSetPropertyData(
            device,
            address,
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
    Ok(())
}

fn output_address(mute: bool) -> Address {
    Address {
        selector: code(if mute { b"mute" } else { b"vmvc" }), // VirtualMainVolume
        scope: code(b"outp"),
        element: 0,
    }
}

pub(super) fn output(command: Media) -> Result<String> {
    let device = default_output()?;
    let mute = matches!(command, Media::Mute | Media::Unmute);
    let address = output_address(mute);
    let bits = if mute {
        u32::from(matches!(command, Media::Mute))
    } else {
        level(command, || read(device, &address).map(f32::from_bits))?.to_bits()
    };
    set_output(device, &address, bits)?;
    Ok(output_message(command, f32::from_bits(bits)))
}

// State changes can lag the reply. Reobserve only; never repeat a mutation.
fn verify(mut observed: impl FnMut() -> Result<bool>) -> Result<()> {
    let start = Instant::now();
    while !observed()? {
        if start.elapsed() >= Duration::from_secs(1) {
            return Err(Error::new("Could not verify the audio change."));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

pub(crate) fn verified(
    command: Media,
    target: Option<&str>,
    settings: &Settings,
    before_write: impl FnOnce() -> Result<()>,
) -> Result<String> {
    if matches!(command, Media::Mute | Media::Unmute) && target.is_none() {
        let device = default_output()?;
        let address = output_address(true);
        let desired = u32::from(command == Media::Mute);
        if read(device, &address)? != desired {
            if default_output()? != device {
                return Err(Error::new("The default output device changed."));
            }
            before_write()?;
            set_output(device, &address, desired)?;
        }
        verify(|| Ok(read(device, &address)? == desired && default_output()? == device))?;
        return Ok(output_message(command, 0.0));
    }

    let player = player_named(target.unwrap_or_default(), settings)?;
    autoreleasepool(|_| unsafe {
        let running = Running::lookup(player, false)?
            .ok_or_else(|| Error::new(format!("Open {} on the Mac first.", player.label)))?;
        let current = running.state()?;
        let (desired, summary) = match command {
            Media::Pause => (State::Paused, "is paused"),
            Media::Play => (State::Playing, "is playing"),
            Media::Next => (State::Playing, "advanced to another track"),
            _ => return Err(Error::new("Unsupported player command.")),
        };
        let track = if command == Media::Next {
            if current != State::Playing {
                return Err(Error::new("Start playback on the Mac before skipping."));
            }
            Some(running.track_id()?)
        } else {
            None
        };
        if current == State::Other {
            return Err(Error::new("No active or paused playback to control."));
        }
        if track.is_some() || current != desired {
            if !player.allowed(&Settings::load()) {
                return Err(Error::new("This player is excluded."));
            }
            before_write()?;
            running.send(Event::Control(command))?;
            verify(|| {
                if running.state()? != desired {
                    return Ok(false);
                }
                if let Some(previous) = track {
                    let now = running.track_id()?;
                    let same: bool = msg_send![now, isEqualToString: previous];
                    return Ok(!same);
                }
                Ok(true)
            })?;
        }
        Ok(format!("{} {summary}.", player.label))
    })
}
