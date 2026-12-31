//! Origin-checked account transactions and immutable session dispatch. The
//! original-store live boundary requires explicit operator consent; tests use
//! separate marked fixtures, never original credentials or a real provider.
#![forbid(unsafe_code)]
use crate::{
    legacy_store::PrivateJson,
    provider::{self, Bounds, Failure, Protocol, Result},
    session_route::PreparedSession,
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
const AUTH_ORIGIN: &str = "https://auth.openai.com";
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
enum StoreMode {
    Fixture,
    Original,
}
impl StoreMode {
    fn valid(self, s: &str) -> bool {
        match self {
            Self::Fixture => synthetic(s),
            Self::Original => {
                !s.starts_with("fixture-")
                    && !s.is_empty()
                    && s.len() <= 8192
                    && s.bytes().all(|b| (b'!'..=b'~').contains(&b))
            }
        }
    }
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
fn validate_state(v: &Value, mode: StoreMode) -> Result<()> {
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
            if a.get(k).is_some_and(|x| {
                !(mode == StoreMode::Original && x.is_null())
                    && !x.as_str().is_some_and(|s| mode.valid(s))
            }) {
                return Err(config(
                    "account store contains an invalid credential for its mode",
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
                .any(|(k, v)| !safe_env(k) || !v.as_str().is_some_and(|s| mode.valid(s)))
        {
            return Err(config(
                "account store contains an invalid API key for its mode",
            ));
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
    mode: StoreMode,
}
pub struct Access {
    pub account: String,
    pub refreshed: bool,
    pub credential: Credential,
}
impl AuthLab {
    pub fn initialize(path: &Path, data: Value) -> Result<Self> {
        validate_state(&data, StoreMode::Fixture)?;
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
        let lab = Self {
            dir,
            mode: StoreMode::Fixture,
        };
        lab.save(&data)?;
        atomic(&lab.dir, ".native-auth-fixture", MARKER.as_bytes())?;
        Ok(lab)
    }
    pub fn open(path: &Path) -> Result<Self> {
        let dir = safe_root(path)?;
        if read(&dir, ".native-auth-fixture")?.as_slice() != MARKER.as_bytes() {
            return Err(config("directory is not an auth fixture"));
        }
        let lab = Self {
            dir,
            mode: StoreMode::Fixture,
        };
        lab.load()?;
        Ok(lab)
    }
    fn load(&self) -> Result<PrivateJson> {
        let raw = read(&self.dir, "auth.json")?;
        let mut data =
            PrivateJson(serde_json::from_slice(&raw).map_err(|_| config("invalid account JSON"))?);
        if self.mode == StoreMode::Original {
            let map = data.as_object_mut().ok_or(config("invalid account JSON"))?;
            map.entry("active").or_insert(Value::Null);
            map.entry("accounts").or_insert_with(|| json!({}));
        }
        validate_state(&data, self.mode)?;
        Ok(data)
    }
    fn save(&self, data: &Value) -> Result<()> {
        validate_state(data, self.mode)?;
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
        let email = a["email"].as_str().unwrap_or_default();
        // Multiple registrations may share an email. The CLI has no stable
        // OAuth registration ID in account/read; refuse ambiguous live matches.
        if self.mode == StoreMode::Original
            && (!email.is_ascii()
                || email.trim().is_empty()
                || data["accounts"].as_object().is_some_and(|accounts| {
                    accounts.iter().any(|(id, other)| {
                        id != subject
                            && other["email"]
                                .as_str()
                                .is_some_and(|x| x.trim().eq_ignore_ascii_case(email.trim()))
                    })
                }))
        {
            return Ok(None);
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
            .filter(|s| self.mode.valid(s))
            .ok_or(login("selected saved API key is unavailable"))?;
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
    fn reuse(&self, subject: &str, a: &Value, refreshed: bool) -> Result<Access> {
        let s = a["access_token"]
            .as_str()
            .filter(|s| self.mode.valid(s))
            .ok_or(login("selected account needs sign-in"))?;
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
        if refresh.mode != self.mode {
            return Err(config(
                "credential store and refresh transport modes do not match",
            ));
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
            return self.reuse(&subject, a, false);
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
            return self.reuse(&subject, a, false);
        }
        let client_id = a["client_id"]
            .as_str()
            .filter(|s| self.mode.valid(s))
            .ok_or(login("selected account client ID unavailable"))?;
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
                            if let Some(v) = a.shift_remove(k) {
                                drop(PrivateJson(v));
                            }
                        }
                    }
                    self.save(&data)?;
                }
                return Err(e);
            }
        };
        let updated = apply_token_mode(a, &token, self.mode)?;
        let _old = PrivateJson(std::mem::replace(&mut data["accounts"][&subject], updated));
        self.save(&data)?;
        let a = &data["accounts"][&subject];
        if !truth(&a["plan_usage"]) {
            return Err(login(
                "plan usage is no longer enabled for selected fixture account",
            ));
        }
        self.reuse(&subject, a, true)
    }
}

fn apply_token_mode(a: &Value, token: &Value, mode: StoreMode) -> Result<Value> {
    let mut updated = PrivateJson(a.clone());
    let access = token["access_token"]
        .as_str()
        .filter(|s| mode.valid(s))
        .ok_or(error(
            "AuthError",
            "fixture token response missing or invalid access token",
        ))?;
    let rotated = token["refresh_token"]
        .as_str()
        .filter(|s| mode.valid(s))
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
    drop(PrivateJson(std::mem::replace(
        &mut updated["access_token"],
        json!(access),
    )));
    drop(PrivateJson(std::mem::replace(
        &mut updated["refresh_token"],
        json!(rotated),
    )));
    updated["token_type"] = json!("Bearer");
    if truth(&token["id_token"]) {
        let id = token["id_token"]
            .as_str()
            .filter(|s| mode.valid(s))
            .ok_or(error(
                "AuthError",
                "fixture token response has invalid ID token",
            ))?;
        drop(PrivateJson(std::mem::replace(
            &mut updated["id_token"],
            json!(id),
        )));
    }
    let saved_at = time::OffsetDateTime::now_utc()
        .format(time::macros::format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second]Z"
        ))
        .map_err(|_| error("AuthError", "fixture token timestamp unavailable"))?;
    updated["saved_at"] = json!(saved_at);
    Ok(std::mem::take(&mut updated.0))
}

pub struct RefreshClient {
    url: Url,
    client: Client,
    mode: StoreMode,
    #[cfg(test)]
    test_reply: Option<std::sync::Mutex<Option<Result<Value>>>>,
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
        Ok(Self {
            url,
            client,
            mode: StoreMode::Fixture,
            #[cfg(test)]
            test_reply: None,
        })
    }
    fn official(connect: Duration) -> Result<Self> {
        if connect.is_zero() {
            return Err(config("positive refresh timeout required"));
        }
        let url = Self::endpoint(AUTH_ORIGIN, AUTH_ORIGIN)?;
        let client = HttpsTransport::builder(connect)
            .build()
            .map_err(|_| error("Transport", "could not initialize refresh TLS client"))?;
        Ok(Self {
            url,
            client,
            mode: StoreMode::Original,
            #[cfg(test)]
            test_reply: None,
        })
    }
    async fn refresh(
        &self,
        client_id: &str,
        refresh: &str,
        remaining: Duration,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<PrivateJson> {
        if remaining.is_zero() {
            return Err(error("Timeout", "refresh deadline exceeded"));
        }
        if *cancel.borrow() {
            return Err(error("Cancelled", "refresh cancelled"));
        }
        // The transport mode determines which token shape it accepts.
        if !self.mode.valid(client_id) || !self.mode.valid(refresh) {
            return Err(config(
                "refresh credentials are invalid for selected transport mode",
            ));
        }
        // Compile-time test-only original-mode reply. Production binaries have
        // no path from any input to this branch or to a non-official auth origin.
        #[cfg(test)]
        if let Some(reply) = &self.test_reply {
            let result = reply
                .lock()
                .map_err(|_| config("test reply lock"))?
                .take()
                .ok_or(config("test refresh invoked twice"))?;
            return tokio::select! {
                biased;
                _=cancel.wait_for(|v|*v)=>Err(error("Cancelled","refresh cancelled")),
                _=tokio::time::sleep(remaining)=>Err(error("Timeout","refresh deadline exceeded")),
                _=tokio::time::sleep(Duration::from_millis(50))=>result.map(PrivateJson)
            };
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
                let parsed = PrivateJson(parsed.unwrap_or(Value::Null));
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
            Ok(PrivateJson(parsed))
        };
        tokio::select! {
            biased;
            _=cancel.wait_for(|v|*v)=>Err(error("Cancelled","refresh cancelled")),
            result=tokio::time::timeout(remaining,request)=>result.map_err(|_|error("Timeout","refresh deadline exceeded"))?
        }
    }
}

/// Immutable account + model + provider capability tied to the exact selected
/// directory descriptor. Only metadata crosses the app boundary. The optional
/// connected text actor is the only production observer.
pub struct BoundSession {
    store: AuthLab,
    prepared: PreparedSession,
}

struct DispatchRequest<'a> {
    id: Option<&'a str>,
    body: Value,
    force: bool,
    bounds: Bounds,
    cancel: watch::Receiver<bool>,
}

