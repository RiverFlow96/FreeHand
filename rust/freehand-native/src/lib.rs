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

pub mod accounts;
mod acp_history;
pub mod agent_fixture;
mod anthropic;
pub mod bash_adapter;
mod bound_workspace;
mod chat;
mod files;
pub mod gitgraph;
pub mod lab;
mod lab_http;
pub mod legacy_store;
mod pictures;
pub mod process_fixture;
mod projects;
pub mod provider;
pub mod quota;
pub mod sandbox;
pub mod session_route;
pub mod sessions;
pub mod session_import;
mod history_import;
mod image_import;
mod settings;
pub mod steering;
pub mod transport;
pub mod websocket;
mod workspace_fixture;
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

/// Build a production-shaped Responses body without touching authentication, files or network.
/// Account routes are supplied as an ordered list of pairs, not a credential store.
pub fn build_responses_request(mut spec: Value) -> Result<Value, String> {
    if let Some(routes) = spec.get("account_routes") {
        let model = spec["model"].as_str().ok_or("model must be a string")?;
        spec["model"] = json!(responses_request_rs::port::deployment_name(
            model.to_owned(),
            routes.clone()
        )?);
    }
    responses_request_rs::port::build_response_request(spec)
}

/// Build Chat/Anthropic request bodies from normalized, already materialized JSON.
/// No transport, credential access or file materialization happens here.
pub fn build_other_request(protocol: provider::Protocol, mut spec: Value) -> Result<Value, String> {
    if matches!(protocol, provider::Protocol::Responses) {
        return build_responses_request(spec);
    }
    if !spec.is_object() {
        return Err("request spec must be an object".into());
    }
    let original = spec["model"].as_str().unwrap_or("").to_owned();
    if spec.get("original_model").is_none() {
        spec["original_model"] = json!(original);
    }
    if let Some(routes) = spec.get("account_routes") {
        if !spec["model"].is_string() {
            return Err("model must be a string".into());
        }
        spec["model"] = json!(responses_request_rs::port::deployment_name(
            original.clone(),
            routes.clone()
        )?);
    }
    if matches!(protocol, provider::Protocol::Chat) {
        if spec.get("raw").is_none() {
            spec["raw"] = json!(original.to_lowercase());
        }
        if spec.get("slug").is_none() {
            let raw = spec["raw"].as_str().ok_or("raw must be a string")?;
            spec["slug"] = json!(
                raw.rsplit('/')
                    .next()
                    .unwrap_or(raw)
                    .split('@')
                    .next()
                    .unwrap_or(raw)
            );
        }
        return other_requests_rs::port::build_chat_request(spec);
    }
    let items = spec.get("items").cloned().unwrap_or(json!([]));
    spec["items"] = json!(other_requests_rs::port::anthropic_history(items)?);
    let ends = spec.get("request_ends").cloned();
    let mut params = other_requests_rs::port::build_anthropic_request(spec)?;
    // Optional final wire shaping: the SDK originally marked the last
    // cacheable message of earlier requests immediately before send.
    if let Some(ends) = ends {
        let points = cache_points_rs::port::cache_points(ends, params["messages"].clone())?;
        params["messages"] = json!(cache_points_rs::port::mark_cache_points(
            params["messages"].clone(),
            json!(points)
        )?);
    }
    Ok(params)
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

struct WsFixture {
    transport: transport::HttpsTransport,
    credential: transport::Credential,
}

struct Fixture {
    addr: SocketAddr,
    token: String,
    tickets: std::sync::Mutex<HashMap<String, (String, Instant)>>,
    history: Value,
    store: Option<Arc<sessions::Sessions>>,
    lab: Option<Arc<std::sync::Mutex<lab::Lab>>>,
    provider_port: Option<u16>,
    agent_mode: bool,
    process_workspace: Option<process_fixture::Workspace>,
    workspace_mode: bool,
    provider_gate: tokio::sync::Mutex<()>,
    quota: Option<Arc<quota::QuotaService>>,
    ws: Option<Arc<WsFixture>>,
    bound: Option<Arc<accounts::BoundAgent>>,
    git: Option<Arc<gitgraph::WorkspaceGit>>,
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
                    || scope.starts_with("/api/sessions/")
                        && path.strip_prefix(scope).is_some_and(|rest| {
                            rest == "events"
                                || (rest == "file" && self.lab.is_some())
                                || rest
                                    .strip_prefix("images/")
                                    .is_some_and(|name| !name.contains('/'))
                        }))
        })
    }
    fn issue(&self, scope: &str) -> io::Result<String> {
        self.issue_held(scope, None)
    }
    fn issue_held(&self, scope: &str, held: Option<&String>) -> io::Result<String> {
        let mut tickets = self.tickets.lock().expect("ticket lock");
        let now = Instant::now();
        tickets.retain(|_, (_, expiry)| *expiry > now);
        // A valid held ticket keeps already-rendered image and SSE URLs valid.
        // Reuse a live ticket for the same scope on repeated authenticated opens.
        let existing = held
            .filter(|ticket| tickets.get(*ticket).is_some_and(|(s, _)| s == scope))
            .cloned()
            .or_else(|| {
                tickets
                    .iter()
                    .find(|(_, (s, _))| s == scope)
                    .map(|(t, _)| t.clone())
            });
        if let Some(value) = existing {
            tickets.insert(value.clone(), (scope.to_owned(), now + TICKET_TTL));
            return Ok(value);
        }
        if tickets.len() >= 128 {
            return Err(io::Error::other("Too many active fixture tickets"));
        }
        let value = token()?;
        tickets.insert(value.clone(), (scope.to_owned(), now + TICKET_TTL));
        Ok(value)
    }
    fn has_session(&self, id: &str) -> bool {
        sessions::valid_id(id)
            && self
                .store
                .as_ref()
                .map_or(id == SESSION, |s| s.contains(id))
    }
    fn valid_scope(&self, scope: &str) -> bool {
        scope == "/api/workbench/bootstrap.js"
            || scope
                .strip_prefix("/api/sessions/")
                .and_then(|s| s.strip_suffix('/'))
                .is_some_and(|id| self.has_session(id))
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
    request: axum::extract::Request,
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
            "Open Threadcrest with the address printed at startup.",
            "forbidden",
        );
    }
    if f.lab.is_some() {
        return lab_http::handle(f, method, path, headers, query, request.into_body()).await;
    }
    if method != Method::GET {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Offline migration fixture: changes and model execution are unavailable.",
            "not_implemented",
        );
    }
    let issue = |scope: &str| match f.issue_held(scope, query.get("held")) {
        Ok(ticket) => ok(json!({"ticket":ticket,"expires_in":TICKET_TTL.as_secs()})),
        Err(_) => error(
            StatusCode::TOO_MANY_REQUESTS,
            "Temporary ticket limit reached.",
            "ticket_limit",
        ),
    };
    if let Some(store) = &f.store
        && let Some(rest) = path.strip_prefix("/api/sessions/")
    {
        let pieces: Vec<_> = rest.split('/').collect();
        let id = pieces[0];
        if !f.has_session(id) {
            return error(StatusCode::NOT_FOUND, "No such session.", "error");
        }
        let store = Arc::clone(store);
        let id = id.to_owned();
        match pieces.as_slice() {
            [_] => {
                let mode = query.get("history").cloned().unwrap_or_default();
                let before = query.get("before").cloned().unwrap_or_default();
                if (mode == "sent" || !before.is_empty()) && !valid_cursor(&before) {
                    return error(StatusCode::BAD_REQUEST, "Invalid history cursor.", "error");
                }
                let id_copy = id.clone();
                let paginate = !before.is_empty() || mode == "sent";
                let result = tokio::task::spawn_blocking(move || {
                    let mut page = store.page(&id_copy, &mode, &before)?;
                    if !paginate {
                        page["state"] = store.state(&id_copy)?;
                        page["seq"] = json!(0);
                        page["said"] = json!("");
                        page["returned"] = json!([]);
                    }
                    Ok::<_, io::Error>(page)
                })
                .await;
                return match result {
                    Ok(Ok(mut data)) => {
                        if !paginate {
                            let scope = format!("/api/sessions/{id}/");
                            let Ok(ticket) = f.issue(&scope) else {
                                return error(
                                    StatusCode::TOO_MANY_REQUESTS,
                                    "Temporary ticket limit reached.",
                                    "ticket_limit",
                                );
                            };
                            data["asset_ticket"] = json!(ticket);
                            data["asset_ticket_expires_in"] = json!(TICKET_TTL.as_secs());
                        }
                        ok(data)
                    }
                    Ok(Err(e)) => snapshot_error(e),
                    Err(_) => error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Snapshot read failed.",
                        "error",
                    ),
                };
            }
            [_, "events"] => {
                return match tokio::task::spawn_blocking(move || store.state(&id)).await {
                    Ok(Ok(state)) => event_stream(&f, state),
                    Ok(Err(e)) => snapshot_error(e),
                    Err(_) => error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Snapshot read failed.",
                        "error",
                    ),
                };
            }
            [_, "images", name] => {
                let name = name.to_string();
                return match tokio::task::spawn_blocking(move || store.image(&id, &name)).await {
                    Ok(Ok((data, kind))) => response(StatusCode::OK, kind, data),
                    Ok(Err(e)) => snapshot_error(e),
                    Err(_) => error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Snapshot read failed.",
                        "error",
                    ),
                };
            }
            _ => {
                return error(
                    StatusCode::NOT_IMPLEMENTED,
                    "Not yet migrated in the snapshot reader.",
                    "not_implemented",
                );
            }
        }
    }
    match path {
        "/api/ping" => ok(
            json!({"build":"native-fixture","version":VERSION,"busy":false,"pid":std::process::id()}),
        ),
        "/api/state" => ok(f
            .store
            .as_ref()
            .map_or_else(|| f.overview(), |s| s.overview(&query))),
        "/api/models" => ok(
            json!({"models":[],"current":"offline-fixture","models_scope":"offline-fixture","efforts":{}}),
        ),
        "/api/commands" => ok(json!({"commands":[]})),
        "/api/ticket" => {
            if !f.bearer(&headers) {
                return error(StatusCode::FORBIDDEN, "Bearer required.", "forbidden");
            }
            match query.get("scope").map(String::as_str) {
                Some(scope) if f.valid_scope(scope) => issue(scope),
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
        "/api/sessions/native-fixture/events" => event_stream(&f, f.state()),
        _ => error(
            StatusCode::NOT_IMPLEMENTED,
            "Not yet migrated in the offline fixture.",
            "not_implemented",
        ),
    }
}

fn valid_cursor(s: &str) -> bool {
    s.split_once(':').is_some_and(|(a, b)| {
        !a.is_empty()
            && !b.is_empty()
            && a.len() <= 12
            && b.len() <= 20
            && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit())
    })
}
fn snapshot_error(e: io::Error) -> Response {
    match e.kind() {
        io::ErrorKind::NotFound => error(StatusCode::NOT_FOUND, "No such session file.", "error"),
        io::ErrorKind::WouldBlock => error(
            StatusCode::CONFLICT,
            "Conversation changed. Reopen it to see earlier messages.",
            "history_changed",
        ),
        io::ErrorKind::Unsupported => error(
            StatusCode::NOT_IMPLEMENTED,
            &e.to_string(),
            "not_implemented",
        ),
        _ => error(
            StatusCode::BAD_REQUEST,
            "Snapshot is invalid or unreadable.",
            "error",
        ),
    }
}
fn event_stream(f: &Fixture, state: Value) -> Response {
    let hello = Event::default().data(json!({"type":"hello","state":state,"seq":0}).to_string());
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
                .text("snapshot"),
        )
        .into_response()
}

