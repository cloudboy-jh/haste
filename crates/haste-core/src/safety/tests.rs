use super::*;
use crate::storage::default_excluded_apps;
use serde_json::json;

fn gate(policy: ApprovalPolicy) -> DefaultGate {
    DefaultGate::with_resolver(
        policy,
        default_dev_surfaces(),
        default_excluded_apps(),
        |pid| {
            Some(
                match pid {
                    1 => "brave.exe",
                    2 => r"C:\Tools\Slack.exe",
                    3 => "SLACK.EXE",
                    4 => "notes.exe",
                    5 => r"C:\Tools\Bitwarden.EXE",
                    6 => "Consent.exe",
                    _ => return None,
                }
                .into(),
            )
        },
    )
}

#[test]
fn app_filters_find_windows_but_cannot_authorize_input() {
    let gate = gate(ApprovalPolicy::Autonomous);
    let filter = json!({"app":"Spotify","on_screen_only":false});
    assert_eq!(gate.decide("list_windows", &filter), Decision::Allow);
    for (tool, args) in [
        ("list_windows", json!({"app":"Bitwarden"})),
        (
            "list_windows",
            json!({"app":"Spotify","screenshot_out_file":"out"}),
        ),
        ("click", json!({"app":"Spotify","pid":1})),
        ("native_action", json!({"op":"move","pid":1})),
        ("native_action", json!({"op":"move","pid":5,"window_id":3})),
    ] {
        assert!(matches!(gate.decide(tool, &args), Decision::Deny(_)));
    }
}

#[test]
fn routine_actions_dont_treat_content_as_intent() {
    let gate = gate(ApprovalPolicy::Autonomous);
    for (tool, args) in [
        ("launch_app", json!({"name":"brave.exe"})),
        (
            "cdp_navigate",
            json!({"url":"https://example.org/checkout?q=delete"}),
        ),
        (
            "cdp_type",
            json!({"text":"How to delete my order?", "selector":"#payment"}),
        ),
        (
            "type_text",
            json!({"target":{"kind":"window","pid":2},"text":"publish"}),
        ),
        (
            "click",
            json!({"pid":4,"element_label":"Show payload", "window_title":"Checkout bug"}),
        ),
    ] {
        assert_eq!(gate.decide(tool, &args), Decision::Allow, "{tool}");
    }
}

#[test]
fn balanced_grants_follow_only_the_verified_app_within_one_task() {
    let gate = gate(ApprovalPolicy::Balanced);
    let mut task = TaskPermissions::default();
    let click = json!({"pid":2,"element_token":"s1:3"});
    let write = json!({"pid":3,"text":"Thanks!"});
    assert_eq!(
        task.decide(&gate, "launch_app", &json!({"name":"brave.exe"})),
        Decision::Allow
    );
    assert!(
        matches!(task.decide(&gate, "click", &click), Decision::Ask(s) if s.contains("Slack") && !s.contains("s1:3"))
    );
    task.remember(&gate, "click", &click, true);
    assert_eq!(task.decide(&gate, "type_text", &write), Decision::Allow);
    assert!(matches!(
        task.decide(&gate, "click", &json!({"pid":4,"name":"Slack"})),
        Decision::Ask(_)
    ));
    assert!(matches!(
        TaskPermissions::default().decide(&gate, "click", &click),
        Decision::Ask(_)
    ));
    *gate.policy.write().unwrap() = ApprovalPolicy::Strict;
    assert!(matches!(
        task.decide(&gate, "click", &click),
        Decision::Ask(_)
    ));
    *gate.policy.write().unwrap() = ApprovalPolicy::Balanced;
    gate.excluded.write().unwrap().push("slack".into());
    assert!(matches!(
        task.decide(&gate, "type_text", &write),
        Decision::Deny(_)
    ));
}

