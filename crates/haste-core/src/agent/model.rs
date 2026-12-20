//! Shared streaming model events and OpenRouter chat completions.

use crate::error::{Error, Result};
use crate::storage::events::Usage;
use futures_util::future::BoxFuture;
use futures_util::stream::{Stream, StreamExt};
use serde::Serialize;
use std::collections::VecDeque;
use std::pin::Pin;
use std::time::Duration;

pub const DEFAULT_OPENROUTER_MODEL: &str = "anthropic/claude-haiku-5.5";

#[derive(Debug, Clone, Serialize)]
pub struct FunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub function: FunctionCall,
}

impl ToolCall {
    pub fn function(id: String, name: String, arguments: String) -> Self {
        Self {
            id,
            kind: "function",
            function: FunctionCall { name, arguments },
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self::text("system", content)
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self::text("user", content)
    }

    pub fn assistant(content: Option<String>, tool_calls: Option<Vec<ToolCall>>) -> Self {
        Self {
            role: "assistant".to_string(),
            content,
            tool_calls,
            tool_call_id: None,
        }
    }

    pub fn tool(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "tool".to_string(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: Some(tool_call_id.into()),
        }
    }

    fn text(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.to_string(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
        }
    }
}

/// Tool advertisement sent to the model (OpenAI function shape).
#[derive(Debug, Clone, Serialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    Text(String),
    ToolCallStart {
        index: usize,
        id: String,
        name: String,
    },
    ToolCallArgs {
        index: usize,
        delta: String,
    },
    Finish(String),
    Usage(Usage),
}

pub type ChatStream = Pin<Box<dyn Stream<Item = Result<StreamEvent>> + Send>>;

pub trait ModelClient: Send + Sync {
    fn model_id(&self) -> &str;
    fn chat_stream(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolSpec>,
    ) -> BoxFuture<'_, Result<ChatStream>>;
}

#[derive(Serialize)]
struct ChatRequest {
    model: String,
    messages: Vec<ChatMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<ToolSpec>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u64>,
    stream: bool,
    usage: UsagePref,
}

#[derive(Serialize)]
struct UsagePref {
    include: bool,
}

pub struct OpenRouterClient {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
    max_output_tokens: u64,
}

impl OpenRouterClient {
    pub fn new(api_key: String, model: String, max_output_tokens: u64) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| Error::new(format!("could not build the HTTP client: {e}")))?;
        Ok(Self {
            http,
            base_url: "https://openrouter.ai/api/v1".to_string(),
            api_key,
            model,
            max_output_tokens,
        })
    }

    #[cfg(test)]
    pub fn with_base_url(mut self, base_url: &str) -> Self {
        self.base_url = base_url.to_string();
        self
    }
}

impl ModelClient for OpenRouterClient {
    fn model_id(&self) -> &str {
        &self.model
    }

