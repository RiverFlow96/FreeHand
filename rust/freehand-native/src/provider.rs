//! Shared bounded Responses, Chat Completions and Anthropic HTTP/SSE transport.
//! The public fixture entry points remain loopback-only; HTTPS is configured by a trusted endpoint.
#![forbid(unsafe_code)]
use crate::{anthropic, chat};
use futures_util::StreamExt;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Protocol {
    #[default]
    Responses,
    Chat,
    Anthropic,
}
impl Protocol {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Responses => "openai-responses",
            Self::Chat => "openai-chat",
            Self::Anthropic => "anthropic",
        }
    }
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "openai-responses" => Some(Self::Responses),
            "openai-chat" => Some(Self::Chat),
            "anthropic" => Some(Self::Anthropic),
            _ => None,
        }
    }
    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::Responses => "/v1/responses",
            Self::Chat => "/v1/chat/completions",
            Self::Anthropic => "/v1/messages",
        }
    }
}
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fmt,
    time::{Duration, SystemTime},
};
use tokio::{sync::watch, time::Instant};

const MAX_BODY: usize = 16_000_000;
const MAX_LINE: usize = 4_000_000;
const MAX_EVENTS: usize = 100_000;

#[derive(Debug, Clone)]
pub struct Failure {
    pub kind: &'static str,
    pub message: String,
    pub status: Option<u16>,
    pub code: Option<String>,
    pub retry_after: Option<f64>,
}
impl Failure {
    pub(crate) fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            status: None,
            code: None,
            retry_after: None,
        }
    }
    pub fn value(&self) -> Value {
        json!({"kind":self.kind,"message":self.message,"status":self.status,"code":self.code,"retry_after":self.retry_after})
    }
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}
impl std::error::Error for Failure {}
pub(crate) type Result<T> = std::result::Result<T, Failure>;
fn interrupted() -> Failure {
    Failure::new(
        "StreamInterrupted",
        "the stream ended before response.completed",
    )
}
pub(crate) fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
pub(crate) fn error_payload(v: &Value) -> Value {
    if v.is_object() {
        v.clone()
    } else {
        json!({"message":v.as_str().unwrap_or("invalid error")})
    }
}
pub(crate) fn failure(code: Option<&str>, message: String, err: &Value) -> Failure {
    let retry_after = err["retry_after_ms"]
        .as_f64()
        .or_else(|| err["retry_after_ms"].as_str()?.parse().ok())
        .filter(|n| n.is_finite())
        .map(|v| (v / 1000.0).max(0.0));
    Failure {
        kind: "StreamFailure",
        message,
        status: None,
        code: code.map(str::to_owned),
        retry_after,
    }
}
pub(crate) fn retry_after(v: Option<&reqwest::header::HeaderValue>) -> Option<f64> {
    let s = v?.to_str().ok()?;
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.max(0.0))
        .or_else(|| {
            httpdate::parse_http_date(s).ok().map(|t| {
                t.duration_since(SystemTime::now())
                    .unwrap_or_default()
                    .as_secs_f64()
            })
        })
}
/// Validate terminal response object exactly like the reference's successful JSON path.
pub fn validate(data: Value) -> Result<Value> {
    if !data.is_object() {
        return Err(Failure::new(
            "StreamInterrupted",
            "the API returned a non-object response",
        ));
    }
    if truth(&data["error"]) {
        let err = error_payload(&data["error"]);
        return Err(failure(
            err["code"].as_str().or_else(|| err["type"].as_str()),
            json!({"error":err}).to_string(),
            &err,
        ));
    }
    if !provider_wire_rs::port::response_complete(data.clone())
        .map_err(|e| Failure::new("Protocol", e))?
    {
        return Err(Failure::new(
            "StreamInterrupted",
            "the API returned an unfinished response",
        ));
    }
    Ok(data)
}

/// Optional transient assistant-text sink; never receives reasoning or arguments.
pub(crate) type LiveObserver<'a> = dyn FnMut(&str) -> Result<()> + Send + 'a;
pub(crate) fn publish_deltas(
    events: &[(String, Value)],
    observer: &mut Option<&mut LiveObserver<'_>>,
) -> Result<()> {
    if let Some(sink) = observer.as_deref_mut() {
        for (kind, event) in events {
            if kind == "response.output_text.delta"
                && let Some(delta) = event["delta"].as_str().filter(|s| !s.is_empty())
            {
                sink(delta)?;
            }
        }
    }
    Ok(())
}

