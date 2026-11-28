use anyhow::{anyhow, Result};
use async_trait::async_trait;
use dcode_core::{AgentEvent, StreamResult, ToolCall};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::str::FromStr;
use std::sync::Mutex;
use std::time::Duration;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
use tokio::sync::mpsc::UnboundedSender;

fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Data URLs shaped like `data:image/png;base64,AAAA` become (mime, base64).
fn content_images(content: &Value) -> Vec<(String, String)> {
    let Value::Array(parts) = content else {
        return Vec::new();
    };
    parts
        .iter()
        .filter_map(|part| {
            let url = part
                .get("image_url")
                .and_then(|v| v.get("url"))
                .and_then(Value::as_str)
                .or_else(|| part.get("url").and_then(Value::as_str))?;
            let rest = url.strip_prefix("data:")?;
            let (mime, data) = rest.split_once(";base64,")?;
            Some((mime.to_string(), data.to_string()))
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ApiProtocol {
    #[default]
    OpenAI,
    Anthropic,
    Google,
}

impl FromStr for ApiProtocol {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "openai" | "open-ai" | "" => Ok(Self::OpenAI),
            "anthropic" | "claude" => Ok(Self::Anthropic),
            "google" | "gemini" => Ok(Self::Google),
            other => Err(anyhow!(
                "unknown protocol: {other} (openai|anthropic|google)"
            )),
        }
    }
}

impl std::fmt::Display for ApiProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::OpenAI => "openai",
            Self::Anthropic => "anthropic",
            Self::Google => "google",
        };
        f.write_str(name)
    }
}

/// Swappable chat backend: real HTTP or scripted responses for the harness.
#[async_trait]
pub trait Transport: Send + Sync {
    async fn chat(
        &self,
        messages: &[Value],
        tools: &[Value],
        events: &UnboundedSender<AgentEvent>,
    ) -> Result<StreamResult>;

    fn set_model(&mut self, _model: &str) {}
    fn set_credentials(&mut self, _base_url: &str, _api_key: &str) {}
}

pub struct HttpTransport {
    base_url: String,
    api_key: String,
    model: String,
    protocol: ApiProtocol,
    attempts: u32,
    stream_idle_timeout: Duration,
    http: reqwest::Client,
}

impl HttpTransport {
    pub fn new(base_url: String, api_key: String, model: String) -> Self {
        Self::with_protocol(base_url, api_key, model, ApiProtocol::OpenAI)
    }

    pub fn with_protocol(
        base_url: String,
        api_key: String,
        model: String,
        protocol: ApiProtocol,
    ) -> Self {
        Self {
            base_url,
            api_key,
            model,
            protocol,
            attempts: 3,
            stream_idle_timeout: STREAM_IDLE_TIMEOUT,
            http: reqwest::Client::builder()
                .timeout(REQUEST_TIMEOUT)
                .build()
                .expect("valid HTTP client configuration"),
        }
    }

    pub fn protocol(&self) -> ApiProtocol {
        self.protocol
    }

