//! Pure session configuration helpers; no file access, credentials or network.
#![forbid(unsafe_code)]
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn marker(v: &Value, k: &str) -> bool {
    v.as_object()
        .is_some_and(|m| m.len() == 1 && m.contains_key(k))
}
fn python_points(v: &Value) -> Option<Vec<u32>> {
    if marker(v, "$codepoints") {
        return v["$codepoints"]
            .as_array()?
            .iter()
            .map(|x| u32::try_from(x.as_u64()?).ok())
            .collect();
    }
    Some(
        char::decode_utf16(crate::js::string_units(v)?)
            .map(|r| r.map_or_else(|e| u32::from(e.unpaired_surrogate()), u32::from))
            .collect(),
    )
}
fn points_value(p: &[u32]) -> Value {
    if let Some(s) = p
        .iter()
        .map(|n| char::from_u32(*n))
        .collect::<Option<String>>()
    {
        json!(s)
    } else {
        json!({"$codepoints":p})
    }
}
fn py_whitespace(n: u32) -> bool {
    (0x1c..=0x1f).contains(&n) || char::from_u32(n).is_some_and(char::is_whitespace)
}
fn quoted_len(points: &[u32]) -> usize {
    2 + points
        .iter()
        .map(|&c| match c {
            0x22 | 0x5c => 2,
            0x20..=0x7e => 1,
            0x10000.. => 12,
            _ => 6,
        })
        .sum::<usize>()
}
fn py_printable(c: char) -> bool {
    use unicode_general_category::{GeneralCategory as G, get_general_category};
    c == ' '
        || !matches!(
            get_general_category(c),
            G::Control
                | G::Format
                | G::Surrogate
                | G::PrivateUse
                | G::Unassigned
                | G::SpaceSeparator
                | G::LineSeparator
                | G::ParagraphSeparator
        )
}
fn py_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c)
            }
            c if !py_printable(c) => {
                let n = c as u32;
                if n <= 0xff {
                    out.push_str(&format!("\\x{n:02x}"));
                } else if n <= 0xffff {
                    out.push_str(&format!("\\u{n:04x}"));
                } else {
                    out.push_str(&format!("\\U{n:08x}"));
                }
            }
            _ => out.push(c),
        }
    }
    out.push(q);
    out
}
pub fn fit_effort(
    effort: Value,
    efforts: Vec<String>,
    levels: Vec<String>,
    default: String,
) -> Result<Value, String> {
    if efforts.is_empty()
        || effort
            .as_str()
            .is_some_and(|s| efforts.iter().any(|e| e == s))
    {
        return Ok(effort);
    }
    let pos = |s: &str| {
        levels
            .iter()
            .position(|e| e == s)
            .ok_or_else(|| format!("ValueError: {} is not in list", py_repr(s)))
    };
    let at = effort
        .as_str()
        .and_then(|s| levels.iter().position(|e| e == s))
        .map_or_else(|| pos(&default), Ok)?;
    let choices = efforts
        .iter()
        .filter(|e| !matches!(e.as_str(), "none" | "persistent"))
        .map(|e| pos(e).map(|i| (i.abs_diff(at), std::cmp::Reverse(i), e)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(choices
        .into_iter()
        .min_by_key(|(d, i, _)| (*d, *i))
        .map_or_else(
            || {
                if efforts.iter().any(|e| e == "none") {
                    json!("none")
                } else {
                    effort
                }
            },
            |(_, _, e)| json!(e),
        ))
}
fn model_error(message: impl Into<String>) -> Result<Value, String> {
    Ok(json!({"error":message.into()}))
}
pub fn model_list(models: Value) -> Result<Value, String> {
    let Some(models) = models.as_array() else {
        return model_error("models is a list of model IDs.");
    };
    let mut seen = BTreeSet::new();
    let mut clean = Vec::new();
    let mut size = 2usize;
    for model in models {
        let Some(p) = python_points(model) else {
            return model_error("models is a list of model IDs.");
        };
        let start = p.iter().position(|&x| !py_whitespace(x)).unwrap_or(p.len());
        let end = p
            .iter()
            .rposition(|&x| !py_whitespace(x))
            .map_or(start, |i| i + 1);
        let p = &p[start..end];
        if p.is_empty() {
            continue;
        }
        if p.len() > 1000 {
            return model_error(format!(
                "Each model ID is 1-1000 characters (got {}).",
                p.len()
            ));
        }
        if p.iter().any(|&c| c < 32 || c == 127) {
            return model_error("Each model ID must be a single line without control characters.");
        }
        if seen.insert(p.to_vec()) {
            size += quoted_len(p) + if clean.is_empty() { 0 } else { 2 };
            clean.push(points_value(p));
        }
    }
    if clean.len() > 1000 {
        return model_error(format!(
            "models is a list of up to 1000 model IDs (got {}).",
            clean.len()
        ));
    }
    if size > 100_000 {
        return model_error(format!(
            "models is a list whose JSON is up to 100000 characters (got {size})."
        ));
    }
    Ok(json!({"models":clean}))
}
