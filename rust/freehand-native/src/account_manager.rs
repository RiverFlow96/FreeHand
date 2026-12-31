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

/// Trusted native desktop launch context. Web clients can choose a stored
/// profile and an explicit existing empty state directory, not arbitrary args.
#[derive(Clone)]
pub struct LaunchContext {
    pub executable: std::path::PathBuf,
    pub state: std::path::PathBuf,
    pub auth: std::path::PathBuf,
    pub origin: String,
    pub workspace: Option<std::path::PathBuf>,
    pub api_key: bool,
    pub shell: bool,
    pub quota: Option<(std::path::PathBuf, std::path::PathBuf)>,
}
struct Connected {
    _pause: crate::AccountPause,
    current: Value,
    launch: LaunchContext,
}
impl Connected {
    fn profiles(&self, store: &AuthLab, data: &Value) -> Result<Vec<Value>> {
        let settings = crate::legacy_store::document(&store.dir, "config.json", true)?;
        let meta = crate::legacy_store::availability(data)?;
        let mut choices = vec![String::new()];
        if let Some(profiles) = settings["connections"].as_object() {
            if profiles.len() > 100 {
                return Err(config("too many profiles"));
            }
            choices.extend(
                profiles
                    .keys()
                    .filter(|s| !s.is_empty() && *s != "-" && !s.starts_with("--"))
                    .cloned(),
            );
        }
        let mut rows = Vec::new();
        for id in choices {
            let selection = if id.is_empty() {
                json!({})
            } else {
                json!({"connection_id":id})
            };
            let name = if id.is_empty() {
                "Default connection"
            } else {
                settings["connections"][&id]["name"]
                    .as_str()
                    .filter(|s| s.len() <= 256 && !s.chars().any(char::is_control))
                    .unwrap_or("Saved connection")
            };
            let prepared = crate::session_route::PreparedSession::resolve(
                &settings,
                &selection,
                &meta,
                &self.launch.origin,
            )
            .ok()
            .filter(|p| {
                if self.launch.api_key {
                    p.route.kind == Kind::ApiKey
                        && (p.route.protocol != Protocol::Responses
                            || p.route.endpoint.url().as_str() == format!("{OFFICIAL}/responses"))
                } else {
                    p.route.kind == Kind::ChatGpt && p.route.protocol == Protocol::Responses
                }
            });
            let row = json!({"id":id,"name":name,"route":prepared.as_ref().map(|p|p.metadata()),"ready":prepared.is_some()});
            // Reject accidental credentials in ANY projected profile metadata.
            if data["accounts"].as_object().is_some_and(|a| {
                a.values().any(|v| {
                    ["access_token", "refresh_token", "id_token"]
                        .iter()
                        .any(|k| {
                            v[*k]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .is_some_and(|secret| {
                                    crate::transport::contains_secret(&row, secret)
                                })
                        })
                })
            }) || data["api_keys"].as_object().is_some_and(|a| {
                a.values().any(|v| {
                    v.as_str()
                        .filter(|s| !s.is_empty())
                        .is_some_and(|secret| crate::transport::contains_secret(&row, secret))
                })
            }) {
                return Err(config("credential in connection metadata"));
            }
            rows.push(row);
        }
        Ok(rows)
    }
    fn prepare(&self, store: &AuthLab, data: &Value, id: &str, destination: &str) -> Result<Value> {
        let path = std::path::Path::new(destination);
        let absent = || {
            config(
                "Choose an existing empty, owner-only state directory separate from the current state, auth and workspace",
            )
        };
        let next = crate::legacy_store::root(path).map_err(|_| absent())?;
        if next.entries().map_err(|_| absent())?.next().is_some() {
            return Err(absent());
        }
        for other in [&self.launch.state, &self.launch.auth]
            .into_iter()
            .chain(self.launch.workspace.iter())
            .chain(self.launch.quota.iter().map(|(_, home)| home))
        {
            crate::bound_paths(path, other).map_err(|_| absent())?;
        }
        let rows = self.profiles(store, data)?;
        let row = rows
            .iter()
            .find(|r| r["id"] == id && r["ready"] == true)
            .ok_or_else(|| {
                config("Connection unavailable for this approved origin or authentication mode")
            })?;
        let strpath = |p: &std::path::Path| {
            p.to_str()
                .filter(|s| !s.chars().any(char::is_control))
                .map(str::to_owned)
                .ok_or_else(|| config("unsupported launcher path"))
        };
        let l = &self.launch;
        let mut args = vec![strpath(&l.executable)?];
        let flag = if l.shell {
            if l.workspace.is_none() {
                return Err(config("Isolated Bash requires workspace"));
            }
            if l.api_key {
                "--api-key-shell"
            } else {
                "--connected-shell"
            }
        } else {
            match (l.api_key, &l.workspace) {
                (true, Some(_)) => "--api-key-workspace",
                (true, None) => "--api-key-text",
                (false, Some(_)) => "--connected-workspace",
                (false, None) => "--connected-text",
            }
        };
        if l.api_key && l.quota.is_some() {
            return Err(config("unsupported launcher mode"));
        }
        args.extend([flag.to_owned(), strpath(path)?, strpath(&l.auth)?]);
        if let Some(root) = &l.workspace {
            args.push(strpath(root)?);
        }
        let resolved_id = row["route"]["connection_id"]
            .as_str()
            .ok_or_else(|| config("missing connection ID"))?;
        // A flat default may be ambiguous if settings change. Preserve the
        // explicitly resolved profile ID in the next launch command.
        if resolved_id.starts_with("--") || resolved_id == "-" {
            return Err(config("unsupported profile identifier"));
        }
        let pinned = crate::legacy_store::prepare_from_dir(
            &store.dir,
            &json!({"connection_id":resolved_id}),
            &crate::legacy_store::availability(data)?,
            &l.origin,
        )?;
        if pinned.metadata() != row["route"] {
            return Err(config("Choose an explicit saved profile"));
        }
        args.extend([l.origin.clone(), resolved_id.to_owned()]);
        args.push(
            if l.api_key {
                "--operator-approved-api-key"
            } else {
                "--operator-approved-live"
            }
            .into(),
        );
        if l.workspace.is_some() {
            args.push("--operator-approved-workspace".into());
        }
        if l.shell {
            args.push("--operator-approved-sandbox".into());
        }
        if let Some((exe, home)) = &l.quota {
            args.extend([
                "--operator-approved-quota".into(),
                strpath(exe)?,
                strpath(home)?,
            ]);
        }
        args.extend([
            "--expect-route".into(),
            crate::route_fingerprint(&row["route"]),
        ]);
        // POSIX single-quote every argument. The plan is inert text, never
        // passed to a shell or executed by the manager.
        let command = args
            .iter()
            .map(|s| format!("'{}'", s.replace('\'', "'\"'\"'")))
            .collect::<Vec<_>>()
            .join(" ");
        Ok(json!({"route":row["route"],"arguments":args,"command":command,"state":destination}))
    }
}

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
    connected: Option<Connected>,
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
        let mut view = json!({"mode":if self.peer.lane==Lane::Live {"native"} else {"synthetic"},
                  "active":data["active"],"accounts":items,"operation":job});
        if let Some(c) = &self.connected {
            view["connected"] =
                json!({"current":c.current,"profiles":c.profiles(&self.store,&data)?});
        }
        Ok(view)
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
    if !matches!(path, "/api/accounts/action" | "/api/accounts/prepare")
        || req.method() != Method::POST
    {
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
    let preparing = path == "/api/accounts/prepare";
    let Ok(raw) = to_bytes(req.into_body(), MAX_ACTION).await else {
        return account_error(StatusCode::BAD_REQUEST, "Account action too large.");
    };
    let Ok(v) = serde_json::from_slice::<Value>(&raw) else {
        return account_error(StatusCode::BAD_REQUEST, "Invalid account action.");
    };
    let Some(obj) = v.as_object() else {
        return account_error(StatusCode::BAD_REQUEST, "Expected an action object.");
    };
    if preparing {
        let Some(c) = &m.connected else {
            return account_error(
                StatusCode::NOT_FOUND,
                "Connected launch planner unavailable.",
            );
        };
        let (Some(profile), Some(state)) = (v["profile"].as_str(), v["state"].as_str()) else {
            return account_error(
                StatusCode::BAD_REQUEST,
                "Profile and explicit state path required.",
            );
        };
        if obj.len() != 2
            || profile.len() > 256
            || state.is_empty()
            || state.len() > 2048
            || state.chars().any(char::is_control)
        {
            return account_error(StatusCode::BAD_REQUEST, "Invalid launch selection.");
        }
        let Ok(job) = m.job.lock() else {
            return account_error(StatusCode::CONFLICT, "Account manager unavailable.");
        };
        if job.cancel.is_some() || m.closing.load(Ordering::Acquire) {
            return account_error(
                StatusCode::CONFLICT,
                "Wait for account operation to finish.",
            );
        }
        return match m
            .store
            .load_oauth(m.peer.lane)
            .and_then(|d| c.prepare(&m.store, &d, profile, state))
        {
            Ok(plan) => crate::ok(plan),
            Err(e) => account_error(StatusCode::BAD_REQUEST, &e.message),
        };
    }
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
async fn serve(
    store: AuthLab,
    peer: OAuthClient,
    connected: Option<Connected>,
) -> std::io::Result<NativeServer> {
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
        connected,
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
        connected_accounts: None,
    })
}

