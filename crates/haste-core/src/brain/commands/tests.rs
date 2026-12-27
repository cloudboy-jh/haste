use super::*;
use crate::brain::{Direct, Plan};

fn command(text: &str) -> (&'static str, Value) {
    let Some(Plan::Steps(steps)) = Plan::parse(text).unwrap() else {
        panic!("{text}")
    };
    assert_eq!(steps.len(), 1, "{text}");
    steps[0].call()
}

#[test]
fn logged_transcripts_keep_the_window_slot_separate_from_the_layout() {
    for (text, target) in [
        ("Move copy split left", "copy"),
        ("Move compy split left", "compy"),
        ("Put Compi on the left", "compi"),
        ("Split Compi left", "compi"),
        ("Please snap the Compi window to the left half.", "compi"),
    ] {
        let (name, args) = command(text);
        assert_eq!(name, "arrange_window", "{text}");
        assert_eq!(args["layout"], "left");
        assert_eq!(args["application"], target);
        assert!(args["monitor"].is_null());
    }
    let (name, args) = command("Split window right");
    assert_eq!(name, "arrange_window");
    assert_eq!(args["layout"], "right");
    assert!(args["application"].is_null());
    let (name, args) = command("Move Compi to the left monitor");
    assert_eq!(name, "native_action");
    assert_eq!(args["monitor"], "left");
    let (_, args) = command("Put this window in the top right corner on display two");
    assert_eq!(args["layout"], "top_right");
    assert_eq!(args["monitor"], "display two");
    assert!(args["application"].is_null());
    for (text, layout) in [
        ("Split this window left", "left"),
        ("Tile right", "right"),
        ("Snap Compi top left", "top_left"),
        ("Dock bottom left", "bottom_left"),
        ("Put Compi in the bottom right quarter", "bottom_right"),
        ("Maximize this window", "maximize"),
        ("Restore Compi", "restore"),
        ("Center Compi", "center"),
        ("Split top", "top"),
        ("Split bottom", "bottom"),
    ] {
        assert_eq!(command(text).1["layout"], layout, "{text}");
    }
}

#[test]
fn full_screen_fills_the_requested_windows_work_area() {
    for text in [
        "Move Compi full screen",
        "Move Compi to full-screen.",
        "Put the Compi window in fullscreen",
        "Make Compi full screen",
        "Full screen Compi",
    ] {
        assert_eq!(command(text), command("Maximize Compi"), "{text}");
    }
    for text in [
        "Full screen",
        "Go fullscreen",
        "Make this window full screen",
    ] {
        assert_eq!(command(text), command("Maximize this window"), "{text}");
    }
    assert_eq!(
        command("Move Compi full screen on display two"),
        command("Maximize Compi on display two")
    );
    for text in [
        "Move Compi left or full screen",
        "Move Compi full screen left",
    ] {
        assert!(Plan::parse(text).is_err(), "{text}");
    }
}

#[test]
fn complex_observations_go_to_the_planner_without_running_a_prefix() {
    assert!(
        Plan::parse("Open GitHub in Chrome and check the console for errors")
            .unwrap()
            .is_none()
    );
    assert!(Plan::parse("Open 30 tabs in Chrome and check the console for errors").is_err());
    assert!(Plan::parse("Open GitHub in Chrome and check the clipboard").is_err());
}

#[test]
fn preferences_never_become_external_launches() {
    for (text, page) in [
        ("Open Haste Settings", "general"),
        ("Show your preferences", "general"),
        ("Open Haste's history", "history"),
        ("Show Haste microphone settings", "microphone"),
    ] {
        assert_eq!(command(text), ("haste_settings", json!({"page":page})));
    }
    assert_eq!(command("Open System Settings").0, "launch_app");
    let Some(Plan::Steps(steps)) = Plan::parse("Open Haste Settings and open Spotify").unwrap()
    else {
        panic!()
    };
    assert_eq!(steps[0].call().0, "haste_settings");
    assert_eq!(steps[1].call().1["name"], "spotify.exe");
}

#[test]
fn explicit_playback_does_not_turn_into_app_launch_or_mic_controls() {
    assert_eq!(
        command("Pause Spotify"),
        ("media_control", json!({"op":"pause", "player":"spotify"}))
    );
    assert_eq!(command("Resume Apple Music").1["player"], "apple music");
    for (text, op) in [
        ("Spotify pause.", "pause"),
        ("Spotify play", "play"),
        ("spotify next", "next"),
    ] {
        assert_eq!(
            command(text),
            ("media_control", json!({"op":op, "player":"spotify"}))
        );
    }
    assert_eq!(command("Skip track on Spotify").1["op"], "next");
    assert_eq!(
        command("Next track in Apple Music"),
        (
            "media_control",
            json!({"op":"next", "player":"apple music"})
        )
    );
    assert_eq!(command("Previous track").1["op"], "previous");
    for (text, volume) in [
        ("Set volume to 40 percent", 40),
        ("volume 0%", 0),
        ("set the volume to 100", 100),
    ] {
        assert_eq!(command(text).1["op"]["volume"], volume);
    }
    for text in [
        "Mute my microphone",
        "Mute Zoom",
        "volume 101%",
        "set volume to -1",
        "pause Spotify or Apple Music",
        "split left or right",
    ] {
        assert!(Plan::parse(text).is_err(), "{text}");
    }
    for text in [
        "Don't pause Spotify",
        "Play a video about Spotify",
        "copy",
        "Open copy",
    ] {
        assert!(Direct::plan(text).is_none(), "{text}");
    }
    assert_eq!(
        command("copy Pause Spotify to clipboard").0,
        "clipboard_write"
    );
}
