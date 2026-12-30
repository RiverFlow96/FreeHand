//! Chat Completions normalization. No network, credentials or tool execution.
use super::provider::{Failure, Result, error_payload, failure, truth};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) fn number(v: &Value) -> Result<i64> {
    if !truth(v) {
        return Ok(0);
    }
    v.as_i64()
        .or_else(|| v.as_bool().map(i64::from))
        .or_else(|| {
            v.as_f64()
                .filter(|x| x.is_finite() && *x >= i64::MIN as f64 && *x < i64::MAX as f64)
                .map(|x| x as i64)
        })
        .or_else(|| v.as_str()?.trim().parse().ok())
        .ok_or_else(|| Failure::new("Protocol", "invalid integer field"))
}
fn either<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if truth(a) { a } else { b }
}
pub(crate) fn usage(u: &Value) -> Result<Value> {
    let mut out = json!({
        "input_tokens": number(&u["prompt_tokens"])?,
        "input_tokens_details": {
            "cached_tokens": number(either(&u["prompt_tokens_details"]["cached_tokens"], &u["prompt_cache_hit_tokens"]))?,
            "cache_write_tokens": number(&u["prompt_tokens_details"]["cache_write_tokens"])?
        },
        "output_tokens": number(&u["completion_tokens"])?,
        "output_tokens_details": {"reasoning_tokens": number(&u["completion_tokens_details"]["reasoning_tokens"])?}
    });
    if let Some(n) = u["cost"]
        .as_f64()
        .or_else(|| u["cost"].as_bool().map(|x| if x { 1.0 } else { 0.0 }))
    {
        out["cost_usd"] = json!(n);
    }
    Ok(out)
}
fn normalize(
    msg: Value,
    usage_value: &Value,
    model: Value,
    finish: &Value,
    refused: bool,
) -> Result<Value> {
    Ok(
        json!({"output":msg,"usage":usage(usage_value)?,"model":model,
        "status":if finish=="length" {"incomplete"} else {"completed"},
        "refusal":if refused||finish=="content_filter" {json!({"type":"refusal"})} else {Value::Null},
        "incomplete_details":if finish=="length" {json!({"reason":"length"})} else {Value::Null}}),
    )
}
pub(crate) fn check_error(d: &Value) -> Result<()> {
    if truth(&d["error"]) {
        let e = error_payload(&d["error"]);
        return Err(failure(
            either(&e["code"], &e["type"]).as_str(),
            json!({"error":e}).to_string(),
            &e,
        ));
    }
    Ok(())
}
pub(crate) fn from_json(d: Value) -> Result<Value> {
    check_error(&d)?;
    let c = &d["choices"][0];
    if !c["message"].is_object() || c["finish_reason"].is_null() {
        return Err(Failure::new(
            "StreamInterrupted",
            "the API returned an unfinished response",
        ));
    }
    let msg = &c["message"];
    let mut out = json!({"role":"assistant","content":either(&msg["content"], &json!(""))});
    for k in ["tool_calls", "reasoning_details"] {
        if truth(&msg[k]) {
            out[k] = msg[k].clone();
        }
    }
    let reasoning = either(&msg["reasoning_content"], &msg["reasoning"]);
    if truth(reasoning) {
        out["reasoning_content"] = reasoning.clone();
    }
    normalize(
        out,
        &d["usage"],
        d["model"].clone(),
        &c["finish_reason"],
        truth(&msg["refusal"]),
    )
}
fn append(s: &mut String, v: &Value) -> Result<()> {
    if truth(v) {
        s.push_str(
            v.as_str()
                .ok_or_else(|| Failure::new("Protocol", "expected string delta"))?,
        );
    }
    Ok(())
}
fn append_field(slot: &mut Value, key: &str, v: &Value) -> Result<()> {
    let mut s = slot[key]
        .as_str()
        .ok_or_else(|| Failure::new("Protocol", "expected string field"))?
        .to_owned();
    append(&mut s, v)?;
    slot[key] = json!(s);
    Ok(())
}
#[derive(Default)]
pub(crate) struct Chat {
    text: String,
    reasoning: String,
    model: Value,
    finish: Value,
    usage_value: Value,
    details: Vec<Value>,
    calls: BTreeMap<i64, Value>,
    refused: bool,
    started_reasoning: bool,
}
impl Chat {
    pub(crate) fn usage_reported(&self) -> bool {
        self.usage_value["prompt_tokens"].as_u64().is_some()
            && self.usage_value["completion_tokens"].as_u64().is_some()
    }

