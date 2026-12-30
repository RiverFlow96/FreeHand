//! Isolated, operator-launched account manager. It exposes no agent or project
//! endpoints, and retains the exact already-approved auth directory descriptor.
use super::*;
use crate::{ASSETS, NativeServer};
use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::{Method, header};
use std::sync::atomic::{AtomicBool, Ordering};

const NOTICE_FILE: &str = ".native-account-manager-test-url";
const MAX_ACTION: usize = 4096;
const MAX_SUBJECT: usize = 256;

struct Job {
    id: u64,
    action: String,
    status: String,
    outcome: Value,
    cancel: Option<watch::Sender<bool>>,
}
impl Job {
    fn view(&self) -> Value {
        json!({"id":self.id,"action":self.action,"status":self.status,"outcome":self.outcome,
              "busy":self.cancel.is_some(),"cancellable":self.cancel.is_some()
                && matches!(self.action.as_str(),"login"|"reauth") && self.status!="cancelling"})
    }
}
struct Manager {
    store: AuthLab,
    _manager_lock: File,
    peer: OAuthClient,
    token: Zeroizing<String>,
    addr: std::net::SocketAddr,
    job: Mutex<Job>,
    closing: AtomicBool,
}
impl Manager {
    fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }
    fn own_host(&self, h: &HeaderMap) -> bool {
        h.get_all(header::HOST).iter().count() == 1
            && h.get(header::HOST).and_then(|v| v.to_str().ok())
                == Some(self.addr.to_string().as_str())
            && h.get_all(header::ORIGIN).iter().count() <= 1
            && h.get(header::ORIGIN)
                .is_none_or(|v| v.to_str().ok() == Some(self.origin().as_str()))
    }
    fn authorized(&self, h: &HeaderMap) -> bool {
        h.get_all(header::AUTHORIZATION).iter().count() == 1
            && h.get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .is_some_and(|v| equal(v, &self.token))
    }
    fn list(&self) -> Result<Value> {
        // Serialize the status observation with job completion. If the
        // operation has finished, the accompanying account data is already saved.
        let guard = self
            .job
            .lock()
            .map_err(|_| fail("account manager job unavailable"))?;
        let data = self.store.load_oauth(self.peer.lane)?;
        let items=data["accounts"].as_object().ok_or(fail("invalid account list"))?
            .iter().map(|(id,a)|{
                json!({"id":id,"email":a["email"].as_str().unwrap_or(""),
                       "ready":truth(&a["refresh_token"])&&truth(&a["plan_usage"]),
                       "registered":a["client_id"].as_str().is_some_and(|s|self.peer.lane.client(s)),
                       "signed_in":truth(&a["refresh_token"])})
            }).collect::<Vec<_>>();
        let job = guard.view();
        Ok(
            json!({"mode":if self.peer.lane==Lane::Live {"native"} else {"synthetic"},
                  "active":data["active"],"accounts":items,"operation":job}),
        )
    }
    fn finish(&self, id: u64, result: Result<Value>) {
        // Fixture-only callback handoff is never sent to the renderer.
        if self.peer.lane == Lane::SignedFixture {
            let _ = self.store.dir.remove_file(NOTICE_FILE);
        }
        if let Ok(mut job) = self.job.lock()
            && job.id == id
        {
            match result {
                Ok(v) => {
                    job.status = "done".into();
                    // Limit the output to non-secret state; never return arbitrary token responses.
                    job.outcome =
                        json!({"ready":v["ready"],"revoked":v["revoked"],"cleared":v["cleared"]});
                }
                Err(e) => {
                    (job.status, job.outcome) = if e.kind == "Cancelled" {
                        (
                            "cancelled".into(),
                            json!({"message":"Operation cancelled. Check account status."}),
                        )
                    } else {
                        ("failed".into(), json!({"message": e.message}))
                    };
                }
            }
            job.cancel = None;
        }
    }
    fn notify(&self, id: u64, url: &str) -> Result<()> {
        let mut job = self
            .job
            .lock()
            .map_err(|_| fail("account manager job unavailable"))?;
        if self.closing.load(Ordering::Acquire) || job.id != id || job.status != "starting" {
            return Err(error(
                "Cancelled",
                "Account sign-in cancelled before opening browser",
            ));
        }
        if self.peer.lane == Lane::SignedFixture {
            self.store.check_lane(Lane::SignedFixture)?;
            atomic(&self.store.dir, NOTICE_FILE, url.as_bytes())?;
        } else {
            open_browser(url)?;
        }
        job.status = "awaiting_browser".into();
        Ok(())
    }
    async fn select(&self, subject: &str, mut cancel: watch::Receiver<bool>) -> Result<Value> {
        let _lock = self
            .store
            .lock(Instant::now() + Duration::from_secs(3), &mut cancel)
            .await?;
        let mut data = self.store.load_oauth(self.peer.lane)?;
        if !data["accounts"][subject].is_object() {
            return Err(config("selected account unavailable"));
        }
        if *cancel.borrow() {
            return Err(error("Cancelled", "Selection cancelled"));
        }
        data["active"] = json!(subject);
        self.store.save(&data)?;
        Ok(json!({}))
    }
    async fn run(
        self: Arc<Self>,
        id: u64,
        action: String,
        subject: Option<String>,
        cancel: watch::Receiver<bool>,
    ) {
        let total = if self.peer.lane == Lane::SignedFixture {
            Duration::from_secs(4)
        } else if action == "logout" {
            Duration::from_secs(30)
        } else {
            Duration::from_secs(600)
        };
        let bounds = Bounds {
            total,
            idle: Duration::from_secs(10),
        };
        let result = match action.as_str() {
            "login" | "reauth" => {
                self.store
                    .authorize(
                        &self.peer,
                        LoginOptions {
                            new_account: action == "login",
                            subject,
                            keep_active: true,
                            port: if self.peer.lane == Lane::SignedFixture {
                                0
                            } else {
                                1455
                            },
                        },
                        bounds,
                        cancel,
                        |url| self.notify(id, url),
                    )
                    .await
            }
            "logout" => {
                self.store
                    .revoke(&self.peer, subject.as_deref(), bounds, cancel)
                    .await
            }
            "select" => self.select(subject.as_deref().unwrap_or(""), cancel).await,
            _ => Err(config("unknown account action")),
        };
        self.finish(id, result);
    }
    fn close(&self) {
        self.closing.store(true, Ordering::Release);
        if let Ok(job) = self.job.lock()
            && let Some(tx) = &job.cancel
        {
            let _ = tx.send(true);
        }
    }
}

