//! Native authorization-code transactions with distinct fixture and approved
//! production lanes. Production identity is accepted only after JWKS verification.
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

#[path = "account_manager.rs"]
pub mod manager;

const DYNAMIC: &str = "dynamic_agent_client";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const CALLBACK: &str = "/auth/callback";
pub(crate) const SIGNED_MARKER: &str = ".native-signed-oauth-fixture";
const SIGNED_MARKER_CONTENT: &str = "native-signed-oauth-fixture-v1";
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    Fixture,
    SignedFixture,
    Live,
}
impl Lane {
    fn signed(self) -> bool {
        self != Self::Fixture
    }
    fn client(self, s: &str) -> bool {
        if self == Self::Fixture {
            synthetic(s)
        } else {
            s.starts_with("oaiapp_")
                && s.len() > 7
                && s.len() <= 256
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        }
    }
    fn code(self, s: &str) -> bool {
        if self == Self::Fixture {
            synthetic(s)
        } else {
            StoreMode::Original.valid(s)
        }
    }
}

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
    validate_claims(v, issuer, client, nonce, now, false)
}

fn validate_claims(
    v: Value,
    issuer: &str,
    client: &str,
    nonce: &str,
    now: f64,
    signed: bool,
) -> Result<Value> {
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
    if signed
        && aud
            .as_array()
            .is_some_and(|a| a.iter().any(|v| !v.as_str().is_some_and(|s| !s.is_empty())))
    {
        return Err(fail("invalid ID token audience"));
    }
    if (aud.as_array().is_some_and(|a| a.len() > 1) || (signed && v.get("azp").is_some()))
        && v["azp"] != client
    {
        return Err(fail("ID token authorized party does not match"));
    }
    if !v["exp"]
        .as_f64()
        .is_some_and(|e| e.is_finite() && e >= now - if signed { 5.0 } else { 60.0 })
    {
        return Err(fail("ID token has expired or invalid expiry"));
    }
    if signed
        && (!v["iat"]
            .as_f64()
            .is_some_and(|t| t.is_finite() && t <= now + 5.0 && t > 0.0)
            || v.get("nbf")
                .is_some_and(|t| !t.as_f64().is_some_and(|t| t.is_finite() && t <= now + 5.0))
            || v.get("sid")
                .is_some_and(|s| !s.as_str().is_some_and(|s| !s.trim().is_empty())))
    {
        return Err(fail("ID token has invalid temporal or session claims"));
    }
    if !v["nonce"].as_str().is_some_and(|n| equal(n, nonce)) {
        return Err(fail("ID token nonce does not match"));
    }
    if !v["sub"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
    {
        return Err(fail("ID token has no valid subject"));
    }
    Ok(v)
}
/// Verify the only algorithm accepted by the documented OpenAI identity flow.
/// Never trust a JWT-provided URL, embedded key, algorithm or unsigned payload.
fn verify_jws(id: &str, jwks: &Value) -> Result<Value> {
    use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
    if !StoreMode::Original.valid(id) {
        return Err(fail("invalid signed ID token"));
    }
    let parts = id.split('.').collect::<Vec<_>>();
    if parts.len() != 3 || parts.iter().any(|p| p.is_empty()) {
        return Err(fail("malformed signed ID token"));
    }
    let header: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(parts[0])
            .map_err(|_| fail("invalid signed ID token header"))?,
    )
    .map_err(|_| fail("invalid signed ID token header"))?;
    let kid = header["kid"]
        .as_str()
        .filter(|k| !k.is_empty() && k.len() <= 256)
        .ok_or(fail("ID token must identify a signing key"))?;
    if header["alg"] != "RS256"
        || header.get("crit").is_some()
        || header.get("b64").is_some()
        || ["jku", "x5u", "jwk", "x5c"]
            .iter()
            .any(|key| header.get(key).is_some())
    {
        return Err(fail("unsupported ID token signing header"));
    }
    let keys = jwks["keys"]
        .as_array()
        .filter(|keys| keys.len() <= 100)
        .ok_or(fail("invalid issuer JWKS"))?;
    let mut matches = keys.iter().filter(|k| k["kid"] == kid);
    let key = matches
        .next()
        .ok_or(fail("ID token signing key unavailable"))?;
    if matches.next().is_some()
        || key["kty"] != "RSA"
        || key.get("alg").is_some_and(|v| v != "RS256")
        || key.get("use").is_some_and(|v| v != "sig")
        || key.get("key_ops").is_some_and(|v| {
            !v.as_array()
                .is_some_and(|a| a.iter().any(|x| x == "verify"))
        })
    {
        return Err(fail("invalid or ambiguous issuer signing key"));
    }
    let decode = |field: &str| -> Result<Vec<u8>> {
        let v = key[field]
            .as_str()
            .filter(|s| s.len() <= 2048)
            .ok_or(fail("invalid RSA key"))?;
        URL_SAFE_NO_PAD
            .decode(v)
            .map_err(|_| fail("invalid RSA key"))
    };
    let n = decode("n")?;
    let e = decode("e")?;
    let signature = URL_SAFE_NO_PAD
        .decode(parts[2])
        .map_err(|_| fail("invalid ID token signature"))?;
    RsaPublicKeyComponents { n: &n, e: &e }
        .verify(
            &RSA_PKCS1_2048_8192_SHA256,
            format!("{}.{}", parts[0], parts[1]).as_bytes(),
            &signature,
        )
        .map_err(|_| fail("ID token signature verification failed"))?;
    let payload = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(parts[1])
            .map_err(|_| fail("malformed ID token claims"))?,
    );
    serde_json::from_slice(&payload).map_err(|_| fail("malformed ID token claims"))
}
type CallbackResult = Result<(String, Option<String>)>;
struct Callback {
    host: String,
    lane: Lane,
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
        let code = params.remove("code").filter(|c| cb.lane.code(c));
        let issued = params.remove("client_id");
        match code {
            Some(c) => Ok((c, issued)),
            None => Err(fail("callback did not contain a valid authorization code")),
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
    lane: Lane,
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
        Ok(Self {
            base,
            client,
            lane: Lane::Fixture,
        })
    }
    pub fn signed_fixture(base: &str, origin: &str, ca: &[u8], connect: Duration) -> Result<Self> {
        let mut peer = Self::local_test(base, origin, ca, connect)?;
        peer.lane = Lane::SignedFixture;
        Ok(peer)
    }
    pub fn live(operator_approved: bool) -> Result<Self> {
        if !operator_approved {
            return Err(config("explicit operator approval required for OAuth"));
        }
        let base = Url::parse(AUTH_ORIGIN).map_err(|_| config("invalid official OAuth origin"))?;
        let client = HttpsTransport::builder(Duration::from_secs(10))
            .build()
            .map_err(|_| fail("OAuth TLS client initialization failed"))?;
        Ok(Self {
            base,
            client,
            lane: Lane::Live,
        })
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
    let present = match lab.dir.symlink_metadata("host_id") {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(storage(e)),
    };
    if present {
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
    /// Only an explicit operator-selected original store. A signed test store
    /// must carry its own marker and cannot be used for live dispatch.
    pub fn open_oauth(path: &Path, signed_fixture: bool, approved: bool) -> Result<Self> {
        if !approved {
            return Err(config("explicit approval required for account operations"));
        }
        let dir = crate::legacy_store::root(path)?;
        let lab = Self {
            dir,
            mode: StoreMode::Original,
        };
        lab.check_lane(if signed_fixture {
            Lane::SignedFixture
        } else {
            Lane::Live
        })?;
        lab.load_oauth(if signed_fixture {
            Lane::SignedFixture
        } else {
            Lane::Live
        })?;
        Ok(lab)
    }
    fn check_lane(&self, lane: Lane) -> Result<()> {
        match (self.mode, lane) {
            (StoreMode::Fixture, Lane::Fixture) => Ok(()),
            (StoreMode::Original, Lane::SignedFixture)
                if read(&self.dir, SIGNED_MARKER)
                    .is_ok_and(|v| v.as_slice() == SIGNED_MARKER_CONTENT.as_bytes())
                    && self
                        .dir
                        .symlink_metadata(".native-auth-fixture")
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                Ok(())
            }
            (StoreMode::Original, Lane::Live)
                if [SIGNED_MARKER, ".native-auth-fixture"].iter().all(|name| {
                    self.dir
                        .symlink_metadata(name)
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                }) =>
            {
                Ok(())
            }
            _ => Err(config("OAuth store and transport modes do not match")),
        }
    }
    fn load_oauth(&self, lane: Lane) -> Result<PrivateJson> {
        self.check_lane(lane)?;
        if self.mode == StoreMode::Original
            && self
                .dir
                .symlink_metadata("auth.json")
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            Ok(PrivateJson(json!({"active":null,"accounts":{}})))
        } else {
            let data = self.load()?;
            // Even an accidentally marked directory must not send a real
            // refresh token to a local peer. Signed fixtures use an exclusive
            // token prefix; their JWT is independently signed by the test key.
            if lane == Lane::SignedFixture
                && data["accounts"].as_object().is_some_and(|accounts| {
                    accounts.values().any(|a| {
                        ["access_token", "refresh_token"]
                            .iter()
                            .any(|key| a[key].as_str().is_some_and(|v| !v.starts_with("LAB-ONLY-")))
                    })
                })
            {
                return Err(config(
                    "signed fixture cannot use non-laboratory credentials",
                ));
            }
            Ok(data)
        }
    }

