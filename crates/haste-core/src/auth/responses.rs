//! OpenAI Responses API `ModelClient` for Sign in with ChatGPT.
//!
//! Enforces every SIWC preview contract requirement:
//! - Calls `POST https://api.openai.com/v1/responses` with `store: false` and `stream: true`.
//! - Sends system guidance in `instructions` (never `role: "system"` in `input`).
//! - Omits `max_output_tokens`, `temperature`, `top_p`, and `previous_response_id`.
//! - Discovers available models dynamically via `GET /v1/models` (`visibility == "list"`).
//! - Maps `subscription_sharing_usage_limit_exceeded` (429) to `Manage usage`.

use crate::agent::model::{ChatMessage, ChatStream, ModelClient, StreamEvent, ToolSpec};
use crate::auth::chatgpt::{ChatGptAuth, MANAGE_USAGE_URL};
use crate::error::{Error, Result};
use crate::storage::events::Usage;
use futures_util::future::BoxFuture;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

const MODELS_URL: &str = "https://api.openai.com/v1/models";
const RESPONSES_URL: &str = "https://api.openai.com/v1/responses";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatGptModel {
    pub slug: String,
    pub display_name: String,
}

pub struct ChatGptResponsesClient {
    http: reqwest::Client,
    auth: ChatGptAuth,
    model: String,
}

impl ChatGptResponsesClient {
    pub fn new(auth: ChatGptAuth, model: String) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| Error::new(format!("http client: {e}")))?;
        Ok(Self { http, auth, model })
    }

    /// List eligible ChatGPT-plan models (`visibility == "list"`).
    pub async fn list_models(auth: &ChatGptAuth) -> Result<Vec<ChatGptModel>> {
        let token = auth.valid_access_token().await?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| Error::new(format!("http client: {e}")))?;
        let resp = http
            .get(MODELS_URL)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| Error::new(format!("GET /v1/models failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(map_siwc_error(status, &text));
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| Error::new(format!("bad /v1/models reply: {e}")))?;
        let items = body
            .get("models")
            .or_else(|| body.get("data"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::new();
        for item in items {
            let visible = item
                .get("visibility")
                .and_then(|v| v.as_str())
                .map(|s| s == "list")
                .unwrap_or(true);
            if !visible {
                continue;
            }
            let Some(slug) = item
                .get("slug")
                .or_else(|| item.get("id"))
                .and_then(|v| v.as_str())
            else {
                continue;
            };
            let display = item
                .get("display_name")
                .or_else(|| item.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or(slug);
            out.push(ChatGptModel {
                slug: slug.to_string(),
                display_name: display.to_string(),
            });
        }
        Ok(out)
    }
}

impl ModelClient for ChatGptResponsesClient {
    fn model_id(&self) -> &str {
        &self.model
    }

    fn chat_stream(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolSpec>,
    ) -> BoxFuture<'_, Result<ChatStream>> {
        Box::pin(async move {
            let token = self.auth.valid_access_token().await?;
            let body = build_responses_body(&self.model, &messages, &tools);

            let resp = self
                .http
                .post(RESPONSES_URL)
                .bearer_auth(&token)
                .json(&body)
                .send()
                .await
                .map_err(|e| {
                    Error::with_fix(
                        format!("ChatGPT request failed: {e}"),
                        "check your network connection",
                    )
                })?;

            let status = resp.status();
            if !status.is_success() {
                let text = resp.text().await.unwrap_or_default();
                return Err(map_siwc_error(status, &text));
            }

            let bytes = resp.bytes_stream();
            let state = (
                bytes,
                String::new(),
                VecDeque::<Result<StreamEvent>>::new(),
                ResponsesParseState::default(),
                false,
            );
            let stream = futures_util::stream::unfold(
                state,
                |(mut bytes, mut buffer, mut pending, mut parse_state, mut done)| async move {
                    loop {
                        if let Some(ev) = pending.pop_front() {
                            return Some((ev, (bytes, buffer, pending, parse_state, done)));
                        }
                        if done {
                            return None;
                        }
                        match bytes.next().await {
                            Some(Ok(chunk)) => {
                                parse_responses_sse(
                                    &mut buffer,
                                    &mut pending,
                                    &mut parse_state,
                                    &mut done,
                                    &chunk,
                                );
                            }
                            Some(Err(e)) => {
                                return Some((
                                    Err(Error::new(format!("ChatGPT stream failed: {e}"))),
                                    (bytes, buffer, pending, parse_state, true),
                                ));
                            }
                            None => done = true,
                        }
                    }
                },
            );
            Ok(Box::pin(stream) as ChatStream)
        })
    }
}

/// Convert Haste's conversation history + tools into a valid SIWC Responses API
/// payload (no `role: "system"`, no `max_output_tokens`, `store: false`, `stream: true`).
pub(crate) fn build_responses_body(
    model: &str,
    messages: &[ChatMessage],
    tools: &[ToolSpec],
) -> Value {
    let mut instructions = Vec::new();
    let mut input = Vec::new();

    for msg in messages {
        match msg.role.as_str() {
            "system" => {
                if let Some(text) = &msg.content {
                    instructions.push(text.clone());
                }
            }
            "user" => {
                if let Some(text) = &msg.content {
                    input.push(json!({
                        "type": "message",
                        "role": "user",
                        "content": [{ "type": "input_text", "text": text }]
                    }));
                }
            }
            "assistant" => {
                if let Some(text) = &msg.content {
                    if !text.is_empty() {
                        input.push(json!({
                            "type": "message",
                            "role": "assistant",
                            "content": [{ "type": "output_text", "text": text }]
                        }));
                    }
                }
                if let Some(calls) = &msg.tool_calls {
                    for tc in calls {
                        input.push(json!({
                            "type": "function_call",
                            "call_id": tc.id,
                            "name": tc.function.name,
                            "arguments": tc.function.arguments,
                        }));
                    }
                }
            }
            "tool" => {
                if let Some(call_id) = &msg.tool_call_id {
                    input.push(json!({
                        "type": "function_call_output",
                        "call_id": call_id,
                        "output": msg.content.clone().unwrap_or_default(),
                    }));
                }
            }
            _ => {}
        }
    }

    let mut body = serde_json::Map::new();
    body.insert("model".into(), json!(model));
    body.insert("store".into(), json!(false));
    body.insert("stream".into(), json!(true));
    if !instructions.is_empty() {
        body.insert("instructions".into(), json!(instructions.join("\n\n")));
    }
    body.insert("input".into(), Value::Array(input));
    if !tools.is_empty() {
        let mapped: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters,
                })
            })
            .collect();
        body.insert("tools".into(), Value::Array(mapped));
    }
    Value::Object(body)
}

