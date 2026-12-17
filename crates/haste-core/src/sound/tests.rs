use super::*;
use Cue::*;

const CUES: [Cue; 8] = [
    Listen, Release, Accepted, Complete, Approval, Error, Inserted, Cancelled,
];

#[test]
fn profiles_and_group_mutes_are_independent() {
    let mut sound: SoundSettings = serde_json::from_str(r#"{"volume":37}"#).unwrap();
    assert_eq!(sound.level(Accepted), None);
    assert_eq!(sound.level(Cancelled), Some(0));
    for cue in [Listen, Release, Complete, Inserted, Approval, Error] {
        assert_eq!(sound.level(cue), Some(37));
    }

    sound.profile = "standard".into();
    assert!(CUES.iter().all(|&cue| sound.level(cue) == Some(37)));
    sound.listening = false;
    assert_eq!(sound.level(Listen), None);
    assert_eq!(sound.level(Release), None);
    assert_eq!(sound.level(Complete), Some(37));
    sound.completion = false;
    for cue in [Accepted, Complete, Inserted] {
        assert_eq!(sound.level(cue), None);
    }
    assert_eq!(sound.level(Cancelled), Some(0));
    assert_eq!(sound.level(Approval), Some(37));
    sound.alerts = false;
    assert_eq!(sound.level(Approval), None);
    assert_eq!(sound.level(Error), None);
}

#[test]
fn master_mutes_and_unknown_profiles_never_start_a_tone() {
    let mut sound = SoundSettings {
        volume: u8::MAX,
        ..SoundSettings::default()
    };
    assert_eq!(sound.level(Listen), Some(100));
    for profile in ["silent", "unrecognised"] {
        sound.profile = profile.into();
        assert!(CUES.iter().all(|&cue| sound.level(cue) == Some(0)));
    }
    sound.profile = "standard".into();
    sound.enabled = false;
    assert_eq!(sound.level(Error), Some(0));
    sound.enabled = true;
    sound.volume = 0;
    assert_eq!(sound.level(Listen), Some(0));
}

#[test]
fn meeting_check_fails_closed_and_is_skipped_when_disabled() {
    let mut request = Request {
        cue: Listen,
        level: 25,
        suppress_meetings: true,
        at: Instant::now(),
    };
    assert!(!request.allowed(|| None));
    assert!(!request.allowed(|| Some(true)));
    assert!(request.allowed(|| Some(false)));
    request.suppress_meetings = false;
    assert!(request.allowed(|| panic!("probe should not run")));
}

#[test]
fn coalesces_duplicates_and_fast_acceptance_but_not_an_alert() {
    let at = Instant::now();
    let mut next = Request {
        cue: Accepted,
        level: 25,
        suppress_meetings: true,
        at: at + Duration::from_millis(110),
    };
    assert!(next.redundant(Some((Release, at))));
    next.cue = Error;
    assert!(!next.redundant(Some((Release, at))));
    assert!(next.redundant(Some((Error, at))));
    next.at += Duration::from_secs(1);
    assert!(!next.redundant(Some((Error, at))));
}

#[test]
fn every_cue_fades_from_and_to_silence_with_bounded_peak_and_slope() {
    for rate in [44_100, 48_000, 96_000] {
        for cue in CUES {
            let mut voice = Voice::new(rate);
            voice.interrupt(cue, 100);
            let mut last = voice.sample();
            assert_eq!(last, 0.0);
            let mut peak = 0.0f32;
            for _ in 0..rate / 4 {
                let value = voice.sample();
                assert!(
                    (value - last).abs() < 0.035,
                    "{cue:?}: discontinuity at {rate} Hz"
                );
                peak = peak.max(value.abs());
                last = value;
            }
            assert!((0.05..=0.22).contains(&peak), "{cue:?} peak: {peak}");
            assert_eq!(last, 0.0);
        }
    }
}

#[test]
fn interrupted_cues_fade_once_then_only_the_newest_plays() {
    let mut voice = Voice::new(48_000);
    voice.interrupt(Complete, 100);
    let mut previous = 0.0;
    for _ in 0..920 {
        previous = voice.sample();
    }
    assert!(previous.abs() > 0.05);
    voice.interrupt(Approval, 100);
    for frame in 0..240 {
        if frame == 100 {
            voice.interrupt(Inserted, 50);
        }
        let value = voice.sample();
        assert!((value - previous).abs() < 0.025);
        previous = value;
    }
    assert_eq!(previous, 0.0);
    let mut expected = Voice::new(48_000);
    expected.interrupt(Inserted, 50);
    for _ in 0..12_000 {
        assert_eq!(voice.sample(), expected.sample());
    }
}

#[test]
fn silent_cancellation_replaces_even_a_pending_tone() {
    let mut voice = Voice::new(48_000);
    voice.interrupt(Error, 100);
    for _ in 0..700 {
        voice.sample();
    }
    voice.interrupt(Approval, 100);
    voice.interrupt(Cancelled, 0);
    for _ in 0..240 {
        voice.sample();
    }
    for _ in 0..12_000 {
        assert_eq!(voice.sample(), 0.0);
    }
}
