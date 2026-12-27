//! Wire helpers copied from the reference protocol without I/O.
#![forbid(unsafe_code)]
use serde_json::Value;
pub fn sse_field(raw: Vec<u8>) -> Result<Vec<String>, String> {
    let decoded = String::from_utf8_lossy(&raw);
    let line = decoded.trim_end_matches(['\r', '\n']);
    if line.is_empty() {
        return Ok(vec!["blank".into(), String::new(), String::new()]);
    }
    if line.starts_with(':') {
        return Ok(vec!["comment".into(), String::new(), String::new()]);
    }
    let (field, value) = line.split_once(':').unwrap_or((line, ""));
    Ok(vec![
        "field".into(),
        field.into(),
        value.strip_prefix(' ').unwrap_or(value).into(),
    ])
}
fn field<'a>(data: &'a Value, key: &str) -> Option<&'a Value> {
    if data
        .as_object()
        .is_some_and(|o| o.len() == 1 && o.contains_key("$dict"))
    {
        return data["$dict"]
            .as_array()?
            .iter()
            .find(|p| p.get(0).and_then(Value::as_str) == Some(key))
            .and_then(|p| p.get(1));
    }
    data.get(key)
}
pub fn response_complete(data: Value) -> Result<bool, String> {
    Ok(data.is_object()
        && matches!(
            field(&data, "status").and_then(Value::as_str),
            Some("completed" | "incomplete")
        )
        && field(&data, "output").is_none_or(Value::is_array))
}
