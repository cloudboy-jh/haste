//! The safety gate. Every tool call passes through here before it runs.
//!
//! The gate checks live settings and the actual target on every call.
//! TaskPermissions remembers only the user's answers, never a safety check.

mod action;
mod batch;

use self::action::Action;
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

    /// Custom gates default to one-shot approvals. Only a gate that can
    /// identify both the app and the action can issue reusable permissions.
    #[doc(hidden)]
    fn assess(&self, tool: &str, args: &Value) -> Assessment {
        let decision = self.decide(tool, args);
        let scope = matches!(decision, Decision::Ask(_)).then(|| Scope {
            app: tool.into(),
            action: Some("custom"),
        });
        Assessment { decision, scope }
    }
}

#[derive(PartialEq, Eq)]
#[doc(hidden)]
pub struct Assessment {
    decision: Decision,
    scope: Option<Scope>,
}

#[derive(PartialEq, Eq)]
struct Scope {
    app: String,
    // Only routine Balanced access is an app-wide prompt.
    action: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct TaskPermissions {
    pending: Option<Scope>,
    granted: Vec<String>,
    denied: Vec<Scope>,
}

impl TaskPermissions {
    pub(crate) fn decide(&mut self, gate: &dyn SafetyGate, tool: &str, args: &Value) -> Decision {
        let Assessment { decision, scope } = gate.assess(tool, args);
        self.pending = None;
        if let Some(scope) = scope {
            if self
                .denied
                .iter()
                .any(|s| s.app == scope.app && (s.action.is_none() || s.action == scope.action))
            {
                return Decision::Deny("The user declined this action for this task".into());
            }
            if matches!(decision, Decision::Ask(_)) {
                if scope.action.is_none() && self.granted.contains(&scope.app) {
                    return Decision::Allow;
                }
                self.pending = Some(scope);
            }
        }
        decision
    }

    pub(crate) fn remember(
        &mut self,
        gate: &dyn SafetyGate,
        tool: &str,
        args: &Value,
        approved: bool,
    ) -> bool {
        let Some(scope) = self.pending.take() else {
            return false;
        };
        if !approved {
            self.denied.push(scope);
            return false;
        }
        // A different process or policy cannot inherit an outstanding prompt.
        if gate.assess(tool, args).scope.as_ref() != Some(&scope) {
            return false;
        }
        if scope.action.is_none() {
            self.granted.push(scope.app);
        }
        true
    }
}

/// Reads, lifecycle and visual-only calls: never ask (unless targeting an excluded app).
pub const READ_ONLY_TOOLS: &[&str] = &[
    "list_apps",
    "list_windows",
    "get_window_state",
    "get_accessibility_tree",
    "cdp_tabs",
    "get_screen_size",
    "get_cursor_position",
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
    "cdp_inspect",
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
];

/// Default "free action" app list (dev surfaces).
pub fn default_dev_surfaces() -> Vec<String> {
    [
        "chrome",
        "chrome.exe",
        "brave",
        "brave.exe",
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

    fn check_app(&self, name: &str) -> Result<(), &'static str> {
        check_app(name, &self.excluded.read().unwrap())
    }

    fn process(&self, pid: u32) -> Result<String, &'static str> {
        let name = (self.resolver)(pid).ok_or("Cannot verify the target process")?;
        self.check_app(&name)?;
        Ok(name)
    }

