//! The safety gate. Every tool call passes through here before it runs.
//!
//! - Excluded apps (password managers, credential prompts) are always denied.
//! - Read-only and visual-only tools run freely (except on excluded apps).
//! - Under `ApprovalPolicy::Standard`, routine clicks/typing/navigation inside
//!   allowlisted dev surfaces (plus CDP & Compi direct tools) run freely;
//!   hard-to-undo actions (kill/delete/send/submit/purchase) or any app outside
//!   the allowlist pause and ask for approval on the pill.
//! - Under `ApprovalPolicy::AlwaysAsk`, every input action asks first.

use crate::context;
use crate::storage::{ApprovalPolicy, Settings};
use serde_json::Value;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Ask the user; the description goes on the pill.
    Ask(String),
    /// Refuse with a reason the model sees.
    Deny(String),
}

pub trait SafetyGate: Send + Sync {
    fn decide(&self, tool: &str, args: &Value) -> Decision;
}

/// Reads, lifecycle and visual-only calls: never ask (unless targeting an excluded app).
pub const READ_ONLY_TOOLS: &[&str] = &[
    "list_apps",
    "list_windows",
    "get_window_state",
    "get_accessibility_tree",
    "get_desktop_state",
    "get_screen_size",
    "get_cursor_position",
    "clipboard_read",
    "verify_state",
    "get_browser_state",
    "get_session",
    "list_sessions",
    "get_recording_state",
    "get_agent_cursor_state",
    "get_config",
    "health_report",
    "check_permissions",
    "check_for_update",
    "debug_window_info",
    "get_guide",
    "parse_visual_regions",
    "browser_dialog",
    "zoom",
    "cdp_snapshot",
    "cdp_screenshot",
    "cdp_logs",
    "compi_list_threads",
];

/// Overlay-only effects: the agent cursor, badge and session lifecycle.
pub const VISUAL_TOOLS: &[&str] = &[
    "set_agent_cursor_motion",
    "set_agent_cursor_theme",
    "set_agent_cursor_badge",
    "set_agent_cursor_enabled",
    "move_cursor",
    "start_session",
    "end_session",
    "start_recording",
    "stop_recording",
];

/// Tools that are always considered hard-to-undo and require explicit approval.
const ALWAYS_ASK_TOOLS: &[&str] = &[
    "kill_app",
    "set_config",
    "install_extension",
    "install_ffmpeg",
    "browser_set_input_files",
];

/// Direct browser/Compi tools that target dev surfaces by construction.
const DIRECT_DEV_SURFACE_TOOLS: &[&str] = &[
    "cdp_navigate",
    "cdp_click",
    "cdp_type",
    "cdp_eval",
    "browser_navigate",
    "browser_click",
    "browser_type",
    "browser_select",
    "browser_pointer",
    "browser_prepare",
    "compi_send_message",
];

/// Hard-to-undo keywords in click/submit labels or selectors.
const RISKY_KEYWORDS: &[&str] = &[
    "delete",
    "remove",
    "destroy",
    "purge",
    "revoke",
    "purchase",
    "checkout",
    "pay now",
    "buy now",
    "place order",
    "send message",
    "publish",
    "deploy to prod",
    "submit",
];

/// Default "free action" app list (dev surfaces).
pub fn default_dev_surfaces() -> Vec<String> {
    [
        "chrome",
        "chrome.exe",
        "msedge",
        "msedge.exe",
        "firefox",
        "firefox.exe",
        "compi",
        "compi.exe",
        "code",
        "code.exe",
        "cursor",
        "cursor.exe",
        "zed",
        "zed.exe",
        "windowsterminal",
        "windowsterminal.exe",
        "wt",
        "wt.exe",
        "cmd",
        "cmd.exe",
        "powershell",
        "powershell.exe",
        "pwsh",
        "pwsh.exe",
        "explorer",
        "explorer.exe",
        "terminal",
        "iterm",
        "iterm2",
        "ghostty",
        "kitty",
        "alacritty",
        "finder",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect()
}

/// Live safety gate backed by shared settings so changes in the Settings
/// window take effect immediately.
pub struct DefaultGate {
    policy: RwLock<ApprovalPolicy>,
    allowlist: RwLock<Vec<String>>,
    excluded: RwLock<Vec<String>>,
    /// Injectable process resolver (real Win32/OS lookup in production; pure
    /// stub in unit tests).
    resolver: Arc<dyn Fn(u32) -> Option<String> + Send + Sync>,
}

impl DefaultGate {
    pub fn new() -> Self {
        Self::from_settings(&Settings::default())
    }

    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            policy: RwLock::new(settings.approval_policy),
            allowlist: RwLock::new(settings.app_allowlist.clone()),
            excluded: RwLock::new(settings.excluded_apps.clone()),
            resolver: Arc::new(context::process_name_for_pid),
        }
    }

    pub fn sync_from_settings(&self, settings: &Settings) {
        *self.policy.write().unwrap() = settings.approval_policy;
        *self.allowlist.write().unwrap() = settings.app_allowlist.clone();
        *self.excluded.write().unwrap() = settings.excluded_apps.clone();
    }

    #[cfg(test)]
    fn with_resolver(
        policy: ApprovalPolicy,
        allowlist: Vec<String>,
        excluded: Vec<String>,
        resolver: impl Fn(u32) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            policy: RwLock::new(policy),
            allowlist: RwLock::new(allowlist),
            excluded: RwLock::new(excluded),
            resolver: Arc::new(resolver),
        }
    }

    fn target_process(&self, args: &Value) -> Option<String> {
        if let Some(pid) = args.get("pid").and_then(|v| v.as_u64()) {
            if let Some(name) = (self.resolver)(pid as u32) {
                return Some(name);
            }
        }
        if let Some(name) = args
            .get("name")
            .or_else(|| args.get("app"))
            .or_else(|| args.get("process"))
            .and_then(|v| v.as_str())
        {
            if !name.trim().is_empty() {
                return Some(name.to_string());
            }
        }
        None
    }

    fn is_excluded(&self, proc_name: &str) -> bool {
        let needle = proc_name.trim().to_ascii_lowercase();
        self.excluded
            .read()
            .unwrap()
            .iter()
            .any(|e| e.trim().to_ascii_lowercase() == needle)
    }

    fn is_allowlisted(&self, proc_name: &str) -> bool {
        let needle = proc_name.trim().to_ascii_lowercase();
        self.allowlist
            .read()
            .unwrap()
            .iter()
            .any(|e| e.trim().to_ascii_lowercase() == needle)
    }
}

