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

#[derive(Clone, Copy)]
enum Access {
    SettingsPage,
    Local,
    Remote,
    Snapshot,
}

impl Access {
    // Local dispatch uses the leading category for its control receipt. The
    // phone and Media settings display the recovery instructions directly.
    fn failure(self, player: &str, status: isize) -> Error {
        let error = |kind: &str, message: std::fmt::Arguments<'_>| {
            if matches!(self, Self::Local) {
                Error::new(format!("{kind}: {message}"))
            } else {
                Error::new(message.to_string())
            }
        };
        match status {
            -1744 if matches!(self, Self::SettingsPage) => {
                Error::new("Choose Request access to allow playback controls.")
            }
            -1744 => error(
                "denied",
                format_args!(
                    "Choose Request access for {player} in Haste Settings → Devices → Media on the Mac."
                ),
            ),
            -1743 => error(
                "denied",
                format_args!(
                    "In Mac System Settings → Privacy & Security → Automation, \
                     allow Haste to control {player}."
                ),
            ),
            -1742 => error(
                "denied",
                format_args!("macOS blocked access to {player}. Check restrictions on Haste."),
            ),
            -600 | -609 => error(
                "unavailable",
                format_args!("Open {player} on the Mac and wait for it to finish starting."),
            ),
            -1712 => error(
                "timeout",
                format_args!(
                    "{player} didn’t respond in time. Check playback before trying again."
                ),
            ),
            -1708 | -1717 => error(
                "unsupported",
                format_args!("{player} didn’t recognize this request. Check for an app update."),
            ),
            -1713 => error(
                "unavailable",
                format_args!("Check {player} on the Mac for a dialog that needs your attention."),
            ),
            -1728 | -1730 => error(
                "unavailable",
                format_args!("Select a track in {player} on the Mac first."),
            ),
            _ => error(
                "failed",
                format_args!(
                    "Check {player} on the Mac. The request failed (Apple event {status})."
                ),
            ),
        }
    }
}

// AEDataModel.h uses two-byte packing. The descriptor owns its data handle.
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

/// Check Automation access to a running player without sending an event.
/// Call off the main thread. Only an explicit request in Media settings may
/// pass `prompt = true`; the OS may wait for the user to answer.
pub fn media_access(player: &str, prompt: bool) -> Result<String> {
    let player = player_named(player.trim(), &Settings::load())?;
    autoreleasepool(|_| unsafe {
        let app = Running::require(player, Access::SettingsPage)?;
        app.validate()?;
        let mut target = AEDesc {
            kind: 0,
            handle: ptr::null_mut(),
        };
        let status = AECreateDesc(
            code(b"kpid"),
            ptr::addr_of!(app.pid).cast(),
            std::mem::size_of_val(&app.pid) as libc::c_long,
            &mut target,
        );
        if status != 0 {
            return Err(app.access.failure(player.label, status.into()));
        }
        let wildcard = code(b"****");
        let status =
            AEDeterminePermissionToAutomateTarget(&target, wildcard, wildcard, prompt.into());
        AEDisposeDesc(&mut target);
        if status != 0 {
            return Err(app.access.failure(player.label, status as isize));
        }
        Ok(format!("{} is connected.", player.label))
    })
}

enum Event {
    State,
    TrackId,
    Title,
    Artist,
    Artwork,
    Volume,
    SetVolume(u8),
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

    unsafe fn require(player: &'static Player, access: Access) -> Result<Self> {
        Self::lookup(player, access)?.ok_or_else(|| access.failure(player.label, -600))
    }

    unsafe fn validate(&self) -> Result<()> {
        let terminated: bool = msg_send![self.app, isTerminated];
        if terminated || self.pid <= 0 {
            return Err(self.access.failure(self.player.label, -600));
        }
        let suffix = if self.player.label == "Spotify" {
            "/Spotify.app/Contents/MacOS/Spotify"
        } else {
            "/Music.app/Contents/MacOS/Music"
        };
        if !crate::platform::macos::executable_path(self.pid as u32)
            .is_some_and(|p| p.ends_with(suffix))
        {
            return Err(Error::new("Cannot verify the running player."));
        }
        Ok(())
    }