/// Owns the native server; dropping it signals shutdown. No Python, child process or provider.
pub struct NativeServer {
    pub address: String,
    stop: Option<oneshot::Sender<()>>,
    acp_history: Option<(Arc<std::sync::Mutex<lab::Lab>>, Arc<accounts::BoundAgent>)>,
    connected_accounts: Option<(Arc<std::sync::Mutex<lab::Lab>>, Arc<accounts::BoundAgent>)>,
}
/// Held by the separately scoped account manager until its last job exits.
/// The bound actor cannot acquire a new turn while this permit exists.
pub(crate) struct AccountPause(Arc<std::sync::Mutex<lab::Lab>>);
impl Drop for AccountPause {
    fn drop(&mut self) {
        if let Ok(mut lab) = self.0.lock() {
            lab.resume_accounts();
        }
    }
}
impl NativeServer {
    /// Deliberately not an HTTP endpoint: only a trusted desktop menu can
    /// open this separately authorized manager for the pinned auth store.
    pub async fn open_connected_accounts(
        &self,
        launch: accounts::oauth::manager::LaunchContext,
    ) -> io::Result<NativeServer> {
        let (lab, bound) = self
            .connected_accounts
            .clone()
            .ok_or_else(|| io::Error::other("Connected account manager unavailable"))?;
        if bound.synthetic() {
            return Err(io::Error::other(
                "Live account management is unavailable in a fixture",
            ));
        }
        lab.lock()
            .map_err(|_| io::Error::other("Session unavailable"))?
            .pause_accounts(&launch.state)?;
        let permit = AccountPause(lab);
        accounts::oauth::manager::connected(bound, permit, launch).await
    }

