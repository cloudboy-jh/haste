//! Direct browser control via the Chrome DevTools Protocol (CDP).
//!
//! Attaches to an already-open debugging port (default `127.0.0.1:9222`) when
//! present; otherwise launches an isolated background Chrome/Edge profile on
//! that port so Haste never steals focus or mutates the user's daily profile.
//!
//! Captures console errors and failed network requests continuously into a
//! shared `DevArtifacts` buffer so every task finishes with real dev logs.

use crate::agent::model::ToolSpec;
use crate::agent::tools::LocalTool;
use crate::error::{Error, Result};
use crate::storage::{browser_profile_dir, now_unix_ms, screenshots_dir, DevArtifacts};
use base64::Engine as _;
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use tokio_tungstenite::tungstenite::Message;

const CDP_TIMEOUT: Duration = Duration::from_secs(20);

type PendingMap = Arc<Mutex<HashMap<i64, oneshot::Sender<Value>>>>;

/// Live CDP session attached to one browser page target.
pub struct CdpSession {
    tx: mpsc::UnboundedSender<String>,
    pending: PendingMap,
    next_id: AtomicI64,
    artifacts: Arc<Mutex<DevArtifacts>>,
}

impl CdpSession {
    /// Connect to a page target at `127.0.0.1:<port>`, launching an isolated
    /// background Chromium browser if nothing is listening there yet.
    pub async fn connect_or_launch(
        port: u16,
        artifacts: Arc<Mutex<DevArtifacts>>,
    ) -> Result<Arc<Self>> {
        let ws_url = match discover_page_ws(port).await {
            Ok(url) => url,
            Err(_) => {
                launch_isolated_browser(port)?;
                let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
                loop {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    if let Ok(url) = discover_page_ws(port).await {
                        break url;
                    }
                    if tokio::time::Instant::now() >= deadline {
                        return Err(Error::with_fix(
                            format!("browser did not expose CDP on 127.0.0.1:{port}"),
                            "launch Chrome or Edge with `--remote-debugging-port=9222` or check the browser path",
                        ));
                    }
                }
            }
        };

        let (ws, _) = tokio_tungstenite::connect_async(&ws_url)
            .await
            .map_err(|e| Error::new(format!("CDP WebSocket connect failed: {e}")))?;
        let (mut sink, mut stream) = ws.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));

        tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                if sink.send(Message::Text(msg.into())).await.is_err() {
                    break;
                }
            }
        });

        {
            let pending = pending.clone();
            let artifacts = artifacts.clone();
            tokio::spawn(async move {
                while let Some(Ok(frame)) = stream.next().await {
                    let Message::Text(text) = frame else {
                        continue;
                    };
                    let Ok(val) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    if let Some(id) = val.get("id").and_then(|v| v.as_i64()) {
                        let waiter = pending.lock().unwrap().remove(&id);
                        if let Some(ch) = waiter {
                            let _ = ch.send(val);
                        }
                    } else if let Some(method) = val.get("method").and_then(|v| v.as_str()) {
                        record_cdp_event(method, val.get("params"), &artifacts);
                    }
                }
                pending.lock().unwrap().clear();
            });
        }

        let session = Arc::new(Self {
            tx,
            pending,
            next_id: AtomicI64::new(1),
            artifacts,
        });

        // Enable domains so console errors and failed network calls accumulate
        // automatically throughout the run.
        let _ = session.send("Page.enable", json!({})).await;
        let _ = session.send("Runtime.enable", json!({})).await;
        let _ = session.send("Network.enable", json!({})).await;
        let _ = session.send("Accessibility.enable", json!({})).await;

        Ok(session)
    }

    pub async fn send(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let body = json!({ "id": id, "method": method, "params": params }).to_string();
        if self.tx.send(body).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return Err(Error::new("CDP WebSocket closed"));
        }
        match tokio::time::timeout(CDP_TIMEOUT, rx).await {
            Ok(Ok(reply)) => {
                if let Some(err) = reply.get("error") {
                    return Err(Error::new(format!("CDP `{method}` error: {err}")));
                }
                Ok(reply.get("result").cloned().unwrap_or(Value::Null))
            }
            Ok(Err(_)) => Err(Error::new(format!("CDP closed during `{method}`"))),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(Error::new(format!("CDP `{method}` timed out")))
            }
        }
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