impl BoundSession {
    pub(crate) fn original(dir: Dir, prepared: PreparedSession) -> Result<Self> {
        for marker in [".native-auth-fixture", oauth::SIGNED_MARKER] {
            match dir.symlink_metadata(marker) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                _ => return Err(config("fixture directory may not bind a live connection")),
            }
        }
        Ok(Self {
            store: AuthLab {
                dir,
                mode: StoreMode::Original,
            },
            prepared,
        })
    }

    pub fn metadata(&self) -> Value {
        self.prepared.metadata()
    }

    /// Explicit production caller: only a trusted operator action can grant
    /// dispatch. The exact pinned route, not a caller-provided endpoint, supplies
    /// provider transport; refresh is fixed to the official OAuth origin.
    /// Native connected text requires explicit startup consent; tests use fixtures.
    pub async fn dispatch_live(
        &self,
        operator_approved: bool,
        session_id: Option<&str>,
        body: Value,
        force_refresh: bool,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
    ) -> Result<Value> {
        self.dispatch_live_inner(
            operator_approved,
            session_id,
            body,
            force_refresh,
            bounds,
            cancel,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn dispatch_live_inner(
        &self,
        operator_approved: bool,
        session_id: Option<&str>,
        mut body: Value,
        force_refresh: bool,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
        observer: Option<&mut provider::LiveObserver<'_>>,
    ) -> Result<Value> {
        if !operator_approved || self.store.mode != StoreMode::Original {
            return Err(config(
                "live provider dispatch requires explicit operator approval and original store",
            ));
        }
        if *cancel.borrow() {
            return Err(error("Cancelled", "provider dispatch cancelled"));
        }
        self.prepared.prepare_request(&mut body)?;
        let transport = HttpsTransport::new(self.prepared.route.endpoint.clone(), bounds.idle)?;
        let refresh = if self.prepared.route.kind == Kind::ChatGpt {
            Some(RefreshClient::official(bounds.idle)?)
        } else {
            None
        };
        self.dispatch(
            transport,
            refresh,
            DispatchRequest {
                id: session_id,
                body,
                force: force_refresh,
                bounds,
                cancel,
            },
            observer,
        )
        .await
    }

    /// Same pinned dispatch transaction, but a marked store and a dedicated
    /// numeric-loopback TLS peer are compulsory. This cannot read original
    /// credentials or send a request to a real provider.
    pub async fn dispatch_fixture(
        &self,
        spec: &Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
    ) -> Result<Value> {
        self.dispatch_fixture_inner(spec, bounds, cancel, None)
            .await
    }

    async fn dispatch_fixture_inner(
        &self,
        spec: &Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
        observer: Option<&mut provider::LiveObserver<'_>>,
    ) -> Result<Value> {
        if self.store.mode != StoreMode::Fixture || spec["body"]["model"] != "offline-fixture" {
            return Err(config(
                "saved-config dispatch fixture requires a marked synthetic store and offline model",
            ));
        }
        if *cancel.borrow() {
            return Err(error("Cancelled", "provider dispatch cancelled"));
        }
        let mut body = spec["body"].clone();
        self.prepared.prepare_request(&mut body)?;
        let get = |name: &str| {
            spec[name]
                .as_str()
                .ok_or(config("missing fixture transport setting"))
        };
        let ca = get("ca_pem")?.as_bytes();
        let endpoint = ApprovedHttpsEndpoint::new(
            get("provider_base")?,
            get("provider_origin")?,
            self.prepared.route.protocol,
        )?;
        let transport = HttpsTransport::local_test(endpoint, ca, bounds.idle)?;
        let refresh = if self.prepared.route.kind == Kind::ChatGpt {
            Some(RefreshClient::local_test(
                get("refresh_base")?,
                get("refresh_origin")?,
                ca,
                bounds.idle,
            )?)
        } else {
            None
        };
        self.dispatch(
            transport,
            refresh,
            DispatchRequest {
                id: spec["session_id"].as_str(),
                body,
                force: spec["force"].as_bool().unwrap_or(false),
                bounds,
                cancel,
            },
            observer,
        )
        .await
    }

    // All secret-bearing operations live inside this boundary. The caller
    // cannot replace its endpoint or change provider/account after acquisition.
    async fn dispatch(
        &self,
        transport: HttpsTransport,
        refresh: Option<RefreshClient>,
        request: DispatchRequest<'_>,
        observer: Option<&mut provider::LiveObserver<'_>>,
    ) -> Result<Value> {
        let DispatchRequest {
            id,
            body,
            force,
            bounds,
            cancel,
        } = request;
        let started = Instant::now();
        let route = &self.prepared.route;
        let (credential, refreshed) = match route.kind {
            Kind::ChatGpt => {
                let account = route
                    .account
                    .as_deref()
                    .ok_or(config("missing pinned account"))?;
                let peer = refresh
                    .as_ref()
                    .ok_or(config("missing refresh transport"))?;
                let access = self
                    .store
                    .access(Some(account), force, peer, bounds, cancel.clone())
                    .await?;
                if access.account != account {
                    return Err(config("credential account did not match pinned route"));
                }
                (access.credential, access.refreshed)
            }
            Kind::ApiKey => {
                let name = route
                    .key_name
                    .as_deref()
                    .ok_or(config("missing pinned key name"))?;
                (self.store.api_key(name, route.protocol)?, false)
            }
            Kind::None => (Credential::None, false),
        };
        let remaining = bounds.total.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(error("Timeout", "auth and request deadline exceeded"));
        }
        let bounds = Bounds {
            idle: bounds.idle,
            total: remaining,
        };
        let result = if let Some(observer) = observer {
            transport
                .call_bound_observed(&credential, id, body, bounds, cancel, observer)
                .await?
        } else {
            transport
                .call(&credential, id, body, bounds, cancel)
                .await?
        };
        Ok(json!({"route":route.metadata(),"refreshed":refreshed,"result":result}))
    }
}

