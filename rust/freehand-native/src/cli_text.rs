//! Native JSON-lines terminal client for the explicit connected text actor.
//! The same local, ticketed Workbench server performs all account operations.
use freehand_native::{NativeServer, sessions::valid_id};
use futures_util::StreamExt;
use reqwest::{Client, Url};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    time::Duration,
};
use zeroize::Zeroizing;

fn invalid(message: &'static str) -> io::Error {
    io::Error::other(message)
}

pub fn read_prompt() -> io::Result<String> {
    let mut raw = Vec::new();
    io::stdin().take(100_001).read_to_end(&mut raw)?;
    if raw.len() > 100_000 {
        return Err(invalid("text prompt exceeds limit"));
    }
    let text = String::from_utf8(raw).map_err(|_| invalid("prompt must be UTF-8"))?;
    if text.trim().is_empty() {
        return Err(invalid("enter a non-empty text prompt on stdin"));
    }
    Ok(text)
}

pub(crate) struct LocalClient {
    base: Url,
    token: Zeroizing<String>,
    client: Client,
}
impl LocalClient {
    pub(crate) fn new(server: &NativeServer) -> io::Result<Self> {
        let mut base =
            Url::parse(&server.address).map_err(|_| invalid("invalid local agent address"))?;
        if base.scheme() != "http" || base.host_str() != Some("127.0.0.1") || base.port().is_none()
        {
            return Err(invalid("native terminal client requires loopback"));
        }
        let token = base
            .query_pairs()
            .find(|(key, _)| key == "token")
            .map(|(_, value)| Zeroizing::new(value.into_owned()))
            .ok_or_else(|| invalid("missing native session ticket"))?;
        base.set_query(None);
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| invalid("cannot create local agent client"))?;
        Ok(Self {
            base,
            token,
            client,
        })
    }
    fn url(&self, path: &str) -> io::Result<Url> {
        self.base
            .join(path)
            .map_err(|_| invalid("invalid native agent path"))
    }
    pub(crate) async fn json(&self, path: &str, body: Option<Value>) -> io::Result<Value> {
        let url = self.url(path)?;
        let request = if let Some(body) = body {
            self.client.post(url).json(&body)
        } else {
            self.client.get(url)
        };
        let resp = request
            .bearer_auth(&*self.token)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|_| invalid("native agent request failed"))?;
        if !resp.status().is_success() {
            return Err(invalid("native agent rejected the request"));
        }
        resp.json()
            .await
            .map_err(|_| invalid("invalid native agent response"))
    }
}

fn emit(event: &Value) -> io::Result<()> {
    // JSON escapes terminal control characters; no raw provider text, tickets,
    // credential-bearing requests or internal hello snapshots are printed.
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, event)?;
    writeln!(out)?;
    out.flush()
}

/// Single status read using the same account-bound Workbench route. No turn
/// is created, and the local server is dropped as soon as the result returns.
pub async fn quota(server: NativeServer) -> io::Result<()> {
    let client = LocalClient::new(&server)?;
    let row = client.json("/api/workbench/limits", None).await?;
    emit(&row)
}

/// One explicit prompt, with optional resumption of an existing conversation.
/// stdout is a sequence of session, preview, assistant and terminal JSON events.
pub async fn ask(server: NativeServer, session: Option<&str>, text: String) -> io::Result<()> {
    let client = LocalClient::new(&server)?;
    let id = conversation(&client, session).await?;
    turn(&client, &id, text, emit).await
}

pub(crate) async fn conversation(
    client: &LocalClient,
    session: Option<&str>,
) -> io::Result<String> {
    Ok(if let Some(id) = session {
        if !valid_id(id) {
            return Err(invalid("invalid conversation ID"));
        }
        id.to_owned()
    } else {
        client
            .json("/api/sessions", Some(json!({"no_project":true})))
            .await?["id"]
            .as_str()
            .filter(|id| valid_id(id))
            .ok_or_else(|| invalid("missing conversation ID"))?
            .to_owned()
    })
}

async fn turn(
    client: &LocalClient,
    id: &str,
    text: String,
    sink: impl FnMut(&Value) -> io::Result<()>,
) -> io::Result<()> {
    turn_with_cancel(client, id, text, sink, tokio::signal::ctrl_c()).await
}