/// Incremental SSE assembler. Individual lines and completion payload are
/// processed by the same gated field/completion helpers as the Python adapter.
#[derive(Default)]
pub struct Responses {
    partial: Vec<u8>,
    event: Option<String>,
    data: Vec<String>,
    // stable arrival order for ties; replacement keyed by explicit index + identity
    items: Vec<((i64, bool), Value)>,
    positions: HashMap<(i64, bool), usize>,
    total: usize,
    count: usize,
    pub observed: Vec<(String, Value)>,
    terminal: Option<Value>,
    stopped: bool,
    reply_activity: bool,
    chat: Option<chat::Chat>,
    anthropic: Option<anthropic::Messages>,
    anthropic_done: bool,
}
impl Responses {
    pub fn feed(&mut self, chunk: &[u8]) -> Result<()> {
        if self.terminal.is_some() || self.stopped || self.anthropic_done {
            return Ok(());
        }
        self.total = self
            .total
            .checked_add(chunk.len())
            .ok_or_else(|| Failure::new("Limit", "response size overflow"))?;
        if self.total > MAX_BODY {
            return Err(Failure::new("Limit", "response exceeds byte limit"));
        }
        for part in chunk.split_inclusive(|b| *b == b'\n') {
            if self.partial.len() + part.len() > MAX_LINE {
                return Err(Failure::new("Limit", "SSE line exceeds byte limit"));
            }
            self.partial.extend_from_slice(part);
            if part.ends_with(b"\n") {
                let line = std::mem::take(&mut self.partial);
                self.line(line)?;
            }
            if self.terminal.is_some() || self.stopped || self.anthropic_done {
                break;
            }
        }
        Ok(())
    }
    fn line(&mut self, raw: Vec<u8>) -> Result<()> {
        let v = provider_wire_rs::port::sse_field(raw).map_err(|e| Failure::new("Protocol", e))?;
        match v[0].as_str() {
            "blank" => {
                self.dispatch()?;
                self.event = None;
            }
            "field" if v[1] == "event" => self.event = Some(v[2].clone()),
            "field" if v[1] == "data" => {
                self.data.push(v[2].clone());
            }
            _ => {}
        }
        Ok(())
    }
    fn dispatch(&mut self) -> Result<()> {
        if self.data.is_empty() {
            return Ok(());
        }
        let data = std::mem::take(&mut self.data).join("\n");
        if data.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
            == "[DONE]"
        {
            self.stopped = true;
            return Ok(());
        }
        let Ok(d) = serde_json::from_str::<Value>(&data) else {
            return Ok(());
        };
        if !d.is_object() {
            return Err(Failure::new("Protocol", "SSE data is not an object"));
        }
        self.count += 1;
        if self.count > MAX_EVENTS {
            return Err(Failure::new("Limit", "too many SSE events"));
        }
        if let Some(chat) = &mut self.chat {
            if truth(&d["choices"]) || truth(&d["usage"]) {
                self.reply_activity = true;
            }
            return chat.chunk(d, &mut self.observed);
        }
        let kind = d["type"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or(self.event.as_deref())
            .unwrap_or("")
            .to_owned();
        if !matches!(kind.as_str(), "ping" | "keepalive") {
            self.reply_activity = true;
        }
        if let Some(anthropic) = &mut self.anthropic {
            self.anthropic_done = anthropic.chunk(d, &kind, &mut self.observed)?;
            return Ok(());
        }
        self.observed.push((kind.clone(), d.clone()));
        match kind.as_str() {
            "response.output_item.done" if d["item"].is_object() => {
                let idx = &d["output_index"];
                let index = if idx.is_null() {
                    self.items.len() as i64
                } else {
                    idx.as_i64()
                        .or_else(|| idx.as_str()?.trim().parse().ok())
                        .or_else(|| idx.as_f64().map(|v| v as i64))
                        .ok_or_else(|| Failure::new("Protocol", "invalid response output index"))?
                };
                let key = (index, !idx.is_null());
                if let Some(&pos) = self.positions.get(&key) {
                    self.items[pos].1 = d["item"].clone();
                } else {
                    self.positions.insert(key, self.items.len());
                    self.items.push((key, d["item"].clone()));
                }
            }
            "response.completed" | "response.incomplete" => {
                let mut final_response = d["response"]
                    .as_object()
                    .map_or(json!({}), |o| Value::Object(o.clone()));
                if !self.items.is_empty() {
                    self.items.sort_by_key(|((idx, _), _)| *idx);
                    final_response["output"] =
                        json!(self.items.iter().map(|(_, v)| v).collect::<Vec<_>>());
                }
                self.terminal = Some(final_response);
            }
            "response.failed" => {
                let err = if truth(&d["response"]["error"]) {
                    d["response"]["error"].clone()
                } else {
                    json!({})
                };
                return Err(failure(
                    err["code"].as_str(),
                    json!({"error":err}).to_string(),
                    &err,
                ));
            }
            "error" => {
                return Err(failure(
                    d["code"].as_str().or_else(|| d["error"]["code"].as_str()),
                    data,
                    if truth(&d["error"]) { &d["error"] } else { &d },
                ));
            }
            _ => {}
        }
        Ok(())
    }
    pub fn take_activity(&mut self) -> bool {
        std::mem::take(&mut self.reply_activity)
    }
    pub fn is_finished(&self) -> bool {
        self.terminal.is_some() || self.stopped || self.anthropic_done
    }
    pub fn finish(self) -> Result<(Value, Vec<(String, Value)>)> {
        self.finish_bound(false)
    }
    fn finish_bound(mut self, strict_usage: bool) -> Result<(Value, Vec<(String, Value)>)> {
        if !self.is_finished() {
            if !self.partial.is_empty() {
                let line = std::mem::take(&mut self.partial);
                self.line(line)?;
            }
            if !self.is_finished() {
                self.dispatch()?;
            }
        }
        if let Some(anthropic) = self.anthropic.take() {
            let reported = anthropic.usage_reported();
            let mut response = anthropic.finish(self.anthropic_done)?;
            if strict_usage && !reported {
                response["usage"] = Value::Null;
            }
            return Ok((response, self.observed));
        }
        if let Some(chat) = self.chat.take() {
            let reported = chat.usage_reported();
            let mut response = chat.finish(self.stopped, &mut self.observed)?;
            if strict_usage && !reported {
                response["usage"] = Value::Null;
            }
            return Ok((response, self.observed));
        }
        let response = self.terminal.ok_or_else(interrupted)?;
        Ok((response, self.observed))
    }
}

/// Digest Responses output with original transcript field selection. Unknown future
/// item types are preserved, unsigned reasoning is not, and tools are never run here.
pub fn digest(response: &Value, keep_reasoning: bool) -> Result<Value> {
    let mut kept = Vec::new();
    let mut calls = Vec::new();
    let mut text = String::new();
    let empty = Vec::new();
    let output = if response.get("output").is_none() || response["output"].is_null() {
        &empty
    } else {
        response["output"]
            .as_array()
            .ok_or_else(|| Failure::new("Protocol", "output is not a list"))?
    };
    let pick = |it: &Value, keys: &[&str]| -> Value {
        Value::Object(
            keys.iter()
                .filter_map(|k| it.get(*k).map(|v| (k.to_string(), v.clone())))
                .collect(),
        )
    };
    for it in output {
        if !it.is_object() {
            return Err(Failure::new("Protocol", "output item is not an object"));
        }
        match it["type"].as_str().unwrap_or("") {
            "reasoning" => {
                if keep_reasoning && truth(&it["encrypted_content"]) {
                    kept.push(pick(
                        it,
                        &["type", "id", "summary", "encrypted_content", "content"],
                    ));
                }
            }
            "message" if it["role"] == "user" => kept.push(it.clone()),
            "message" => {
                let mut item = json!({"type":"message","role":it.get("role").cloned().unwrap_or(json!("assistant")),"id":it["id"],"content":it.get("content").cloned().unwrap_or(json!([]))});
                if it["phase"].as_str().is_some_and(|s| !s.is_empty()) {
                    item["phase"] = it["phase"].clone();
                }
                kept.push(item);
                if let Some(s) = it["content"].as_str() {
                    text.push_str(s);
                } else if let Some(parts) = it["content"].as_array() {
                    for p in parts {
                        if matches!(p["type"].as_str(), Some("text" | "output_text"))
                            && let Some(v) = p.get("text")
                        {
                            text.push_str(v.as_str().ok_or_else(|| {
                                Failure::new("Protocol", "message text is not a string")
                            })?);
                        }
                    }
                }
            }
            "function_call" => {
                calls.push(json!({"call_id":it["call_id"],"name":it["name"],"arguments":if truth(&it["arguments"]){it["arguments"].clone()}else{json!("{}")}}));
                kept.push(pick(it, &["type", "id", "call_id", "name", "arguments"]));
            }
            _ => kept.push(it.clone()),
        }
    }
    Ok(json!({"kept":kept,"calls":calls,"text":text}))
}

#[derive(Clone, Copy)]
pub struct Bounds {
    pub idle: Duration,
    pub total: Duration,
}
impl Default for Bounds {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(3),
            total: Duration::from_secs(20),
        }
    }
}
pub(crate) async fn bounded<F: std::future::Future>(
    future: F,
    limit: Duration,
    cancel: &mut watch::Receiver<bool>,
    timeout_kind: &'static str,
) -> Result<F::Output> {
    if *cancel.borrow() {
        return Err(Failure::new("Cancelled", "provider request cancelled"));
    }
    tokio::select! {
        biased;
        _=cancel.wait_for(|v|*v)=>Err(Failure::new("Cancelled","provider request cancelled")),
        result=tokio::time::timeout(limit,future)=>result.map_err(|_|Failure::new(timeout_kind,"provider deadline exceeded")),
    }
}
/// Transport for an explicit mock listener on 127.0.0.1; no hostname/DNS or API key.
pub async fn call_fixture(
    port: u16,
    body: Value,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
) -> Result<Value> {
    call_protocol_fixture(Protocol::Responses, port, body, bounds, cancel).await
}
pub async fn call_protocol_fixture(
    protocol: Protocol,
    port: u16,
    body: Value,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
) -> Result<Value> {
    call_protocol_fixture_observed(protocol, port, body, bounds, cancel, None).await
}
pub(crate) async fn call_protocol_fixture_observed(
    protocol: Protocol,
    port: u16,
    body: Value,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
    observer: Option<&mut LiveObserver<'_>>,
) -> Result<Value> {
    if port == 0 || !body.is_object() || !matches!(body["model"].as_str(), Some("offline-fixture"))
    {
        return Err(Failure::new(
            "Configuration",
            "only the offline fixture model and a nonzero loopback port are allowed",
        ));
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(bounds.idle)
        .build()
        .map_err(|e| Failure::new("Transport", e.without_url().to_string()))?;
    let url = reqwest::Url::parse(&format!("http://127.0.0.1:{port}{}", protocol.path()))
        .map_err(|_| Failure::new("Configuration", "invalid loopback URL"))?;
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/json"),
    );
    call_http(
        protocol, &client, url, headers, body, bounds, cancel, observer, false,
    )
    .await
}