impl AuthLab {
    /// Consumes the verified fixture store so the prepared route and the
    /// credentials cannot come from different directory handles.
    pub fn bind_saved(self, selection: &Value, origin: &str) -> Result<BoundSession> {
        if self.mode != StoreMode::Fixture {
            return Err(config("not an auth fixture"));
        }
        let prepared = self.prepare_saved(selection, origin)?;
        Ok(BoundSession {
            store: self,
            prepared,
        })
    }
}

/// Transport-only capability owned by the Workbench runtime, never constructed
/// from a user message or handed to a model. Only explicitly selected
/// Responses text or bounded workspace sessions are supported.
pub(crate) struct BoundAgent {
    session: BoundSession,
    fixture: Option<Value>,
    binding: Value,
    workspace: Option<crate::bound_workspace::Workspace>,
    shell: Option<crate::sandbox::Sandbox>,
    quota: Option<crate::quota::ApprovedQuota>,
}
impl BoundAgent {
    fn new(session: BoundSession, fixture: Option<Value>) -> Result<Self> {
        let is_fixture = fixture.is_some();
        let route = &session.prepared.route;
        if (route.kind == Kind::ChatGpt && route.protocol != Protocol::Responses)
            || (route.kind == Kind::ApiKey
                && route.protocol == Protocol::Responses
                && route.endpoint.url().as_str() != format!("{OFFICIAL}/responses"))
            || route.kind == Kind::None
            || (session.prepared.model == "offline-fixture") != is_fixture
            || (session.store.mode == StoreMode::Fixture) != is_fixture
        {
            return Err(config(
                "bound agent requires a supported selected authenticated connection in the matching mode",
            ));
        }
        #[cfg(unix)]
        let identity = {
            use cap_std::fs::MetadataExt;
            let m = session.store.dir.dir_metadata().map_err(storage)?;
            json!({"device":m.dev(),"inode":m.ino()})
        };
        #[cfg(not(unix))]
        let identity = return Err(config(
            "bound text agent requires Unix private directory identity",
        ));
        let mut binding = json!({
            "mode":if is_fixture {"fixture"} else {"live"},
            "route":session.metadata(),
            "auth_directory":identity,
        });
        // Preserve exact existing ChatGPT storage markers. New API routes
        // explicitly record their protocol, which is also pinned in metadata.
        if route.kind == Kind::ApiKey {
            binding["provider"] = json!(route.protocol.name());
        }
        let agent = Self {
            session,
            fixture,
            binding,
            workspace: None,
            shell: None,
            quota: None,
        };
        // A malformed profile must not place the credential itself in public
        // metadata (model name, gateway path, connection ID or directory marker).
        agent.check_selected_value(&agent.binding)?;
        Ok(agent)
    }
    pub(crate) fn live(session: BoundSession, operator_approved: bool) -> Result<Self> {
        if !operator_approved || session.prepared.route.kind != Kind::ChatGpt {
            return Err(config(
                "ChatGPT plan mode requires explicit launch approval and a ChatGPT connection",
            ));
        }
        Self::new(session, None)
    }
    pub(crate) fn live_key(session: BoundSession, operator_approved: bool) -> Result<Self> {
        if !operator_approved || session.prepared.route.kind != Kind::ApiKey {
            return Err(config(
                "API-key mode requires explicit paid-API launch approval and a saved key",
            ));
        }
        Self::new(session, None)
    }
    pub(crate) fn protocol(&self) -> Protocol {
        self.session.prepared.route.protocol
    }
    pub(crate) fn is_chatgpt(&self) -> bool {
        self.session.prepared.route.kind == Kind::ChatGpt
    }
    pub(crate) fn host(&self) -> &str {
        self.session
            .prepared
            .route
            .endpoint
            .url()
            .host_str()
            .unwrap_or("")
    }
    pub(crate) fn fixture(path: &Path, spec: Value) -> Result<Self> {
        // Refuse all non-transport fields, including user-supplied bodies, tokens,
        // cost controls or a live/approval flag. Saved config pins the model.
        if spec.as_object().is_none_or(|o| {
            o.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "selection"
                        | "approved_origin"
                        | "provider_base"
                        | "provider_origin"
                        | "refresh_base"
                        | "refresh_origin"
                        | "ca_pem"
                )
            })
        }) {
            return Err(config(
                "only bound synthetic transport settings are permitted",
            ));
        }
        let get = |name: &str| {
            spec[name]
                .as_str()
                .ok_or(config("missing fixture transport setting"))
        };
        let session = AuthLab::open(path)?.bind_saved(
            spec.get("selection").unwrap_or(&json!({})),
            get("approved_origin")?,
        )?;
        let ca = get("ca_pem")?.as_bytes();
        let endpoint = ApprovedHttpsEndpoint::new(
            get("provider_base")?,
            get("provider_origin")?,
            session.prepared.route.protocol,
        )?;
        HttpsTransport::local_test(endpoint, ca, Duration::from_secs(2))?;
        if session.prepared.route.kind == Kind::ChatGpt {
            RefreshClient::local_test(
                get("refresh_base")?,
                get("refresh_origin")?,
                ca,
                Duration::from_secs(2),
            )?;
        }
        Self::new(session, Some(spec))
    }
    pub(crate) fn with_workspace(mut self, path: &Path) -> std::io::Result<Self> {
        let workspace = crate::bound_workspace::Workspace::open(path, self.fixture.is_some())?;
        self.binding["workspace"] = workspace.binding();
        self.workspace = Some(workspace);
        Ok(self)
    }
    pub(crate) fn with_quota(mut self, quota: crate::quota::ApprovedQuota) -> Result<Self> {
        if self.synthetic() || !self.is_chatgpt() {
            return Err(config("live quota requires a ChatGPT plan connection"));
        }
        self.quota = Some(quota);
        Ok(self)
    }
    pub(crate) async fn quota_row(
        &self,
        fresh: bool,
        cancel: watch::Receiver<bool>,
    ) -> Option<Value> {
        let quota = self.quota.as_ref()?;
        let subject = self.session.prepared.route.account.as_deref()?;
        let mut row = quota
            .read(
                || self.session.store.quota_identity(Some(subject)),
                fresh,
                cancel,
            )
            .await;
        row["service"] = json!(if self.shell.is_some() {
            "LIVE · ChatGPT isolated Bash (quota may be used)"
        } else if self.workspace.is_some() {
            "LIVE · ChatGPT approved workspace (quota may be used)"
        } else {
            "LIVE · ChatGPT text only (quota may be used)"
        });
        Some(row)
    }
    pub(crate) fn manager_store(&self) -> Result<AuthLab> {
        if self.synthetic() || self.session.store.mode != StoreMode::Original {
            return Err(config(
                "connected account management requires original store",
            ));
        }
        Ok(AuthLab {
            dir: self.session.store.dir.try_clone().map_err(storage)?,
            mode: StoreMode::Original,
        })
    }
    pub(crate) fn with_shell(mut self, sandbox: crate::sandbox::Sandbox) -> std::io::Result<Self> {
        if self.synthetic() || self.workspace.is_none() {
            return Err(std::io::Error::other(
                "Shell requires an explicit live workspace",
            ));
        }
        sandbox.preflight(self.workspace.as_ref().expect("verified workspace"))?;
        self.binding["sandbox"] = sandbox.binding();
        self.shell = Some(sandbox);
        Ok(self)
    }
    pub(crate) fn shell(&self) -> Option<&crate::sandbox::Sandbox> {
        self.shell.as_ref()
    }
    pub(crate) fn workspace(&self) -> Option<&crate::bound_workspace::Workspace> {
        self.workspace.as_ref()
    }
    pub(crate) fn synthetic(&self) -> bool {
        self.fixture.is_some()
    }
    /// Workspace results are user data, but the selected account's own
    /// credentials may never enter a checkpoint or a follow-up request.
    pub(crate) fn check_selected_value(&self, value: &Value) -> Result<()> {
        let route = &self.session.prepared.route;
        if route.kind == Kind::ApiKey {
            let name = route
                .key_name
                .as_deref()
                .ok_or(config("missing selected key"))?;
            let credential = self.session.store.api_key(name, route.protocol)?;
            if credential
                .token()
                .is_some_and(|secret| transport::contains_secret(value, secret))
            {
                return Err(config(
                    "selected API-key material must not enter the session",
                ));
            }
            return Ok(());
        }
        let auth = self.session.store.load()?;
        let account = route
            .account
            .as_deref()
            .ok_or(config("missing selected account"))?;
        let record = &auth["accounts"][account];
        if !record.is_object() {
            return Err(config("bound account is no longer available"));
        }
        for key in ["access_token", "refresh_token", "id_token"] {
            if let Some(secret) = record[key].as_str().filter(|s| !s.is_empty())
                && transport::contains_secret(value, secret)
            {
                return Err(config(
                    "selected account credential material must not enter the session",
                ));
            }
        }
        Ok(())
    }
    pub(crate) fn model(&self) -> &str {
        &self.session.prepared.model
    }
    pub(crate) fn binding(&self) -> &Value {
        &self.binding
    }
    pub(crate) fn bounds(&self) -> Bounds {
        if self.fixture.is_some() {
            return Bounds::default();
        }
        let idle = Duration::from_millis(self.session.prepared.stream_idle_ms);
        // The original default waits five minutes between response data; do not
        // reuse the synthetic fixture's three-second idle deadline in live mode.
        Bounds {
            idle,
            total: Duration::from_secs(2400),
        }
    }
    pub(crate) async fn call(
        &self,
        affinity: &str,
        mut body: Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
        observer: Option<&mut provider::LiveObserver<'_>>,
    ) -> Result<Value> {
        // The cache identifier is generated and persisted by the session store.
        // Neither the body nor the UI can provide it.
        crate::transport::uuid_header(affinity)?;
        if self.protocol() == Protocol::Responses && self.session.prepared.cache_enabled {
            body["prompt_cache_key"] = json!(affinity);
        }
        let wrapped = if let Some(spec) = &self.fixture {
            let mut spec = spec.clone();
            spec["body"] = body;
            spec["session_id"] = json!(affinity);
            self.session
                .dispatch_fixture_inner(&spec, bounds, cancel, observer)
                .await?
        } else {
            self.session
                .dispatch_live_inner(true, Some(affinity), body, false, bounds, cancel, observer)
                .await?
        };
        Ok(wrapped["result"].clone())
    }
}

