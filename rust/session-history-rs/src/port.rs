//! Session history, title and journal parsing. No disk or network access.
#![forbid(unsafe_code)]
use serde_json::{Value, json};
fn one(v: &Value, key: &str) -> bool {
    v.as_object()
        .is_some_and(|m| m.len() == 1 && m.contains_key(key))
}
fn is_dict(v: &Value) -> bool {
    if one(v, "$dict") || one(v, "$object") {
        return true;
    }
    v.as_object().is_some_and(|m|m.len()!=1||!m.keys().next().is_some_and(|k|
        "$bytes $codepoints $complex $cycle $date $datetime $decimal $float $fraction $int $num $numpy $path $range $repr $set $time $timedelta $tuple $undefined $utf16 $uuid".split_ascii_whitespace().any(|x|x==k)))
}
fn get<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    if one(v, "$object") {
        return v["$object"].get(k);
    }
    if one(v, "$dict") {
        return v["$dict"]
            .as_array()?
            .iter()
            .find(|p| p.get(0).and_then(Value::as_str) == Some(k))
            .and_then(|p| p.get(1));
    }
    if is_dict(v) {
        return v.get(k);
    }
    None
}
fn points(v: &Value) -> Option<Vec<u32>> {
    if one(v, "$codepoints") {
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
fn string(p: &[u32]) -> Value {
    p.iter()
        .map(|&n| char::from_u32(n))
        .collect::<Option<String>>()
        .map_or_else(|| json!({"$codepoints":p}), |s| json!(s))
}
fn whitespace(x: u32) -> bool {
    (0x1c..=0x1f).contains(&x) || char::from_u32(x).is_some_and(char::is_whitespace)
}
fn splitline(x: u32) -> bool {
    matches!(x,10..=13|0x1c..=0x1e|0x85|0x2028|0x2029)
}
fn clip_points(p: &[u32], limit: i128) -> Value {
    let n = p.len() as i128;
    if n <= limit {
        return string(p);
    }
    let normalize=|i:i128,len:i128|if i<0{len.saturating_add(i).max(0)}else{i.min(len)} as usize;
    let mut cut = &p[..normalize(limit.saturating_sub(1), n)];
    let space = cut.iter().rposition(|&x| x == 32).map_or(-1, |i| i as i128);
    if space > limit.div_euclid(2) {
        cut = &cut[..normalize(space, cut.len() as i128)];
    }
    let end = cut
        .iter()
        .rposition(|&x| !matches!(x, 32 | 44 | 59 | 58 | 45))
        .map_or(0, |i| i + 1);
    let mut out = cut[..end].to_vec();
    out.push(0x2026);
    string(&out)
}
pub fn transcript_items(data: Value) -> Result<Vec<Value>, String> {
    let items = if is_dict(&data) {
        get(&data, "items").unwrap_or(&Value::Null)
    } else {
        &data
    };
    Ok(items.as_array().map_or_else(Vec::new, |items| {
        items.iter().filter(|it| is_dict(it)).cloned().collect()
    }))
}
pub fn clip_title(line: Value, limit: Value) -> Result<Value, String> {
    let p = points(&line).ok_or_else(|| "TypeError: line must be string".to_owned())?;
    let n = limit
        .as_i64()
        .map(i128::from)
        .or_else(|| limit.as_u64().map(i128::from))
        .or_else(|| limit.as_bool().map(i128::from))
        .or_else(|| {
            limit.get("$int").and_then(Value::as_str).map(|n| {
                n.parse::<i128>().unwrap_or(if n.starts_with('-') {
                    i128::MIN
                } else {
                    i128::MAX
                })
            })
        })
        .ok_or_else(|| "TypeError: limit must be integer".to_owned())?;
    Ok(clip_points(&p, n))
}
pub fn first_user_title(items: Value) -> Result<Value, String> {
    let Some(items) = items.as_array() else {
        return Ok(json!(""));
    };
    for item in items {
        if get(item, "role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let content = get(item, "content").unwrap_or(&Value::Null);
        let p = points(content).unwrap_or_else(|| {
            content.as_array().map_or_else(Vec::new, |parts| {
                parts
                    .iter()
                    .filter_map(|part| get(part, "text").and_then(points))
                    .flatten()
                    .collect()
            })
        });
        let delimiter = "</context>".chars().map(u32::from).collect::<Vec<_>>();
        let start = p
            .windows(delimiter.len())
            .rposition(|w| w == delimiter)
            .map_or(0, |i| i + delimiter.len());
        let p = &p[start..];
        let start = p.iter().position(|&x| !whitespace(x)).unwrap_or(p.len());
        let end = p
            .iter()
            .rposition(|&x| !whitespace(x))
            .map_or(start, |i| i + 1);
        let line = &p[start..end];
        let end = line
            .iter()
            .position(|&x| splitline(x))
            .unwrap_or(line.len());
        return Ok(clip_points(&line[..end], 80));
    }
    Ok(json!(""))
}
pub fn journal_prefix(data: Vec<u8>) -> Result<Vec<u8>, String> {
    Ok(data
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or_else(Vec::new, |i| data[..=i].to_vec()))
}