impl Default for DefaultGate {
    fn default() -> Self {
        Self::new()
    }
}

impl SafetyGate for DefaultGate {
    fn decide(&self, tool: &str, args: &Value) -> Decision {
        let target_proc = self.target_process(args);

        // 1. Excluded apps are never captured or acted upon, even by read tools.
        if let Some(proc_name) = &target_proc {
            if self.is_excluded(proc_name) {
                return Decision::Deny(format!(
                    "`{proc_name}` is on the excluded apps list and cannot be read or controlled"
                ));
            }
        }

        // 2. Reads & visual-only tools run freely.
        if READ_ONLY_TOOLS.contains(&tool) || VISUAL_TOOLS.contains(&tool) {
            return Decision::Allow;
        }

        let args_str = serde_json::to_string(args).unwrap_or_default();
        let ask_label = format!("{tool} {}", truncate(&args_str, 140));

        // 3. Hard-to-undo tools or risky text always ask.
        if ALWAYS_ASK_TOOLS.contains(&tool) || looks_hard_to_undo(&args_str) {
            return Decision::Ask(ask_label);
        }

        // 4. Policy check.
        let policy = *self.policy.read().unwrap();
        if policy == ApprovalPolicy::AlwaysAsk {
            return Decision::Ask(ask_label);
        }

        // 5. Standard policy: allowlisted dev surfaces (or direct CDP/Compi) run free.
        if DIRECT_DEV_SURFACE_TOOLS.contains(&tool) {
            return Decision::Allow;
        }
        if let Some(proc_name) = &target_proc {
            if self.is_allowlisted(proc_name) {
                return Decision::Allow;
            }
            return Decision::Ask(format!(
                "`{proc_name}` is outside the app allowlist: {ask_label}"
            ));
        }
        // Unknown target app -> ask to stay safe.
        Decision::Ask(ask_label)
    }
}

fn looks_hard_to_undo(args_json: &str) -> bool {
    let lower = args_json.to_ascii_lowercase();
    RISKY_KEYWORDS.iter().any(|kw| lower.contains(kw))
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut cut = max;
    while !s.is_char_boundary(cut) && cut > 0 {
        cut -= 1;
    }
    format!("{}…", &s[..cut])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::default_excluded_apps;
    use serde_json::json;

    #[test]
    fn allowlisted_app_acts_free_and_excluded_is_denied() {
        let gate = DefaultGate::with_resolver(
            ApprovalPolicy::Standard,
            default_dev_surfaces(),
            default_excluded_apps(),
            |pid| match pid {
                10 => Some("chrome.exe".to_string()),
                20 => Some("1password.exe".to_string()),
                30 => Some("slack.exe".to_string()),
                _ => None,
            },
        );

        // Allowlisted dev surface: routine click runs free.
        assert_eq!(
            gate.decide("click", &json!({"pid": 10, "element_token": "s1:3"})),
            Decision::Allow
        );
        // Hard-to-undo action inside allowlisted app still asks.
        assert!(matches!(
            gate.decide("cdp_click", &json!({"selector": "button[data-action='delete']"})),
            Decision::Ask(_)
        ));
        // Excluded app: even reads are denied.
        assert!(matches!(
            gate.decide("get_window_state", &json!({"pid": 20})),
            Decision::Deny(_)
        ));
        // App outside allowlist asks first.
        assert!(matches!(
            gate.decide("click", &json!({"pid": 30, "x": 1, "y": 2})),
            Decision::Ask(msg) if msg.contains("slack.exe")
        ));
        // Always-ask tool asks even on allowlisted app.
        assert!(matches!(
            gate.decide("kill_app", &json!({"pid": 10})),
            Decision::Ask(_)
        ));
    }

    #[test]
    fn always_ask_policy_gates_even_allowlisted_inputs() {
        let gate = DefaultGate::with_resolver(
            ApprovalPolicy::AlwaysAsk,
            default_dev_surfaces(),
            default_excluded_apps(),
            |_| Some("chrome.exe".to_string()),
        );
        assert_eq!(
            gate.decide("get_window_state", &json!({"pid": 1})),
            Decision::Allow
        );
        assert!(matches!(
            gate.decide("click", &json!({"pid": 1, "x": 5, "y": 5})),
            Decision::Ask(_)
        ));
    }
}
