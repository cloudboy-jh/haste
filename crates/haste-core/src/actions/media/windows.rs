use super::*;
use std::ptr::null;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, CLSCTX_INPROC_SERVER};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

// Exact SourceAppUserModelId values only. In particular, don't infer the
// owner from the media title or from the substring before a package suffix.
pub(super) static PLAYERS: &[Player] = &[
    Player {
        label: "Spotify",
        aliases: &[],
        ids: &[
            "Spotify.exe",
            "Spotify",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
        ],
    },
    Player {
        label: "Apple Music",
        aliases: &["Music", "AppleMusic"],
        ids: &["AppleMusic.exe", "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App"],
    },
    Player {
        label: "iTunes",
        aliases: &[],
        ids: &["iTunes.exe", "AppleInc.iTunes_nzyj5cx40ttqa!iTunes"],
    },
    Player {
        label: "VLC",
        aliases: &["VLC media player"],
        ids: &["vlc.exe", "VideoLAN.VLC"],
    },
    Player {
        label: "Media Player",
        aliases: &["Windows Media Player", "Groove Music", "Music.UI"],
        ids: &[
            "wmplayer.exe",
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
        ],
    },
];

fn failure(error: windows::core::Error) -> Error {
    Error::new(format!("Windows media control failed: {error}"))
}

struct Apartment;

impl Apartment {
    fn enter() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(failure)?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn candidate(
    session: Session,
    target: Option<&Player>,
    settings: &Settings,
) -> Result<Option<(Session, &'static Player, windows::core::HSTRING)>> {
    let id = session.SourceAppUserModelId().map_err(failure)?;
    let name = id.to_string_lossy();
    let Some(player) = PLAYERS.iter().find(|player| {
        player
            .ids
            .iter()
            .any(|value| name.eq_ignore_ascii_case(value))
    }) else {
        return Ok(None);
    };
    if target.is_some_and(|p| !std::ptr::eq(player, p)) || !player.allowed(settings) {
        return Ok(None);
    }
    if target.is_none()
        && session
            .GetPlaybackInfo()
            .and_then(|i| i.PlaybackStatus())
            .map_err(failure)?
            != Status::Playing
    {
        return Ok(None);
    }
    Ok(Some((session, player, id)))
}

pub(crate) struct Observed {
    pub player: &'static str,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

/// One known player session. Several matches stay unreported rather than guessed.
pub(crate) fn observe(settings: &Settings) -> Option<Observed> {
    let _apartment = Apartment::enter().ok()?;
    let manager = Manager::RequestAsync().and_then(|op| op.join()).ok()?;
    let sessions = manager.GetSessions().ok()?;
    let count = sessions.Size().ok()?;
    let mut found = None;
    for index in 0..count {
        let session = sessions.GetAt(index).ok()?;
        let id = session.SourceAppUserModelId().ok()?;
        let name = id.to_string_lossy();
        let player = PLAYERS.iter().find(|player| {
            player
                .ids
                .iter()
                .any(|value| name.eq_ignore_ascii_case(value))
        })?;
        if !player.allowed(settings) {
            continue;
        }
        let playing = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .ok()?
            == Status::Playing;
        let props = session
            .TryGetMediaPropertiesAsync()
            .and_then(|op| op.join())
            .ok()?;
        let title = props.Title().ok()?.to_string();
        let artist = props.Artist().ok()?.to_string();
        if title.trim().is_empty() || title.chars().any(char::is_control) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(Observed {
            player: player.label,
            title,
            artist: if artist.chars().any(char::is_control) {
                String::new()
            } else {
                artist
            },
            playing,
        });
    }
    found
}

pub(crate) fn volume_percent() -> Option<u8> {
    let _apartment = Apartment::enter().ok()?;
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        let value = endpoint.GetMasterVolumeLevelScalar().ok()?;
        Some((value * 100.0).round().clamp(0.0, 100.0) as u8)
    }
}

pub(super) fn playback(
    command: Media,
    target: Option<&Player>,
    settings: &Settings,
) -> Result<String> {
    let _apartment = Apartment::enter()?;
    let manager = Manager::RequestAsync()
        .and_then(|op| op.join())
        .map_err(failure)?;
    let sessions = manager.GetSessions().map_err(failure)?;
    let (session, player, id) = select((0..sessions.Size().map_err(failure)?).filter_map(|i| {
        sessions
            .GetAt(i)
            .map_err(failure)
            .and_then(|s| candidate(s, target, settings))
            .transpose()
    }))?;
    if session.SourceAppUserModelId().map_err(failure)? != id {
        return Err(Error::new("Playback session changed."));
    }
    let accepted = match command {
        Media::Play => session.TryPlayAsync(),
        Media::Pause => session.TryPauseAsync(),
        Media::Next => session.TrySkipNextAsync(),
        Media::Previous => session.TrySkipPreviousAsync(),
        _ => unreachable!(),
    }
    .and_then(|op| op.join())
    .map_err(failure)?;
    if !accepted {
        return Err(Error::new(format!(
            "{} declined the playback command.",
            player.label
        )));
    }
    Ok(format!("Playback command sent to {}.", player.label))
}

pub(super) fn output(command: Media) -> Result<String> {
    let _apartment = Apartment::enter()?;
    // Only the default multimedia render endpoint. No communications role,
    // capture device, per-process mixer session, or mute toggle.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).map_err(failure)?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .map_err(failure)?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).map_err(failure)?;
        let value = match command {
            Media::Mute | Media::Unmute => {
                endpoint
                    .SetMute(matches!(command, Media::Mute), null())
                    .map_err(failure)?;
                0.0
            }
            _ => {
                let value = level(command, || {
                    endpoint.GetMasterVolumeLevelScalar().map_err(failure)
                })?;
                endpoint
                    .SetMasterVolumeLevelScalar(value, null())
                    .map_err(failure)?;
                value
            }
        };
        Ok(output_message(command, value))
    }
}
