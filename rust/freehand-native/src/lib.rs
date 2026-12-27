//! Standalone, offline Workbench migration checkpoint. No user storage or provider access.
#![forbid(unsafe_code)]

use axum::{
    Router,
    body::Body,
    extract::{Query, State},
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    convert::Infallible,
    io,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{oneshot, watch},
};
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

const VERSION: &str = env!("CARGO_PKG_VERSION");
const SESSION: &str = "native-fixture";
const TICKET_TTL: Duration = Duration::from_secs(1800);

pub fn version() -> &'static str {
    VERSION
}

/// Uses exactly the gated Rust history implementation, not a Python subprocess.
pub fn inspect_history(data: Value) -> Result<Value, String> {
    let items = session_history_rs::port::transcript_items(data)?;
    let title = session_history_rs::port::first_user_title(json!(items))?;
    Ok(json!({"title":title,"items":items}))
}

fn token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn same_secret(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq;
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

struct Fixture {
    addr: SocketAddr,
    token: String,
    tickets: std::sync::Mutex<HashMap<String, (String, Instant)>>,
    history: Value,
    closing: watch::Receiver<bool>,
}

impl Fixture {
    fn own_host(&self, h: &HeaderMap) -> bool {
        let port = self.addr.port();
        let check = |value: &str| {
            value == format!("127.0.0.1:{port}") || value == format!("localhost:{port}")
        };
        h.get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .is_some_and(check)
            && h.get(header::ORIGIN).is_none_or(|v| {
                v.to_str()
                    .ok()
                    .and_then(|v| v.strip_prefix("http://"))
                    .is_some_and(check)
            })
    }
    fn bearer(&self, headers: &HeaderMap) -> bool {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|v| same_secret(v, &self.token))
    }
    fn ticket(&self, given: Option<&String>, path: &str) -> bool {
        let Some(given) = given else {
            return false;
        };
        let tickets = self.tickets.lock().expect("ticket lock");
        tickets.get(given).is_some_and(|(scope, expiry)| {
            Instant::now() < *expiry
                && (scope == path
                    || scope == "/api/sessions/native-fixture/"
                        && path == "/api/sessions/native-fixture/events")
        })
    }
    fn issue(&self, scope: &str) -> io::Result<String> {
        let mut tickets = self.tickets.lock().expect("ticket lock");
        let now = Instant::now();
        tickets.retain(|_, (_, expiry)| *expiry > now);
        if tickets.len() >= 128 {
            return Err(io::Error::other("Too many active fixture tickets"));
        }
        let value = token()?;
        tickets.insert(value.clone(), (scope.to_owned(), now + TICKET_TTL));
        Ok(value)
    }
    fn state(&self) -> Value {
        json!({"id":SESSION,"title":self.history["title"],"cwd":null,"project":null,"busy":false,
            "stopping":false,"elsewhere":false,"pinned":false,"archived":false,"model":"offline-fixture",
            "reasoning_effort":null,"efforts":[],"provider":"offline-fixture","models_scope":"offline-fixture",
            "connection":"current","service":"Read-only migration fixture","context_tokens":0,"context_window":null,
            "context_share":null,"cost":"","model_calls":0,"commands":0,"items":self.history["items"].as_array().map_or(0,Vec::len),
            "steer":false,"undo_off":true,"queued":[],"questions":[],"queued_messages":[],"pending":{},
            "progress_updates":false,"next_question":false,"image_max_bytes":0})
    }
    fn overview(&self) -> Value {
        let row = json!({"id":SESSION,"title":self.history["title"],"updated":0,"asked":0,
            "project":"No project","branch":"","calls":0,"busy":false,"question_count":0,"pinned":false,"archived":false});
        json!({"version":VERSION,"message_modes":[],"cwd":null,"home":"","sessions":[row.clone()],
            "no_project":{"path":null,"name":"No project","missing":false,"sessions":[row],"count":1,"archived":0},
            "projects":[],"projects_total":0,"pinned":[],"trust":null,"project":null,"theme":"dark","show_thinking":"full",
            "ready":false,"git":false,"image_input_max":0,"image_max_bytes":0,"model":"offline-fixture",
            "models_scope":"offline-fixture","connection":"current","connection_names":{},"service":"Read-only migration fixture",
            "efforts":[],"default_efforts":[]})
    }
    fn events(&self) -> Value {
        // The sample contains only user/assistant text, never tool outputs or executable content.
        let items = self.history["items"].as_array().unwrap();
        json!(
            items
                .iter()
                .filter_map(|item| {
                    let role = item["role"].as_str()?;
                    if !matches!(role, "user" | "assistant") {
                        return None;
                    }
                    let content = item["content"].as_str()?;
                    Some(json!({"type":role,"text":content}))
                })
                .collect::<Vec<_>>()
        )
    }
}

