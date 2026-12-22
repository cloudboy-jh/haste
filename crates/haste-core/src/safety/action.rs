use serde_json::Value;
use url::Url;

pub(super) enum Action {
    Routine(&'static str),
    Confirm(&'static str),
}

const PROMPT: &str = "Security and permission prompts are for the user";
const CLIPBOARD: &str = "Use direct text entry without the system clipboard";
const UNSUPPORTED: &str = "Use a supported, structured background action";

pub(super) fn classify(tool: &str, args: &Value) -> Result<Action, &'static str> {
    use Action::*;
    let activates = matches!(
        tool,
        "click"
            | "double_click"
            | "right_click"
            | "cdp_click"
            | "browser_click"
            | "browser_pointer"
            | "browser_select"
            | "invoke_menu"
            | "press_key"
            | "hotkey"
    );
    // Never scan typed text, message bodies, URLs, queries or arbitrary JSON.
    let mut confirmation = None;
    for label in [
        &args["element_label"],
        &args["element_type"],
        &args["label"],
        &args["name"],
        &args["selector"],
        &args["action"],
        &args["target"]["label"],
        &args["target"]["name"],
        &args["target"]["element_label"],
    ]
    .into_iter()
    .chain(args["path"].as_array().into_iter().flatten())
    .filter_map(Value::as_str)
    {
        let normalized = words(label);
        if security_prompt(&normalized) {
            return Err(PROMPT);
        }
        if activates {
            for word in normalized.split_ascii_whitespace() {
                let verb = match word {
                    "allow" | "permissions" | "uac" | "elevate" => return Err(PROMPT),
                    "paste" | "copy" | "cut" => return Err(CLIPBOARD),
                    "mute" | "unmute" | "volume" | "pause" | "playback" => {
                        return Err("Haste leaves playback and meeting audio alone")
                    }
                    "quit" | "exit" if matches!(tool, "click" | "double_click" | "invoke_menu") => {
                        "Quit"
                    }
                    "close" | "axclose"
                        if matches!(tool, "click" | "double_click" | "invoke_menu")
                            && (matches!(
                                normalized.trim(),
                                "close" | "close button" | "axclose button"
                            ) || normalized.contains("close window")
                                || normalized.contains("close all window")
                                || normalized.contains("close document")
                                || normalized.contains("close tab")) =>
                    {
                        "Close in"
                    }
                    "delete" | "remove" | "destroy" | "purge" | "trash" | "erase" | "wipe" => {
                        "Delete items in"
                    }
                    "discard" | "reset" | "overwrite" | "clear" => "Discard or replace data in",
                    "revoke" | "disconnect" => "Revoke access in",
                    "approve" | "authorize" | "grant" | "consent" => "Grant access in",
                    "send" | "share" | "invite" => "Send or share content in",
                    "post" | "publish" => "Publish content in",
                    "deploy" | "release" | "merge" => "Release changes in",
                    "submit" => "Submit the form in",
                    "purchase" | "checkout" | "pay" | "payment" | "buy" | "order" | "subscribe" => {
                        "Proceed with a purchase in"
                    }
                    "install" | "uninstall" => "Change installed software in",
                    "upload" => "Upload files in",
                    "download" => "Download a file in",
                    "confirm" | "accept" => "Confirm the action in",
                    _ => continue,
                };
                confirmation.get_or_insert(verb);
            }
        }
    }
    let action = match tool {
        "cdp_navigate" => {
            let url = args["url"]
                .as_str()
                .and_then(|url| Url::parse(url).ok())
                .ok_or(UNSUPPORTED)?;
            if !matches!(url.scheme(), "http" | "https")
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err("Open an HTTP or HTTPS page without embedded credentials");
            }
            Routine("Open a page in")
        }
        "cdp_eval" => Confirm("Run a script on the page in"),
        "kill_app" => Confirm("Force quit"),
        "browser_dialog" => Confirm("Respond to a page dialog in"),
        "browser_set_input_files" => Confirm("Attach files in"),
        "browser_download" => Confirm("Download a file in"),
        "hotkey" | "press_key" => keyboard(args)?,
        "type_text" | "set_value" | "cdp_type" | "browser_type" => {
            if args["paste"] == true || args["use_clipboard"] == true || args["mode"] == "paste" {
                return Err(CLIPBOARD);
            }
            if args["submit"] == true
                || args["press_enter"] == true
                || (tool == "type_text"
                    && args["text"]
                        .as_str()
                        .is_some_and(|s| s.contains(['\n', '\r'])))
            {
                Confirm("Enter text and possibly submit it in")
            } else {
                Routine("Enter text in")
            }
        }
        "invoke_menu" => Routine("Choose a menu item in"),
        "browser_click" | "browser_pointer"
            if args["element_label"].is_null() && args["label"].is_null() =>
        {
            Confirm("Use an unlabelled control in")
        }
        "click" | "double_click" | "right_click"
            if args.get("x").is_some() && args["element_label"].is_null() =>
        {
            Confirm("Use an unlabelled control in")
        }
        "click" | "double_click" | "right_click" | "cdp_click" | "browser_click" => {
            Routine("Click in")
        }
        "browser_select" => Routine("Choose an option in"),
        "browser_pointer" | "drag" => Routine("Move an item in"),
        "scroll" => Routine("Scroll in"),
        "move_cursor" => Routine("Move the agent pointer in"),
        _ => return Err(UNSUPPORTED),
    };
    Ok(confirmation.map_or(action, Confirm))
}