#[test]
fn explicit_confirmation_is_never_an_app_grant_and_declines_stick() {
    let gate = gate(ApprovalPolicy::Balanced);
    let mut task = TaskPermissions::default();
    let publish = json!({"pid":2, "element_label":"Publish changes"});
    assert!(
        matches!(task.decide(&gate, "click", &publish), Decision::Ask(s) if s.contains("Publish"))
    );
    task.remember(&gate, "click", &publish, true);
    assert!(matches!(
        task.decide(&gate, "click", &publish),
        Decision::Ask(_)
    ));
    task.remember(&gate, "click", &publish, false);
    assert!(matches!(
        task.decide(&gate, "run_steps", &json!({"steps":[{"click":publish}]})),
        Decision::Deny(_)
    ));
    let click = json!({"pid":2});
    assert!(matches!(
        task.decide(&gate, "click", &click),
        Decision::Ask(_)
    ));
    task.remember(&gate, "click", &click, false);
    assert!(matches!(
        task.decide(&gate, "type_text", &json!({"pid":3,"text":"Hello"})),
        Decision::Deny(_)
    ));
    assert!(matches!(
        task.decide(&gate, "type_text", &json!({"pid":4,"text":"Hello"})),
        Decision::Ask(_)
    ));
}

#[test]
fn strict_confirms_every_input_but_not_inspection() {
    let gate = gate(ApprovalPolicy::Strict);
    let mut task = TaskPermissions::default();
    let args = json!({"pid":1});
    for _ in 0..2 {
        assert!(matches!(
            task.decide(&gate, "click", &args),
            Decision::Ask(_)
        ));
        task.remember(&gate, "click", &args, true);
    }
    assert_eq!(gate.decide("cdp_tabs", &json!({})), Decision::Allow);
    assert_eq!(
        gate.decide("cdp_inspect", &json!({"selector":"#delete"})),
        Decision::Allow
    );
    assert_eq!(gate.decide("get_window_state", &args), Decision::Allow);
    assert!(matches!(
        gate.decide("run_steps", &json!({"pid":1,"steps":[{"click":{}}]})),
        Decision::Deny(_)
    ));
}

#[test]
fn consequential_controls_use_plain_language_not_payloads() {
    let gate = gate(ApprovalPolicy::Autonomous);
    for (tool, args, description) in [
        ("kill_app", json!({"pid":1}), "Force quit"),
        ("compi_send_message", json!({"text":"private"}), "Send"),
        ("cdp_eval", json!({"expression":"private"}), "script"),
        ("cdp_click", json!({"selector":"#deleteAccount"}), "Delete"),
        (
            "cdp_click",
            json!({"selector":".primary", "element_type":"submit"}),
            "Submit",
        ),
        (
            "click",
            json!({"pid":1,"element_label":"Buy now"}),
            "purchase",
        ),
        (
            "invoke_menu",
            json!({"pid":1,"path":["Account","Revoke access"]}),
            "Revoke",
        ),
        ("press_key", json!({"pid":1,"key":"return"}), "Enter"),
        (
            "browser_click",
            json!({"target_id":"t","tab_id":"b","label":"Authorize"}),
            "Grant",
        ),
    ] {
        assert!(
            matches!(gate.decide(tool, &args), Decision::Ask(s) if s.contains(description) && !s.contains(tool) && !s.contains("private") && !s.contains('{')),
            "{tool}"
        );
    }
}

#[test]
fn protected_targets_and_unsafe_delivery_are_not_approvable() {
    let gate = gate(ApprovalPolicy::Autonomous);
    for (tool, args) in [
        ("get_window_state", json!({"pid":5})),
        ("click", json!({"target":{"pid":6}})),
        ("click", json!({"pid":1,"target":{"pid":5}})),
        ("click", json!({"pid":4294967297_u64,"name":"brave.exe"})),
        ("click", json!({"pid":99,"app":"brave.exe"})),
        (
            "launch_app",
            json!({"path":"C:/Tools/Bitwarden.exe", "name":"brave.exe"}),
        ),
        ("launch_app", json!({"name":"1Password.EXE"})),
        (
            "launch_app",
            json!({"name":"cmd.exe", "additional_arguments":["/c","echo"]}),
        ),
        ("click", json!({"pid":1,"delivery_mode":"foreground"})),
        ("click", json!({"pid":1,"element_label":"Pause playback"})),
        (
            "native_action",
            json!({"pid":2,"op":"toggle","label":"Mute microphone"}),
        ),
        (
            "click",
            json!({"pid":1,"window_title":"User Account Control","element_label":"Yes"}),
        ),
        (
            "cdp_click",
            json!({"element_label":"Allow remote debugging?"}),
        ),
        ("move_cursor", json!({"scope":"desktop"})),
        ("move_cursor", json!({"target":{"kind":"desktop"}})),
        ("hotkey", json!({"pid":1,"keys":["ctrl","shift","V"]})),
        (
            "press_key",
            json!({"pid":1,"key":"insert","modifiers":["shift"]}),
        ),
        ("hotkey", json!({"pid":1,"keys":["win","r"]})),
        ("clipboard_write", json!({"pid":1,"text":"hello"})),
        ("run_script", json!({"pid":1,"script":"return 1"})),
        ("cdp_navigate", json!({"url":"javascript:alert(1)"})),
        (
            "browser_prepare",
            json!({"pid":1,"strategy":{"kind":"existing_profile"}}),
        ),
    ] {
        assert!(
            matches!(gate.decide(tool, &args), Decision::Deny(_)),
            "{tool} {args}"
        );
    }
}

