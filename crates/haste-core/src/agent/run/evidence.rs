use super::*;

/// Dispatch alone isn't proof. A mutation needs an observed result on its
/// own surface, not a successful unrelated read or a model assertion.
#[derive(Default, Debug, PartialEq)]
pub(super) enum Evidence {
    #[default]
    None,
    Failed,
    Window(Target),
    Page,
    Browser(Value, Value),
    Unverified,
    Observed,
}

impl Evidence {
    pub(super) fn record(&mut self, tool: &str, args: &Value, result: &str) {
        let target = target_from_args(args);
        let changed = detect_change(result);
        if result.trim().is_empty()
            || result.contains("suspected_noop")
            || result.contains("unverifiable")
        {
            *self = Self::Failed;
            return;
        }
        let browser = || Self::Browser(args["target_id"].clone(), args["tab_id"].clone());
        let next = match tool {
            "get_guide" | "move_cursor" => return,
            "browser_tabs" | "native_action"
                if matches!(args["op"].as_str(), Some("inspect" | "list" | "localhost")) =>
            {
                if !matches!(self, Self::None | Self::Observed) {
                    return;
                }
                Self::Observed
            }
            "cdp_click" | "cdp_type" | "cdp_eval" => Self::Page,
            "browser_click" | "browser_type" | "browser_select" | "browser_pointer" => browser(),
            "click" | "right_click" | "double_click" | "press_key" | "hotkey" | "type_text"
            | "set_value" | "scroll" | "drag" | "invoke_menu" | "run_steps" => {
                if changed == Some(true) {
                    Self::Observed
                } else {
                    target.map(Self::Window).unwrap_or(Self::Unverified)
                }
            }
            "get_window_state" | "get_accessibility_tree" | "verify_state" => {
                if matches!(self, Self::Page | Self::Browser(..))
                    || matches!(self, Self::Window(t) if Some(*t)!=target)
                {
                    return;
                }
                if changed == Some(false) && matches!(self, Self::Window(_)) {
                    Self::Failed
                } else {
                    Self::Observed
                }
            }
            "get_browser_state" => {
                if matches!(self, Self::Page | Self::Window(_))
                    || (matches!(self, Self::Browser(..)) && *self != browser())
                {
                    return;
                }
                Self::Observed
            }
            "cdp_snapshot" => {
                if matches!(self, Self::Window(_) | Self::Browser(..)) {
                    return;
                }
                Self::Observed
            }
            "list_windows" | "list_apps" | "cdp_tabs" | "cdp_logs" | "cdp_screenshot"
            | "compi_list_threads" => {
                if !matches!(self, Self::None | Self::Observed) {
                    return;
                }
                Self::Observed
            }
            _ if changed == Some(false) => Self::Failed,
            _ => Self::Observed,
        };
        *self = next;
    }
}