pub(crate) async fn turn_with_cancel(
    client: &LocalClient,
    id: &str,
    text: String,
    mut sink: impl FnMut(&Value) -> io::Result<()>,
    cancel: impl std::future::Future<Output = io::Result<()>>,
) -> io::Result<()> {
    tokio::pin!(cancel);
    let prefix = format!("/api/sessions/{id}");
    let page = client.json(&prefix, None).await?;
    if page["state"]["busy"] == true || page["state"]["native_bound"] != true {
        return Err(invalid("conversation is busy or not bound to a provider"));
    }
    let cursor = page["seq"]
        .as_u64()
        .ok_or_else(|| invalid("missing conversation cursor"))?;
    let ticket = page["asset_ticket"]
        .as_str()
        .ok_or_else(|| invalid("missing event ticket"))?;
    let mut url = client.url(&format!("{prefix}/events"))?;
    url.query_pairs_mut()
        .append_pair("after", &cursor.to_string())
        .append_pair("ticket", ticket);
    let response = client
        .client
        .get(url)
        .timeout(Duration::from_secs(2420))
        .send()
        .await
        .map_err(|_| invalid("native event stream unavailable"))?;
    if !response.status().is_success() {
        return Err(invalid("native event stream rejected"));
    }
    sink(
        &json!({"type":"session","id":id,"mode":page["state"]["native_bound_mode"],
        "model":page["state"]["model"],"reasoning_effort":page["state"]["reasoning_effort"],"workspace":page["state"]["native_bound_workspace"]}),
    )?;
    use futures_util::FutureExt;
    if let Some(signal) = cancel.as_mut().now_or_never() {
        signal?;
        sink(
            &json!({"type":"turn_end","status":"interrupted","summary":null,"observed_usage":null}),
        )?;
        return Ok(());
    }
    client
        .json(
            &format!("{prefix}/message"),
            Some(json!({"text":text,"mode":"steer"})),
        )
        .await?;
    let mut chunks = response.bytes_stream();
    let mut line = Vec::new();
    let mut cancelled = false;
    let mut stopped = None;
    loop {
        let chunk = tokio::select! {
            biased;
            sig = &mut cancel, if !cancelled => {
                sig?;
                cancelled = true;
                client.json(&format!("{prefix}/interrupt"), Some(json!({}))).await?;
                continue
            }
            next = chunks.next() => next,
        };
        let chunk = chunk
            .ok_or_else(|| invalid("native event stream ended before terminal outcome"))?
            .map_err(|_| invalid("native event stream interrupted"))?;
        for byte in chunk {
            if byte != b'\n' {
                if line.len() >= 2_000_000 {
                    return Err(invalid("native event exceeds size limit"));
                }
                line.push(byte);
                continue;
            }
            if let Some(payload) = line.strip_prefix(b"data: ") {
                let event: Value =
                    serde_json::from_slice(payload).map_err(|_| invalid("invalid event JSON"))?;
                let kind = event["type"].as_str().unwrap_or_default();
                let seq = event["seq"].as_u64().unwrap_or(cursor);
                // Resume only after the original durable cursor. Transient
                // previews use the current durable cursor by design.
                if seq > cursor {
                    match kind {
                        "native_preview" => {
                            sink(
                                &json!({"type":"preview","delta":event["delta"],"clear":event["clear"]==true}),
                            )?;
                        }
                        "assistant" => sink(&json!({"type":"assistant","text":event["text"]}))?,
                        "tool_start" | "tool_end" => sink(&json!({"type":kind,
                            "name":event["name"],"ok":event["ok"],"status":event["status"]}))?,
                        "turn_end" => {
                            let status = event["status"].as_str().unwrap_or("error").to_owned();
                            sink(
                                &json!({"type":"turn_end","status":status,"summary":event["summary"],"observed_usage":event["state"]["native_bound_usage"]}),
                            )?;
                            stopped = Some(status);
                        }
                        "idle" => {
                            if let Some(status) = stopped {
                                return if status == "replied" || status == "interrupted" {
                                    Ok(())
                                } else {
                                    Err(invalid("native agent did not complete the turn"))
                                };
                            }
                        }
                        _ => {}
                    }
                }
            }
            line.clear();
        }
    }
}

