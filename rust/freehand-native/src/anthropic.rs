//! Anthropic Messages wire normalization; explicit loopback fixture only.
use crate::{
    chat,
    provider::{Failure, Result, truth},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn normalize(d: Value) -> Result<Value> {
    chat::check_error(&d)?;
    let stop = d["stop_reason"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            Failure::new(
                "StreamInterrupted",
                "the stream ended before message_stop (no stop_reason)",
            )
        })?;
    let u = &d["usage"];
    let read = chat::number(&u["cache_read_input_tokens"])?;
    let write = chat::number(&u["cache_creation_input_tokens"])?;
    let input = chat::number(&u["input_tokens"])?
        .checked_add(read)
        .and_then(|n| n.checked_add(write))
        .ok_or_else(|| Failure::new("Protocol", "token count overflow"))?;
    let incomplete = matches!(stop, "max_tokens" | "model_context_window_exceeded");
    let refused = stop == "refusal";
    let mut details = json!({"reason":stop});
    if truth(&d["stop_details"]) {
        details["stop_details"] = d["stop_details"].clone();
    }
    Ok(
        json!({"output":if truth(&d["content"]){d["content"].clone()}else{json!([])},"model":d["model"],"stop_reason":stop,
        "status":if incomplete{"incomplete"}else{"completed"},
        "incomplete_details":if incomplete||refused{details}else{Value::Null},
        "refusal":if refused{if truth(&d["stop_details"]){d["stop_details"].clone()}else{json!({"type":"refusal"})}}else{Value::Null},
        "input_transformations":d["input_transformations"],
        "usage":{"input_tokens":input,"input_tokens_details":{"cached_tokens":read,"cache_write_tokens":write},"output_tokens":chat::number(&u["output_tokens"])?,"output_tokens_details":{"reasoning_tokens":0}}}),
    )
}
#[derive(Default)]
pub(crate) struct Messages {
    message: Option<Value>,
    blocks: BTreeMap<i64, Value>,
    partial: BTreeMap<i64, String>,
    closed: BTreeSet<i64>,
}
fn event(events: &mut Vec<(String, Value)>, name: &str, value: Value) {
    events.push((name.to_owned(), value));
}
fn invalid(msg: &str) -> Failure {
    Failure::new("Protocol", msg)
}
impl Messages {
    pub(crate) fn usage_reported(&self) -> bool {
        self.message
            .as_ref()
            .and_then(|m| m["usage"]["input_tokens"].as_u64())
            .is_some()
            && self
                .message
                .as_ref()
                .and_then(|m| m["usage"]["output_tokens"].as_u64())
                .is_some()
    }

