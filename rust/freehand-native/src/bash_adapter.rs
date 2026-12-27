//! Explicit operator-only Bash adapter for a disposable laboratory.
//! No model or Workbench endpoint may choose its command; cwd is NOT a sandbox.
#![forbid(unsafe_code)]
use crate::process_fixture::Workspace;
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::Path,
    time::Duration,
};
use tokio::{process::Command, sync::watch};
const LAB_TIMEOUT: u64 = 10;
const DISK_LIMIT: usize = 8_000_000;
const READ_LIMIT: usize = 4_000_000;

fn py_json(v: &Value) -> String {
    match v {
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", py_json(&json!(k)), py_json(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Array(a) => format!("[{}]", a.iter().map(py_json).collect::<Vec<_>>().join(", ")),
        Value::String(s) => {
            let mut out = String::from("\"");
            for c in s.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\u{8}' => out.push_str("\\b"),
                    '\u{c}' => out.push_str("\\f"),
                    c if (' '..='~').contains(&c) => out.push(c),
                    c => {
                        for u in c.encode_utf16(&mut [0; 2]) {
                            out.push_str(&format!("\\u{u:04x}"));
                        }
                    }
                }
            }
            out.push('"');
            out
        }
        _ => v.to_string(),
    }
}
fn clipped(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
pub fn validate(args: &Value) -> Option<String> {
    if !args.is_object() {
        return Some("bash: arguments must be a JSON object; nothing was run".into());
    }
    if !args["command"].is_string() {
        return Some(format!(
            "bash: missing or invalid argument(s) command; nothing was run. Received: {}",
            clipped(&py_json(args), 500)
        ));
    }
    let t = &args["timeout_s"];
    if !t.is_null()
        && !(t.is_number()
            || t.is_boolean()
            || t.as_str()
                .is_some_and(|s| !s.trim().is_empty() && s.trim().chars().all(|c| c.is_numeric())))
    {
        return Some("bash: timeout_s must be a number of seconds; nothing was run".into());
    }
    None
}
fn timeout(args: &Value) -> std::result::Result<u64, String> {
    let t = &args["timeout_s"];
    let parsed = if t.is_null() {
        Some(LAB_TIMEOUT as f64)
    } else {
        t.as_f64()
            .or_else(|| t.as_bool().map(|v| if v { 1.0 } else { 0.0 }))
            .or_else(|| t.as_str()?.trim().parse().ok())
    };
    let n = parsed
        .filter(|n| n.is_finite())
        .ok_or_else(|| {
            format!(
                "bash: timeout_s must be a number of seconds, got {}; the command was not run",
                clipped(&py_json(t), 200)
            )
        })?
        .trunc();
    if !(1.0..=86400.0).contains(&n) {
        return Err(format!(
            "bash: timeout_s must be between 1 and 86400 seconds, got {n:.0}; the command was not run"
        ));
    }
    if n > LAB_TIMEOUT as f64 {
        return Err(format!(
            "bash: disposable lab timeout limit is {LAB_TIMEOUT}s; the command was not run"
        ));
    }
    Ok(n as u64)
}
fn create_private(path: &Path) -> io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(path)
}
fn open_private(path: &Path, bytes: &[u8]) -> io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(f)
}
fn format_output(
    raw: &[u8],
    cmd: &str,
    path: &str,
    limit: i64,
    capture: &crate::process_fixture::Captured,
    timeout: u64,
) -> io::Result<(String, usize)> {
    let mut visible = Vec::new();
    if raw.len() <= READ_LIMIT {
        visible.extend_from_slice(raw);
    } else {
        visible.extend_from_slice(&raw[..READ_LIMIT / 2]);
        visible.extend_from_slice(
            format!(
                "\n…[{} bytes omitted here; full output: {path}]…\n",
                raw.len() - READ_LIMIT
            )
            .as_bytes(),
        );
        visible.extend_from_slice(&raw[raw.len() - READ_LIMIT / 2..]);
    }
    let decoded = String::from_utf8_lossy(&visible);
    let prefix = format!("$ {cmd}\n");
    let text = decoded.strip_prefix(&prefix).unwrap_or(&decoded);
    let chars = text.chars().count();
    let shown =
        bash_format_rs::port::truncate_middle(text.to_owned(), json!(limit), Some(path.to_owned()))
            .map_err(io::Error::other)?;
    let rc = capture
        .exit_code
        .or_else(|| capture.signal.map(|s| -s))
        .unwrap_or(-1);
    let ending = match capture.status {
        "timeout" => format!("[killed after {timeout}s timeout]"),
        "output_limit" => "[killed after lab output limit]".into(),
        _ => format!("[exit {rc}, {:.1}s]", capture.duration_ms as f64 / 1000.0),
    };
    Ok((
        if shown
            .trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
            .is_empty()
        {
            ending
        } else {
            format!("{}\n{ending}", shown.trim_end_matches('\n'))
        },
        chars,
    ))
}
#[cfg(unix)]
pub async fn run(
    workspace: &Workspace,
    input: Value,
    cancel: watch::Receiver<bool>,
) -> io::Result<Value> {
    let args = &input["args"];
    let refused =
        |reason: String| json!({"status":"not_run","result":reason,"bash_calls":0,"journal":null});
    if let Some(why) = validate(args) {
        return Ok(refused(why));
    }
    let timeout = match timeout(args) {
        Ok(v) => v,
        Err(e) => return Ok(refused(e)),
    };
    let cmd = args["command"].as_str().unwrap();
    if cmd.is_empty() || cmd.len() > 32768 || cmd.contains('\0') {
        return Ok(refused(
            "bash: invalid or oversized command; not run".into(),
        ));
    }
    let limit = input
        .get("tool_output_max_chars")
        .map_or(Some(40000), Value::as_i64)
        .filter(|v| *v <= 400000)
        .ok_or_else(|| io::Error::other("invalid output char limit"))?;
    let limit = if limit == 0 { 40000 } else { limit };
    let work = workspace.root.join("work");
    let log = workspace.root.join("log");
    create_private(&work)?;
    create_private(&log)?;
    let outputs = log.join("outputs");
    create_private(&outputs)?;
    let outfile = outputs.join("t001_c1.txt");
    let path = outfile.to_string_lossy().into_owned();
    let prefix = format!("$ {cmd}\n");
    let mut output_file = open_private(&outfile, prefix.as_bytes())?;
    let mut bash = Command::new("/bin/bash");
    // In the lab, disable login/user profiles and use an explicit minimal environment.
    // Only the operator-facing CLI can call this; never a provider-controlled tool.
    bash.args(["--noprofile", "--norc", "-c", &format!("exec 2>&1\n{cmd}")])
        .current_dir(&work)
        .env_clear()
        .env("HOME", &work)
        .env("TMPDIR", &work)
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8");
    let captured = crate::process_fixture::capture_logged(
        bash,
        Duration::from_secs(timeout),
        DISK_LIMIT,
        cancel,
        Some(&mut output_file),
    )
    .await?;
    output_file.sync_all()?;
    drop(output_file);
    let raw = std::fs::read(&outfile)?;
    let rc = captured
        .exit_code
        .or_else(|| captured.signal.map(|s| -s))
        .unwrap_or(-1);
    if captured.status == "cancelled" {
        return Ok(
            json!({"status":"interrupted","result":null,"bash_calls":0,"journal":null,"output":path,"cwd":work}),
        );
    }
    let (result, chars) = format_output(&raw, cmd, &path, limit, &captured, timeout)?;
    let journal = json!({"kind":"tool_result","tool":"bash","exit_code":rc,"killed":matches!(captured.status,"timeout"|"output_limit"),
        "duration_s":(captured.duration_ms as f64/100.0).round()/10.0,"chars":chars,"output":path});
    Ok(
        json!({"status":captured.status,"result":result,"bash_calls":1,"journal":journal,"cwd":work,"output":path}),
    )
}
#[cfg(not(unix))]
pub async fn run(
    _workspace: &Workspace,
    _input: Value,
    _cancel: watch::Receiver<bool>,
) -> io::Result<Value> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Bash fixture requires Unix",
    ))
}
