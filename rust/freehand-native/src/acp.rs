//! Restricted ACP v1 stdio adapter for an explicitly selected native workspace.
//! No client-directed processes, auth, filesystem delegation or model routing.
use crate::cli_text::{LocalClient, conversation, turn_with_cancel};
use freehand_native::{NativeServer, sessions::valid_id};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, Read, Write},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinSet,
};

const MAX_LINE: usize = 1024 * 1024;
const MAX_SESSIONS: usize = 64;
const MAX_ACTIVE: usize = 4;
type Rpc = Result<Value, (i64, &'static str)>;

#[derive(Clone)]
struct Wire {
    send: mpsc::Sender<Value>,
    broken: watch::Sender<bool>,
}
impl Wire {
    fn emit(&self, msg: Value) {
        if !*self.broken.borrow() && self.send.try_send(msg).is_err() {
            self.broken.send_replace(true);
        }
    }
    async fn replay(&self, sid: &str, updates: Vec<Value>) -> io::Result<()> {
        let transfer = async {
            for update in updates {
                self.send.send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":sid,"update":update}}))
                    .await.map_err(|_| io::Error::other("ACP writer closed"))?;
            }
            // Reserve a slot for the following response even for histories
            // longer than the bounded writer queue.
            self.send
                .reserve()
                .await
                .map_err(|_| io::Error::other("ACP writer closed"))?;
            Ok::<_, io::Error>(())
        };
        match tokio::time::timeout(Duration::from_secs(20), transfer).await {
            Ok(Ok(())) => Ok(()),
            _ => {
                self.broken.send_replace(true);
                Err(io::Error::other("ACP replay transport unavailable"))
            }
        }
    }
    fn reply(&self, id: Value, result: Rpc) {
        self.emit(match result {
            Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
            Err((code, message)) => {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
            }
        });
    }
    fn update(&self, sid: &str, update: Value) {
        self.emit(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":sid,"update":update}}));
    }
    fn text(&self, sid: &str, text: &str) {
        if !text.is_empty() {
            self.update(sid, json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}));
        }
    }
}
fn invalid_params() -> (i64, &'static str) {
    (-32602, "Invalid or unsupported parameters")
}
fn unavailable() -> (i64, &'static str) {
    (-32000, "Session unavailable or busy")
}

fn bounded_string(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 100_000 && !s.contains('\0'))
}

fn prompt(params: &Value) -> Result<String, (i64, &'static str)> {
    let blocks = params["prompt"]
        .as_array()
        .filter(|b| !b.is_empty() && b.len() <= 128)
        .ok_or_else(invalid_params)?;
    let mut text = String::new();
    for block in blocks {
        let part = match block["type"].as_str() {
            Some("text") => block["text"]
                .as_str()
                .filter(|s| !s.contains('\0'))
                .ok_or_else(invalid_params)?
                .to_owned(),
            Some("resource_link") => format!(
                "{}: {}",
                bounded_string(&block["name"]).ok_or_else(invalid_params)?,
                bounded_string(&block["uri"]).ok_or_else(invalid_params)?
            ),
            _ => return Err(invalid_params()),
        };
        if text.len().saturating_add(part.len()).saturating_add(2) > 100_002 {
            return Err(invalid_params());
        }
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&part);
    }
    if text.trim().is_empty() || text.len() > 100_000 {
        return Err(invalid_params());
    }
    Ok(text)
}

fn only_keys(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|map| map.keys().all(|key| keys.contains(&key.as_str())))
}

struct Active {
    rid: Value,
    cancel: watch::Sender<bool>,
}
struct Completed {
    sid: String,
    result: Rpc,
    ambiguous: bool,
}

struct Projection {
    wire: Wire,
    sid: String,
    preview: String,
    tool: Option<String>,
    sequence: u64,
    tool_no: u64,
    terminal: Option<String>,
}

