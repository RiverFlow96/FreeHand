//! Bounded native subprocess runner for explicit offline fixtures.
//! This is NOT a general OS sandbox or arbitrary shell executor.
#![forbid(unsafe_code)]
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, process::Command, sync::watch};
const MAX_OUTPUT: usize = 128_000;
const MAX_TIME: u64 = 10_000;
const CHILD: &str = "__process-fixture-child";
pub(crate) type OutputObserver<'a> = dyn FnMut(&str) -> io::Result<()> + Send + 'a;

/// Emit decoded complete UTF-8 characters, retaining a split codepoint for
/// the next physical read. Captured result bytes remain exactly unchanged.
#[cfg(unix)]
fn live_bytes(
    pending: &mut Vec<u8>,
    bytes: &[u8],
    observer: &mut Option<&mut OutputObserver<'_>>,
) -> io::Result<()> {
    let Some(sink) = observer.as_deref_mut() else {
        return Ok(());
    };
    pending.extend_from_slice(bytes);
    let mut used = 0;
    while used < pending.len() {
        match std::str::from_utf8(&pending[used..]) {
            Ok(text) => {
                if !text.is_empty() {
                    sink(text)?;
                }
                used = pending.len();
            }
            Err(e) => {
                let n = e.valid_up_to();
                if n > 0 {
                    sink(std::str::from_utf8(&pending[used..used + n]).expect("valid prefix"))?;
                    used += n;
                }
                if let Some(n) = e.error_len() {
                    sink("�")?;
                    used += n;
                } else {
                    break;
                }
            }
        }
    }
    pending.drain(..used);
    Ok(())
}

