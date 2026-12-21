//! Permission checks never prompt. Only a UI action enters `request_permission`.
use super::{accessibility_trusted, permission_bundle};
use std::ffi::{c_char, CStr, CString};
use std::os::unix::ffi::OsStrExt;

extern "C" {
    fn haste_microphone_status() -> i32;
    fn haste_screen_recording_trusted() -> bool;
    fn haste_macos_version(major: *mut i32, minor: *mut i32);
    fn haste_guide_request(
        anchor: *const c_char,
        title: *const c_char,
        bundle: *const c_char,
        action: Action,
        granted: extern "C" fn() -> bool,
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicrophoneStatus {
    NotDetermined,
    Restricted,
    Denied,
    Authorized,
}

impl MicrophoneStatus {
    pub fn denied(self) -> bool {
        matches!(self, Self::Denied | Self::Restricted)
    }
}

pub fn microphone_status() -> MicrophoneStatus {
    // AVAuthorizationStatus, not TCC's (different) preflight values.
    match unsafe { haste_microphone_status() } {
        0 => MicrophoneStatus::NotDetermined,
        2 => MicrophoneStatus::Denied,
        3 => MicrophoneStatus::Authorized,
        _ => MicrophoneStatus::Restricted,
    }
}

pub fn screen_recording_trusted() -> bool {
    unsafe { haste_screen_recording_trusted() }
}

fn version() -> (i32, i32) {
    let (mut major, mut minor) = (0, 0);
    unsafe { haste_macos_version(&mut major, &mut minor) };
    (major, minor)
}

// Also used by the native panel in guide.m.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Drag = 0,
    Add = 1,
    Switch = 2,
    Restricted = 3,
    AskMicrophone = 4,
}

struct Pane {
    anchor: &'static CStr,
    title: &'static str,
    action: Action,
}

fn accessibility(version: (i32, i32)) -> Pane {
    let (title, action) = if version >= (27, 3) {
        ("System & App Protection Override", Action::Add)
    } else if version >= (27, 0) {
        ("Device Control and Data Access", Action::Drag)
    } else {
        ("Accessibility", Action::Drag)
    };
    Pane {
        anchor: c"Privacy_Accessibility",
        title,
        action,
    }
}

fn screen(version: (i32, i32)) -> Pane {
    Pane {
        anchor: c"Privacy_ScreenCapture",
        title: if version >= (14, 0) {
            "Screen & System Audio Recording"
        } else {
            "Screen Recording"
        },
        action: Action::Drag,
    }
}

fn microphone(status: MicrophoneStatus) -> Option<Pane> {
    Some(Pane {
        anchor: c"Privacy_Microphone",
        title: "Microphone",
        action: match status {
            MicrophoneStatus::NotDetermined => Action::AskMicrophone,
            MicrophoneStatus::Denied => Action::Switch,
            MicrophoneStatus::Restricted => Action::Restricted,
            MicrophoneStatus::Authorized => return None,
        },
    })
}

/// Permission names and current Privacy & Security locations for `haste doctor`.
pub fn permissions() -> [(&'static str, bool, String); 3] {
    let version = version();
    let location = |name: &str| format!("System Settings → Privacy & Security → {name}");
    [
        (
            "Accessibility",
            accessibility_trusted(),
            location(accessibility(version).title),
        ),
        ("Microphone", mic_granted(), location("Microphone")),
        (
            "Screen Recording",
            screen_recording_trusted(),
            location(screen(version).title),
        ),
    ]
}

extern "C" fn ax_granted() -> bool {
    accessibility_trusted()
}

extern "C" fn mic_granted() -> bool {
    microphone_status() == MicrophoneStatus::Authorized
}

extern "C" fn screen_granted() -> bool {
    screen_recording_trusted()
}

/// Called on the main thread from a grant or repair button, never on startup.
pub fn request_permission(anchor: &str) {
    if cfg!(test) || std::env::var_os("HASTE_PREVIEW").is_some() {
        return;
    }
    let (pane, granted): (Pane, extern "C" fn() -> bool) = match anchor {
        "accessibility" if !ax_granted() => (accessibility(version()), ax_granted),
        "screen" if !screen_granted() => (screen(version()), screen_granted),
        "microphone" => {
            let Some(pane) = microphone(microphone_status()) else {
                return;
            };
            (pane, mic_granted)
        }
        _ => return,
    };
    let bundle =
        permission_bundle().and_then(|path| CString::new(path.as_os_str().as_bytes()).ok());
    let title = CString::new(pane.title).unwrap();
    // The bridge copies all strings before returning. The static callback is
    // retained until the panel closes and uses the same check as Settings.
    unsafe {
        haste_guide_request(
            pane.anchor.as_ptr(),
            title.as_ptr(),
            bundle
                .as_ref()
                .map_or(std::ptr::null(), |path| path.as_ptr()),
            pane.action,
            granted,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_guide_drag_changes_at_the_protected_list_boundary() {
        assert_eq!(accessibility((26, 6)).title, "Accessibility");
        let renamed = accessibility((27, 2));
        assert_eq!(renamed.title, "Device Control and Data Access");
        assert_eq!(renamed.action, Action::Drag);
        let protected = accessibility((27, 3));
        assert_eq!(protected.title, "System & App Protection Override");
        assert_eq!(protected.action, Action::Add);
        assert_eq!(protected.anchor, renamed.anchor);
        assert_eq!(accessibility((28, 0)).action, Action::Add);
        assert_eq!(screen((27, 3)).action, Action::Drag);
        assert_eq!(screen((13, 6)).title, "Screen Recording");
    }

    #[test]
    fn permission_guide_only_prompts_for_an_undecided_microphone() {
        use MicrophoneStatus::*;
        assert!(!NotDetermined.denied());
        assert_eq!(
            microphone(NotDetermined).unwrap().action,
            Action::AskMicrophone
        );
        assert!(Denied.denied());
        assert_eq!(microphone(Denied).unwrap().action, Action::Switch);
        assert!(Restricted.denied());
        assert_eq!(microphone(Restricted).unwrap().action, Action::Restricted);
        assert!(!Authorized.denied());
        assert!(microphone(Authorized).is_none());
    }
}
