//! The Rust port of `src/freehand/runtime/websocket_policy.py`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `upgrade_action` (`src/freehand/runtime/websocket_policy.py:4`).
pub fn upgrade_action(status: serde_json::Value) -> Result<String, String> {
    let status = status.as_i64().unwrap_or_else(|| {
        if status.as_u64().is_some() || status["$int"].as_str().is_some_and(|s| !s.starts_with('-'))
        {
            i64::MAX
        } else {
            i64::MIN
        }
    });
    Ok(match status {
        101 => "upgrade",
        401 | 429 | 300..=399 | 500.. => "http_error",
        _ => "fallback",
    }
    .into())
}