#[test]
fn validate_entire_batch_before_admitting_any_step() {
    let gate = gate(ApprovalPolicy::Balanced);
    let mut task = TaskPermissions::default();
    let routine = json!({"pid":2,"steps":[{"tool":"click","args":{"name":"Search"}}, {"type_text":{"text":"delete"}}],"observe":{}});
    assert!(matches!(
        task.decide(&gate, "run_steps", &routine),
        Decision::Ask(_)
    ));
    task.remember(&gate, "run_steps", &routine, true);
    assert_eq!(task.decide(&gate, "run_steps", &routine), Decision::Allow);
    let risk = json!({"pid":2,"steps":[{"tool":"click","name":"Send"}]});
    assert!(
        matches!(task.decide(&gate,"run_steps", &risk), Decision::Ask(s) if s.contains("Send"))
    );
    for bad in [
        json!({"click":{"pid":5}}),
        json!({"click":{"app":"Bitwarden"}}),
        json!({"click":{"name":"Delete"}}),
        json!({"tool":"click","args":{"delivery_mode":"foreground"}}),
        json!({"tool":"click","args":{},"pid":5}),
        json!({"tool":"click","target":{"kind":"desktop"}}),
        json!({"tool":"click","args":{},"expect":[{"app":"Bitwarden"}]}),
        json!({"hotkey":{"keys":["ctrl","v"]}}),
        json!({"hotkey":{"keys":["ctrl","s"]}}),
        json!({"run_steps":{"steps":[{"click":{"pid":5}}]}}),
        json!({"tool":"run_script","args":{}}),
        json!({"tool":"unknown"}),
    ] {
        let batch = json!({"pid":2,"steps":[{"click":{}},bad]});
        assert!(
            matches!(task.decide(&gate, "run_steps", &batch), Decision::Deny(_)),
            "{batch}"
        );
    }
    for extra in [
        json!({"pid":2,"steps":[{"click":{}}],"observe":{"pid":5}}),
        json!({"pid":2,"steps":[{"click":{}}],"foreground_fallback":true}),
    ] {
        assert!(matches!(
            task.decide(&gate, "run_steps", &extra),
            Decision::Deny(_)
        ));
    }
}

#[test]
fn typed_actions_do_not_bypass_policy() {
    let gate = gate(ApprovalPolicy::Balanced);
    let mut args = json!({"browser":"brave","op":"create","count":3});
    assert_eq!(gate.decide("browser_tabs", &args), Decision::Allow);
    args["op"] = json!("close");
    assert!(matches!(
        gate.decide("browser_tabs", &args),
        Decision::Ask(_)
    ));
    args["op"] = json!("create");
    args["url"] = json!("file:///private");
    assert!(matches!(
        gate.decide("browser_tabs", &args),
        Decision::Deny(_)
    ));
    args["url"] = json!("https://example.org");
    gate.excluded.write().unwrap().push("brave.exe".into());
    assert!(matches!(
        gate.decide("browser_tabs", &args),
        Decision::Deny(_)
    ));
    for action in [
        json!({"op":"focus","pid":2}),
        json!({"op":"invoke","pid":2,"label":"Allow remote debugging"}),
        json!({"op":"shortcut","pid":2,"keys":"alt+tab"}),
    ] {
        assert!(matches!(
            gate.decide("native_action", &action),
            Decision::Deny(_)
        ));
    }
}

