//! Shared bounded agent turn engine. Explicit bound text sessions use a
//! preauthorized provider capability; preview tool fixtures stay separate.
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
pub(crate) fn ids(p: Protocol, it: &Value) -> Vec<Value> {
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
pub(crate) fn calls_in(p: Protocol, item: &Value) -> Vec<Value> {
    match p {
        Protocol::Responses if item["type"] == "function_call" =>
            vec![json!({"call_id":item["call_id"],"name":item["name"],"arguments":item["arguments"]})],
        Protocol::Chat if item["role"] == "assistant" =>
            list(&item["tool_calls"]).map(|c| json!({"call_id":c["id"],"name":c["function"]["name"],"arguments":c["function"]["arguments"]})).collect(),
        Protocol::Anthropic if item["role"] == "assistant" =>
            list(&item["content"]).filter(|c| c["type"] == "tool_use")
                .map(|c| json!({"call_id":c["id"],"name":c["name"],"arguments":c["input"].to_string()})).collect(),
        _ => vec![],
    }
}
pub(crate) fn replace_repaired_result(p: Protocol, item: &mut Value, records: &[Value]) {
    let lookup = |id: &Value| {
        records
            .iter()
            .find(|r| r["kind"] == "tool_result" && r["call_id"] == *id)
    };
    match p {
        Protocol::Responses if item["type"] == "function_call_output" => {
            if let Some(r) = lookup(&item["call_id"]) {
                item["output"] = r["result"].clone();
            }
        }
        Protocol::Chat if item["role"] == "tool" => {
            if let Some(r) = lookup(&item["tool_call_id"]) {
                item["content"] = r["result"].clone();
            }
        }
        Protocol::Anthropic if item["role"] == "user" => {
            if let Some(blocks) = item["content"].as_array_mut() {
                for b in blocks.iter_mut().filter(|b| b["type"] == "tool_result") {
                    if let Some(r) = lookup(&b["tool_use_id"]) {
                        b["content"] = r["result"].clone();
                    }
                }
            }
        }
        _ => {}
    }
}
pub(crate) fn answered(p: Protocol, it: &Value) -> Vec<Value> {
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
pub(crate) fn missing(p: Protocol, items: &[Value]) -> Result<Vec<Value>> {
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
pub(crate) fn result(p: Protocol, call: Value, text: &str, error: bool) -> Value {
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
fn tool_spec(p: Protocol, process: bool, workspace: bool) -> Vec<Value> {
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
    if workspace {
        specs.push(("fixture_workspace","List, read, create, or replace flat UTF-8 files in this approved synthetic session. Replace requires current SHA-256. No shell or external paths.",crate::workspace_fixture::schema()));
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
fn body(
    p: Protocol,
    items: &[Value],
    process: bool,
    workspace: bool,
    bound: Option<&crate::accounts::BoundAgent>,
    bound_workspace: bool,
) -> Result<Value> {
    let isolated_shell = bound.is_some_and(|a| a.shell().is_some());
    let instructions = if isolated_shell {
        "Use bash to work within the explicitly approved project mounted at /workspace. Commands run inside a fresh Linux sandbox with no network, host home or credentials. Background work ends with the command; run builds and tests within its timeout."
    } else if bound_workspace {
        "Use workspace_files to work within the explicitly approved project root. Read before replacing, using the returned SHA-256. No shell or paths outside the root."
    } else if bound.is_some() {
        "Answer the user's message. This native session is text-only; no tools, files, shell or workspace access are available."
    } else if workspace {
        "Explicitly operator-approved offline fixture; fixture_workspace only accesses session-local synthetic files; fixture_process only runs fixed subprocess operations; no shell or external paths."
    } else if process {
        "Offline fixture; fixture_echo, fixture_add, and a bounded fixture_process are allowed. No arbitrary shell or paths."
    } else {
        "Offline fixture; use only fixture_echo and fixture_add. Nothing accesses files or shell."
    };
    let mut wire = items.to_vec();
    let model = bound.map(|a| a.model()).unwrap_or("offline-fixture");
    let tools = if isolated_shell {
        vec![json!({"type":"function","name":crate::sandbox::TOOL,
            "description":"Run a Bash command in /workspace within an isolated Linux sandbox. Returns bounded combined stdout+stderr and status. Default timeout 30 seconds, maximum 120 seconds. No networking or detached jobs; host data is not mounted.",
            "parameters":crate::sandbox::schema()})]
    } else if bound_workspace {
        vec![
            json!({"type":"function","name":crate::bound_workspace::TOOL,
            "description":"List visible directories and read, create or SHA-256-checked replace bounded UTF-8 files in the approved workspace. No shell.",
            "parameters":crate::bound_workspace::schema()}),
        ]
    } else if bound.is_some() {
        vec![]
    } else {
        tool_spec(Protocol::Responses, process, workspace)
    };
    if matches!(p, Protocol::Responses) {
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
        let mut request = crate::build_responses_request(
            json!({"model":model,"prompt":instructions,"items":wire,"tools":tools,
            "parallel_tool_calls":bound.is_none(),"stream":true,"cache_enabled":false,
            "plan":bound.is_some_and(|a|a.is_chatgpt())}),
        )
        .map_err(|e| Failure::new("Configuration", e))?;
        if bound.is_some() {
            request
                .as_object_mut()
                .ok_or_else(|| Failure::new("Configuration", "invalid built request"))?
                .remove("reasoning");
        }
        Ok(request)
    } else {
        let mut spec = json!({"model":model,"prompt":instructions,"items":wire,"tools":tools,
            "stream":true,"max_output_tokens":if bound.is_none() && p==Protocol::Anthropic{json!(4096)}else{Value::Null}});
        if let Some(a) = bound {
            spec["host"] = json!(a.host());
            if p == Protocol::Anthropic && bound_workspace {
                spec["parallel_tool_calls"] = json!(false);
            }
        }
        let mut request =
            crate::build_other_request(p, spec).map_err(|e| Failure::new("Configuration", e))?;
        if p == Protocol::Anthropic {
            request["stream"] = json!(true);
        }
        // The immutable binding applies the provider's exact cost/reasoning fields.
        if bound.is_some() {
            let obj = request
                .as_object_mut()
                .ok_or_else(|| Failure::new("Configuration", "invalid built request"))?;
            for key in [
                "reasoning",
                "reasoning_effort",
                "thinking",
                "enable_thinking",
                "output_config",
                "service_tier",
                "max_output_tokens",
                "max_completion_tokens",
                "max_tokens",
            ] {
                obj.remove(key);
            }
        }
        Ok(request)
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
    run_with_process(
        p, port, input, max_rounds, bounds, cancel, None, None, None, None, persist,
    )
    .await
}
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_with_process(
    p: Protocol,
    port: u16,
    input: Value,
    max_rounds: u64,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
    process: Option<&crate::process_fixture::Workspace>,
    workspace: Option<&crate::workspace_fixture::Workspace>,
    observer: Option<&mut provider::LiveObserver<'_>>,
    tool_observer: Option<&mut crate::process_fixture::OutputObserver<'_>>,
    persist: impl FnMut(Checkpoint<'_>) -> Result<()>,
) -> Result<Value> {
    run_agent(
        p,
        AgentTransport::Http(port),
        input,
        max_rounds,
        bounds,
        cancel,
        process,
        workspace,
        observer,
        tool_observer,
        persist,
    )
    .await
}
pub struct WsAgent<'a> {
    pub connection: crate::websocket::ResponsesConnection<'a>,
    pub receiver: tokio::sync::mpsc::Receiver<crate::steering::SteerInput>,
    pub persist: Box<crate::steering::PersistFn<'a>>,
}
enum AgentTransport<'a> {
    Http(u16),
    Ws(WsAgent<'a>),
    Bound(&'a crate::accounts::BoundAgent, String),
}
impl AgentTransport<'_> {
    async fn call(
        &mut self,
        p: Protocol,
        request: Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
        observer: Option<&mut provider::LiveObserver<'_>>,
    ) -> Result<Value> {
        match self {
            Self::Http(port) => {
                provider::call_protocol_fixture_observed(
                    p, *port, request, bounds, cancel, observer,
                )
                .await
            }
            Self::Bound(agent, affinity) => {
                agent
                    .call(affinity, request, bounds, cancel, observer)
                    .await
            }
            Self::Ws(ws) => {
                let mut inbox = crate::steering::SteeringInbox::default();
                let mut response = ws
                    .connection
                    .call_steered_observed(
                        request,
                        bounds,
                        cancel,
                        crate::websocket::SteerControl {
                            inbox: &mut inbox,
                            receiver: &mut ws.receiver,
                            persist: &mut *ws.persist,
                        },
                        observer,
                    )
                    .await?;
                response["digest"] = provider::digest(&response["response"], true)?;
                Ok(response)
            }
        }
    }
}
pub(crate) async fn run_with_ws(
    ws: WsAgent<'_>,
    input: Value,
    max_rounds: u64,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
    observer: Option<&mut provider::LiveObserver<'_>>,
    persist: impl FnMut(Checkpoint<'_>) -> Result<()>,
) -> Result<Value> {
    run_agent(
        Protocol::Responses,
        AgentTransport::Ws(ws),
        input,
        max_rounds,
        bounds,
        cancel,
        None,
        None,
        observer,
        None,
        persist,
    )
    .await
}
/// One text round or a bounded sequence of workspace-file rounds, with a
/// protected transient assistant-text stream and durable tool checkpoints.
pub(crate) async fn run_with_bound(
    agent: &crate::accounts::BoundAgent,
    input: Value,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
    observer: Option<&mut provider::LiveObserver<'_>>,
    persist: impl FnMut(Checkpoint<'_>) -> Result<()>,
) -> Result<Value> {
    let affinity = input["bound_affinity"]
        .as_str()
        .ok_or_else(|| Failure::new("Storage", "missing bound session affinity"))?
        .to_owned();
    crate::transport::uuid_header(&affinity)?;
    run_agent(
        agent.protocol(),
        AgentTransport::Bound(agent, affinity),
        input,
        if agent.workspace().is_some() {
            crate::bound_workspace::MAX_ROUNDS
        } else {
            1
        },
        bounds,
        cancel,
        None,
        None,
        observer,
        None,
        persist,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_agent(
    p: Protocol,
    mut transport: AgentTransport<'_>,
    input: Value,
    max_rounds: u64,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
    process: Option<&crate::process_fixture::Workspace>,
    workspace: Option<&crate::workspace_fixture::Workspace>,
    mut observer: Option<&mut provider::LiveObserver<'_>>,
    mut tool_observer: Option<&mut crate::process_fixture::OutputObserver<'_>>,
    mut persist: impl FnMut(Checkpoint<'_>) -> Result<()>,
) -> Result<Value> {
    if matches!(transport, AgentTransport::Http(0)) || !(1..=MAX_ROUNDS).contains(&max_rounds) {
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
    let whole_turn = std::time::Instant::now();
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
        let bound_agent = match &transport {
            AgentTransport::Bound(agent, _) => Some(*agent),
            _ => None,
        };
        let request = match body(
            p,
            &items,
            process.is_some(),
            workspace.is_some(),
            bound_agent,
            matches!(&transport, AgentTransport::Bound(agent, _) if agent.workspace().is_some()),
        ) {
            Ok(body) => body,
            Err(e) => {
                failure = Some(e.value());
                break "error";
            }
        };
        let call_bounds = if matches!(&transport, AgentTransport::Bound(agent, _) if agent.workspace().is_some())
        {
            let remaining = bounds.total.saturating_sub(whole_turn.elapsed());
            if remaining.is_zero() {
                break "stopped_limit";
            }
            Bounds {
                idle: bounds.idle.min(remaining),
                total: remaining,
            }
        } else {
            bounds
        };
        let res = match transport
            .call(
                p,
                request,
                call_bounds,
                cancel.clone(),
                observer.as_deref_mut(),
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
        if let AgentTransport::Bound(agent, _) = &transport
            && let Err(e) = agent.check_selected_value(&res)
        {
            failure = Some(e.value());
            break "error";
        }
        let resp = &res["response"];
        if let Some(previous) = res["previous_usage"].as_array() {
            usage.extend(previous.iter().cloned());
        }
        usage.push(resp["usage"].clone());
        let ws_round = matches!(transport, AgentTransport::Ws(_));
        let steering_record =
            json!({"kind":"ws_round","steering":res["steering"],"transport":res["transport"]});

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
        if let AgentTransport::Bound(agent, _) = &transport
            && !calls.is_empty()
        {
            if agent.workspace().is_none()
                || calls.iter().any(|c| {
                    c["name"]
                        != if agent.shell().is_some() {
                            crate::sandbox::TOOL
                        } else {
                            crate::bound_workspace::TOOL
                        }
                })
            {
                failure = Some(
                    Failure::new(
                        "Protocol",
                        "bound session received an unrequested tool call",
                    )
                    .value(),
                );
                break "error";
            }
            // No side effects if no provider round remains to receive results.
            if rounds >= max_rounds || calls.len() > 1 || tools.len() + calls.len() > 7 {
                break "stopped_limit";
            }
        }
        let kept = dig["kept"]
            .as_array()
            .ok_or_else(|| Failure::new("Protocol", "missing transcript items"))?;
        let answer = dig["text"]
            .as_str()
            .ok_or_else(|| Failure::new("Protocol", "missing answer"))?;
        let incomplete = resp["status"] == "incomplete";
        if calls.is_empty() && answer.trim().is_empty() && !incomplete {
            empty += 1;
            if empty >= 3 && !ws_round {
                break "error_empty";
            }
            items.extend(
                kept.iter()
                    .filter(|it| ws_round || it["role"] == "user")
                    .cloned(),
            );
            persist(Checkpoint {
                phase: if ws_round { "ws_round" } else { "round" },
                items: &items,
                usage: &usage,
                rounds,
                tools: tools.len(),
                record: ws_round.then_some(&steering_record),
            })?;
            if empty >= 3 {
                break "error_empty";
            }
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
            phase: if ws_round { "ws_round" } else { "round" },
            items: &items,
            usage: &usage,
            rounds,
            tools: tools.len(),
            record: if ws_round {
                Some(&steering_record)
            } else {
                assistant.as_ref()
            },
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
            let synthetic = match &transport {
                AgentTransport::Bound(agent, _) => agent.synthetic(),
                _ => true,
            };
            let start = json!({"kind":"tool_call","tool":c["name"],"call_id":c["call_id"],"args":args.to_string(),"fixture":synthetic});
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
            let mut execution_unknown = false;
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
            } else if let AgentTransport::Bound(agent, _) = &transport {
                if let Some(workspace) = agent.workspace() {
                    if let Some(shell) = agent.shell() {
                        match shell.run(workspace, &args, cancel.clone()).await {
                            Ok(v) => {
                                let executed = v["executed"] == true;
                                process_record = json!({"status":v["status"],"exit_code":v["exit_code"],"duration_ms":v["duration_ms"],"observed_bytes":v["observed_bytes"]});
                                let error = v["error"] == true;
                                execution_unknown = executed && v["status"] != "exited";
                                match agent.check_selected_value(&v){
                                    Ok(())=>(v["result"].as_str().unwrap_or("Isolated Bash result unavailable").to_owned(),error,executed),
                                    Err(_)=>("isolated Bash result withheld: selected account credential material or unavailable account".into(),true,executed)
                                }
                            }
                            Err(_) => {
                                execution_unknown = true;
                                ("isolated Bash failed; effects may have occurred; inspect workspace before retrying".into(),true,false)
                            }
                        }
                    } else {
                        match workspace.tool(&args) {
                        Ok(v) => match agent.check_selected_value(&v) {
                            Ok(()) => (v.to_string(), false, true),
                            Err(_) => ("workspace result withheld: selected account credential material or unavailable account".into(), true, true),
                        },
                        Err(e) => {
                            execution_unknown =
                                e.to_string().starts_with("mutation may have occurred");
                            (format!("workspace_files: {e}"), true, false)
                        }
                    }
                    }
                } else {
                    ("tool unavailable".into(), true, false)
                }
            } else if c["name"] == "fixture_workspace"
                && let Some(workspace) = workspace
            {
                let args = c["arguments"]
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .unwrap_or(Value::Null);
                match workspace.tool(&args) {
                    Ok(v) => (v.to_string(), false, true),
                    Err(e) => {
                        execution_unknown = e.to_string().starts_with("mutation may have occurred");
                        (format!("fixture_workspace: {e}"), true, false)
                    }
                }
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
                    match crate::process_fixture::run_observed(
                        workspace,
                        &args,
                        cancel.clone(),
                        tool_observer.as_deref_mut(),
                    )
                    .await
                    {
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
            let mut end = json!({"kind":"tool_result","tool":c["name"],"call_id":c["call_id"],"result":output,"error":err,"executed":executed,"fixture":synthetic});
            if execution_unknown {
                t["execution_unknown"] = json!(true);
                end["execution_unknown"] = json!(true);
            }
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
        if ws_round && !calls.is_empty() && !incomplete && !*cancel.borrow() {
            let deferred = res["steering"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter(|e| e["state"] == "deferred")
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if !deferred.is_empty() {
                for entry in &deferred {
                    let text = entry["text"]
                        .as_str()
                        .ok_or_else(|| Failure::new("Protocol", "invalid deferred text"))?;
                    items.push(user(p, text));
                }
                let record = json!({"kind":"ws_followup","entries":deferred});
                persist(Checkpoint {
                    phase: "ws_followup",
                    items: &items,
                    usage: &usage,
                    rounds,
                    tools: tools.len(),
                    record: Some(&record),
                })?;
            }
        }
        seen.extend(batch);
        if !answer.is_empty() {
            reply = answer.to_owned();
        }
        if calls.is_empty() && !incomplete {
            break "replied";
        }
    };
    // The legacy fixture fields carry provider-returned usage; the bound store
    // separately meters observed completed responses without claiming billed quota.
    Ok(
        json!({"status":status,"rounds":rounds,"repaired":repaired,"items":items,"reply":reply,"tools":tools,"trace":trace,"fixture_usage":usage,"model_calls":0,"bash_calls":0,"failure":failure}),
    )
}
