//! Direct browser control via the Chrome DevTools Protocol (CDP).
//!
//! Only navigation creates a background tab. Never attach to a pre-existing
//! user tab. Other actions stay on the same Haste-owned target for this run.
//!
//! Captures console errors and failed network requests continuously into a
//! shared `DevArtifacts` buffer so every task finishes with real dev logs.

mod browser;
mod page;
#[cfg(test)]
mod tests;

use crate::agent::model::ToolSpec;
use crate::agent::tools::LocalTool;
use crate::error::{Error, Result};
use crate::storage::{now_unix_ms, screenshots_dir, DevArtifacts};
use base64::Engine as _;
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch, MappedMutexGuard, Mutex as AsyncMutex};
use tokio_tungstenite::tungstenite::Message;

const CDP_TIMEOUT: Duration = Duration::from_secs(20);

type Command = (String, oneshot::Sender<Value>);

/// Live CDP session attached to one browser page target.
pub struct CdpSession {
    tx: mpsc::Sender<Command>,
    target_id: String,
    load: watch::Receiver<page::Load>,
    inspection: Mutex<Option<page::Inspection>>,
    artifacts: Arc<Mutex<DevArtifacts>>,
}

impl CdpSession {
    /// Create a new background target, launching an isolated browser if needed.
    pub async fn connect_or_launch(
        port: u16,
        artifacts: Arc<Mutex<DevArtifacts>>,
    ) -> Result<Arc<Self>> {
        let endpoint = browser::endpoint(port).await?;
        let browser = Self::socket(endpoint, String::new(), artifacts.clone()).await?;
        let created = browser
            .send("Target.createTarget", json!({"url":"about:blank","background":true}))
            .await?;
        let id = created["targetId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            .ok_or_else(|| Error::new("CDP returned no valid background target ID"))?;
        Self::attach(port, id, artifacts).await
    }

    async fn attach(port: u16, id: &str, artifacts: Arc<Mutex<DevArtifacts>>) -> Result<Arc<Self>> {
        let url = format!("ws://127.0.0.1:{port}/devtools/page/{id}");
        let session = Self::socket(url, id.to_owned(), artifacts).await?;
        for method in ["Page.enable", "Runtime.enable", "Network.enable"] {
            session.send(method, json!({})).await?;
        }
        Ok(session)
    }

    async fn socket(
        url: String,
        target_id: String,
        artifacts: Arc<Mutex<DevArtifacts>>,
    ) -> Result<Arc<Self>> {
        let (mut ws, _) = tokio::time::timeout(CDP_TIMEOUT, tokio_tungstenite::connect_async(url))
            .await
            .map_err(|_| Error::new("CDP WebSocket connect timed out"))?
            .map_err(|e| Error::new(format!("CDP WebSocket connect failed: {e}")))?;
        // One in-flight request. Closing the socket drops the outstanding
        // reply and the receiver together; no orphaned pending requests.
        let (tx, mut rx) = mpsc::channel::<Command>(1);
        let (events, load) = watch::channel(page::Load::default());
        let session = Arc::new(Self {
            tx,
            target_id: target_id.clone(),
            load,
            inspection: Mutex::new(None),
            artifacts: artifacts.clone(),
        });
        tokio::spawn(async move {
            let mut pending: Option<oneshot::Sender<Value>> = None;
            loop {
                tokio::select! {
                    command = rx.recv(), if pending.is_none() => {
                        let Some((body, reply)) = command else { break };
                        if reply.is_closed() { continue }
                        if !matches!(tokio::time::timeout(CDP_TIMEOUT, ws.send(Message::Text(body.into()))).await, Ok(Ok(()))) {
                            break;
                        }
                        pending = Some(reply);
                    }
                    // Cancellation or timeout: never let a late reply stand
                    // in for the next command, and never replay the action.
                    _ = async { pending.as_mut().unwrap().closed().await }, if pending.is_some() => break,
                    frame = ws.next() => {
                        let text = match frame {
                            Some(Ok(Message::Text(text))) => text,
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                            _ => continue,
                        };
                        let Ok(val) = serde_json::from_str::<Value>(&text) else { break };
                        if val["id"] == 1 {
                            if let Some(reply) = pending.take() {
                                let _ = reply.send(val);
                            }
                        } else if let Some(method) = val["method"].as_str() {
                            if matches!(method, "Inspector.detached" | "Inspector.targetCrashed") {
                                break;
                            }
                            record_cdp_event(method, val.get("params"), &artifacts);
                            page::track_load(&events, &target_id, method, &val["params"]);
                        }
                    }
                }
            }
        });
        Ok(session)
    }

    pub async fn send(&self, method: &str, params: Value) -> Result<Value> {
        let body = json!({ "id": 1, "method": method, "params": params }).to_string();
        let (tx, rx) = oneshot::channel();
        let request = async {
            self.tx.send((body, tx)).await.map_err(|_| Error::new("CDP WebSocket closed"))?;
            rx.await.map_err(|_| Error::new(format!("CDP closed during `{method}`")))
        };
        let mut reply = tokio::time::timeout(CDP_TIMEOUT, request)
            .await
            .map_err(|_| Error::new(format!("CDP `{method}` timed out")))??;
        if let Some(err) = reply.get("error") {
            return Err(Error::new(format!("CDP `{method}` error: {err}")));
        }
        reply.get_mut("result").map(Value::take)
            .ok_or_else(|| Error::new(format!("CDP `{method}` returned no result")))
    }

    pub fn artifacts_snapshot(&self) -> DevArtifacts {
        self.artifacts.lock().unwrap().clone()
    }
}

fn record_cdp_event(method: &str, params: Option<&Value>, artifacts: &Arc<Mutex<DevArtifacts>>) {
    let Some(params) = params else {
        return;
    };
    match method {
        "Runtime.consoleAPICalled" => {
            let kind = params.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if matches!(kind, "error" | "assert") {
                let text = params
                    .get("args")
                    .and_then(|a| a.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| {
                                item.get("value")
                                    .and_then(|v| v.as_str().map(str::to_string).or_else(|| Some(v.to_string())))
                                    .or_else(|| item.get("description").and_then(|d| d.as_str()).map(str::to_string))
                            })
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                if !text.trim().is_empty() {
                    artifacts
                        .lock()
                        .unwrap()
                        .console_errors
                        .push(format!("[console.{kind}] {text}"));
                }
            }
        }
        "Runtime.exceptionThrown" => {
            let desc = params
                .pointer("/exceptionDetails/exception/description")
                .or_else(|| params.pointer("/exceptionDetails/text"))
                .and_then(|v| v.as_str())
                .unwrap_or("Uncaught exception");
            artifacts
                .lock()
                .unwrap()
                .console_errors
                .push(format!("[exception] {desc}"));
        }
        "Network.responseReceived" => {
            let status = params
                .pointer("/response/status")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if status >= 400 {
                let url = params
                    .pointer("/response/url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("?");
                artifacts
                    .lock()
                    .unwrap()
                    .network_logs
                    .push(format!("HTTP {status} {url}"));
            }
        }
        "Network.loadingFailed" => {
            let err = params
                .get("errorText")
                .and_then(|v| v.as_str())
                .unwrap_or("request failed");
            let typ = params
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("resource");
            artifacts
                .lock()
                .unwrap()
                .network_logs
                .push(format!("FAILED ({typ}): {err}"));
        }
        _ => {}
    }
}

/// Shared lazy CDP handle used by Haste's direct browser tools.
pub struct CdpHandle {
    port: u16,
    session: AsyncMutex<Option<Arc<CdpSession>>>,
    artifacts: Arc<Mutex<DevArtifacts>>,
}

impl CdpHandle {
    pub fn new(port: u16, artifacts: Arc<Mutex<DevArtifacts>>) -> Arc<Self> {
        Arc::new(Self {
            port,
            session: AsyncMutex::new(None),
            artifacts,
        })
    }

    // Hold the guard through the entire operation (not just connection setup).
    // Only the liveness probe can be retried, never the requested action.
    async fn session(&self, navigate: bool) -> Result<MappedMutexGuard<'_, Arc<CdpSession>>> {
        let mut guard = self.session.lock().await;
        if let Some(s) = guard.as_ref() {
            if s.tx.is_closed() || s.send("Page.getFrameTree", json!({})).await.is_err() {
                *guard = match CdpSession::attach(self.port, &s.target_id, self.artifacts.clone()).await {
                    Ok(reconnected) => Some(reconnected),
                    Err(_) if navigate => None,
                    Err(e) => return Err(Error::new(format!("Haste tab disconnected: {e}"))),
                };
            }
        }
        if guard.is_none() {
            if !navigate {
                return Err(Error::new("No Haste tab. Use cdp_navigate first."));
            }
            *guard = Some(CdpSession::connect_or_launch(self.port, self.artifacts.clone()).await?);
        }
        if !navigate {
            guard.as_ref().unwrap().wait_for_load(None).await?;
        }
        Ok(tokio::sync::MutexGuard::map(guard, |s| s.as_mut().unwrap()))
    }

    pub fn tools(self: &Arc<Self>) -> Vec<Arc<dyn LocalTool>> {
        vec![
            Arc::new(CdpTabsTool(self.clone())),
            Arc::new(CdpInspectTool(self.clone())),
            Arc::new(CdpNavigateTool(self.clone())),
            Arc::new(CdpSnapshotTool(self.clone())),
            Arc::new(CdpClickTool(self.clone())),
            Arc::new(CdpTypeTool(self.clone())),
            Arc::new(CdpEvalTool(self.clone())),
            Arc::new(CdpScreenshotTool(self.clone())),
            Arc::new(CdpLogsTool(self.clone())),
        ]
    }
}

struct CdpTabsTool(Arc<CdpHandle>);
impl LocalTool for CdpTabsTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_tabs".into(),
            description: "List page titles and URLs on the configured debugging port without starting or changing the browser.".into(),
            parameters: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        }
    }
    fn call(&self, _args: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move { browser::tabs(self.0.port).await })
    }
}

