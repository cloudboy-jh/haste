//! Minimal MCP stdio client (JSON-RPC 2.0 over a child process's pipes).
//! Haste speaks this to `cua-driver mcp`.

use crate::error::{Error, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, Mutex as AsyncMutex};

pub const PROTOCOL_VERSION: &str = "2025-06-18";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Deserialize)]
pub struct McpTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "inputSchema")]
    pub input_schema: Value,
}

type PendingMap = Arc<Mutex<HashMap<i64, oneshot::Sender<Value>>>>;

pub struct McpStdioClient {
    program: PathBuf,
    stdin: AsyncMutex<tokio::process::ChildStdin>,
    pending: PendingMap,
    next_id: AtomicI64,
    _child: Child,
}

impl McpStdioClient {
    /// Spawn the server, run the MCP handshake, and return a connected client.
    pub async fn connect(program: &Path, args: &[&str]) -> Result<Self> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut child = cmd.spawn().map_err(|e| {
            Error::with_fix(
                format!("could not start {}: {e}", program.display()),
                "install the driver or point CUA_DRIVER_PATH at it",
            )
        })?;

        let stdin = child.stdin.take().ok_or_else(|| no_stdio(program))?;
        let stdout = child.stdout.take().ok_or_else(|| no_stdio(program))?;

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        {
            let pending = pending.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                        continue;
                    };
                    // Responses carry an id and no method; notifications and
                    // server-initiated requests are ignored.
                    if value.get("method").is_none() {
                        if let Some(id) = value.get("id").and_then(|i| i.as_i64()) {
                            let waiter = pending.lock().unwrap().remove(&id);
                            if let Some(tx) = waiter {
                                let _ = tx.send(value);
                            }
                        }
                    }
                }
                // EOF: wake every waiter so none hangs until timeout.
                pending.lock().unwrap().clear();
            });
        }

        let client = Self {
            program: program.to_path_buf(),
            stdin: AsyncMutex::new(stdin),
            pending,
            next_id: AtomicI64::new(1),
            _child: child,
        };
        client.initialize().await?;
        Ok(client)
    }

    async fn initialize(&self) -> Result<Value> {
        let result = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "haste", "version": env!("CARGO_PKG_VERSION") }
                }),
            )
            .await?;
        self.notify("notifications/initialized", json!({})).await?;
        Ok(result)
    }

    async fn send_line(&self, value: &Value) -> Result<()> {
        let mut line = serde_json::to_string(value)
            .map_err(|e| Error::new(format!("could not encode an mcp message: {e}")))?;
        line.push('\n');
        let mut stdin = self.stdin.lock().await;
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| self.io_error("write", &e))?;
        stdin
            .flush()
            .await
            .map_err(|e| self.io_error("flush", &e))?;
        Ok(())
    }

    fn io_error(&self, what: &str, e: &std::io::Error) -> Error {
        Error::with_fix(
            format!("mcp {what} to {} failed: {e}", self.program.display()),
            "run `haste doctor`",
        )
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);

        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Err(e) = self.send_line(&message).await {
            self.pending.lock().unwrap().remove(&id);
            return Err(e);
        }

        match tokio::time::timeout(REQUEST_TIMEOUT, rx).await {
            Ok(Ok(mut value)) => {
                if let Some(err) = value.get("error") {
                    if !err.is_null() {
                        return Err(Error::new(format!("mcp `{method}` failed: {err}")));
                    }
                }
                Ok(value["result"].take())
            }
            Ok(Err(_)) => Err(Error::with_fix(
                format!(
                    "{} closed while `{method}` was in flight",
                    self.program.display()
                ),
                "run `haste doctor`",
            )),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(Error::new(format!("mcp `{method}` timed out")))
            }
        }
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.send_line(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await
    }

    pub async fn list_tools(&self) -> Result<Vec<McpTool>> {
        #[derive(Deserialize)]
        struct Page {
            #[serde(default)]
            tools: Vec<McpTool>,
            #[serde(default, rename = "nextCursor")]
            next_cursor: Option<String>,
        }

        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let result = self.request("tools/list", params).await?;
            let page: Page = serde_json::from_value(result)
                .map_err(|e| Error::new(format!("bad tools/list reply: {e}")))?;
            tools.extend(page.tools);
            match page.next_cursor {
                Some(c) if !c.is_empty() => cursor = Some(c),
                _ => break,
            }
        }
        Ok(tools)
    }

    /// Call a tool; joins its text content. An `isError` reply becomes an Err.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<String> {
        self.call_observed(name, arguments, |_| {}).await
    }

    pub(super) async fn call_observed(
        &self,
        name: &str,
        arguments: Value,
        observe: impl FnOnce(&Value),
    ) -> Result<String> {
        let result = self
            .request(
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            )
            .await?;
        let is_error = result
            .get("isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mut texts = Vec::new();
        if let Some(content) = result.get("content").and_then(|c| c.as_array()) {
            for item in content {
                if item.get("type").and_then(|t| t.as_str()) == Some("text") {
                    if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                        texts.push(text.to_string());
                    }
                }
            }
        }
        let joined = if texts.is_empty() {
            serde_json::to_string(&result).unwrap_or_default()
        } else {
            texts.join("\n")
        };
        let state = &result["structuredContent"];
        if is_error
            || state["status"] == "refused"
            || !state["refusal"].is_null()
            || state["ok"] == false
            || state["success"] == false
            || state["steps"].as_array().is_some_and(|steps| {
                steps.iter().any(|step| {
                    step["ok"] == false || step["status"] == "error" || !step["error"].is_null()
                })
            })
        {
            Err(Error::new(joined))
        } else {
            observe(state);
            if matches!(name, "list_windows" | "list_apps" | "parse_visual_regions")
                && state.is_object()
            {
                return Ok(state.to_string());
            }
            Ok(joined)
        }
    }
}

fn no_stdio(program: &Path) -> Error {
    Error::new(format!("{} did not expose stdio pipes", program.display()))
}
