//! Compi daemon client: talks directly to Compi's per-user named pipe
//! (Windows) or Unix socket (macOS/Linux) with Compi's 5-byte framed JSON
//! control protocol. Negotiate v51 for thread metadata, retaining older clients.
//!
//! Used both to send dev artifacts to an open Compi session from History/Pill
//! and as direct-control tools (`compi_list_threads`, `compi_send_message`) in
//! Haste's agent loop.

#[cfg(any(windows, target_os = "macos"))]
pub mod work;

use crate::agent::model::ToolSpec;
use crate::agent::tools::LocalTool;
use crate::error::{Error, Result};
use base64::Engine as _;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const COMPI_PROTOCOL_VERSION: u32 = 51;
const CONTROL_FRAME: u8 = 1;
const MAX_CONTROL_BYTES: usize = 8 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiChat {
    pub id: String,
    #[serde(default = "default_harness")]
    pub harness: String,
    #[serde(default = "default_env")]
    pub environment: Value,
    pub folder: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<Value>,
}

fn default_harness() -> String {
    "omp".to_string()
}

fn default_env() -> Value {
    json!({ "type": "host" })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiThread {
    pub chat: CompiChat,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "thread_model")]
    pub model: Option<String>,
    #[serde(default)]
    pub created_ms: u64,
    #[serde(default)]
    pub updated_ms: u64,
    #[serde(default)]
    pub activity: String,
    #[serde(default)]
    pub open: bool,
}

// Compi sends either a model ID or a picker entry with a separate display name.
fn thread_model<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> std::result::Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Model {
        Id(String),
        Picker { value: String },
    }
    Ok(Option::<Model>::deserialize(de)?.map(|model| match model {
        Model::Id(id) | Model::Picker { value: id } => id,
    }))
}

#[derive(Debug, Clone)]
pub struct CompiImage {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// Discover available Compi daemon endpoints (default instance first, then any
/// local dev instances).
pub fn candidate_endpoints() -> Vec<String> {
    #[cfg(windows)]
    {
        let mut out = Vec::new();
        if let Some(sid) = windows_user_sid() {
            out.push(format!(r"\\.\pipe\compi-daemon-{sid}"));
            // Also probe local dev instances discovered in Compi's data dir.
            if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                let data_dir = std::path::PathBuf::from(local).join("Compi");
                if let Ok(entries) = std::fs::read_dir(&data_dir) {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().to_string();
                        if let Some(rest) = name.strip_prefix("workspace-") {
                            if let Some(instance) = rest.strip_suffix("-v1.json") {
                                if instance != "default" {
                                    out.push(format!(r"\\.\pipe\compi-daemon-{sid}-{instance}"));
                                }
                            }
                        }
                    }
                }
            }
        }
        out
    }
    #[cfg(unix)]
    {
        let runtime = std::env::var("COMPI_RUNTIME_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("XDG_RUNTIME_DIR")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .map(|d| format!("{d}/compi"))
            })
            .unwrap_or_else(|| format!("/tmp/compi-{}", unix_euid()));
        let mut out = vec![format!("{runtime}/default.sock")];
        if let Ok(entries) = std::fs::read_dir(&runtime) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("sock") {
                    let s = path.to_string_lossy().to_string();
                    if !out.contains(&s) {
                        out.push(s);
                    }
                }
            }
        }
        out
    }
}