struct CdpNavigateTool(Arc<CdpHandle>);
impl LocalTool for CdpNavigateTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_navigate".into(),
            description: "Open an HTTP(S) URL in Haste's background tab. Returns the loaded title and final URL.".into(),
            parameters: json!({
                "type": "object",
                "properties": { "url": { "type": "string" } },
                "required": ["url"]
            }),
        }
    }
    fn call(&self, args: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            let url = args
                .get("url")
                .and_then(|v| v.as_str())
                .ok_or_else(|| Error::new("missing `url`"))?;
            let url = page::http_url(url)?;
            let s = self.0.session(true).await?;
            let res = s.navigate(&url).await?;
            self.0
                .artifacts
                .lock()
                .unwrap()
                .repro_steps
                .push(format!("Navigate to {url}"));
            Ok(res.to_string())
        })
    }
}

struct CdpSnapshotTool(Arc<CdpHandle>);
impl LocalTool for CdpSnapshotTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_snapshot".into(),
            description: "Read the title, URL and interactive elements of Haste's background tab after cdp_navigate.".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        }
    }
    fn call(&self, _args: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move { self.0.session(false).await?.snapshot().await })
    }
}

/// Internal preflight. The runner passes the original action arguments and
/// binds the decision to the returned expected_target, not the CSS selector.
struct CdpInspectTool(Arc<CdpHandle>);
impl LocalTool for CdpInspectTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_inspect".into(),
            description: "Inspect the actual target of a pending CDP action.".into(),
            parameters: json!({ "type": "object" }),
        }
    }
    fn call(&self, args: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move { self.0.session(false).await?.inspect(&args).await })
    }
}