#[derive(Clone)]
pub struct Workspace {
    pub(crate) root: PathBuf,
}
impl Workspace {
    /// Caller verifies the lab marker before constructing this for Workbench.
    pub(crate) fn in_lab(root: &Path) -> io::Result<Self> {
        if !root.symlink_metadata()?.is_dir() {
            return Err(io::Error::other(
                "fixture workspace root must be a real directory",
            ));
        }
        Ok(Self {
            root: root.canonicalize()?,
        })
    }
    /// CLI will only accept a new or empty directory, not an existing project.
    pub fn empty(path: &Path) -> io::Result<Self> {
        if !path.exists() {
            std::fs::create_dir(path)?;
        }
        if !path.symlink_metadata()?.is_dir() || path.read_dir()?.next().is_some() {
            return Err(io::Error::other("choose an empty fixture directory"));
        }
        Self::in_lab(path)
    }
}
#[derive(Clone, Copy)]
struct Limits {
    timeout: Duration,
    output: usize,
}
fn config(args: &Value) -> io::Result<(Vec<String>, Limits)> {
    let obj = args
        .as_object()
        .ok_or_else(|| io::Error::other("fixture_process expects JSON object"))?;
    if obj.keys().any(|k| {
        !matches!(
            k.as_str(),
            "operation"
                | "text"
                | "stderr"
                | "millis"
                | "bytes"
                | "code"
                | "timeout_ms"
                | "output_limit"
        )
    }) {
        return Err(io::Error::other("unknown fixture process field"));
    }
    let operation = args["operation"]
        .as_str()
        .ok_or_else(|| io::Error::other("fixture operation required"))?;
    let valid_keys = |extra: &[&str]| {
        obj.keys().all(|k| {
            matches!(k.as_str(), "operation" | "timeout_ms" | "output_limit")
                || extra.contains(&k.as_str())
        })
    };
    let num = |field: &str, max: u64| {
        args[field]
            .as_u64()
            .filter(|n| *n <= max)
            .ok_or_else(|| io::Error::other(format!("invalid {field}")))
    };
    let string = |field: &str| {
        args.get(field)
            .map_or(Some(""), Value::as_str)
            .filter(|s| s.len() <= 16_384 && !s.contains('\0'))
            .map(str::to_owned)
            .ok_or_else(|| io::Error::other(format!("invalid {field}")))
    };
    let argv = match operation {
        "echo" if valid_keys(&["text", "stderr"]) => {
            vec![operation.to_owned(), string("text")?, string("stderr")?]
        }
        "progress" if valid_keys(&["millis", "text", "stderr"]) => {
            vec![
                operation.to_owned(),
                num("millis", MAX_TIME)?.to_string(),
                string("text")?,
                string("stderr")?,
            ]
        }
        "sleep" | "fanout" if valid_keys(&["millis"]) => {
            vec![operation.to_owned(), num("millis", MAX_TIME)?.to_string()]
        }
        "burst" if valid_keys(&["bytes"]) => {
            vec![operation.to_owned(), num("bytes", 1_000_000)?.to_string()]
        }
        "exit" if valid_keys(&["code"]) => {
            vec![operation.to_owned(), num("code", 125)?.to_string()]
        }
        "inspect" if valid_keys(&[]) => vec![operation.to_owned()],
        _ => {
            return Err(io::Error::other(
                "fixture operation and arguments are not allowed",
            ));
        }
    };
    let timeout = args
        .get("timeout_ms")
        .map_or(Some(3000), Value::as_u64)
        .filter(|n| (1..=MAX_TIME).contains(n))
        .ok_or_else(|| io::Error::other("invalid timeout_ms"))?;
    let output = args
        .get("output_limit")
        .map_or(Some(32768), Value::as_u64)
        .filter(|n| (1..=MAX_OUTPUT as u64).contains(n))
        .ok_or_else(|| io::Error::other("invalid output_limit"))? as usize;
    Ok((
        argv,
        Limits {
            timeout: Duration::from_millis(timeout),
            output,
        },
    ))
}
pub(crate) fn validate(args: &Value) -> io::Result<()> {
    config(args).map(|_| ())
}
pub fn schema() -> Value {
    json!({"type":"object","properties":{"operation":{"type":"string","enum":["echo","sleep","fanout","burst","exit","inspect","progress"]},"text":{"type":"string"},"stderr":{"type":"string"},"millis":{"type":"integer","minimum":0,"maximum":10000},"bytes":{"type":"integer","minimum":0,"maximum":1000000},"code":{"type":"integer","minimum":0,"maximum":125},"timeout_ms":{"type":"integer","minimum":1,"maximum":10000},"output_limit":{"type":"integer","minimum":1,"maximum":128000}},"required":["operation"],"additionalProperties":false})
}
#[cfg(unix)]
struct Group {
    pid: rustix::process::Pid,
    armed: bool,
}
#[cfg(unix)]
impl Group {
    fn kill(&self) -> io::Result<()> {
        match rustix::process::kill_process_group(self.pid, rustix::process::Signal::KILL) {
            Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}
#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.kill();
        }
    }
}
#[cfg(unix)]
pub async fn run(
    workspace: &Workspace,
    args: &Value,
    cancel: watch::Receiver<bool>,
) -> io::Result<Value> {
    run_observed(workspace, args, cancel, None).await
}
#[cfg(unix)]
pub(crate) async fn run_observed(
    workspace: &Workspace,
    args: &Value,
    cancel: watch::Receiver<bool>,
    observer: Option<&mut OutputObserver<'_>>,
) -> io::Result<Value> {
    let (argv, limits) = config(args)?;
    if *cancel.borrow() {
        return Ok(
            json!({"status":"cancelled","pid":null,"exit_code":null,"stdout":"","stderr":"","observed_bytes":0,"truncated":false,"duration_ms":0}),
        );
    }
    // Unique disposable cwd per invocation; even the fixture cannot select a path.
    let work = tempfile::Builder::new()
        .prefix("native-process-")
        .tempdir_in(&workspace.root)?;
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.arg(CHILD)
        .arg(std::process::id().to_string())
        .args(argv)
        .current_dir(work.path())
        .env_clear()
        .env("HOME", work.path())
        .env("TMPDIR", work.path())
        .env("PATH", "")
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);
    let captured = if observer.is_some() {
        capture_impl(cmd, limits.timeout, limits.output, cancel, None, observer).await?
    } else {
        capture(cmd, limits.timeout, limits.output, cancel).await?
    };
    let output = captured.json();
    work.close()?;
    Ok(output)
}
pub(crate) struct Captured {
    pub status: &'static str,
    pub pid: Option<i32>,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub observed: usize,
    pub duration_ms: u64,
}
impl Captured {
    fn json(&self) -> Value {
        json!({"status":self.status,"pid":self.pid,"exit_code":self.exit_code,
        "stdout":String::from_utf8_lossy(&self.stdout),"stderr":String::from_utf8_lossy(&self.stderr),
        "observed_bytes":self.observed,"truncated":self.status=="output_limit","duration_ms":self.duration_ms})
    }
}
#[cfg(unix)]
pub(crate) async fn capture(
    cmd: Command,
    timeout: Duration,
    output_limit: usize,
    cancel: watch::Receiver<bool>,
) -> io::Result<Captured> {
    capture_logged(cmd, timeout, output_limit, cancel, None).await
}
#[cfg(unix)]
pub(crate) async fn capture_logged(
    cmd: Command,
    timeout: Duration,
    output_limit: usize,
    cancel: watch::Receiver<bool>,
    sink: Option<&mut std::fs::File>,
) -> io::Result<Captured> {
    capture_impl(cmd, timeout, output_limit, cancel, sink, None).await
}
#[cfg(unix)]
async fn capture_impl(
    mut cmd: Command,
    timeout: Duration,
    output_limit: usize,
    mut cancel: watch::Receiver<bool>,
    mut sink: Option<&mut std::fs::File>,
    mut observer: Option<&mut OutputObserver<'_>>,
) -> io::Result<Captured> {
    if *cancel.borrow() {
        return Ok(Captured {
            status: "cancelled",
            pid: None,
            exit_code: None,
            signal: None,
            stdout: vec![],
            stderr: vec![],
            observed: 0,
            duration_ms: 0,
        });
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);
    let start = Instant::now();
    let mut child = cmd.spawn()?;
    let pid = child
        .id()
        .and_then(|n| i32::try_from(n).ok())
        .and_then(rustix::process::Pid::from_raw)
        .ok_or_else(|| io::Error::other("invalid process id"))?;
    let mut group = Group { pid, armed: true };
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing stdout pipe"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("missing stderr pipe"))?;
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut ob = [0u8; 4096];
    let mut eb = [0u8; 4096];
    let mut opart = Vec::new();
    let mut epart = Vec::new();
    let mut oe = false;
    let mut ee = false;
    let mut status = None;
    let mut observed = 0usize;
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    let reason = loop {
        if oe && ee && status.is_some() {
            break "exited";
        }
        tokio::select! {
            biased;
            _=cancel.wait_for(|v|*v)=>break "cancelled",
            _=&mut deadline=>break "timeout",
            r=stdout.read(&mut ob),if !oe=>{
                let n=r?;if n==0{oe=true;}else{
                    observed=observed.saturating_add(n);
                    let room=output_limit.saturating_sub(out.len()+err.len());
                    out.extend_from_slice(&ob[..n.min(room)]);
                    live_bytes(&mut opart,&ob[..n.min(room)],&mut observer)?;
                    if let Some(file)=sink.as_deref_mut(){file.write_all(&ob[..n.min(room)])?;file.flush()?;}
                    if observed>output_limit{break "output_limit";}
                }
            },
            r=stderr.read(&mut eb),if !ee=>{
                let n=r?;if n==0{ee=true;}else{
                    observed=observed.saturating_add(n);
                    let room=output_limit.saturating_sub(out.len()+err.len());
                    err.extend_from_slice(&eb[..n.min(room)]);
                    live_bytes(&mut epart,&eb[..n.min(room)],&mut observer)?;
                    if let Some(file)=sink.as_deref_mut(){file.write_all(&eb[..n.min(room)])?;file.flush()?;}
                    if observed>output_limit{break "output_limit";}
                }
            },
            r=child.wait(),if status.is_none()=>{status=Some(r?);}
        }
    };
    if reason != "exited" {
        group.kill()?;
        if status.is_none() {
            status = Some(
                tokio::time::timeout(Duration::from_secs(2), child.wait())
                    .await
                    .map_err(|_| {
                        io::Error::other("fixture process did not reap after group kill")
                    })??,
            );
        }
    }
    group.armed = false;
    use std::os::unix::process::ExitStatusExt;
    Ok(Captured {
        status: reason,
        pid: Some(pid.as_raw_pid()),
        exit_code: status.and_then(|x| x.code()),
        signal: status.and_then(|x| x.signal()),
        stdout: out,
        stderr: err,
        observed,
        duration_ms: start.elapsed().as_millis() as u64,
    })
}