async fn discover_page_ws(port: u16) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| Error::new(format!("http client: {e}")))?;
    let targets: Vec<Value> = client
        .get(format!("http://127.0.0.1:{port}/json/list"))
        .send()
        .await
        .map_err(|e| Error::new(format!("CDP list failed: {e}")))?
        .json()
        .await
        .map_err(|e| Error::new(format!("CDP list decode failed: {e}")))?;

    if let Some(ws) = targets.iter().find_map(|t| {
        if t.get("type").and_then(|v| v.as_str()) == Some("page") {
            t.get("webSocketDebuggerUrl")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        } else {
            None
        }
    }) {
        return Ok(ws);
    }
    Err(Error::new("no CDP page target open"))
}

fn find_browser_binary() -> Option<PathBuf> {
    #[cfg(windows)]
    let candidates = [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ];
    #[cfg(target_os = "macos")]
    let candidates = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    let candidates = [
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
    ];
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

fn launch_isolated_browser(port: u16) -> Result<()> {
    let bin = find_browser_binary().ok_or_else(|| {
        Error::with_fix(
            "no Chrome or Edge installation found for CDP",
            "install Google Chrome or Microsoft Edge",
        )
    })?;
    let profile = browser_profile_dir();
    let _ = std::fs::create_dir_all(&profile);
    let mut cmd = std::process::Command::new(&bin);
    cmd.args([
        &format!("--remote-debugging-port={port}"),
        &format!("--user-data-dir={}", profile.display()),
        "--no-first-run",
        "--no-default-browser-check",
        "--new-window",
        "about:blank",
    ])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn()
        .map_err(|e| Error::new(format!("could not launch {}: {e}", bin.display())))?;
    Ok(())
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

    async fn ensure(&self) -> Result<Arc<CdpSession>> {
        let mut guard = self.session.lock().await;
        if let Some(s) = guard.as_ref() {
            return Ok(s.clone());
        }
        let s = CdpSession::connect_or_launch(self.port, self.artifacts.clone()).await?;
        *guard = Some(s.clone());
        Ok(s)
    }

    pub fn tools(self: &Arc<Self>) -> Vec<Arc<dyn LocalTool>> {
        vec![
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

struct CdpNavigateTool(Arc<CdpHandle>);
impl LocalTool for CdpNavigateTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_navigate".into(),
            description: "Navigate the browser directly via CDP without touching OS focus.".into(),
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
            let s = self.0.ensure().await?;
            let res = s.send("Page.navigate", json!({ "url": url })).await?;
            tokio::time::sleep(Duration::from_millis(600)).await;
            self.0
                .artifacts
                .lock()
                .unwrap()
                .repro_steps
                .push(format!("Navigate to {url}"));
            Ok(serde_json::to_string(&res).unwrap_or_else(|_| "navigated".into()))
        })
    }
}