    fn chat_stream(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolSpec>,
    ) -> BoxFuture<'_, Result<ChatStream>> {
        Box::pin(async move {
            let body = ChatRequest {
                model: self.model.clone(),
                messages,
                tools: if tools.is_empty() { None } else { Some(tools) },
                max_tokens: Some(self.max_output_tokens),
                stream: true,
                usage: UsagePref { include: true },
            };
            let response = self
                .http
                .post(format!(
                    "{}/chat/completions",
                    self.base_url.trim_end_matches('/')
                ))
                .bearer_auth(&self.api_key)
                .json(&body)
                .send()
                .await
                .map_err(|e| {
                    Error::with_fix(
                        format!("model request failed: {e}"),
                        "check the network connection and the model id",
                    )
                })?;

            let status = response.status();
            if !status.is_success() {
                let text = response.text().await.unwrap_or_default();
                return Err(Error::with_fix(
                    format!("model returned {status}: {}", truncate(&text, 400)),
                    "check OPENROUTER_API_KEY and the model id (`--model`)",
                ));
            }

            let bytes = response.bytes_stream();
            let state = (
                bytes,
                String::new(),
                VecDeque::<Result<StreamEvent>>::new(),
                false,
            );
            let stream = futures_util::stream::unfold(
                state,
                |(mut bytes, mut buffer, mut pending, mut done)| async move {
                    loop {
                        if let Some(ev) = pending.pop_front() {
                            return Some((ev, (bytes, buffer, pending, done)));
                        }
                        if done {
                            return None;
                        }
                        match bytes.next().await {
                            Some(Ok(chunk)) => {
                                parse_sse_bytes(&mut buffer, &mut pending, &mut done, &chunk);
                            }
                            Some(Err(e)) => {
                                return Some((
                                    Err(Error::with_fix(
                                        format!("model stream failed: {e}"),
                                        "check the network connection",
                                    )),
                                    (bytes, buffer, pending, true),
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

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        let mut cut = max;
        while !s.is_char_boundary(cut) && cut > 0 {
            cut -= 1;
        }
        format!("{}…", &s[..cut])
    }
}

/// Feed a raw SSE chunk through the parser, queueing events.
pub(crate) fn parse_sse_bytes(
    buffer: &mut String,
    pending: &mut VecDeque<Result<StreamEvent>>,
    done: &mut bool,
    chunk: &[u8],
) {
    buffer.push_str(&String::from_utf8_lossy(chunk));
    while let Some(pos) = buffer.find('\n') {
        let line: String = buffer[..pos].trim_end_matches('\r').to_string();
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
        match serde_json::from_str::<serde_json::Value>(data) {
            Ok(value) => {
                if let Some(usage) = value.get("usage").and_then(Usage::from_provider) {
                    pending.push_back(Ok(StreamEvent::Usage(usage)));
                }
                if let Some(err) = value.get("error") {
                    if !err.is_null() {
                        pending.push_back(Err(Error::new(format!("model error: {err}"))));
                        continue;
                    }
                }
                parse_chunk(&value, pending);
            }
            Err(e) => pending.push_back(Err(Error::new(format!("unparseable stream chunk: {e}")))),
        }
    }
}

fn parse_chunk(value: &serde_json::Value, pending: &mut VecDeque<Result<StreamEvent>>) {
    if let Some(choices) = value.get("choices").and_then(|c| c.as_array()) {
        for choice in choices {
            if let Some(delta) = choice.get("delta") {
                if let Some(text) = delta.get("content").and_then(|c| c.as_str()) {
                    if !text.is_empty() {
                        pending.push_back(Ok(StreamEvent::Text(text.to_string())));
                    }
                }
                if let Some(calls) = delta.get("tool_calls").and_then(|c| c.as_array()) {
                    for call in calls {
                        let index =
                            call.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
                        let id = call.get("id").and_then(|i| i.as_str());
                        let name = call
                            .get("function")
                            .and_then(|f| f.get("name"))
                            .and_then(|n| n.as_str());
                        let args = call
                            .get("function")
                            .and_then(|f| f.get("arguments"))
                            .and_then(|a| a.as_str());
                        if id.is_some() || name.is_some() {
                            pending.push_back(Ok(StreamEvent::ToolCallStart {
                                index,
                                id: id.unwrap_or_default().to_string(),
                                name: name.unwrap_or_default().to_string(),
                            }));
                        }
                        if let Some(args) = args {
                            if !args.is_empty() {
                                pending.push_back(Ok(StreamEvent::ToolCallArgs {
                                    index,
                                    delta: args.to_string(),
                                }));
                            }
                        }
                    }
                }
            }
            if let Some(reason) = choice.get("finish_reason").and_then(|r| r.as_str()) {
                pending.push_back(Ok(StreamEvent::Finish(reason.to_string())));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(
        buffer: &mut String,
        pending: &mut VecDeque<Result<StreamEvent>>,
        done: &mut bool,
        raw: &str,
    ) {
        parse_sse_bytes(buffer, pending, done, raw.as_bytes());
    }

    #[test]
    fn parses_text_and_done() {
        let mut buffer = String::new();
        let mut pending = VecDeque::new();
        let mut done = false;
        drain(
            &mut buffer,
            &mut pending,
            &mut done,
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\ndata: [DONE]\n",
        );
        let events: Vec<_> = pending.drain(..).map(|e| e.unwrap()).collect();
        assert!(matches!(&events[0], StreamEvent::Text(t) if t == "Hel"));
        assert!(matches!(&events[1], StreamEvent::Text(t) if t == "lo"));
        assert!(done);
    }

    #[test]
    fn parses_split_chunks_and_tool_calls() {
        let mut buffer = String::new();
        let mut pending = VecDeque::new();
        let mut done = false;
        // A chunk split mid-line must buffer until the newline arrives.
        drain(
            &mut buffer,
            &mut pending,
            &mut done,
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"get_win",
        );
        assert!(pending.is_empty());
        drain(
            &mut buffer,
            &mut pending,
            &mut done,
            "dow_state\",\"arguments\":\"{\\\"pid\\\":1}\"}}]}}]}\n",
        );
        let events: Vec<_> = pending.drain(..).map(|e| e.unwrap()).collect();
        assert!(matches!(
            &events[0],
            StreamEvent::ToolCallStart { index: 0, id, name } if id == "call_1" && name == "get_window_state"
        ));
        assert!(matches!(
            &events[1],
            StreamEvent::ToolCallArgs { index: 0, delta } if delta == "{\"pid\":1}"
        ));
    }

    #[test]
    fn surfaces_error_chunks() {
        let mut buffer = String::new();
        let mut pending = VecDeque::new();
        let mut done = false;
        drain(
            &mut buffer,
            &mut pending,
            &mut done,
            "data: {\"error\":{\"message\":\"rate limited\"}}\n",
        );
        assert!(pending.pop_front().unwrap().is_err());
    }

    #[test]
    fn parses_usage() {
        let mut buffer = String::new();
        let mut pending = VecDeque::new();
        let mut done = false;
        drain(
            &mut buffer,
            &mut pending,
            &mut done,
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":7,\"total_tokens\":9,\"cost\":0.002}}\n",
        );
        assert!(matches!(
            pending.pop_front().unwrap().unwrap(),
            StreamEvent::Usage(Usage { input_tokens: Some(2), output_tokens: Some(7), cost: Some(cost) }) if cost == 0.002
        ));
    }

    #[test]
    fn preserves_usage_before_stream_error() {
        let mut pending = VecDeque::new();
        drain(
            &mut String::new(),
            &mut pending,
            &mut false,
            "data: {\"error\":{\"message\":\"interrupted\"},\"usage\":{\"completion_tokens\":5}}\n",
        );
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