fn response(status: StatusCode, content_type: &str, body: impl Into<Body>) -> Response {
    let mut out = Response::new(body.into());
    *out.status_mut() = status;
    out.headers_mut()
        .insert(header::CONTENT_TYPE, content_type.parse().unwrap());
    out.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    out.headers_mut()
        .insert("x-content-type-options", "nosniff".parse().unwrap());
    out.headers_mut()
        .insert("referrer-policy", "no-referrer".parse().unwrap());
    out
}
fn json_response(status: StatusCode, value: Value) -> Response {
    response(status, "application/json; charset=utf-8", value.to_string())
}
fn error(status: StatusCode, message: &str, code: &str) -> Response {
    json_response(status, json!({"error":message,"code":code}))
}
fn ok(value: Value) -> Response {
    json_response(StatusCode::OK, value)
}

async fn handle(
    State(f): State<Arc<Fixture>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let path = uri.path();
    if !f.own_host(&headers) {
        return error(
            StatusCode::FORBIDDEN,
            "Not this server's host.",
            "forbidden",
        );
    }
    let page = path == "/" || path == "/pane";
    if method == Method::GET
        && let Some((_, bytes, kind)) = ASSETS
            .iter()
            .find(|asset| asset.0 == if page { "/" } else { path })
    {
        if page
            && query
                .get("token")
                .is_some_and(|value| !same_secret(value, &f.token))
        {
            return error(
                StatusCode::FORBIDDEN,
                "This link is not valid for the running server.",
                "forbidden",
            );
        }
        let body = if page {
            String::from_utf8_lossy(bytes)
                .replacen(
                    "<html lang=\"en\">",
                    "<html lang=\"en\" data-theme=\"dark\">",
                    1,
                )
                .into_bytes()
        } else {
            bytes.to_vec()
        };
        let mut out = response(StatusCode::OK, kind, body);
        // The fixture is strictly offline: no external image links, sockets, frames or remote scripts.
        let parent = if path == "/pane" { "'self'" } else { "'none'" };
        let csp = format!(
            "default-src 'self'; img-src 'self' data: blob:; frame-src 'self' blob:; frame-ancestors {parent}; form-action 'none'; base-uri 'none'"
        );
        out.headers_mut()
            .insert("content-security-policy", csp.parse().unwrap());
        return out;
    }
    let allowed =
        f.bearer(&headers) || method == Method::GET && f.ticket(query.get("ticket"), path);
    if !allowed {
        return error(
            StatusCode::FORBIDDEN,
            "Open Freehand with the address printed at startup.",
            "forbidden",
        );
    }
    if method != Method::GET {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Offline migration fixture: changes and model execution are unavailable.",
            "not_implemented",
        );
    }
    let issue = |scope: &str| match f.issue(scope) {
        Ok(ticket) => ok(json!({"ticket":ticket,"expires_in":TICKET_TTL.as_secs()})),
        Err(_) => error(
            StatusCode::TOO_MANY_REQUESTS,
            "Temporary ticket limit reached.",
            "ticket_limit",
        ),
    };
    match path {
        "/api/ping" => ok(
            json!({"build":"native-fixture","version":VERSION,"busy":false,"pid":std::process::id()}),
        ),
        "/api/state" => ok(f.overview()),
        "/api/models" => ok(
            json!({"models":[],"current":"offline-fixture","models_scope":"offline-fixture","efforts":{}}),
        ),
        "/api/commands" => ok(json!({"commands":[]})),
        "/api/ticket" => {
            if !f.bearer(&headers) {
                return error(StatusCode::FORBIDDEN, "Bearer required.", "forbidden");
            }
            match query.get("scope").map(String::as_str) {
                Some(scope @ ("/api/workbench/bootstrap.js" | "/api/sessions/native-fixture/")) => {
                    issue(scope)
                }
                _ => error(
                    StatusCode::BAD_REQUEST,
                    "That scope cannot receive a ticket.",
                    "error",
                ),
            }
        }
        "/api/workbench/bootstrap.js" => response(
            StatusCode::OK,
            "text/javascript; charset=utf-8",
            "window.freehandSavedState={};",
        ),
        "/api/sessions/native-fixture" => {
            if query.contains_key("before") || query.get("history").is_some_and(|h| h == "sent") {
                return error(StatusCode::BAD_REQUEST, "Invalid history cursor.", "error");
            }
            match f.issue("/api/sessions/native-fixture/") {
                Ok(ticket) => ok(
                    json!({"state":f.state(),"history":f.events(),"said":"","seq":0,"returned":[],
                    "asset_ticket":ticket,"asset_ticket_expires_in":TICKET_TTL.as_secs()}),
                ),
                Err(_) => error(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Temporary ticket limit reached.",
                    "ticket_limit",
                ),
            }
        }
        "/api/sessions/native-fixture/events" => {
            let hello = Event::default()
                .data(json!({"type":"hello","state":f.state(),"seq":0}).to_string());
            // No user state changes; keep the stream open without inventing live model activity.
            let mut closing = f.closing.clone();
            let events = futures_util::stream::once(async move { Ok::<_, Infallible>(hello) })
                .chain(futures_util::stream::pending())
                .take_until(async move {
                    let _ = closing.wait_for(|stop| *stop).await;
                });
            Sse::new(events)
                .keep_alive(
                    KeepAlive::new()
                        .interval(Duration::from_secs(15))
                        .text("fixture"),
                )
                .into_response()
        }
        _ => error(
            StatusCode::NOT_IMPLEMENTED,
            "Not yet migrated in the offline fixture.",
            "not_implemented",
        ),
    }
}