#[cfg(not(unix))]
pub async fn run(
    _workspace: &Workspace,
    _args: &Value,
    _cancel: watch::Receiver<bool>,
) -> io::Result<Value> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "process fixture group cleanup requires Unix",
    ))
}
#[cfg(not(unix))]
pub(crate) async fn run_observed(
    workspace: &Workspace,
    args: &Value,
    cancel: watch::Receiver<bool>,
    _: Option<&mut OutputObserver<'_>>,
) -> io::Result<Value> {
    run(workspace, args, cancel).await
}
/// This closed child command is used only by the runner. No executable, cwd,
/// environment, arbitrary command string or file path is accepted from a model.
pub fn child(args: &[String]) -> io::Result<i32> {
    let (parent, args) = args
        .split_first()
        .ok_or_else(|| io::Error::other("fixture parent required"))?;
    let expected = parent
        .parse::<u32>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| io::Error::other("invalid parent"))?;
    #[cfg(target_os = "linux")]
    {
        rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::KILL))?;
        if rustix::process::getppid().is_none_or(|p| p.as_raw_pid() as u32 != expected) {
            return Err(io::Error::other("fixture parent already exited"));
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = expected;
    match args {
        [op, text, err] if op == "echo" && text.len() <= 16_384 && err.len() <= 16_384 => {
            print!("{text}");
            eprint!("{err}");
            io::stdout().flush()?;
            io::stderr().flush()?;
            Ok(0)
        }
        [op, ms, text, err] if op == "progress" && text.len() <= 16384 && err.len() <= 16384 => {
            let ms = ms
                .parse::<u64>()
                .ok()
                .filter(|n| *n <= MAX_TIME)
                .ok_or_else(|| io::Error::other("invalid progress delay"))?;
            print!("{text}");
            io::stdout().flush()?;
            std::thread::sleep(Duration::from_millis(ms));
            eprint!("{err}");
            io::stderr().flush()?;
            Ok(0)
        }
        [op, ms] if matches!(op.as_str(), "sleep" | "fanout") => {
            let ms = ms
                .parse::<u64>()
                .ok()
                .filter(|n| *n <= MAX_TIME)
                .ok_or_else(|| io::Error::other("invalid sleep"))?;
            if op == "sleep" {
                std::thread::sleep(Duration::from_millis(ms));
                return Ok(0);
            }
            let mut child = std::process::Command::new(std::env::current_exe()?)
                .args([
                    CHILD,
                    &std::process::id().to_string(),
                    "sleep",
                    &ms.to_string(),
                ])
                .stdin(Stdio::null())
                .spawn()?;
            // Only this fixed relative receipt is written in the fresh fixture cwd.
            // It lets a test observe the exact owned processes even when /proc children is hidden.
            let receipt = (|| -> io::Result<()> {
                let mut f = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open("fixture-pids.json")?;
                write!(
                    f,
                    "{}",
                    json!({"pid":std::process::id(),"descendant":child.id()})
                )?;
                f.sync_all()
            })();
            if let Err(e) = receipt {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
            println!("{}", child.id());
            io::stdout().flush()?;
            Ok(child.wait()?.code().unwrap_or(1))
        }
        [op, n] if op == "burst" => {
            let mut n = n
                .parse::<usize>()
                .ok()
                .filter(|n| *n <= 1_000_000)
                .ok_or_else(|| io::Error::other("invalid burst"))?;
            let mut stdout = io::stdout().lock();
            let block = [b'x'; 4096];
            while n > 0 {
                let size = n.min(block.len());
                stdout.write_all(&block[..size])?;
                n -= size;
            }
            Ok(0)
        }
        [op, code] if op == "exit" => code
            .parse::<i32>()
            .ok()
            .filter(|n| (0..=125).contains(n))
            .ok_or_else(|| io::Error::other("invalid exit code")),
        [op] if op == "inspect" => {
            let mut keys = std::env::vars_os()
                .map(|(k, _)| k.to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            keys.sort();
            println!(
                "{}",
                json!({"cwd":std::env::current_dir()?.file_name().map(|v|v.to_string_lossy()),"environment_keys":keys})
            );
            Ok(0)
        }
        _ => Err(io::Error::other("fixture child operation not allowed")),
    }
}

#[cfg(all(test, unix))]
mod live_tests {
    use super::*;
    #[test]
    fn split_utf8_and_invalid_bytes_do_not_duplicate_progress() {
        let mut seen = String::new();
        let mut pending = Vec::new();
        let bytes = "🦀".as_bytes();
        let mut sink = |s: &str| {
            seen.push_str(s);
            Ok(())
        };
        let mut observe: Option<&mut OutputObserver<'_>> = Some(&mut sink);
        live_bytes(&mut pending, &bytes[..2], &mut observe).unwrap();
        assert_eq!(pending.len(), 2);
        live_bytes(&mut pending, &bytes[2..], &mut observe).unwrap();
        live_bytes(&mut pending, b"\xffa", &mut observe).unwrap();
        assert!(pending.is_empty());
        assert_eq!(seen, "🦀�a");
    }
}
