//! Bounded, read-only Git history processes for FreeHand.
//! This module is independent of Python when compiled without the python feature.
#![forbid(unsafe_code)]
use std::{
    io::{self, Seek, SeekFrom, Write},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command};

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
pub const TIMEOUT: Duration = Duration::from_secs(10);
const NULL_DEVICE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

#[derive(Debug, PartialEq, Eq)]
pub enum ReadError {
    Start,
    TooLarge,
    Timeout,
    Nonzero,
    InvalidCommand,
}
impl ReadError {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Start => "Could not start Git. Is it installed?",
            Self::TooLarge => "Git history output exceeded 4 MiB. Reduce the requested limit.",
            Self::Timeout => "Git history timed out.",
            Self::Nonzero => "Could not read Git history locally. Check missing objects or refs.",
            Self::InvalidCommand => "Invalid Git history command.",
        }
    }
}
impl From<io::Error> for ReadError {
    fn from(_: io::Error) -> Self {
        Self::Start
    }
}
fn valid_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

// Only the exact read-only commands used by gitgraph.py cross this boundary.
// Never permit a caller to select arbitrary executables or arbitrary Git options.
fn valid_args(args: &[String]) -> bool {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["rev-parse", "--verify", "HEAD"]
        | ["rev-parse", "--is-shallow-repository"]
        | ["rev-parse", "--git-path", "shallow"]
        | ["rev-parse", "--show-toplevel"]
        | ["config", "--local", "--no-includes", "--null", "--list"]
        | ["stash", "list", "--format=%gd%x09%s"]
        | ["symbolic-ref", "--short", "HEAD"] => true,
        ["rev-parse", "--verify", tag] => tag.strip_suffix("^{commit}").is_some_and(|s| {
            (4..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
        }),
        [
            "show",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-notes",
            "--no-use-mailmap",
            oid,
            "--",
        ] => valid_oid(oid),
        [
            "for-each-ref",
            "--format=%(objectname)%09%(objecttype)%09%(*objectname)%09%(*objecttype)%09%(refname)%09%(symref)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ] => true,
        [
            "log",
            "--no-color",
            "--no-notes",
            "--no-decorate",
            "--topo-order",
            count,
            "-z",
            "--format=%H%x00%P%x00%ct%x00%an%x00%s",
            "--stdin",
            "--",
        ] => count
            .strip_prefix("--max-count=")
            .and_then(|s| s.parse::<u16>().ok())
            .is_some_and(|n| (2..=1001).contains(&n)),
        _ => false,
    }
}

fn history_command(root: &Path, args: &[String], restricted: bool) -> Result<Command, ReadError> {
    if !valid_args(args) {
        return Err(ReadError::InvalidCommand);
    }
    let mut cmd = if restricted {
        let program = std::env::var_os("PATH")
            .into_iter()
            .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .filter(|p| p.is_absolute())
            .map(|p| p.join(if cfg!(windows) { "git.exe" } else { "git" }))
            .filter_map(|p| p.canonicalize().ok())
            .find(|p| {
                if p.starts_with(root) {
                    return false;
                }
                p.metadata().is_ok_and(|m| {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        m.is_file() && m.permissions().mode() & 0o111 != 0
                    }
                    #[cfg(not(unix))]
                    {
                        m.is_file()
                    }
                })
            })
            .ok_or(ReadError::Start)?;
        Command::new(program)
    } else {
        Command::new("git")
    };
    cmd.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "credential.interactive=false",
        "--no-optional-locks",
        "-c",
        &format!("core.hooksPath={NULL_DEVICE}"),
        "-c",
        "log.showSignature=false",
    ])
    .args(args)
    .current_dir(root)
    .env_clear();
    let vars = std::env::vars_os().filter(|(key, _)| !key.to_string_lossy().starts_with("GIT_"));
    cmd.envs(vars)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", NULL_DEVICE);
    if restricted {
        // Pin both names before invoking Git. No discovery of an unapproved
        // ancestor if .git is removed or replaced between capability checks.
        cmd.env("GIT_DIR", root.join(".git"))
            .env("GIT_WORK_TREE", root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", NULL_DEVICE)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_ATTR_NOSYSTEM", "1");
    }
    Ok(cmd)
}

async fn bounded(
    mut cmd: Command,
    input: &[u8],
    optional: bool,
    max: usize,
    timeout: Duration,
) -> Result<String, ReadError> {
    let mut file = tempfile::tempfile()?;
    file.write_all(input)?;
    file.seek(SeekFrom::Start(0))?;
    let mut child = cmd
        .stdin(Stdio::from(file))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child.stdout.take().ok_or(ReadError::Start)?;
    let answer = tokio::time::timeout(timeout, async {
        let mut data = Vec::new();
        stdout
            .take(max.saturating_add(1) as u64)
            .read_to_end(&mut data)
            .await?;
        if data.len() > max {
            return Err(ReadError::TooLarge);
        }
        let status = child.wait().await?;
        if !status.success() {
            return if optional {
                Ok(String::new())
            } else {
                Err(ReadError::Nonzero)
            };
        }
        Ok(String::from_utf8_lossy(&data).into_owned())
    })
    .await;
    match answer {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => {
            let _ = child.kill().await;
            Err(e)
        }
        Err(_) => {
            let _ = child.kill().await;
            Err(ReadError::Timeout)
        }
    }
}