    pub(crate) fn chunk(&mut self, d: Value, events: &mut Vec<(String, Value)>) -> Result<()> {
        check_error(&d)?;
        if truth(&d["model"]) {
            self.model = d["model"].clone();
        }
        if truth(&d["usage"]) {
            self.usage_value = d["usage"].clone();
        }
        for c in d["choices"].as_array().into_iter().flatten() {
            let delta = &c["delta"];
            self.refused |= truth(&delta["refusal"]);
            for it in delta["reasoning_details"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|it| it.is_object())
            {
                let index = it["index"]
                    .as_i64()
                    .or_else(|| it["index"].as_bool().map(i64::from))
                    .and_then(|n| usize::try_from(n).ok());
                if let Some(cur) = index
                    .and_then(|i| self.details.get_mut(i))
                    .filter(|cur| cur["type"] == it["type"])
                {
                    for (k, v) in it.as_object().unwrap() {
                        if matches!(k.as_str(), "text" | "summary" | "data" | "signature")
                            && v.is_string()
                        {
                            let prev = cur[k].as_str().unwrap_or("");
                            cur[k] = json!(format!("{prev}{}", v.as_str().unwrap()));
                        } else if !v.is_null() {
                            cur[k] = v.clone();
                        }
                    }
                } else {
                    self.details.push(it.clone());
                }
            }
            if let Some(p) = either(&delta["reasoning_content"], &delta["reasoning"])
                .as_str()
                .filter(|s| !s.is_empty())
            {
                if !self.started_reasoning {
                    self.started_reasoning = true;
                    events.push(("response.reasoning_summary_part.added".into(), json!({})));
                }
                self.reasoning.push_str(p);
                events.push((
                    "response.reasoning_summary_text.delta".into(),
                    json!({"delta":p}),
                ));
            }
            if truth(&delta["content"]) {
                append(&mut self.text, &delta["content"])?;
                events.push((
                    "response.output_text.delta".into(),
                    json!({"delta":delta["content"]}),
                ));
            }
            for tc in delta["tool_calls"].as_array().into_iter().flatten() {
                let idx = if let Some(v) = tc.get("index") {
                    number(v)?
                } else {
                    self.calls.len() as i64
                };
                let slot = self.calls.entry(idx).or_insert_with(
                    || json!({"id":null,"type":"function","function":{"name":"","arguments":""}}),
                );
                if truth(&tc["id"]) {
                    slot["id"] = tc["id"].clone();
                }
                append_field(&mut slot["function"], "name", &tc["function"]["name"])?;
                append_field(
                    &mut slot["function"],
                    "arguments",
                    &tc["function"]["arguments"],
                )?;
                for (k, v) in tc
                    .as_object()
                    .ok_or_else(|| Failure::new("Protocol", "invalid tool call"))?
                {
                    if matches!(k.as_str(), "index" | "id" | "type" | "function") || v.is_null() {
                        continue;
                    }
                    if let (Some(old), Some(new)) = (slot[k].as_object_mut(), v.as_object()) {
                        old.extend(new.clone());
                    } else {
                        slot[k] = v.clone();
                    }
                }
            }
            if truth(&c["finish_reason"]) {
                self.finish = c["finish_reason"].clone();
            }
        }
        Ok(())
    }
    pub(crate) fn finish(self, done: bool, events: &mut Vec<(String, Value)>) -> Result<Value> {
        if !done && self.finish.is_null() {
            return Err(Failure::new(
                "StreamInterrupted",
                "the stream ended before its final chunk",
            ));
        }
        if self.started_reasoning {
            events.push(("response.reasoning_summary_part.done".into(), json!({})));
        }
        events.push(("response.output_item.done".into(), json!({})));
        events.push(("response.completed".into(), json!({})));
        let mut msg = json!({"role":"assistant","content":if self.text.is_empty()&&self.calls.is_empty(){Value::Null}else{json!(self.text)}});
        if !self.calls.is_empty() {
            msg["tool_calls"] = json!(
                self.calls
                    .into_values()
                    .enumerate()
                    .map(|(n, mut c)| {
                        if !truth(&c["id"]) {
                            c["id"] = json!(format!("call_{n}"));
                        }
                        c
                    })
                    .collect::<Vec<_>>()
            );
        }
        if !self.reasoning.is_empty() {
            msg["reasoning_content"] = json!(self.reasoning);
        }
        if !self.details.is_empty() {
            msg["reasoning_details"] = json!(self.details);
        }
        normalize(
            msg,
            &self.usage_value,
            self.model,
            &self.finish,
            self.refused,
        )
    }
}
pub(crate) fn digest(response: &Value, keep: bool) -> Result<Value> {
    let mut msg = response["output"].clone();
    if !keep && let Some(obj) = msg.as_object_mut() {
        for k in ["reasoning_content", "reasoning", "reasoning_details"] {
            obj.remove(k);
        }
    }
    let calls=msg["tool_calls"].as_array().into_iter().flatten().map(|c|json!({"call_id":c["id"],"name":c["function"]["name"],"arguments":either(&c["function"]["arguments"],&json!("{}"))})).collect::<Vec<_>>();
    let content = &msg["content"];
    let text = if let Some(s) = content.as_str() {
        s.to_owned()
    } else {
        content
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| matches!(p["type"].as_str(), Some("text" | "output_text")))
            .map(|p| p["text"].as_str().unwrap_or(""))
            .collect::<String>()
    };
    Ok(json!({"kept":[msg],"calls":calls,"text":text}))
}
