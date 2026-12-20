//! Cua Driver as the fallback computer-use surface: `cua-driver mcp`, a
//! curated tool subset, background-only by policy.

mod fallback;
mod geometry;

use crate::integrations::mcp::{McpStdioClient, McpTool};
use crate::agent::model::ToolSpec;
use crate::error::{Error, Result};
use crate::which::{first_existing, which};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Curated tools exposed to the model. Everything here runs in the background;
/// foreground/real-input tools are deliberately not advertised.
pub const CURATED_TOOLS: &[&str] = &[
    "list_apps",
    "list_windows",
    "get_guide",
    "parse_visual_regions",
    "get_window_state",
    "get_accessibility_tree",
    "run_steps",
    "verify_state",
    "click",
    "double_click",
    "right_click",
    "drag",
    "scroll",
    "type_text",
    "press_key",
    "set_value",
    "invoke_menu",
    "move_cursor",
    "zoom",
    "get_browser_state",
    "browser_click",
    "browser_type",
    "browser_select",
    "browser_pointer",
];

pub fn resolve_driver() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("CUA_DRIVER_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
    }
    if let Some(path) = which("cua-driver") {
        return Ok(path);
    }
    let mut known = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            known.push(PathBuf::from(&local).join("Programs/Cua/cua-driver/bin/cua-driver.exe"));
        }
    }
    #[cfg(not(windows))]
    {
        known.push(PathBuf::from("/opt/homebrew/bin/cua-driver"));
        known.push(PathBuf::from("/usr/local/bin/cua-driver"));
        if let Some(home) = std::env::var_os("HOME") {
            known.push(PathBuf::from(home).join(".local/bin/cua-driver"));
        }
    }
    first_existing(&known).ok_or_else(|| {
        Error::with_fix(
            "cua-driver was not found",
            "install Cua Driver (https://cua.ai/cua-driver) or set CUA_DRIVER_PATH",
        )
    })
}

