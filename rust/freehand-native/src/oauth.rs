//! Native authorization-code transaction. Only the explicit synthetic account
//! store and a dedicated loopback TLS peer may use this implementation today.
use super::*;
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::oneshot};

const DYNAMIC: &str = "dynamic_agent_client";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const CALLBACK: &str = "/auth/callback";

fn fail(message: &str) -> Failure {
    error("AuthError", message)
}
fn random() -> Result<String> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(bytes.as_mut()).map_err(|_| fail("random source unavailable"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes.as_ref()))
}
fn equal(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}
fn check_claims(id: &str, issuer: &str, client: &str, nonce: &str, now: f64) -> Result<Value> {
    if !synthetic(id) {
        return Err(fail("invalid fixture ID token"));
    }
    let parts: Vec<_> = id.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|s| s.is_empty()) {
        return Err(fail("malformed ID token"));
    }
    let decoded = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(parts[1])
            .map_err(|_| fail("malformed ID token"))?,
    );
    let v: Value = serde_json::from_slice(&decoded).map_err(|_| fail("malformed ID token"))?;
    if v["iss"] != issuer {
        return Err(fail("ID token issuer does not match"));
    }
    let aud = &v["aud"];
    if !(aud == client
        || aud
            .as_array()
            .is_some_and(|a| a.iter().any(|x| x == client)))
    {
        return Err(fail("ID token audience does not match"));
    }
    if aud.as_array().is_some_and(|a| a.len() > 1) && v["azp"] != client {
        return Err(fail("ID token authorized party does not match"));
    }
    if !v["exp"]
        .as_f64()
        .is_some_and(|e| e.is_finite() && e >= now - 60.0)
    {
        return Err(fail("ID token has expired or invalid expiry"));
    }
    if !v["nonce"].as_str().is_some_and(|n| equal(n, nonce)) {
        return Err(fail("ID token nonce does not match"));
    }
    if !v["sub"]
        .as_str()
        .is_some_and(|s| !s.is_empty() && s.len() <= 256)
    {
        return Err(fail("ID token has no valid subject"));
    }
    Ok(v)
}
type CallbackResult = Result<(String, Option<String>)>;
struct Callback {
    host: String,
    state: Zeroizing<String>,
    result: Mutex<Option<oneshot::Sender<CallbackResult>>>,
}
fn page(status: StatusCode, msg: &'static str) -> Response {
    (
        status,
        [
            ("cache-control", "no-store"),
            ("referrer-policy", "no-referrer"),
            ("content-security-policy", "default-src 'none'"),
        ],
        Html(msg),
    )
        .into_response()
}
async fn receive(State(cb): State<Arc<Callback>>, headers: HeaderMap, uri: Uri) -> Response {
    if uri.authority().is_some()
        || headers.get_all("host").iter().count() != 1
        || headers.get("host").and_then(|h| h.to_str().ok()) != Some(cb.host.as_str())
    {
        return page(StatusCode::BAD_REQUEST, "Invalid callback host.");
    }
    let query = uri.query().unwrap_or("");
    if query.len() > 16_384 {
        return page(StatusCode::BAD_REQUEST, "Invalid callback.");
    }
    let Ok(url) = Url::parse(&format!("http://{}{}?{}", cb.host, CALLBACK, query)) else {
        return page(StatusCode::BAD_REQUEST, "Invalid callback.");
    };
    let mut params = HashMap::new();
    for (k, v) in url.query_pairs() {
        if params.insert(k.into_owned(), v.into_owned()).is_some() {
            return page(StatusCode::BAD_REQUEST, "Duplicate callback parameter.");
        }
    }
    if !params.get("state").is_some_and(|s| equal(s, &cb.state)) {
        return page(
            StatusCode::BAD_REQUEST,
            "This sign-in link does not match the pending sign-in.",
        );
    }
    let result = if params.contains_key("error") {
        Err(fail("authorization was not completed"))
    } else {
        let code = params.remove("code").filter(|c| synthetic(c));
        let issued = params.remove("client_id");
        match code {
            Some(c) => Ok((c, issued)),
            None => Err(fail(
                "callback did not contain a synthetic authorization code",
            )),
        }
    };
    let valid = result.is_ok();
    let sender = cb.result.lock().ok().and_then(|mut s| s.take());
    if let Some(s) = sender {
        let _ = s.send(result);
    } else {
        return page(
            StatusCode::GONE,
            "This sign-in callback was already consumed.",
        );
    }
    if valid {
        page(
            StatusCode::OK,
            "Authorization received. Return to FreeHand to finish sign-in.",
        )
    } else {
        page(StatusCode::BAD_REQUEST, "Sign-in was not completed.")
    }
}

