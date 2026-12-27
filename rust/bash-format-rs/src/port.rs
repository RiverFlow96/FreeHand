//! Unicode-scalar truncation matches Python character indexing.
#![forbid(unsafe_code)]
pub fn truncate_middle(
    text: String,
    limit: serde_json::Value,
    full_path: Option<String>,
) -> Result<String, String> {
    let limit = limit
        .as_i64()
        .or_else(|| limit.as_bool().map(i64::from))
        .or_else(|| limit.as_u64().map(|n| i64::try_from(n).unwrap_or(i64::MAX)))
        .or_else(|| {
            limit
                .get("$int")
                .and_then(serde_json::Value::as_str)
                .map(|s| {
                    s.parse::<i64>().unwrap_or(if s.starts_with('-') {
                        i64::MIN
                    } else {
                        i64::MAX
                    })
                })
        })
        .ok_or("TypeError: limit must be integer")?;
    let n = text.chars().count();
    if limit <= 0 || n <= limit as usize {
        return Ok(text);
    }
    let limit = limit as usize;
    let head = limit / 2;
    let tail = limit - head;
    let where_ = full_path
        .filter(|s| !s.is_empty())
        .map_or(String::new(), |s| format!("; full output: {s}"));
    let first: String = text.chars().take(head).collect();
    let last: String = text.chars().skip(n - tail).collect();
    Ok(format!(
        "{first}\n…[{} chars truncated{where_}]…\n{last}",
        n - limit
    ))
}