/// Launch explicitly selected original account management with no agent runtime.
pub async fn live(path: &Path, approved: bool) -> std::io::Result<NativeServer> {
    let store = AuthLab::open_oauth(path, false, approved).map_err(std::io::Error::other)?;
    let peer = OAuthClient::live(approved).map_err(std::io::Error::other)?;
    serve(store, peer, None).await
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
    serve(store, peer, None).await
}

/// Opens only from a trusted native menu, against the actor's retained auth
/// directory. The pause is held until the last manager operation is dropped.
pub(crate) async fn connected(
    bound: Arc<crate::accounts::BoundAgent>,
    permit: crate::AccountPause,
    launch: LaunchContext,
) -> std::io::Result<NativeServer> {
    let store = bound.manager_store().map_err(std::io::Error::other)?;
    let peer = OAuthClient::live(true).map_err(std::io::Error::other)?;
    store.load_oauth(peer.lane).map_err(std::io::Error::other)?;
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        let auth = crate::legacy_store::root(&launch.auth).map_err(std::io::Error::other)?;
        let m = auth.dir_metadata()?;
        if bound.binding()["auth_directory"] != json!({"device":m.dev(),"inode":m.ino()}) {
            return Err(std::io::Error::other(
                "Selected auth directory identity changed",
            ));
        }
    }
    if launch.shell != bound.shell().is_some()
        || launch.api_key == bound.is_chatgpt()
        || launch
            .workspace
            .as_ref()
            .map(|p| json!(p))
            .unwrap_or(Value::Null)
            != bound.binding()["workspace"]["path"]
        || !launch.executable.is_absolute()
    {
        return Err(std::io::Error::other("Desktop launch binding mismatch"));
    }
    let current = bound.binding()["route"].clone();
    let endpoint = reqwest::Url::parse(
        current["route"]["endpoint"]
            .as_str()
            .ok_or_else(|| std::io::Error::other("Missing bound origin"))?,
    )
    .map_err(std::io::Error::other)?;
    let origin = reqwest::Url::parse(&launch.origin).map_err(std::io::Error::other)?;
    if endpoint.origin() != origin.origin()
        || origin.path() != "/"
        || origin.query().is_some()
        || origin.fragment().is_some()
    {
        return Err(std::io::Error::other("Approved origin changed"));
    }
    serve(
        store,
        peer,
        Some(Connected {
            _pause: permit,
            current,
            launch,
        }),
    )
    .await
}