pub struct OAuthClient {
    base: Url,
    client: Client,
}
impl OAuthClient {
    pub fn local_test(base: &str, origin: &str, ca: &[u8], connect: Duration) -> Result<Self> {
        let base = transport::approved_base(base, origin)?;
        if base.host_str() != Some("127.0.0.1")
            || base.port().is_none()
            || base.path() != "/"
            || ca.is_empty()
            || ca.len() > 65536
            || connect.is_zero()
        {
            return Err(config(
                "OAuth fixture requires numeric loopback origin and dedicated test CA",
            ));
        }
        let cert =
            Certificate::from_pem(ca).map_err(|_| config("invalid OAuth test trusted root"))?;
        let client = HttpsTransport::builder(connect)
            .tls_certs_only([cert])
            .build()
            .map_err(|_| fail("OAuth TLS client initialization failed"))?;
        Ok(Self { base, client })
    }
    fn issuer(&self) -> &str {
        self.base.as_str().trim_end_matches('/')
    }
    fn endpoint(&self, path: &str) -> Result<Url> {
        self.base
            .join(path)
            .map_err(|_| config("invalid OAuth endpoint"))
    }
    async fn request(
        &self,
        url: Url,
        form: Option<&[(&str, &str)]>,
        deadline: Instant,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Value> {
        if url.origin() != self.base.origin()
            || url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.query().is_some()
        {
            return Err(config("OAuth endpoint origin not approved"));
        }
        if *cancel.borrow() {
            return Err(error("Cancelled", "OAuth cancelled"));
        }
        let request = async {
            let req = match form {
                Some(f) => self.client.post(url).form(f),
                None => self.client.get(url),
            }
            .header(reqwest::header::ACCEPT, "application/json")
            .header(
                reqwest::header::USER_AGENT,
                concat!("freehand/", env!("CARGO_PKG_VERSION")),
            );
            let response = req
                .send()
                .await
                .map_err(|_| fail("OAuth TLS transport failed"))?;
            let status = response.status().as_u16();
            if !(200..300).contains(&status) {
                let mut e = fail("OAuth HTTP request failed");
                e.status = Some(status);
                return Err(e);
            }
            let mut bytes = Zeroizing::new(Vec::new());
            let mut chunks = response.bytes_stream();
            while let Some(chunk) = chunks.next().await {
                let chunk = chunk.map_err(|_| fail("OAuth response interrupted"))?;
                if bytes.len().saturating_add(chunk.len()) > MAX {
                    return Err(fail("OAuth response too large"));
                }
                bytes.extend_from_slice(&chunk);
            }
            if bytes.is_empty() {
                return Ok(json!({}));
            }
            serde_json::from_slice::<Value>(&bytes).map_err(|_| fail("OAuth response was not JSON"))
        };
        tokio::select! {biased;_=cancel.wait_for(|v|*v)=>Err(error("Cancelled","OAuth cancelled")),r=tokio::time::timeout_at(deadline,request)=>r.map_err(|_|error("Timeout","OAuth deadline exceeded"))?}
    }
}
fn host_id(lab: &AuthLab) -> Result<String> {
    if lab.dir.symlink_metadata("host_id").is_ok() {
        let data = read(&lab.dir, "host_id")?;
        let s = std::str::from_utf8(&data)
            .map_err(|_| config("invalid host ID"))?
            .trim();
        if !s.starts_with("urn:uuid:")
            || s.len() != 45
            || !s[9..].bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        {
            return Err(config("invalid host ID"));
        }
        return Ok(s.to_owned());
    }
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|_| fail("host ID random source unavailable"))?;
    b[6] = (b[6] & 15) | 64;
    b[8] = (b[8] & 63) | 128;
    let x = b.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let id = format!(
        "urn:uuid:{}-{}-{}-{}-{}",
        &x[..8],
        &x[8..12],
        &x[12..16],
        &x[16..20],
        &x[20..]
    );
    atomic(&lab.dir, "host_id", format!("{id}\n").as_bytes())?;
    Ok(id)
}