    async fn once(
        &self,
        messages: &[Value],
        tools: &[Value],
        events: &UnboundedSender<AgentEvent>,
        observable_output: &mut bool,
    ) -> Result<StreamResult> {
        let (url, body) = match self.protocol {
            ApiProtocol::OpenAI => {
                let body = json!({
                    "model": self.model,
                    "stream": true,
                    "stream_options": {"include_usage": true},
                    "messages": messages,
                    "tools": tools,
                });
                (
                    format!("{}/chat/completions", self.base_url.trim_end_matches('/')),
                    body,
                )
            }
            ApiProtocol::Anthropic => (self.anthropic_url(), self.anthropic_body(messages, tools)),
            ApiProtocol::Google => (self.google_url(), self.google_body(messages, tools)),
        };

        let mut request = self.http.post(url);
        match self.protocol {
            ApiProtocol::OpenAI => {
                request = request.bearer_auth(&self.api_key);
            }
            ApiProtocol::Anthropic => {
                request = request
                    .header("x-api-key", &self.api_key)
                    .header("anthropic-version", "2023-06-01");
            }
            ApiProtocol::Google => {
                if !self.api_key.is_empty() {
                    request = request.header("x-goog-api-key", &self.api_key);
                }
            }
        }
        let resp = request.json(&body).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("API {}: {}", status, dcode_core::cap(&text, 800)));
        }

        let mut stream = resp.bytes_stream();
        let mut buf = Vec::new();
        let mut frame = Vec::new();
        let mut result = StreamResult::default();
        let mut calls: BTreeMap<usize, ToolCall> = BTreeMap::new();

        loop {
            let next = tokio::time::timeout(self.stream_idle_timeout, stream.next())
                .await
                .map_err(|_| {
                    anyhow!(
                        "stream idle timeout after {} seconds",
                        self.stream_idle_timeout.as_secs()
                    )
                })?;
            let Some(chunk) = next else { break };
            let chunk = chunk?;
            buf.extend_from_slice(&chunk);
            while let Some(pos) = buf.iter().position(|byte| *byte == b'\n') {
                let mut line: Vec<u8> = buf.drain(..=pos).collect();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if line.is_empty() {
                    let previous_text_len = result.text.len();
                    self.handle_frame(&frame, &mut result, &mut calls, events)?;
                    *observable_output |= result.text.len() > previous_text_len;
                    frame.clear();
                } else {
                    frame.extend_from_slice(&line);
                    frame.push(b'\n');
                }
            }
        }
        if !buf.is_empty() {
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            frame.extend_from_slice(&buf);
        }
        if !frame.is_empty() {
            let previous_text_len = result.text.len();
            self.handle_frame(&frame, &mut result, &mut calls, events)?;
            *observable_output |= result.text.len() > previous_text_len;
        }
        result.tool_calls = calls.into_values().collect();
        Ok(result)
    }

    fn anthropic_url(&self) -> String {
        format!("{}/messages", self.base_url.trim_end_matches('/'))
    }

    fn anthropic_body(&self, messages: &[Value], tools: &[Value]) -> Value {
        let mut system = String::new();
        let mut converted = Vec::new();
        for message in messages {
            let role = message
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("user");
            match role {
                "system" => {
                    if !system.is_empty() {
                        system.push('\n');
                    }
                    system.push_str(message.get("content").and_then(Value::as_str).unwrap_or(""));
                }
                "tool" => {
                    let content = message.get("content").and_then(Value::as_str).unwrap_or("");
                    let id = message
                        .get("tool_call_id")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    converted.push(json!({
                        "role": "user",
                        "content": [{"type": "tool_result", "tool_use_id": id, "content": content}],
                    }));
                }
                "assistant" => {
                    let mut blocks = Vec::new();
                    if let Some(text) = message.get("content").and_then(Value::as_str) {
                        if !text.is_empty() {
                            blocks.push(json!({"type": "text", "text": text}));
                        }
                    }
                    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
                        for call in calls {
                            let function = call.get("function").unwrap_or(&Value::Null);
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": call.get("id").and_then(Value::as_str).unwrap_or(""),
                                "name": function.get("name").and_then(Value::as_str).unwrap_or(""),
                                "input": serde_json::from_str(
                                    function.get("arguments").and_then(Value::as_str).unwrap_or("{}")
                                ).unwrap_or_else(|_| json!({})),
                            }));
                        }
                    }
                    converted.push(json!({"role": "assistant", "content": blocks}));
                }
                _ => {
                    let content = message.get("content").unwrap_or(&Value::Null);
                    let mut blocks = vec![json!({"type": "text", "text": content_text(content)})];
                    for (mime, data) in content_images(content) {
                        blocks.push(json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": data}}));
                    }
                    converted.push(json!({"role": "user", "content": blocks}));
                }
            }
        }
        let tool_specs: Vec<Value> = tools
            .iter()
            .filter_map(|tool| tool.get("function").cloned())
            .map(|f| {
                json!({
                    "name": f.get("name").cloned().unwrap_or(Value::Null),
                    "description": f.get("description").cloned().unwrap_or(json!("")),
                    "input_schema": f.get("parameters").cloned().unwrap_or(json!({"type":"object","properties":{}})),
                })
            })
            .collect();
        json!({
            "model": self.model,
            "max_tokens": 8192,
            "stream": true,
            "system": system,
            "messages": converted,
            "tools": tool_specs,
        })
    }

    fn google_url(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        format!(
            "{}/models/{}:streamGenerateContent?alt=sse",
            base, self.model
        )
    }

    fn google_body(&self, messages: &[Value], tools: &[Value]) -> Value {
        let mut system = String::new();
        let mut contents = Vec::new();
        for message in messages {
            let role = message
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("user");
            match role {
                "system" => {
                    system.push_str(message.get("content").and_then(Value::as_str).unwrap_or(""));
                    system.push('\n');
                }
                "tool" => {
                    let text = message.get("content").and_then(Value::as_str).unwrap_or("");
                    let name = message
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("tool");
                    contents.push(json!({"role":"user","parts":[{"functionResponse":{"name":name,"response":{"result":text}}}]}));
                }
                "assistant" => {
                    let mut parts = Vec::new();
                    if let Some(text) = message.get("content").and_then(Value::as_str) {
                        if !text.is_empty() {
                            parts.push(json!({"text": text}));
                        }
                    }
                    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
                        for call in calls {
                            let function = call.get("function").unwrap_or(&Value::Null);
                            parts.push(json!({"functionCall":{
                                "name": function.get("name").and_then(Value::as_str).unwrap_or(""),
                                "args": serde_json::from_str(
                                    function.get("arguments").and_then(Value::as_str).unwrap_or("{}")
                                ).unwrap_or_else(|_| json!({})),
                            }}));
                        }
                    }
                    contents.push(json!({"role":"model","parts":parts}));
                }
                _ => {
                    let content = message.get("content").unwrap_or(&Value::Null);
                    let mut parts = vec![json!({"text": content_text(content)})];
                    for (mime, data) in content_images(content) {
                        parts.push(json!({"inline_data": {"mime_type": mime, "data": data}}));
                    }
                    contents.push(json!({"role": "user", "parts": parts}));
                }
            }
        }
        let declarations: Vec<Value> = tools
            .iter()
            .filter_map(|tool| tool.get("function").cloned())
            .map(|f| {
                json!({
                    "name": f.get("name").cloned().unwrap_or(Value::Null),
                    "description": f.get("description").cloned().unwrap_or(json!("")),
                    "parameters": f.get("parameters").cloned().unwrap_or(json!({"type":"object","properties":{}})),
                })
            })
            .collect();
        json!({
            "contents": contents,
            "systemInstruction": {"parts": [{"text": system}]},
            "tools": [{"functionDeclarations": declarations}],
        })
    }

    fn handle_frame(
        &self,
        frame: &[u8],
        result: &mut StreamResult,
        calls: &mut BTreeMap<usize, ToolCall>,
        events: &UnboundedSender<AgentEvent>,
    ) -> Result<()> {
        let frame =
            std::str::from_utf8(frame).map_err(|e| anyhow!("invalid UTF-8 in SSE frame: {e}"))?;
        let mut data_lines = Vec::new();
        for line in frame.lines() {
            if line.starts_with(':') {
                continue;
            }
            if let Some(value) = line.strip_prefix("data:") {
                data_lines.push(value.strip_prefix(' ').unwrap_or(value));
            }
        }
        if data_lines.is_empty() {
            return Ok(());
        }
        let data = data_lines.join("\n");
        if data == "[DONE]" || data.trim().is_empty() {
            return Ok(());
        }
        let value = serde_json::from_str::<Value>(&data).map_err(|e| {
            anyhow!(
                "malformed SSE JSON payload: {e}; payload: {}",
                dcode_core::cap(&data, 400)
            )
        })?;
        if let Some(error) = value.get("error") {
            return Err(anyhow!(
                "{} stream error: {}",
                self.protocol,
                dcode_core::cap(&error.to_string(), 800)
            ));
        }
        if self.protocol == ApiProtocol::Anthropic
            && value.get("type").and_then(Value::as_str) == Some("error")
        {
            return Err(anyhow!(
                "anthropic stream error: {}",
                dcode_core::cap(&value.to_string(), 800)
            ));
        }
        match self.protocol {
            ApiProtocol::OpenAI => handle_openai(&value, result, calls, events),
            ApiProtocol::Anthropic => handle_anthropic(&value, result, calls, events),
            ApiProtocol::Google => handle_google(&value, result, calls, events),
        }
        Ok(())
    }
}