    unsafe fn send(&self, request: Event) -> Result<*mut AnyObject> {
        self.validate()?;
        let spotify = self.player.label == "Spotify";
        enum Part {
            Property(&'static [u8; 4]),
            FirstArtwork,
        }
        use Part::{FirstArtwork, Property};
        const TRACK: Part = Property(b"pTrk");
        let (class, action, path): (_, _, &[Part]) = match request {
            Event::State => (b"core", b"getd", &[Property(b"pPlS")]),
            Event::Volume => (b"core", b"getd", &[Property(b"pVol")]),
            Event::SetVolume(_) => (b"core", b"setd", &[Property(b"pVol")]),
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
        let event: *mut AnyObject = msg_send![descriptor, appleEventWithEventClass: code(class),
            eventID: code(action), targetDescriptor: address, returnID: -1i16, transactionID: 0i32];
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
                let _: () = msg_send![record, setDescriptor: value, forKeyword: code(field)];
            }
            object = msg_send![record, coerceToDescriptorType: code(b"obj ")];
            if object.is_null() {
                return Err(Error::new("Cannot request player state."));
            }
        }
        if !object.is_null() {
            let _: () = msg_send![event, setParamDescriptor: object, forKeyword: code(b"----")];
        }
        if let Event::SetVolume(volume) = request {
            let data: *mut AnyObject =
                msg_send![descriptor, descriptorWithInt32: i32::from(volume)];
            let _: () = msg_send![event, setParamDescriptor: data, forKeyword: code(b"data")];
        }
        // kAEWaitReply | kAENeverInteract | kAEDoNotPromptForUserConsent.
        // No command, discovery read or snapshot may prompt or switch layers.
        const OPTIONS: usize = 0x03 | 0x10 | 0x20000;
        let timeout = match self.access {
            Access::Snapshot => 0.25f64,
            Access::Local | Access::Remote => 3.0,
            Access::SettingsPage => unreachable!(),
        };
        let mut error: *mut AnyObject = ptr::null_mut();
        let reply: *mut AnyObject = msg_send![event, sendEventWithOptions: OPTIONS,
            timeout: timeout, error: ptr::addr_of_mut!(error)];
        // Transport errors arrive via NSError; the player can also reject an
        // event in a valid reply. Never forward untrusted error text.
        if reply.is_null() {
            if error.is_null() {
                return Err(Error::new(format!(
                    "No reply from {}. Check playback on the Mac.",
                    self.player.label
                )));
            }
            let status: isize = msg_send![error, code];
            return Err(self.access.failure(self.player.label, status));
        }
        let number: *mut AnyObject = msg_send![reply, paramDescriptorForKeyword: code(b"errn")];
        if !number.is_null() {
            let status: i32 = msg_send![number, int32Value];
            if status != 0 {
                return Err(self.access.failure(self.player.label, status as isize));
            }
        }
        Ok(reply)
    }

    unsafe fn value(&self, request: Event) -> Result<*mut AnyObject> {
        let reply = self.send(request)?;
        let item: *mut AnyObject = msg_send![reply, paramDescriptorForKeyword: code(b"----")];
        if item.is_null() {
            return Err(Error::new("Cannot read player state."));
        }
        Ok(item)
    }

    unsafe fn volume(&self) -> Result<u8> {
        let item = self.value(Event::Volume)?;
        let kind: u32 = msg_send![item, descriptorType];
        if matches!(&kind.to_be_bytes(), b"long" | b"shor") {
            let percent: i32 = msg_send![item, int32Value];
            if (0..=100).contains(&percent) {
                return Ok(percent as u8);
            }
        }
        Err(Error::new("Could not read the player’s volume."))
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
    pub(crate) player: &'static str,
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) playing: bool,
    #[serde(rename = "artID", skip_serializing_if = "Option::is_none")]
    art_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artwork: Option<String>,
    #[serde(rename = "artworkURL", skip_serializing_if = "Option::is_none")]
    artwork_url: Option<String>,
}