    /// Only the local ACP adapter can request this complete, unclipped snapshot.
    pub async fn acp_history(&self, sid: String) -> io::Result<Vec<Value>> {
        let (lab, bound) = self
            .acp_history
            .clone()
            .ok_or_else(|| io::Error::other("ACP history unavailable"))?;
        tokio::task::spawn_blocking(move || {
            let lab = lab
                .lock()
                .map_err(|_| io::Error::other("Session unavailable"))?;
            let workspace = bound
                .workspace()
                .ok_or_else(|| io::Error::other("ACP workspace unavailable"))?;
            workspace.verify_root()?;
            let rows = lab.acp_history(&sid)?;
            workspace.verify_root()?;
            bound
                .check_selected_value(&json!(rows))
                .map_err(io::Error::other)?;
            Ok(rows)
        })
        .await
        .map_err(io::Error::other)?
    }
}
impl Drop for NativeServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

pub async fn start_fixture() -> io::Result<NativeServer> {
    start(StartOptions::default()).await
}
/// Serve an explicitly selected snapshot directory, never the user's default store.
pub async fn start_sessions(path: std::path::PathBuf) -> io::Result<NativeServer> {
    let store = tokio::task::spawn_blocking(move || sessions::Sessions::open(&path))
        .await
        .map_err(io::Error::other)??;
    start(StartOptions {
        store: Some(Arc::new(store)),
        ..Default::default()
    })
    .await
}
pub async fn start_lab(path: std::path::PathBuf) -> io::Result<NativeServer> {
    let lab = tokio::task::spawn_blocking(move || lab::Lab::open(&path))
        .await
        .map_err(io::Error::other)??;
    start(StartOptions {
        lab: Some(Arc::new(std::sync::Mutex::new(lab))),
        ..Default::default()
    })
    .await
}
pub async fn start_lab_provider(path: std::path::PathBuf, port: u16) -> io::Result<NativeServer> {
    if port == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid fixture port",
        ));
    }
    let lab = tokio::task::spawn_blocking(move || lab::Lab::open(&path))
        .await
        .map_err(io::Error::other)??;
    start(StartOptions {
        lab: Some(Arc::new(std::sync::Mutex::new(lab))),
        provider_port: Some(port),
        ..Default::default()
    })
    .await
}
pub async fn start_lab_agent(path: std::path::PathBuf, port: u16) -> io::Result<NativeServer> {
    if port == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid fixture port",
        ));
    }
    let lab = tokio::task::spawn_blocking(move || lab::Lab::open(&path))
        .await
        .map_err(io::Error::other)??;
    start(StartOptions {
        lab: Some(Arc::new(std::sync::Mutex::new(lab))),
        provider_port: Some(port),
        agent_mode: true,
        ..Default::default()
    })
    .await
}
pub async fn start_lab_process(path: std::path::PathBuf, port: u16) -> io::Result<NativeServer> {
    if port == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid fixture port",
        ));
    }
    let (lab, workspace) = tokio::task::spawn_blocking(move || {
        if path.exists() && !path.symlink_metadata()?.is_dir() {
            return Err(io::Error::other("fixture root is not a directory"));
        }
        let lab = lab::Lab::open(&path)?;
        let workspace = process_fixture::Workspace::in_lab(&path)?;
        Ok::<_, io::Error>((lab, workspace))
    })
    .await
    .map_err(io::Error::other)??;
    start(StartOptions {
        lab: Some(Arc::new(std::sync::Mutex::new(lab))),
        provider_port: Some(port),
        agent_mode: true,
        process_workspace: Some(workspace),
        ..Default::default()
    })
    .await
}
pub async fn start_lab_workspace(path: std::path::PathBuf, port: u16) -> io::Result<NativeServer> {
    if port == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid fixture port",
        ));
    }
    let (lab, workspace) = tokio::task::spawn_blocking(move || {
        let lab = lab::Lab::open_workspace(&path)?;
        let workspace = process_fixture::Workspace::in_lab(&path)?;
        Ok::<_, io::Error>((lab, workspace))
    })
    .await
    .map_err(io::Error::other)??;
    start(StartOptions {
        lab: Some(Arc::new(std::sync::Mutex::new(lab))),
        provider_port: Some(port),
        agent_mode: true,
        process_workspace: Some(workspace),
        workspace_mode: true,
        ..Default::default()
    })
    .await
}
pub async fn start_lab_quota(
    path: std::path::PathBuf,
    auth_path: std::path::PathBuf,
    spec: Value,
    timeout: Duration,
) -> io::Result<NativeServer> {
    let auth = accounts::AuthLab::open(&auth_path).map_err(io::Error::other)?;
    let service = Arc::new(
        quota::QuotaService::fixture(auth, spec, auth_path, timeout).map_err(io::Error::other)?,
    );
    let lab_service = service.clone();
    let lab = tokio::task::spawn_blocking(move || {
        let mut lab = lab::Lab::open(&path)?;
        lab.enable_quota_fixture(lab_service);
        Ok::<_, io::Error>(lab)
    })
    .await
    .map_err(io::Error::other)??;
    start(StartOptions {
        lab: Some(Arc::new(std::sync::Mutex::new(lab))),
        quota: Some(service),
        ..Default::default()
    })
    .await
}
/// Explicit TLS fixture Workbench. Only a numeric loopback peer with a dedicated
/// CA, no credential and the fixed offline model may be used.
pub async fn start_lab_ws(path: std::path::PathBuf, spec: Value) -> io::Result<NativeServer> {
    let base = spec["base"]
        .as_str()
        .ok_or_else(|| io::Error::other("missing TLS fixture base"))?;
    let origin = spec["approved_origin"]
        .as_str()
        .ok_or_else(|| io::Error::other("missing TLS fixture origin"))?;
    let ca = spec["ca_pem"]
        .as_str()
        .ok_or_else(|| io::Error::other("missing TLS fixture CA"))?;
    if spec.as_object().is_none_or(|o| {
        o.keys()
            .any(|k| !matches!(k.as_str(), "base" | "approved_origin" | "ca_pem"))
    }) {
        return Err(io::Error::other(
            "only synthetic TLS fixture config is allowed",
        ));
    }
    let endpoint =
        transport::ApprovedHttpsEndpoint::new(base, origin, provider::Protocol::Responses)
            .map_err(io::Error::other)?;
    let transport =
        transport::HttpsTransport::local_test(endpoint, ca.as_bytes(), Duration::from_secs(3))
            .map_err(io::Error::other)?;
    let ws = Arc::new(WsFixture {
        transport,
        credential: transport::Credential::None,
    });
    let lab = tokio::task::spawn_blocking(move || {
        let mut lab = lab::Lab::open(&path)?;
        lab.enable_ws_fixture();
        Ok::<_, io::Error>(lab)
    })
    .await
    .map_err(io::Error::other)??;
    start(StartOptions {
        lab: Some(Arc::new(std::sync::Mutex::new(lab))),
        ws: Some(ws),
        ..Default::default()
    })
    .await
}
/// Only separate, explicitly selected, private directories may be used. In
/// particular, never mix the original auth.json directory with session data.
fn bound_paths(state: &std::path::Path, auth: &std::path::Path) -> io::Result<()> {
    let s = legacy_store::root(state).map_err(io::Error::other)?;
    let a = legacy_store::root(auth).map_err(io::Error::other)?;
    let state = state.canonicalize()?;
    let auth = auth.canonicalize()?;
    if state.starts_with(&auth) || auth.starts_with(&state) {
        return Err(io::Error::other(
            "provider authentication and bound conversation directories must be separate",
        ));
    }
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        let (s, a) = (s.dir_metadata()?, a.dir_metadata()?);
        if s.dev() == a.dev() && s.ino() == a.ino() {
            return Err(io::Error::other(
                "provider authentication and bound conversation directories share an identity",
            ));
        }
    }
    Ok(())
}
async fn start_bound_agent(
    path: std::path::PathBuf,
    agent: accounts::BoundAgent,
) -> io::Result<NativeServer> {
    let binding = agent.binding().clone();
    let lab = tokio::task::spawn_blocking(move || lab::Lab::open_bound(&path, binding))
        .await
        .map_err(io::Error::other)??;
    start(StartOptions {
        lab: Some(Arc::new(std::sync::Mutex::new(lab))),
        agent_mode: true,
        bound: Some(Arc::new(agent)),
        ..Default::default()
    })
    .await
}
/// Explicit human launch, text only, selected ChatGPT Responses account. A
/// message sent to the local Workbench can consume the operator's plan quota.
/// Nothing is dispatched on startup; no implicit/default account or project.
pub async fn start_connected_text(
    state: std::path::PathBuf,
    auth: std::path::PathBuf,
    origin: String,
    connection: Option<String>,
    operator_approved: bool,
) -> io::Result<NativeServer> {
    start_connected_mode(
        state,
        auth,
        origin,
        connection,
        None,
        operator_approved,
        false,
        None,
        None,
    )
    .await
}
/// Opt-in development mode: the operator selects an existing private project
/// root; the agent can use only bounded text file operations within it.
pub async fn start_connected_workspace(
    state: std::path::PathBuf,
    auth: std::path::PathBuf,
    origin: String,
    connection: Option<String>,
    workspace: std::path::PathBuf,
    operator_approved: bool,
) -> io::Result<NativeServer> {
    start_connected_mode(
        state,
        auth,
        origin,
        connection,
        Some(workspace),
        operator_approved,
        false,
        None,
        None,
    )
    .await
}
/// Separate explicit operator opt-in for a preselected local Codex account
/// directory and executable. Does not contact the provider on startup.
pub async fn start_connected_with_quota(
    state: std::path::PathBuf,
    auth: std::path::PathBuf,
    origin: String,
    connection: Option<String>,
    workspace: Option<std::path::PathBuf>,
    operator_approved: bool,
    quota: quota::ApprovedQuota,
) -> io::Result<NativeServer> {
    start_connected_mode(
        state,
        auth,
        origin,
        connection,
        workspace,
        operator_approved,
        false,
        Some(quota),
        None,
    )
    .await
}
/// Explicitly approved API-key mode. Unlike ChatGPT plan mode this may
/// incur provider charges; no request is made until a human submits a prompt.
pub async fn start_connected_api_key(
    state: std::path::PathBuf,
    auth: std::path::PathBuf,
    origin: String,
    connection: Option<String>,
    workspace: Option<std::path::PathBuf>,
    operator_approved_api_key: bool,
) -> io::Result<NativeServer> {
    start_connected_mode(
        state,
        auth,
        origin,
        connection,
        workspace,
        operator_approved_api_key,
        true,
        None,
        None,
    )
    .await
}
#[allow(clippy::too_many_arguments)]
pub async fn start_connected_checked(
    state: std::path::PathBuf,
    auth: std::path::PathBuf,
    origin: String,
    connection: Option<String>,
    workspace: Option<std::path::PathBuf>,
    operator_approved: bool,
    api_key: bool,
    quota: Option<quota::ApprovedQuota>,
    expected: String,
) -> io::Result<NativeServer> {
    start_connected_mode(
        state,
        auth,
        origin,
        connection,
        workspace,
        operator_approved,
        api_key,
        quota,
        Some(expected),
    )
    .await
}
pub fn route_fingerprint(route: &Value) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(route.to_string().as_bytes()))
}
#[allow(clippy::too_many_arguments)]
async fn start_connected_mode(
    state: std::path::PathBuf,
    auth: std::path::PathBuf,
    origin: String,
    connection: Option<String>,
    workspace: Option<std::path::PathBuf>,
    operator_approved: bool,
    api_key: bool,
    quota: Option<quota::ApprovedQuota>,
    expected_route: Option<String>,
) -> io::Result<NativeServer> {
    if !operator_approved {
        return Err(io::Error::other(
            "explicit operator approval required for live mode",
        ));
    }
    let agent = tokio::task::spawn_blocking({
        let state = state.clone();
        move || {
            bound_paths(&state, &auth)?;
            let selection = connection
                .map(|id| json!({"connection_id":id}))
                .unwrap_or(json!({}));
            let pinned = legacy_store::LegacyStore::open(&auth)
                .and_then(|store| store.bind(&selection, &origin))
                .map_err(io::Error::other)?;
            if expected_route.as_ref().is_some_and(|digest| digest != &route_fingerprint(&pinned.metadata())) {
                return Err(io::Error::other("Prepared connection changed; prepare a new launch"));
            }
            let mut agent = if api_key {
                accounts::BoundAgent::live_key(pinned, true)
            } else {
                accounts::BoundAgent::live(pinned, true)
            }.map_err(io::Error::other)?;
            if let Some(quota) = quota {
                for dir in [&state, &auth].into_iter().chain(workspace.iter()) {
                    bound_paths(dir, quota.home())?;
                    if quota.executable().starts_with(dir.canonicalize()?) {
                        return Err(io::Error::other("approved Codex executable must be outside the agent's writable directories"));
                    }
                }
                agent = agent.with_quota(quota).map_err(io::Error::other)?;
            }
            if let Some(root) = workspace {
                bound_paths(&state, &root)?;
                bound_paths(&auth, &root)?;
                agent.with_workspace(&root)
            } else {
                Ok(agent)
            }
        }
    })
    .await
    .map_err(io::Error::other)??;
    start_bound_agent(state, agent).await
}
/// Separate new explicit shell mode. The sandbox verifies its actual kernel
/// boundaries in a disposable synthetic workspace before any provider actor
/// can start. The old text/workspace paths do not change.
#[allow(clippy::too_many_arguments)]
pub async fn start_connected_shell(
    state: std::path::PathBuf,
    auth: std::path::PathBuf,
    origin: String,
    connection: Option<String>,
    workspace: std::path::PathBuf,
    api_key: bool,
    operator_approved: bool,
    shell_approved: bool,
    expected_route: Option<String>,
    quota: Option<quota::ApprovedQuota>,
) -> io::Result<NativeServer> {
    if !operator_approved || !shell_approved {
        return Err(io::Error::other(
            "Explicit account and isolated Bash approval required",
        ));
    }
    // No actual model, auth refresh or project mutation during the smoke test.
    let sandbox = sandbox::Sandbox::verified().await?;
    let agent = tokio::task::spawn_blocking({
        let state = state.clone();
        move || {
            bound_paths(&state, &auth)?;
            bound_paths(&state, &workspace)?;
            bound_paths(&auth, &workspace)?;
            let selection = connection
                .map(|id| json!({"connection_id":id}))
                .unwrap_or(json!({}));
            let pinned = legacy_store::LegacyStore::open(&auth)
                .and_then(|s| s.bind(&selection, &origin))
                .map_err(io::Error::other)?;
            if expected_route
                .as_ref()
                .is_some_and(|d| d != &route_fingerprint(&pinned.metadata()))
            {
                return Err(io::Error::other(
                    "Prepared connection changed; prepare another launch",
                ));
            }
            let mut agent = if api_key {
                accounts::BoundAgent::live_key(pinned, true)
            } else {
                accounts::BoundAgent::live(pinned, true)
            }
            .map_err(io::Error::other)?;
            if let Some(quota) = quota {
                for dir in [&state, &auth, &workspace] {
                    bound_paths(dir, quota.home())?;
                    if quota.executable().starts_with(dir.canonicalize()?) {
                        return Err(io::Error::other(
                            "Quota executable must be outside writable project",
                        ));
                    }
                }
                agent = agent.with_quota(quota).map_err(io::Error::other)?;
            }
            agent.with_workspace(&workspace)?.with_shell(sandbox)
        }
    })
    .await
    .map_err(io::Error::other)??;
    start_bound_agent(state, agent).await
}
/// Same actor and pinned request path, but only marked auth fixtures and
/// numeric-loopback TLS peers. No real account or provider is accepted.
pub async fn start_bound_fixture(
    state: std::path::PathBuf,
    auth: std::path::PathBuf,
    spec: Value,
) -> io::Result<NativeServer> {
    start_bound_fixture_mode(state, auth, spec, None).await
}
/// Synthetic counterpart of the opt-in workspace mode. A marked root,
/// marked account fixture and loopback TLS are all compulsory.
pub async fn start_bound_workspace_fixture(
    state: std::path::PathBuf,
    auth: std::path::PathBuf,
    workspace: std::path::PathBuf,
    spec: Value,
) -> io::Result<NativeServer> {
    start_bound_fixture_mode(state, auth, spec, Some(workspace)).await
}
async fn start_bound_fixture_mode(
    state: std::path::PathBuf,
    auth: std::path::PathBuf,
    spec: Value,
    workspace: Option<std::path::PathBuf>,
) -> io::Result<NativeServer> {
    let agent = tokio::task::spawn_blocking({
        let state = state.clone();
        move || {
            bound_paths(&state, &auth)?;
            let agent = accounts::BoundAgent::fixture(&auth, spec).map_err(io::Error::other)?;
            if let Some(root) = workspace {
                bound_paths(&state, &root)?;
                bound_paths(&auth, &root)?;
                agent.with_workspace(&root)
            } else {
                Ok(agent)
            }
        }
    })
    .await
    .map_err(io::Error::other)??;
    start_bound_agent(state, agent).await
}
/// Bind a single explicitly approved repository to a marked offline lab.
pub async fn start_lab_git(
    path: std::path::PathBuf,
    root: std::path::PathBuf,
) -> io::Result<NativeServer> {
    let (lab, git) = tokio::task::spawn_blocking(move || {
        let git = gitgraph::WorkspaceGit::open(&root).map_err(io::Error::other)?;
        let target = if path.exists() {
            path.canonicalize()?
        } else {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."))
                .canonicalize()?;
            parent.join(
                path.file_name()
                    .ok_or_else(|| io::Error::other("invalid lab path"))?,
            )
        };
        if target.starts_with(git.root()) || git.root().starts_with(&target) {
            return Err(io::Error::other(
                "the writable lab must be separate from the approved repository",
            ));
        }
        let mut lab = lab::Lab::open(&target)?;
        lab.enable_git_workspace(git.display_root(), git.binding());
        lab.ensure_git_session()?;
        Ok::<_, io::Error>((lab, git))
    })
    .await
    .map_err(io::Error::other)??;
    start(StartOptions {
        lab: Some(Arc::new(std::sync::Mutex::new(lab))),
        git: Some(Arc::new(git)),
        ..Default::default()
    })
    .await
}
/// Open a persistent marked offline lab with only the directories approved at launch.
pub async fn start_lab_projects(
    path: std::path::PathBuf,
    roots: Vec<std::path::PathBuf>,
) -> io::Result<NativeServer> {
    let lab = tokio::task::spawn_blocking(move || {
        let target = if path.exists() {
            if std::fs::symlink_metadata(&path)?.file_type().is_symlink() {
                return Err(io::Error::other("lab cannot be a symlink"));
            }
            path.canonicalize()?
        } else {
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."))
                .canonicalize()?
                .join(
                    path.file_name()
                        .ok_or_else(|| io::Error::other("invalid lab path"))?,
                )
        };
        #[cfg(unix)]
        if target.exists() {
            use std::os::unix::fs::PermissionsExt;
            if std::fs::metadata(&target)?.permissions().mode() & 0o077 != 0 {
                return Err(io::Error::other(
                    "Native projects lab must be private (0700)",
                ));
            }
        }
        let approved = projects::ApprovedProjects::open(&roots, &target)?;
        let mut lab = lab::Lab::open(&target)?;
        lab.enable_projects(approved)?;
        Ok::<_, io::Error>(lab)
    })
    .await
    .map_err(io::Error::other)??;
    start(StartOptions {
        lab: Some(Arc::new(std::sync::Mutex::new(lab))),
        ..Default::default()
    })
    .await
}
#[derive(Default)]
struct StartOptions {
    store: Option<Arc<sessions::Sessions>>,
    lab: Option<Arc<std::sync::Mutex<lab::Lab>>>,
    provider_port: Option<u16>,
    agent_mode: bool,
    process_workspace: Option<process_fixture::Workspace>,
    workspace_mode: bool,
    quota: Option<Arc<quota::QuotaService>>,
    ws: Option<Arc<WsFixture>>,
    bound: Option<Arc<accounts::BoundAgent>>,
    git: Option<Arc<gitgraph::WorkspaceGit>>,
}
async fn start(options: StartOptions) -> io::Result<NativeServer> {
    let StartOptions {
        store,
        lab,
        provider_port,
        agent_mode,
        process_workspace,
        workspace_mode,
        quota,
        ws,
        bound,
        git,
    } = options;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let token = token()?;
    let history = inspect_history(json!({"items":[
        {"role":"user","content":"Offline Rust migration fixture"},
        {"role":"assistant","content":"This conversation is a local sample. No AI provider has been called."}
    ]})).map_err(io::Error::other)?;
    let (shutdown, closing) = watch::channel(false);
    let connected_accounts = lab.clone().zip(bound.clone());
    let acp_history = lab
        .clone()
        .zip(bound.clone())
        .filter(|(_, agent)| agent.workspace().is_some());
    let fixture = Arc::new(Fixture {
        addr,
        token: token.clone(),
        tickets: Default::default(),
        history,
        store,
        lab,
        provider_port,
        agent_mode,
        process_workspace,
        workspace_mode,
        provider_gate: Default::default(),
        quota,
        ws,
        bound,
        git,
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
        acp_history,
        connected_accounts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn isolated_shell_refuses_missing_approval_before_probe() {
        for (live, shell) in [(false, true), (true, false), (false, false)] {
            let r = start_connected_shell(
                "/missing-state".into(),
                "/missing-auth".into(),
                "https://api.openai.com".into(),
                None,
                "/missing-project".into(),
                false,
                live,
                shell,
                None,
                None,
            )
            .await;
            assert!(
                matches!(r,Err(e) if e.to_string().contains("Explicit account and isolated Bash approval"))
            );
        }
    }
    #[test]
    fn tickets_expire_and_cannot_change_scope() {
        let (_tx, closing) = watch::channel(false);
        let fixture = Fixture {
            addr: "127.0.0.1:1234".parse().unwrap(),
            token: token().unwrap(),
            tickets: Default::default(),
            history: json!({}),
            store: None,
            lab: None,
            provider_port: None,
            agent_mode: false,
            process_workspace: None,
            workspace_mode: false,
            provider_gate: Default::default(),
            quota: None,
            ws: None,
            bound: None,
            git: None,
            closing,
        };
        let session = fixture.issue("/api/sessions/native-fixture/").unwrap();
        assert!(fixture.ticket(Some(&session), "/api/sessions/native-fixture/events"));
        assert!(!fixture.ticket(Some(&session), "/api/state"));
        assert!(!fixture.ticket(Some(&session), "/api/sessions/native-fixture/file"));
        fixture.tickets.lock().unwrap().get_mut(&session).unwrap().1 =
            Instant::now() - Duration::from_secs(1);
        assert!(!fixture.ticket(Some(&session), "/api/sessions/native-fixture/events"));
        let ticket = fixture.issue("/api/workbench/bootstrap.js").unwrap();
        for _ in 0..130 {
            assert_eq!(
                fixture.issue("/api/workbench/bootstrap.js").unwrap(),
                ticket
            );
        }
        assert_eq!(
            fixture
                .issue_held("/api/workbench/bootstrap.js", Some(&ticket))
                .unwrap(),
            ticket
        );
        for i in 0..127 {
            fixture.issue(&format!("/api/sessions/s{i}/")).unwrap();
        }
        assert!(fixture.issue("/api/sessions/overflow/").is_err());
        assert_eq!(
            fixture.issue("/api/workbench/bootstrap.js").unwrap(),
            ticket
        );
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