    fn review(&self, tool: &str, args: &Value) -> Result<Assessment, &'static str> {
        let policy = *self.policy.read().unwrap();
        let read = Assessment {
            decision: Decision::Allow,
            scope: None,
        };
        // Discovery accepts an app filter, not an identity for later actions.
        // Dispatch checks each returned PID before exposing any window title.
        if tool == "list_windows" {
            let Some(map) = args.as_object() else {
                return Err("Filter windows by app or by PID");
            };
            if !map.iter().all(|(k, v)| {
                v.is_null() || matches!(k.as_str(), "app" | "pid" | "on_screen_only" | "session")
            }) || args
                .get("on_screen_only")
                .is_some_and(|v| !v.is_null() && !v.is_boolean())
                || args
                    .get("session")
                    .is_some_and(|v| !v.is_null() && !v.is_string())
            {
                return Err("Filter windows by app or by PID");
            }
            if let Some(app) = args.get("app").filter(|v| !v.is_null()) {
                let Some(app) = app.as_str() else {
                    return Err("Filter windows by app or by PID");
                };
                self.check_app(app)?;
            }
            if let Some(pid) = args.get("pid").filter(|v| !v.is_null()) {
                let pid = pid
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|&p| p != 0)
                    .ok_or(NEED_PID)?;
                self.process(pid)?;
            }
            return Ok(read);
        }
        let pid = self.target(args)?;
        let process = pid.map(|pid| self.process(pid)).transpose()?;
        // A debugging endpoint does not attest the host executable. Do not
        // use it to route around an exclusion on a supported Chromium host.
        if tool.starts_with("cdp_") {
            for app in ["brave", "chrome", "msedge"] {
                self.check_app(app)?;
            }
        }
        if tool.starts_with("compi_") {
            self.check_app("compi.exe")?;
        }
        if matches!(
            tool,
            "get_window_state" | "get_accessibility_tree" | "verify_state" | "zoom"
        ) && pid.is_none()
        {
            return Err(NEED_PID);
        }
        if READ_ONLY_TOOLS.contains(&tool) || VISUAL_TOOLS.contains(&tool) {
            return Ok(read);
        }
        let (app, action, direct) = match tool {
            "browser_tabs" => {
                let browser = args["browser"]
                    .as_str()
                    .filter(|s| matches!(*s, "brave" | "chrome"))
                    .ok_or("Choose Brave or Chrome")?;
                self.check_app(browser)?;
                if args
                    .get("count")
                    .is_some_and(|n| !matches!(n.as_u64(), Some(1..=20)))
                {
                    return Err("Choose between 1 and 20 actions");
                }
                if args.get("url").is_some() || args["op"] == "navigate" {
                    action::classify("cdp_navigate", args)?;
                }
                let action = match args["op"].as_str() {
                    Some("list" | "localhost") => return Ok(read),
                    Some("close") => Action::Confirm("Close tabs in"),
                    Some(
                        "create" | "navigate" | "reopen" | "switch" | "reload" | "back" | "forward",
                    ) => Action::Routine("Manage tabs in"),
                    _ => return Err("Unsupported browser action"),
                };
                (browser.to_owned(), action, true)
            }
            "arrange_window" => {
                let app = process.ok_or(NEED_PID)?;
                if !args["window_id"].as_u64().is_some_and(|id| id != 0) {
                    return Err("Choose a specific window");
                }
                (app, Action::Routine("Arrange"), true)
            }
            // Only local dispatch can bind an explicit desktop command. A
            // planner's native_action never inherits these permissions.
            "window_control" => {
                let app = process.ok_or(NEED_PID)?;
                if args["op"] != "quit" && !args["window_id"].as_u64().is_some_and(|id| id != 0) {
                    return Err("Choose a specific window");
                }
                let action = match args["op"].as_str() {
                    Some("move") => Action::Routine("Move"),
                    Some("minimize") => Action::Routine("Minimize"),
                    Some("close") => Action::Confirm("Close the window in"),
                    Some("quit") => Action::Confirm("Quit"),
                    _ => return Err("Unsupported window command"),
                };
                (app, action, true)
            }
            "haste_settings" => ("Haste".into(), Action::Routine("Show settings in"), true),
            // Lists only permitted apps, so there is no target to approve.
            "desktop_report" => return Ok(read),
            "media_control" => {
                let player = args["player"].as_str().unwrap_or("system audio");
                self.check_app(player)?;
                let verb = match args["op"].as_str() {
                    Some("play") => "Play",
                    Some("pause") => "Pause",
                    Some("next") => "Skip forward in",
                    Some("previous") => "Skip back in",
                    Some("mute") => "Mute",
                    Some("unmute") => "Unmute",
                    Some("quieter") => "Lower volume for",
                    Some("louder") => "Raise volume for",
                    None if args["op"]["volume"].as_u64().is_some_and(|n| n <= 100) => {
                        "Set volume for"
                    }
                    _ => return Err("Unknown audio action"),
                };
                (player.into(), Action::Routine(verb), true)
            }
            "native_action" => {
                let app = process.ok_or(NEED_PID)?;
                let action = match args["op"].as_str() {
                    Some("inspect") => return Ok(read),
                    Some("invoke" | "toggle" | "select") => action::classify("click", args)?,
                    Some("set_value") => action::classify("set_value", args)?,
                    Some("shortcut") => action::classify("hotkey", args)?,
                    Some("minimize") => Action::Routine("Minimize"),
                    Some("move") if args["window_id"].as_u64().is_some_and(|id| id != 0) => {
                        Action::Routine("Move")
                    }
                    Some("focus") => return Err(BACKGROUND_ONLY),
                    _ => return Err("Unsupported native action"),
                };
                (app, action, false)
            }
            "clipboard_read" if args.as_object().is_some_and(|a| a.is_empty()) => {
                ("clipboard".into(), Action::Routine("Read the"), true)
            }
            "clipboard_write"
                if args.as_object().is_some_and(|a| a.len() == 1)
                    && args["text"].as_str().is_some_and(|text| !text.is_empty()) =>
            {
                ("clipboard".into(), Action::Routine("Replace the"), true)
            }
            "clipboard_read" | "clipboard_write" => return Err("Invalid clipboard request"),
            "launch_app" | "show_app" => {
                let name = launch_name(args)?;
                self.check_app(name)?;
                (
                    name.to_string(),
                    Action::Routine("Open"),
                    tool == "show_app",
                )
            }
            "run_steps" => {
                let (app, action) = self.batch(args, pid, process, policy)?;
                (app, action, false)
            }
            "compi_send_message" => ("Compi".into(), Action::Confirm("Send a message to"), true),
            "cdp_navigate" | "cdp_type" | "cdp_click" | "cdp_eval" => {
                ("the browser".into(), action::classify(tool, args)?, true)
            }
            "browser_click"
            | "browser_type"
            | "browser_select"
            | "browser_pointer"
            | "browser_dialog"
            | "browser_download"
            | "browser_set_input_files" => {
                for key in ["target_id", "tab_id"] {
                    if args[key].as_str().is_none_or(str::is_empty) {
                        return Err("Choose a specific browser tab first");
                    }
                }
                if tool == "browser_dialog" && args["action"] == "inspect" {
                    return Ok(read);
                }
                ("the browser".into(), action::classify(tool, args)?, true)
            }
            _ => (
                process.ok_or(NEED_PID)?,
                action::classify(tool, args)?,
                false,
            ),
        };
        let name = executable(&app);
        let (decision, action) = match action {
            Action::Confirm(verb) if tool == "browser_tabs" => {
                let count = args["count"].as_u64().unwrap_or(1);
                let tabs = if count == 1 { "tab" } else { "tabs" };
                let which = if args["direction"] == "last" {
                    "the last "
                } else {
                    ""
                };
                (
                    Decision::Ask(format!("Close {which}{count} {tabs} in {name}?")),
                    Some(verb),
                )
            }
            Action::Confirm(verb) => (Decision::Ask(format!("{verb} {name}?")), Some(verb)),
            Action::Routine(verb) if policy == ApprovalPolicy::Strict => {
                (Decision::Ask(format!("{verb} {name}?")), Some(verb))
            }
            Action::Routine(_)
                if policy == ApprovalPolicy::Balanced
                    && !direct
                    && !listed(&self.allowlist.read().unwrap(), name) =>
            {
                (
                    Decision::Ask(format!("Allow routine actions in {name} for this task?")),
                    None,
                )
            }
            Action::Routine(_) => (Decision::Allow, None),
        };
        Ok(Assessment {
            decision,
            scope: Some(Scope {
                app: name.to_ascii_lowercase(),
                action,
            }),
        })
    }

    /// A label, window title or app-name search is not process identity.
    fn target(&self, args: &Value) -> Result<Option<u32>, &'static str> {
        let target = &args["target"];
        for fields in [args, target] {
            if fields["window_title"]
                .as_str()
                .is_some_and(|s| action::security_prompt(&action::words(s)))
            {
                return Err("Security and permission prompts are for the user");
            }
            for key in ["app", "process", "process_name", "launch_path", "path"] {
                if let Some(name) = fields[key].as_str() {
                    self.check_app(name)?;
                }
            }
            if fields.get("app").is_some_and(|v| !v.is_null())
                || fields.get("window").is_some_and(|v| !v.is_null())
                || fields
                    .get("screenshot_out_file")
                    .is_some_and(|v| !v.is_null())
            {
                return Err("Use a verified window, without file output");
            }
            if fields.get("scope").is_some_and(|v| v != "window")
                || fields
                    .get("delivery_mode")
                    .is_some_and(|v| v != "background")
                || fields
                    .get("foreground_fallback")
                    .is_some_and(|v| v != false)
                || fields["foreground"] == true
                || fields["activate"] == true
                || fields["dispatch"] == "foreground"
            {
                return Err(BACKGROUND_ONLY);
            }
        }
        if !args.is_object()
            || (!target.is_null() && !target.is_object())
            || target.get("kind").is_some_and(|v| v != "window")
            || (!target.is_null() && (args.get("pid").is_some() || args.get("window_id").is_some()))
        {
            return Err(BACKGROUND_ONLY);
        }
        args.get("pid")
            .filter(|v| !v.is_null())
            .or_else(|| target.get("pid").filter(|v| !v.is_null()))
            .map(|v| {
                v.as_u64()
                    .and_then(|pid| u32::try_from(pid).ok())
                    .filter(|&pid| pid != 0)
                    .ok_or(NEED_PID)
            })
            .transpose()
    }
}