impl Projection {
    fn discard(&mut self) {
        if !self.preview.is_empty() {
            self.wire
                .text(&self.sid, "\n[Uncommitted preview discarded]\n");
            self.preview.clear();
        }
    }
    fn end_tool(&mut self, ok: bool) {
        if let Some(id) = self.tool.take() {
            self.wire.update(
                &self.sid,
                json!({"sessionUpdate":"tool_call_update","toolCallId":id,
                "status":if ok {"completed"} else {"failed"}}),
            );
        }
    }
    fn event(&mut self, event: &Value) -> io::Result<()> {
        match event["type"].as_str() {
            Some("preview") if event["clear"] != true => {
                let delta = event["delta"].as_str().unwrap_or_default();
                if self.preview.len().saturating_add(delta.len()) > 128 * 1024 {
                    return Err(io::Error::other("ACP preview limit"));
                }
                self.preview.push_str(delta);
                self.wire.text(&self.sid, delta);
            }
            Some("assistant") => {
                let text = event["text"].as_str().unwrap_or_default();
                if let Some(suffix) = text.strip_prefix(&self.preview) {
                    self.wire.text(&self.sid, suffix);
                } else {
                    self.wire
                        .text(&self.sid, "\n[Final answer supersedes preview]\n");
                    self.wire.text(&self.sid, text);
                }
                self.preview.clear();
            }
            Some("tool_start") => {
                self.discard();
                self.end_tool(false);
                self.tool_no += 1;
                let id = format!("native-{}-{}", self.sequence, self.tool_no);
                let name = event["name"]
                    .as_str()
                    .filter(|n| {
                        !n.is_empty()
                            && n.len() <= 80
                            && n.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    })
                    .unwrap_or("tool");
                self.wire.update(
                    &self.sid,
                    json!({"sessionUpdate":"tool_call","toolCallId":id,
                    "title":name,"kind":"other","status":"in_progress"}),
                );
                self.tool = Some(id);
            }
            Some("tool_end") => self.end_tool(event["ok"] == true),
            Some("turn_end") => {
                self.discard();
                self.end_tool(false);
                self.terminal = event["status"].as_str().map(str::to_owned);
            }
            _ => {}
        }
        Ok(())
    }
}

async fn run_turn(
    client: Arc<LocalClient>,
    mut projection: Projection,
    text: String,
    mut cancel: watch::Receiver<bool>,
) -> Completed {
    let sid = projection.sid.clone();
    let signal = async move {
        if *cancel.borrow() {
            return Ok(());
        }
        while cancel.changed().await.is_ok() {
            if *cancel.borrow() {
                return Ok(());
            }
        }
        Ok(())
    };
    let result =
        turn_with_cancel(&client, &sid, text, |event| projection.event(event), signal).await;
    projection.discard();
    projection.end_tool(false);
    let ambiguous = result.is_err() && projection.terminal.is_none();
    if ambiguous {
        // An ambiguous POST is never retried. Best effort stop; the durable
        // actor may still need restart reconciliation.
        let _ = client
            .json(&format!("/api/sessions/{sid}/interrupt"), Some(json!({})))
            .await;
    }
    let result = match projection.terminal.as_deref() {
        Some("interrupted") if result.is_ok() => Ok(json!({"stopReason":"cancelled"})),
        Some("replied") if result.is_ok() => Ok(json!({"stopReason":"end_turn"})),
        _ => Err((
            -32000,
            "Native turn failed; inspect durable session before resuming",
        )),
    };
    Completed {
        sid,
        result,
        ambiguous,
    }
}

fn read_wire() -> mpsc::Receiver<io::Result<Vec<u8>>> {
    let (tx, rx) = mpsc::channel(16);
    std::thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        loop {
            let mut line = Vec::new();
            let result = (&mut stdin)
                .take((MAX_LINE + 2) as u64)
                .read_until(b'\n', &mut line);
            match result {
                Ok(0) => break,
                Ok(_) if line.len() <= MAX_LINE + 1 && line.last() == Some(&b'\n') => {
                    line.pop();
                    if tx.blocking_send(Ok(line)).is_err() {
                        break;
                    }
                }
                _ => {
                    let _ =
                        tx.blocking_send(Err(io::Error::other("invalid or oversized ACP frame")));
                    break;
                }
            }
        }
    });
    rx
}

