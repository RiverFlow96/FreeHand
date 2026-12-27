//! Anthropic prompt-cache selection and copy-on-mark wire blocks.
#![forbid(unsafe_code)]
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn integers(v: &Value) -> Option<Vec<i64>> {
    v.as_array()?.iter().map(Value::as_i64).collect()
}
fn messages(v: &Value) -> Option<&Vec<Value>> {
    v.as_array().filter(|a| a.iter().all(Value::is_object))
}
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
fn cacheable(m: &Value) -> bool {
    if !matches!(m["role"].as_str(), Some("user" | "assistant")) {
        return false;
    }
    let Some(last) = m["content"]
        .as_array()
        .and_then(|a| a.last())
        .filter(|v| v.is_object())
    else {
        return false;
    };
    !matches!(
        last["type"].as_str(),
        Some("thinking" | "redacted_thinking")
    ) && !(last["type"] == "text" && !truth(&last["text"]))
        && last.get("cache_control").is_none()
}
pub fn cache_points(ends: Value, msgs: Value) -> Result<Vec<i64>, String> {
    let error = || "ValueError: cache ends must be signed integers and messages objects".to_owned();
    let ends = integers(&ends).ok_or_else(error)?;
    let msgs = messages(&msgs).ok_or_else(error)?;
    let used = msgs
        .iter()
        .filter_map(|m| m["content"].as_array())
        .flatten()
        .filter(|b| b.is_object() && b.get("cache_control").is_some())
        .count();
    let mut points = BTreeSet::new();
    let limit = 3usize.saturating_sub(used);
    let max = i64::try_from(msgs.len())
        .map_err(|_| error())?
        .saturating_sub(2);
    let unique = ends.into_iter().collect::<BTreeSet<_>>();
    for end in unique.into_iter().rev() {
        if points.len() >= limit {
            break;
        }
        let mut i = end.saturating_sub(1).min(max);
        while i >= 0 {
            let index = usize::try_from(i).map_err(|_| error())?;
            if msgs.get(index).is_some_and(cacheable) {
                points.insert(i);
                break;
            }
            i -= 1;
        }
    }
    Ok(points.into_iter().collect())
}
pub fn mark_cache_points(items: Value, points: Value) -> Result<Vec<Value>, String> {
    let error =
        || "ValueError: cache points must be signed integers and messages objects".to_owned();
    let mut out = messages(&items).ok_or_else(error)?.clone();
    let points = if points.is_null() {
        vec![]
    } else {
        integers(&points).ok_or_else(error)?
    };
    let n = i64::try_from(out.len()).map_err(|_| error())?;
    for i in points {
        let idx = if i < 0 { n.saturating_add(i) } else { i };
        let index = usize::try_from(idx)
            .map_err(|_| "ValueError: cache point index out of range".to_owned())?;
        let m = out
            .get_mut(index)
            .ok_or("ValueError: cache point index out of range")?;
        let last = m
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .and_then(|a| a.last_mut())
            .filter(|v| v.is_object())
            .ok_or("ValueError: cache point must select nonempty content ending in an object")?;
        last["cache_control"] = json!({"type":"ephemeral"});
    }
    Ok(out)
}