/// `cua-driver --version` output, for doctor.
pub async fn driver_version(program: &std::path::Path) -> Result<String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let output = cmd
        .output()
        .await
        .map_err(|e| Error::new(format!("could not run {}: {e}", program.display())))?;
    if !output.status.success() {
        return Err(Error::new(format!(
            "cua-driver --version failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub struct CuaClient {
    mcp: Arc<McpStdioClient>,
    tools: Arc<Vec<McpTool>>,
    capture: Mutex<geometry::Capture>,
    browser: Mutex<Option<BrowserBinding>>,
    session: String,
    active: AtomicBool,
    has_cursor_control: bool,
}

struct BrowserBinding {
    id: String,
    pid: u64,
    tab: Option<String>,
    labels: std::collections::HashMap<String, String>,
}

impl CuaClient {
    pub async fn connect() -> Result<Arc<Self>> {
        let program = resolve_driver()?;
        let mcp = McpStdioClient::connect(&program, &["mcp"]).await?;
        let all = mcp.list_tools().await?;
        let has_cursor_control = all.iter().any(|t| t.name == "set_agent_cursor_enabled");
        let tools: Vec<McpTool> = all
            .into_iter()
            .filter(|t| CURATED_TOOLS.contains(&t.name.as_str()))
            .collect();
        if tools.is_empty() {
            return Err(Error::with_fix(
                "cua-driver mcp exposed none of the expected tools",
                "update Cua Driver (`cua-driver update --apply`)",
            ));
        }
        Ok(Arc::new(Self {
            mcp: Arc::new(mcp),
            tools: Arc::new(tools),
            capture: Mutex::default(),
            browser: Mutex::default(),
            session: format!("haste-{}", std::process::id()),
            active: AtomicBool::new(false),
            has_cursor_control,
        }))
    }

    pub(crate) fn fork(&self) -> Arc<Self> {
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Arc::new(Self {
            mcp: self.mcp.clone(),
            tools: self.tools.clone(),
            capture: Mutex::default(),
            browser: Mutex::default(),
            session: format!("{}-{}", self.session, NEXT.fetch_add(1, Ordering::Relaxed)),
            active: AtomicBool::new(false),
            has_cursor_control: self.has_cursor_control,
        })
    }

    pub fn tools(&self) -> &[McpTool] {
        &self.tools
    }

    pub fn has_tool(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t.name == name)
    }

    pub(crate) fn screen_point(&self, args: &Value) -> Option<geometry::Point> {
        self.capture.lock().unwrap().resolve(args)
    }

    pub(crate) fn policy_context(&self, name: &str, args: &mut Value) -> Result<()> {
        if name == "parse_visual_regions" {
            let capture = self.capture.lock().unwrap();
            if capture.capture_id().is_none() || capture.capture_id() != args["capture_id"].as_str()
            {
                return Err(Error::new("Read this window before inspecting its image."));
            }
        }
        if matches!(
            name,
            "click" | "right_click" | "double_click" | "type_text" | "set_value"
        ) {
            let capture = self.capture.lock().unwrap();
            if !capture.belongs_to(args.get("target").unwrap_or(args)) {
                return Err(Error::new(
                    "stale: observe this process and window before acting.",
                ));
            }
            if let Some(token) = args["element_token"].as_str() {
                if !capture.labels().contains_key(token) {
                    return Err(Error::new("stale: unknown or protected control."));
                }
            } else if args.get("x").is_some() {
                if capture.capture_id().is_none()
                    || capture.capture_id() != args["capture_id"].as_str()
                {
                    return Err(Error::new("stale: use the current window capture ID."));
                }
            } else {
                return Err(Error::new(
                    "Select a specific control from the window snapshot.",
                ));
            }
        }
        if name.starts_with("browser_")
            || name == "get_browser_state" && args.get("target_id").is_some()
        {
            let binding = self.browser.lock().unwrap();
            let browser = binding
                .as_ref()
                .filter(|b| args["target_id"] == b.id)
                .ok_or_else(|| Error::new("Bind this browser by process and window first."))?;
            args["pid"] = json!(browser.pid);
            if name != "get_browser_state" {
                if browser.tab.is_none() || browser.tab.as_deref() != args["tab_id"].as_str() {
                    return Err(Error::new("Read this tab before acting."));
                }
                args["element_label"] =
                    json!(args["ref"].as_str().and_then(|r| browser.labels.get(r)));
            }
        } else if name == "get_browser_state" {
            if arguments_missing_window(args) {
                return Err(Error::new("Choose a browser process and window first."));
            }
        } else if matches!(
            name,
            "click"
                | "double_click"
                | "right_click"
                | "press_key"
                | "hotkey"
                | "run_steps"
                | "set_value"
                | "type_text"
                | "invoke_menu"
                | "drag"
                | "scroll"
        ) {
            self.capture.lock().unwrap().annotate(args);
        }
        Ok(())
    }

    pub async fn call(&self, name: &str, mut arguments: Value) -> Result<String> {
        let tool = self
            .tools
            .iter()
            .find(|tool| tool.name == name)
            .ok_or_else(|| Error::new("Unsupported background operation."))?;
        if tool
            .input_schema
            .pointer("/properties/delivery_mode")
            .is_some()
        {
            arguments["delivery_mode"] = json!("background");
        }
        if tool
            .input_schema
            .pointer("/properties/foreground_fallback")
            .is_some()
        {
            arguments["foreground_fallback"] = json!(false);
        }
        if tool.input_schema.pointer("/properties/session").is_some() {
            arguments["session"] = json!(self.session);
            if !self.active.load(Ordering::Acquire) {
                self.mcp
                    .call_tool("start_session", json!({"session": self.session}))
                    .await?;
                self.active.store(true, Ordering::Release);
                if self.has_cursor_control {
                    self.mcp
                        .call_tool(
                            "set_agent_cursor_enabled",
                            json!({
                                "session": self.session, "enabled": false
                            }),
                        )
                        .await?;
                }
            }
        }
        if name == "get_browser_state" {
            let pid = arguments["pid"].as_u64();
            let tab = arguments["tab_id"].as_str().map(str::to_owned);
            if pid.is_some() {
                *self.browser.lock().unwrap() = None;
            }
            return self
                .mcp
                .call_observed(name, arguments, |state| {
                    let mut binding = self.browser.lock().unwrap();
                    if let Some(pid) = pid {
                        if let Some(id) = state["target_id"].as_str().filter(|_| {
                            state["binding_quality"] == "exact" && state["mutation_allowed"] == true
                        }) {
                            *binding = Some(BrowserBinding {
                                id: id.into(),
                                pid,
                                tab: None,
                                labels: Default::default(),
                            });
                        }
                    } else if let Some(browser) = binding.as_mut() {
                        browser.tab = tab;
                        browser.labels.clear();
                        let refs = state.get("refs").unwrap_or(&state["snapshot"]["refs"]);
                        for item in refs.as_array().into_iter().flatten() {
                            if let (Some(key), Some(label)) = (
                                item["ref"].as_str(),
                                item["name"].as_str().or_else(|| item["label"].as_str()),
                            ) {
                                browser.labels.insert(key.into(), label.into());
                            }
                        }
                    }
                })
                .await;
        }
        if name == "get_window_state" {
            if arguments.get("tree_format").is_none()
                && arguments["include_accessibility_tree"] != false
            {
                arguments["tree_format"] = json!("both");
            }
            return self
                .mcp
                .call_observed(name, arguments, |state| {
                    self.capture.lock().unwrap().update(state);
                })
                .await;
        }
        self.mcp.call_tool(name, arguments).await
    }

    /// End the driver session so it releases anything held (keys, buttons)
    /// and runs its cursor/recording cleanup. Idempotent; best effort.
    pub async fn cleanup(&self) {
        *self.capture.lock().unwrap() = geometry::Capture::default();
        *self.browser.lock().unwrap() = None;
        if self.active.swap(false, Ordering::AcqRel) {
            let _ = self
                .mcp
                .call_tool("end_session", json!({"session": self.session}))
                .await;
        }
    }

    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        self.tools
            .iter()
            .map(|t| ToolSpec {
                name: t.name.clone(),
                description: t.description.clone(),
                parameters: if t.input_schema.is_null() {
                    json!({ "type": "object" })
                } else {
                    t.input_schema.clone()
                },
            })
            .collect()
    }
}

fn arguments_missing_window(args: &Value) -> bool {
    args["pid"].as_u64().is_none() || args["window_id"].as_u64().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires a local Cua driver"]
    async fn consecutive_tasks_reopen_the_driver_session() {
        let client = CuaClient::connect().await.unwrap();
        for _ in 0..2 {
            let windows = client
                .call("list_windows", json!({"pid":std::process::id()}))
                .await;
            let mut active = false;
            let state = client
                .mcp
                .call_observed("get_session", json!({"session":client.session}), |s| {
                    active = s["session"] == client.session
                        && s["state"] == "active"
                        && s["cursor_visible"] == false;
                })
                .await;
            client.cleanup().await;
            state.unwrap();
            assert!(active);
            assert!(
                serde_json::from_str::<Value>(&windows.unwrap()).unwrap()["windows"].is_array()
            );
        }
    }
}
