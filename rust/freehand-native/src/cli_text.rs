//! Native JSON-lines terminal client for the explicit connected text actor.
//! The same local, ticketed Workbench server performs all account operations.
use freehand_native::{NativeServer, sessions::valid_id};
use futures_util::StreamExt;
use reqwest::{Client, Url};
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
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

struct LocalClient {
    base: Url,
    token: Zeroizing<String>,
    client: Client,
}
impl LocalClient {
    fn new(server: &NativeServer) -> io::Result<Self> {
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
    async fn json(&self, path: &str, body: Option<Value>) -> io::Result<Value> {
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
    let id = if let Some(id) = session {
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
    };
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
    emit(
        &json!({"type":"session","id":id,"mode":page["state"]["native_bound_mode"],
        "model":page["state"]["model"],"reasoning_effort":page["state"]["reasoning_effort"],"workspace":page["state"]["native_bound_workspace"]}),
    )?;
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
            sig = tokio::signal::ctrl_c(), if !cancelled => {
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
                            emit(
                                &json!({"type":"preview","delta":event["delta"],"clear":event["clear"]==true}),
                            )?;
                        }
                        "assistant" => emit(&json!({"type":"assistant","text":event["text"]}))?,
                        "tool_start" | "tool_end" => emit(&json!({"type":kind,
                            "name":event["name"],"ok":event["ok"],"status":event["status"]}))?,
                        "turn_end" => {
                            let status = event["status"].as_str().unwrap_or("error").to_owned();
                            emit(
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