#[cfg(windows)]
fn windows_user_sid() -> Option<String> {
    let mut cmd = std::process::Command::new("whoami");
    cmd.args(["/user", "/fo", "csv", "/nh"]);
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?.trim();
    // Format: "DOMAIN\User","S-1-5-21-..."
    let sid = line.rsplit(',').next()?.trim().trim_matches('"');
    if sid.starts_with("S-") {
        Some(sid.to_string())
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn unix_euid() -> u32 {
    unsafe { libc::geteuid() }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn unix_euid() -> u32 {
    let out = std::process::Command::new("id").arg("-u").output().ok();
    out.and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0)
}

trait PipeStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> PipeStream for T {}

pub struct CompiClient {
    stream: Box<dyn PipeStream>,
    next_id: u64,
    endpoint: String,
    protocol_version: u32,
}

impl CompiClient {
    /// Connect to the first reachable Compi daemon and complete the Hello
    /// handshake, negotiating the daemon's supported protocol.
    pub async fn connect() -> Result<Self> {
        let endpoints = candidate_endpoints();
        if endpoints.is_empty() {
            return Err(Error::with_fix(
                "could not resolve any Compi daemon endpoint",
                "start Compi and retry",
            ));
        }
        let mut last_err = None;
        for endpoint in endpoints {
            match Self::negotiate(&endpoint).await {
                Ok(client) => return Ok(client),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| {
            Error::with_fix(
                "Compi daemon is not running",
                "launch Compi so Haste can talk to its daemon",
            )
        }))
    }

    async fn negotiate(endpoint: &str) -> Result<Self> {
        match Self::connect_endpoint(endpoint, COMPI_PROTOCOL_VERSION).await {
            Err(error) => match parse_daemon_protocol(&error.message) {
                Some(version @ 48..=52) if version != COMPI_PROTOCOL_VERSION => {
                    Self::connect_endpoint(endpoint, version).await
                }
                _ => Err(error),
            },
            ok => ok,
        }
    }

    async fn connect_endpoint(endpoint: &str, protocol_version: u32) -> Result<Self> {
        let stream = connect_stream(endpoint).await?;
        let mut client = Self {
            stream,
            next_id: 1,
            endpoint: endpoint.to_string(),
            protocol_version,
        };
        client.hello().await?;
        Ok(client)
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    async fn hello(&mut self) -> Result<()> {
        let version = self.protocol_version;
        let reply = self
            .request(json!({
                "type": "hello",
                "protocol_version": version,
            }))
            .await?;
        let ver = reply
            .get("protocol_version")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        if reply["type"] != "hello" || ver != version {
            return Err(Error::with_fix(
                format!("Compi protocol mismatch (got {ver}, expected {version})"),
                "update Haste or Compi to matching protocol versions",
            ));
        }
        Ok(())
    }

    async fn request(&mut self, message: Value) -> Result<Value> {
        let value = self
            .exchange(message, |id, value: Value| {
                (value["request_id"].as_u64() == Some(id)).then_some(value)
            })
            .await?;
        if value["type"] == "error" {
            let msg = value["message"]
                .as_str()
                .unwrap_or("unknown Compi daemon error");
            return Err(Error::new(format!("Compi daemon: {msg}")));
        }
        Ok(value)
    }

    // A watch delivers its initial records *before* its correlated response.
    // Let that reader project them as they arrive rather than buffering events.
    async fn exchange<T: serde::de::DeserializeOwned>(
        &mut self,
        mut message: Value,
        mut receive: impl FnMut(u64, T) -> Option<T>,
    ) -> Result<T> {
        let id = self.next_id;
        self.next_id += 1;
        if let Value::Object(ref mut map) = message {
            map.insert("request_id".to_string(), json!(id));
        }
        let payload = serde_json::to_vec(&message)
            .map_err(|e| Error::new(format!("could not encode Compi request: {e}")))?;
        write_frame(&mut self.stream, &payload).await?;

        let deadline = tokio::time::Instant::now() + IO_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(Error::new("Compi daemon request timed out"));
            }
            let frame = tokio::time::timeout(remaining, read_frame(&mut self.stream))
                .await
                .map_err(|_| Error::new("Compi daemon request timed out"))??;
            let value = serde_json::from_slice(&frame)
                .map_err(|e| Error::new(format!("bad Compi daemon JSON: {e}")))?;
            if let Some(reply) = receive(id, value) {
                return Ok(reply);
            }
        }
    }

    pub async fn list_threads(&mut self) -> Result<Vec<CompiThread>> {
        let reply = self.request(json!({ "type": "list_threads" })).await?;
        let raw = reply
            .get("threads")
            .cloned()
            .unwrap_or(Value::Array(vec![]));
        serde_json::from_value(raw)
            .map_err(|e| Error::new(format!("could not decode Compi threads: {e}")))
    }

    /// Attach (`watch_chat`) and deliver text/files/images to a Compi thread.
    /// `delivery` is `"prompt"`, `"steer"`, or `"queue"`.
    pub async fn send_message(
        &mut self,
        chat: &CompiChat,
        text: &str,
        files: &[String],
        images: &[CompiImage],
        delivery: &str,
    ) -> Result<()> {
        self.request(json!({
            "type": "watch_chat",
            "chat": chat,
            "approval": "harness",
            "picks": {},
        }))
        .await?;

        let mut payload = serde_json::Map::new();
        payload.insert("type".into(), json!("send_chat"));
        payload.insert("chat".into(), json!(chat.id));
        payload.insert("text".into(), json!(text));
        payload.insert("delivery".into(), json!(delivery));
        if !files.is_empty() {
            payload.insert("files".into(), json!(files));
        }
        if !images.is_empty() {
            let encoded: Vec<Value> = images
                .iter()
                .take(4)
                .map(|img| {
                    json!({
                        "name": img.name,
                        "mime": img.mime,
                        "data": base64::engine::general_purpose::STANDARD.encode(&img.bytes),
                    })
                })
                .collect();
            payload.insert("images".into(), Value::Array(encoded));
        }
        self.request(Value::Object(payload)).await?;
        Ok(())
    }
}

/// Convenience helper: send a prompt or artifact bundle to the most recent open
/// Compi thread (or newest thread overall if none is open).
pub async fn send_to_latest_session(
    text: &str,
    images: &[CompiImage],
    delivery: &str,
) -> Result<String> {
    let mut client = CompiClient::connect().await?;
    let threads = client.list_threads().await?;
    let target = threads
        .iter()
        .find(|t| t.open)
        .or_else(|| threads.first())
        .ok_or_else(|| {
            Error::with_fix(
                "Compi has no active threads",
                "open a chat in Compi first, then send again",
            )
        })?
        .clone();
    client
        .send_message(&target.chat, text, &[], images, delivery)
        .await?;
    Ok(target.title.unwrap_or_else(|| target.chat.id.clone()))
}

#[cfg(windows)]
async fn connect_stream(endpoint: &str) -> Result<Box<dyn PipeStream>> {
    use tokio::net::windows::named_pipe::ClientOptions;
    let pipe = ClientOptions::new().open(endpoint).map_err(|e| {
        Error::with_fix(
            format!("could not open Compi pipe {endpoint}: {e}"),
            "make sure Compi is running",
        )
    })?;
    Ok(Box::new(pipe))
}

#[cfg(unix)]
async fn connect_stream(endpoint: &str) -> Result<Box<dyn PipeStream>> {
    let sock = tokio::net::UnixStream::connect(endpoint)
        .await
        .map_err(|e| {
            Error::with_fix(
                format!("could not connect to Compi socket {endpoint}: {e}"),
                "make sure Compi is running",
            )
        })?;
    #[cfg(target_os = "macos")]
    if !sock.peer_cred().is_ok_and(|peer| peer.uid() == unix_euid()) {
        return Err(Error::new("Could not verify the Compi socket owner"));
    }
    Ok(Box::new(sock))
}

async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, payload: &[u8]) -> Result<()> {
    if payload.len() > MAX_CONTROL_BYTES {
        return Err(Error::new("Compi control frame exceeds 8 MiB limit"));
    }
    let mut header = [0u8; 5];
    header[..4].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    header[4] = CONTROL_FRAME;
    w.write_all(&header)
        .await
        .map_err(|e| Error::new(format!("Compi write failed: {e}")))?;
    w.write_all(payload)
        .await
        .map_err(|e| Error::new(format!("Compi write failed: {e}")))?;
    w.flush()
        .await
        .map_err(|e| Error::new(format!("Compi flush failed: {e}")))?;
    Ok(())
}

