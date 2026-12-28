//! Responses WebSocket upgrade over the same origin-bound HTTPS/TLS client.
//! An upgrade is side-effect free. Once response.create might have been sent,
//! a disconnect is ambiguous and must never trigger a fallback or retry here.
#![forbid(unsafe_code)]
use crate::provider::{self, Bounds, Failure, Protocol, Responses, Result, bounded};
use crate::transport::{Credential, HttpsTransport, contains_secret, make_headers};
use futures_util::{SinkExt, StreamExt};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{sync::watch, time::Instant};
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
        mut cancel: watch::Receiver<bool>,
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
                    let result=async {
                        bounded(ws.send(Message::Text(wire.into())),remaining(start,bounds)?.min(bounds.idle),&mut cancel,"StreamInterrupted")
                            .await?.map_err(|_|Failure::new("StreamInterrupted","WebSocket request send failed; delivery is ambiguous"))?;
                        let mut decoder=Responses::default();
                        let mut activity=Instant::now();
                        loop {
                            let idle=bounds.idle.saturating_sub(activity.elapsed());
                            if idle.is_zero() {return Err(Failure::new("StreamInterrupted","WebSocket stalled"));}
                            let frame=bounded(ws.next(),remaining(start,bounds)?.min(idle),&mut cancel,"StreamInterrupted").await?;
                            let msg=frame.and_then(|r|r.ok()).ok_or_else(||Failure::new("StreamInterrupted","WebSocket closed before completion; delivery is ambiguous"))?;
                            match msg {
                                Message::Text(text) => {
                                    let v:Value=serde_json::from_str(&text).map_err(|_|Failure::new("Protocol","invalid WebSocket JSON"))?;
                                    if !v.is_object(){return Err(Failure::new("Protocol","WebSocket event is not an object"));}
                                    // Decode the same event grammar as HTTPS SSE.
                                    decoder.feed(format!("data: {}\n\n",v).as_bytes())?;
                                    if decoder.take_activity(){activity=Instant::now();}
                                    if decoder.is_finished(){
                                        let (response,events)=decoder.finish()?;
                                        let validated=provider::validate(response)?;
                                        return Ok(json!({"response":validated,"events":events,"transport":"websocket","fallback":null}));
                                    }
                                }
                                Message::Ping(_) => {
                                    // Tungstenite queued the mandatory pong; flush it without resetting the idle deadline.
                                    bounded(ws.flush(),remaining(start,bounds)?.min(idle),&mut cancel,"StreamInterrupted").await?
                                        .map_err(|_|Failure::new("StreamInterrupted","WebSocket pong failed"))?;
                                }
                                Message::Pong(_) => {}
                                Message::Close(_) => return Err(Failure::new("StreamInterrupted","WebSocket closed before completion; delivery is ambiguous")),
                                _ => return Err(Failure::new("Protocol","unexpected WebSocket binary frame")),
                            }
                        }
                    }.await;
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
        let response = self
            .transport
            .call(
                self.credential,
                self.session,
                body,
                Bounds {
                    idle: bounds.idle,
                    total: remaining(start, bounds)?,
                },
                cancel,
            )
            .await?;
        Ok(json!({"response":response,"transport":"http","fallback":fallback}))
    }
}
