//! Pure authentication decisions, containing no credentials or network activity.
#![forbid(unsafe_code)]
use serde_json::{Value, json};

const OFFICIAL: &str = "https://api.openai.com/v1";
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
fn object(v: &Value) -> Result<(), String> {
    if v.is_object() {
        Ok(())
    } else {
        Err("ValueError: policy input must be an object".into())
    }
}
fn strings(v: &Value, keys: &[&str]) -> Result<(), String> {
    if keys.iter().all(|k| v.get(*k).is_none_or(Value::is_string)) {
        Ok(())
    } else {
        Err("ValueError: routing fields must be strings".into())
    }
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
fn val<'a>(s: &'a Value, k: &str, default: &'a str) -> &'a str {
    s[k].as_str().filter(|v| !v.is_empty()).unwrap_or(default)
}
fn num(v: &Value) -> Result<f64, String> {
    v.as_f64()
        .filter(|x| x.is_finite() && x.abs() <= 2.0_f64.powi(53))
        .ok_or_else(|| "ValueError: expiry and clock must be numbers".into())
}
pub fn plan_signs(s: Value) -> Result<bool, String> {
    object(&s)?;
    strings(&s, &["provider", "mode", "base", "named_key"])?;
    if val(&s, "provider", "openai-responses") != "openai-responses" {
        return Ok(false);
    }
    let mode = val(&s, "mode", "auto");
    let official = val(&s, "base", OFFICIAL).trim_end_matches('/') == OFFICIAL;
    if truth(&s["explicit_account"]) {
        return Ok(mode == "chatgpt" && !truth(&s["gateway"]) && official);
    }
    if mode != "auto" {
        return Ok(mode == "chatgpt");
    }
    if !official {
        return Ok(false);
    }
    let env = val(&s, "named_key", "");
    if !env.is_empty() && env != "OPENAI_API_KEY" && truth(&s["custom_key_present"]) {
        return Ok(false);
    }
    Ok(truth(&s["has_login"]))
}
pub fn key_name(s: Value) -> Result<Option<String>, String> {
    object(&s)?;
    strings(&s, &["named", "base", "own", "default_key"])?;
    let named = val(&s, "named", "");
    if !named.is_empty() {
        return Ok(Some(named.to_owned()));
    }
    let own = val(&s, "own", "").trim_end_matches('/');
    Ok(
        if !own.is_empty() && val(&s, "base", own).trim_end_matches('/') == own {
            s["default_key"].as_str().map(str::to_owned)
        } else {
            None
        },
    )
}
pub fn refresh_decision(s: Value) -> Result<String, String> {
    object(&s)?;
    if !truth(&s["has_refresh"]) || (truth(&s["explicit"]) && !truth(&s["plan_usage"])) {
        return Ok("login".into());
    }
    let zero = json!(0);
    let expiry = num(s.get("expires_at").unwrap_or(&zero))?;
    let now = num(s.get("now").unwrap_or(&zero))?;
    if expiry - 300.0 > now
        && (!truth(&s["force"]) || (truth(&s["locked"]) && !truth(&s["same_access"])))
    {
        return Ok("reuse".into());
    }
    Ok("refresh".into())
}
pub fn terminal_refresh(code: Value) -> Result<bool, String> {
    Ok(matches!(
        code.as_str(),
        Some(
            "invalid_grant"
                | "invalid_refresh_token"
                | "token_expired"
                | "refresh_token_expired"
                | "refresh_token_invalidated"
                | "refresh_token_reused"
        )
    ))
}
pub fn token_metadata(s: Value) -> Result<Value, String> {
    object(&s)?;
    strings(&s, &["scope"])?;
    let empty = json!([]);
    let old = s
        .get("old_scopes")
        .unwrap_or(&empty)
        .as_array()
        .filter(|a| a.iter().all(Value::is_string))
        .ok_or("ValueError: previous scopes must be an array of strings")?;
    let zero = json!(0);
    let expires = num(s.get("expires_in").unwrap_or(&zero))?;
    let now = num(s.get("now").unwrap_or(&zero))?;
    let scope = val(&s, "scope", "")
        .split(|c: char| c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}'))
        .filter(|v| !v.is_empty())
        .map(|v| json!(v))
        .collect::<Vec<_>>();
    let scopes = if scope.is_empty() { old.clone() } else { scope };
    let usage = scopes.iter().any(|v| v == PLAN_SCOPE);
    Ok(json!({"scopes":scopes,"plan_usage":usage,"expires_at":now+expires}))
}
