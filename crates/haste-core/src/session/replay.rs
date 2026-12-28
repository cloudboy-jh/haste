//! Interpret a fresh command without a microphone, provider, desktop lookup,
//! task, or history write. A plan is not a claim that its targets exist.
use super::conversation::{classify, Intent};
use crate::brain::{understand, Plan};
use serde_json::{json, Value};

pub fn replay(text: &str) -> Value {
    if super::dictated(text).is_some() {
        return json!({"route":"dictation"});
    }
    let (intent, text) = classify(text, false);
    if crate::brain::local_question(text) {
        return json!({"route":"conversation"});
    }
    match intent {
        Intent::Local(_) | Intent::Status => return json!({"route":"conversation"}),
        Intent::Question => return json!({"route":"question"}),
        Intent::Command => {}
    }
    #[cfg(target_os = "macos")]
    if super::chat::parse(text).is_some() {
        return json!({"route":"direct","actions":[{"action":"browser_chat"}]});
    }
    let isolated = text.strip_prefix("isolated browser: ");
    match understand(text, isolated) {
        Err(e) => json!({"route":"clarify", "reason":e.message}),
        Ok(None) => json!({"route":"planner"}),
        Ok(Some(Plan::Apps(names))) => json!({"route":"apps", "names":names}),
        Ok(Some(Plan::Repositories {
            names,
            browser,
            monitor,
        })) => {
            json!({"route":"repositories", "names":names, "browser":browser, "monitor":monitor})
        }
        Ok(Some(Plan::Steps(steps))) => {
            let actions: Vec<_> = steps
                .iter()
                .map(|step| {
                    let (action, args) = step.call();
                    if action == "clipboard_write" {
                        json!({"action":action})
                    } else {
                        json!({"action":action, "args":args})
                    }
                })
                .collect();
            json!({"route":"direct", "actions":actions})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictation_is_not_a_command_or_a_replay_disclosure() {
        for text in [
            "Dictate",
            "Dictate.",
            "DICTATE: Open Spotify",
            "Dictate send that",
            "Haste, dictate send that",
        ] {
            assert_eq!(replay(text), json!({"route":"dictation"}));
        }
        assert_eq!(
            super::super::dictated("Dictate, Hello  World!"),
            Some("Hello  World!")
        );
        assert_eq!(super::super::dictated("Dictated text"), None);
    }

    #[test]
    fn addressing_haste_preserves_commands_questions_and_literal_arguments() {
        for (address, body) in [
            ("Haste, ", "open Spotify"),
            ("HASTE: ", "What is a mutex?"),
            ("haste ", "Copy to clipboard: Hi, Zoë?!"),
        ] {
            assert_eq!(replay(&format!("{address}{body}")), replay(body));
        }
    }

    fn one(text: &str, action: &str) -> Value {
        let result = replay(text);
        let actions = result["actions"]
            .as_array()
            .unwrap_or_else(|| panic!("{text}: {result}"));
        assert_eq!(actions.len(), 1, "{text}: {result}");
        assert_eq!(actions[0]["action"], action, "{text}: {result}");
        actions[0]["args"].clone()
    }

    #[test]
    fn everyday_suggestions_and_spoken_labels_keep_their_routes() {
        for text in [
            "Show my tasks",
            "Hey Haste, could you show me all my active tasks, please?",
            "Haste, what's the status of my tasks?",
            "What can you do?",
            "What can you do for me, Haste?",
            "Can you hear me?",
            "Check my microphone",
        ] {
            assert_eq!(replay(text)["route"], "conversation", "{text}");
        }
        for (text, report) in [
            ("What’s running?", "apps"),
            ("Check running apps", "apps"),
            ("Hey Haste, what's running on my Mac right now?", "apps"),
            ("How many displays?", "displays"),
            ("Check connected displays", "displays"),
            ("Could you tell me how many monitors do I have?", "displays"),
            #[cfg(target_os = "macos")]
            ("What’s playing?", "playing"),
            #[cfg(target_os = "macos")]
            ("Check what’s playing", "playing"),
            #[cfg(target_os = "macos")]
            ("What is currently playing?", "playing"),
        ] {
            assert_eq!(
                one(text, "desktop_report"),
                json!({"about":report}),
                "{text}"
            );
        }
        for text in [
            "Open one new tab in Brave",
            "Open a new Brave tab",
            "Hey Haste, please open 1 blank tab in Brave.",
        ] {
            assert_eq!(
                one(text, "browser_tabs"),
                json!({"op":"create","browser":"brave","count":1}),
                "{text}"
            );
        }
    }

    #[test]
    fn machine_questions_and_follow_on_actions_stay_on_the_local_route() {
        for (text, about) in [
            ("What's my uptime on this machine", "uptime"),
            ("Hey Haste, how long has this computer been on?", "uptime"),
            ("How long has my Mac been running?", "uptime"),
            ("Could you check my system up time for me?", "uptime"),
            ("What’s my Mac’s current CPU usage?", "cpu"),
            ("How much CPU is this machine using?", "cpu"),
            ("How much of my RAM is in use?", "memory"),
            ("Show me my memory usage", "memory"),
            ("How much free disk space do I have?", "storage"),
            ("How much storage is left on my computer?", "storage"),
            ("Check battery charge", "battery"),
            ("Am I connected?", "network"),
            ("Check network status", "network"),
            ("What's running on my Mac", "apps"),
            ("How many screens do I have?", "displays"),
        ] {
            assert_eq!(
                one(text, "desktop_report"),
                json!({"about":about}),
                "{text}"
            );
        }
        assert_eq!(
            replay("Check CPU usage and memory usage")["actions"],
            json!([
                {"action":"desktop_report","args":{"about":"cpu"}},
                {"action":"desktop_report","args":{"about":"memory"}},
            ])
        );
        for text in [
            "What’s my GPU temperature?",
            "Show my battery health",
            "How much memory is Safari using?",
            "What's the uptime on my server?",
            "Check my Wi-Fi speed",
            "Open Safari and check my fan speed",
            "What's my CPU usage and delete my downloads",
        ] {
            assert_eq!(replay(text)["route"], "clarify", "{text}");
        }
        for text in ["What is RAM?", "What is uptime?", "How does a CPU work?"] {
            assert_eq!(replay(text)["route"], "question", "{text}");
        }
        assert_eq!(replay("Dictate what’s my uptime")["route"], "dictation");
        assert_eq!(
            replay("Copy to clipboard: Check CPU usage")["actions"],
            json!([{"action":"clipboard_write"}])
        );
    }

    #[test]
    fn task_status_does_not_swallow_launches_payloads_or_other_actions() {
        assert!(crate::brain::known("Show my tasks"));
        for text in ["Open Tasks", "Launch my Tasks app", "Show the Tasks app"] {
            assert_eq!(one(text, "launch_app")["name"], "tasks", "{text}");
        }
        assert_eq!(
            one("Show Task Manager", "launch_app")["name"],
            "task manager"
        );
        assert_eq!(replay("Dictate show my tasks")["route"], "dictation");
        assert_eq!(
            replay("Copy to clipboard: Show my tasks")["actions"],
            json!([{"action":"clipboard_write"}])
        );
        for text in [
            "Show my tasks and open Spotify",
            "Show my tasks. Open Spotify.",
            "Open Notes, then show me my tasks",
            "Don't show my tasks",
        ] {
            assert_eq!(replay(text)["route"], "clarify", "{text}");
        }
    }

    #[test]
    fn paraphrases_preserve_the_app_side_and_monitor() {
        for verb in [
            "Slide", "Shift", "Push", "Drag", "Put", "Position", "Move", "Snap",
        ] {
            for (object, app) in [
                ("that app", None),
                ("this window", None),
                ("it", None),
                ("Compi", Some("compi")),
                ("the Brave window", Some("brave")),
            ] {
                for (position, expected) in [
                    ("left half", "left"),
                    ("right side", "right"),
                    ("top left corner", "top_left"),
                    ("bottom right quarter", "bottom_right"),
                ] {
                    for (suffix, monitor) in [("", None), (" on the other monitor", Some("other"))]
                    {
                        let text = format!("Hey Haste, could you please {verb} {object} over to the {position}{suffix} for me?");
                        let args = one(&text, "arrange_window");
                        assert_eq!(
                            args,
                            json!({"layout":expected,"application":app,"monitor":monitor}),
                            "{text}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn held_out_phrasings_keep_exact_intent_and_arguments() {
        for (text, target) in [
            ("Split window right", None),
            ("Split that app right", None),
            ("Move copy split right", Some("copy")),
            ("Move compy split right", Some("compy")),
        ] {
            assert_eq!(
                one(text, "arrange_window"),
                json!({"application":target,"layout":"right","monitor":null})
            );
        }
        for text in [
            "Move this window to the other monitor",
            "Move that app over to the other display",
            "Send it across to my other screen",
            "Can you transfer the current window to the other monitor?",
        ] {
            assert_eq!(
                one(text, "native_action"),
                json!({"op":"move","monitor":"other"}),
                "{text}"
            );
        }
        for (text, target, layout) in [
            (
                "Move this to the right half of the other monitor",
                None,
                "right",
            ),
            (
                "Put that window over on the left side of my other screen",
                None,
                "left",
            ),
            (
                "Slide Visual Studio Code to the right on the other display",
                Some("visual studio code"),
                "right",
            ),
            (
                "Could you shove Safari to the left side of the other monitor?",
                Some("safari"),
                "left",
            ),
        ] {
            assert_eq!(
                one(text, "arrange_window"),
                json!({"application":target,"layout":layout,"monitor":"other"}),
                "{text}"
            );
        }
        for (text, layout) in [
            ("Make that app take up the entire screen", "maximize"),
            ("Put this window in the middle of my screen", "center"),
            ("Return that app to its original size", "restore"),
        ] {
            assert_eq!(
                one(text, "arrange_window"),
                json!({"application":null,"layout":layout,"monitor":null})
            );
        }
        assert_eq!(
            one("Could you dial the sound down a bit?", "media_control")["op"],
            "quieter"
        );
        assert_eq!(
            one("Bump the speaker volume up a little", "media_control")["op"],
            "louder"
        );
        assert_eq!(
            one("Continue playing music on Spotify", "media_control"),
            json!({"op":"play","player":"spotify"})
        );
        assert_eq!(
            one("Continue playing music on Apple Music", "media_control"),
            json!({"op":"play","player":"apple music"})
        );
        assert_eq!(
            one("Fire up Brave please", "launch_app")["name"],
            "brave.exe"
        );
        assert_eq!(
            one("Slide Figma over to the left", "arrange_window")["application"],
            "figma"
        );
        assert_eq!(
            one("Show me all my open tabs in Chrome", "browser_tabs"),
            json!({"op":"list","browser":"chrome","count":1})
        );
    }

    #[test]
    fn no_count_or_browser_is_inferred_from_a_similar_request() {
        for verb in ["Give me", "Get me", "Set up", "Pop open", "Spin up", "Open"] {
            for (spoken, n) in [("two", 2), ("3", 3), ("seven", 7), ("twenty", 20)] {
                for (name, browser) in [("Brave", "brave"), ("Google Chrome", "chrome")] {
                    for kind in ["new", "fresh", "more blank"] {
                        let text = format!("{verb} {spoken} {kind} tabs in {name}, please.");
                        assert_eq!(
                            one(&text, "browser_tabs"),
                            json!({"op":"create","browser":browser,"count":n}),
                            "{text}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn ambiguous_negative_or_mixed_requests_cannot_reach_a_planner_or_action() {
        for text in [
            "Don't open Brave tabs",
            "Do not move this window left",
            "Never slide this app right",
            "Slide this window left or right",
            "Put Brave or Chrome on the left",
            "Move this and that window right",
            "Shift this window to the other monitor then quit",
            "Slide that app to the left unless it's busy",
            "Split window right and delete my files",
            "Give me tabs",
            "Open 90 tabs in Brave",
            "Give me 0 fresh tabs in Brave",
            "Get me three or four tabs in Chrome",
            "Give me -1 tab in Brave",
            "Give me two tabs in Chrome and Brave",
            "Pop open three tabs in Brave then submit",
            "Open tab 1 in Chrome",
            "Spin up tabs three in Brave",
            "Give me two open tabs in Chrome",
            "Slide this window not left",
            "Move that app to the left or right monitor",
            "Open tabs in Brave and Chrome",
            "Turn the volume up or down",
            "Make my microphone volume louder",
            "isolated browser: slide that app over to the left",
        ] {
            let result = replay(text);
            assert_eq!(result["route"], "clarify", "{text}: {result}");
        }
        assert_eq!(replay("What is a browser?")["route"], "question");
        assert_eq!(
            replay("Open GitHub in Chrome and check the console for errors")["route"],
            "planner"
        );
        assert_eq!(replay("Hey Haste, mic check")["route"], "conversation");
        let clipboard = replay("Copy to clipboard: secret and then open Brave");
        assert_eq!(clipboard["actions"], json!([{"action":"clipboard_write"}]));
    }
}
