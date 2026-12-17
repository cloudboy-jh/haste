use super::*;
use crate::native::verify_window;

impl CuaClient {
    pub(in crate::agent) async fn native_fallback(&self, args: &Value) -> Result<String> {
        let pid = args["pid"]
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .ok_or_else(|| Error::new("Missing window owner."))?;
        let hwnd = args["window_id"]
            .as_u64()
            .ok_or_else(|| Error::new("Missing window handle."))?;
        let target =
            json!({"pid":pid,"window_id":hwnd,"tree_format":"elements","include_screenshot":false});
        verify_window(pid, hwnd)?;
        self.call("get_window_state", target.clone()).await?;
        let label = args["label"].as_str().unwrap_or_default().trim();
        let token = {
            let capture = self.capture.lock().unwrap();
            if !capture.belongs_to(&target) {
                return Err(Error::new("stale: different window returned."));
            }
            if args["op"] == "inspect" && !capture.labels().is_empty() {
                let labels: Vec<_> = capture
                    .labels()
                    .values()
                    .filter(|s| !s.is_empty())
                    .collect();
                return Ok(json!({"requested":1,"completed":1,"summary":format!("Found {} labeled controls.", labels.len()),"labels":labels}).to_string());
            }
            let mut matching = capture
                .labels()
                .iter()
                .filter(|(_, s)| !label.is_empty() && s.trim().eq_ignore_ascii_case(label));
            let first = matching.next().map(|(key, _)| key.clone());
            if matching.next().is_some() || first.is_some() && !capture.complete() {
                return Err(Error::new(
                    "ambiguous: could not uniquely identify a safe control.",
                ));
            }
            first
        };
        let Some(token) = token else {
            // A visual region alone cannot authorize an invoke. Return grounded
            // observations for a separately gated, capture-bound decision.
            verify_window(pid, hwnd)?;
            let started = std::time::Instant::now();
            let regions = self.regions(&target).await;
            crate::control::attempt(
                "screenshot",
                1,
                regions.is_ok() as u32,
                started.elapsed().as_millis() as u64,
                if regions.is_ok() { "ok" } else { "unavailable" },
            );
            let regions = regions?;
            if args["op"] == "inspect" {
                return Ok(json!({"requested":1,"completed":1,"summary":"Inspected the window image.","visual":regions}).to_string());
            }
            return Err(Error::new("unavailable: no unique accessibility token. Use the current window capture to inspect visual regions before a separately approved pixel action."));
        };
        verify_window(pid, hwnd)?;
        self.call(
            "click",
            json!({"pid":pid,"window_id":hwnd,"delivery_mode":"background","element_token":token}),
        )
        .await
        .map_err(|_| {
            Error::new("uncertain: no receipt after invoking the control. Do not replay.")
        })?;
        self.call("get_window_state", target.clone())
            .await
            .map_err(|_| Error::new("unverified: the window could not be read again."))?;
        let capture = self.capture.lock().unwrap();
        if !capture.belongs_to(&target)
            || !capture.complete()
            || capture
                .labels()
                .values()
                .any(|s| s.trim().eq_ignore_ascii_case(label))
        {
            return Err(Error::new(
                "unverified: no confirmed transition after invoking the control.",
            ));
        }
        Ok(json!({"requested":1,"completed":1,"summary":"The invoked control left the window's accessibility tree."}).to_string())
    }

    async fn regions(&self, target: &Value) -> Result<Value> {
        if !self.has_tool("parse_visual_regions") {
            return Err(Error::new(
                "unavailable: window image parsing is not installed.",
            ));
        }
        let mut shot = target.clone();
        shot["include_screenshot"] = json!(true);
        self.call("get_window_state", shot).await?;
        let id = {
            let capture = self.capture.lock().unwrap();
            if !capture.belongs_to(target) {
                return Err(Error::new("stale: wrong window capture."));
            }
            capture
                .capture_id()
                .ok_or_else(|| Error::new("unavailable: no safe window image."))?
                .to_owned()
        };
        let text = self
            .call(
                "parse_visual_regions",
                json!({"capture_id":id,"options":{"kinds":["text"],"max_regions":100}}),
            )
            .await?;
        let parsed: Value = serde_json::from_str(&text)
            .map_err(|_| Error::new("unavailable: unreadable window image."))?;
        if parsed["regions"].as_array().is_none_or(Vec::is_empty) {
            return Err(Error::new("unavailable: no visual regions detected."));
        }
        Ok(parsed)
    }
}
