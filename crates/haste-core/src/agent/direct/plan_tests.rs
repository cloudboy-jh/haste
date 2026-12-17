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
            ("launch_app", json!({"name":"chrome.exe"})),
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
    assert_eq!(
        single("open Brave and press win+r"),
        ("native_action", json!({"op":"shortcut"}))
    );
    assert_eq!(
        single("focus Notepad"),
        ("native_action", json!({"op":"focus","label":"Notepad"}))
    );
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
    ] {
        assert!(Direct::plan(text).is_none(), "{text}");
    }
}
