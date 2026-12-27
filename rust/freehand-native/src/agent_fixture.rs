//! Bounded local agent turn engine. Never runs shell, files, user input, or external models.
#![forbid(unsafe_code)]
use crate::provider::{self, Bounds, Failure, Protocol, Result};
use serde_json::{Value, json};
use std::collections::HashSet;
use tokio::sync::watch;
const MAX_ROUNDS: u64 = 32;
const MAX_CALLS: usize = 128;
const MAX_ITEMS: usize = 4096;
const MAX_TRANSCRIPT: usize = 8_000_000;
pub(crate) const LOST: &str = "[harness] the agent process stopped before this tool returned a result; it was not run by the resumed agent.";

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn id(v: &Value) -> Value {
    v.clone()
}
fn ids(p: Protocol, it: &Value) -> Vec<Value> {
    match p {
        Protocol::Responses if it["type"] == "function_call" => vec![id(&it["call_id"])],
        Protocol::Chat if it["role"] == "assistant" => {
            list(&it["tool_calls"]).map(|c| id(&c["id"])).collect()
        }
        Protocol::Anthropic if it["role"] == "assistant" => list(&it["content"])
            .filter(|b| b["type"] == "tool_use")
            .map(|b| id(&b["id"]))
            .collect(),
        _ => vec![],
    }
}
fn answered(p: Protocol, it: &Value) -> Vec<Value> {
    match p {
        Protocol::Responses if it["type"] == "function_call_output" => vec![id(&it["call_id"])],
        Protocol::Chat if it["role"] == "tool" => vec![id(&it["tool_call_id"])],
        Protocol::Anthropic if it["role"] == "user" => list(&it["content"])
            .filter(|b| b["type"] == "tool_result")
            .map(|b| id(&b["tool_use_id"]))
            .collect(),
        _ => vec![],
    }
}
fn missing(p: Protocol, items: &[Value]) -> Result<Vec<Value>> {
    tool_pairs_rs::port::unanswered_ids(
        json!(items.iter().flat_map(|it| ids(p, it)).collect::<Vec<_>>()),
        json!(
            items
                .iter()
                .flat_map(|it| answered(p, it))
                .collect::<Vec<_>>()
        ),
    )
    .map_err(|e| Failure::new("Protocol", e))
}
fn result(p: Protocol, call: Value, text: &str, error: bool) -> Value {
    match p {
        Protocol::Responses => json!({"type":"function_call_output","call_id":call,"output":text}),
        Protocol::Chat => json!({"role":"tool","tool_call_id":call,"content":text}),
        Protocol::Anthropic => {
            let mut b = json!({"type":"tool_result","tool_use_id":call,"content":text});
            if error {
                b["is_error"] = json!(true);
            }
            json!({"role":"user","content":[b]})
        }
    }
}
/// Protocol-specific placement mirrors pair_calls in the reference, including duplicate IDs
/// in damaged history. It never executes a missing historical tool.
pub fn repair(p: Protocol, items: Vec<Value>, text: &str) -> Result<(Vec<Value>, usize)> {
    let missing = missing(p, &items)?;
    let mut out = Vec::new();
    let mut pending = Vec::new();
    let mut added = 0;
    for it in items {
        if matches!(p, Protocol::Responses)
            && !matches!(
                it["type"].as_str(),
                Some("function_call" | "function_call_output")
            )
        {
            added += pending.len();
            out.extend(pending.drain(..).map(|c| result(p, c, text, true)));
        }
        let to_fix: Vec<_> = ids(p, &it)
            .into_iter()
            .filter(|x| missing.contains(x))
            .collect();
        if !matches!(p, Protocol::Responses) || provider::truth(&it) {
            out.push(it);
        }
        match p {
            Protocol::Responses => pending.extend(to_fix),
            Protocol::Chat => {
                added += to_fix.len();
                out.extend(to_fix.into_iter().map(|c| result(p, c, text, true)));
            }
            Protocol::Anthropic if !to_fix.is_empty() => {
                added += to_fix.len();
                let blocks = to_fix
                    .into_iter()
                    .map(|c| result(p, c, text, true)["content"][0].clone())
                    .collect::<Vec<_>>();
                out.push(json!({"role":"user","content":blocks}));
            }
            _ => {}
        }
    }
    added += pending.len();
    out.extend(pending.into_iter().map(|c| result(p, c, text, true)));
    Ok((out, added))
}
fn tool_spec(p: Protocol, process: bool) -> Vec<Value> {
    let mut specs = vec![
        (
            "fixture_echo",
            "Return the supplied text",
            json!({"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false}),
        ),
        (
            "fixture_add",
            "Add two small signed integers",
            json!({"type":"object","properties":{"a":{"type":"integer"},"b":{"type":"integer"}},"required":["a","b"],"additionalProperties":false}),
        ),
    ];
    if process {
        specs.push((
            "fixture_process",
            "Run a bounded synthetic subprocess; no shell or path selection",
            crate::process_fixture::schema(),
        ));
    }
    specs.into_iter().map(|(name,description,parameters)|match p{
        Protocol::Responses=>json!({"type":"function","name":name,"description":description,"parameters":parameters}),
        Protocol::Chat=>json!({"type":"function","function":{"name":name,"description":description,"parameters":parameters}}),
        Protocol::Anthropic=>json!({"name":name,"description":description,"input_schema":parameters}),
    }).collect()
}
pub(crate) fn user(p: Protocol, text: &str) -> Value {
    match p {
        Protocol::Responses => {
            json!({"type":"message","role":"user","content":[{"type":"input_text","text":text}]})
        }
        Protocol::Chat => json!({"role":"user","content":text}),
        Protocol::Anthropic => json!({"role":"user","content":[{"type":"text","text":text}]}),
    }
}
fn body(p: Protocol, items: &[Value], process: bool) -> Value {
    let instructions = if process {
        "Offline fixture; fixture_echo, fixture_add, and a bounded fixture_process are allowed. No arbitrary shell or paths."
    } else {
        "Offline fixture; use only fixture_echo and fixture_add. Nothing accesses files or shell."
    };
    let mut wire = items.to_vec();
    if matches!(p, Protocol::Responses) {
        wire.retain(|it| it["type"] != "reasoning" || provider::truth(&it["encrypted_content"]));
        for it in &mut wire {
            if let Some(o) = it.as_object_mut() {
                o.remove("id");
            }
        }
        for it in &mut wire {
            if let (Some(role), Some(text)) = (it["role"].as_str(), it["content"].as_str()) {
                let kind = if role == "assistant" {
                    "output_text"
                } else {
                    "input_text"
                };
                *it = json!({"type":"message","role":role,"content":[{"type":kind,"text":text}]});
            }
        }
        json!({"model":"offline-fixture","instructions":instructions,"input":wire,"tools":tool_spec(p,process),"parallel_tool_calls":true,"store":false,"stream":true})
    } else if matches!(p, Protocol::Chat) {
        wire.insert(0, json!({"role":"system","content":instructions}));
        json!({"model":"offline-fixture","messages":wire,"tools":tool_spec(p,process),"stream":true,"stream_options":{"include_usage":true}})
    } else {
        // Consecutive results from parallel calls must form a single user block list.
        let mut combined: Vec<Value> = Vec::new();
        for it in wire {
            let only_results = |v: &Value| {
                v["role"] == "user"
                    && v["content"].as_array().is_some_and(|a| {
                        !a.is_empty() && a.iter().all(|b| b["type"] == "tool_result")
                    })
            };
            if only_results(&it) && combined.last().is_some_and(only_results) {
                combined.last_mut().unwrap()["content"]
                    .as_array_mut()
                    .unwrap()
                    .extend(it["content"].as_array().unwrap().iter().cloned());
            } else {
                combined.push(it);
            }
        }
        json!({"model":"offline-fixture","system":instructions,"messages":combined,"tools":tool_spec(p,process),"max_tokens":4096,"stream":true})
    }
}
fn tool(call: &Value) -> (String, bool) {
    if let Some(why) = call["invalid"].as_str() {
        return (why.to_owned(), true);
    }
    let name = call["name"].as_str().unwrap_or("");
    let Some(args) = call["arguments"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(Value::is_object)
    else {
        return (format!("{name}: arguments are not valid JSON object"), true);
    };
    let obj = args.as_object().unwrap();
    match name {
        "fixture_echo" if obj.len() == 1 => args["text"]
            .as_str()
            .filter(|s| s.len() <= 16_384)
            .map(|s| (s.to_owned(), false))
            .unwrap_or_else(|| ("fixture_echo: expected text (max 16384 bytes)".into(), true)),
        "fixture_add" if obj.len() == 2 => {
            let n = args["a"].as_i64().zip(args["b"].as_i64()).filter(|(a, b)| {
                (-1_000_000..=1_000_000).contains(a) && (-1_000_000..=1_000_000).contains(b)
            });
            n.map(|(a, b)| ((a + b).to_string(), false))
                .unwrap_or_else(|| ("fixture_add: expected two bounded integers".into(), true))
        }
        "fixture_echo" | "fixture_add" => (format!("{name}: invalid arguments"), true),
        _ => (format!("unknown tool {name}"), true),
    }
}
fn refused(resp: &Value) -> bool {
    !resp["refusal"].is_null()
        || list(&resp["output"]).any(|it| {
            it["type"] == "message" && list(&it["content"]).any(|b| b["type"] == "refusal")
        })
}
fn transcript_ok(items: &[Value]) -> bool {
    items.len() <= MAX_ITEMS && serde_json::to_vec(items).is_ok_and(|b| b.len() <= MAX_TRANSCRIPT)
}
pub struct Checkpoint<'a> {
    pub phase: &'static str,
    pub items: &'a [Value],
    pub usage: &'a [Value],
    pub rounds: u64,
    pub tools: usize,
    pub record: Option<&'a Value>,
}
pub async fn run(
    p: Protocol,
    port: u16,
    input: Value,
    max_rounds: u64,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
) -> Result<Value> {
    run_checkpointed(p, port, input, max_rounds, bounds, cancel, |_| Ok(())).await
}
pub async fn run_checkpointed(
    p: Protocol,
    port: u16,
    input: Value,
    max_rounds: u64,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
    persist: impl FnMut(Checkpoint<'_>) -> Result<()>,
) -> Result<Value> {
    run_with_process(p, port, input, max_rounds, bounds, cancel, None, persist).await
}
#[allow(clippy::too_many_arguments)]
pub async fn run_with_process(
    p: Protocol,
    port: u16,
    input: Value,
    max_rounds: u64,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
    process: Option<&crate::process_fixture::Workspace>,
    mut persist: impl FnMut(Checkpoint<'_>) -> Result<()>,
) -> Result<Value> {
    if port == 0 || !(1..=MAX_ROUNDS).contains(&max_rounds) {
        return Err(Failure::new(
            "Configuration",
            "invalid fixture rounds or port",
        ));
    }
    let text = input["text"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 100_000)
        .ok_or_else(|| Failure::new("Configuration", "text required"))?;
    let items = input
        .get("items")
        .map_or(Some(Vec::new()), |v| v.as_array().cloned())
        .ok_or_else(|| Failure::new("Configuration", "history must be an array"))?;
    if !transcript_ok(&items) || items.iter().any(|it| !it.is_object()) {
        return Err(Failure::new("Limit", "invalid or oversized history"));
    }
    let (mut items, repaired) = repair(p, items, LOST)?;
    items.push(user(p, text));
    let mut seen: HashSet<String> = items
        .iter()
        .flat_map(|it| ids(p, it))
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let mut rounds = 0;
    let mut empty = 0;
    let mut tools = Vec::new();
    let mut trace = Vec::new();
    let mut usage = Vec::new();
    let mut reply = String::new();
    let mut failure = None;
    persist(Checkpoint {
        phase: "begin",
        items: &items,
        usage: &usage,
        rounds,
        tools: 0,
        record: None,
    })?;
    let status = 'rounds: loop {
        if *cancel.borrow() {
            break "interrupted";
        }
        if rounds >= max_rounds {
            break "stopped_max_turns";
        }
        if !transcript_ok(&items) {
            break "stopped_limit";
        }
        rounds += 1;
        let res = match provider::call_protocol_fixture(
            p,
            port,
            body(p, &items, process.is_some()),
            bounds,
            cancel.clone(),
        )
        .await
        {
            Ok(v) => v,
            Err(e) => {
                let kind = e.kind;
                failure = Some(e.value());
                break if kind == "Cancelled" {
                    "interrupted"
                } else {
                    "error"
                };
            }
        };
        let resp = &res["response"];
        usage.push(resp["usage"].clone());
        if refused(resp) {
            break "stopped_refusal";
        }
        if *cancel.borrow() {
            break "interrupted";
        }
        let dig = &res["digest"];
        let calls = dig["calls"]
            .as_array()
            .ok_or_else(|| Failure::new("Protocol", "missing call array"))?;
        let kept = dig["kept"]
            .as_array()
            .ok_or_else(|| Failure::new("Protocol", "missing transcript items"))?;
        let answer = dig["text"]
            .as_str()
            .ok_or_else(|| Failure::new("Protocol", "missing answer"))?;
        let incomplete = resp["status"] == "incomplete";
        if calls.is_empty() && answer.trim().is_empty() && !incomplete {
            empty += 1;
            if empty >= 3 {
                break "error_empty";
            }
            items.extend(kept.iter().filter(|it| it["role"] == "user").cloned());
            persist(Checkpoint {
                phase: "round",
                items: &items,
                usage: &usage,
                rounds,
                tools: tools.len(),
                record: None,
            })?;
            continue;
        }
        empty = 0;
        if tools.len() + calls.len() > MAX_CALLS {
            break "stopped_limit";
        }
        // Reject duplicate or malformed IDs before committing/executing ANY call in the batch.
        let mut batch = HashSet::new();
        if calls.iter().any(|c| {
            c["call_id"].as_str().is_none_or(|id| {
                id.is_empty() || id.len() > 512 || seen.contains(id) || !batch.insert(id.to_owned())
            })
        }) {
            failure =
                Some(json!({"kind":"Protocol","message":"duplicate or missing tool call ID"}));
            break "error";
        }
        let assistant = (!answer.is_empty()).then(|| json!({"kind":"assistant","text":answer}));
        if let Some(a) = &assistant {
            trace.push(a.clone());
        }
        items.extend(kept.iter().cloned());
        persist(Checkpoint {
            phase: "round",
            items: &items,
            usage: &usage,
            rounds,
            tools: tools.len(),
            record: assistant.as_ref(),
        })?;
        for c in calls {
            if *cancel.borrow() {
                break 'rounds "interrupted";
            }
            let args = c["arguments"]
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .filter(Value::is_object)
                .unwrap_or(json!({}));
            let start = json!({"kind":"tool_call","tool":c["name"],"call_id":c["call_id"],"args":args.to_string(),"fixture":true});
            // Durable intent must succeed before even a synthetic tool is invoked.
            persist(Checkpoint {
                phase: "tool_start",
                items: &items,
                usage: &usage,
                rounds,
                tools: tools.len(),
                record: Some(&start),
            })?;
            trace.push(start);
            let mut process_record = Value::Null;
            let (output, err, executed) = if incomplete {
                (
                    "the response was cut off before this call was complete; it was not run".into(),
                    true,
                    false,
                )
            } else if *cancel.borrow() {
                (
                    "the turn was stopped before this tool ran".into(),
                    true,
                    false,
                )
            } else if c["name"] == "fixture_process"
                && let Some(workspace) = process
            {
                let args = c["arguments"]
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .unwrap_or(Value::Null);
                if let Err(e) = crate::process_fixture::validate(&args) {
                    (format!("fixture_process: {e}"), true, false)
                } else {
                    match crate::process_fixture::run(workspace, &args, cancel.clone()).await {
                        Ok(result) => {
                            let err = result["status"] != "exited" || result["exit_code"] != 0;
                            let executed = !result["pid"].is_null();
                            let output = result.to_string();
                            process_record = result;
                            (output, err, executed)
                        }
                        Err(e) => {
                            process_record = json!({"status":"unknown outcome","message":e.to_string(),"pid":null});
                            (
                                format!("fixture_process: {e}; execution may have occurred"),
                                true,
                                false,
                            )
                        }
                    }
                }
            } else {
                let (output, err) = tool(c);
                (output, err, !err)
            };
            items.push(result(p, c["call_id"].clone(), &output, err));
            let mut t = json!({"call_id":c["call_id"],"name":c["name"],"result":output,"error":err,"executed":executed});
            let mut end = json!({"kind":"tool_result","tool":c["name"],"call_id":c["call_id"],"result":output,"error":err,"executed":executed,"fixture":true});
            if !process_record.is_null() {
                t["process"] = process_record.clone();
                end["process"] = process_record;
            }
            tools.push(t);
            // The next request/tool cannot begin until the result is durable.
            persist(Checkpoint {
                phase: "tool_end",
                items: &items,
                usage: &usage,
                rounds,
                tools: tools.len(),
                record: Some(&end),
            })?;
            trace.push(end);
        }
        seen.extend(batch);
        if !answer.is_empty() {
            reply = answer.to_owned();
        }
        if calls.is_empty() && !incomplete {
            break "replied";
        }
    };
    // Observability: all usage is synthetic; no paid call or bash execution occurred.
    Ok(
        json!({"status":status,"rounds":rounds,"repaired":repaired,"items":items,"reply":reply,"tools":tools,"trace":trace,"fixture_usage":usage,"model_calls":0,"bash_calls":0,"failure":failure}),
    )
}
