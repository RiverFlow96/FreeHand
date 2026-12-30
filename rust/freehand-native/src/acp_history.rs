//! Read-only projection of verified native bound history, not the clipped UI timeline.
use crate::{agent_fixture, provider::Protocol};
use serde_json::{Value, json};
use std::io;

fn bad() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid or unsupported ACP history",
    )
}

#[derive(Default, PartialEq)]
struct Turn {
    user: String,
    // Each tool result separates two ordered assistant-text segments.
    assistant: Vec<String>,
    calls: Vec<(Value, Value)>,
    results: Vec<Value>,
}

impl Turn {
    fn append_text(&mut self, text: &str) {
        while self.assistant.len() <= self.results.len() {
            self.assistant.push(String::new());
        }
        self.assistant
            .last_mut()
            .expect("text segment")
            .push_str(text);
    }
}

fn text(value: &Value) -> io::Result<String> {
    value
        .as_str()
        .filter(|s| s.len() <= 128_000)
        .map(str::to_owned)
        .ok_or_else(bad)
}

fn parts(v: &Value, kind: &str) -> io::Result<String> {
    if let Some(s) = v.as_str() {
        return Ok(s.to_owned());
    }
    let mut out = String::new();
    for b in v.as_array().ok_or_else(bad)? {
        if b["type"] == kind || b["type"] == "text" {
            out.push_str(b["text"].as_str().ok_or_else(bad)?);
        }
    }
    Ok(out)
}

/// Cross-check old (pre-journal-digest) histories against the independently
/// checksummed provider transcript. Never reconstruct unavailable text.
fn transcript(p: Protocol, items: &[Value]) -> io::Result<Vec<Turn>> {
    let mut turns: Vec<Turn> = vec![];
    for it in items {
        let answered = agent_fixture::answered(p, it);
        if !answered.is_empty() {
            let turn = turns.last_mut().ok_or_else(bad)?;
            if p == Protocol::Anthropic {
                for b in it["content"].as_array().ok_or_else(bad)? {
                    if b["type"] != "tool_result" {
                        return Err(bad());
                    }
                    turn.results.push(json!({"role":"user","content":[b]}));
                }
            } else {
                turn.results.push(it.clone());
            }
            continue;
        }
        if it["role"] == "user" {
            let user = parts(&it["content"], "input_text")?;
            if *it != agent_fixture::user(p, &user) {
                return Err(bad());
            }
            turns.push(Turn {
                user,
                ..Default::default()
            });
            continue;
        }
        let turn = turns.last_mut().ok_or_else(bad)?;
        for call in agent_fixture::calls_in(p, it) {
            turn.calls
                .push((call["call_id"].clone(), call["name"].clone()));
        }
        if it["role"] == "assistant" && !it["content"].is_null() {
            let value = parts(&it["content"], "output_text")?;
            if !value.is_empty() {
                turn.append_text(&value);
            }
        } else if it["type"] != "reasoning"
            && agent_fixture::calls_in(p, it).is_empty()
            && it["role"] != "assistant"
        {
            return Err(bad());
        }
    }
    Ok(turns)
}

fn message(kind: &str, text: String) -> Value {
    json!({"sessionUpdate":kind,"content":{"type":"text","text":text}})
}

