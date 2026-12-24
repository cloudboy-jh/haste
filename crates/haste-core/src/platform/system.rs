//! Local, on-demand system information. No streams, audio samples or device settings.

#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod inventory;
#[cfg(windows)]
pub(crate) use inventory::windows_version;

/// A snapshot for the local Profile view. Run on a background worker.
pub fn profile() -> Vec<(String, String)> {
    #[cfg(windows)]
    {
        let mut rows = inventory::hardware();
        audio::append_profile(&mut rows);
        rows
    }
    #[cfg(not(windows))]
    {
        vec![
            ("System".into(), std::env::consts::OS.into()),
            ("Architecture".into(), std::env::consts::ARCH.into()),
        ]
    }
}

/// Any other process using a microphone counts, including browser audio services.
/// `None` means that we could not rule it out.
pub fn meeting_active() -> Option<bool> {
    #[cfg(windows)]
    return audio::active(Activity::OtherCapture);
    #[cfg(not(windows))]
    None
}

/// Does this PID own an active render session? This does not measure loudness.
pub fn playing(pid: u32) -> Option<bool> {
    if pid == 0 {
        return None;
    }
    #[cfg(windows)]
    return audio::active(Activity::Playback(pid));
    #[cfg(not(windows))]
    None
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy)]
enum Activity {
    OtherCapture,
    Playback(u32),
}

#[cfg(any(windows, test))]
impl Activity {
    fn matches(self, owner: u32) -> bool {
        match self {
            Self::OtherCapture => owner != std::process::id(),
            Self::Playback(pid) => owner == pid,
        }
    }
}

// Unplugging one endpoint must neither hide activity on the next nor turn an
// incomplete scan into an all-clear. Apply this at both levels of the scan.
#[cfg(any(windows, test))]
fn any_active(results: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut answer = Some(false);
    for result in results {
        match result {
            Some(true) => return Some(true),
            None => answer = None,
            Some(false) => (),
        }
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    #[ignore = "read-only: requires an unlocked desktop with a left display and right primary"]
    fn dual_display_profile() {
        assert!(crate::platform::workspace::interactive());
        let screens = crate::platform::workspace::displays();
        let left = crate::platform::workspace::resolve_display("left", None).unwrap();
        let primary = crate::platform::workspace::resolve_display("primary", None).unwrap();
        assert!(left.x + left.width as i32 <= primary.x);
        let rows = crate::system_profile(&crate::storage::Settings::default());
        assert_eq!(
            rows.iter()
                .filter(|(k, _)| k.starts_with("Display "))
                .count(),
            screens.len()
        );
        eprintln!("Displays: {screens:?}; profile fields: {}", rows.len());
    }

    #[test]
    fn a_disappearing_endpoint_cannot_hide_a_meeting_or_prove_silence() {
        assert_eq!(any_active([None, Some(false), Some(true)]), Some(true));
        assert_eq!(any_active([Some(false), None, Some(false)]), None);
        assert_eq!(any_active([]), Some(false));
    }

    #[test]
    fn only_our_capture_is_exempt_and_playback_is_process_specific() {
        let me = std::process::id();
        let browser = if me == 1 { 2 } else { 1 };
        let capture = Activity::OtherCapture;
        assert!(!capture.matches(me));
        assert!(capture.matches(browser));
        assert!(!Activity::Playback(browser).matches(me));
        assert!(Activity::Playback(browser).matches(browser));
    }
}