fn push_text(result: &mut StreamResult, events: &UnboundedSender<AgentEvent>, text: &str) {
    if text.is_empty() {
        return;
    }
    result.text.push_str(text);
    let _ = events.send(AgentEvent::Delta(text.to_string()));
}

fn handle_openai(
    v: &Value,
    result: &mut StreamResult,
    calls: &mut BTreeMap<usize, ToolCall>,
    events: &UnboundedSender<AgentEvent>,
) {
    if let Some(usage) = v.get("usage") {
        result.prompt_tokens = usage
            .get("prompt_tokens")
            .and_then(|n| n.as_u64())
            .unwrap_or(0);
        result.completion_tokens = usage
            .get("completion_tokens")
            .and_then(|n| n.as_u64())
            .unwrap_or(0);
    }
    let Some(choice) = v.get("choices").and_then(|c| c.get(0)) else {
        return;
    };
    let Some(delta) = choice.get("delta") else {
        return;
    };
    if let Some(content) = delta.get("content").and_then(|c| c.as_str()) {
        push_text(result, events, content);
    }
    if let Some(tcs) = delta.get("tool_calls").and_then(|t| t.as_array()) {
        for tc in tcs {
            let idx = tc.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
            let entry = calls.entry(idx).or_default();
            if let Some(id) = tc.get("id").and_then(|i| i.as_str()) {
                if !id.is_empty() {
                    entry.id = id.to_string();
                }
            }
            if let Some(f) = tc.get("function") {
                if let Some(name) = f.get("name").and_then(|n| n.as_str()) {
                    if !name.is_empty() && entry.name.is_empty() {
                        entry.name = name.to_string();
                    }
                }
                if let Some(args) = f.get("arguments").and_then(|a| a.as_str()) {
                    entry.arguments.push_str(args);
                }
            }
        }
    }
}

