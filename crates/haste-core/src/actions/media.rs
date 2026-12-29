//! Local player controls only. Never send a global media key or target a
//! browser, meeting client, or arbitrary session by a partial name.
use crate::brain::Media;
use crate::error::{Error, Result};
use crate::storage::Settings;

#[cfg(target_os = "macos")]
#[path = "media/mac.rs"]
mod platform;
#[cfg(target_os = "macos")]
pub use platform::media_access;
#[cfg(target_os = "macos")]
pub(crate) use platform::{now_playing, playing, speakers, verified, Duck, Speakers};
#[cfg(windows)]
#[path = "media/windows.rs"]
mod platform;
#[cfg(windows)]
pub(crate) use platform::{observe as media_observe, volume_percent};

#[cfg(windows)]
pub(crate) fn machine_media(
    command: crate::brain::Media,
    target: Option<&str>,
    settings: &Settings,
) -> Result<String> {
    execute(command, target, settings)
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn execute(_: Media, _: Option<&str>, _: &Settings) -> Result<String> {
    Err(Error::new("Local media control requires macOS or Windows."))
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn execute(command: Media, target: Option<&str>, settings: &Settings) -> Result<String> {
    match command {
        Media::Play | Media::Pause | Media::Next | Media::Previous => {
            let player = target
                .map(|s| player_named(s.trim(), settings))
                .transpose()?;
            platform::playback(command, player, settings)
        }
        Media::Volume(101..) => Err(Error::new("Choose a volume from 0 to 100%.")),
        #[cfg(target_os = "macos")]
        Media::Volume(_) | Media::Louder | Media::Quieter => match target {
            Some(name) => platform::player_volume(command, player_named(name, settings)?),
            None => platform::output(command),
        },
        _ if target.is_some() => Err(Error::new("That player control isn't available.")),
        _ => platform::output(command),
    }
}

struct Player {
    label: &'static str,
    aliases: &'static [&'static str],
    ids: &'static [&'static str],
}

impl Player {
    fn allowed(&self, settings: &Settings) -> bool {
        std::iter::once(&self.label)
            .chain(self.aliases)
            .chain(self.ids)
            .all(|name| crate::safety::check_app(name, &settings.excluded_apps).is_ok())
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn player_named(name: &str, settings: &Settings) -> Result<&'static Player> {
    let player = platform::PLAYERS
        .iter()
        .find(|p| {
            name.eq_ignore_ascii_case(p.label)
                || p.aliases
                    .iter()
                    .any(|alias| name.eq_ignore_ascii_case(alias))
        })
        .ok_or_else(|| Error::new("Which supported music player should I control?"))?;
    if !player.allowed(settings) {
        return Err(Error::new("This player is excluded."));
    }
    Ok(player)
}

// A named player can be paused or stopped. Never guess which paused app to
// resume, or use the OS's last active session as a tie-breaker.
fn select<T>(mut sessions: impl Iterator<Item = Result<T>>) -> Result<T> {
    let Some(first) = sessions.next().transpose()? else {
        return Err(Error::new(
            "No matching playback. Which open player should I control?",
        ));
    };
    if sessions.next().transpose()?.is_some() {
        return Err(Error::new(
            "Multiple sessions match. Which player should I control?",
        ));
    }
    Ok(first)
}

fn level(command: Media, current: impl FnOnce() -> Result<f32>) -> Result<f32> {
    Ok(match command {
        Media::Volume(percent) => f32::from(percent) / 100.0,
        Media::Louder => (current()? + 0.1).min(1.0),
        Media::Quieter => (current()? - 0.1).max(0.0),
        _ => unreachable!(),
    })
}

fn output_message(command: Media, value: f32) -> String {
    match command {
        Media::Mute => "System output muted.".into(),
        Media::Unmute => "System output unmuted.".into(),
        _ => format!("System output volume set to {:.0}%.", value * 100.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    fn cannot_retarget_or_fall_back_to_system_output() {
        let settings = Settings {
            excluded_apps: vec!["Spotify.exe".into(), "Music.app".into()],
            ..Default::default()
        };
        assert!(player_named("Spotify", &settings).is_err());
        assert!(player_named("Apple Music", &settings).is_err());
        assert!(player_named("Spotify Helper", &settings).is_err());
        assert!(player_named("Zoom", &settings).is_err());
        assert!(execute(Media::Mute, Some("Teams"), &settings).is_err());
        assert!(execute(Media::Volume(101), None, &settings).is_err());
        for op in [Media::Quieter, Media::Louder, Media::Volume(45)] {
            assert!(execute(op, Some("Spotify"), &settings).is_err());
            assert!(execute(op, Some("Teams"), &settings).is_err());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn player_exclusions_cover_aliases_and_bundle_ids() {
        let mut settings = Settings::default();
        for excluded in ["Apple Music", "AppleMusic", "Music.app", "com.apple.Music"] {
            settings.excluded_apps = vec![excluded.into()];
            assert!(player_named("Music", &settings).is_err());
            assert!(player_named("Apple Music", &settings).is_err());
            assert!(player_named("Spotify", &settings).is_ok());
        }
        settings.excluded_apps = vec!["com.spotify.client".into()];
        assert!(player_named("Spotify", &settings).is_err());
        assert_eq!(
            player_named("Music", &settings).unwrap().label,
            "Apple Music"
        );
    }

    #[test]
    fn ambiguity_and_incomplete_discovery_fail_closed() {
        assert!(select(std::iter::empty::<Result<u8>>()).is_err());
        assert!(select([Ok(1), Ok(2)].into_iter()).is_err());
        assert!(select([Ok(1), Err(Error::new("unavailable"))].into_iter()).is_err());
        assert_eq!(select(std::iter::once(Ok(2))).unwrap(), 2);
    }

    #[test]
    fn relative_volume_stops_at_endpoint_limits() {
        assert_eq!(level(Media::Louder, || Ok(0.5)).unwrap(), 0.6);
        assert_eq!(level(Media::Quieter, || Ok(0.5)).unwrap(), 0.4);
        assert_eq!(level(Media::Quieter, || Ok(0.04)).unwrap(), 0.0);
        assert_eq!(level(Media::Louder, || Ok(0.99)).unwrap(), 1.0);
        assert_eq!(level(Media::Volume(37), || unreachable!()).unwrap(), 0.37);
    }
}