pub struct LoginOptions {
    pub subject: Option<String>,
    pub new_account: bool,
    pub keep_active: bool,
    pub port: u16,
}
impl AuthLab {
    pub async fn authorize(
        &self,
        peer: &OAuthClient,
        opts: LoginOptions,
        bounds: Bounds,
        mut cancel: watch::Receiver<bool>,
        notify: impl FnOnce(&str),
    ) -> Result<Value> {
        let deadline = Instant::now() + bounds.total;
        let (initial, host) = {
            let _lock = self.lock(deadline, &mut cancel).await?;
            (self.load()?, host_id(self)?)
        };
        let selected = opts.subject.as_deref().or(initial["active"].as_str());
        if opts.new_account && opts.subject.is_some() {
            return Err(config(
                "new-account and explicit subject are mutually exclusive",
            ));
        }
        let existing = if opts.new_account {
            &Value::Null
        } else {
            selected
                .map(|s| &initial["accounts"][s])
                .unwrap_or(&Value::Null)
        };
        let reauth = existing["client_id"].as_str().filter(|s| synthetic(s));
        let client = reauth.unwrap_or(DYNAMIC);
        let verifier = Zeroizing::new(random()?);
        let state = Zeroizing::new(random()?);
        let nonce = Zeroizing::new(random()?);
        let listener = match TcpListener::bind(("127.0.0.1", opts.port)).await {
            Ok(l) => l,
            Err(_) if opts.port != 0 => {
                TcpListener::bind(("127.0.0.1", 0)).await.map_err(storage)?
            }
            Err(e) => return Err(storage(e)),
        };
        let addr = listener.local_addr().map_err(storage)?;
        let redirect = format!("http://{addr}{CALLBACK}");
        let (send, recv) = oneshot::channel();
        let cb = Arc::new(Callback {
            host: addr.to_string(),
            state: state.clone(),
            result: Mutex::new(Some(send)),
        });
        let router = Router::new().route(CALLBACK, get(receive)).with_state(cb);
        let (stop, stopped) = oneshot::channel::<()>();
        let mut server = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
        });
        let mut url = peer.endpoint("/api/accounts/authorize")?;
        {
            let mut q = url.query_pairs_mut();
            q.extend_pairs([
                ("client_id", client),
                ("response_type", "code"),
                ("redirect_uri", &redirect),
                ("scope", SCOPE),
                ("resource", OFFICIAL),
                ("state", state.as_str()),
                ("nonce", nonce.as_str()),
                ("code_challenge", &challenge(&verifier)),
                ("code_challenge_method", "S256"),
                ("ext_agent_host_id", &host),
            ]);
            if reauth.is_some() {
                if let Some(email) = existing["email"].as_str().filter(|s| !s.is_empty()) {
                    q.append_pair("login_hint", email);
                }
            } else {
                q.append_pair("agent_name_hint", "Freehand");
            }
        }
        notify(url.as_str());
        let reply = tokio::select! {biased;_=cancel.wait_for(|v|*v)=>Err(error("Cancelled","OAuth cancelled")),r=tokio::time::timeout_at(deadline,recv)=>r.map_err(|_|error("Timeout","OAuth callback deadline exceeded")).and_then(|r|r.map_err(|_|fail("OAuth callback closed"))).and_then(|r|r)};
        let _ = stop.send(());
        if tokio::time::timeout(Duration::from_millis(500), &mut server)
            .await
            .is_err()
        {
            server.abort();
        }
        let (code, issued) = reply?;
        let code = Zeroizing::new(code);
        let issued = oauth_policy_rs::port::registration_client(
            reauth.unwrap_or("").to_owned(),
            issued.unwrap_or_default(),
        )
        .map_err(|_| fail("invalid registration"))?;
        if !synthetic(&issued) {
            return Err(fail(
                "registration did not return the selected synthetic client ID",
            ));
        }
        // Never wait for the browser with the account lock held. Once a code
        // arrives, serialize exchange and persistence against refresh/logout.
        let _lock = self.lock(deadline, &mut cancel).await?;
        let mut data = self.load()?;
        if reauth.is_some()
            && let Some(subject) = selected
            && data["accounts"][subject] != initial["accounts"][subject]
        {
            return Err(fail("account changed during sign-in; restart explicitly"));
        }
        let token = peer
            .request(
                peer.endpoint("/api/accounts/oauth/token")?,
                Some(&[
                    ("grant_type", "authorization_code"),
                    ("client_id", &issued),
                    ("code", code.as_str()),
                    ("code_verifier", verifier.as_str()),
                    ("redirect_uri", &redirect),
                    ("resource", OFFICIAL),
                ]),
                deadline,
                &mut cancel,
            )
            .await?;
        let id = token["id_token"]
            .as_str()
            .ok_or(fail("token response lacks ID token"))?;
        let claims = check_claims(id, peer.issuer(), &issued, &nonce, clock())?;
        let subject = claims["sub"]
            .as_str()
            .ok_or(fail("ID token has no subject"))?;
        if opts.subject.as_deref().is_some_and(|s| s != subject)
            || reauth.is_some() && selected != Some(subject)
        {
            return Err(fail("signed in as a different account"));
        }
        // A login cannot silently overwrite an account updated concurrently.
        let old = &data["accounts"][subject];
        if old != &initial["accounts"][subject] {
            return Err(fail("account changed during sign-in; restart explicitly"));
        }
        if reauth.is_none() && old["client_id"].as_str().is_some_and(|s| !s.is_empty()) {
            return Err(fail(
                "account already registered; select it to sign in again",
            ));
        }
        let first = old["client_id"].is_null();
        let mut updated = if old.is_object() {
            old.clone()
        } else {
            json!({})
        };
        updated["subject"] = json!(subject);
        updated["issuer"] = claims["iss"].clone();
        updated["email"] = claims["email"].clone();
        updated["client_id"] = json!(issued);
        updated["ext_agent_host_id"] = json!(host);
        updated = apply_token(&updated, &token)?;
        data["accounts"][subject] = updated;
        if !opts.keep_active || data["active"].is_null() {
            data["active"] = json!(subject);
        }
        self.save(&data)?;
        Ok(
            json!({"account":subject,"first":first,"ready":data["accounts"][subject]["plan_usage"],"active":data["active"]}),
        )
    }
    pub async fn revoke(
        &self,
        peer: &OAuthClient,
        subject: Option<&str>,
        bounds: Bounds,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<Value> {
        let deadline = Instant::now() + bounds.total;
        let initial = self.load()?;
        let subject = subject
            .or(initial["active"].as_str())
            .ok_or(login("no selected fixture account"))?
            .to_owned();
        let _lock = self.lock(deadline, &mut cancel).await?;
        let mut data = self.load()?;
        let a = &data["accounts"][&subject];
        let Some(refresh) = a["refresh_token"].as_str() else {
            return Ok(json!({"account":subject,"revoked":true,"cleared":false}));
        };
        let client = a["client_id"]
            .as_str()
            .filter(|s| synthetic(s))
            .ok_or(fail("missing fixture registration"))?;
        let mut revoked = false;
        // Explicitly authorized logout only. No retry after cancellation or a
        // redirect; never forward the refresh token to a different origin.
        let discovery = peer
            .request(
                peer.endpoint("/.well-known/openid-configuration")?,
                None,
                deadline,
                &mut cancel,
            )
            .await;
        if let Ok(doc) = discovery
            && let Some(raw) = doc["revocation_endpoint"].as_str()
            && let Ok(url) = Url::parse(raw)
            && url.origin() == peer.base.origin()
            && peer
                .request(
                    url,
                    Some(&[
                        ("token", refresh),
                        ("token_type_hint", "refresh_token"),
                        ("client_id", client),
                    ]),
                    deadline,
                    &mut cancel,
                )
                .await
                .is_ok()
        {
            revoked = true;
        }
        if !revoked && *cancel.borrow() {
            return Err(error(
                "Cancelled",
                "OAuth cancelled; local records retained",
            ));
        }
        if let Some(a) = data["accounts"][&subject].as_object_mut() {
            for key in ["access_token", "refresh_token", "id_token", "expires_at"] {
                a.shift_remove(key);
            }
        }
        self.save(&data)?;
        Ok(json!({"account":subject,"revoked":revoked,"cleared":true}))
    }
}
