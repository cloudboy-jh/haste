//! Cua Driver as the fallback computer-use surface: `cua-driver mcp`, a
//! curated tool subset, background-only by policy.

use crate::agent::mcp::{McpStdioClient, McpTool};
use crate::agent::model::ToolSpec;
use crate::error::{Error, Result};
use crate::which::{first_existing, which};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

/// Curated tools exposed to the model. Everything here runs in the background;
/// foreground/real-input tools are deliberately not advertised.
pub const CURATED_TOOLS: &[&str] = &[
    "list_apps",
    "list_windows",
    "launch_app",
    "get_window_state",
    "get_accessibility_tree",
    "get_desktop_state",
    "get_screen_size",
    "get_cursor_position",
    "run_steps",
    "run_script",
    "verify_state",
    "click",
    "double_click",
    "right_click",
    "drag",
    "scroll",
    "type_text",
    "press_key",
    "hotkey",
    "set_value",
    "invoke_menu",
    "move_cursor",
    "zoom",
    "kill_app",
    "clipboard_read",
    "clipboard_write",
    "get_browser_state",
    "browser_navigate",
    "browser_click",
    "browser_type",
    "browser_select",
    "browser_pointer",
    "browser_dialog",
    "browser_download",
    "browser_prepare",
    "browser_motion_policy",
    "start_session",
    "end_session",
    "get_session",
    "list_sessions",
    "set_agent_cursor_motion",
    "set_agent_cursor_badge",
    "set_agent_cursor_enabled",
    "set_agent_cursor_theme",
    "start_recording",
    "stop_recording",
    "check_permissions",
    "get_guide",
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
    mcp: McpStdioClient,
    tools: Vec<McpTool>,
}

impl CuaClient {
    pub async fn connect() -> Result<Arc<Self>> {
        let program = resolve_driver()?;
        let mcp = McpStdioClient::connect(&program, &["mcp"]).await?;
        let all = mcp.list_tools().await?;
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
        Ok(Arc::new(Self { mcp, tools }))
    }

    pub fn tools(&self) -> &[McpTool] {
        &self.tools
    }

    pub fn has_tool(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t.name == name)
    }

    pub async fn call(&self, name: &str, arguments: Value) -> Result<String> {
        self.mcp.call_tool(name, arguments).await
    }

    /// End the driver session so it releases anything held (keys, buttons)
    /// and runs its cursor/recording cleanup. Idempotent; best effort.
    pub async fn cleanup(&self) {
        if self.has_tool("end_session") {
            let _ = self.mcp.call_tool("end_session", json!({})).await;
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