#[cfg(all(test, unix))]
mod original_store_tests {
    use super::*;
    use crate::legacy_store::LegacyStore;
    use std::os::unix::fs::PermissionsExt;

    fn put(home: &Path, name: &str, value: &Value) {
        let path = home.join(name);
        std::fs::write(&path, value.to_string()).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    fn home() -> (tempfile::TempDir, Value) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let original = json!({"active":"alice","accounts":{
            "alice":{"client_id":"canary-client-a","access_token":"canary-access-a","refresh_token":"canary-refresh-a","expires_at":clock()+3600.0,"scopes":["openid","chatgpt.tokens.use.direct"],"plan_usage":true},
            "bob":{"client_id":"canary-client-b","access_token":"canary-access-b","refresh_token":"canary-refresh-b","expires_at":clock()-20.0,"scopes":["openid","chatgpt.tokens.use.direct"],"plan_usage":true}
        },"api_keys":{"CUSTOM":"canary-api-key"},"future_schema_field":{"untouched":true}});
        put(dir.path(), "auth.json", &original);
        put(
            dir.path(),
            "config.json",
            &json!({"auth":"chatgpt","model":"gpt-6.3-astra","chatgpt_account":"bob"}),
        );
        (dir, original)
    }
    fn bind(home: &Path) -> BoundSession {
        LegacyStore::open(home)
            .unwrap()
            .bind(&json!({}), "https://api.openai.com")
            .unwrap()
    }
    fn bounds() -> Bounds {
        Bounds {
            idle: Duration::from_secs(1),
            total: Duration::from_secs(2),
        }
    }
    fn peer(response: Result<Value>) -> RefreshClient {
        let mut peer = RefreshClient::official(Duration::from_secs(1)).unwrap();
        assert_eq!(
            peer.url.as_str(),
            "https://auth.openai.com/api/accounts/oauth/token"
        );
        peer.test_reply = Some(std::sync::Mutex::new(Some(response)));
        peer
    }
    fn rotation() -> Value {
        json!({"access_token":"canary-rotated-access-b","refresh_token":"canary-rotated-refresh-b","expires_in":3600,"scope":"openid chatgpt.tokens.use.direct","token_type":"Bearer"})
    }