fn account_error(status: StatusCode, message: &str) -> Response {
    crate::error(status, message, "account_manager")
}
fn asset(path: &str) -> Option<(&'static [u8], &'static str)> {
    let wanted = match path {
        "/" => "/native-accounts.html",
        "/native-accounts.js"
        | "/native-accounts.css"
        | "/app.css"
        | "/logo-on-dark.svg"
        | "/logo-on-light.svg"
        | "/favicon.svg" => path,
        _ => return None,
    };
    ASSETS
        .iter()
        .find(|(name, _, _)| *name == wanted)
        .map(|(_, bytes, kind)| (*bytes, *kind))
}

async fn route(State(m): State<Arc<Manager>>, req: Request) -> Response {
    let h = req.headers();
    if !m.own_host(h) {
        return account_error(StatusCode::FORBIDDEN, "Wrong account manager origin.");
    }
    let path = req.uri().path();
    if req.method() == Method::GET
        && let Some((bytes, kind)) = asset(path)
    {
        let mut r = crate::response(StatusCode::OK, kind, bytes);
        r.headers_mut().insert("content-security-policy",
            "default-src 'self'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'; object-src 'none'"
            .parse().unwrap());
        return r;
    }
    if !m.authorized(h) {
        return account_error(StatusCode::FORBIDDEN, "Authorization required.");
    }
    if path == "/api/accounts" && req.method() == Method::GET {
        return match m.list() {
            Ok(v) => crate::ok(v),
            Err(_) => account_error(
                StatusCode::CONFLICT,
                "Account store unavailable or changed.",
            ),
        };
    }
    if path != "/api/accounts/action" || req.method() != Method::POST {
        return account_error(StatusCode::NOT_FOUND, "Account manager route unavailable.");
    }
    if h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(m.origin().as_str())
        || h.get_all(header::CONTENT_TYPE).iter().count() != 1
        || !h
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.split(';').next() == Some("application/json"))
    {
        return account_error(StatusCode::FORBIDDEN, "Same-origin JSON required.");
    }
    let Ok(raw) = to_bytes(req.into_body(), MAX_ACTION).await else {
        return account_error(StatusCode::BAD_REQUEST, "Account action too large.");
    };
    let Ok(v) = serde_json::from_slice::<Value>(&raw) else {
        return account_error(StatusCode::BAD_REQUEST, "Invalid account action.");
    };
    let Some(obj) = v.as_object() else {
        return account_error(StatusCode::BAD_REQUEST, "Expected an action object.");
    };
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "action" | "subject" | "confirm" | "id"))
    {
        return account_error(StatusCode::BAD_REQUEST, "Unexpected account action field.");
    }
    let Some(action) = v["action"].as_str() else {
        return account_error(StatusCode::BAD_REQUEST, "Action required.");
    };
    let subject = v["subject"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= MAX_SUBJECT && !s.chars().any(char::is_control))
        .map(str::to_owned);
    let Ok(mut job) = m.job.lock() else {
        return account_error(StatusCode::CONFLICT, "Account manager unavailable.");
    };
    if m.closing.load(Ordering::Acquire) {
        return account_error(StatusCode::CONFLICT, "Account manager closed.");
    }
    if action == "cancel" {
        if obj.len() != 2
            || v["id"].as_u64() != Some(job.id)
            || !matches!(job.action.as_str(), "login" | "reauth")
            || job.status == "cancelling"
            || job.cancel.is_none()
        {
            return account_error(StatusCode::CONFLICT, "No matching cancellable sign-in.");
        }
        if let Some(tx) = &job.cancel {
            let _ = tx.send(true);
        }
        job.status = "cancelling".into();
        return crate::ok(job.view());
    }
    if job.cancel.is_some() {
        return account_error(
            StatusCode::CONFLICT,
            "Another account operation is in progress.",
        );
    }
    let valid = match action {
        "login" => obj.len() == 1,
        "reauth" | "select" => obj.len() == 2 && subject.is_some(),
        "logout" => obj.len() == 3 && subject.is_some() && v["confirm"] == true,
        _ => false,
    };
    if !valid {
        return account_error(
            StatusCode::BAD_REQUEST,
            "Account selection or explicit confirmation required.",
        );
    }
    let (tx, rx) = watch::channel(false);
    let id = job.id.checked_add(1).unwrap_or(1);
    *job = Job {
        id,
        action: action.to_owned(),
        status: "starting".into(),
        outcome: Value::Null,
        cancel: Some(tx),
    };
    let view = job.view();
    drop(job);
    tokio::spawn(m.run(id, action.to_owned(), subject, rx));
    crate::ok(view)
}
async fn serve(store: AuthLab, peer: OAuthClient) -> std::io::Result<NativeServer> {
    // One manager per retained directory, no new lock file on startup.
    let manager_lock = store.dir.open(".")?.into_std();
    manager_lock
        .try_lock()
        .map_err(|_| std::io::Error::other("Another account manager may be open"))?;
    if peer.lane == Lane::SignedFixture {
        match store.dir.remove_file(NOTICE_FILE) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let token = crate::token()?;
    let m = Arc::new(Manager {
        store,
        _manager_lock: manager_lock,
        peer,
        token: Zeroizing::new(token.clone()),
        addr,
        job: Mutex::new(Job {
            id: 0,
            action: String::new(),
            status: "idle".into(),
            outcome: Value::Null,
            cancel: None,
        }),
        closing: AtomicBool::new(false),
    });
    let router = Router::new().fallback(route).with_state(m.clone());
    let (stop, done) = oneshot::channel();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = done.await;
                m.close();
            })
            .await;
    });
    Ok(NativeServer {
        address: format!("http://{addr}/?token={token}"),
        stop: Some(stop),
        acp_history: None,
    })
}

