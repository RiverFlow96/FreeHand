//! Origin-checked connection planning and explicit synthetic account-store
//! transactions. No default home, actual OAuth sign-in or quota consumption.
#![forbid(unsafe_code)]
use crate::{
    provider::{Bounds, Failure, Protocol, Result},
    transport::{self, ApprovedHttpsEndpoint, Credential, HttpsTransport},
};
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};
use futures_util::StreamExt;
use reqwest::{Certificate, Client, Url};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::watch, time::Instant};
use zeroize::Zeroizing;

#[path = "oauth.rs"]
pub mod oauth;

const OFFICIAL: &str = "https://api.openai.com/v1";
const MARKER: &str = "freehand-native-auth-fixture-v1";
const MAX: usize = 1_000_000;

fn error(kind: &'static str, msg: &str) -> Failure {
    Failure::new(kind, msg)
}
fn config(msg: &str) -> Failure {
    error("Configuration", msg)
}
fn login(msg: &str) -> Failure {
    error("NeedLogin", msg)
}
fn storage(_: std::io::Error) -> Failure {
    error(
        "Storage",
        "isolated authentication store could not be accessed",
    )
}
fn truth(v: &Value) -> bool {
    provider_truth(v)
}
fn provider_truth(v: &Value) -> bool {
    crate::provider::truth(v)
}
fn value<'a>(v: &'a Value, key: &str, default: &'a str) -> &'a str {
    v[key].as_str().filter(|s| !s.is_empty()).unwrap_or(default)
}
fn names(v: &Value) -> impl Iterator<Item = &str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str)
}
fn safe_env(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
fn synthetic(s: &str) -> bool {
    s.starts_with("fixture-") && s.len() <= 8192 && s.bytes().all(|b| (b'!'..=b'~').contains(&b))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    ChatGpt,
    ApiKey,
    None,
}
impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::ChatGpt => "chatgpt",
            Self::ApiKey => "api_key",
            Self::None => "none",
        }
    }
}
pub struct Route {
    pub endpoint: ApprovedHttpsEndpoint,
    pub protocol: Protocol,
    pub kind: Kind,
    pub account: Option<String>,
    pub key_name: Option<String>,
}
impl Route {
    /// Metadata only. A caller must independently approve the origin; no secret
    /// or actual provider connection is consulted during planning.
    pub fn plan(cfg: &Value, meta: &Value, origin: &str) -> Result<Self> {
        if !cfg.is_object() || !meta.is_object() {
            return Err(config("profile and availability must be objects"));
        }
        for k in [
            "provider",
            "auth",
            "api_base",
            "chatgpt_account",
            "api_key_env",
        ] {
            if cfg.get(k).is_some_and(|v| !v.is_string() && !v.is_null()) {
                return Err(config("profile routing fields must be strings"));
            }
        }
        let name = value(cfg, "provider", "openai-responses");
        let (protocol, own, key) = match name {
            "openai-responses" => (Protocol::Responses, OFFICIAL, "OPENAI_API_KEY"),
            "openai-chat" => (Protocol::Chat, "", "OPENAI_API_KEY"),
            "anthropic" => (
                Protocol::Anthropic,
                "https://api.anthropic.com",
                "ANTHROPIC_API_KEY",
            ),
            _ => return Err(config("provider not supported by native connection")),
        };
        let mode = value(cfg, "auth", "auto");
        if !matches!(mode, "auto" | "chatgpt" | "api_key" | "none" | "google") {
            return Err(config("unknown authentication mode"));
        }
        if mode == "google" {
            return Err(config(
                "Google OAuth/Vertex routing is not implemented in native connection",
            ));
        }
        let base = value(cfg, "api_base", own);
        let endpoint = ApprovedHttpsEndpoint::new(base, origin, protocol)?;
        let explicit = cfg["chatgpt_account"].as_str().filter(|s| !s.is_empty());
        let account = explicit.or(meta["active"].as_str());
        let ready =
            account.is_some_and(|subject| names(&meta["ready_accounts"]).any(|s| s == subject));
        let named = value(cfg, "api_key_env", "");
        let present = |key: &str| names(&meta["available_keys"]).any(|s| s == key);
        let plan=auth_policy_rs::port::plan_signs(json!({"provider":name,"mode":mode,"base":base,
            "explicit_account":explicit.is_some(),"gateway":truth(&cfg["gateway"]),"named_key":named,
            "custom_key_present":!named.is_empty()&&present(named),"has_login":ready})).map_err(|_|config("invalid plan options"))?;
        if explicit.is_some() && !plan {
            return Err(config(
                "selected ChatGPT account requires the official Responses endpoint",
            ));
        }
        if plan || mode == "chatgpt" {
            // Deliberately stricter than the original legacy unpinned explicit
            // mode: no plan credential may be sent to an arbitrary gateway.
            if !plan
                || !matches!(protocol, Protocol::Responses)
                || base.trim_end_matches('/') != OFFICIAL
                || truth(&cfg["gateway"])
            {
                return Err(config(
                    "ChatGPT credentials require the official Responses endpoint",
                ));
            }
            if !ready {
                return Err(login("selected ChatGPT account needs sign-in"));
            }
            return Ok(Self {
                endpoint,
                protocol,
                kind: Kind::ChatGpt,
                account: account.map(str::to_owned),
                key_name: None,
            });
        }
        let key_name = auth_policy_rs::port::key_name(
            json!({"named":named,"base":base,"own":own,"default_key":key}),
        )
        .map_err(|_| config("invalid API key selection"))?;
        if let Some(k) = &key_name
            && !safe_env(k)
        {
            return Err(config("invalid API key variable name"));
        }
        let key_name = key_name.filter(|k| present(k));
        let kind = if matches!(mode, "auto" | "api_key") && key_name.is_some() {
            Kind::ApiKey
        } else {
            Kind::None
        };
        if mode == "api_key" && kind == Kind::None {
            return Err(login("selected API key is unavailable"));
        }
        Ok(Self {
            endpoint,
            protocol,
            kind,
            account: None,
            key_name: if kind == Kind::ApiKey { key_name } else { None },
        })
    }
    pub fn metadata(&self) -> Value {
        json!({"kind":self.kind.name(),"account":self.account,"key_name":self.key_name,"endpoint":self.endpoint.url().as_str()})
    }
}

