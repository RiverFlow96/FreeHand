//! Codex app-server quota read. The native lab starts only its own synthetic
//! protocol peer. No real Codex account, auth directory or inference is opened.
#![forbid(unsafe_code)]
use crate::{
    accounts::{AuthLab, QuotaIdentity},
    provider::{Failure, Result},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, Write},
    path::PathBuf,
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{Mutex, watch},
    time::Instant,
};

pub const SERVICE: &str = "ChatGPT quota (synthetic fixture)";
const MAX_LINE: usize = 128 * 1024;
const MAX_TOTAL: usize = 1024 * 1024;
const CACHE: Duration = Duration::from_secs(60);

fn err(msg: &str) -> Failure {
    Failure::new("Quota", msg)
}
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
async fn read_line(
    reader: &mut (impl AsyncBufRead + Unpin),
    budget: &mut usize,
) -> Result<Vec<u8>> {
    let mut line = Vec::new();
    loop {
        let buf = reader
            .fill_buf()
            .await
            .map_err(|_| err("quota peer read failed"))?;
        if buf.is_empty() {
            return Err(err("quota peer closed before reply"));
        }
        let n = buf
            .iter()
            .position(|b| *b == b'\n')
            .map_or(buf.len(), |p| p + 1);
        if line.len() + n > MAX_LINE || n > *budget {
            return Err(err("quota peer reply exceeds size limit"));
        }
        line.extend_from_slice(&buf[..n]);
        *budget -= n;
        reader.consume(n);
        if line.last() == Some(&b'\n') {
            return Ok(line);
        }
    }
}
async fn response(
    reader: &mut (impl AsyncBufRead + Unpin),
    id: u64,
    budget: &mut usize,
) -> Result<Value> {
    loop {
        let line = read_line(reader, budget).await?;
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if v["id"].as_u64() == Some(id) {
            return Ok(v);
        }
    }
}
async fn send(out: &mut (impl tokio::io::AsyncWrite + Unpin), v: Value) -> Result<()> {
    let bytes = serde_json::to_vec(&v).map_err(|_| err("quota request invalid"))?;
    if bytes.len() > MAX_LINE {
        return Err(err("quota fixture input too large"));
    }
    out.write_all(&bytes)
        .await
        .map_err(|_| err("quota peer write failed"))?;
    out.write_all(b"\n")
        .await
        .map_err(|_| err("quota peer write failed"))?;
    out.flush()
        .await
        .map_err(|_| err("quota peer flush failed"))
}
// Shared protocol driver accepts a preselected command, never a command from
// Workbench. Real Codex activation is deferred to production authorization.
async fn rpc(
    mut command: Command,
    fixture: Option<Value>,
    timeout: Duration,
    mut cancel: watch::Receiver<bool>,
) -> Result<(Value, Value)> {
    if *cancel.borrow() {
        return Err(err("quota check cancelled"));
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|_| err("quota peer could not be started"))?;
    let mut input = child
        .stdin
        .take()
        .ok_or(err("quota peer input unavailable"))?;
    let mut output = BufReader::new(
        child
            .stdout
            .take()
            .ok_or(err("quota peer output unavailable"))?,
    );
    let exchange = async {
        if let Some(spec) = fixture {
            send(&mut input, spec).await?;
        }
        let mut budget = MAX_TOTAL;
        send(&mut input,json!({"id":0,"method":"initialize","params":{"clientInfo":{"name":"freehand","title":"Freehand","version":crate::version()}}})).await?;
        let initialized = response(&mut output, 0, &mut budget).await?;
        if initialized.get("error").is_some() {
            return Err(err("quota peer initialization failed"));
        }
        send(&mut input, json!({"method":"initialized"})).await?;
        send(
            &mut input,
            json!({"id":1,"method":"account/read","params":{"refreshToken":true}}),
        )
        .await?;
        let identity = response(&mut output, 1, &mut budget).await?;
        send(
            &mut input,
            json!({"id":2,"method":"account/rateLimits/read"}),
        )
        .await?;
        let limits = response(&mut output, 2, &mut budget).await?;
        Ok((identity, limits))
    };
    let result = tokio::select! {biased;_=cancel.wait_for(|v|*v)=>Err(err("quota check cancelled")),r=tokio::time::timeout(timeout,exchange)=>r.map_err(|_|err("quota peer timed out")).and_then(|x|x)};
    drop(input);
    #[cfg(unix)]
    if let Some(pid) = child
        .id()
        .and_then(|raw| i32::try_from(raw).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
    result
}

fn validate_fixture(spec: &Value) -> Result<()> {
    if !spec.is_object()
        || serde_json::to_vec(spec)
            .map_err(|_| err("fixture invalid"))?
            .len()
            > MAX_LINE / 2
    {
        return Err(err("invalid quota fixture"));
    }
    let email = &spec["identity"]["result"]["account"]["email"];
    if !email.is_null()
        && !email
            .as_str()
            .is_some_and(|s| s.trim().to_ascii_lowercase().ends_with("@example.invalid"))
    {
        return Err(err("quota fixture accepts synthetic email only"));
    }
    if spec["mode"].as_str().is_some_and(|m| {
        !matches!(
            m,
            "ok" | "stall" | "oversize" | "close" | "init_error" | "noise"
        )
    }) {
        return Err(err("unknown quota fixture mode"));
    }
    Ok(())
}
async fn probe(
    spec: &Value,
    cwd: &std::path::Path,
    timeout: Duration,
    cancel: watch::Receiver<bool>,
) -> Result<(Value, Value)> {
    let mut command =
        Command::new(std::env::current_exe().map_err(|_| err("quota fixture path unavailable"))?);
    command
        .arg("__quota-fixture-child")
        .current_dir(cwd)
        .env_clear();
    rpc(command, Some(spec.clone()), timeout, cancel).await
}
fn email(v: &Value) -> String {
    // A conservative boundary: Unicode addresses are unverified rather than
    // guessed equal (the Python host casefolds using Python's Unicode table).
    v.as_str()
        .map(str::trim)
        .filter(|s| s.is_ascii())
        .unwrap_or("")
        .to_ascii_lowercase()
}
fn detail(state: &str, message: &str) -> Value {
    json!({"id":"chatgpt","name":"ChatGPT quota fixture","service":SERVICE,"source":"Codex app-server fixture (not real quota)","fixture":true,"state":state,"detail":message,"checked":now()})
}
fn normalize(identity: &Value, reply: &Value, expected: &str) -> Value {
    let failure = reply.get("error").is_some();
    if failure {
        let msg = reply["error"]["message"]
            .as_str()
            .unwrap_or("")
            .to_ascii_lowercase();
        if ["401", "unauthorized", "not logged in", "auth"]
            .iter()
            .any(|s| msg.contains(s))
        {
            return detail("signed_out", "Synthetic Codex peer is signed out.");
        }
    }
    let actual = email(&identity["result"]["account"]["email"]);
    let expected = email(&json!(expected));
    let matched = limits_policy_rs::port::account_match(expected, actual, true)
        .unwrap_or("unverified".into());
    if matched != "email" {
        return detail(
            "account_mismatch",
            "The selected fixture account and the quota peer could not be matched.",
        );
    }
    if failure {
        return detail("error", "Synthetic Codex peer could not report limits.");
    }
    let result = &reply["result"];
    let first = &result["rateLimitsByLimitId"]["codex"];
    let snapshot = if first.as_object().is_some_and(|v| !v.is_empty()) {
        first
    } else {
        &result["rateLimits"]
    };
    // Restrict the bridge's Python special number markers to actual wire JSON
    // numbers, so user-supplied objects cannot masquerade as a number.
    let mut safe = json!({});
    for key in ["primary", "secondary"] {
        if let Some(w) = snapshot[key].as_object() {
            let mut clean = serde_json::Map::new();
            for field in ["usedPercent", "windowDurationMins", "resetsAt"] {
                if let Some(x) = w
                    .get(field)
                    .filter(|v| v.is_number() && v.as_f64().is_some_and(f64::is_finite))
                {
                    clean.insert(field.to_owned(), x.clone());
                }
            }
            safe[key] = Value::Object(clean);
        }
    }
    let Ok(mut windows) = limits_policy_rs::port::windows(safe) else {
        return detail("error", "No valid fixture limits.");
    };
    for w in &mut windows {
        if w["minutes"]
            .as_f64()
            .is_none_or(|v| v <= 0.0 || v > 2.0_f64.powi(53))
        {
            w["minutes"] = Value::Null;
        }
        if w["resets_at"].as_f64().is_some_and(|v| v > 8.64e12) {
            w["resets_at"] = Value::Null;
        }
    }
    if windows.is_empty() {
        return detail("error", "No valid fixture limits.");
    }
    let plan = snapshot["planType"]
        .as_str()
        .filter(|s| {
            s.len() <= 30
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
        .unwrap_or("");
    let mut out = detail("ok", "");
    out["plan"] = json!(plan);
    out["account_match"] = json!(matched);
    out["windows"] = json!(windows);
    out
}

/// Only a trusted future production caller may supply its approved local
/// Codex executable and already-selected account email. No model calls, no
/// credentials or CLI account records in the result. Never used by the lab.
pub async fn read_approved_codex(
    executable: &std::path::Path,
    expected_email: &str,
    timeout: Duration,
    cancel: watch::Receiver<bool>,
) -> Result<Value> {
    if !executable.is_absolute()
        || !executable.is_file()
        || timeout.is_zero()
        || timeout > Duration::from_secs(15)
    {
        return Err(err("invalid approved Codex executable or deadline"));
    }
    let mut cmd = Command::new(executable);
    cmd.arg("app-server");
    let mut row = match rpc(cmd, None, timeout, cancel).await {
        Ok((identity, reply)) => normalize(&identity, &reply, expected_email),
        Err(_) => detail("error", "Codex CLI quota check did not complete."),
    };
    row["name"] = json!("ChatGPT");
    row["service"] = json!("ChatGPT plan");
    row["source"] = json!("Codex CLI");
    if let Some(o) = row.as_object_mut() {
        o.shift_remove("fixture");
    }
    row["manage"] = json!("https://chatgpt.com/settings/usage");
    if row["state"] == "signed_out" {
        row["login"] = json!("codex login");
        row["detail"] = json!("Codex CLI is signed out.");
    } else if row["state"] == "account_mismatch" {
        row["detail"] = json!("Codex CLI could not verify the selected ChatGPT account.");
    } else if row["state"] == "error" {
        row["detail"] = json!("Codex CLI could not report account limits.");
    }
    Ok(row)
}

struct Hit {
    at: Instant,
    value: Value,
}

pub struct QuotaService {
    auth: AuthLab,
    spec: Value,
    cwd: PathBuf,
    cache: Mutex<HashMap<QuotaIdentity, Hit>>,
    calls: AtomicU64,
    timeout: Duration,
}
impl QuotaService {
    pub fn fixture(auth: AuthLab, spec: Value, cwd: PathBuf, timeout: Duration) -> Result<Self> {
        validate_fixture(&spec)?;
        if let Some(next) = spec.get("after_first") {
            validate_fixture(next)?;
        }
        if timeout.is_zero() || timeout > Duration::from_secs(15) {
            return Err(err("invalid quota deadline"));
        }
        Ok(Self {
            auth,
            spec,
            cwd,
            cache: Mutex::new(HashMap::new()),
            calls: AtomicU64::new(0),
            timeout,
        })
    }
    pub fn check_account(&self, subject: &str) -> Result<()> {
        if self.auth.quota_identity(Some(subject))?.is_some() {
            Ok(())
        } else {
            Err(err("unknown quota account"))
        }
    }
    pub fn default_subject(&self) -> Option<String> {
        self.auth
            .quota_identity(None)
            .ok()
            .flatten()
            .map(|a| a.subject)
    }
    pub async fn read(
        &self,
        subject: Option<&str>,
        expected: Option<&str>,
        fresh: bool,
        cancel: watch::Receiver<bool>,
    ) -> Result<Value> {
        let Some(key) = self.auth.quota_identity(subject)? else {
            return Ok(json!({"items":[]}));
        };
        if expected.is_some_and(|s| s != key.subject) {
            return Ok(
                json!({"items":[detail("account_mismatch","Fixture account changed before checking limits.")]}),
            );
        }
        if !key.ready {
            return Ok(json!({"items":[]}));
        }
        let mut cache = self.cache.lock().await;
        // Recheck after acquiring the serial polling lock even for a cache hit.
        let same = || {
            self.auth
                .quota_identity(subject)
                .is_ok_and(|v| v.as_ref() == Some(&key))
        };
        if !same() {
            return Ok(
                json!({"items":[detail("error","Fixture account changed while checking limits.")]}),
            );
        }
        let hit = cache.get(&key);
        if let Some(h) = hit.filter(|h| !fresh && h.at.elapsed() < CACHE) {
            return Ok(json!({"items":[h.value]}));
        }
        let n = self.calls.fetch_add(1, Ordering::Relaxed);
        let spec = if n > 0 {
            self.spec.get("after_first").unwrap_or(&self.spec)
        } else {
            &self.spec
        };
        let result = probe(spec, &self.cwd, self.timeout, cancel).await;
        if !same() {
            return Ok(
                json!({"items":[detail("error","Fixture account changed while checking limits.")]}),
            );
        }
        let v = match result {
            Ok((identity, reply)) => normalize(&identity, &reply, &key.email),
            Err(_) => detail("error", "Synthetic Codex quota check did not complete."),
        };
        // Never retain previous quota after an identity mismatch or signed out.
        let out = match hit {
            Some(h) if v["state"] == "error" && h.value["state"] == "ok" => {
                let mut old = h.value.clone();
                old["stale"] = json!(true);
                old
            }
            _ => v,
        };
        cache.retain(|k, h| k == &key || h.at.elapsed() < CACHE);
        if cache.len() >= 100 {
            cache.clear();
        }
        cache.insert(
            key,
            Hit {
                at: Instant::now(),
                value: out.clone(),
            },
        );
        Ok(json!({"items":[out]}))
    }
}

/// Test peer, not a Codex substitute. Verifies exactly the allowed exchange.
pub fn fixture_child() -> io::Result<()> {
    let mut input = io::stdin().lock().lines();
    let next = |input: &mut std::io::Lines<_>| -> io::Result<Value> {
        serde_json::from_str(
            &input
                .next()
                .ok_or(io::Error::other("fixture input closed"))??,
        )
        .map_err(io::Error::other)
    };
    let spec = next(&mut input)?;
    validate_fixture(&spec).map_err(io::Error::other)?;
    let init = next(&mut input)?;
    if init["method"] != "initialize" || init["id"] != 0 {
        return Err(io::Error::other("unexpected initialize"));
    }
    let mut out = io::stdout().lock();
    let mode = spec["mode"].as_str().unwrap_or("ok");
    if let Some(delay) = spec["delay_ms"].as_u64() {
        std::thread::sleep(Duration::from_millis(delay.min(2000)));
    }
    if mode == "stall" {
        std::thread::sleep(Duration::from_secs(30));
        return Ok(());
    }
    if mode == "close" {
        return Ok(());
    }
    if mode == "oversize" {
        writeln!(out, "{}", "x".repeat(MAX_LINE + 1))?;
        out.flush()?;
        return Ok(());
    }
    if mode == "init_error" {
        writeln!(out, "{}", json!({"id":0,"error":{"message":"fixture"}}))?;
        out.flush()?;
        return Ok(());
    }
    writeln!(out, "{}", json!({"method":"noise"}))?;
    if mode == "noise" {
        writeln!(out, "not-json")?;
        writeln!(out, "{}", json!({"id":99,"result":{}}))?;
    }
    writeln!(out, "{}", json!({"id":0,"result":{}}))?;
    out.flush()?;
    let msg = next(&mut input)?;
    if msg != json!({"method":"initialized"})
        || next(&mut input)?
            != json!({"id":1,"method":"account/read","params":{"refreshToken":true}})
    {
        return Err(io::Error::other("unexpected account request"));
    }
    let mut identity = spec["identity"].clone();
    if !identity.is_object() {
        identity = json!({"result":{}});
    }
    identity["id"] = json!(1);
    writeln!(out, "{identity}")?;
    out.flush()?;
    if next(&mut input)? != json!({"id":2,"method":"account/rateLimits/read"}) {
        return Err(io::Error::other("unexpected quota request"));
    }
    let mut limits = spec["limits"].clone();
    if !limits.is_object() {
        limits = json!({"result":{}});
    }
    limits["id"] = json!(2);
    writeln!(out, "{limits}")?;
    out.flush()?;
    Ok(())
}
pub async fn fixture_read(
    auth: AuthLab,
    spec: Value,
    cwd: PathBuf,
    subject: Option<String>,
    timeout: Duration,
    cancel: watch::Receiver<bool>,
) -> Result<Value> {
    QuotaService::fixture(auth, spec, cwd, timeout)?
        .read(subject.as_deref(), None, false, cancel)
        .await
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[tokio::test]
    async fn approved_cli_driver_uses_only_account_rpc_and_never_returns_identity() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("codex-standin");
        std::fs::write(&exe,r#"#!/bin/sh
set -eu
test "$#" = 1 && test "$1" = app-server
read -r line; case "$line" in *'"method":"initialize"'*) ;; *) exit 11;; esac
printf '%s\n' '{"id":0,"result":{}}'
read -r line; case "$line" in *'"method":"initialized"'*) ;; *) exit 12;; esac
read -r line; case "$line" in *'"method":"account/read"'*'"refreshToken":true'*) ;; *) exit 13;; esac
printf '%s\n' '{"method":"noise"}' '{"id":1,"result":{"account":{"email":"fixture@example.invalid","secret":"never-return-this"}}}'
read -r line; case "$line" in *'"method":"account/rateLimits/read"'*) ;; *) exit 14;; esac
printf '%s\n' '{"id":2,"result":{"rateLimits":{"planType":"plus","primary":{"usedPercent":12,"windowDurationMins":300},"secondary":{"usedPercent":42,"windowDurationMins":10080}}}}'
"#).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (_tx, rx) = watch::channel(false);
        let v = read_approved_codex(&exe, "fixture@example.invalid", Duration::from_secs(2), rx)
            .await
            .unwrap();
        assert_eq!(v["state"], "ok");
        assert_eq!(v["service"], "ChatGPT plan");
        assert_eq!(v["windows"][0]["used_percent"], 12.0);
        assert_eq!(v["windows"][1]["minutes"], 10080);
        assert!(v.get("fixture").is_none());
        assert!(!v.to_string().contains("example.invalid"));
        assert!(!v.to_string().contains("never-return-this"));
    }
}
