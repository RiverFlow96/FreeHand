//! Match unanswered call IDs preserving order and duplicates.
#![forbid(unsafe_code)]
use serde_json::Value;
use std::collections::HashSet;
pub fn unanswered_ids(calls: Value, answered: Value) -> Result<Vec<Value>, String> {
    let (Some(calls), Some(answered)) = (calls.as_array(), answered.as_array()) else {
        return Err("ValueError: call ID lists required".into());
    };
    let key = |v: &Value| {
        if v.is_null() {
            Ok(None)
        } else {
            crate::js::string_units(v)
                .map(Some)
                .ok_or_else(|| "ValueError: call IDs must be strings or null".to_owned())
        }
    };
    let have = answered
        .iter()
        .map(key)
        .collect::<Result<HashSet<_>, _>>()?;
    let keys = calls.iter().map(key).collect::<Result<Vec<_>, _>>()?;
    Ok(calls
        .iter()
        .cloned()
        .zip(keys)
        .filter_map(|(v, k)| (!have.contains(&k)).then_some(v))
        .collect())
}