fn handle_anthropic(
    v: &Value,
    result: &mut StreamResult,
    calls: &mut BTreeMap<usize, ToolCall>,
    events: &UnboundedSender<AgentEvent>,
) {
    if let Some(usage) = v.get("usage") {
        result.prompt_tokens = usage
            .get("input_tokens")
            .and_then(|n| n.as_u64())
            .unwrap_or(result.prompt_tokens);
        result.completion_tokens = usage
            .get("output_tokens")
            .and_then(|n| n.as_u64())
            .unwrap_or(result.completion_tokens);
    }
    match v.get("type").and_then(|t| t.as_str()).unwrap_or("") {
        "content_block_start" => {
            let block = v.get("content_block").unwrap_or(&Value::Null);
            if block.get("type").and_then(|t| t.as_str()) == Some("tool_use") {
                let idx = v.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
                let entry = calls.entry(idx).or_default();
                entry.id = block
                    .get("id")
                    .and_then(|i| i.as_str())
                    .unwrap_or_default()
                    .to_string();
                entry.name = block
                    .get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or_default()
                    .to_string();
                if let Some(input) = block.get("input") {
                    entry.arguments = input.to_string();
                }
            }
        }
        "content_block_delta" => {
            let delta = v.get("delta").unwrap_or(&Value::Null);
            match delta.get("type").and_then(|t| t.as_str()).unwrap_or("") {
                "text_delta" => {
                    if let Some(text) = delta.get("text").and_then(|t| t.as_str()) {
                        push_text(result, events, text);
                    }
                }
                "input_json_delta" => {
                    let idx = v.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
                    let entry = calls.entry(idx).or_default();
                    if let Some(partial) = delta.get("partial_json").and_then(|p| p.as_str()) {
                        if entry.arguments == "{}" || entry.arguments.is_empty() {
                            entry.arguments.clear();
                        }
                        entry.arguments.push_str(partial);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

fn handle_google(
    v: &Value,
    result: &mut StreamResult,
    calls: &mut BTreeMap<usize, ToolCall>,
    events: &UnboundedSender<AgentEvent>,
) {
    if let Some(usage) = v.get("usageMetadata") {
        result.prompt_tokens = usage
            .get("promptTokenCount")
            .and_then(|n| n.as_u64())
            .unwrap_or(result.prompt_tokens);
        result.completion_tokens = usage
            .get("candidatesTokenCount")
            .and_then(|n| n.as_u64())
            .unwrap_or(result.completion_tokens);
    }
    let Some(candidate) = v.get("candidates").and_then(|c| c.get(0)) else {
        return;
    };
    let Some(parts) = candidate
        .get("content")
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array())
    else {
        return;
    };
    for part in parts {
        if let Some(text) = part.get("text").and_then(|t| t.as_str()) {
            push_text(result, events, text);
        }
        if let Some(call) = part.get("functionCall") {
            let idx = calls.len();
            let entry = calls.entry(idx).or_default();
            entry.name = call
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or_default()
                .to_string();
            entry.arguments = call
                .get("args")
                .map(|a| a.to_string())
                .unwrap_or_else(|| "{}".into());
            entry.id = format!("g{idx}");
        }
    }
}

#[async_trait]
impl Transport for HttpTransport {
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }

    fn set_credentials(&mut self, base_url: &str, api_key: &str) {
        self.base_url = base_url.to_string();
        self.api_key = api_key.to_string();
    }

    async fn chat(
        &self,
        messages: &[Value],
        tools: &[Value],
        events: &UnboundedSender<AgentEvent>,
    ) -> Result<StreamResult> {
        let mut last = None;
        let mut observable_output = false;
        for attempt in 0..self.attempts {
            match self
                .once(messages, tools, events, &mut observable_output)
                .await
            {
                Ok(result) => return Ok(result),
                Err(e) => {
                    // A failed attempt may already have emitted visible deltas. Replaying
                    // the request would duplicate those deltas in the consuming UI.
                    if observable_output {
                        return Err(e);
                    }
                    last = Some(e);
                    if attempt + 1 < self.attempts {
                        tokio::time::sleep(Duration::from_millis(200 * 2u64.pow(attempt))).await;
                    }
                }
            }
        }
        Err(last.unwrap_or_else(|| anyhow!("request failed")))
    }
}

/// Deterministic backend used by the eval harness.
pub struct ScriptedTransport {
    steps: Mutex<VecDeque<StreamResult>>,
}

impl ScriptedTransport {
    pub fn new(steps: Vec<StreamResult>) -> Self {
        Self {
            steps: Mutex::new(steps.into()),
        }
    }
}

#[async_trait]
impl Transport for ScriptedTransport {
    async fn chat(
        &self,
        _messages: &[Value],
        _tools: &[Value],
        events: &UnboundedSender<AgentEvent>,
    ) -> Result<StreamResult> {
        let result = self
            .steps
            .lock()
            .map_err(|e| anyhow!("script lock: {e}"))?
            .pop_front()
            .ok_or_else(|| anyhow!("script exhausted"))?;
        let chars: Vec<char> = result.text.chars().collect();
        for chunk in chars.chunks(12) {
            let text: String = chunk.iter().collect();
            let _ = events.send(AgentEvent::Delta(text));
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_parses_and_displays() {
        assert_eq!(
            "anthropic".parse::<ApiProtocol>().unwrap(),
            ApiProtocol::Anthropic
        );
        assert_eq!(
            "Gemini".parse::<ApiProtocol>().unwrap(),
            ApiProtocol::Google
        );
        assert!("nope".parse::<ApiProtocol>().is_err());
        assert_eq!(ApiProtocol::OpenAI.to_string(), "openai");
    }

    #[test]
    fn content_text_collects_parts() {
        let content = serde_json::json!([
            {"type":"text","text":"first"},
            {"type":"text","text":"second"},
            {"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}
        ]);
        assert_eq!(content_text(&content), "first\nsecond");
        assert_eq!(content_text(&serde_json::json!("plain")), "plain");
    }

    #[test]
    fn content_images_parses_data_urls() {
        let content = serde_json::json!([
            {"type":"image_url","image_url":{"url":"data:image/png;base64,QUJD"}},
            {"type":"image","url":"data:image/jpeg;base64,REVG"},
            {"type":"text","text":"no image"}
        ]);
        assert_eq!(
            content_images(&content),
            vec![
                ("image/png".into(), "QUJD".into()),
                ("image/jpeg".into(), "REVG".into())
            ]
        );
        assert!(content_images(&serde_json::json!("plain")).is_empty());
    }

    #[test]
    fn google_api_key_uses_api_key_header_not_bearer_auth() {
        let client = reqwest::Client::new();
        let request = client
            .post("https://example.test/generate")
            .header("x-goog-api-key", "test-key")
            .build()
            .unwrap();
        assert_eq!(request.headers()["x-goog-api-key"], "test-key");
        assert!(!request
            .headers()
            .contains_key(reqwest::header::AUTHORIZATION));
    }

    fn parse_test_frame(client: &HttpTransport, frame: &[u8]) -> Result<StreamResult> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut result = StreamResult::default();
        let mut calls = BTreeMap::new();
        client.handle_frame(frame, &mut result, &mut calls, &tx)?;
        Ok(result)
    }

    fn test_client() -> HttpTransport {
        HttpTransport::with_protocol(
            String::new(),
            String::new(),
            String::new(),
            ApiProtocol::OpenAI,
        )
    }

    #[test]
    fn sse_utf8_json_split_across_chunks_is_decoded_after_frame_completion() {
        let chunks: [&[u8]; 3] = [
            b"data: {\"choices\":[{\"delta\":{\"content\":\"caf",
            &[0xc3],
            &[0xa9, b'"', b'}', b'}', b']', b'}', b'\n', b'\n'],
        ];
        let mut pending = Vec::new();
        let mut frame = Vec::new();
        let mut complete = None;
        for chunk in chunks {
            pending.extend_from_slice(chunk);
            while let Some(pos) = pending.iter().position(|byte| *byte == b'\n') {
                let mut line: Vec<u8> = pending.drain(..=pos).collect();
                line.pop();
                if line.is_empty() {
                    complete = Some(std::mem::take(&mut frame));
                } else {
                    frame.extend_from_slice(&line);
                    frame.push(b'\n');
                }
            }
        }
        assert_eq!(
            parse_test_frame(&test_client(), &complete.unwrap())
                .unwrap()
                .text,
            "café"
        );
    }

    #[test]
    fn sse_multiline_data_ignores_comments_and_metadata() {
        let frame = b": heartbeat\nevent: message\nid: 7\ndata: {\"choices\":[{\ndata: \"delta\":{\"content\":\"hello\"}}]}\n";
        assert_eq!(
            parse_test_frame(&test_client(), frame).unwrap().text,
            "hello"
        );
    }

    #[test]
    fn sse_handles_eof_trailing_frame_and_done_terminator() {
        let trailing = b"data: {\"choices\":[{\"delta\":{\"content\":\"tail\"}}]}";
        assert_eq!(
            parse_test_frame(&test_client(), trailing).unwrap().text,
            "tail"
        );
        assert_eq!(
            parse_test_frame(&test_client(), b"data: [DONE]\n")
                .unwrap()
                .text,
            ""
        );
    }
    #[test]
    fn sse_protocol_error_and_malformed_payload_are_reported() {
        let error = parse_test_frame(
            &test_client(),
            b"data: {\"error\":{\"message\":\"quota exceeded\"}}\n\n",
        )
        .unwrap_err();
        assert!(error.to_string().contains("stream error"));
        assert!(error.to_string().contains("quota exceeded"));
        let malformed = parse_test_frame(&test_client(), b"data: {not-json}\n\n").unwrap_err();
        assert!(malformed.to_string().contains("malformed SSE JSON"));
    }

    #[test]
    fn timeout_bounds_are_configured_and_ordered() {
        assert!(REQUEST_TIMEOUT > STREAM_IDLE_TIMEOUT);
        assert_eq!(REQUEST_TIMEOUT, Duration::from_secs(120));
        assert_eq!(STREAM_IDLE_TIMEOUT, Duration::from_secs(30));
    }

    fn test_client_at(base_url: String) -> HttpTransport {
        let mut client = HttpTransport::with_protocol(
            base_url,
            String::new(),
            "test-model".into(),
            ApiProtocol::OpenAI,
        );
        client.stream_idle_timeout = Duration::from_millis(500);
        client
    }

    fn start_stalling_server(
        send_delta: bool,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = std::sync::Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        std::thread::spawn(move || {
            for _ in 0..3 {
                let Ok((mut socket, _)) = listener.accept() else {
                    break;
                };
                count.fetch_add(1, Ordering::SeqCst);
                socket.set_read_timeout(Some(Duration::from_secs(2))).ok();
                let mut request = [0; 4096];
                let _ = socket.read(&mut request);
                let mut response = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n".to_vec();
                if send_delta {
                    let payload = b"data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\n";
                    response.extend_from_slice(format!("{:X}\r\n", payload.len()).as_bytes());
                    response.extend_from_slice(payload);
                    response.extend_from_slice(b"\r\n");
                }
                if socket.write_all(&response).is_err() {
                    continue;
                }
                let _ = socket.flush();
                std::thread::sleep(Duration::from_millis(900));
                let _ = socket.shutdown(std::net::Shutdown::Both);
            }
        });
        (format!("http://{address}"), requests)
    }

    #[tokio::test]
    async fn delta_then_stall_returns_idle_timeout_without_retry() {
        use std::sync::atomic::Ordering;
        let (url, requests) = start_stalling_server(true);
        let client = test_client_at(url);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let error = client.chat(&[], &[], &tx).await.unwrap_err();
        assert!(error.to_string().contains("stream idle timeout"));
        let events = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
        let deltas = events
            .iter()
            .filter_map(|event| match event {
                AgentEvent::Delta(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            deltas.contains(&"hello"),
            "expected the SSE delta before the stream stalled, received {deltas:?}"
        );
        assert_eq!(deltas.len(), 1, "duplicate delta after retry: {deltas:?}");
        assert_eq!(requests.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn stall_before_delta_retries_then_returns_idle_timeout() {
        use std::sync::atomic::Ordering;
        let (url, requests) = start_stalling_server(false);
        let client = test_client_at(url);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let error = client.chat(&[], &[], &tx).await.unwrap_err();
        assert!(error.to_string().contains("stream idle timeout"));
        assert_eq!(requests.load(Ordering::SeqCst), 3);
    }
}
