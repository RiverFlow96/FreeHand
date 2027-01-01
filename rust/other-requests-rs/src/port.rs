//! Pure wire request functions. No network, files, credentials or subprocesses.
#![forbid(unsafe_code)]
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::LazyLock};

const ITEMS_ERROR: &str = "ValueError: request items and tools must be arrays of objects";
const OLD: &[&str] = &[
    "claude-haiku-4-5",
    "claude-sonnet-4-5",
    "claude-opus-4-5",
    "claude-opus-4-1",
    "claude-opus-4-0",
    "claude-sonnet-4-0",
    "claude-3",
];
const SYSTEM: &[&str] = &[
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-opus-4-8",
    "claude-sonnet-5-5",
    "claude-haiku-5-5",
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-fable-5",
    "claude-mythos",
];
const INTER_HOST: &[&str] = &[
    "deepseek.com",
    "moonshot.ai",
    "moonshot.cn",
    "kimi.ai",
    "kimi.com",
    "bigmodel.cn",
    "z.ai",
    "minimax.io",
    "minimax.cn",
    "minimaxi.com",
    "aliyuncs.com",
    "qwencloud.com",
];
const FILL_HOST: &[&str] = &[
    "deepseek.com",
    "moonshot.ai",
    "moonshot.cn",
    "kimi.ai",
    "kimi.com",
    "bigmodel.cn",
    "z.ai",
];
static INTER_MODEL: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:deepseek-(?:reasoner|r\d|v3\.2|v[4-9]|flash)|kimi-k[2-9]|glm-(?:4\.[5-9]|[5-9])|minimax-m[2-9]|qwen[3-9]|qwq)").ok()
});
static FILL_MODEL: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(?:deepseek-(?:reasoner|r\d|v[4-9])|kimi-k[2-9]|glm-)").ok());
static GLM: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^glm-(?:5\.[3-9]|[6-9])").ok());
static FUTURE_CLAUDE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^claude-(?:opus|sonnet|haiku|fable)-(?:[6-9]|\d{2,})").ok());
fn matches_regex(r: &Option<Regex>, s: &str) -> bool {
    r.as_ref().is_some_and(|r| r.is_match(s))
}
fn starts(s: &str, choices: &[&str]) -> bool {
    choices.iter().any(|p| s.starts_with(p))
}
fn ends(s: &str, choices: &[&str]) -> bool {
    choices.iter().any(|p| s.ends_with(p))
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(x) => *x,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
fn at<'a>(v: &'a Value, k: &str, fallback: &'a Value) -> &'a Value {
    v.get(k).unwrap_or(fallback)
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
fn array(v: &Value) -> Result<&Vec<Value>, String> {
    v.as_array()
        .filter(|a| a.iter().all(Value::is_object))
        .ok_or_else(|| ITEMS_ERROR.into())
}
fn spec(v: &Value) -> Result<(), String> {
    if !v.is_object() {
        return Err("ValueError: request spec must be an object".into());
    }
    let empty = json!([]);
    array(at(v, "items", &empty))?;
    let tools = array(at(v, "tools", &empty))?;
    for key in ["model", "original_model", "host", "raw", "slug"] {
        if v.get(key).is_some_and(|x| !x.is_string()) {
            return Err("ValueError: model and routing fields must be strings".into());
        }
    }
    if tools.iter().any(|t| {
        ["name", "description", "parameters"]
            .iter()
            .any(|k| t.get(*k).is_none())
    }) {
        return Err("ValueError: invalid tool spec".into());
    }
    Ok(())
}
fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => {
            let quote = if s.contains('\'') && !s.contains('"') {
                '"'
            } else {
                '\''
            };
            let mut out = quote.to_string();
            for c in s.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c == quote => {
                        out.push('\\');
                        out.push(c);
                    }
                    c if c.is_control() => out.push_str(&format!("\\x{:02x}", u32::from(c))),
                    c => out.push(c),
                }
            }
            out.push(quote);
            out
        }
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", py_repr(&json!(k)), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Number(n) => n.to_string(),
    }
}
fn py_str(v: &Value) -> String {
    v.as_str().map(str::to_owned).unwrap_or_else(|| py_repr(v))
}
fn py_or_empty(v: &Value) -> String {
    if truth(v) { py_str(v) } else { String::new() }
}
fn effort_value(v: &Value, host: &str, slug: &str) -> Value {
    if !truth(v) {
        return json!({});
    }
    let eff = py_str(v);
    let off = matches!(eff.as_str(), "none" | "off");
    let reasoning = || json!({"reasoning_effort":eff});
    let thinking = |kind: &str| json!({"thinking":{"type":kind}});
    let toggle = || thinking(if off { "disabled" } else { "enabled" });
    if host.contains("openrouter.ai") {
        return json!({"reasoning":{"effort":if off{"none"}else{&eff}}});
    }
    if host.ends_with(".mistral.ai") && slug.starts_with("deepseek-v4") {
        return json!({"reasoning_effort":if off{"none"}else{&eff}});
    }
    if domain_matches(host, "deepseek.com")
        || starts(slug, &["deepseek-reasoner", "deepseek-v3.2", "deepseek-v4"])
    {
        if off {
            return thinking("disabled");
        }
        return if starts(slug, &["deepseek-v4", "deepseek-flash"]) {
            json!({"thinking":{"type":"enabled"},"reasoning_effort":eff})
        } else {
            thinking("enabled")
        };
    }
    if ends(host, &["moonshot.ai", "moonshot.cn", "kimi.ai", "kimi.com"])
        || starts(slug, &["kimi-k2", "kimi-k3"])
    {
        if slug.starts_with("kimi-k3") {
            return if off { json!({}) } else { reasoning() };
        }
        if slug.starts_with("kimi-k2.7") {
            return thinking("enabled");
        }
        return if starts(slug, &["kimi-k2.5", "kimi-k2.6"]) {
            toggle()
        } else {
            json!({})
        };
    }
    if ends(host, &["bigmodel.cn", "z.ai"])
        || starts(slug, &["glm-4.5", "glm-4.6", "glm-4.7", "glm-5"])
    {
        if matches_regex(&GLM, slug) {
            return if off {
                thinking("enabled")
            } else {
                json!({"thinking":{"type":"enabled"},"reasoning_effort":eff})
            };
        }
        if slug.starts_with("glm-5.2") && !off {
            return json!({"thinking":{"type":"enabled"},"reasoning_effort":eff});
        }
        return toggle();
    }
    if slug == "minimax-m4"
        && matches!(
            host,
            "api.minimax.io" | "api.minimax.cn" | "api.minimaxi.com"
        )
    {
        return if matches!(eff.as_str(), "low" | "medium" | "high" | "xhigh" | "max") {
            reasoning()
        } else {
            json!({})
        };
    }
    if ends(host, &["minimax.io", "minimax.cn", "minimaxi.com"])
        || starts(slug, &["minimax-m2", "minimax-m3"])
    {
        if slug.starts_with("minimax-m3.1") {
            return if off { json!({}) } else { reasoning() };
        }
        return if slug.starts_with("minimax-m3") {
            thinking(if off { "disabled" } else { "adaptive" })
        } else {
            json!({})
        };
    }
    if ends(host, &["aliyuncs.com", "qwencloud.com"]) {
        if off {
            return json!({"enable_thinking":false});
        }
        return if starts(slug, &["qwen3.8", "qwen4"]) {
            json!({"enable_thinking":true,"reasoning_effort":eff})
        } else {
            json!({"enable_thinking":true})
        };
    }
    if host.ends_with("mistral.ai")
        || starts(
            slug,
            &["mistral-large-4", "mistral-medium-26", "mistral-medium-3"],
        )
    {
        if slug.starts_with("mistral-large-4") {
            return if off { json!({}) } else { reasoning() };
        }
        if starts(slug, &["mistral-medium-26", "mistral-medium-3"]) {
            return json!({"reasoning_effort":if off{"none"}else{&eff}});
        }
        return json!({});
    }
    if domain_matches(host, "groq.com") && starts(slug, &["gpt-oss", "qwen3"]) {
        if off {
            return if slug.starts_with("qwen3") {
                json!({"reasoning_effort":"none"})
            } else {
                json!({})
            };
        }
        return reasoning();
    }
    if domain_matches(host, "generativelanguage.googleapis.com")
        || starts(
            slug,
            &[
                "gemini-2.5",
                "gemini-3",
                "gemini-4",
                "o1",
                "o3",
                "o4",
                "gpt-5",
                "gpt-6",
                "grok-3-mini",
                "grok-4",
                "qwen3",
                "qwen4",
            ],
        )
    {
        return if off && domain_matches(host, "generativelanguage.googleapis.com") {
            json!({})
        } else {
            reasoning()
        };
    }
    json!({})
}
fn reasoning_flags(setting: &Value, host: &str, slug: &str, details: bool) -> (bool, bool) {
    let inter = ends(host, INTER_HOST) || matches_regex(&INTER_MODEL, slug) || details;
    let fill = ends(host, FILL_HOST) || matches_regex(&FILL_MODEL, slug);
    if setting == &json!(true)
        || setting.as_f64() == Some(1.0)
        || matches!(setting.as_str(), Some("on" | "true" | "always"))
    {
        return (true, fill);
    }
    if setting == &json!(false)
        || setting.as_f64() == Some(0.0)
        || matches!(setting.as_str(), Some("off" | "false" | "never"))
    {
        return (false, false);
    }
    (inter || host.contains("openrouter.ai"), fill)
}
fn mistral_id(raw: &Value, map: &mut HashMap<String, String>) -> String {
    let s = py_or_empty(raw);
    if let Some(old) = map.get(&s) {
        return old.clone();
    }
    let clean = s
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>();
    let digest = format!("{:x}", Sha256::digest(s.as_bytes()));
    let mut cand = format!("{clean}{digest}")
        .chars()
        .take(9)
        .collect::<String>();
    while map.values().any(|x| x == &cand) {
        cand = format!("{:x}", Sha256::digest(format!("{cand}x").as_bytes()))
            .chars()
            .take(9)
            .collect();
    }
    map.insert(s, cand.clone());
    cand
}
fn valid_image(v: &Value) -> bool {
    v.is_object()
        && match text(v, "type") {
            "url" => v["url"].as_str().is_some_and(|x| !x.is_empty()),
            "base64" => {
                matches!(
                    text(v, "media_type"),
                    "image/png" | "image/jpeg" | "image/gif" | "image/webp"
                ) && v["data"].as_str().is_some_and(|x| !x.is_empty())
            }
            _ => false,
        }
}
fn cache_copy(block: &Value, mut out: Value) -> Value {
    if let Some(c) = block.get("cache_control") {
        out["cache_control"] = c.clone();
    }
    out
}
fn normalize_part(b: &Value) -> Value {
    if !b.is_object() {
        return b.clone();
    }
    let kind = text(b, "type");
    if matches!(kind, "input_text" | "output_text") && b["text"].is_string() {
        return cache_copy(b, json!({"type":"text","text":b["text"]}));
    }
    if !matches!(kind, "image_url" | "input_image" | "image") {
        return b.clone();
    }
    let mut raw = b["image_url"].clone();
    if kind == "image_url" && raw.is_object() && raw["url"].as_str().is_some_and(|s| !s.is_empty())
    {
        return b.clone();
    }
    let mut detail = b["detail"].clone();
    if kind == "image" {
        let src = &b["source"];
        raw = Value::Null;
        if valid_image(src) {
            raw = if src["type"] == "url" {
                src["url"].clone()
            } else {
                json!(format!(
                    "data:{};base64,{}",
                    text(src, "media_type"),
                    text(src, "data")
                ))
            };
        }
    }
    while raw.is_object() {
        if let Some(d) = raw.get("detail") {
            detail = d.clone();
        }
        if raw["url"].as_str().is_some_and(|s| !s.is_empty()) {
            raw = raw["url"].clone();
            break;
        }
        raw = raw["image_url"].clone();
    }
    if raw.as_str().is_some_and(|s| !s.is_empty()) {
        let mut url = json!({"url":raw});
        if matches!(detail.as_str(), Some("auto" | "low" | "high")) {
            url["detail"] = detail;
        }
        return cache_copy(b, json!({"type":"image_url","image_url":url}));
    }
    cache_copy(
        b,
        json!({"type":"text","text":"[harness] image not sent: missing or invalid image URL or source."}),
    )
}
fn normalize(m: &Value) -> Value {
    let mut out = m.clone();
    if let Some(parts) = m["content"].as_array() {
        out["content"] = json!(parts.iter().map(normalize_part).collect::<Vec<_>>());
    }
    out
}
fn plain(v: &Value) -> Result<String, String> {
    if let Some(s) = v.as_str() {
        return Ok(s.to_owned());
    }
    if let Some(a) = v.as_array() {
        return Ok(a
            .iter()
            .filter(|p| {
                p.is_object() && matches!(text(p, "type"), "text" | "input_text" | "output_text")
            })
            .map(|p| py_or_empty(&p["text"]))
            .collect());
    }
    if !truth(v) || v.is_object() {
        return Ok(String::new());
    }
    Err(format!(
        "TypeError: '{}' object is not iterable",
        if v.is_boolean() {
            "bool"
        } else if v.is_f64() {
            "float"
        } else {
            "int"
        }
    ))
}
fn mark_cache(messages: &mut [Value]) {
    let len = messages.len();
    let targets = if len > 1 { vec![0, len - 1] } else { vec![0] };
    for idx in targets {
        if let Some(m) = messages.get_mut(idx) {
            if m["content"].as_str().is_some_and(|s| !s.is_empty()) {
                m["content"] = json!([{"type":"text","text":m["content"],"cache_control":{"type":"ephemeral"}}]);
            } else if let Some(block) = m
                .get_mut("content")
                .and_then(Value::as_array_mut)
                .and_then(|x| x.last_mut())
                .filter(|x| x.is_object() && x.get("cache_control").is_none())
            {
                block["cache_control"] = json!({"type":"ephemeral"});
            }
        }
    }
}
pub fn build_chat_request(s: Value) -> Result<Value, String> {
    spec(&s)?;
    let empty = json!([]);
    let obj = json!({});
    let blank = json!("");
    let on = json!(true);
    let items = array(at(&s, "items", &empty))?;
    let specs = array(at(&s, "tools", &empty))?;
    let extra = at(&s, "extra", &obj)
        .as_object()
        .ok_or("ValueError: extra must be an object")?;
    let (host, raw, slug) = (text(&s, "host"), text(&s, "raw"), text(&s, "slug"));
    let details = truth(&s["history_reasoning_details"])
        || items.iter().any(|i| truth(&i["reasoning_details"]));
    let (send, fill) = reasoning_flags(
        at(&s, "send_reasoning", &json!("auto")),
        host,
        slug,
        details,
    );
    let mistral = host.ends_with("mistral.ai")
        || starts(
            slug,
            &["mistral", "codestral", "devstral", "ministral", "pixtral"],
        );
    let mut map = HashMap::new();
    let mut messages = vec![json!({"role":"system","content":at(&s,"prompt",&blank)})];
    for it in items.iter().map(normalize) {
        let role = text(&it, "role");
        if role == "assistant" {
            let mut m = it.clone();
            if !send && let Some(o) = m.as_object_mut() {
                for k in ["reasoning_content", "reasoning", "reasoning_details"] {
                    o.shift_remove(k);
                }
            }
            let reasoning = ["reasoning_content", "reasoning", "reasoning_details"]
                .iter()
                .any(|k| truth(&m[*k]));
            if !(truth(&m["content"]) || truth(&m["tool_calls"]) || send && reasoning) {
                continue;
            }
            if m["content"].is_null() {
                m["content"] = json!("");
            }
            if send && fill && truth(&m["tool_calls"]) && m.get("reasoning_content").is_none() {
                m["reasoning_content"] = json!(py_or_empty(&m["reasoning"]));
            }
            if mistral && truth(&m["tool_calls"]) {
                let calls =
                    array(&m["tool_calls"]).map_err(|_| "ValueError: invalid tool calls")?;
                m["tool_calls"] = json!(
                    calls
                        .iter()
                        .map(|c| {
                            let mut c = c.clone();
                            c["id"] = json!(mistral_id(&c["id"], &mut map));
                            c
                        })
                        .collect::<Vec<_>>()
                );
            }
            messages.push(m);
        } else if role == "tool" && mistral {
            let mut m = it.clone();
            m["tool_call_id"] = json!(mistral_id(&it["tool_call_id"], &mut map));
            messages.push(m);
        } else {
            if mistral && role == "user" && messages.last().is_some_and(|m| m["role"] == "tool") {
                messages.push(json!({"role":"assistant","content":"Done."}));
            }
            let mut m = it.clone();
            if role == "tool" {
                m["content"] = json!(plain(&m["content"])?);
            }
            messages.push(m);
        }
    }
    if host.contains("openrouter.ai") && (raw.contains("anthropic/") || slug.starts_with("claude-"))
    {
        mark_cache(&mut messages);
    }
    let stream = truth(at(&s, "stream", &on));
    let tools=specs.iter().map(|t|json!({"type":"function","function":{"name":t["name"],"description":t["description"],"parameters":t["parameters"]}})).collect::<Vec<_>>();
    let mut body =
        json!({"model":at(&s,"model",&blank),"messages":messages,"tools":tools,"stream":stream});
    if stream && !truth(&s["no_stream_options"]) {
        body["stream_options"] = json!({"include_usage":true});
    }
    if !s["max_output_tokens"].is_null() {
        let key = if starts(slug, &["o1", "o3", "o4", "gpt-5", "gpt-6"]) {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        body[key] = s["max_output_tokens"].clone();
    }
    if let Some(fields) = effort_value(&s["effort"], host, slug).as_object() {
        for (k, v) in fields {
            body[k] = v.clone();
        }
    }
    for (k, v) in extra {
        body[k] = v.clone();
    }
    Ok(body)
}
fn only_results(m: &Value) -> bool {
    m["role"] == "user"
        && m["content"].as_array().is_some_and(|a| {
            !a.is_empty()
                && a.iter()
                    .all(|b| b.is_object() && b["type"] == "tool_result")
        })
}
pub fn anthropic_history(items: Value) -> Result<Vec<Value>, String> {
    let items = array(&items)?;
    let mut out: Vec<Value> = Vec::new();
    for it in items {
        let mut m = it.clone();
        if let Some(parts) = it["content"].as_array() {
            let kept = parts
                .iter()
                .filter(|p| {
                    !p.is_object()
                        || match text(p, "type") {
                            "thinking" => truth(&p["signature"]),
                            "redacted_thinking" => truth(&p["data"]),
                            "text" => truth(&p["text"]),
                            _ => true,
                        }
                })
                .cloned()
                .collect::<Vec<_>>();
            if kept.is_empty() {
                continue;
            }
            if kept.len() != parts.len() {
                m["content"] = json!(kept);
            }
        } else if !truth(&it["content"]) {
            continue;
        }
        if only_results(&m) && out.last().is_some_and(only_results) {
            if let Some(last) = out.last_mut().and_then(|x| x["content"].as_array_mut())
                && let Some(parts) = m["content"].as_array()
            {
                last.extend(parts.iter().cloned());
            }
        } else {
            out.push(m);
        }
    }
    Ok(out)
}
fn claude(model: &str) -> &str {
    model.find("claude-").map_or(model, |i| &model[i..])
}
pub fn build_anthropic_request(s: Value) -> Result<Value, String> {
    spec(&s)?;
    let blank = json!("");
    let empty = json!([]);
    let on = json!(true);
    let model = text(&s, "model");
    let requested = s
        .get("original_model")
        .and_then(Value::as_str)
        .unwrap_or(model);
    let old = starts(claude(requested), OLD);
    let max = if s["max_output_tokens"].is_null() {
        json!(if old { 64000 } else { 128000 })
    } else {
        s["max_output_tokens"].clone()
    };
    let items = array(at(&s, "items", &empty))?;
    let cname = claude(requested).to_lowercase();
    let system = starts(&cname, SYSTEM) || matches_regex(&FUTURE_CLAUDE, &cname);
    let messages = items
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let mut out = m.clone();
            if m["role"] == "system"
                && !(system && (i + 1 == items.len() || items[i + 1]["role"] == "assistant"))
            {
                out["role"] = json!("user");
            }
            out
        })
        .collect::<Vec<_>>();
    let tools=array(at(&s,"tools",&empty))?.iter().map(|t|json!({"name":t["name"],"description":t["description"],"input_schema":t["parameters"],"eager_input_streaming":true})).collect::<Vec<_>>();
    let mut params = json!({"model":model,"max_tokens":max,"system":at(&s,"prompt",&blank),"messages":messages,"tools":tools,"cache_control":{"type":"ephemeral"}});
    let effort = if truth(&s["effort"]) {
        py_str(&s["effort"])
    } else {
        "medium".to_owned()
    };
    if !old && matches!(effort.as_str(), "none" | "off") {
        params["thinking"] = json!({"type":"disabled"});
    } else if !old {
        params["thinking"] = json!({"type":"adaptive"});
        if truth(&s["summary"]) {
            params["thinking"]["display"] = json!("summarized");
        }
        params["output_config"] = json!({"effort":effort});
    }
    if !truth(at(&s, "parallel_tool_calls", &on)) {
        params["tool_choice"] = json!({"type":"auto","disable_parallel_tool_use":true});
    }
    Ok(params)
}

fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|prefix| prefix.ends_with('.'))
}

#[cfg(test)]
mod domain_tests {
    use super::*;

    #[test]
    fn effort_fields_require_complete_provider_domains() {
        for (domain, model, expected) in [
            ("deepseek.com", "custom", json!({"thinking":{"type":"enabled"}})),
            ("groq.com", "gpt-oss", json!({"reasoning_effort":"high"})),
            ("generativelanguage.googleapis.com", "custom", json!({"reasoning_effort":"high"})),
        ] {
            for host in [domain.to_string(), format!("api.{domain}")] {
                assert_eq!(effort_value(&json!("high"), &host, model), expected);
            }
            for host in [format!("other{domain}"), format!("{domain}.example")] {
                assert_eq!(effort_value(&json!("high"), &host, model), json!({}));
            }
        }
    }
}