struct CdpClickTool(Arc<CdpHandle>);
impl LocalTool for CdpClickTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_click".into(),
            description: "Click a CSS selector or page coordinates directly via CDP (background, no OS cursor move).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "selector": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" }
                }
            }),
        }
    }
    fn call(&self, args: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            let s = self.0.session(false).await?;
            let result = s.act(&args, false).await?;
            let step = match args["selector"].as_str() {
                Some(selector) => format!("Click `{selector}`"),
                None => format!("Click page ({}, {})", args["x"], args["y"]),
            };
            self.0.artifacts.lock().unwrap().repro_steps.push(step);
            Ok(result)
        })
    }
}

struct CdpTypeTool(Arc<CdpHandle>);
impl LocalTool for CdpTypeTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_type".into(),
            description: "Insert text in an editable CSS target, or the focused editable field in Haste's tab.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "selector": { "type": "string" },
                    "text": { "type": "string" }
                },
                "required": ["text"]
            }),
        }
    }
    fn call(&self, args: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move { self.0.session(false).await?.act(&args, true).await })
    }
}

struct CdpEvalTool(Arc<CdpHandle>);
impl LocalTool for CdpEvalTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_eval".into(),
            description: "Evaluate a JavaScript expression in Haste's background tab and return its JSON value.".into(),
            parameters: json!({
                "type": "object",
                "properties": { "expression": { "type": "string" } },
                "required": ["expression"]
            }),
        }
    }
    fn call(&self, args: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            let expr = args
                .get("expression")
                .and_then(|v| v.as_str())
                .ok_or_else(|| Error::new("missing `expression`"))?;
            let s = self.0.session(false).await?;
            Ok(s.evaluate(expr, None).await?.to_string())
        })
    }
}

struct CdpScreenshotTool(Arc<CdpHandle>);
impl LocalTool for CdpScreenshotTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_screenshot".into(),
            description: "Capture a PNG screenshot of the browser page directly via CDP and save it as a dev artifact.".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        }
    }
    fn call(&self, _args: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            let s = self.0.session(false).await?;
            let res = s
                .send("Page.captureScreenshot", json!({ "format": "png" }))
                .await?;
            let b64 = res
                .get("data")
                .and_then(|v| v.as_str())
                .ok_or_else(|| Error::new("CDP screenshot returned no data"))?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| Error::new(format!("bad screenshot base64: {e}")))?;
            let dir = screenshots_dir();
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!("cdp-{}.png", now_unix_ms()));
            std::fs::write(&path, &bytes)
                .map_err(|e| Error::new(format!("could not save screenshot: {e}")))?;
            self.0.artifacts.lock().unwrap().screenshots.push(path.clone());
            Ok(json!({ "path": path.display().to_string(), "bytes": bytes.len() }).to_string())
        })
    }
}

struct CdpLogsTool(Arc<CdpHandle>);
impl LocalTool for CdpLogsTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_logs".into(),
            description: "Return captured browser console errors and failed network logs for this run.".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        }
    }
    fn call(&self, _args: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            let snap = self.0.artifacts.lock().unwrap().clone();
            Ok(serde_json::to_string_pretty(&snap).unwrap_or_default())
        })
    }
}
