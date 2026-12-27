//! Pure validation and stable snapshot SHA-256 hashing.
#![forbid(unsafe_code)]
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fmt::Write;

pub fn validate_query(
    scope: Value,
    raw_limit: String,
    expected: Option<String>,
) -> Result<Value, String> {
    if !matches!(scope.as_str(), Some("all" | "current")) {
        return Ok(json!({"error":"Invalid history scope."}));
    }
    if !(1..=4).contains(&raw_limit.len()) || !raw_limit.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(json!({"error":"Invalid commit graph limit."}));
    }
    let limit = raw_limit
        .parse::<u16>()
        .map_err(|_| "ValueError: invalid limit".to_string())?;
    if !(1..=1000).contains(&limit) {
        return Ok(json!({"error":"Commit graph limit must be between 1 and 1000."}));
    }
    if expected.is_some_and(|o| {
        o.len() != 64
            || !o
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    }) {
        return Ok(json!({"error":"Invalid graph snapshot."}));
    }
    Ok(json!({"limit":limit}))
}

// Python json.dumps defaults to ensure_ascii=True. This intentionally preserves
// escapes and separators byte-for-byte, rather than switching to canonical JSON.
fn push_python_string(out: &mut String, s: &str) -> Result<(), String> {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ' '..='~' => out.push(c),
            _ => {
                let mut buf = [0u16; 2];
                for &mut v in c.encode_utf16(&mut buf) {
                    write!(out, "\\u{v:04x}").map_err(|e| e.to_string())?;
                }
            }
        }
    }
    out.push('"');
    Ok(())
}
pub fn state_fingerprint(
    root: Value,
    scope: String,
    head: String,
    branch: String,
    refs: String,
    shallow: bool,
    boundary: Vec<u8>,
) -> Result<String, String> {
    let mut payload = String::new();
    payload.push('[');
    // The original accepts paths encoded with surrogateescape on Unix.
    // Preserve lone UTF-16 units rather than losing them through Rust String.
    if let Some(s) = root.as_str() {
        push_python_string(&mut payload, s)?;
    } else if let Some(units) = root
        .get("$utf16")
        .or_else(|| root.get("$codepoints"))
        .and_then(Value::as_array)
    {
        payload.push('"');
        for unit in units {
            let cp = unit
                .as_u64()
                .and_then(|u| u32::try_from(u).ok())
                .ok_or_else(|| "ValueError: invalid path code point".to_owned())?;
            if (0xd800..=0xdfff).contains(&cp) {
                write!(&mut payload, "\\u{cp:04x}").map_err(|e| e.to_string())?;
            } else {
                let c = char::from_u32(cp)
                    .ok_or_else(|| "ValueError: invalid path code point".to_owned())?;
                let mut escaped = String::new();
                push_python_string(&mut escaped, &c.to_string())?;
                payload.push_str(&escaped[1..escaped.len() - 1]);
            }
        }
        payload.push('"');
    } else {
        return Err("TypeError: root must be a path string".into());
    }
    for s in [scope, head, branch, refs].iter() {
        payload.push_str(", ");
        push_python_string(&mut payload, s)?;
    }
    payload.push_str(if shallow { ", true]" } else { ", false]" });
    let mut hasher = Sha256::new();
    hasher.update(payload.as_bytes());
    hasher.update(boundary);
    Ok(format!("{:x}", hasher.finalize()))
}