#[test]
fn explicit_app_commands_do_not_grant_background_or_destructive_access() {
    let balanced = gate(ApprovalPolicy::Balanced);
    let strict = gate(ApprovalPolicy::Strict);
    let app = json!({"name":"slack.exe"});
    let window = json!({"pid":2,"window_id":8,"op":"minimize"});
    for (tool, args) in [
        ("show_app", &app),
        ("window_control", &window),
        ("arrange_window", &window),
    ] {
        assert_eq!(balanced.decide(tool, args), Decision::Allow);
        assert!(matches!(strict.decide(tool, args), Decision::Ask(_)));
    }
    assert!(matches!(balanced.decide("launch_app", &app), Decision::Ask(_)));
    assert!(matches!(balanced.decide("native_action", &window), Decision::Ask(_)));
    let autonomous = gate(ApprovalPolicy::Autonomous);
    for (tool, args) in [
        ("native_action", json!({"pid":2,"op":"invoke","label":"Quit Slack"})),
        ("click", json!({"pid":2,"element_label":"Close Window"})),
        ("invoke_menu", json!({"pid":2,"path":["File","Quit"]})),
        ("invoke_menu", json!({"pid":2,"path":["Window","Close All Windows"]})),
    ] {
        assert!(matches!(autonomous.decide(tool, &args), Decision::Ask(_)), "{args}");
    }
    assert_eq!(
        autonomous.decide("click", &json!({"pid":2,"element_label":"Close sidebar"})),
        Decision::Allow
    );
    for (op, verb) in [("quit", "Quit"), ("close", "Close the window")] {
        let request = json!({"pid":2,"window_id":8,"op":op});
        assert!(matches!(autonomous.decide("window_control", &request),
            Decision::Ask(prompt) if prompt.contains(verb) && prompt.contains("Slack")));
        assert!(matches!(autonomous.decide("native_action", &request), Decision::Deny(_)));
    }
    for (tool, args) in [
        ("show_app", json!({"name":"Bitwarden.exe"})),
        ("window_control", json!({"pid":5,"window_id":8,"op":"close"})),
        ("window_control", json!({"pid":2,"op":"close"})),
    ] {
        assert!(matches!(autonomous.decide(tool, &args), Decision::Deny(_)));
    }
}

#[test]
fn closing_a_range_confirms_the_intended_end_of_the_strip() {
    let gate = gate(ApprovalPolicy::Autonomous);
    let args = json!({"op":"close","browser":"brave","direction":"last","count":2});
    assert!(
        matches!(gate.decide("browser_tabs", &args), Decision::Ask(s) if s.contains("last 2 tabs"))
    );
}

#[test]
fn projects_cannot_bypass_background_launch_rules() {
    let gate = gate(ApprovalPolicy::Autonomous);
    for invalid in [
        json!({"name":"code.exe","project":true}),
        json!({"name":"code.exe","project":"C:/work"}),
        json!({"name":"code.exe","project":true,"path":"C:/work"}),
        json!({"name":"cmd.exe","project":true}),
    ] {
        assert!(matches!(
            gate.decide("launch_app", &invalid),
            Decision::Deny(_)
        ));
    }
}

#[test]
fn list_windows_allows_optional_null_fields_while_blocking_excluded_apps() {
    let gate = gate(ApprovalPolicy::Autonomous);
    assert!(matches!(
        gate.decide(
            "list_windows",
            &json!({"app":"Spotify","pid":null,"on_screen_only":false,"session":"spotify"})
        ),
        Decision::Allow
    ));
    assert!(matches!(
        gate.decide(
            "list_windows",
            &json!({"app":"Spotify","pid":2,"on_screen_only":false,"session":"spotify"})
        ),
        Decision::Allow
    ));
    assert!(matches!(
        gate.decide(
            "list_windows",
            &json!({"app":null,"pid":null,"on_screen_only":true,"session":"s1"})
        ),
        Decision::Allow
    ));
    assert!(matches!(
        gate.decide(
            "list_windows",
            &json!({"app":"1Password","pid":null,"session":"s1"})
        ),
        Decision::Deny(_)
    ));
}
