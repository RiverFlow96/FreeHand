//! Read-only startup preflight for explicitly selected original FreeHand homes.
//! Preflight has no implicit HOME, environment keys, network or writes. An
//! explicitly bound session may dispatch only via its separate approval boundary.
//! The existing on-disk schema is private JSON, not an encrypted keyring.
use crate::{
    provider::{Failure, Result},
    session_route::PreparedSession,
};
#[cfg(unix)]
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::Dir;
#[cfg(unix)]
use cap_std::{ambient_authority, fs::OpenOptions};
use serde_json::{Value, json};
use std::path::Path;
#[cfg(unix)]
use std::{io::Read, path::Component};
use zeroize::Zeroize;
#[cfg(unix)]
use zeroize::Zeroizing;

#[cfg(unix)]
const MAX: u64 = 1_000_000;
fn denied(message: &str) -> Failure {
    Failure::new("Configuration", message)
}
#[cfg(unix)]
fn inaccessible<T>(_: T) -> Failure {
    denied("selected configuration store is inaccessible or unsafe")
}

/// Wipe parsed string values when the temporary auth document is released.
/// Raw file bytes are independently zeroized; this is not a claim of locked RAM.
pub(crate) struct PrivateJson(pub(crate) Value);
impl std::ops::Deref for PrivateJson {
    type Target = Value;
    fn deref(&self) -> &Value {
        &self.0
    }
}
impl std::ops::DerefMut for PrivateJson {
    fn deref_mut(&mut self) -> &mut Value {
        &mut self.0
    }
}
fn wipe(v: &mut Value) {
    match v {
        Value::String(s) => s.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe),
        Value::Object(items) => {
            for (_, value) in items.iter_mut() {
                wipe(value);
            }
        }
        _ => {}
    }
}
impl Drop for PrivateJson {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

#[cfg(unix)]
pub(crate) fn root(path: &Path) -> Result<Dir> {
    use cap_std::fs::{MetadataExt, PermissionsExt};
    // Walk from an explicit absolute path; no symlink in any component.
    // The retained descriptor binds reads to that exact directory, even if renamed.
    if !path.is_absolute() {
        return Err(denied("select an absolute FreeHand home path"));
    }
    let mut dir = Dir::open_ambient_dir("/", ambient_authority()).map_err(inaccessible)?;
    let mut depth = 0;
    for part in path.components() {
        match part {
            Component::RootDir => (),
            Component::Normal(name) => {
                dir = dir.open_dir_nofollow(name).map_err(inaccessible)?;
                depth += 1;
            }
            _ => {
                return Err(denied(
                    "selected FreeHand home must not traverse parent directories",
                ));
            }
        }
    }
    let m = dir.dir_metadata().map_err(inaccessible)?;
    if depth == 0
        || m.permissions().mode() & 0o077 != 0
        || m.uid() != rustix::process::getuid().as_raw()
    {
        return Err(denied("selected FreeHand home must be owner-only"));
    }
    Ok(dir)
}
#[cfg(not(unix))]
pub(crate) fn root(_: &Path) -> Result<Dir> {
    Err(denied(
        "native configuration preflight currently requires Unix private file checks",
    ))
}

#[cfg(unix)]
pub(crate) fn document(dir: &Dir, name: &str, optional: bool) -> Result<PrivateJson> {
    use cap_std::fs::{Metadata, MetadataExt, OpenOptionsExt, PermissionsExt};
    let device = dir.dir_metadata().map_err(inaccessible)?.dev();
    // Legacy Python config.json uses the ordinary umask; the private directory
    // blocks other users. auth.json contains secrets and must itself be 0600.
    let forbidden_mode = if name == "auth.json" { 0o077 } else { 0o022 };
    let valid = |m: &Metadata| {
        m.is_file()
            && m.dev() == device
            && m.nlink() == 1
            && m.uid() == rustix::process::getuid().as_raw()
            && m.permissions().mode() & forbidden_mode == 0
            && m.len() <= MAX
    };
    match dir.symlink_metadata(name) {
        Ok(m) if valid(&m) => (),
        Err(e) if optional && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PrivateJson(json!({})));
        }
        _ => {
            return Err(denied(
                "configuration file must be private, regular and bounded",
            ));
        }
    }
    let mut opts = OpenOptions::new();
    opts.read(true)
        .follow(FollowSymlinks::No)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    let file = dir.open_with(name, &opts).map_err(inaccessible)?;
    if !valid(&file.metadata().map_err(inaccessible)?) {
        return Err(denied("configuration file changed or is unsafe"));
    }
    let mut raw = Zeroizing::new(Vec::new());
    file.take(MAX + 1)
        .read_to_end(&mut raw)
        .map_err(inaccessible)?;
    if raw.len() as u64 > MAX {
        return Err(denied("configuration file too large"));
    }
    // Never forward parser error text or source contents.
    let data: Value =
        serde_json::from_slice(&raw).map_err(|_| denied("invalid configuration JSON"))?;
    if !data.is_object() {
        return Err(denied("configuration document must be an object"));
    }
    Ok(PrivateJson(data))
}
#[cfg(not(unix))]
pub(crate) fn document(_: &Dir, _: &str, _: bool) -> Result<PrivateJson> {
    Err(denied(
        "native configuration preflight currently requires Unix private file checks",
    ))
}