fn valid_track(track: &str) -> bool {
    !track.trim().is_empty() && !track.bytes().all(|b| b == b'0')
}

fn art_id(player: &Player, track: &str) -> String {
    let digest = Sha256::new()
        .chain_update(player.ids[0])
        .chain_update([0])
        .chain_update(track)
        .finalize();
    URL_SAFE_NO_PAD.encode(digest)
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
        let track_key = track.to_str(pool);
        if !valid_track(track_key) {
            return None;
        }
        let title = app.text(Event::Title).ok()?.to_string();
        if title.trim().is_empty() {
            return None;
        }
        let artist = app.text(Event::Artist).ok()?.to_string();
        // Only the phone supplies a cache key. Desktop metadata reads never
        // request or decode cover art. Spotify URLs aren't cached locally.
        let id = known_art.map(|_| art_id(player, track_key));
        let cached = player.label != "Spotify" && id.is_some() && known_art == id.as_deref();
        let mut artwork_url = None;
        let mut raw = None;
        if known_art.is_some() && !cached {
            if player.label == "Spotify" {
                artwork_url = app
                    .text(Event::Artwork)
                    .ok()
                    .map(ToString::to_string)
                    .filter(|url| artwork::spotify_url(url));
            } else {
                raw = app.value(Event::Artwork).ok();
            }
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
            art_id: id.filter(|_| has_art),
            artwork,
            artwork_url,
        })
    })
}

/// One line per open player that Haste may already read. Never prompts.
pub(crate) fn playing(settings: &Settings) -> Vec<String> {
    PLAYERS
        .iter()
        .filter_map(|player| now_playing(player.label, settings, None))
        .map(|track| {
            let mut line = format!("{}: {}", track.player, track.title);
            if !track.artist.trim().is_empty() {
                line.push_str(" by ");
                line.push_str(&track.artist);
            }
            if !track.playing {
                line.push_str(" (paused)");
            }
            line
        })
        .collect()
}