pub async fn read_history(
    root: &Path,
    args: &[String],
    input: &[u8],
    optional: bool,
) -> Result<String, ReadError> {
    bounded(
        history_command(root, args, false)?,
        input,
        optional,
        MAX_BYTES,
        TIMEOUT,
    )
    .await
}
/// Native workspace capability uses an absolute Git executable outside the
/// selected repository and ignores global/system configuration.
pub async fn read_workspace(
    root: &Path,
    args: &[String],
    input: &[u8],
    optional: bool,
) -> Result<String, ReadError> {
    bounded(
        history_command(root, args, true)?,
        input,
        optional,
        MAX_BYTES,
        TIMEOUT,
    )
    .await
}
pub fn read_history_sync(
    root: &Path,
    args: &[String],
    input: &[u8],
    optional: bool,
) -> Result<String, ReadError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(read_history(root, args, input, optional))
}

// The Unix path boundary uses os.fsencode from Python, preserving invalid UTF-8 filenames.
// On Windows the wrapper passes a UTF-8 path (native Windows Unicode strings).
#[cfg(all(unix, feature = "python"))]
fn decode_path(bytes: Vec<u8>) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(bytes)
}
#[cfg(all(not(unix), feature = "python"))]
fn decode_path(bytes: Vec<u8>) -> std::ffi::OsString {
    std::ffi::OsString::from(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(feature = "python")]
mod python {
    use super::*;
    use pyo3::{exceptions::PyRuntimeError, prelude::*};
    #[pyfunction]
    fn read_native(
        py: Python<'_>,
        root: Vec<u8>,
        args: Vec<String>,
        input: Vec<u8>,
        optional: bool,
    ) -> PyResult<String> {
        let root = decode_path(root);
        py.detach(move || read_history_sync(Path::new(&root), &args, &input, optional))
            .map_err(|e| PyRuntimeError::new_err(e.message()))
    }
    #[pymodule]
    fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
        m.add_function(wrap_pyfunction!(read_native, m)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn git(root: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(args)
            .current_dir(root)
            .status()
            .expect("Git installed in test environment");
        assert!(status.success());
    }
    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_owned()).collect()
    }
    #[test]
    fn real_git_reads_and_rejects_mutation() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        assert_eq!(
            read_history_sync(
                dir.path(),
                &args(&["rev-parse", "--verify", "HEAD"]),
                b"",
                true
            )
            .unwrap(),
            ""
        );
        assert_eq!(
            read_history_sync(
                dir.path(),
                &args(&["rev-parse", "--verify", "HEAD"]),
                b"",
                false
            ),
            Err(ReadError::Nonzero)
        );
        git(dir.path(), &["commit", "--allow-empty", "-m", "root"]);
        let h = read_history_sync(
            dir.path(),
            &args(&["rev-parse", "--verify", "HEAD"]),
            b"",
            false,
        )
        .unwrap();
        assert!(valid_oid(h.trim()));
        assert_eq!(
            read_history_sync(
                dir.path(),
                &args(&["symbolic-ref", "--short", "HEAD"]),
                b"",
                true
            )
            .unwrap()
            .trim(),
            "main"
        );
        assert_eq!(
            read_history_sync(dir.path(), &args(&["checkout", "--force"]), b"", false),
            Err(ReadError::InvalidCommand)
        );
        let log = read_history_sync(
            dir.path(),
            &args(&[
                "log",
                "--no-color",
                "--no-notes",
                "--no-decorate",
                "--topo-order",
                "--max-count=2",
                "-z",
                "--format=%H%x00%P%x00%ct%x00%an%x00%s",
                "--stdin",
                "--",
            ]),
            h.as_bytes(),
            false,
        )
        .unwrap();
        assert!(log.starts_with(h.trim()));
        assert!(log.contains("root\0"));
    }
    #[cfg(unix)]
    #[test]
    fn output_bound_timeout_optional_and_utf8() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let run = |script: &str, max: usize, timeout: Duration, optional: bool| {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", script]);
            rt.block_on(bounded(cmd, b"", optional, max, timeout))
        };
        let second = Duration::from_secs(2);
        assert_eq!(run("printf 1234", 4, second, false).unwrap(), "1234");
        assert_eq!(
            run("printf 12345", 4, second, false),
            Err(ReadError::TooLarge)
        );
        assert_eq!(run("exit 1", 4, second, true).unwrap(), "");
        assert_eq!(run("exit 1", 4, second, false), Err(ReadError::Nonzero));
        assert_eq!(run("printf '\\377'", 4, second, false).unwrap(), "\u{fffd}");
        assert_eq!(
            run("head -c 4194305 /dev/zero", MAX_BYTES, second, false),
            Err(ReadError::TooLarge)
        );
        let before = std::time::Instant::now();
        assert_eq!(
            run("exec sleep 5", 4, Duration::from_millis(60), false),
            Err(ReadError::Timeout)
        );
        assert!(before.elapsed() < second);
        let mut missing = Command::new("freehand-no-such-executable-test");
        missing.current_dir("/");
        assert_eq!(
            rt.block_on(bounded(missing, b"", false, 4, second)),
            Err(ReadError::Start)
        );
    }
    #[test]
    fn git_environment_only_fixed_read_flags() {
        let cmd = history_command(
            Path::new("."),
            &args(&["rev-parse", "--verify", "HEAD"]),
            false,
        )
        .unwrap();
        let env: std::collections::BTreeMap<_, _> = cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                v.map(|s| {
                    (
                        k.to_string_lossy().into_owned(),
                        s.to_string_lossy().into_owned(),
                    )
                })
            })
            .collect();
        for (key, value) in [
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_ALLOW_PROTOCOL", ""),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
            ("GIT_GRAFT_FILE", NULL_DEVICE),
        ] {
            assert_eq!(env.get(key).map(String::as_str), Some(value));
        }
        let argv = cmd
            .as_std()
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(argv.contains(&"core.fsmonitor=false".into()));
        assert!(argv.contains(&format!("core.hooksPath={NULL_DEVICE}")));
        assert!(argv.contains(&"--no-optional-locks".into()));
        assert!(argv.contains(&"log.showSignature=false".into()));
    }
}