/// The parser and bounded request lifecycle are shared by the legacy fixture
/// and the HTTPS capability. Transport callers must validate their own endpoint.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn call_http(
    protocol: Protocol,
    client: &reqwest::Client,
    url: reqwest::Url,
    headers: reqwest::header::HeaderMap,
    body: Value,
    bounds: Bounds,
    mut cancel: watch::Receiver<bool>,
    mut observer: Option<&mut LiveObserver<'_>>,
    strict_usage: bool,
) -> Result<Value> {
    if !body.is_object() || bounds.idle.is_zero() || bounds.total.is_zero() {
        return Err(Failure::new(
            "Configuration",
            "request object and positive deadlines required",
        ));
    }
    let wire = serde_json::to_vec(&body)
        .map_err(|_| Failure::new("Protocol", "request JSON serialization failed"))?;
    if wire.len() > MAX_BODY {
        return Err(Failure::new("Limit", "request exceeds byte limit"));
    }
    let start = Instant::now();
    let resp = bounded(
        client.post(url).headers(headers).body(wire).send(),
        bounds.idle.min(bounds.total),
        &mut cancel,
        "Timeout",
    )
    .await?
    .map_err(|e| Failure::new("Transport", e.without_url().to_string()))?;
    let status = resp.status();
    let retry = retry_after(resp.headers().get(reqwest::header::RETRY_AFTER));
    if status.is_redirection() {
        return Err(Failure {
            kind: "HTTPStatusError",
            message: "The API returned a redirect. Configure the final API address instead.".into(),
            status: Some(status.as_u16()),
            code: None,
            retry_after: retry,
        });
    }
    let ctype = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let streaming = status.is_success()
        && (ctype.contains("event-stream") || truth(&body["stream"]) && !ctype.contains("json"));
    let mut chunks = resp.bytes_stream();
    let mut parser = Responses {
        chat: matches!(protocol, Protocol::Chat).then(chat::Chat::default),
        anthropic: matches!(protocol, Protocol::Anthropic).then(anthropic::Messages::default),
        ..Default::default()
    };
    let mut raw = Vec::new();
    let mut last_reply = Instant::now();
    loop {
        let remain = bounds.total.saturating_sub(start.elapsed());
        let stalled = bounds
            .idle
            .saturating_mul(4)
            .saturating_sub(last_reply.elapsed());
        let limit = bounds
            .idle
            .min(remain)
            .min(if streaming { stalled } else { remain });
        let timeout_kind = if streaming && stalled <= bounds.idle && stalled <= remain {
            "StreamStalled"
        } else {
            "Timeout"
        };
        if limit.is_zero() {
            return Err(Failure::new(timeout_kind, "provider deadline exceeded"));
        }
        let chunk = bounded(chunks.next(), limit, &mut cancel, timeout_kind).await?;
        let Some(chunk) = chunk else {
            break;
        };
        let bytes = chunk.map_err(|e| Failure::new("Transport", e.without_url().to_string()))?;
        if streaming {
            let before = parser.observed.len();
            if let Err(mut e) = parser.feed(&bytes) {
                if e.retry_after.is_none() {
                    e.retry_after = retry;
                }
                return Err(e);
            }
            publish_deltas(&parser.observed[before..], &mut observer)?;
            if parser.take_activity() {
                last_reply = Instant::now();
            }
            if parser.is_finished() {
                break;
            }
        } else {
            if raw.len() + bytes.len() > MAX_BODY {
                return Err(Failure::new("Limit", "response exceeds byte limit"));
            }
            raw.extend_from_slice(&bytes);
        }
    }
    if !status.is_success() {
        return Err(Failure {
            kind: "HTTPStatusError",
            message: String::from_utf8_lossy(&raw).into(),
            status: Some(status.as_u16()),
            code: None,
            retry_after: retry,
        });
    }
    let (data, events) = if streaming {
        parser.finish_bound(strict_usage).map_err(|mut e| {
            if e.retry_after.is_none() {
                e.retry_after = retry;
            }
            e
        })?
    } else {
        (
            serde_json::from_slice(&raw)
                .map_err(|_| Failure::new("StreamInterrupted", "invalid JSON response"))?,
            Vec::new(),
        )
    };
    let response = (match protocol {
        Protocol::Responses => validate(data),
        Protocol::Chat if streaming => Ok(data),
        Protocol::Chat => chat::from_json(data),
        Protocol::Anthropic if streaming => Ok(data),
        Protocol::Anthropic => anthropic::normalize(data),
    })
    .map_err(|mut e| {
        if e.retry_after.is_none() {
            e.retry_after = retry;
        }
        e
    })?;
    let summary = match protocol {
        Protocol::Responses => digest(&response, true)?,
        Protocol::Chat => chat::digest(&response, true)?,
        Protocol::Anthropic => anthropic::digest(&response)?,
    };
    Ok(json!({"response":response,"events":events,"digest":summary}))
}

#[cfg(test)]
mod live_tests {
    use super::*;
    #[test]
    fn observer_only_receives_assistant_text_deltas() {
        let mut seen = String::new();
        let mut sink = |text: &str| {
            seen.push_str(text);
            Ok(())
        };
        let mut observer: Option<&mut LiveObserver<'_>> = Some(&mut sink);
        publish_deltas(
            &[
                (
                    "response.reasoning_summary_text.delta".into(),
                    json!({"delta":"reasoning"}),
                ),
                (
                    "response.function_call_arguments.delta".into(),
                    json!({"delta":"arguments"}),
                ),
                (
                    "response.output_text.delta".into(),
                    json!({"delta":"public 🦀"}),
                ),
                ("response.output_text.delta".into(), json!({"delta":42})),
                ("response.completed".into(), json!({"delta":"terminal"})),
            ],
            &mut observer,
        )
        .unwrap();
        assert_eq!(seen, "public 🦀");
    }
}