/// Owns the native server; dropping it signals shutdown. No Python, child process or provider.
pub struct NativeServer {
    pub address: String,
    stop: Option<oneshot::Sender<()>>,
}
impl Drop for NativeServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

pub async fn start_fixture() -> io::Result<NativeServer> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let token = token()?;
    let history = inspect_history(json!({"items":[
        {"role":"user","content":"Offline Rust migration fixture"},
        {"role":"assistant","content":"This conversation is a local sample. No AI provider has been called."}
    ]})).map_err(io::Error::other)?;
    let (shutdown, closing) = watch::channel(false);
    let fixture = Arc::new(Fixture {
        addr,
        token: token.clone(),
        tickets: Default::default(),
        history,
        closing,
    });
    let app = Router::new().fallback(handle).with_state(fixture);
    let (stop, done) = oneshot::channel();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = done.await;
                let _ = shutdown.send(true);
            })
            .await;
    });
    Ok(NativeServer {
        address: format!("http://{addr}/?token={token}"),
        stop: Some(stop),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tickets_expire_and_cannot_change_scope() {
        let (_tx, closing) = watch::channel(false);
        let fixture = Fixture {
            addr: "127.0.0.1:1234".parse().unwrap(),
            token: token().unwrap(),
            tickets: Default::default(),
            history: json!({}),
            closing,
        };
        let session = fixture.issue("/api/sessions/native-fixture/").unwrap();
        assert!(fixture.ticket(Some(&session), "/api/sessions/native-fixture/events"));
        assert!(!fixture.ticket(Some(&session), "/api/state"));
        assert!(!fixture.ticket(Some(&session), "/api/sessions/native-fixture/file"));
        fixture.tickets.lock().unwrap().get_mut(&session).unwrap().1 =
            Instant::now() - Duration::from_secs(1);
        assert!(!fixture.ticket(Some(&session), "/api/sessions/native-fixture/events"));
        for _ in 0..128 {
            fixture.issue("/api/workbench/bootstrap.js").unwrap();
        }
        assert!(fixture.issue("/api/workbench/bootstrap.js").is_err());
    }

    #[tokio::test]
    async fn lifecycle_stops_listening_after_owner_drops() {
        let server = start_fixture().await.unwrap();
        let address = server.address.split('/').nth(2).unwrap().to_owned();
        assert!(tokio::net::TcpStream::connect(&address).await.is_ok());
        drop(server);
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(&address).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("service continued listening");
    }
}