fn private_options() -> OpenOptions {
    let mut opts = OpenOptions::new();
    opts.follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    opts
}
fn safe_root(path: &Path) -> Result<Dir> {
    let m = std::fs::symlink_metadata(path).map_err(storage)?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err(config(
            "auth fixture requires an existing private directory",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if m.permissions().mode() & 0o077 != 0 || m.uid() != rustix::process::getuid().as_raw() {
            return Err(config("auth fixture directory must be owner-only"));
        }
    }
    let dir = Dir::open_ambient_dir(path, ambient_authority()).map_err(storage)?;
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt as CapMetadataExt;
        use std::os::unix::fs::MetadataExt as StdMetadataExt;
        let opened = dir.dir_metadata().map_err(storage)?;
        if opened.dev() != m.dev() || opened.ino() != m.ino() {
            return Err(config("auth fixture directory changed during open"));
        }
    }
    Ok(dir)
}
fn read(d: &Dir, name: &str) -> Result<Zeroizing<Vec<u8>>> {
    if !d.symlink_metadata(name).map_err(storage)?.is_file() {
        return Err(config("auth fixture file must be a regular file"));
    }
    let mut opt = private_options();
    opt.read(true);
    let f = d.open_with(name, &opt).map_err(storage)?;
    let m = f.metadata().map_err(storage)?;
    if !m.is_file() || m.len() > MAX as u64 {
        return Err(config("auth fixture file is invalid or too large"));
    }
    #[cfg(unix)]
    {
        use cap_std::fs::{MetadataExt, PermissionsExt};
        if m.permissions().mode() & 0o077 != 0
            || m.uid() != rustix::process::getuid().as_raw()
            || m.nlink() != 1
            || m.dev() != d.dir_metadata().map_err(storage)?.dev()
        {
            return Err(config(
                "auth fixture file must be owner-only and not hard-linked",
            ));
        }
    }
    let mut bytes = Zeroizing::new(Vec::new());
    f.take(MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(storage)?;
    if bytes.len() > MAX {
        return Err(config("auth fixture file is too large"));
    }
    Ok(bytes)
}
fn atomic(d: &Dir, name: &str, raw: &[u8]) -> Result<()> {
    if raw.len() > MAX {
        return Err(config("auth fixture file is too large"));
    }
    let temp = format!(".auth-{}.tmp", crate::token().map_err(storage)?);
    let mut opt = private_options();
    opt.write(true).create_new(true);
    let mut f = d.open_with(&temp, &opt).map_err(storage)?;
    let result = (|| -> std::io::Result<()> {
        f.write_all(raw)?;
        f.sync_all()?;
        drop(f);
        d.rename(&temp, d, name)?;
        #[cfg(unix)]
        {
            d.open(".")?.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = d.remove_file(&temp);
    }
    result.map_err(storage)
}
fn validate_state(v: &Value) -> Result<()> {
    let accounts = v["accounts"]
        .as_object()
        .ok_or(config("fixture account store must contain accounts"))?;
    if accounts.len() > 100
        || v.get("active")
            .is_some_and(|a| !a.is_null() && !a.is_string())
    {
        return Err(config("invalid fixture account store"));
    }
    for (subject, a) in accounts {
        if subject.is_empty() || subject.len() > 256 || !a.is_object() {
            return Err(config("invalid fixture account record"));
        }
        for k in ["access_token", "refresh_token", "id_token", "client_id"] {
            if a.get(k).is_some_and(|x| !x.as_str().is_some_and(synthetic)) {
                return Err(config(
                    "fixture account accepts synthetic tokens and client IDs only",
                ));
            }
        }
        if a.get("scopes")
            .is_some_and(|s| !s.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
        {
            return Err(config("invalid fixture scopes"));
        }
        if a.get("expires_at")
            .is_some_and(|v| !v.as_f64().is_some_and(f64::is_finite))
        {
            return Err(config("invalid fixture expiry"));
        }
    }
    if let Some(keys) = v.get("api_keys") {
        let keys = keys.as_object().ok_or(config("invalid fixture key map"))?;
        if keys.len() > 100
            || keys
                .iter()
                .any(|(k, v)| !safe_env(k) || !v.as_str().is_some_and(synthetic))
        {
            return Err(config("fixture API keys must be synthetic"));
        }
    }
    Ok(())
}
fn clock() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct QuotaIdentity {
    pub(crate) subject: String,
    pub(crate) email: String,
    registration: String,
    saved_at: String,
    pub(crate) ready: bool,
}
pub struct AuthLab {
    dir: Dir,
}
pub struct Access {
    pub account: String,
    pub refreshed: bool,
    pub credential: Credential,
}
impl AuthLab {
    pub fn initialize(path: &Path, data: Value) -> Result<Self> {
        validate_state(&data)?;
        let dir = safe_root(path)?;
        if dir.entries().map_err(storage)?.next().is_some() {
            return Err(config(
                "auth fixture initialization requires an empty directory",
            ));
        }
        // Exclusive first file prevents concurrent initializers from replacing
        // each other's records after both observed an empty directory.
        let mut opt = private_options();
        opt.write(true).create_new(true);
        let _created = dir.open_with("auth.lock", &opt).map_err(storage)?;
        let lab = Self { dir };
        lab.save(&data)?;
        atomic(&lab.dir, ".native-auth-fixture", MARKER.as_bytes())?;
        Ok(lab)
    }
    pub fn open(path: &Path) -> Result<Self> {
        let dir = safe_root(path)?;
        if read(&dir, ".native-auth-fixture")?.as_slice() != MARKER.as_bytes() {
            return Err(config("directory is not an auth fixture"));
        }
        let lab = Self { dir };
        lab.load()?;
        Ok(lab)
    }
    fn load(&self) -> Result<Value> {
        let raw = read(&self.dir, "auth.json")?;
        let data =
            serde_json::from_slice(&raw).map_err(|_| config("invalid fixture account JSON"))?;
        validate_state(&data)?;
        Ok(data)
    }
    fn save(&self, data: &Value) -> Result<()> {
        validate_state(data)?;
        let mut raw = Zeroizing::new(
            serde_json::to_vec_pretty(data).map_err(|_| config("invalid fixture account JSON"))?,
        );
        raw.push(b'\n');
        atomic(&self.dir, "auth.json", &raw)
    }
    pub(crate) fn quota_identity(&self, subject: Option<&str>) -> Result<Option<QuotaIdentity>> {
        let data = self.load()?;
        let Some(subject) = subject.or(data["active"].as_str()) else {
            return Ok(None);
        };
        let a = &data["accounts"][subject];
        if !a.is_object() {
            return Err(config("unknown fixture account"));
        }
        Ok(Some(QuotaIdentity {
            subject: subject.to_owned(),
            email: a["email"].as_str().unwrap_or_default().to_owned(),
            registration: a["client_id"].as_str().unwrap_or_default().to_owned(),
            saved_at: a["saved_at"].as_str().unwrap_or_default().to_owned(),
            ready: truth(&a["refresh_token"]) && truth(&a["plan_usage"]),
        }))
    }
    pub fn metadata(&self) -> Result<Value> {
        let v = self.load()?;
        let accounts = v["accounts"]
            .as_object()
            .ok_or(config("invalid fixture accounts"))?;
        Ok(
            json!({"active":v["active"],"ready_accounts":accounts.iter().filter(|(_,a)|truth(&a["refresh_token"])&&truth(&a["plan_usage"])).map(|(s,_)|s).collect::<Vec<_>>(),
            "available_keys":v["api_keys"].as_object().map(|m|m.keys().collect::<Vec<_>>()).unwrap_or_default()}),
        )
    }
    /// Only the marked synthetic auth lab may dispatch from saved config.
    pub fn prepare_saved(
        &self,
        selection: &Value,
        origin: &str,
    ) -> Result<crate::session_route::PreparedSession> {
        crate::legacy_store::prepare_from_dir(&self.dir, selection, &self.metadata()?, origin)
    }
    pub fn api_key(&self, name: &str, protocol: Protocol) -> Result<Credential> {
        if !safe_env(name) {
            return Err(config("invalid API key variable name"));
        }
        let v = self.load()?;
        let s = v["api_keys"][name]
            .as_str()
            .filter(|s| synthetic(s))
            .ok_or(login("selected fixture API key is unavailable"))?;
        Ok(if matches!(protocol, Protocol::Anthropic) {
            Credential::AnthropicKey(s.to_owned())
        } else {
            Credential::Bearer(s.to_owned())
        })
    }
    async fn lock(&self, deadline: Instant, cancel: &mut watch::Receiver<bool>) -> Result<File> {
        if let Ok(m) = self.dir.symlink_metadata("auth.lock")
            && !m.is_file()
        {
            return Err(config("auth lock must be a regular file"));
        }
        let mut opt = private_options();
        opt.read(true).write(true).create(true);
        let file = self
            .dir
            .open_with("auth.lock", &opt)
            .map_err(storage)?
            .into_std();
        let metadata = file.metadata().map_err(storage)?;
        if !metadata.is_file() {
            return Err(config("auth lock must be a regular file"));
        }
        #[cfg(unix)]
        {
            use cap_std::fs::MetadataExt as CapMetadataExt;
            use std::os::unix::fs::MetadataExt;
            if metadata.uid() != rustix::process::getuid().as_raw()
                || metadata.nlink() != 1
                || metadata.dev() != self.dir.dir_metadata().map_err(storage)?.dev()
            {
                return Err(config("auth lock must not be hard-linked"));
            }
        }
        loop {
            if *cancel.borrow() {
                return Err(error("Cancelled", "refresh cancelled"));
            }
            if Instant::now() >= deadline {
                return Err(error("Timeout", "auth lock deadline exceeded"));
            }
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(std::fs::TryLockError::WouldBlock) => tokio::select! {
                    _=cancel.wait_for(|v|*v)=>return Err(error("Cancelled","refresh cancelled")),
                    _=tokio::time::sleep(Duration::from_millis(10))=>{}
                },
                Err(std::fs::TryLockError::Error(e)) => return Err(storage(e)),
            }
        }
    }
    fn decision(a: &Value, force: bool, locked: bool, same: bool) -> Result<String> {
        auth_policy_rs::port::refresh_decision(json!({"has_refresh":truth(&a["refresh_token"]),"explicit":true,
            "plan_usage":truth(&a["plan_usage"]),"expires_at":a["expires_at"].as_f64().unwrap_or(0.0),"now":clock(),
            "force":force,"locked":locked,"same_access":same})).map_err(|_|config("invalid fixture expiry"))
    }
    fn reuse(subject: &str, a: &Value, refreshed: bool) -> Result<Access> {
        let s = a["access_token"]
            .as_str()
            .filter(|s| synthetic(s))
            .ok_or(login("selected fixture account needs sign-in"))?;
        Ok(Access {
            account: subject.to_owned(),
            refreshed,
            credential: Credential::Bearer(s.to_owned()),
        })
    }
    pub async fn access(
        &self,
        subject: Option<&str>,
        force: bool,
        refresh: &RefreshClient,
        bounds: Bounds,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<Access> {
        if *cancel.borrow() {
            return Err(error("Cancelled", "refresh cancelled"));
        }
        if refresh.url.host_str() != Some("127.0.0.1") {
            return Err(config("auth fixture requires numeric loopback refresh"));
        }
        let deadline = Instant::now() + bounds.total;
        let initial = self.load()?;
        let subject = subject
            .or(initial["active"].as_str())
            .ok_or(login("no selected fixture account"))?
            .to_owned();
        let a = &initial["accounts"][&subject];
        let action = Self::decision(a, force, false, true)?;
        if action == "login" {
            return Err(login("selected fixture account needs sign-in"));
        }
        if action == "reuse" {
            return Self::reuse(&subject, a, false);
        }
        let seen = Zeroizing::new(a["access_token"].as_str().unwrap_or("").to_owned());
        // Pin the subject before waiting; a concurrent change to active must not switch accounts.
        let _lock = self.lock(deadline, &mut cancel).await?;
        let mut data = self.load()?;
        let a = &data["accounts"][&subject];
        let action = Self::decision(
            a,
            force,
            true,
            a["access_token"].as_str().unwrap_or("") == seen.as_str(),
        )?;
        if action == "login" {
            return Err(login("selected fixture account needs sign-in"));
        }
        if action == "reuse" {
            return Self::reuse(&subject, a, false);
        }
        let client_id = a["client_id"]
            .as_str()
            .filter(|s| synthetic(s))
            .ok_or(login("fixture client ID unavailable"))?;
        let refresh_token = a["refresh_token"]
            .as_str()
            .ok_or(login("fixture refresh unavailable"))?;
        let token = match refresh
            .refresh(
                client_id,
                refresh_token,
                deadline.saturating_duration_since(Instant::now()),
                cancel,
            )
            .await
        {
            Ok(t) => t,
            Err(e) => {
                if e.kind == "NeedLogin"
                    && e.code.as_ref().is_some_and(|c| {
                        auth_policy_rs::port::terminal_refresh(json!(c)).unwrap_or(false)
                    })
                {
                    if let Some(a) = data["accounts"][&subject].as_object_mut() {
                        for k in ["access_token", "refresh_token", "id_token", "expires_at"] {
                            a.shift_remove(k);
                        }
                    }
                    self.save(&data)?;
                }
                return Err(e);
            }
        };
        let updated = apply_token(a, &token)?;
        data["accounts"][&subject] = updated;
        self.save(&data)?;
        let a = &data["accounts"][&subject];
        if !truth(&a["plan_usage"]) {
            return Err(login(
                "plan usage is no longer enabled for selected fixture account",
            ));
        }
        Self::reuse(&subject, a, true)
    }
}

fn apply_token(a: &Value, token: &Value) -> Result<Value> {
    let mut updated = a.clone();
    let access = token["access_token"]
        .as_str()
        .filter(|s| synthetic(s))
        .ok_or(error(
            "AuthError",
            "fixture token response missing or invalid access token",
        ))?;
    let rotated = token["refresh_token"]
        .as_str()
        .filter(|s| synthetic(s))
        .ok_or(error(
            "AuthError",
            "fixture token response missing or invalid refresh token",
        ))?;
    let expires = token["expires_in"]
        .as_f64()
        .or_else(|| token["expires_in"].as_str()?.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .ok_or(error(
            "AuthError",
            "fixture token response has invalid expiry",
        ))?;
    if token
        .get("token_type")
        .is_some_and(|v| !v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("bearer")))
    {
        return Err(error("AuthError", "fixture token type unsupported"));
    }
    let meta=auth_policy_rs::port::token_metadata(json!({"scope":token["scope"].as_str().unwrap_or(""),"old_scopes":a.get("scopes").cloned().unwrap_or(json!([])),
            "expires_in":expires,"now":clock()})).map_err(|_|error("AuthError","invalid fixture token metadata"))?;
    for k in ["scopes", "plan_usage", "expires_at"] {
        updated[k] = meta[k].clone();
    }
    updated["access_token"] = json!(access);
    updated["refresh_token"] = json!(rotated);
    updated["token_type"] = json!("Bearer");
    if truth(&token["id_token"]) {
        let id = token["id_token"]
            .as_str()
            .filter(|s| synthetic(s))
            .ok_or(error(
                "AuthError",
                "fixture token response has invalid ID token",
            ))?;
        updated["id_token"] = json!(id);
    }
    let saved_at = time::OffsetDateTime::now_utc()
        .format(time::macros::format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second]Z"
        ))
        .map_err(|_| error("AuthError", "fixture token timestamp unavailable"))?;
    updated["saved_at"] = json!(saved_at);
    Ok(updated)
}

pub struct RefreshClient {
    url: Url,
    client: Client,
}
impl RefreshClient {
    fn endpoint(base: &str, origin: &str) -> Result<Url> {
        let base = transport::approved_base(base, origin)?;
        Url::parse(&format!(
            "{}/api/accounts/oauth/token",
            base.as_str().trim_end_matches('/')
        ))
        .map_err(|_| config("invalid refresh endpoint"))
    }
    pub fn local_test(base: &str, origin: &str, ca: &[u8], connect: Duration) -> Result<Self> {
        let url = Self::endpoint(base, origin)?;
        if url.host_str() != Some("127.0.0.1")
            || url.port().is_none()
            || ca.is_empty()
            || ca.len() > 65536
            || connect.is_zero()
        {
            return Err(config(
                "refresh fixture requires numeric loopback and a test CA",
            ));
        }
        let cert = Certificate::from_pem(ca).map_err(|_| config("invalid refresh test root"))?;
        let client = HttpsTransport::builder(connect)
            .tls_certs_only([cert])
            .build()
            .map_err(|_| error("Transport", "could not initialize refresh TLS client"))?;
        Ok(Self { url, client })
    }
    async fn refresh(
        &self,
        client_id: &str,
        refresh: &str,
        remaining: Duration,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<Value> {
        if remaining.is_zero() {
            return Err(error("Timeout", "refresh deadline exceeded"));
        }
        if *cancel.borrow() {
            return Err(error("Cancelled", "refresh cancelled"));
        }
        // For the current isolated store all tokens and clients are synthetic.
        if !synthetic(client_id) || !synthetic(refresh) {
            return Err(config(
                "native auth fixture refuses non-synthetic credentials",
            ));
        }
        let request = async {
            let form = [
                ("grant_type", "refresh_token"),
                ("client_id", client_id),
                ("refresh_token", refresh),
                ("resource", OFFICIAL),
            ];
            let response = self
                .client
                .post(self.url.clone())
                .header(reqwest::header::ACCEPT, "application/json")
                .header(
                    reqwest::header::USER_AGENT,
                    concat!("freehand/", env!("CARGO_PKG_VERSION")),
                )
                .form(&form)
                .send()
                .await
                .map_err(|_| error("AuthError", "token refresh transport failed"))?;
            let status = response.status().as_u16();
            if (300..400).contains(&status) {
                return Err(error("AuthError", "token refresh redirect refused"));
            }
            let mut chunks = response.bytes_stream();
            let mut raw = Zeroizing::new(Vec::new());
            while let Some(chunk) = chunks.next().await {
                let chunk =
                    chunk.map_err(|_| error("AuthError", "token refresh response interrupted"))?;
                if raw.len().saturating_add(chunk.len()) > MAX {
                    return Err(error("AuthError", "token response is too large"));
                }
                raw.extend_from_slice(&chunk);
            }
            let parsed = serde_json::from_slice::<Value>(&raw);
            if !(200..300).contains(&status) {
                let parsed = parsed.unwrap_or(Value::Null);
                let err = &parsed["error"];
                let code = if err.is_object() {
                    err["code"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| err["type"].as_str())
                } else {
                    err.as_str().or_else(|| parsed["code"].as_str())
                };
                let terminal = code.is_some_and(|c| {
                    auth_policy_rs::port::terminal_refresh(json!(c)).unwrap_or(false)
                });
                return Err(Failure {
                    kind: if terminal { "NeedLogin" } else { "AuthError" },
                    message: if terminal {
                        "selected fixture sign-in is no longer valid".into()
                    } else {
                        "token refresh HTTP error".into()
                    },
                    status: Some(status),
                    code: if terminal {
                        code.map(str::to_owned)
                    } else {
                        None
                    },
                    retry_after: None,
                });
            }
            let parsed = parsed.map_err(|_| error("AuthError", "invalid token response JSON"))?;
            if !parsed.is_object() {
                return Err(error("AuthError", "token response must be an object"));
            }
            Ok(parsed)
        };
        tokio::select! {
            biased;
            _=cancel.wait_for(|v|*v)=>Err(error("Cancelled","refresh cancelled")),
            result=tokio::time::timeout(remaining,request)=>result.map_err(|_|error("Timeout","refresh deadline exceeded"))?
        }
    }
}
