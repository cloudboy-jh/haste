use super::{CdpSession, CDP_TIMEOUT};
use crate::error::{Error, Result};
use serde_json::{json, Value};
use tokio::sync::watch;
use url::Url;

pub(super) fn http_url(input: &str) -> Result<Url> {
    Url::parse(input)
        .ok()
        .filter(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
        })
        .ok_or_else(|| Error::new("Expected an HTTP(S) URL without embedded credentials"))
}

/// CDP events can arrive before Page.navigate returns. Keep the last main
/// document commit and response, keyed by loader, not subresource errors.
#[derive(Default)]
pub(super) struct Load {
    loading: bool,
    committed: String,
    response: String,
    request: String,
    failed: bool,
    status: u64,
}

pub(super) fn track_load(tx: &watch::Sender<Load>, target: &str, method: &str, p: &Value) {
    if method == "Page.frameNavigated" && p["frame"]["id"] == target {
        if let Some(id) = p["frame"]["loaderId"].as_str() {
            tx.send_modify(|state| {
                state.loading = true;
                id.clone_into(&mut state.committed);
            });
        }
    } else if p["frameId"] == target {
        match method {
            "Page.frameStartedLoading" => tx.send_modify(|s| s.loading = true),
            "Page.frameStoppedLoading" => tx.send_modify(|s| s.loading = false),
            "Network.responseReceived" if p["type"] == "Document" => {
                if let (Some(id), Some(status)) =
                    (p["loaderId"].as_str(), p["response"]["status"].as_u64())
                {
                    tx.send_modify(|s| {
                        id.clone_into(&mut s.response);
                        s.status = status;
                        p["requestId"]
                            .as_str()
                            .unwrap_or_default()
                            .clone_into(&mut s.request);
                        s.failed = false;
                    });
                }
            }
            "Network.loadingFailed" if p["type"] == "Document" => {
                tx.send_modify(|s| {
                    if p["requestId"] == s.request {
                        s.failed = true;
                    }
                });
            }
            _ => {}
        }
    }
}

pub(super) struct Inspection {
    token: String,
    context: i64,
}

impl CdpSession {
    pub(super) async fn wait_for_load(&self, loader: Option<&str>) -> Result<()> {
        let mut events = self.load.clone();
        let ready = events.wait_for(|s| !s.loading && loader.is_none_or(|id| s.committed == id));
        let state = tokio::time::timeout(CDP_TIMEOUT, ready)
            .await
            .map_err(|_| Error::new("Timed out waiting for the main document to load"))?
            .map_err(|_| Error::new("Tab disconnected while loading"))?;
        if let Some(id) = loader {
            if state.response != id || state.failed {
                return Err(Error::new("Main document response missing or incomplete"));
            }
            if state.status >= 400 {
                return Err(Error::new(format!(
                    "Navigation failed: HTTP {}",
                    state.status
                )));
            }
        }
        Ok(())
    }

    pub(super) async fn navigate(&self, url: &Url) -> Result<Value> {
        self.inspection.lock().unwrap().take();
        let reply = self
            .send("Page.navigate", json!({"url": url.as_str()}))
            .await?;
        if let Some(error) = reply["errorText"].as_str().filter(|s| !s.is_empty()) {
            return Err(Error::new(format!("Navigation failed: {error}")));
        }
        if reply["isDownload"] == true || reply["frameId"] != self.target_id {
            return Err(Error::new(
                "Navigation did not open a page in the Haste tab",
            ));
        }
        let loader = reply["loaderId"].as_str();
        self.wait_for_load(loader).await?;
        let context = self.world().await?;
        let page = self
            .evaluate(
                "({title: document.title, url: location.href})",
                Some(context),
            )
            .await?;
        let actual = http_url(page["url"].as_str().unwrap_or_default())?;
        let tree = self.send("Page.getFrameTree", json!({})).await?;
        let frame = &tree["frameTree"]["frame"];
        // Redirects retain the loader. Hash-only navigations have no new
        // loader, so compare the actual destination in that case instead.
        if frame.get("unreachableUrl").is_some()
            || frame["id"] != self.target_id
            || loader.map_or(&actual != url, |id| frame["loaderId"] != id)
            || !page["title"].is_string()
        {
            return Err(Error::new("The requested navigation could not be verified"));
        }
        Ok(page)
    }

