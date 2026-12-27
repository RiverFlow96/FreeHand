//! Pure quota normalization; no process, credentials or network calls.
#![forbid(unsafe_code)]
use serde_json::{Value, json};

const SCALARS: &str = "$int $num $float $tuple $set $bytes $utf16 $codepoints $repr $complex $range $undefined $cycle $date $datetime $time $timedelta $decimal $fraction $path $uuid";
fn dict(v: &Value) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() != 1 || !o.keys().any(|k| SCALARS.split(' ').any(|m| m == k)))
}
fn numeric(v: Option<&Value>) -> Result<Option<f64>, String> {
    let v = v.unwrap_or(&Value::Null);
    if let Some(x) = crate::js::as_number(v) {
        return Ok(x.is_finite().then_some(x));
    }
    let Some(s) = v
        .get("$int")
        .and_then(Value::as_str)
        .filter(|_| v.as_object().is_some_and(|o| o.len() == 1))
    else {
        return Ok(None);
    };
    let x = s.parse::<f64>().unwrap_or(f64::INFINITY);
    x.is_finite()
        .then_some(Some(x))
        .ok_or("OverflowError: int too large to convert to float".into())
}
fn integer(v: &Value, x: f64) -> Value {
    if v.is_i64() || v.is_u64() || v.get("$int").is_some() {
        return v.clone();
    }
    let x = x.trunc();
    if x < 2.0_f64.powi(53) {
        json!(x as i64)
    } else {
        json!({"$int":format!("{x:.0}")})
    }
}
pub fn windows(snapshot: Value) -> Result<Vec<Value>, String> {
    if !dict(&snapshot) {
        return Err("ValueError: quota snapshot must be an object".into());
    }
    let mut result = Vec::new();
    for key in ["primary", "secondary"] {
        let Some(w) = snapshot.get(key).filter(|v| dict(v)) else {
            continue;
        };
        let Some(used) = numeric(w.get("usedPercent"))? else {
            continue;
        };
        let used = if used <= 0.0 { 0.0 } else { used.min(100.0) };
        let minutes = w.get("windowDurationMins");
        let mins = numeric(minutes)?
            .filter(|n| *n > 0.0)
            .map_or(Value::Null, |n| integer(minutes.unwrap_or(&Value::Null), n));
        let reset = numeric(w.get("resetsAt"))?
            .filter(|n| *n > 0.0)
            .map_or(Value::Null, |n| json!(n));
        result.push(json!({"id":key,"used_percent":used,"minutes":mins,"resets_at":reset}));
    }
    Ok(result)
}
pub fn account_match(expected: String, actual: String, explicit: bool) -> Result<String, String> {
    Ok(match (
        expected.is_empty() || actual.is_empty(),
        expected == actual,
        explicit,
    ) {
        (false, true, _) => "email",
        (false, false, _) => "different",
        (true, _, true) => "unverified",
        _ => "unknown",
    }
    .into())
}