async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Vec<u8>> {
    let mut header = [0u8; 5];
    r.read_exact(&mut header)
        .await
        .map_err(|e| Error::new(format!("Compi read failed: {e}")))?;
    if header[4] != CONTROL_FRAME {
        return Err(Error::new("Expected a Compi control frame"));
    }
    let len = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
    if len > MAX_CONTROL_BYTES {
        return Err(Error::new(format!("Compi frame too large ({len} bytes)")));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)
        .await
        .map_err(|e| Error::new(format!("Compi body read failed: {e}")))?;
    Ok(buf)
}

/// Local agent tools exposing Compi's daemon directly to Haste's loop.
pub fn compi_tools() -> Vec<Arc<dyn LocalTool>> {
    vec![Arc::new(CompiListThreadsTool), Arc::new(CompiSendTool)]
}

struct CompiListThreadsTool;

impl LocalTool for CompiListThreadsTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "compi_list_threads".to_string(),
            description: "List Compi coding-agent sessions/threads directly through Compi's daemon (never clicks Compi's UI).".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        }
    }

    fn call(&self, _arguments: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            let mut client = CompiClient::connect().await?;
            let threads = client.list_threads().await?;
            serde_json::to_string_pretty(&threads)
                .map_err(|e| Error::new(format!("encode threads: {e}")))
        })
    }
}