    // Keep structured operations independent of the page's JS globals and
    // prototype overrides. Only the separately gated cdp_eval runs in-page.
    async fn world(&self) -> Result<i64> {
        let reply = self
            .send(
                "Page.createIsolatedWorld",
                json!({
                    "frameId": self.target_id, "worldName": "Haste"
                }),
            )
            .await?;
        reply["executionContextId"]
            .as_i64()
            .ok_or_else(|| Error::new("CDP did not create an isolated world"))
    }

    pub(super) async fn evaluate(&self, expression: &str, context: Option<i64>) -> Result<Value> {
        let mut params =
            json!({ "expression": expression, "returnByValue": true, "awaitPromise": true });
        if let Some(id) = context {
            params["contextId"] = json!(id);
        }
        let mut reply = self.send("Runtime.evaluate", params).await?;
        if let Some(ex) = reply.get("exceptionDetails") {
            let message = ex["exception"]["description"]
                .as_str()
                .or_else(|| ex["text"].as_str())
                .unwrap_or("Script exception");
            return Err(Error::new(format!("CDP evaluation failed: {message}")));
        }
        if context.is_none() {
            return Ok(reply);
        }
        reply["result"]
            .get_mut("value")
            .map(Value::take)
            .ok_or_else(|| Error::new("CDP evaluation returned no value"))
    }

    pub(super) async fn snapshot(&self) -> Result<String> {
        let context = self.world().await?;
        let result = self.evaluate(r#"(() => {
          const interactive = [];
          const nodes = document.querySelectorAll('a,button,input,textarea,select,[role="button"],[role="link"],[role="tab"],[contenteditable]');
          for (const el of nodes) {
            if (interactive.length >= 120) break;
            const r = el.getBoundingClientRect();
            if (!r.width || !r.height || getComputedStyle(el).visibility !== 'visible') continue;
            const label = (el.getAttribute('aria-label') || el.innerText || el.labels?.[0]?.innerText || el.placeholder || el.name || '').trim().slice(0, 120);
            interactive.push({ idx: interactive.length, tag: el.localName, id: el.id || undefined, label,
                disabled: el.matches(':disabled,[aria-disabled=true]'), x: Math.round(r.x+r.width/2), y: Math.round(r.y+r.height/2) });
          }
          return { url: location.href, title: document.title, interactive };
        })()"#, Some(context)).await?;
        Ok(result.to_string())
    }

    pub(super) async fn inspect(&self, args: &Value) -> Result<String> {
        self.inspection.lock().unwrap().take();
        let context = self.world().await?;
        let mut target = self
            .target(args, args.get("text").is_some(), true, context)
            .await?;
        let token = getrandom::u64()
            .map_err(|e| Error::new(format!("Cannot bind CDP action: {e}")))?
            .to_string();
        target["expected_target"] = json!(token);
        *self.inspection.lock().unwrap() = Some(Inspection { token, context });
        Ok(target.to_string())
    }

    pub(super) async fn act(&self, args: &Value, typing: bool) -> Result<String> {
        let inspected = self
            .inspection
            .lock()
            .unwrap()
            .take()
            .filter(|i| args["expected_target"] == i.token)
            .ok_or_else(|| Error::new("CDP action requires a fresh target inspection"))?;
        let result = self.target(args, typing, false, inspected.context).await?;
        Ok(result.to_string())
    }

    async fn target(
        &self,
        args: &Value,
        typing: bool,
        inspect: bool,
        context: i64,
    ) -> Result<Value> {
        let mut options = json!({"inspect":inspect, "typing":typing});
        if let Some(selector) = args.get("selector") {
            if !selector.is_string() {
                return Err(Error::new("Expected a CSS selector"));
            }
            options["selector"] = selector.clone();
        } else if !typing {
            if !args["x"].is_number() || !args["y"].is_number() {
                return Err(Error::new("Provide a CSS selector or both x and y"));
            }
            options["x"] = args["x"].clone();
            options["y"] = args["y"].clone();
        }
        if typing && !inspect {
            let text = args["text"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| Error::new("Provide non-empty text"))?;
            options["text"] = json!(text);
        }
        let expression = format!("({})({options})", include_str!("target.js"));
        self.evaluate(&expression, Some(context)).await
    }
}
