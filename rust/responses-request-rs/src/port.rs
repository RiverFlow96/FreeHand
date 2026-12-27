//! JSON Responses request construction, independent of transport or credentials.
#![forbid(unsafe_code)]
use serde_json::{Value, json};

fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
fn default<'a>(spec: &'a Value, key: &str, fallback: &'a Value) -> &'a Value {
    spec.get(key).unwrap_or(fallback)
}
pub fn build_response_request(spec: Value) -> Result<Value, String> {
    if !spec.is_object() {
        return Err("ValueError: request spec must be an object".into());
    }
    let empty = json!([]);
    let items = default(&spec, "items", &empty);
    let tools = default(&spec, "tools", &empty);
    let err = || "ValueError: request items and tools must be arrays of objects".to_owned();
    let items = items
        .as_array()
        .filter(|a| a.iter().all(Value::is_object))
        .ok_or_else(err)?;
    let tools = tools
        .as_array()
        .filter(|a| a.iter().all(Value::is_object))
        .ok_or_else(err)?;
    let medium = json!("medium");
    let effort = if truth(&spec["effort"]) {
        &spec["effort"]
    } else {
        &medium
    };
    let persistent = effort == "persistent";
    let mut wire = Vec::new();
    for it in items {
        let kind = it["type"].as_str().unwrap_or("");
        if kind == "reasoning" && !truth(&it["encrypted_content"]) {
            continue;
        }
        if !persistent
            && matches!(
                kind,
                "reasoning_deadline" | "current_time_reminder" | "clock_call" | "clock_call_output"
            )
        {
            continue;
        }
        let mut item = it.clone();
        if matches!(kind, "message" | "reasoning" | "function_call")
            && let Some(object) = item.as_object_mut()
        {
            object.shift_remove("id");
        }
        wire.push(item);
    }
    let plan = truth(&spec["plan"]);
    let on = json!(true);
    let blank = json!("");
    let mut body = json!({
        "model": default(&spec,"model",&blank),
        "instructions": default(&spec,"prompt",&blank),
        "input": wire,
        "tools": tools,
        "parallel_tool_calls": truth(default(&spec,"parallel_tool_calls",&on)),
        "reasoning": {"effort":effort},
        "store":false,
        "include":["reasoning.encrypted_content"],
        "stream": truth(default(&spec,"stream",&on)) || plan
    });
    if persistent {
        if truth(&spec["compacting"]) {
            if let Some(object) = body.as_object_mut() {
                object.shift_remove("reasoning");
            }
        } else {
            body["reasoning"] = json!({"experimental":{"persistent":{"deadline":"24h"}}});
            let mut with_clock = tools.clone();
            with_clock.push(json!({"type":"clock"}));
            body["tools"] = json!(with_clock);
        }
    }
    if !spec["service_tier"].is_null() {
        body["service_tier"] = spec["service_tier"].clone();
    }
    if truth(&spec["summary"]) && body.get("reasoning").is_some() {
        body["reasoning"]["summary"] = spec["summary"].clone();
    }
    if truth(default(&spec, "cache_enabled", &on)) {
        body["prompt_cache_key"] = spec["session_id"].clone();
    }
    if !spec["max_output_tokens"].is_null() && !plan {
        body["max_output_tokens"] = spec["max_output_tokens"].clone();
    }
    Ok(body)
}
pub fn deployment_name(name: String, accounts: Value) -> Result<String, String> {
    let error = || "ValueError: accounts must be ordered pairs".to_owned();
    let routes = accounts.as_array().ok_or_else(error)?;
    for pair in routes {
        if !pair
            .as_array()
            .is_some_and(|a| a.len() == 2 && a.iter().all(Value::is_string))
        {
            return Err(error());
        }
    }
    for pair in routes {
        let prefix = pair[0].as_str().ok_or_else(error)?;
        let account = pair[1].as_str().ok_or_else(error)?;
        if !prefix.is_empty()
            && !account.is_empty()
            && let Some(suffix) = name.strip_prefix(prefix)
            && !suffix.is_empty()
        {
            return Ok(format!(
                "{}/{}@{}",
                prefix.trim_end_matches('-'),
                suffix,
                account
            ));
        }
    }
    Ok(name)
}