pub(super) fn playback(
    command: Media,
    target: Option<&'static Player>,
    settings: &Settings,
) -> Result<String> {
    autoreleasepool(|_| unsafe {
        let running = if let Some(player) = target {
            // A named, closed player must not fall back to another session.
            Running::require(player, Access::Local)?
        } else {
            select(PLAYERS.iter().filter_map(|player| {
                if !player.allowed(settings) {
                    return None;
                }
                Running::lookup(player, Access::Local)
                    .and_then(|app| {
                        if let Some(app) = app {
                            if app.state()? == State::Playing {
                                return Ok(Some(app));
                            }
                        }
                        Ok(None)
                    })
                    .transpose()
            }))?
        };
        running.send(Event::Control(command))?;
        let label = running.player.label;
        let (desired, summary) = match command {
            Media::Play => (State::Playing, "is playing"),
            Media::Pause => (State::Paused, "is paused"),
            // A skip can restart the same track. Acknowledge the request
            // without claiming a track change that we couldn't establish.
            _ => return Ok(format!("Playback command sent to {label}.")),
        };
        verify(
            || Ok(running.state()? == desired),
            || {
                Error::new(format!(
                    "unverified: Check playback and select a track in {label}."
                ))
            },
        )?;
        Ok(format!("{label} {summary}."))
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

// An external display may expose mute but no adjustable volume, or vice versa.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Speakers {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
}

pub(crate) fn speakers() -> Speakers {
    let Ok(device) = default_output() else {
        return Speakers::default();
    };
    let volume = read(device, &output_address(false))
        .ok()
        .map(f32::from_bits)
        .filter(|v| (0.0..=1.0).contains(v))
        .map(|v| (v * 100.0).round() as u8);
    let muted = read(device, &output_address(true)).ok().map(|v| v != 0);
    Speakers { volume, muted }
}

/// Temporarily lowers Mac speaker output while the talk shortcut is held and
/// restores it on drop unless the user, output device, or a command changed it.
pub(crate) struct Duck {
    device: u32,
    original: f32,
    ducked: f32,
}

fn duck_level(original: f32) -> Option<f32> {
    let target = (original * 0.2).min(0.15);
    (original > target + 0.01).then_some(target)
}

impl Duck {
    pub(crate) fn begin() -> Option<Self> {
        let device = default_output().ok()?;
        if read(device, &output_address(true)).ok()? != 0 {
            return None;
        }
        let address = output_address(false);
        let original = f32::from_bits(read(device, &address).ok()?);
        let ducked = duck_level(original)?;
        set_output(device, &address, ducked.to_bits()).ok()?;
        Some(Self {
            device,
            original,
            ducked,
        })
    }
}

impl Drop for Duck {
    fn drop(&mut self) {
        if default_output().ok() != Some(self.device) {
            return;
        }
        let address = output_address(false);
        let Ok(current) = read(self.device, &address).map(f32::from_bits) else {
            return;
        };
        if (current - self.ducked).abs() <= 0.02 {
            let _ = set_output(self.device, &address, self.original.to_bits());
        }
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
fn verify(
    mut observed: impl FnMut() -> Result<bool>,
    failure: impl FnOnce() -> Error,
) -> Result<()> {
    let start = Instant::now();
    while !observed()? {
        if start.elapsed() >= Duration::from_secs(1) {
            return Err(failure());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

// Target the running player, not the user's system output or last active session.
pub(super) fn player_volume(command: Media, player: &'static Player) -> Result<String> {
    change_player_volume(command, player, Access::Local, || Ok(()))
}

fn change_player_volume(
    command: Media,
    player: &'static Player,
    access: Access,
    before_write: impl FnOnce() -> Result<()>,
) -> Result<String> {
    autoreleasepool(|_| unsafe {
        let running = Running::require(player, access)?;
        let current = running.volume()?;
        let desired = match command {
            Media::Volume(n @ 0..=100) => n,
            Media::Louder => (current + 10).min(100),
            Media::Quieter => current.saturating_sub(10),
            _ => return Err(Error::new("Choose a player volume from 0 to 100%.")),
        };
        if current != desired {
            if !player.allowed(&Settings::load()) {
                return Err(Error::new("This player is excluded."));
            }
            before_write()?;
            running.send(Event::SetVolume(desired))?;
            verify(
                || Ok(running.volume()? == desired),
                || Error::new(format!("unverified: Check the volume in {}.", player.label)),
            )?;
        }
        Ok(format!("{} volume: {desired}%.", player.label))
    })
}

pub(crate) fn verified(
    command: Media,
    target: Option<&str>,
    settings: &Settings,
    before_write: impl FnOnce() -> Result<()>,
) -> Result<String> {
    let mute = matches!(command, Media::Mute | Media::Unmute);
    if target.is_none()
        && (mute
            || matches!(
                command,
                Media::Louder | Media::Quieter | Media::Volume(0..=100)
            ))
    {
        let device = default_output()?;
        let address = output_address(mute);
        let current = read(device, &address)?;
        let desired = if mute {
            u32::from(command == Media::Mute)
        } else {
            level(command, || Ok(f32::from_bits(current)))?.to_bits()
        };
        if current != desired {
            if default_output()? != device {
                return Err(Error::new("The default output device changed."));
            }
            before_write()?;
            set_output(device, &address, desired)?;
        }
        let mut observed = current;
        verify(
            || {
                observed = read(device, &address)?;
                // Core Audio can round the requested level to a hardware step.
                let matched = if mute {
                    observed == desired
                } else {
                    (f32::from_bits(observed) - f32::from_bits(desired)).abs() <= 0.01
                };
                Ok(matched && default_output()? == device)
            },
            || Error::new("Could not verify the audio change."),
        )?;
        return Ok(output_message(command, f32::from_bits(observed)));
    }

    let player = player_named(target.unwrap_or_default(), settings)?;
    if matches!(command, Media::Volume(_) | Media::Louder | Media::Quieter) {
        return change_player_volume(command, player, Access::Remote, before_write);
    }
    autoreleasepool(|_| unsafe {
        let running = Running::require(player, Access::Remote)?;
        let current = running.state()?;
        let (desired, summary) = match command {
            Media::Pause => (State::Paused, "is paused"),
            Media::Play => (State::Playing, "is playing"),
            Media::Next | Media::Previous => (State::Playing, "changed tracks"),
            _ => return Err(Error::new("Unsupported player command.")),
        };
        let track = if matches!(command, Media::Next | Media::Previous) {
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
            verify(
                || {
                    if running.state()? != desired {
                        return Ok(false);
                    }
                    if let Some(previous) = track {
                        return Ok(running.track_id()? != previous);
                    }
                    Ok(true)
                },
                || Error::new(format!("Could not verify the change in {}.", player.label)),
            )?;
        }
        Ok(format!("{} {summary}.", player.label))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listening_keeps_music_audible_without_raising_quiet_output() {
        assert_eq!(duck_level(0.0), None);
        assert_eq!(duck_level(0.01), None);
        assert_eq!(duck_level(0.5), Some(0.1));
        assert_eq!(duck_level(1.0), Some(0.15));
    }

    #[test]
    fn consent_recovery_distinguishes_first_use_from_a_denial() {
        let ask = Access::SettingsPage.failure("Spotify", -1744);
        let denied = Access::SettingsPage.failure("Spotify", -1743);
        assert!(ask.message.contains("Request access"));
        assert!(!ask.message.contains("Haste Settings"));
        assert!(Access::Local
            .failure("Spotify", -1744)
            .message
            .contains("Haste Settings → Devices → Media"));
        assert!(denied.message.contains("Privacy & Security → Automation"));
        assert!(!denied.message.contains("Haste Settings"));
        assert!(Access::Remote
            .failure("Apple Music", -1744)
            .message
            .contains("Apple Music"));
    }

    #[test]
    fn playback_failures_do_not_send_users_to_permissions() {
        for (status, category) in [
            (-600, "unavailable"),
            (-609, "unavailable"),
            (-1712, "timeout"),
            (-1708, "unsupported"),
            (-1728, "unavailable"),
            (-9999, "failed"),
        ] {
            let error = Access::Local.failure("Spotify", status);
            assert_eq!(crate::control::code(&error.message), category);
            assert!(error.message.contains("Spotify"));
            assert!(!error.message.contains("Automation"));
            assert!(!error.message.contains("Settings"));
        }
        assert!(Access::Remote
            .failure("Spotify", -9999)
            .message
            .contains("-9999"));
    }

    #[test]
    fn verification_preserves_permission_errors_instead_of_waiting_or_retrying() {
        let mut reads = 0;
        let result = verify(
            || {
                reads += 1;
                Err(Access::Local.failure("Spotify", -1743))
            },
            || unreachable!(),
        );
        assert_eq!(crate::control::code(&result.unwrap_err().message), "denied");
        assert_eq!(reads, 1);
    }

    #[test]
    fn art_keys_do_not_expose_or_cross_player_track_ids() {
        let settings = Settings::default();
        let music = player_named("Music", &settings).unwrap();
        let spotify = player_named("Spotify", &settings).unwrap();
        let track = "FA428176001EEA20";
        let key = art_id(music, track);
        assert!(!key.to_ascii_uppercase().contains(track));
        assert_ne!(key, art_id(music, "FA428176001EEA21"));
        assert_ne!(key, art_id(spotify, track));
        assert!(!valid_track("0000000000000000"));
        assert!(!valid_track("  "));
    }
}