/// Launch explicitly selected original account management with no agent runtime.
pub async fn live(path: &Path, approved: bool) -> std::io::Result<NativeServer> {
    let store = AuthLab::open_oauth(path, false, approved).map_err(std::io::Error::other)?;
    let peer = OAuthClient::live(approved).map_err(std::io::Error::other)?;
    serve(store, peer).await
}
/// Marked private lab with numeric loopback TLS; cannot start a real browser.
pub async fn fixture(path: &Path, spec: Value) -> std::io::Result<NativeServer> {
    let store = AuthLab::open_oauth(path, true, true).map_err(std::io::Error::other)?;
    let obj = spec
        .as_object()
        .ok_or_else(|| std::io::Error::other("Invalid signed fixture spec"))?;
    if obj.len() != 3
        || obj
            .keys()
            .any(|k| !matches!(k.as_str(), "base" | "origin" | "ca_pem"))
    {
        return Err(std::io::Error::other("Invalid signed fixture fields"));
    }
    let get = |key: &str| {
        spec[key]
            .as_str()
            .ok_or_else(|| std::io::Error::other("Missing fixture transport"))
    };
    let peer = OAuthClient::signed_fixture(
        get("base")?,
        get("origin")?,
        get("ca_pem")?.as_bytes(),
        Duration::from_secs(2),
    )
    .map_err(std::io::Error::other)?;
    serve(store, peer).await
}