/// Printable terminal text is separate from protocol JSON. Never interpret data
/// as escape sequences (including OSC, C1 and invisible directional controls).
fn printable(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c != '\n'
            && c != '\t'
            && (c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

fn display(s: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(printable(s).as_bytes())?;
    out.flush()
}

#[derive(Default)]
struct TerminalOutput {
    preview: String,
}

impl TerminalOutput {
    fn discard(&mut self) -> io::Result<()> {
        if !self.preview.is_empty() {
            display("\n[Uncommitted preview discarded]\n")?;
            self.preview.clear();
        }
        Ok(())
    }

    fn event(&mut self, event: &Value) -> io::Result<()> {
        match event["type"].as_str() {
            Some("session") => display(&format!(
                "[Session {}]\n",
                event["id"].as_str().unwrap_or("")
            ))?,
            Some("preview") => {
                // The actor clears preview immediately before committing the
                // round. Retain it just until the corresponding durable event.
                if event["clear"] != true {
                    let delta = event["delta"].as_str().unwrap_or_default();
                    if self.preview.len().saturating_add(delta.len()) > 128 * 1024 {
                        return Err(invalid("terminal preview exceeds limit"));
                    }
                    if self.preview.is_empty() && !delta.is_empty() {
                        display("Assistant: ")?;
                    }
                    self.preview.push_str(delta);
                    display(delta)?;
                }
            }
            Some("assistant") => {
                let final_text = event["text"]
                    .as_str()
                    .ok_or_else(|| invalid("invalid assistant text"))?;
                if self.preview.is_empty() {
                    display("Assistant: ")?;
                    display(final_text)?;
                } else if let Some(suffix) = final_text.strip_prefix(&self.preview) {
                    display(suffix)?;
                } else {
                    display("\n[Final answer supersedes preview]\n")?;
                    display(final_text)?;
                }
                self.preview.clear();
                display("\n")?;
            }
            Some("tool_start" | "tool_end") => {
                self.discard()?;
                // Tool arguments/results may contain private workspace data.
                let name = event["name"]
                    .as_str()
                    .filter(|name| {
                        name.len() <= 80
                            && name
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    })
                    .unwrap_or("tool");
                let phase = if event["type"] == "tool_start" {
                    "started"
                } else if event["ok"] == false {
                    "failed"
                } else {
                    "finished"
                };
                display(&format!("[Tool {name} {phase}]\n"))?;
            }
            Some("turn_end") => {
                self.discard()?;
                let status = match event["status"].as_str() {
                    Some("replied") => "replied",
                    Some("interrupted") => "interrupted",
                    _ => "error",
                };
                display(&format!("[Turn {status}]\n"))?;
                let usage = &event["observed_usage"];
                if usage["observed_responses"].is_u64() {
                    display(&format!(
                        "[Observed session usage: responses {}, input {}, cached {}, output {}]\n",
                        usage["observed_responses"],
                        usage["input_tokens"].as_u64().unwrap_or(0),
                        usage["cached_input_tokens"].as_u64().unwrap_or(0),
                        usage["output_tokens"].as_u64().unwrap_or(0)
                    ))?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

// At most one requested input line is read at a time. An idle Ctrl+C can exit
// without waiting on a blocking stdin reader in the async runtime.
type InputReply = tokio::sync::oneshot::Sender<io::Result<Option<String>>>;

fn input_reader() -> (
    std::sync::mpsc::Sender<InputReply>,
    std::thread::JoinHandle<()>,
) {
    let (send, recv) = std::sync::mpsc::channel::<InputReply>();
    let reader = std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        for reply in recv {
            let mut raw = Vec::new();
            let line = (&mut input)
                .take(100_002)
                .read_until(b'\n', &mut raw)
                .and_then(|n| {
                    if n == 0 {
                        return Ok(None);
                    }
                    if raw.last() == Some(&b'\n') {
                        raw.pop();
                    }
                    if raw.last() == Some(&b'\r') {
                        raw.pop();
                    }
                    if raw.len() > 100_000 {
                        return Err(invalid("terminal line exceeds limit"));
                    }
                    String::from_utf8(raw)
                        .map(Some)
                        .map_err(|_| invalid("prompt must be UTF-8"))
                });
            let stop = !matches!(line, Ok(Some(_)));
            if reply.send(line).is_err() || stop {
                break;
            }
        }
    });
    (send, reader)
}

const HELP: &str = "/help  /new  /resume ID  /sessions  /status  /quit\nOne prompt per line; Ctrl+C interrupts an active turn or exits when idle.\n";

/// One native server and one pinned route throughout the conversation. No
/// request to a provider is made until a non-command line has been submitted.
pub async fn interactive(server: NativeServer) -> io::Result<()> {
    let client = LocalClient::new(&server)?;
    let overview = client.json("/api/state", None).await?;
    if overview["native_bound"] != true {
        return Err(invalid("interactive terminal requires a bound provider"));
    }
    display(&format!(
        "FreeHand native terminal · {} · {}\n",
        overview["service"].as_str().unwrap_or("bound"),
        overview["model"].as_str().unwrap_or("unknown model")
    ))?;
    display(HELP)?;
    let (input, _reader) = input_reader();
    let mut selected: Option<String> = None;
    loop {
        display("You> ")?;
        let (send, receive) = tokio::sync::oneshot::channel();
        input
            .send(send)
            .map_err(|_| invalid("terminal input unavailable"))?;
        let line = tokio::select! {
            biased;
            sig = tokio::signal::ctrl_c() => { sig?; display("\n[Exited]\n")?; return Ok(()); }
            line = receive => line.map_err(|_| invalid("terminal input unavailable"))??,
        };
        let Some(line) = line else {
            return Ok(());
        };
        let command = line.trim();
        if command.is_empty() {
            continue;
        }
        match command {
            "/quit" => return Ok(()),
            "/help" => display(HELP)?,
            "/new" => {
                selected = None;
                display("[New conversation on next prompt]\n")?;
            }
            "/status" => {
                if let Some(id) = &selected {
                    let page = client.json(&format!("/api/sessions/{id}"), None).await?;
                    let state = &page["state"];
                    display(&format!(
                        "[Session {id}; busy: {}; model: {}]\n",
                        state["busy"] == true,
                        state["model"].as_str().unwrap_or("unknown")
                    ))?;
                } else {
                    display("[No conversation selected]\n")?;
                }
            }
            "/sessions" => {
                let overview = client.json("/api/state", None).await?;
                let mut ids = std::collections::BTreeSet::new();
                for rows in [&overview["sessions"], &overview["no_project"]]
                    .into_iter()
                    .chain(
                        overview["projects"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|p| &p["sessions"]),
                    )
                {
                    for row in rows.as_array().into_iter().flatten() {
                        if let Some(id) = row["id"].as_str().filter(|id| valid_id(id))
                            && ids.len() < 100
                        {
                            ids.insert(id);
                        }
                    }
                }
                for id in &ids {
                    display(&format!("{id}\n"))?;
                }
                display(&format!("[{} listed conversations]\n", ids.len()))?;
            }
            _ if command.starts_with("/resume ") => {
                let id = command[8..].trim();
                if !valid_id(id) {
                    display("[Invalid conversation ID]\n")?;
                    continue;
                }
                match client.json(&format!("/api/sessions/{id}"), None).await {
                    Ok(page)
                        if page["state"]["native_bound"] == true
                            && page["state"]["busy"] != true =>
                    {
                        selected = Some(id.to_owned());
                        display(&format!("[Resumed {id}]\n"))?;
                    }
                    _ => display("[Conversation unavailable or busy]\n")?,
                }
            }
            _ if command.starts_with('/') => display("[Unknown command; /help]\n")?,
            _ => {
                let id = conversation(&client, selected.as_deref()).await?;
                selected = Some(id.clone());
                let mut output = TerminalOutput::default();
                if let Err(err) = turn(&client, &id, line, |event| output.event(event)).await {
                    output.discard()?;
                    // A lost response may represent a completed write. Never
                    // retry it or accept a second prompt until a new launch.
                    display(
                        "[Turn failed or disconnected; resume explicitly after checking history]\n",
                    )?;
                    return Err(err);
                }
            }
        }
    }
}