    pub async fn authorize(
        &self,
        peer: &OAuthClient,
        opts: LoginOptions,
        bounds: Bounds,
        mut cancel: watch::Receiver<bool>,
        notify: impl FnOnce(&str) -> Result<()>,
    ) -> Result<Value> {
        self.check_lane(peer.lane)?;
        if opts.new_account && opts.subject.is_some() {
            return Err(config(
                "new-account and explicit subject are mutually exclusive",
            ));
        }
        if peer.lane.signed() && !opts.new_account && opts.subject.is_none() {
            return Err(config("explicit account required for reauthorization"));
        }
        let deadline = Instant::now() + bounds.total;
        let (initial, host) = {
            let _lock = self.lock(deadline, &mut cancel).await?;
            let data = self.load_oauth(peer.lane)?;
            if peer.lane.signed() && !opts.new_account {
                let subject = opts
                    .subject
                    .as_deref()
                    .ok_or(config("explicit account required"))?;
                if !data["accounts"][subject]["client_id"]
                    .as_str()
                    .is_some_and(|v| peer.lane.client(v))
                    || self.dir.symlink_metadata("host_id").is_err()
                {
                    return Err(config(
                        "selected registration or original host ID unavailable",
                    ));
                }
            }
            (data, host_id(self)?)
        };
        let selected = opts.subject.as_deref().or(initial["active"].as_str());
        let existing = if opts.new_account {
            &Value::Null
        } else {
            selected
                .map(|s| &initial["accounts"][s])
                .unwrap_or(&Value::Null)
        };
        let reauth = existing["client_id"]
            .as_str()
            .filter(|s| peer.lane.client(s));
        if peer.lane.signed()
            && !opts.new_account
            && (opts.subject.is_none() || reauth.is_none() || existing["ext_agent_host_id"] != host)
        {
            return Err(config(
                "select an existing registration on this host or explicitly add a new account",
            ));
        }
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
            lane: peer.lane,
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
                // Keep retained ID tokens out of OS process arguments when a
                // system browser is launched. The account selector stays visible.
                if peer.lane == Lane::Fixture
                    && let Some(email) = existing["email"].as_str().filter(|s| !s.is_empty())
                {
                    q.append_pair("login_hint", email);
                }
            } else {
                q.append_pair("agent_name_hint", "Freehand");
            }
        }
        let opened = notify(url.as_str());
        let reply = if let Err(e) = opened {
            Err(e)
        } else {
            tokio::select! {biased;_=cancel.wait_for(|v|*v)=>Err(error("Cancelled","OAuth cancelled")),r=tokio::time::timeout_at(deadline,recv)=>r.map_err(|_|error("Timeout","OAuth callback deadline exceeded")).and_then(|r|r.map_err(|_|fail("OAuth callback closed"))).and_then(|r|r)}
        };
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
        if !peer.lane.client(&issued) {
            return Err(fail(
                "registration did not return the selected issued client ID",
            ));
        }
        // Never wait for the browser with the account lock held. Once a code
        // arrives, serialize exchange and persistence against refresh/logout.
        let _lock = self.lock(deadline, &mut cancel).await?;
        self.check_lane(peer.lane)?;
        let mut data = self.load_oauth(peer.lane)?;
        if reauth.is_some()
            && let Some(subject) = selected
            && data["accounts"][subject] != initial["accounts"][subject]
        {
            return Err(fail("account changed during sign-in; restart explicitly"));
        }
        let token = PrivateJson(
            peer.request(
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
            .await?,
        );
        if peer.lane == Lane::SignedFixture
            && ["access_token", "refresh_token"].iter().any(|key| {
                !token[key]
                    .as_str()
                    .is_some_and(|v| v.starts_with("LAB-ONLY-"))
            })
        {
            return Err(config("signed fixture returned non-laboratory credentials"));
        }
        let id = token["id_token"]
            .as_str()
            .ok_or(fail("token response lacks ID token"))?;
        let claims = if peer.lane.signed() {
            // Pin the published issuer JWKS path; never follow JWT-supplied URLs.
            let keys = peer
                .request(
                    peer.endpoint("/.well-known/jwks.json")?,
                    None,
                    deadline,
                    &mut cancel,
                )
                .await?;
            validate_claims(
                verify_jws(id, &keys)?,
                peer.issuer(),
                &issued,
                &nonce,
                clock(),
                true,
            )?
        } else {
            check_claims(id, peer.issuer(), &issued, &nonce, clock())?
        };
        if peer.lane.signed()
            && let Some(hash) = claims.get("at_hash")
        {
            let access = token["access_token"]
                .as_str()
                .ok_or(fail("ID token access hash cannot be checked"))?;
            let expected = URL_SAFE_NO_PAD.encode(&Sha256::digest(access.as_bytes())[..16]);
            if !hash.as_str().is_some_and(|h| equal(h, &expected)) {
                return Err(fail("ID token access hash does not match"));
            }
        }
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
        if reauth.is_none()
            && (old["client_id"].as_str().is_some_and(|s| !s.is_empty())
                || (peer.lane.signed() && old.is_object()))
        {
            return Err(fail(
                "account already registered; select it to sign in again",
            ));
        }
        let first = old["client_id"].is_null();
        let mut updated = PrivateJson(if old.is_object() {
            old.clone()
        } else {
            json!({})
        });
        updated["subject"] = json!(subject);
        updated["issuer"] = claims["iss"].clone();
        updated["email"] = claims["email"].clone();
        updated["client_id"] = json!(issued);
        updated["ext_agent_host_id"] = json!(host);
        if peer.lane.signed() {
            // A new authorization must never inherit an old plan grant.
            updated["scopes"] = json!([]);
        }
        let updated = apply_token_mode(&updated, &token, self.mode)?;
        data["accounts"][subject] = updated;
        if !opts.keep_active || data["active"].is_null() {
            data["active"] = json!(subject);
        }
        if *cancel.borrow() {
            return Err(error("Cancelled", "OAuth cancelled; account not saved"));
        }
        self.check_lane(peer.lane)?;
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
        self.check_lane(peer.lane)?;
        if peer.lane.signed() && subject.is_none() {
            return Err(config("explicit account required for sign-out"));
        }
        let deadline = Instant::now() + bounds.total;
        let initial = self.load_oauth(peer.lane)?;
        let subject = subject
            .or(initial["active"].as_str())
            .ok_or(login("no selected fixture account"))?
            .to_owned();
        let _lock = self.lock(deadline, &mut cancel).await?;
        let mut data = self.load_oauth(peer.lane)?;
        let a = &data["accounts"][&subject];
        if peer.lane.signed() && !a.is_object() {
            return Err(config("selected account is unavailable"));
        }

        let Some(refresh) = a["refresh_token"].as_str() else {
            return Ok(json!({"account":subject,"revoked":true,"cleared":false}));
        };
        let client = a["client_id"]
            .as_str()
            .filter(|s| peer.lane.client(s))
            .ok_or(fail("missing issued registration"))?;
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
            && (!peer.lane.signed() || doc["issuer"] == peer.issuer())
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
        self.check_lane(peer.lane)?;
        self.save(&data)?;
        Ok(json!({"account":subject,"revoked":revoked,"cleared":true}))
    }
}

