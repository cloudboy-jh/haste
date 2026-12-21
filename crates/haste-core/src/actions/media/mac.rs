use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use objc2::{class, msg_send, rc::autoreleasepool, runtime::AnyObject};
use objc2_foundation::NSString;
use sha2::{Digest, Sha256};
use std::ptr;
use std::time::{Duration, Instant};

#[path = "mac/artwork.rs"]
mod artwork;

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
    access: Access,
}

enum Access {
    Local,
    Remote,
    Snapshot,
}

enum Event {
    State,
    TrackId,
    Title,
    Artist,
    Artwork,
    Control(Media),
}

#[derive(PartialEq, Eq)]
enum State {
    Playing,
    Paused,
    Other,
}

impl Running {
    // All ObjC objects stay in the caller's autorelease pool. Never launch by name.
    unsafe fn lookup(player: &'static Player, access: Access) -> Result<Option<Self>> {
        let bundle = NSString::from_str(player.ids[0]);
        let apps: *mut AnyObject = msg_send![class!(NSRunningApplication),
            runningApplicationsWithBundleIdentifier: &*bundle];
        let count: usize = msg_send![apps, count];
        match count {
            0 => Ok(None),
            1 => {
                let app: *mut AnyObject = msg_send![apps, objectAtIndex: 0usize];
                let actual: *const NSString = msg_send![app, bundleIdentifier];
                if actual.as_ref() != Some(&*bundle) {
                    return Err(Error::new("Cannot verify the running player."));
                }
                let pid: i32 = msg_send![app, processIdentifier];
                Ok(Some(Self {
                    app,
                    pid,
                    player,
                    access,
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
        enum Part {
            Property(&'static [u8; 4]),
            FirstArtwork,
        }
        use Part::{FirstArtwork, Property};
        const TRACK: Part = Property(b"pTrk");
        let (class, action, path): (_, _, &[Part]) = match request {
            Event::State => (b"core", b"getd", &[Property(b"pPlS")]),
            Event::TrackId if spotify => (b"core", b"getd", &[TRACK, Property(b"ID  ")]),
            Event::TrackId => (b"core", b"getd", &[TRACK, Property(b"pPIS")]),
            Event::Title => (b"core", b"getd", &[TRACK, Property(b"pnam")]),
            Event::Artist => (b"core", b"getd", &[TRACK, Property(b"pArt")]),
            Event::Artwork if spotify => (b"core", b"getd", &[TRACK, Property(b"aUrl")]),
            Event::Artwork => (b"core", b"getd", &[TRACK, FirstArtwork, Property(b"pRaw")]),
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
        for part in path {
            if object.is_null() {
                object = msg_send![descriptor, nullDescriptor];
            }
            let record: *mut AnyObject = msg_send![descriptor, recordDescriptor];
            let (want, form, key): (_, _, *mut AnyObject) = match part {
                Property(property) => (
                    b"prop",
                    b"prop",
                    msg_send![descriptor, descriptorWithTypeCode: code(property)],
                ),
                FirstArtwork => (
                    b"cArt",
                    b"indx",
                    msg_send![descriptor, descriptorWithInt32: 1i32],
                ),
            };
            let want: *mut AnyObject = msg_send![descriptor, descriptorWithTypeCode: code(want)];
            let form: *mut AnyObject = msg_send![descriptor, descriptorWithEnumCode: code(form)];
            for (field, value) in [
                (b"want", want),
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
        let (options, timeout) = match self.access {
            Access::Local => (0x13usize, 3.0f64),
            Access::Remote => (0x20013, 3.0),
            Access::Snapshot => (0x20013, 0.25), // At most six reads; never retry.
        };
        let reply: *mut AnyObject = msg_send![event, sendEventWithOptions: options
            timeout: timeout error: ptr::null_mut::<*mut AnyObject>()];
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

    unsafe fn value(&self, request: Event) -> Result<*mut AnyObject> {
        let reply = self.send(request)?;
        let item: *mut AnyObject = msg_send![reply, paramDescriptorForKeyword: code(b"----")];
        if item.is_null() {
            return Err(Error::new("Cannot read player state."));
        }
        Ok(item)
    }

    unsafe fn state(&self) -> Result<State> {
        let state = self.value(Event::State)?;
        let value: u32 = msg_send![state, enumCodeValue];
        match &value.to_be_bytes() {
            b"kPSP" => Ok(State::Playing),
            b"kPSp" => Ok(State::Paused),
            b"kPSS" | b"kPSF" | b"kPSR" => Ok(State::Other),
            _ => Err(Error::new("Unrecognized player state.")),
        }
    }

    unsafe fn text(&self, request: Event) -> Result<&NSString> {
        let item = self.value(request)?;
        let missing = || Error::new("Cannot verify the current track.");
        // `missing value` can itself be coerced to a string. Never count
        // that sentinel as a new track while a player is transitioning.
        let kind: u32 = msg_send![item, descriptorType];
        if !matches!(&kind.to_be_bytes(), b"utxt" | b"utf8" | b"ut16" | b"TEXT") {
            return Err(missing());
        }
        let value: *const NSString = msg_send![item, stringValue];
        let value = value.as_ref().ok_or_else(missing)?;
        if value.len_utf16() > 1024 {
            return Err(missing());
        }
        Ok(value)
    }

    unsafe fn track_id(&self) -> Result<&NSString> {
        let id = self.text(Event::TrackId)?;
        if id.is_empty() {
            return Err(Error::new("Cannot verify the current track."));
        }
        Ok(id)
    }
}

#[derive(serde::Serialize)]
pub(crate) struct NowPlaying {
    player: &'static str,
    title: String,
    artist: String,
    playing: bool,
    #[serde(rename = "artID", skip_serializing_if = "Option::is_none")]
    art_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artwork: Option<String>,
    #[serde(rename = "artworkURL", skip_serializing_if = "Option::is_none")]
    artwork_url: Option<String>,
}

fn art_id(player: &Player, track: &str) -> Option<String> {
    if track.trim().is_empty() || track.bytes().all(|b| b == b'0') {
        return None;
    }
    let digest = Sha256::new()
        .chain_update(player.ids[0])
        .chain_update([0])
        .chain_update(track)
        .finalize();
    Some(URL_SAFE_NO_PAD.encode(digest))
}

pub(crate) fn now_playing(
    player: &str,
    settings: &Settings,
    known_art: Option<&str>,
) -> Option<NowPlaying> {
    let player = player_named(player.trim(), settings).ok()?;
    autoreleasepool(|pool| unsafe {
        let app = Running::lookup(player, Access::Snapshot).ok()??;
        let track = app.track_id().ok()?;
        let playing = match app.state().ok()? {
            State::Playing => true,
            State::Paused => false,
            State::Other => return None,
        };
        let id = art_id(player, track.to_str(pool))?;
        let title = app.text(Event::Title).ok()?.to_string();
        if title.trim().is_empty() {
            return None;
        }
        let artist = app.text(Event::Artist).ok()?.to_string();
        // Only the local JPEG is cached by the phone. A Spotify URL remains
        // part of the current metadata even when the track hasn't changed.
        let cached = player.label != "Spotify" && known_art == Some(id.as_str());
        let mut artwork_url = None;
        let mut raw = None;
        if player.label == "Spotify" {
            artwork_url = app
                .text(Event::Artwork)
                .ok()
                .map(ToString::to_string)
                .filter(|url| artwork::spotify_url(url));
        } else if !cached {
            raw = app.value(Event::Artwork).ok();
        }

        // Every property above targets "current track". Discard the entire
        // read if playback advanced, before decoding any artwork.
        if app.track_id().ok()? != track {
            return None;
        }
        let artwork = raw.and_then(|item| artwork::thumbnail(item));
        // Do not mark a failed read as cached; the cover can arrive later.
        let has_art = cached || artwork.is_some() || artwork_url.is_some();
        Some(NowPlaying {
            player: player.label,
            title,
            artist,
            playing,
            art_id: has_art.then_some(id),
            artwork,
            artwork_url,
        })
    })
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
            Running::lookup(player, Access::Local)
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
        let running = Running::lookup(player, Access::Remote)?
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
                    return Ok(running.track_id()? != previous);
                }
                Ok(true)
            })?;
        }
        Ok(format!("{} {summary}.", player.label))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn art_keys_do_not_expose_or_cross_player_track_ids() {
        let settings = Settings::default();
        let music = player_named("Music", &settings).unwrap();
        let spotify = player_named("Spotify", &settings).unwrap();
        let track = "FA428176001EEA20";
        let key = art_id(music, track).unwrap();
        assert!(!key.to_ascii_uppercase().contains(track));
        assert_ne!(key, art_id(music, "FA428176001EEA21").unwrap());
        assert_ne!(key, art_id(spotify, track).unwrap());
        assert!(art_id(music, "0000000000000000").is_none());
        assert!(art_id(spotify, "  ").is_none());
    }
}