#[derive(Default)]
pub(crate) struct ResponsesParseState {
    item_id_to_index: HashMap<String, usize>,
    next_tool_index: usize,
}

pub(crate) fn parse_responses_sse(
    buffer: &mut String,
    pending: &mut VecDeque<Result<StreamEvent>>,
    state: &mut ResponsesParseState,
    done: &mut bool,
    chunk: &[u8],
) {
    buffer.push_str(&String::from_utf8_lossy(chunk));
    while let Some(pos) = buffer.find('\n') {
        let line = buffer[..pos].trim_end_matches('\r').to_string();
        buffer.drain(..=pos);
        let Some(rest) = line.strip_prefix("data:") else {
            continue;
        };
        let data = rest.trim();
        if data.is_empty() {
            continue;
        }
        if data == "[DONE]" {
            *done = true;
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if matches!(
            kind,
            "response.completed" | "response.failed" | "response.incomplete" | "error"
        ) {
            if let Some(usage) = val
                .pointer("/response/usage")
                .and_then(Usage::from_provider)
            {
                pending.push_back(Ok(StreamEvent::Usage(usage)));
            }
        }
        match kind {
            "response.output_text.delta" => {
                if let Some(delta) = val.get("delta").and_then(|v| v.as_str()) {
                    if !delta.is_empty() {
                        pending.push_back(Ok(StreamEvent::Text(delta.to_string())));
                    }
                }
            }
            "response.output_item.added" => {
                if let Some(item) = val.get("item") {
                    if item.get("type").and_then(|v| v.as_str()) == Some("function_call") {
                        let item_id = item
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let call_id = item
                            .get("call_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&item_id)
                            .to_string();
                        let name = item
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let idx = state.next_tool_index;
                        state.next_tool_index += 1;
                        if !item_id.is_empty() {
                            state.item_id_to_index.insert(item_id, idx);
                        }
                        pending.push_back(Ok(StreamEvent::ToolCallStart {
                            index: idx,
                            id: call_id,
                            name,
                        }));
                    }
                }
            }
            "response.function_call_arguments.delta" => {
                let item_id = val.get("item_id").and_then(|v| v.as_str()).unwrap_or("");
                let idx = state.item_id_to_index.get(item_id).copied().unwrap_or(0);
                if let Some(delta) = val.get("delta").and_then(|v| v.as_str()) {
                    if !delta.is_empty() {
                        pending.push_back(Ok(StreamEvent::ToolCallArgs {
                            index: idx,
                            delta: delta.to_string(),
                        }));
                    }
                }
            }
            "response.completed" => {
                pending.push_back(Ok(StreamEvent::Finish("completed".to_string())));
                *done = true;
            }
            "response.incomplete" => {
                pending.push_back(Err(Error::new("ChatGPT response was incomplete")));
                *done = true;
            }
            "response.failed" | "error" => {
                let code = val
                    .pointer("/response/error/code")
                    .or_else(|| val.pointer("/error/code"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let msg = val
                    .pointer("/response/error/message")
                    .or_else(|| val.pointer("/error/message"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("ChatGPT response failed");
                if code == "subscription_sharing_usage_limit_exceeded" {
                    pending.push_back(Err(Error::with_fix(
                        "ChatGPT plan usage limit reached",
                        format!("Manage usage at {MANAGE_USAGE_URL}"),
                    )));
                } else {
                    pending.push_back(Err(Error::new(format!("ChatGPT: {msg}"))));
                }
                *done = true;
            }
            _ => {}
        }
    }
}

fn map_siwc_error(status: reqwest::StatusCode, body: &str) -> Error {
    if body.contains("subscription_sharing_usage_limit_exceeded") {
        return Error::with_fix(
            "ChatGPT plan usage limit reached",
            format!("Manage usage at {MANAGE_USAGE_URL}"),
        );
    }
    if body.contains("subscription_sharing_user_not_eligible") {
        return Error::with_fix(
            "this ChatGPT account or workspace is not eligible for plan usage in third-party apps",
            "switch to OpenRouter in Settings → Model, or check workspace sharing settings",
        );
    }
    Error::with_fix(
        format!(
            "ChatGPT API returned {status}: {}",
            &body[..body.len().min(300)]
        ),
        format!("check sign-in status or Manage usage at {MANAGE_USAGE_URL}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_siwc_payload_without_forbidden_fields() {
        let msgs = vec![
            ChatMessage::system("Be terse."),
            ChatMessage::user("Open settings"),
        ];
        let body = build_responses_body("gpt-6.1-sol", &msgs, &[]);
        assert_eq!(body["store"], json!(false));
        assert_eq!(body["stream"], json!(true));
        assert_eq!(body["instructions"], json!("Be terse."));
        assert!(body.get("max_output_tokens").is_none());
        assert!(body.get("temperature").is_none());
        assert!(body.get("previous_response_id").is_none());
    }

    #[test]
    fn parses_responses_text_and_tool_deltas() {
        let mut buf = String::new();
        let mut pending = VecDeque::new();
        let mut state = ResponsesParseState::default();
        let mut done = false;
        let sse = concat!(
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hi \"}\n",
            "data: {\"type\":\"response.output_item.added\",\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"cdp_logs\"}}\n",
            "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"delta\":\"{}\"}\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":31,\"output_tokens\":12}}}\n",
        );
        parse_responses_sse(
            &mut buf,
            &mut pending,
            &mut state,
            &mut done,
            sse.as_bytes(),
        );
        assert!(done);
        let events: Vec<_> = pending.into_iter().map(|r| r.unwrap()).collect();
        assert!(matches!(&events[0], StreamEvent::Text(t) if t == "Hi "));
        assert!(
            matches!(&events[1], StreamEvent::ToolCallStart { index: 0, id, name } if id == "call_1" && name == "cdp_logs")
        );
        assert!(
            matches!(&events[2], StreamEvent::ToolCallArgs { index: 0, delta } if delta == "{}")
        );
        assert!(matches!(
            &events[3],
            StreamEvent::Usage(Usage {
                input_tokens: Some(31),
                output_tokens: Some(12),
                cost: None
            })
        ));
    }

    #[test]
    fn incomplete_response_reports_billed_usage_before_error() {
        let mut pending = VecDeque::new();
        let mut done = false;
        parse_responses_sse(
            &mut String::new(),
            &mut pending,
            &mut ResponsesParseState::default(),
            &mut done,
            b"data: {\"type\":\"response.incomplete\",\"response\":{\"usage\":{\"output_tokens\":5}}}\n",
        );
        assert!(done);
        assert!(matches!(
            pending.pop_front().unwrap().unwrap(),
            StreamEvent::Usage(Usage {
                input_tokens: None,
                output_tokens: Some(5),
                cost: None
            })
        ));
        assert!(pending.pop_front().unwrap().is_err());
    }
}
