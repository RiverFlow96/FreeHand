//! Remove only the generated leading context, retaining a closing tag in pasted text.
#![forbid(unsafe_code)]
use serde_json::{Value, json};
pub fn user_text(text: Value) -> Result<Value, String> {
    let points: Vec<u32> = match text.get("$codepoints").and_then(Value::as_array) {
        Some(a) => a
            .iter()
            .filter_map(|v| v.as_u64().and_then(|v| u32::try_from(v).ok()))
            .collect(),
        None => char::decode_utf16(
            crate::js::string_units(&text).ok_or("TypeError: text must be string")?,
        )
        .map(|c| c.map_or_else(|e| u32::from(e.unpaired_surrogate()), u32::from))
        .collect(),
    };
    let start_tag: Vec<_> = "<context>".chars().map(u32::from).collect();
    let end_tag: Vec<_> = "</context>".chars().map(u32::from).collect();
    let body = if points.starts_with(&start_tag) {
        points
            .windows(end_tag.len())
            .position(|w| w == end_tag)
            .map_or(&points[points.len()..], |i| &points[i + end_tag.len()..])
    } else {
        &points
    };
    let space =
        |x: u32| (0x1c..=0x1f).contains(&x) || char::from_u32(x).is_some_and(char::is_whitespace);
    let start = body.iter().position(|&x| !space(x)).unwrap_or(body.len());
    let end = body
        .iter()
        .rposition(|&x| !space(x))
        .map_or(start, |i| i + 1);
    let out = &body[start..end];
    Ok(out
        .iter()
        .map(|&x| char::from_u32(x))
        .collect::<Option<String>>()
        .map_or_else(|| json!({"$codepoints":out}), |s| json!(s)))
}