    #[tokio::test]
    async fn original_bound_session_requires_consent_and_matches_modes() {
        let (home, original) = home();
        let bound = bind(home.path());
        let (_tx, rx) = watch::channel(false);
        let before = std::fs::read(home.path().join("auth.json")).unwrap();
        let err = bound
            .dispatch_live(
                false,
                None,
                json!({"model":"gpt-6.3-astra"}),
                false,
                bounds(),
                rx.clone(),
            )
            .await
            .unwrap_err();
        assert_eq!(err.kind, "Configuration");
        let err = bound
            .dispatch_live(
                true,
                None,
                json!({"model":"not-selected"}),
                false,
                bounds(),
                rx.clone(),
            )
            .await
            .unwrap_err();
        assert_eq!(err.kind, "Configuration");
        assert!(
            bound
                .dispatch_fixture(
                    &json!({"body":{"model":"offline-fixture"}}),
                    bounds(),
                    rx.clone()
                )
                .await
                .is_err()
        );
        let mut wrong = peer(Ok(rotation()));
        wrong.mode = StoreMode::Fixture;
        wrong.url = Url::parse("https://127.0.0.1:1/api/accounts/oauth/token").unwrap();
        assert!(
            bound
                .store
                .access(Some("bob"), true, &wrong, bounds(), rx)
                .await
                .is_err()
        );
        assert!(wrong.test_reply.unwrap().into_inner().unwrap().is_some());
        assert_eq!(
            std::fs::read(home.path().join("auth.json")).unwrap(),
            before
        );
        assert!(!home.path().join("auth.lock").exists());
        assert_eq!(bound.metadata()["route"]["account"], "bob");
        assert!(!bound.metadata().to_string().contains("canary-"));
        assert_eq!(bound.store.load().unwrap().0, original);
    }