struct CompiSendTool;

impl LocalTool for CompiSendTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "compi_send_message".to_string(),
            description: "Send a prompt, steer, or dev artifacts directly into a Compi session through Compi's daemon.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "chat_id": { "type": "string", "description": "Compi thread chat.id (from compi_list_threads). Omit to target the latest open thread." },
                    "text": { "type": "string", "description": "Prompt or artifact markdown to send." },
                    "delivery": { "type": "string", "enum": ["prompt", "steer", "queue"], "default": "queue" }
                },
                "required": ["text"]
            }),
        }
    }

    fn call(&self, arguments: Value) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            let text = arguments
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or_else(|| Error::new("missing required `text`"))?;
            let delivery = arguments
                .get("delivery")
                .and_then(|v| v.as_str())
                .unwrap_or("queue");
            let chat_id = arguments.get("chat_id").and_then(|v| v.as_str());

            let mut client = CompiClient::connect().await?;
            let threads = client.list_threads().await?;
            let target = if let Some(id) = chat_id {
                threads
                    .into_iter()
                    .find(|t| t.chat.id == id)
                    .ok_or_else(|| Error::new(format!("Compi thread `{id}` not found")))?
            } else {
                threads
                    .iter()
                    .find(|t| t.open)
                    .or_else(|| threads.first())
                    .cloned()
                    .ok_or_else(|| Error::new("no Compi threads available"))?
            };
            client
                .send_message(&target.chat, text, &[], &[], delivery)
                .await?;
            Ok(format!(
                "sent to Compi thread `{}` ({})",
                target.chat.id,
                target.title.as_deref().unwrap_or("untitled")
            ))
        })
    }
}

fn parse_daemon_protocol(msg: &str) -> Option<u32> {
    let marker = "daemon protocol ";
    let idx = msg.find(marker)?;
    let rest = &msg[idx + marker.len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_threads_accepts_mixed_model_formats() {
        let chat = json!({"id": "demo", "folder": "site"});
        let threads: Vec<CompiThread> = serde_json::from_value(json!([
            {"chat": chat, "model": {"value": "provider/id", "name": "Display"}},
            {"chat": chat, "model": "old/id"},
            {"chat": chat, "model": null},
            {"chat": chat}
        ]))
        .unwrap();
        let ids: Vec<_> = threads.iter().map(|t| t.model.as_deref()).collect();
        assert_eq!(ids, [Some("provider/id"), Some("old/id"), None, None]);
    }

    #[tokio::test]
    async fn frame_round_trip() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let msg = br#"{"request_id":1,"type":"hello","protocol_version":50}"#;
        write_frame(&mut a, msg).await.unwrap();
        let got = read_frame(&mut b).await.unwrap();
        assert_eq!(got, msg);
    }
}
