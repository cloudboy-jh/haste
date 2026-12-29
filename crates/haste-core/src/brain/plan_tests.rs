use super::*;

fn single(text: &str) -> (&'static str, Value) {
    let plan = Direct::plan(text).unwrap();
    assert_eq!(plan.len(), 1, "{text}");
    plan[0].call()
}

#[test]
fn spoken_and_numeric_counts_are_one_verified_batch() {
    for request in [
        "Start three new tabs in Brave Browser",
        "Open three new tabs in Brave",
        "Please open 3 tabs in Brave!",
    ] {
        let plan = Direct::plan(request).unwrap();
        assert_eq!(plan.len(), 1);
        assert_eq!(
            plan[0].call(),
            (
                "browser_tabs",
                json!({"browser":"brave","op":"create","count":3})
            )
        );
        assert!(plan[0]
            .summary(r#"{"completed":2,"requested":3,"summary":"Done"}"#)
            .is_err());
        assert!(plan[0]
            .summary(r#"{"completed":1,"requested":1,"summary":"Done"}"#)
            .is_err());
        assert_eq!(
            plan[0]
                .summary(r#"{"completed":3,"requested":3,"summary":"Opened three tabs."}"#)
                .unwrap(),
            "Opened three tabs."
        );
    }
    assert_eq!(
        single("create twenty new tabs in google chrome").1["count"],
        20
    );
}

#[test]
fn ordered_commands_carry_the_named_browser() {
    let plan = Direct::plan(
        "Launch Chrome, then open two tabs and switch to the second tab; reload and then list tabs",
    )
    .unwrap();
    let calls: Vec<_> = plan.iter().map(Direct::call).collect();
    assert_eq!(
        calls,
        vec![
            (
                "browser_tabs",
                json!({"browser":"chrome","op":"create","count":2})
            ),
            (
                "browser_tabs",
                json!({"browser":"chrome","op":"switch","count":1,"index":2})
            ),
            (
                "browser_tabs",
                json!({"browser":"chrome","op":"reload","count":1})
            ),
            (
                "browser_tabs",
                json!({"browser":"chrome","op":"list","count":1})
            ),
        ]
    );
}

#[test]
fn navigation_stays_in_the_requested_browser_preserving_case_and_query() {
    let plan =
        Direct::plan("Open https://example.org/A;b?X=Y&z=3 and localhost:3000/MyPage in Chrome")
            .unwrap();
    for (action, url) in plan.iter().zip([
        "https://example.org/A;b?X=Y&z=3",
        "http://localhost:3000/MyPage",
    ]) {
        assert_eq!(
            action.call(),
            (
                "browser_tabs",
                json!({"op":"navigate","url":url,"count":1,"browser":"chrome"})
            )
        );
    }
    assert_eq!(plan.len(), 2);
    assert_eq!(
        single("open two tabs with GitHub in Brave").1,
        json!({"browser":"brave","op":"create","url":"https://github.com/","count":2})
    );
    assert_eq!(
        single("find my localhost tab in Chrome").1["op"],
        "localhost"
    );
}

#[test]
fn shortcuts_are_semantic_or_blocked_without_forwarding_input() {
    assert_eq!(
        single("press ctrl+shift+tab in Chrome").1["direction"],
        "previous"
    );
    assert_eq!(single("ctrl+9 in Brave").1["direction"], "last");
    assert_eq!(
        single("press control s"),
        ("native_action", json!({"op":"shortcut","keys":"ctrl+s"}))
    );
    for text in [
        "open Brave and press win+r",
        "focus Notepad",
        "open Spotify and focus Brave",
    ] {
        assert!(Direct::plan(text).is_none(), "{text}");
        assert!(Plan::parse(text).is_err(), "{text}");
    }
}

#[test]
fn clipboard_writes_are_literal_not_executable() {
    assert_eq!(
        single("copy to clipboard: A and B; then close tab!"),
        (
            "clipboard_write",
            json!({"text":"A and B; then close tab!"})
        )
    );
    assert_eq!(
        single("copy Hello and Goodbye to the clipboard").1["text"],
        "Hello and Goodbye"
    );
    assert_eq!(single("read my clipboard"), ("clipboard_read", json!({})));
}

#[test]
fn invalid_targets_counts_and_unrecognized_steps_do_not_produce_partial_plans() {
    for text in [
        "open Brave and run calc.exe",
        "open zero tabs in Chrome",
        "open 21 tabs in Brave",
        "open -2 tabs in Brave",
        "close all tabs",
        "switch to tab 0 in Chrome",
        "open tabs in Firefox",
        "open Firefox and create 3 tabs",
        "open https://user:pass@example.org in Brave",
        "open file:///abc in Brave",
        "type my password",
        "copy",
        "paste",
        "copy to clipboard:",
        "open three tabs in Brave and delete my files",
        "open Opera and create three tabs",
    ] {
        assert!(Direct::plan(text).is_none(), "{text}");
    }
}

#[test]
fn everyday_commands_use_the_connected_browser_and_pointer_display() {
    for text in [
        "Open Spotify",
        "Please launch Spotify Music",
        "Open up my Spotify app",
    ] {
        assert_eq!(single(text), ("launch_app", json!({"name":"spotify.exe"})));
    }
    for (text, destination) in [
        ("Move Spotify to display two", "display two"),
        ("Bring Spotify here", "this"),
    ] {
        assert_eq!(
            single(text),
            (
                "native_action",
                json!({"op":"move","application":"spotify","monitor":destination})
            )
        );
    }
    for (text, op, count) in [
        ("Find my localhost tab", "localhost", 1),
        ("Close the last two tabs", "close", 2),
        ("Reopen my last tab", "reopen", 1),
    ] {
        let (name, args) = single(text);
        assert_eq!(name, "browser_tabs");
        assert_eq!(args["op"], op);
        assert_eq!(args["count"], count);
        assert!(args.get("url").is_none());
    }
}

#[test]
fn browser_commands_keep_the_requested_identity_and_count() {
    assert_eq!(
        single("Could you please open my Brave browser and create three tabs?"),
        (
            "browser_tabs",
            json!({"browser":"brave","op":"create","count":3})
        )
    );
    let distinct = Direct::plan("Open Chrome and create three tabs in Brave").unwrap();
    assert_eq!(
        distinct[0].call(),
        ("launch_app", json!({"name":"chrome.exe"}))
    );
    assert_eq!(distinct[1].call().1["browser"], "brave");
    for (text, expected) in [
        (
            "Close the last two tabs in Brave",
            json!({"op":"close","direction":"last","count":2,"browser":"brave"}),
        ),
        (
            "Close my last tab in Chrome",
            json!({"op":"close","direction":"last","count":1,"browser":"chrome"}),
        ),
        (
            "Reopen my last tab in Chrome",
            json!({"op":"reopen","count":1,"browser":"chrome"}),
        ),
        (
            "Restore the last closed tab in Brave",
            json!({"op":"reopen","count":1,"browser":"brave"}),
        ),
        (
            "Find my local host tab in Brave",
            json!({"op":"localhost","count":1,"browser":"brave"}),
        ),
    ] {
        assert_eq!(single(text), ("browser_tabs", expected), "{text}");
    }
    for text in [
        "close the last zero tabs",
        "close the last 21 tabs",
        "open Brave and close the last tabs",
    ] {
        assert!(Plan::parse(text).is_err(), "{text}");
    }
}

#[test]
fn conversational_inventory_and_media_are_ordered_local_actions() {
    for text in [
        "What's running on my Mac?",
        "Could you show me what apps are running on my Mac?",
        "Would you please tell me which applications are currently open on this Mac?",
        "Um, can you list all my running apps for me, please?",
        "What’s running on my Mac right now?",
    ] {
        let Some(Plan::Steps(steps)) = Plan::parse(text).unwrap() else {
            panic!("{text}")
        };
        assert!(
            matches!(
                steps.as_slice(),
                [Direct::Local(Command::Report(Report::Apps))]
            ),
            "{text}"
        );
    }
    let text = "Uh, please pause Spotify and then turn it down a little, and show me what apps are running on my Mac?";
    let Some(Plan::Steps(steps)) = Plan::parse(text).unwrap() else {
        panic!("{text}")
    };
    assert_eq!(
        steps.iter().map(Direct::call).collect::<Vec<_>>(),
        [
            ("media_control", json!({"op":"pause","player":"spotify"})),
            ("media_control", json!({"op":"quieter","player":"spotify"})),
            ("desktop_report", json!({"about":"apps"})),
        ]
    );
    for (text, op, player) in [
        (
            "Could you turn Spotify down a little?",
            json!("quieter"),
            json!("spotify"),
        ),
        (
            "Set Spotify’s volume to thirty-five percent",
            json!({"volume":35}),
            json!("spotify"),
        ),
        (
            "Set the volume in Apple Music to 0%",
            json!({"volume":0}),
            json!("apple music"),
        ),
        (
            "Turn the speaker volume down a bit",
            json!("quieter"),
            Value::Null,
        ),
        (
            "Set speaker volume to 100%",
            json!({"volume":100}),
            Value::Null,
        ),
    ] {
        assert_eq!(
            single(text),
            ("media_control", json!({"op":op,"player":player})),
            "{text}"
        );
    }
}

#[test]
fn explicit_repairs_replace_one_command_and_never_rewrite_payloads() {
    for (heard, intended) in [
        (
            "Pause Spotify — actually, resume Spotify.",
            "resume Spotify",
        ),
        (
            "Pause Spotify, no, I meant Apple Music.",
            "pause Apple Music",
        ),
        (
            "Set Spotify volume to 80, sorry, forty percent",
            "set Spotify volume to 40%",
        ),
        ("Open Steam, scratch that, open Spotify", "open Spotify"),
        ("Please pause, pause Spotify", "pause Spotify"),
    ] {
        assert_eq!(single(heard), single(intended), "{heard}");
    }
    let text = "Wait, no, actually resume Spotify and close the slow ones!";
    assert_eq!(
        single(&format!("Could you copy to clipboard: {text}")).1["text"],
        text
    );
    let steps = Direct::plan(&format!("pause Spotify then copy to clipboard: {text}")).unwrap();
    assert_eq!(steps[1].call().1["text"], text);
    assert_eq!(
        single("open https://example.org/Actually?no=1 in Chrome").1["url"],
        "https://example.org/Actually?no=1"
    );
}

#[test]
fn ambiguity_interruptions_and_malformed_chains_are_not_planner_requests() {
    for text in [
        "What's running on my Mac and close the slow ones?",
        "Show me what apps are running, then close them",
        "Pause Spotify and close the slow one",
        "Open Spotify and close it",
        "Pause Spotify and delete my downloads",
        "Do something vague and pause Spotify",
        "List apps and turn it down",
        "Pause Spotify and set its volume to 101%",
        "Turn Spotify down or up",
        "Pause Spotify, no",
        "Pause Spotify, actually send it",
        "Pause Spotify — wait, don't do that",
        "Open Spotify, never mind",
        "Open Spotify then quit Steam, actually open Brave",
        "Wait, don't send that",
    ] {
        assert!(Plan::parse(text).is_err(), "{text}");
    }
}

#[test]
fn editor_commands_are_not_arbitrary_paths_or_ordinary_launches() {
    for text in [
        "Open my project in VS Code",
        "Would you open the project in Visual Studio Code, please?",
        "Launch my project in V S Code.",
    ] {
        assert_eq!(
            single(text),
            ("launch_app", json!({"name":"code.exe","project":true}))
        );
    }
    for text in [
        "Open my project in Brave",
        "Open my project in VS Code on display 2",
        "Open C:\\work in VS Code",
        "Open my project in VS Code and execute the build",
    ] {
        assert!(Plan::parse(text).is_err(), "{text}");
    }
}