fn write_wire() -> (Wire, watch::Receiver<bool>, std::sync::mpsc::Receiver<()>) {
    let (send, mut receive) = mpsc::channel::<Value>(128);
    let (broken, rx) = watch::channel(false);
    let failure = broken.clone();
    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut stdout = io::stdout().lock();
        while let Some(msg) = receive.blocking_recv() {
            let result = serde_json::to_writer(&mut stdout, &msg)
                .map_err(io::Error::other)
                .and_then(|()| writeln!(stdout))
                .and_then(|()| stdout.flush());
            if result.is_err() {
                failure.send_replace(true);
                break;
            }
        }
        let _ = done.send(());
    });
    (Wire { send, broken }, rx, ended)
}

/// ACP is available only for the immutable approved native workspace route.
/// stdio has a bounded producer and writer; EOF and backpressure cancel all
/// pending operations. Neither request parameters nor diagnostics expose auth.
pub async fn run(server: NativeServer) -> io::Result<()> {
    let client = Arc::new(LocalClient::new(&server)?);
    let state = client.json("/api/state", None).await?;
    let root = state["native_bound_workspace"]["path"]
        .as_str()
        .filter(|path| std::path::Path::new(path).is_absolute())
        .ok_or_else(|| io::Error::other("ACP requires approved native workspace"))?;
    let root = root.to_owned();
    let (wire, mut broken, writer_done) = write_wire();
    let mut input = read_wire();
    let mut sessions = BTreeSet::new();
    let mut active: BTreeMap<String, Active> = BTreeMap::new();
    let mut tasks = JoinSet::new();
    let mut initialized = false;
    let mut sequence = 0_u64;
    let mut fatal = false;
    loop {
        let line = tokio::select! {
            biased;
            _ = broken.changed() => { fatal = true; break; }
            done = tasks.join_next(), if !tasks.is_empty() => {
                match done {
                    Some(Ok(Completed {sid,result,ambiguous})) => {
                        if let Some(turn)=active.remove(&sid) { wire.reply(turn.rid, result); }
                        if ambiguous { sessions.remove(&sid); }
                    }
                    _ => { fatal = true; break; }
                }
                continue;
            }
            _ = tokio::signal::ctrl_c() => break,
            line = input.recv() => match line {
                Some(Ok(line)) => line,
                None => break,
                Some(Err(_)) => { wire.reply(Value::Null, Err((-32600,"Invalid ACP frame"))); fatal=true; break; }
            },
        };
        let msg: Value = match serde_json::from_slice(&line) {
            Ok(msg) => msg,
            Err(_) => {
                wire.reply(Value::Null, Err((-32700, "Parse error")));
                continue;
            }
        };
        let rid = msg.get("id").cloned();
        let method = msg["method"].as_str();
        if msg["jsonrpc"] != "2.0"
            || method.is_none()
            || rid
                .as_ref()
                .is_some_and(|v| !(v.is_null() || v.is_string() || v.is_i64() || v.is_u64()))
        {
            wire.reply(Value::Null, Err((-32600, "Invalid request")));
            continue;
        }
        let method = method.unwrap();
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
        if rid
            .as_ref()
            .is_some_and(|id| active.values().any(|a| &a.rid == id))
        {
            wire.reply(
                Value::Null,
                Err((-32600, "Duplicate outstanding request id")),
            );
            continue;
        }
        // Only cancellation is a supported notification.
        if rid.is_none() && method != "session/cancel" {
            continue;
        }
        let response: Rpc = if !params.is_object() {
            Err(invalid_params())
        } else if method == "initialize" {
            if initialized {
                Err((-32600, "Already initialized"))
            } else if params["protocolVersion"].as_u64().is_none_or(|v| v == 0)
                || params
                    .get("clientCapabilities")
                    .is_some_and(|v| !v.is_object())
            {
                Err(invalid_params())
            } else {
                initialized = true;
                Ok(
                    json!({"protocolVersion":1,"agentInfo":{"name":"freehand-native","version":freehand_native::version()},
                    "agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":false,"audio":false,"embeddedContext":false},
                        "mcpCapabilities":{"http":false,"sse":false}},"authMethods":[]}),
                )
            }
        } else if !initialized {
            Err((-32600, "Initialize the connection first"))
        } else if method == "session/new" {
            if !only_keys(&params, &["cwd", "mcpServers", "_meta"])
                || params["cwd"] != root
                || !params["mcpServers"].as_array().is_some_and(Vec::is_empty)
            {
                Err(invalid_params())
            } else if sessions.len() >= MAX_SESSIONS {
                Err((-32000, "Too many open sessions"))
            } else {
                match conversation(&client, None).await {
                    Ok(id) => {
                        sessions.insert(id.clone());
                        Ok(json!({"sessionId":id}))
                    }
                    Err(_) => Err(unavailable()),
                }
            }
        } else if method == "session/load" {
            if !only_keys(&params, &["sessionId", "cwd", "mcpServers", "_meta"])
                || params["cwd"] != root
                || !params["mcpServers"].as_array().is_some_and(Vec::is_empty)
            {
                Err(invalid_params())
            } else if let Some(sid) = params["sessionId"].as_str().filter(|s| valid_id(s)) {
                // A replay is a bounded ordered batch; do not interleave it
                // with live turns or allow a second load on the same wire.
                if sessions.contains(sid) || sessions.len() >= MAX_SESSIONS || !active.is_empty() {
                    Err(unavailable())
                } else {
                    match server.acp_history(sid.to_owned()).await {
                        Ok(updates) => {
                            if wire.replay(sid, updates).await.is_err() {
                                fatal = true;
                                break;
                            }
                            sessions.insert(sid.to_owned());
                            Ok(json!({}))
                        }
                        Err(_) => Err(unavailable()),
                    }
                }
            } else {
                Err(invalid_params())
            }
        } else if matches!(method, "session/prompt" | "session/cancel") {
            if let Some(sid) = params["sessionId"]
                .as_str()
                .filter(|s| valid_id(s) && sessions.contains(*s))
            {
                if method == "session/cancel" {
                    if !only_keys(&params, &["sessionId", "_meta"]) {
                        Err(invalid_params())
                    } else {
                        if let Some(a) = active.get(sid) {
                            a.cancel.send_replace(true);
                        }
                        Ok(json!({}))
                    }
                } else if !only_keys(&params, &["sessionId", "prompt", "_meta"]) {
                    Err(invalid_params())
                } else if active.contains_key(sid) || active.len() >= MAX_ACTIVE {
                    Err(unavailable())
                } else {
                    match prompt(&params) {
                        Err(err) => Err(err),
                        Ok(text) => {
                            sequence += 1;
                            let (cancel, signal) = watch::channel(false);
                            active.insert(
                                sid.to_owned(),
                                Active {
                                    rid: rid.clone().expect("request"),
                                    cancel,
                                },
                            );
                            let projection = Projection {
                                wire: wire.clone(),
                                sid: sid.to_owned(),
                                preview: String::new(),
                                tool: None,
                                sequence,
                                tool_no: 0,
                                terminal: None,
                            };
                            tasks.spawn(run_turn(client.clone(), projection, text, signal));
                            continue;
                        }
                    }
                }
            } else {
                Err(invalid_params())
            }
        } else {
            Err((-32601, "Method not found"))
        };
        if let Some(id) = rid {
            wire.reply(id, response);
        }
    }
    for run in active.values() {
        run.cancel.send_replace(true);
    }
    let cleanup = async {
        while let Some(done) = tasks.join_next().await {
            if let Ok(Completed { sid, result, .. }) = done
                && let Some(turn) = active.remove(&sid)
            {
                wire.reply(turn.rid, result);
            }
        }
    };
    if tokio::time::timeout(Duration::from_secs(20), cleanup)
        .await
        .is_err()
    {
        tasks.abort_all();
        fatal = true;
    }
    drop(wire);
    // Do not keep a disconnected process alive on a blocked stdout pipe.
    if writer_done.recv_timeout(Duration::from_secs(2)).is_err() {
        fatal = true;
    }
    if fatal {
        Err(io::Error::other(
            "ACP transport closed before clean shutdown",
        ))
    } else {
        Ok(())
    }
}
