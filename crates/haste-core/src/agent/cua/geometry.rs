//! Resolve a Cua action against the window capture that supplied its coordinates.
//! Screen-space element frames are already physical pixels. Screenshot coordinates
//! need both the capture scale and window origin, not the app's own DPI scale.
use serde_json::Value;
use std::collections::HashMap;

pub(super) type Point = (i64, i64);

#[derive(Default)]
pub(super) struct Capture {
    window: Option<(i64, i64)>,
    origin: Option<Point>,
    scale: f64,
    id: Option<String>,
    elements: HashMap<String, Point>,
    labels: HashMap<String, String>,
    title: Option<String>,
    truncated: bool,
    protected: bool,
}

fn window(value: &Value) -> Option<(i64, i64)> {
    Some((
        value.get("pid")?.as_i64()?,
        value.get("window_id")?.as_i64()?,
    ))
}

fn point(value: &Value) -> Option<Point> {
    Some((value.get("x")?.as_i64()?, value.get("y")?.as_i64()?))
}

fn center(frame: &Value) -> Option<Point> {
    let w = frame.get("width").or_else(|| frame.get("w"))?.as_i64()?;
    let h = frame.get("height").or_else(|| frame.get("h"))?.as_i64()?;
    let (x, y) = point(frame)?;
    (w > 0 && h > 0).then_some((x + w / 2, y + h / 2))
}

impl Capture {
    pub(super) fn update(&mut self, state: &Value) {
        self.window = window(state);
        self.origin = state.get("window_bounds").and_then(point);
        self.scale = state
            .get("frame_scale")
            .and_then(Value::as_f64)
            .unwrap_or(1.0);
        self.id = state
            .get("capture_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        self.elements.clear();
        self.labels.clear();
        self.title = state["window_title"].as_str().map(str::to_owned);
        self.truncated = state["truncated"] == true;
        self.protected = false;
        if let Some(rows) = state.get("elements").and_then(Value::as_array) {
            for row in rows {
                if row["is_password"] == true {
                    self.protected = true;
                    continue;
                }
                if let (Some(token), Some(label)) =
                    (row["element_token"].as_str(), row["label"].as_str())
                {
                    self.labels.insert(token.to_owned(), label.to_owned());
                }
                if let (Some(token), Some(p)) =
                    (row["element_token"].as_str(), center(&row["frame"]))
                {
                    self.elements.insert(token.to_owned(), p);
                }
            }
        }
    }

    pub(super) fn belongs_to(&self, target: &Value) -> bool {
        self.window.is_some() && self.window == window(target)
    }

    pub(super) fn capture_id(&self) -> Option<&str> {
        self.id.as_deref().filter(|_| !self.protected)
    }

    pub(super) fn labels(&self) -> &HashMap<String, String> {
        &self.labels
    }

    pub(super) fn complete(&self) -> bool {
        !self.truncated && !self.protected && !self.labels.is_empty()
    }

    // Policy metadata never goes back to the driver. Only trust the snapshot
    // for this window, and never take a token's label from the model.
    pub(super) fn annotate(&self, args: &mut Value) {
        if let Some(map) = args.as_object_mut() {
            map.remove("element_label");
            map.remove("window_title");
        }
        let target = window(args.get("target").unwrap_or(args));
        if target.is_none() || target == self.window {
            if let Some(label) = args["element_token"]
                .as_str()
                .and_then(|t| self.labels.get(t))
            {
                args["element_label"] = Value::String(label.clone());
            }
            if let Some(title) = &self.title {
                args["window_title"] = Value::String(title.clone());
            }
        }
        if let Some(steps) = args.get_mut("steps").and_then(Value::as_array_mut) {
            for step in steps {
                if step.get("tool").is_some() {
                    if let Some(inner) = step.get_mut("args") {
                        self.annotate(inner);
                    } else {
                        self.annotate(step);
                    }
                } else if let Some(fields) = step.as_object_mut() {
                    for (key, value) in fields {
                        if !matches!(key.as_str(), "expect" | "wait_for" | "timeout_ms") {
                            self.annotate(value);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn resolve(&self, args: &Value) -> Option<Point> {
        let target = args.get("target").unwrap_or(args);
        let requested = window(target);
        if requested.is_some() && requested != self.window {
            return None;
        }
        if let Some(token) = args.get("element_token").and_then(Value::as_str) {
            return self.elements.get(token).copied();
        }
        if requested.is_none() || args["from_zoom"] == true || self.scale <= 0.0 {
            return None;
        }
        if let Some(id) = args.get("capture_id").and_then(Value::as_str) {
            if self.id.as_deref() != Some(id) {
                return None;
            }
        }
        let (x, y) = point(args)?;
        let (left, top) = self.origin?;
        Some((
            left + (x as f64 / self.scale).round() as i64,
            top + (y as f64 / self.scale).round() as i64,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolves_tokens_and_scaled_pixels_without_crossing_captures() {
        let mut capture = Capture::default();
        capture.update(&json!({"pid": 3, "window_id": 5, "capture_id":"new", "frame_scale":0.5,
            "window_bounds":{"x":-1600,"y":120},
            "elements":[{"element_token":"s:1","label":"Delete","frame":{"x":-800,"y":200,"w":80,"h":40}}]}));
        let mut batch = json!({"pid":3,"window_id":5,"steps":[{"tool":"click","args":{"element_token":"s:1","element_label":"Open"}}]});
        capture.annotate(&mut batch);
        assert_eq!(batch["steps"][0]["args"]["element_label"], "Delete");
        assert_eq!(
            capture.resolve(&json!({"element_token":"s:1"})),
            Some((-760, 220))
        );
        let mut action = json!({"target":{"pid":3,"window_id":5},"x":80,"y":15});
        assert_eq!(capture.resolve(&action), Some((-1440, 150)));
        action["capture_id"] = json!("old");
        assert_eq!(capture.resolve(&action), None);
        capture.update(&json!({"pid":3,"window_id":6}));
        assert_eq!(capture.resolve(&json!({"element_token":"s:1"})), None);
    }
}