impl Default for DefaultGate {
    fn default() -> Self {
        Self::new()
    }
}

impl SafetyGate for DefaultGate {
    fn decide(&self, tool: &str, args: &Value) -> Decision {
        self.assess(tool, args).decision
    }

    fn assess(&self, tool: &str, args: &Value) -> Assessment {
        self.review(tool, args).unwrap_or_else(|reason| Assessment {
            decision: Decision::Deny(reason.into()),
            scope: None,
        })
    }
}

const NEED_PID: &str = "Select a window by its process ID first";
const BACKGROUND_ONLY: &str = "Haste only acts in background windows";

pub(crate) fn check_app(name: &str, excluded: &[String]) -> Result<(), &'static str> {
    let app = executable(name);
    if app.is_empty()
        || [
            "consent",
            "credentialuibroker",
            "credentialui",
            "logonui",
            "winlogon",
            "smartscreen",
            "securityhealthhost",
            "sechealthui",
            "securityagent",
            "coreautha",
            "coreauthui",
            "tccd",
            "usernotificationcenter",
        ]
        .iter()
        .any(|p| app.eq_ignore_ascii_case(p))
        || listed(excluded, app)
    {
        return Err("This app is excluded or protected");
    }
    Ok(())
}

pub(crate) fn executable(path: &str) -> &str {
    let file = path
        .trim()
        .trim_matches(['"', '\''])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .trim_end_matches([' ', '.']);
    let file = file.strip_suffix(".app").unwrap_or(file);
    if let Some(canonical) = canonical_name(file) {
        return canonical;
    }
    match file.rsplit_once('.') {
        Some((stem, suffix)) if suffix.eq_ignore_ascii_case("exe") => stem,
        _ => file,
    }
}