fn identifier(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}
fn key_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn has_secret(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| !s.is_empty() && s.len() <= 65536 && !s.chars().any(char::is_control))
}
/// Project only the fields the existing session resolver actually needs.
/// Legacy auth.json may be missing (not signed in). Never return record bodies.
pub(crate) fn availability(auth: &Value) -> Result<Value> {
    let active = auth.get("active").filter(|v| !v.is_null());
    if active.is_some_and(|v| !v.as_str().is_some_and(identifier)) {
        return Err(denied("invalid active account identifier"));
    }
    let mut ready = Vec::new();
    if let Some(accounts) = auth.get("accounts") {
        let accounts = accounts
            .as_object()
            .ok_or_else(|| denied("invalid accounts mapping"))?;
        if accounts.len() > 100 {
            return Err(denied("too many accounts"));
        }
        for (subject, record) in accounts {
            if !identifier(subject) || !record.is_object() {
                return Err(denied("invalid account record"));
            }
            if has_secret(&record["refresh_token"]) && record["plan_usage"] == true {
                ready.push(subject);
            }
        }
    }
    let mut keys = Vec::new();
    if let Some(mapping) = auth.get("api_keys") {
        let mapping = mapping
            .as_object()
            .ok_or_else(|| denied("invalid saved key mapping"))?;
        if mapping.len() > 100 {
            return Err(denied("too many saved keys"));
        }
        for (name, secret) in mapping {
            if !key_name(name) {
                return Err(denied("invalid saved key identifier"));
            }
            if has_secret(secret) {
                keys.push(name);
            }
        }
    }
    Ok(json!({"active":active,"ready_accounts":ready,"available_keys":keys}))
}

/// Bound explicitly to one operator-selected home. The result is an immutable
/// route and not an authentication grant; dispatch and refresh remain gated.
pub struct LegacyStore {
    dir: Dir,
}
impl LegacyStore {
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self { dir: root(path)? })
    }
    /// Pins the resolved route to this exact directory. No live permission is
    /// granted by construction. Only an explicit call can obtain credentials.
    pub fn bind(
        self,
        selection: &Value,
        approved_origin: &str,
    ) -> Result<crate::accounts::BoundSession> {
        let prepared = self.prepare(selection, approved_origin)?;
        crate::accounts::BoundSession::original(self.dir, prepared)
    }
    pub fn prepare(&self, selection: &Value, approved_origin: &str) -> Result<PreparedSession> {
        let auth = document(&self.dir, "auth.json", true)?;
        let meta = availability(&auth.0)?;
        prepare_from_dir(&self.dir, selection, &meta, approved_origin)
    }
}

/// The marked TLS fixture uses the same on-disk configuration reader, but
/// supplies its independently validated synthetic account metadata.
pub(crate) fn prepare_from_dir(
    dir: &Dir,
    selection: &Value,
    meta: &Value,
    origin: &str,
) -> Result<PreparedSession> {
    let settings = document(dir, "config.json", true)?;
    PreparedSession::resolve(&settings.0, selection, meta, origin)
}

/// Shared native CLI / Tauri launch preflight. Nothing is started or mutated.
pub fn inspect(path: &Path, selection: &Value, origin: &str) -> Result<Value> {
    let p = LegacyStore::open(path)?.bind(selection, origin)?;
    Ok(
        json!({"mode":"configuration-preflight","network_enabled":false,
        "credential_dispatch_enabled":false,"dispatch_enabled":false,"route":p.metadata()}),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn immutable_route_when_active_account_changes() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let home = tempfile::tempdir().unwrap();
        fs::set_permissions(home.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let put = |name, value: Value| {
            let p = home.path().join(name);
            fs::write(&p, value.to_string()).unwrap();
            fs::set_permissions(p, fs::Permissions::from_mode(0o600)).unwrap();
        };
        put(
            "config.json",
            json!({"auth":"chatgpt","model":"gpt-6.3-astra"}),
        );
        let mut auth = json!({"active":"a","accounts":{
            "a":{"refresh_token":"synthetic-a","plan_usage":true},
            "b":{"refresh_token":"synthetic-b","plan_usage":true}}});
        put("auth.json", auth.clone());
        let store = LegacyStore::open(home.path()).unwrap();
        let prior = store.prepare(&json!({}), "https://api.openai.com").unwrap();
        auth["active"] = json!("b");
        put("auth.json", auth);
        let next = store.prepare(&json!({}), "https://api.openai.com").unwrap();
        assert_eq!(prior.route.account.as_deref(), Some("a"));
        assert_eq!(next.route.account.as_deref(), Some("b"));
    }
}