pub(super) fn security_prompt(normalized: &str) -> bool {
    [
        "windows security",
        "user account control",
        "windows hello",
        "administrator permission",
        "run as administrator",
        "permission prompt",
        "permission request",
        "grant permission",
        "allow access",
        "allow this app",
        "allow remote debugging",
        "allow notifications",
        "security warning",
        "windows protected your pc",
        "manage permissions",
        "remote debugging consent",
    ]
    .iter()
    .any(|phrase| normalized.contains(phrase))
}

/// Label words include CSS separators and camelCase boundaries, not
/// substrings such as the "pay" in "payload".
pub(super) fn words(label: &str) -> String {
    let mut text = String::with_capacity(label.len());
    let mut lower = false;
    for c in label.chars() {
        if !c.is_alphanumeric() {
            if !text.ends_with(' ') {
                text.push(' ');
            }
        } else {
            if lower && c.is_ascii_uppercase() {
                text.push(' ');
            }
            text.push(c.to_ascii_lowercase());
        }
        lower = c.is_ascii_lowercase();
    }
    text
}

fn keyboard(args: &Value) -> Result<Action, &'static str> {
    use Action::*;
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut key = None;
    for field in ["keys", "key", "modifiers"] {
        let Some(value) = args.get(field) else {
            continue;
        };
        for value in value
            .as_array()
            .map_or(std::slice::from_ref(value), Vec::as_slice)
        {
            for part in value.as_str().ok_or(UNSUPPORTED)?.split('+') {
                let part = part.trim().to_ascii_lowercase();
                match part.as_str() {
                    "ctrl" | "control" => ctrl = true,
                    "alt" | "option" => alt = true,
                    "shift" => shift = true,
                    "win" | "windows" | "super" | "meta" | "cmd" | "command" | "lwin" | "rwin" => {
                        return Err(super::BACKGROUND_ONLY)
                    }
                    "" => return Err(UNSUPPORTED),
                    _ if key.is_some() => return Err(UNSUPPORTED),
                    _ => key = Some(part),
                }
            }
        }
    }
    let key = key.as_deref().ok_or(UNSUPPORTED)?;
    if ctrl && matches!(key, "v" | "c" | "x" | "insert" | "ins")
        || shift && matches!(key, "insert" | "ins" | "delete" | "del")
        || matches!(key, "paste" | "copy" | "cut")
    {
        return Err(CLIPBOARD);
    }
    if key == "f6"
        || alt && matches!(key, "tab" | "d" | "esc" | "escape")
        || ctrl
            && matches!(
                key,
                "tab"
                    | "l"
                    | "pageup"
                    | "pagedown"
                    | "pgup"
                    | "pgdn"
                    | "t"
                    | "n"
                    | "w"
                    | "1"
                    | "2"
                    | "3"
                    | "4"
                    | "5"
                    | "6"
                    | "7"
                    | "8"
                    | "9"
            )
    {
        return Err(super::BACKGROUND_ONLY);
    }
    Ok(match key {
        "enter" | "return" | "numpadenter" => {
            Confirm("Press Enter, which may submit or run a command in")
        }
        "del" | "delete" => Confirm("Delete the selection in"),
        "f4" if alt || ctrl => Confirm("Close the window in"),
        _ if ctrl || alt => Confirm("Use a keyboard shortcut in"),
        _ => Routine("Press a key in"),
    })
}