struct CdpSnapshotTool(Arc<CdpHandle>);
impl LocalTool for CdpSnapshotTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_snapshot".into(),
            description: "Read the current browser page URL, title, and compact interactive DOM/accessibility summary directly over CDP.".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        }
    }
    fn call(&self, _args: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            let s = self.0.ensure().await?;
            let expr = r#"(() => {
              const items = [];
              const nodes = document.querySelectorAll('a,button,input,textarea,select,[role="button"],[role="link"],[role="tab"],[contenteditable]');
              let i = 0;
              for (const el of nodes) {
                if (i >= 120) break;
                const r = el.getBoundingClientRect();
                if (r.width === 0 && r.height === 0) continue;
                const label = (el.getAttribute('aria-label') || el.innerText || el.placeholder || el.name || '').trim().slice(0, 80);
                items.push({ idx: i++, tag: el.tagName.toLowerCase(), id: el.id || undefined, label, x: Math.round(r.x + r.width/2), y: Math.round(r.y + r.height/2) });
              }
              return JSON.stringify({ url: location.href, title: document.title, interactive: items });
            })()"#;
            let res = s
                .send(
                    "Runtime.evaluate",
                    json!({ "expression": expr, "returnByValue": true }),
                )
                .await?;
            Ok(res
                .pointer("/result/value")
                .and_then(|v| v.as_str())
                .unwrap_or("{}")
                .to_string())
        })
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
            let s = self.0.ensure().await?;
            if let Some(sel) = args.get("selector").and_then(|v| v.as_str()) {
                let expr = format!(
                    "(() => {{ const el = document.querySelector({}); if (!el) return 'not_found'; el.scrollIntoView({{block:'center'}}); el.click(); return 'clicked'; }})()",
                    serde_json::to_string(sel).unwrap()
                );
                let res = s
                    .send("Runtime.evaluate", json!({ "expression": expr, "returnByValue": true }))
                    .await?;
                let status = res
                    .pointer("/result/value")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                self.0
                    .artifacts
                    .lock()
                    .unwrap()
                    .repro_steps
                    .push(format!("Click `{sel}` ({status})"));
                return Ok(json!({ "status": status, "changed": status == "clicked" }).to_string());
            }
            let x = args.get("x").and_then(|v| v.as_f64()).ok_or_else(|| Error::new("provide `selector` or `x`/`y`"))?;
            let y = args.get("y").and_then(|v| v.as_f64()).ok_or_else(|| Error::new("provide `selector` or `x`/`y`"))?;
            s.send("Input.dispatchMouseEvent", json!({ "type": "mousePressed", "x": x, "y": y, "button": "left", "clickCount": 1 })).await?;
            s.send("Input.dispatchMouseEvent", json!({ "type": "mouseReleased", "x": x, "y": y, "button": "left", "clickCount": 1 })).await?;
            self.0
                .artifacts
                .lock()
                .unwrap()
                .repro_steps
                .push(format!("Click page ({x:.0}, {y:.0})"));
            Ok(json!({ "status": "clicked", "changed": true }).to_string())
        })
    }
}

struct CdpTypeTool(Arc<CdpHandle>);
impl LocalTool for CdpTypeTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_type".into(),
            description: "Focus a CSS selector and insert text directly via CDP.".into(),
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
        Box::pin(async move {
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or_else(|| Error::new("missing `text`"))?;
            let s = self.0.ensure().await?;
            if let Some(sel) = args.get("selector").and_then(|v| v.as_str()) {
                let expr = format!(
                    "(() => {{ const el = document.querySelector({}); if (el) el.focus(); return !!el; }})()",
                    serde_json::to_string(sel).unwrap()
                );
                let _ = s.send("Runtime.evaluate", json!({ "expression": expr })).await;
            }
            s.send("Input.insertText", json!({ "text": text })).await?;
            Ok(json!({ "status": "typed", "changed": true }).to_string())
        })
    }
}

struct CdpEvalTool(Arc<CdpHandle>);
impl LocalTool for CdpEvalTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cdp_eval".into(),
            description: "Evaluate a JavaScript expression in the active CDP page and return its JSON value.".into(),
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
            let s = self.0.ensure().await?;
            let res = s
                .send(
                    "Runtime.evaluate",
                    json!({ "expression": expr, "returnByValue": true, "awaitPromise": true }),
                )
                .await?;
            Ok(serde_json::to_string(&res).unwrap_or_default())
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
            let s = self.0.ensure().await?;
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