    pub(crate) fn chunk(
        &mut self,
        d: Value,
        kind: &str,
        events: &mut Vec<(String, Value)>,
    ) -> Result<bool> {
        chat::check_error(&d)?;
        match kind {
            "ping" | "keepalive" => {}
            "message_start" => {
                if self.message.is_some() || !d["message"].is_object() {
                    return Err(invalid("invalid or repeated message_start"));
                }
                let mut m = d["message"].clone();
                if let Some(initial) = m["content"].as_array() {
                    for (i, b) in initial.iter().enumerate() {
                        self.blocks.insert(i as i64, b.clone());
                        self.closed.insert(i as i64);
                    }
                }
                m["content"] = json!([]);
                self.message = Some(m);
            }
            "content_block_start" => {
                if self.message.is_none() {
                    return Err(invalid("block precedes message_start"));
                }
                let i = d["index"]
                    .as_i64()
                    .filter(|i| *i >= 0)
                    .ok_or_else(|| invalid("invalid block index"))?;
                if self.blocks.contains_key(&i) || !d["content_block"].is_object() {
                    return Err(invalid("invalid or repeated block start"));
                }
                let b = d["content_block"].clone();
                if b["type"] == "thinking" {
                    event(events, "response.reasoning_summary_part.added", json!({}));
                } else if b["type"] == "fallback" {
                    self.message.as_mut().unwrap()["model"] = b["to"]["model"].clone();
                }
                self.blocks.insert(i, b);
            }
            "content_block_delta" => {
                let i = d["index"]
                    .as_i64()
                    .ok_or_else(|| invalid("missing block index"))?;
                if self.closed.contains(&i) {
                    return Err(invalid("delta after block stop"));
                }
                let b = self
                    .blocks
                    .get_mut(&i)
                    .ok_or_else(|| invalid("delta before block start"))?;
                let delta = &d["delta"];
                let field = match delta["type"].as_str() {
                    Some("text_delta") => Some(("text", Some("response.output_text.delta"))),
                    Some("thinking_delta") => {
                        Some(("thinking", Some("response.reasoning_summary_text.delta")))
                    }
                    Some("signature_delta") => {
                        if b["type"] != "thinking" {
                            return Err(invalid("signature on non-thinking block"));
                        }
                        b["signature"] = json!(
                            delta["signature"]
                                .as_str()
                                .ok_or_else(|| invalid("invalid signature"))?
                        );
                        None
                    }
                    Some("compaction_delta") => {
                        if b["type"] != "compaction" {
                            return Err(invalid("compaction on wrong block"));
                        }
                        b["content"] = delta["content"].clone();
                        b["encrypted_content"] = delta["encrypted_content"].clone();
                        None
                    }
                    Some("input_json_delta") => {
                        self.partial.entry(i).or_default().push_str(
                            delta["partial_json"]
                                .as_str()
                                .ok_or_else(|| invalid("invalid partial_json"))?,
                        );
                        None
                    }
                    Some("citations_delta") => {
                        if b["citations"].is_null() {
                            b["citations"] = json!([]);
                        }
                        b["citations"]
                            .as_array_mut()
                            .ok_or_else(|| invalid("invalid citations"))?
                            .push(delta["citation"].clone());
                        None
                    }
                    _ => return Err(invalid("unsupported Anthropic content delta")),
                };
                if let Some((k, e)) = field {
                    let piece = delta[k]
                        .as_str()
                        .ok_or_else(|| invalid("invalid string delta"))?;
                    let prev = b[k].as_str().unwrap_or("");
                    b[k] = json!(format!("{prev}{piece}"));
                    if let Some(name) = e {
                        event(events, name, json!({"delta":piece}));
                    }
                }
            }
            "content_block_stop" => {
                let i = d["index"]
                    .as_i64()
                    .ok_or_else(|| invalid("missing block index"))?;
                let b = self
                    .blocks
                    .get_mut(&i)
                    .ok_or_else(|| invalid("block stop precedes start"))?;
                if !self.closed.insert(i) {
                    return Err(invalid("repeated block stop"));
                }
                if let Some(raw) = self.partial.remove(&i) {
                    b["input"] = serde_json::from_str(&raw)
                        .map_err(|_| invalid("invalid completed tool input JSON"))?;
                }
                event(
                    events,
                    if b["type"] == "thinking" {
                        "response.reasoning_summary_part.done"
                    } else {
                        "response.output_item.done"
                    },
                    json!({}),
                );
            }
            "message_delta" => {
                let m = self
                    .message
                    .as_mut()
                    .ok_or_else(|| invalid("message_delta precedes message_start"))?;
                if let Some(delta) = d["delta"].as_object() {
                    for k in ["stop_reason", "stop_sequence", "stop_details"] {
                        m[k] = delta.get(k).cloned().unwrap_or(Value::Null);
                    }
                    if let Some(c) = delta.get("container").filter(|c| !c.is_null()) {
                        m["container"] = c.clone();
                    }
                }
                for key in ["context_management", "input_transformations"] {
                    if !d[key].is_null() {
                        m[key] = d[key].clone();
                    }
                }
                if let Some(u) = d["usage"].as_object() {
                    if m["usage"].is_null() {
                        m["usage"] = json!({});
                    }
                    let old = m["usage"]
                        .as_object_mut()
                        .ok_or_else(|| invalid("invalid usage"))?;
                    old.extend(
                        u.iter()
                            .filter(|(_, v)| !v.is_null())
                            .map(|(k, v)| (k.clone(), v.clone())),
                    );
                }
            }
            "message_stop" => {
                if self.blocks.len() != self.closed.len() {
                    return Err(Failure::new(
                        "StreamInterrupted",
                        "message_stop before content_block_stop",
                    ));
                }
                event(events, "response.completed", json!({}));
                return Ok(true);
            }
            "error" => return Err(invalid("Anthropic error event without payload")),
            _ => {} // Unknown top-level metadata events do not mutate the transcript.
        }
        Ok(false)
    }
    pub(crate) fn finish(self, done: bool) -> Result<Value> {
        if !done {
            return Err(Failure::new(
                "StreamInterrupted",
                "the stream ended before message_stop",
            ));
        }
        let mut m = self
            .message
            .ok_or_else(|| invalid("missing message_start"))?;
        m["content"] = json!(self.blocks.into_values().collect::<Vec<_>>());
        normalize(m)
    }
}
pub(crate) fn digest(response: &Value) -> Result<Value> {
    let blocks = response["output"]
        .as_array()
        .ok_or_else(|| invalid("invalid content blocks"))?
        .iter()
        .map(|b| {
            Value::Object(
                b.as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            )
        })
        .collect::<Vec<_>>();
    let mut calls = Vec::new();
    let mut text = String::new();
    let cut = matches!(
        response["stop_reason"].as_str(),
        Some("max_tokens" | "refusal" | "model_context_window_exceeded")
    );
    for b in &blocks {
        if b["type"] == "text" {
            text.push_str(b["text"].as_str().unwrap_or(""));
        }
        if b["type"] == "tool_use" {
            calls.push(json!({"call_id":b["id"],"name":b["name"],"arguments":b["input"].to_string(),
                "invalid":if cut{json!("the response was cut off before this call was complete; it was not run")}else{Value::Null}}));
        }
    }
    Ok(
        json!({"kept":if blocks.is_empty(){json!([])}else{json!([{"role":"assistant","content":blocks}])},"calls":calls,"text":text}),
    )
}