    #[tokio::test]
    async fn resilient_original_refresh_pins_account_and_rotates_once() {
        let (home, mut original) = home();
        original["active"] = json!("bob");
        put(home.path(), "auth.json", &original);
        put(
            home.path(),
            "config.json",
            &json!({"auth":"chatgpt","model":"gpt-6.3-astra"}),
        );
        let bound = bind(home.path());
        // The existing route must not follow a later selection in either global document.
        original["active"] = json!("alice");
        put(home.path(), "auth.json", &original);
        put(
            home.path(),
            "config.json",
            &json!({"auth":"chatgpt","model":"gpt-6.3-astra","chatgpt_account":"alice"}),
        );
        let (_tx, rx) = watch::channel(false);
        let peer = peer(Ok(rotation()));
        let subject = bound.prepared.route.account.as_deref();
        let (a, b) = tokio::join!(
            bound
                .store
                .access(subject, true, &peer, bounds(), rx.clone()),
            bound
                .store
                .access(subject, true, &peer, bounds(), rx.clone())
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_ne!(a.refreshed, b.refreshed);
        assert_eq!(a.account, "bob");
        assert_eq!(b.account, "bob");
        assert_eq!(a.credential.token(), Some("canary-rotated-access-b"));
        assert_eq!(b.credential.token(), Some("canary-rotated-access-b"));
        let data = bound.store.load().unwrap();
        assert_eq!(data["accounts"]["alice"], original["accounts"]["alice"]);
        assert_eq!(data["active"], original["active"]);
        assert_eq!(data["future_schema_field"], original["future_schema_field"]);
        assert_eq!(
            data["accounts"]["bob"]["refresh_token"],
            "canary-rotated-refresh-b"
        );
        assert_eq!(
            std::fs::metadata(home.path().join("auth.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 3);
    }

    #[tokio::test]
    async fn original_refresh_errors_preserve_or_clear_only_pinned_record() {
        let (home, original) = home();
        let bound = bind(home.path());
        let (_tx, rx) = watch::channel(false);
        let before = std::fs::read(home.path().join("auth.json")).unwrap();
        // A malformed token response cannot replace a valid prior refresh token.
        let p = peer(Ok(
            json!({"access_token":"canary-new-access","expires_in":3600}),
        ));
        assert!(
            bound
                .store
                .access(Some("bob"), true, &p, bounds(), rx.clone())
                .await
                .is_err()
        );
        assert_eq!(
            std::fs::read(home.path().join("auth.json")).unwrap(),
            before
        );
        let err = Failure {
            kind: "NeedLogin",
            message: "selected sign-in is no longer valid".into(),
            status: Some(400),
            code: Some("invalid_grant".into()),
            retry_after: None,
        };
        let p = peer(Err(err));
        assert!(
            bound
                .store
                .access(Some("bob"), true, &p, bounds(), rx)
                .await
                .is_err()
        );
        let data = bound.store.load().unwrap();
        assert_eq!(data["accounts"]["alice"], original["accounts"]["alice"]);
        assert!(data["accounts"]["bob"].get("refresh_token").is_none());
        assert!(data["accounts"]["bob"].get("access_token").is_none());
        assert_eq!(data["active"], original["active"]);
    }

    #[tokio::test]
    async fn original_scope_loss_persists_rotated_token_and_cancel_preserves_state() {
        let (home, original) = home();
        let bound = bind(home.path());
        let (tx, rx) = watch::channel(false);
        let p = peer(Ok(rotation()));
        let before = std::fs::read(home.path().join("auth.json")).unwrap();
        let (result, _) = tokio::join!(
            bound
                .store
                .access(Some("bob"), true, &p, bounds(), rx.clone()),
            async {
                tokio::time::sleep(Duration::from_millis(5)).await;
                tx.send(true).unwrap();
            }
        );
        assert!(matches!(result, Err(e) if e.kind=="Cancelled"));
        assert_eq!(
            std::fs::read(home.path().join("auth.json")).unwrap(),
            before
        );
        let (_tx, rx) = watch::channel(false);
        let mut reply = rotation();
        reply["scope"] = json!("openid profile");
        let p = peer(Ok(reply));
        let result = bound
            .store
            .access(Some("bob"), true, &p, bounds(), rx)
            .await;
        assert!(matches!(result, Err(e) if e.kind=="NeedLogin"));
        let after = bound.store.load().unwrap();
        assert_eq!(after["accounts"]["alice"], original["accounts"]["alice"]);
        assert_eq!(
            after["accounts"]["bob"]["refresh_token"],
            "canary-rotated-refresh-b"
        );
        assert_eq!(after["accounts"]["bob"]["plan_usage"], false);
    }

    #[test]
    fn original_key_selection_is_explicit_and_never_ambient_or_fixture() {
        let (home, mut original) = home();
        put(
            home.path(),
            "config.json",
            &json!({"provider":"openai-chat","auth":"api_key","api_base":"https://example.invalid/v1","api_key_env":"CUSTOM","model":"test"}),
        );
        assert!(
            LegacyStore::open(home.path())
                .unwrap()
                .bind(&json!({}), "https://api.openai.com")
                .is_err()
        );
        let bound = LegacyStore::open(home.path())
            .unwrap()
            .bind(&json!({}), "https://example.invalid")
            .unwrap();
        assert_eq!(
            bound
                .store
                .api_key("CUSTOM", Protocol::Chat)
                .unwrap()
                .token(),
            Some("canary-api-key")
        );
        assert!(bound.store.api_key("NONEXISTENT", Protocol::Chat).is_err());
        original["api_keys"]["CUSTOM"] = json!("fixture-key");
        put(home.path(), "auth.json", &original);
        assert!(bound.store.api_key("CUSTOM", Protocol::Chat).is_err());
        std::fs::write(home.path().join(".native-auth-fixture"), MARKER).unwrap();
        assert!(
            LegacyStore::open(home.path())
                .unwrap()
                .bind(&json!({}), "https://example.invalid")
                .is_err()
        );
    }
}
