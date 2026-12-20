use super::Browser;
use crate::error::{Error, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio_tungstenite::{tungstenite::Message, WebSocketStream};

#[cfg(any(windows, test))]
pub(super) struct Endpoint {
    pub port: u16,
    path: String,
}

#[cfg(any(windows, test))]
impl Endpoint {
    pub fn read(profile: &std::path::Path) -> Option<Self> {
        use std::io::Read;
        let path = profile.join("DevToolsActivePort");
        if !path.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let mut contents = String::new();
        std::fs::File::open(path)
            .ok()?
            .take(128)
            .read_to_string(&mut contents)
            .ok()?;
        Self::parse(&contents)
    }

    pub fn parse(contents: &str) -> Option<Self> {
        let mut lines = contents.lines();
        let number = lines.next()?;
        let port = number.parse::<u16>().ok()?;
        let path = lines.next()?;
        if port == 0 || !number.bytes().all(|c| c.is_ascii_digit()) || lines.next().is_some() {
            return None;
        }
        // Approval-only servers can publish the bare browser path; other
        // versions append a UUID. Never interpret data here as a host or URL.
        if path != "/devtools/browser" {
            let id = path.strip_prefix("/devtools/browser/")?;
            if id.len() != 36
                || !id.bytes().enumerate().all(|(i, c)| match i {
                    8 | 13 | 18 | 23 => c == b'-',
                    _ => c.is_ascii_hexdigit(),
                })
            {
                return None;
            }
        }
        Some(Self {
            port,
            path: path.into(),
        })
    }
}

#[cfg(windows)]
pub(super) async fn open(browser: Browser) -> Result<Socket> {
    let (endpoint, owner) = super::owner::discover(browser)?;
    let stream = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, endpoint.port))
        .await
        .map_err(|_| {
            Error::new("The paired browser isn't listening. Check its remote debugging settings.")
        })?;
    // Check the accepted connection too, before revealing the WebSocket path.
    owner.check_connection(&stream)?;
    Socket::handshake(stream, &endpoint).await
}

#[cfg(not(windows))]
pub(super) async fn open(_: Browser) -> Result<Socket> {
    Err(Error::new(
        "Verifying an existing browser session requires Windows.",
    ))
}

pub(super) struct Socket {
    ws: WebSocketStream<TcpStream>,
    id: u64,
    ready: bool,
}

impl Socket {
    #[cfg(any(windows, test))]
    pub async fn handshake(stream: TcpStream, endpoint: &Endpoint) -> Result<Self> {
        stream
            .set_nodelay(true)
            .map_err(|_| Error::new("Cannot configure the browser connection."))?;
        let url = format!("ws://127.0.0.1:{}{}", endpoint.port, endpoint.path);
        // Use only this already-verified stream. No proxy, redirects or HTTP discovery.
        let (ws, _) = tokio_tungstenite::client_async(url, stream)
            .await
            .map_err(|_| {
                Error::new(
                    "Connection not approved. Connect again and allow access in the browser.",
                )
            })?;
        let mut socket = Self {
            ws,
            id: 0,
            ready: true,
        };
        socket.probe().await?;
        Ok(socket)
    }

    pub fn ready(&self) -> bool {
        self.ready
    }

    pub async fn probe(&mut self) -> Result<()> {
        let version = self.call("Browser.getVersion", json!({})).await?;
        if !version["product"].is_string() || !version["protocolVersion"].is_string() {
            return Err(Error::new("The endpoint isn't a Chromium browser."));
        }
        Ok(())
    }

    // One command in flight on the browser socket; no event subscription or
    // background worker that could finish more actions after cancellation.
    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.exchange(method, json!({"method":method, "params":params}))
            .await
    }

    async fn exchange(&mut self, method: &str, mut request: Value) -> Result<Value> {
        self.ready = false;
        self.id += 1;
        request["id"] = json!(self.id);
        let disconnected = || Error::new("Browser disconnected. Reconnect in Settings.");
        let invalid = || Error::new("Unexpected browser protocol response.");
        self.ws
            .send(Message::Text(request.to_string().into()))
            .await
            .map_err(|_| disconnected())?;
        loop {
            let text = match self.ws.next().await {
                Some(Ok(Message::Text(text))) => text,
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                _ => return Err(disconnected()),
            };
            let mut response = serde_json::from_str::<Value>(&text).map_err(|_| invalid())?;
            if response.get("id").is_none() && response["method"].is_string() {
                continue;
            }
            if response["id"] != self.id {
                return Err(invalid());
            }
            if response.get("error").is_some() {
                self.ready = true;
                return Err(Error::new(format!("The browser declined {method}.")));
            }
            let result = response
                .get_mut("result")
                .filter(|result| result.is_object())
                .ok_or_else(invalid)?
                .take();
            self.ready = true;
            return Ok(result);
        }
    }
}

// Only the disposable headless integration test may inspect document state.
#[cfg(test)]
impl Socket {
    pub async fn visible_in_test_profile(&mut self, page: &str) -> bool {
        let attached = self
            .call(
                "Target.attachToTarget",
                json!({"targetId":page,"flatten":true}),
            )
            .await
            .unwrap();
        let session = attached["sessionId"].as_str().unwrap();
        let method = "Runtime.evaluate";
        let result = self
            .exchange(
                method,
                json!({
                    "method":method,"sessionId":session,
                    "params":{"expression":"document.visibilityState", "returnByValue":true}
                }),
            )
            .await
            .unwrap();
        self.call("Target.detachFromTarget", json!({"sessionId":session}))
            .await
            .unwrap();
        match result["result"]["value"].as_str() {
            Some("visible") => true,
            Some("hidden") => false,
            _ => panic!("Missing visibility state in the test profile"),
        }
    }
}