pub(crate) fn canonical_name(file: &str) -> Option<&'static str> {
    let lower = file.to_ascii_lowercase();
    Some(match lower.as_str() {
        "brave browser" | "brave" => "brave",
        "google chrome" | "chrome" => "chrome",
        "microsoft edge" | "msedge" => "msedge",
        "mozilla firefox" | "firefox" => "firefox",
        "visual studio code" | "code" | "code - insiders" => "code",
        "cursor" => "cursor",
        "zed" => "zed",
        "compi" => "compi",
        "terminal" => "terminal",
        "iterm2" | "iterm" => "iterm2",
        "ghostty" => "ghostty",
        "kitty" => "kitty",
        "alacritty" => "alacritty",
        "wezterm" => "wezterm",
        "warp" => "warp",
        "finder" => "finder",
        "safari" => "safari",
        "spotify" => "spotify",
        "textedit" => "textedit",
        _ => return None,
    })
}

pub(crate) fn listed(list: &[String], app: &str) -> bool {
    let app = executable(app);
    !app.is_empty() && list.iter().any(|p| executable(p).eq_ignore_ascii_case(app))
}

fn launch_name(args: &Value) -> Result<&str, &'static str> {
    const BARE_NAME: &str = "Open a known application by executable name, without arguments";
    let fields = args.as_object().ok_or(BARE_NAME)?;
    if fields
        .keys()
        .any(|k| !matches!(k.as_str(), "name" | "session" | "start_minimized"))
    {
        return Err(BARE_NAME);
    }
    let name = args["name"].as_str().ok_or(BARE_NAME)?;
    let stem = executable(name);
    if name.len() > 100
        || name.trim() != name
        || name.ends_with('.')
        || name.contains(['/', '\\', ':', '"', '\''])
        || name.chars().any(char::is_control)
        || stem.starts_with('.')
        || stem.contains("..")
        || (stem.contains('.') && stem == name)
    {
        return Err(BARE_NAME);
    }
    Ok(name)
}

#[cfg(test)]
mod tests;
