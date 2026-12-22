use crate::error::{Error, Result};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Inspect,
    Invoke,
    Toggle,
    Select,
    SetValue,
    Minimize,
    Shortcut,
}

pub(super) struct Request {
    pub pid: u32,
    pub window_id: Option<u64>,
    pub op: Op,
    pub selector: String,
    pub value: String,
}

impl Request {
    pub fn parse(args: &Value) -> Result<Self> {
        let invalid = || Error::new("Choose a process and an exact, non-empty control label");
        let op =
            match args["op"].as_str() {
                Some("inspect") => Op::Inspect,
                Some("invoke") => Op::Invoke,
                Some("toggle") => Op::Toggle,
                Some("select") => Op::Select,
                Some("set_value") => Op::SetValue,
                Some("minimize") => Op::Minimize,
                Some("shortcut") => Op::Shortcut,
                Some("focus") => return Err(Error::new(
                    "Haste cannot move focus. Choose the window yourself, then retry the command",
                )),
                _ => return Err(Error::new("Unsupported native control operation")),
            };
        let pid = args["pid"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v != 0)
            .ok_or_else(invalid)?;
        let window_id = args
            .get("window_id")
            .map(|v| {
                v.as_u64()
                    .filter(|&v| v != 0 && usize::try_from(v).is_ok())
                    .ok_or_else(|| Error::new("Choose a live window ID"))
            })
            .transpose()?;
        let selector = match op {
            Op::Shortcut => {
                let keys = args["keys"].as_str().map(str::trim).unwrap_or_default();
                if !permitted_shortcut(keys) {
                    return Err(Error::new("Use a background-safe menu accelerator, or invoke the control by its label. Haste does not send keys"));
                }
                keys
            }
            Op::Minimize => "",
            Op::Inspect if args.get("label").is_none() => "",
            _ => args["label"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
                .ok_or_else(invalid)?,
        };
        if op == Op::Invoke {
            check_invocation(selector)?;
        }
        let value = if op == Op::SetValue {
            args["value"]
                .as_str()
                .filter(|s| !s.contains('\0') && s.len() <= super::text::LIMIT)
                .ok_or_else(|| Error::new("Provide a plain text value without NUL characters"))?
        } else {
            ""
        };
        Ok(Self {
            pid,
            window_id,
            op,
            selector: selector.into(),
            value: value.into(),
        })
    }
}

// Accelerators name commands on existing controls. Never synthesize keys or
// allow a chord to turn into window management or a clipboard operation.
fn permitted_shortcut(keys: &str) -> bool {
    if !keys.is_ascii() || keys.len() > 32 {
        return false;
    }
    let keys = keys.to_ascii_lowercase();
    let mut parts = keys.split('+');
    let Some(key) = parts.next_back() else {
        return false;
    };
    let mut seen = 0;
    for part in parts {
        let bit = match part {
            "ctrl" => 1,
            "alt" => 2,
            "shift" => 4,
            _ => return false,
        };
        if seen & bit != 0 {
            return false;
        }
        seen |= bit;
    }
    if matches!(
        key,
        "f1" | "f2" | "f3" | "f5" | "f7" | "f8" | "f9" | "f10" | "f11" | "f12"
    ) {
        return true;
    }
    seen != 0
        && key.len() == 1
        && key.as_bytes()[0].is_ascii_alphanumeric()
        && !matches!(key, "c" | "v" | "x" | "n" | "o" | "w" | "l")
}

pub(super) fn check_invocation(label: &str) -> Result<()> {
    let name = label
        .split('\t')
        .next()
        .unwrap_or_default()
        .trim()
        .replace('&', "")
        .to_ascii_lowercase();
    if name.is_empty()
        || name.ends_with("...")
        || name.ends_with('…')
        || [
            "activate",
            "focus",
            "open",
            "show window",
            "bring to front",
            "quit",
            "exit",
            "close window",
            "minimize",
            "new window",
            "switch window",
            "restore",
            "copy",
            "cut",
            "paste",
            "save as",
        ]
        .iter()
        .any(|cmd| {
            name.strip_prefix(*cmd)
                .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(' '))
        })
    {
        return Err(Error::new(
            "This command may activate a window or use the clipboard. Run it in the app instead",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn malformed_explicit_target_cannot_become_an_implicit_one() {
        for id in [json!(null), json!(0), json!(-1), json!("12")] {
            assert!(Request::parse(&json!({"pid": 1,"op":"inspect","window_id":id})).is_err());
        }
        let req =
            Request::parse(&json!({"pid": 5,"op":"set_value","label":"Name","value":""})).unwrap();
        assert_eq!(
            (
                req.pid,
                req.window_id,
                req.selector.as_str(),
                req.value.as_str()
            ),
            (5, None, "Name", "")
        );
        assert!(req.op == Op::SetValue);
        assert!(Request::parse(&json!({"pid": 5,"op":"set_value","label":"Name"})).is_err());
        assert!(Request::parse(&json!({"pid": 5,"op":"invoke","label":"Go\u{0} Back"})).is_err());
    }

    #[test]
    fn no_fallback_for_activation_or_clipboard() {
        assert!(permitted_shortcut("Ctrl+S"));
        for label in [
            "Copy link", "&Paste", "Save As…", "Open", "Focus editor",
            "Show Window", "Bring to Front", "Quit Slack", "Close Window", "Minimize",
        ] {
            let err = Request::parse(&json!({"pid":1,"op":"invoke","label":label}))
                .err()
                .unwrap();
            assert!(!err.message.starts_with("unavailable:"));
        }
        for keys in [
            "",
            "Alt+Tab",
            "Ctrl+C",
            "ctrl+shift+v",
            "Ctrl+Insert",
            "Win+R",
            "Alt+F4",
            "Ctrl++S",
        ] {
            let err = Request::parse(&json!({"pid":1,"op":"shortcut","keys":keys}))
                .err()
                .unwrap();
            assert!(!err.message.starts_with("unavailable:"));
        }
        assert!(Request::parse(&json!({"pid":1,"op":"focus"})).is_err());
    }
}