/// Start the system browser only on an explicit interactive login command.
/// Never print the authorization URL (which includes transaction data).
fn open_browser(url: &str) -> Result<()> {
    if !url.starts_with("https://auth.openai.com/api/accounts/authorize?") {
        return Err(config("OAuth browser origin not approved"));
    }
    #[cfg(target_os = "linux")]
    {
        let mut child = std::process::Command::new("/usr/bin/xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|_| fail("Could not open system browser"))?;
        // Some desktop openers remain running until the browser closes.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(config("native browser sign-in currently requires Linux"))
    }
}
pub async fn login_live(
    path: &Path,
    opts: LoginOptions,
    approved: bool,
    cancel: watch::Receiver<bool>,
) -> Result<Value> {
    let store = AuthLab::open_oauth(path, false, approved)?;
    let peer = OAuthClient::live(approved)?;
    let bounds = Bounds {
        total: Duration::from_secs(600),
        idle: Duration::from_secs(10),
    };
    store
        .authorize(&peer, opts, bounds, cancel, open_browser)
        .await
}
pub async fn logout_live(
    path: &Path,
    subject: &str,
    approved: bool,
    cancel: watch::Receiver<bool>,
) -> Result<Value> {
    let store = AuthLab::open_oauth(path, false, approved)?;
    let peer = OAuthClient::live(approved)?;
    store
        .revoke(
            &peer,
            Some(subject),
            Bounds {
                total: Duration::from_secs(30),
                idle: Duration::from_secs(10),
            },
            cancel,
        )
        .await
}
/// Metadata for local operator selection only; no credentials or ID tokens.
pub fn account_list(path: &Path) -> Result<Value> {
    let store = AuthLab::open_oauth(path, false, true)?;
    let data = store.load_oauth(Lane::Live)?;
    let items=data["accounts"].as_object().unwrap().iter().map(|(subject,a)| {
        json!({"id":subject,"email":a["email"].as_str().unwrap_or(""),"ready":truth(&a["refresh_token"])&&truth(&a["plan_usage"])})
    }).collect::<Vec<_>>();
    Ok(json!({"active":data["active"],"accounts":items}))
}

/// Shared cancellation-capable entry points for both native executables.
pub async fn login_interactive(
    path: &Path,
    subject: Option<String>,
    approved: bool,
) -> Result<Value> {
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = tx.send(true);
        }
    });
    let result = login_live(
        path,
        LoginOptions {
            new_account: subject.is_none(),
            subject,
            keep_active: false,
            port: 1455,
        },
        approved,
        rx,
    )
    .await;
    task.abort();
    result
}
pub async fn logout_interactive(path: &Path, subject: &str, approved: bool) -> Result<Value> {
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = tx.send(true);
        }
    });
    let result = logout_live(path, subject, approved, rx).await;
    task.abort();
    result
}

/// Select an existing account without accessing the network or changing any
/// bound session, token, registration or connection profile.
pub async fn select_account(path: &Path, subject: &str, approved: bool) -> Result<Value> {
    let store = AuthLab::open_oauth(path, false, approved)?;
    let (_tx, mut rx) = watch::channel(false);
    let _lock = store
        .lock(Instant::now() + Duration::from_secs(3), &mut rx)
        .await?;
    store.check_lane(Lane::Live)?;
    let mut data = store.load_oauth(Lane::Live)?;
    if !data["accounts"][subject].is_object() {
        return Err(config("selected account unavailable"));
    }
    data["active"] = json!(subject);
    store.save(&data)?;
    Ok(json!({"active":subject}))
}
