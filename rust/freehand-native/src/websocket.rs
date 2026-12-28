//! Responses WebSocket upgrade over the same origin-bound HTTPS/TLS client.
//! An upgrade is side-effect free. Once response.create might have been sent,
//! a disconnect is ambiguous and must never trigger a fallback or retry here.
#![forbid(unsafe_code)]
use crate::provider::{self, Bounds, Failure, Protocol, Responses, Result, bounded};
use crate::steering::{Persist, SteerInput, SteeringInbox};
use crate::transport::{Credential, HttpsTransport, contains_secret, make_headers};
use futures_util::{SinkExt, StreamExt};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};
use std::{collections::HashSet, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message,
        handshake::{client::generate_key, derive_accept_key},
        protocol::{Role, WebSocketConfig},
    },
};

const MAX_MESSAGE: usize = 4_000_000;
const MAX_REQUEST: usize = 16_000_000;
const WARNING: &str = "Falling back from WebSockets to HTTPS transport.";

pub struct ResponsesConnection<'a> {
    transport: &'a HttpsTransport,
    credential: &'a Credential,
    session: Option<&'a str>,
    // Sticky only within this bound session/account/endpoint, never global.
    ws_off: bool,
}
pub struct SteerControl<'a> {
    pub inbox: &'a mut SteeringInbox,
    pub receiver: &'a mut mpsc::Receiver<SteerInput>,
    pub persist: Persist<'a>,
}
enum Upgrade {
    Ready(Box<WebSocketStream<reqwest::Upgraded>>),
    Fallback(&'static str),
}
fn remaining(start: Instant, bounds: Bounds) -> Result<Duration> {
    let left = bounds.total.saturating_sub(start.elapsed());
    if left.is_zero() {
        return Err(Failure::new("Timeout", "provider total deadline exceeded"));
    }
    Ok(left)
}
fn token_header(headers: &header::HeaderMap, name: header::HeaderName, value: &str) -> bool {
    headers.get_all(name).iter().any(|h| {
        h.to_str()
            .is_ok_and(|s| s.split(',').any(|t| t.trim().eq_ignore_ascii_case(value)))
    })
}

impl<'a> ResponsesConnection<'a> {
    pub fn new(
        transport: &'a HttpsTransport,
        credential: &'a Credential,
        session: Option<&'a str>,
    ) -> Result<Self> {
        if !matches!(transport.endpoint.protocol, Protocol::Responses) {
            return Err(Failure::new(
                "Configuration",
                "WebSocket requires Responses protocol",
            ));
        }
        Ok(Self {
            transport,
            credential,
            session,
            ws_off: false,
        })
    }
    pub fn use_http_only(&mut self) {
        self.ws_off = true;
    }
    async fn upgrade(
        &self,
        body: &Value,
        limit: Duration,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Upgrade> {
        let mut headers = make_headers(
            &self.transport.endpoint,
            self.credential,
            self.session,
            body,
            None,
        )?;
        let key = generate_key();
        headers.insert(
            header::CONNECTION,
            header::HeaderValue::from_static("Upgrade"),
        );
        headers.insert(
            header::UPGRADE,
            header::HeaderValue::from_static("websocket"),
        );
        headers.insert(
            "sec-websocket-version",
            header::HeaderValue::from_static("13"),
        );
        headers.insert(
            "sec-websocket-key",
            header::HeaderValue::from_str(&key)
                .map_err(|_| Failure::new("Protocol", "invalid handshake key"))?,
        );
        let start = Instant::now();
        let res = bounded(
            self.transport
                .client
                .get(self.transport.endpoint.url().clone())
                .version(reqwest::Version::HTTP_11)
                .headers(headers)
                .send(),
            limit,
            cancel,
            "Timeout",
        )
        .await;
        let resp = match res {
            Err(e) if e.kind == "Cancelled" => return Err(e),
            Err(_) => return Ok(Upgrade::Fallback("WebSocket handshake timed out.")),
            Ok(Err(_)) => return Ok(Upgrade::Fallback("WebSocket connection failed.")),
            Ok(Ok(r)) => r,
        };
        let status = resp.status();
        let action = websocket_policy_rs::port::upgrade_action(json!(status.as_u16()))
            .map_err(|_| Failure::new("Protocol", "invalid upgrade status"))?;
        match action.as_str() {
            "http_error" => {
                let retry_after = provider::retry_after(resp.headers().get(header::RETRY_AFTER));
                let mut failure = Failure {
                    kind: "HTTPStatusError",
                    message: format!("WebSocket upgrade refused (HTTP {})", status.as_u16()),
                    status: Some(status.as_u16()),
                    code: None,
                    retry_after,
                };
                // Preserve an upstream machine-readable reason (e.g. plan exhaustion)
                // without logging an arbitrary HTTP error body or credential.
                let mut bytes = Vec::new();
                let mut reading = resp.bytes_stream();
                while let Ok(Some(Ok(chunk))) = bounded(
                    reading.next(),
                    limit.saturating_sub(start.elapsed()),
                    cancel,
                    "Timeout",
                )
                .await
                {
                    if bytes.len() + chunk.len() > 65536 {
                        break;
                    }
                    bytes.extend_from_slice(&chunk);
                }
                if *cancel.borrow() {
                    return Err(Failure::new("Cancelled", "provider request cancelled"));
                }
                if let Ok(v) = serde_json::from_slice::<Value>(&bytes)
                    && let Some(code) = v["error"]["code"].as_str()
                    && code.len() <= 128
                    && code
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    && !self.credential.token().is_some_and(|s| code.contains(s))
                {
                    failure.code = Some(code.to_owned());
                }
                return Err(failure);
            }
            "fallback" => return Ok(Upgrade::Fallback("WebSocket upgrade refused.")),
            _ => {}
        }
        let accept = derive_accept_key(key.as_bytes());
        if status != StatusCode::SWITCHING_PROTOCOLS
            || !token_header(resp.headers(), header::CONNECTION, "upgrade")
            || !token_header(resp.headers(), header::UPGRADE, "websocket")
            || resp
                .headers()
                .get_all("sec-websocket-accept")
                .iter()
                .count()
                != 1
            || resp
                .headers()
                .get("sec-websocket-accept")
                .and_then(|v| v.to_str().ok())
                != Some(&accept)
            || resp.headers().contains_key("sec-websocket-extensions")
            || resp.headers().contains_key("sec-websocket-protocol")
        {
            return Ok(Upgrade::Fallback(
                "WebSocket handshake verification failed.",
            ));
        }
        let stream = match bounded(
            resp.upgrade(),
            limit.saturating_sub(start.elapsed()),
            cancel,
            "Timeout",
        )
        .await
        {
            Err(e) if e.kind == "Cancelled" => return Err(e),
            Ok(Ok(s)) => s,
            _ => return Ok(Upgrade::Fallback("WebSocket upgrade failed.")),
        };
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE))
            .max_write_buffer_size(MAX_REQUEST + 256 * 1024);
        Ok(Upgrade::Ready(Box::new(
            WebSocketStream::from_raw_socket(stream, Role::Client, Some(config)).await,
        )))
    }
    pub async fn call(
        &mut self,
        body: Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
    ) -> Result<Value> {
        self.call_inner(body, bounds, cancel, None, None).await
    }
    pub async fn call_steered(
        &mut self,
        body: Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
        control: SteerControl<'_>,
    ) -> Result<Value> {
        self.call_steered_observed(body, bounds, cancel, control, None)
            .await
    }
    pub(crate) async fn call_steered_observed(
        &mut self,
        body: Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
        control: SteerControl<'_>,
        observer: Option<&mut provider::LiveObserver<'_>>,
    ) -> Result<Value> {
        if observer.is_some() && !self.transport.can_observe_fixture(self.credential, &body) {
            return Err(Failure::new(
                "Configuration",
                "live observer is limited to unauthenticated loopback fixtures",
            ));
        }
        // Unknown prior delivery has to be reconciled by a caller, never
        // automatically retried with a fresh response.create.
        if !control.inbox.can_start() {
            return Err(Failure::new(
                "Ambiguous",
                "previous steering delivery needs reconciliation",
            ));
        }
        if self
            .credential
            .token()
            .is_some_and(|secret| control.inbox.contains_secret(secret))
        {
            return Err(Failure::new(
                "Configuration",
                "credential must not appear in steering inbox",
            ));
        }
        self.call_inner(body, bounds, cancel, Some(control), observer)
            .await
    }
    async fn call_inner(
        &mut self,
        body: Value,
        bounds: Bounds,
        mut cancel: watch::Receiver<bool>,
        mut control: Option<SteerControl<'_>>,
        observer: Option<&mut provider::LiveObserver<'_>>,
    ) -> Result<Value> {
        if !body.is_object() || bounds.total.is_zero() || bounds.idle.is_zero() {
            return Err(Failure::new(
                "Configuration",
                "request object and positive deadlines required",
            ));
        }
        if self
            .credential
            .token()
            .is_some_and(|s| !s.is_empty() && contains_secret(&body, s))
        {
            return Err(Failure::new(
                "Configuration",
                "credential must not appear in request body",
            ));
        }
        let start = Instant::now();
        let mut fallback = None;
        if !self.ws_off {
            let mut request = body.clone();
            let object = request.as_object_mut().expect("object checked");
            object.remove("stream");
            object.remove("background");
            object.insert("type".into(), json!("response.create"));
            let wire = request.to_string();
            if wire.len() > MAX_REQUEST {
                return Err(Failure::new("Limit", "request exceeds byte limit"));
            }
            // Only upgrade failures can safely switch transport. No POST after send,
            // even if the first write failed: the peer may have received the request.
            match self
                .upgrade(
                    &body,
                    bounds.idle.min(bounds.total).min(Duration::from_secs(15)),
                    &mut cancel,
                )
                .await?
            {
                Upgrade::Ready(mut ws) => {
                    let result = self
                        .run_wire(&mut ws, wire, start, bounds, &mut cancel, control, observer)
                        .await;
                    // Never expose raw credential echoes in events/errors.
                    return match (result, self.credential.token()) {
                        (Ok(v), Some(s)) if contains_secret(&v, s) => Err(Failure::new(
                            "Protocol",
                            "provider response echoed credential material",
                        )),
                        (Err(e), Some(s))
                            if e.message.contains(s)
                                || e.code.as_ref().is_some_and(|c| c.contains(s))
                                || serde_json::from_str::<Value>(&e.message)
                                    .is_ok_and(|v| contains_secret(&v, s)) =>
                        {
                            Err(Failure::new(
                                "Protocol",
                                "provider error contained credential material",
                            ))
                        }
                        (r, _) => r,
                    };
                }
                Upgrade::Fallback(reason) => {
                    self.ws_off = true;
                    fallback = Some(format!("{WARNING} {reason}"));
                }
            }
        }
        let mut result = self
            .transport
            .call_observed(
                self.credential,
                self.session,
                body,
                Bounds {
                    idle: bounds.idle,
                    total: remaining(start, bounds)?,
                },
                cancel,
                observer,
            )
            .await?;
        result["transport"] = json!("http");
        result["fallback"] = json!(fallback);
        if let Some(c) = &mut control {
            c.inbox.finish(false, c.persist)?;
            result["steering"] = c.inbox.snapshot();
            result["previous_usage"] = json!([]);
        }
        Ok(result)
    }
    #[allow(clippy::too_many_arguments)]
    async fn run_wire(
        &self,
        ws: &mut WebSocketStream<reqwest::Upgraded>,
        wire: String,
        start: Instant,
        bounds: Bounds,
        cancel: &mut watch::Receiver<bool>,
        mut control: Option<SteerControl<'_>>,
        mut observer: Option<&mut provider::LiveObserver<'_>>,
    ) -> Result<Value> {
        bounded(
            ws.send(Message::Text(wire.into())),
            remaining(start, bounds)?.min(bounds.idle),
            cancel,
            "StreamInterrupted",
        )
        .await?
        .map_err(|_| {
            Failure::new(
                "StreamInterrupted",
                "WebSocket request send failed; delivery is ambiguous",
            )
        })?;
        let mut decoder = Responses::default();
        let mut activity = Instant::now();
        let mut current: Option<String> = None;
        let mut response_ids = HashSet::new();
        let mut ack_ids = HashSet::new();
        let mut streaming = true;
        let mut last: Option<Value> = None;
        let mut outputs = Vec::new();
        let mut events = Vec::new();
        let mut consumed = Vec::new();
        let mut usage = Vec::new();
        let mut input_open = control.is_some();
        let mut bytes = 0usize;
        let mut count = 0usize;
        loop {
            let idle = bounds.idle.saturating_sub(activity.elapsed());
            if idle.is_zero() {
                return Err(Failure::new("StreamInterrupted", "WebSocket stalled"));
            }
            if streaming
                && let (Some(c), Some(id)) = (&mut control, &current)
                && let Some(input) = c.inbox.next_send(c.persist)?
            {
                // The intent is durable before a byte of the steer is sent.
                let request =
                    json!({"type":"response.steer","previous_response_id":id,"input":input.text});
                bounded(
                    ws.send(Message::Text(request.to_string().into())),
                    remaining(start, bounds)?.min(idle),
                    cancel,
                    "StreamInterrupted",
                )
                .await?
                .map_err(|_| {
                    Failure::new("StreamInterrupted", "WebSocket steer delivery is ambiguous")
                })?;
            }
            let limit =
                remaining(start, bounds)?.min(bounds.idle.saturating_sub(activity.elapsed()));
            let frame = if input_open {
                let c = control.as_mut().expect("input_open requires control");
                tokio::select! {
                    biased;
                    v=bounded(ws.next(),limit,cancel,"StreamInterrupted")=>v?,
                    input=c.receiver.recv()=>{
                        if let Some(input)=input {
                            if self.credential.token().is_some_and(|s|input.text.contains(s)||input.id.contains(s)){
                                return Err(Failure::new("Configuration","credential must not appear in steering inbox"));
                            }
                            c.inbox.enqueue(input,c.persist)?;
                        } else {input_open=false;}
                        continue;
                    }
                }
            } else {
                bounded(ws.next(), limit, cancel, "StreamInterrupted").await?
            };
            let msg = frame.and_then(|r| r.ok()).ok_or_else(|| {
                Failure::new(
                    "StreamInterrupted",
                    "WebSocket closed before completion; delivery is ambiguous",
                )
            })?;
            match msg {
                Message::Text(text) => {
                    bytes = bytes.saturating_add(text.len());
                    count += 1;
                    if bytes > 16_000_000 || count > 100_000 {
                        return Err(Failure::new(
                            "Limit",
                            "WebSocket response chain exceeds limit",
                        ));
                    }
                    let v: Value = serde_json::from_str(&text)
                        .map_err(|_| Failure::new("Protocol", "invalid WebSocket JSON"))?;
                    if !v.is_object() {
                        return Err(Failure::new("Protocol", "WebSocket event is not an object"));
                    }
                    if self
                        .credential
                        .token()
                        .is_some_and(|s| contains_secret(&v, s))
                    {
                        return Err(Failure::new(
                            "Protocol",
                            "provider response echoed credential material",
                        ));
                    }
                    let kind = v["type"].as_str().unwrap_or("");
                    if matches!(kind, "response.steer.accepted" | "response.steer.failed") {
                        let c = control
                            .as_mut()
                            .ok_or_else(|| Failure::new("Protocol", "unexpected steering event"))?;
                        if v["steer"]["previous_response_id"]
                            .as_str()
                            .is_some_and(|id| current.as_deref() != Some(id))
                        {
                            return Err(Failure::new(
                                "Protocol",
                                "steer acknowledgement for another response",
                            ));
                        }
                        if let Some(id) = v["steer"]["id"].as_str()
                            && (id.is_empty() || !ack_ids.insert(id.to_owned()))
                        {
                            return Err(Failure::new(
                                "Protocol",
                                "duplicate steer acknowledgement",
                            ));
                        }
                        c.inbox.ack(kind == "response.steer.accepted", c.persist)?;
                        activity = Instant::now();
                    } else {
                        if kind == "response.created"
                            && let Some(c) = &mut control
                        {
                            let id = v["response"]["id"]
                                .as_str()
                                .filter(|id| !id.is_empty() && id.len() <= 256)
                                .ok_or_else(|| Failure::new("Protocol", "missing response ID"))?;
                            if !response_ids.insert(id.to_owned()) {
                                return Err(Failure::new("Protocol", "duplicate response ID"));
                            }
                            if current.is_some() {
                                if streaming {
                                    return Err(Failure::new(
                                        "Protocol",
                                        "continuation before terminal response",
                                    ));
                                }
                                let input = c.inbox.continuation(c.persist)?;
                                outputs.push(crate::agent_fixture::user(
                                    Protocol::Responses,
                                    &input.text,
                                ));
                                consumed.push(input.text);
                                usage.push(
                                    last.as_ref().expect("terminal checked")["usage"].clone(),
                                );
                            }
                            current = Some(id.to_owned());
                            streaming = true;
                        }
                        if !streaming {
                            return Err(Failure::new(
                                "Protocol",
                                "unexpected event after terminal response",
                            ));
                        }
                        let before = decoder.observed.len();
                        decoder.feed(format!("data: {}\n\n", v).as_bytes())?;
                        provider::publish_deltas(&decoder.observed[before..], &mut observer)?;
                        if decoder.take_activity() {
                            activity = Instant::now();
                        }
                        if decoder.is_finished() {
                            let (response, observed) = std::mem::take(&mut decoder).finish()?;
                            let validated = provider::validate(response)?;
                            if current.as_deref().is_some_and(|id| {
                                validated["id"].as_str().is_some_and(|got| got != id)
                            }) {
                                return Err(Failure::new(
                                    "Protocol",
                                    "terminal response ID mismatch",
                                ));
                            }
                            if let Some(items) = validated["output"].as_array() {
                                outputs.extend(items.iter().cloned());
                            }
                            events.extend(observed);
                            last = Some(validated);
                            streaming = false;
                        }
                    }
                    if !streaming {
                        let terminal = last.as_ref().expect("terminal checked");
                        let calls = terminal["output"].as_array().is_some_and(|items| {
                            items.iter().any(|i| i["type"] == "function_call")
                        });
                        if calls || control.as_ref().is_none_or(|c| !c.inbox.waiting()) {
                            let mut final_response = last.take().expect("terminal checked");
                            if let Some(c) = &mut control {
                                c.inbox.finish(calls, c.persist)?;
                                final_response["output"] = json!(outputs);
                                final_response["_steered"] = json!(consumed);
                                return Ok(
                                    json!({"response":final_response,"events":events,"transport":"websocket","fallback":null,
                                    "previous_usage":usage,"steering":c.inbox.snapshot()}),
                                );
                            }
                            return Ok(
                                json!({"response":final_response,"events":events,"transport":"websocket","fallback":null}),
                            );
                        }
                    }
                }
                Message::Ping(_) => {
                    bounded(
                        ws.flush(),
                        remaining(start, bounds)?.min(idle),
                        cancel,
                        "StreamInterrupted",
                    )
                    .await?
                    .map_err(|_| Failure::new("StreamInterrupted", "WebSocket pong failed"))?;
                }
                Message::Pong(_) => {}
                Message::Close(_) => {
                    return Err(Failure::new(
                        "StreamInterrupted",
                        "WebSocket closed before completion; delivery is ambiguous",
                    ));
                }
                _ => {
                    return Err(Failure::new(
                        "Protocol",
                        "unexpected WebSocket binary frame",
                    ));
                }
            }
        }
    }
}