// Status and title match live ACP's restricted projection; raw arguments and
// file contents are not exported to a client during live turns OR replay.
pub(crate) fn project(
    p: Protocol,
    raw: &[u8],
    items: &[Value],
    meta: &Value,
    messages: &Value,
) -> io::Result<Vec<Value>> {
    if raw.len() > 16_000_000 || (!raw.is_empty() && !raw.ends_with(b"\n")) || items.len() > 4096 {
        return Err(bad());
    }
    let expected = transcript(p, items)?;
    let messages = messages.as_array().ok_or_else(bad)?;
    if messages.len() != expected.len()
        || messages.iter().zip(&expected).any(|(message, turn)| {
            message["text"] != turn.user.chars().take(4000).collect::<String>()
        })
    {
        return Err(bad());
    }
    let mut turns = Vec::<Turn>::new();
    let mut updates = Vec::new();
    let mut open = false;
    let mut pending: Option<(Value, Value, String)> = None;
    let mut terminal = Value::Null;
    let mut interrupted = false;
    let mut names = std::collections::HashSet::new();
    for line in raw
        .strip_suffix(b"\n")
        .unwrap_or(raw)
        .split(|&b| b == b'\n')
        .filter(|_| !raw.is_empty())
    {
        let row: Value = serde_json::from_slice(line).map_err(|_| bad())?;
        let kind = row["kind"].as_str().ok_or_else(bad)?;
        let number = row["turn"].as_u64().ok_or_else(bad)?;
        if kind == "user" {
            if open
                || number != turns.len() as u64 + 1
                || row["images"] != 0
                || row.get("pictures").is_some()
                || row["queued"] == true
            {
                return Err(bad());
            }
            let user = text(&row["text"])?;
            updates.push(message("user_message_chunk", user.clone()));
            turns.push(Turn {
                user,
                ..Default::default()
            });
            open = true;
            interrupted = false;
            continue;
        }
        if !open || number != turns.len() as u64 {
            return Err(bad());
        }
        let turn = turns.last_mut().ok_or_else(bad)?;
        match kind {
            "assistant" if pending.is_none() && !interrupted => {
                let s = text(&row["text"])?;
                if !s.is_empty() {
                    turn.append_text(&s);
                }
                updates.push(message("agent_message_chunk", s));
            }
            "tool_call" if pending.is_none() && !interrupted => {
                let name = row["tool"]
                    .as_str()
                    .filter(|s| {
                        !s.is_empty()
                            && s.len() <= 80
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    })
                    .ok_or_else(bad)?;
                let call = row["call_id"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 512)
                    .ok_or_else(bad)?;
                if !names.insert(call.to_owned()) {
                    return Err(bad());
                }
                let id = format!("history-{}-{}", number, turn.calls.len() + 1);
                turn.calls
                    .push((row["call_id"].clone(), row["tool"].clone()));
                pending = Some((row["call_id"].clone(), row["tool"].clone(), id.clone()));
                updates.push(json!({"sessionUpdate":"tool_call","toolCallId":id,"title":name,"kind":"other","status":"in_progress"}));
            }
            "tool_result" if !interrupted => {
                let (call, name, id) = pending.take().ok_or_else(bad)?;
                if call != row["call_id"] || name != row["tool"] {
                    return Err(bad());
                }
                let error = row["error"].as_bool().ok_or_else(bad)?;
                turn.results.push(agent_fixture::result(
                    p,
                    call,
                    &text(&row["result"])?,
                    error,
                ));
                updates.push(json!({"sessionUpdate":"tool_call_update","toolCallId":id,"status":if error {"failed"} else {"completed"}}));
            }
            "fixture_checkpoint" if pending.is_none() && !interrupted => {}
            "interrupt" if pending.is_none() && !interrupted => interrupted = true,
            "turn_end" if pending.is_none() => {
                let status = row["status"].as_str().ok_or_else(bad)?;
                if !matches!(
                    status,
                    "replied"
                        | "interrupted"
                        | "stopped_refusal"
                        | "stopped_max_turns"
                        | "stopped_limit"
                        | "error"
                        | "error_empty"
                ) || (status == "interrupted") != interrupted
                {
                    return Err(bad());
                }
                terminal = row["status"].clone();
                open = false;
            }
            _ => return Err(bad()),
        }
        if updates.len() > 8192 {
            return Err(bad());
        }
    }
    if open
        || expected != turns
        || meta["turn"].as_u64() != Some(turns.len() as u64)
        || (!turns.is_empty() && terminal != meta["status"])
        || serde_json::to_vec(&updates).map_err(|_| bad())?.len() > 16_000_000
    {
        return Err(bad());
    }
    Ok(updates)
}
