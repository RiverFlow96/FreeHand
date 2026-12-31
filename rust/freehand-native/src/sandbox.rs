//! Explicit Linux Bash capability. A trusted single-threaded child passes a
//! verified workspace descriptor to Bubblewrap. No unsandboxed fallback.
use serde_json::{Value, json};
use std::{io, time::Duration};
use tokio::sync::watch;

pub(crate) const TOOL: &str = "bash";
pub(crate) const MAX_TIMEOUT: u64 = 120;
const MAX_COMMAND: usize = 32_768;
const OUTPUT: usize = 64_000;

pub(crate) fn schema() -> Value {
    json!({"type":"object","properties":{
        "command":{"type":"string"},
        "description":{"type":"string","description":"Brief description in the user's language"},
        "timeout_s":{"type":"integer","minimum":1,"maximum":MAX_TIMEOUT}},
        "required":["command"],"additionalProperties":false})
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn validate(args: &Value) -> io::Result<(&str, u64)> {
    let o = args
        .as_object()
        .ok_or_else(|| invalid("Expected Bash arguments"))?;
    if o.keys()
        .any(|k| !matches!(k.as_str(), "command" | "description" | "timeout_s"))
    {
        return Err(invalid("Unsupported Bash argument"));
    }
    let command = args["command"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= MAX_COMMAND && !s.contains('\0'))
        .ok_or_else(|| invalid("Invalid or oversized Bash command"))?;
    if args
        .get("description")
        .is_some_and(|v| v.as_str().is_none_or(|s| s.len() > 512 || s.contains('\0')))
    {
        return Err(invalid("Invalid command description"));
    }
    let timeout = args
        .get("timeout_s")
        .map_or(Some(30), Value::as_u64)
        .filter(|n| (1..=MAX_TIMEOUT).contains(n))
        .ok_or_else(|| invalid("Bash timeout must be an integer 1..120 seconds"))?;
    Ok((command, timeout))
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use cap_fs_ext::DirExt;
    use cap_std::fs::{Dir, MetadataExt};
    use rustix::fs::{AtFlags, StatxFlags, statx};
    use std::{
        os::fd::{AsFd, AsRawFd},
        os::unix::{fs::MetadataExt as _, process::CommandExt},
        path::{Path, PathBuf},
    };
    const BWRAP: &str = "/usr/bin/bwrap";

    fn mount_id(fd: impl AsFd, path: &str) -> io::Result<u64> {
        let flags = AtFlags::SYMLINK_NOFOLLOW
            | if path.is_empty() {
                AtFlags::EMPTY_PATH
            } else {
                AtFlags::empty()
            };
        let st = statx(fd, path, flags, StatxFlags::MNT_ID)?;
        if st.stx_mask & StatxFlags::MNT_ID.bits() == 0 {
            return Err(invalid("Mount identity unavailable"));
        }
        Ok(st.stx_mnt_id)
    }
    fn trusted(path: &Path) -> io::Result<Value> {
        let path = path.canonicalize()?;
        let m = std::fs::symlink_metadata(&path)?;
        if !m.is_file() || m.uid() != 0 || m.mode() & 0o6022 != 0 || m.mode() & 0o111 == 0 {
            return Err(invalid(
                "Sandbox tool must be a non-setuid root-owned executable",
            ));
        }
        for dir in path.ancestors().skip(1) {
            let m = std::fs::symlink_metadata(dir)?;
            if !m.is_dir() || m.uid() != 0 || m.mode() & 0o022 != 0 {
                return Err(invalid("Untrusted sandbox executable parent"));
            }
        }
        Ok(
            json!({"path":path,"dev":m.dev(),"ino":m.ino(),"len":m.len(),"mtime":m.mtime(),"mtime_ns":m.mtime_nsec()}),
        )
    }
    fn identity(dir: &Dir) -> io::Result<Value> {
        let m = dir.dir_metadata()?;
        Ok(json!({"dev":m.dev(),"ino":m.ino(),"mount":mount_id(dir,"")?}))
    }
    // Reject special files, aliases to other host files, and nested mounts.
    // The host operator must not mutate this approved tree concurrently.
    fn scan(dir: &Dir, id: &Value, depth: usize, count: &mut usize) -> io::Result<()> {
        if depth > 32 {
            return Err(invalid("Sandbox workspace nesting exceeds limit"));
        }
        for entry in dir.entries()? {
            let entry = entry?;
            *count += 1;
            if *count > 100_000 {
                return Err(invalid("Sandbox workspace exceeds entry limit"));
            }
            let os = entry.file_name();
            let name = os
                .to_str()
                .ok_or_else(|| invalid("Unsupported workspace filename"))?;
            let m = dir.symlink_metadata(name)?;
            if m.uid() != rustix::process::getuid().as_raw()
                || m.dev() != id["dev"].as_u64().unwrap_or(u64::MAX)
                || Some(mount_id(dir, name)?) != id["mount"].as_u64()
            {
                return Err(invalid("Workspace contains an unapproved owner or mount"));
            }
            if m.is_dir() {
                if m.mode() & 0o022 != 0 {
                    return Err(invalid("Workspace contains shared-writable directory"));
                }
                let child = dir.open_dir_nofollow(name)?;
                let cm = child.dir_metadata()?;
                if cm.ino() != m.ino()
                    || cm.dev() != m.dev()
                    || Some(mount_id(&child, "")?) != id["mount"].as_u64()
                {
                    return Err(invalid("Workspace changed during scan"));
                }
                scan(&child, id, depth + 1, count)?;
            } else if m.is_file() {
                if m.nlink() != 1 || m.mode() & 0o6022 != 0 {
                    return Err(invalid("Workspace contains hardlinked or privileged file"));
                }
            } else if m.file_type().is_symlink() {
                // Symlinks only resolve inside the newly mounted namespace.
                if m.nlink() != 1 {
                    return Err(invalid("Workspace contains a hardlinked symlink"));
                }
            } else {
                return Err(invalid(
                    "Workspace contains a socket, device or special file",
                ));
            }
        }
        Ok(())
    }
    fn root(path: &Path) -> io::Result<Dir> {
        crate::legacy_store::root(path).map_err(io::Error::other)
    }
    fn host_layout() -> io::Result<Vec<String>> {
        let usr = std::fs::symlink_metadata("/usr")?;
        if !usr.is_dir() || usr.uid() != 0 || usr.mode() & 0o022 != 0 {
            return Err(invalid("Untrusted /usr"));
        }
        let mut argv = vec!["--ro-bind".into(), "/usr".into(), "/usr".into()];
        // Only known distribution runtime directories, never / or /etc.
        for name in ["/bin", "/sbin", "/lib", "/lib64", "/lib32"] {
            let m = match std::fs::symlink_metadata(name) {
                Ok(m) => m,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if m.uid() != 0 {
                return Err(invalid("Untrusted runtime path"));
            }
            if m.file_type().is_symlink() {
                let target = std::fs::canonicalize(name)?;
                if !target.starts_with("/usr") {
                    return Err(invalid("Unsupported runtime symlink"));
                }
                argv.extend([
                    "--symlink".into(),
                    target.to_string_lossy().into_owned(),
                    name.into(),
                ]);
            } else if m.is_dir() && m.mode() & 0o022 == 0 {
                argv.extend(["--ro-bind".into(), name.into(), name.into()]);
            } else {
                return Err(invalid("Unsupported runtime directory"));
            }
        }
        // Hide local installations and nested host mounts; do not import /etc,
        // /home, /run or host /tmp. Root-owned distro software is trusted.
        if std::fs::symlink_metadata("/usr/local").is_ok() {
            argv.extend([
                "--size".into(),
                "16777216".into(),
                "--tmpfs".into(),
                "/usr/local".into(),
            ]);
        }
        let mounts = std::fs::read_to_string("/proc/self/mountinfo")?;
        for line in mounts.lines() {
            let dest = line
                .split_whitespace()
                .nth(4)
                .ok_or_else(|| invalid("Invalid host mount table"))?;
            if ["/usr/", "/bin/", "/sbin/", "/lib/", "/lib64/", "/lib32/"]
                .iter()
                .any(|p| dest.starts_with(p))
            {
                return Err(invalid("Nested host runtime mounts are not supported"));
            }
        }
        Ok(argv)
    }
    fn command_args(layout: &[String], fd: i32, command: &str, timeout: u64) -> Vec<String> {
        let mut a = [
            "--unshare-user",
            "--unshare-pid",
            "--unshare-net",
            "--unshare-ipc",
            "--unshare-uts",
            "--unshare-cgroup",
            "--disable-userns",
            "--assert-userns-disabled",
            "--die-with-parent",
            "--new-session",
            "--cap-drop",
            "ALL",
            "--clearenv",
            "--umask",
            "077",
        ]
        .map(str::to_owned)
        .to_vec();
        a.extend_from_slice(layout);
        a.extend([
            "--proc".into(),
            "/proc".into(),
            "--dev".into(),
            "/dev".into(),
            "--size".into(),
            "268435456".into(),
            "--tmpfs".into(),
            "/tmp".into(),
            "--dir".into(),
            "/tmp/home".into(),
            "--bind-fd".into(),
            fd.to_string(),
            "/workspace".into(),
            "--chdir".into(),
            "/workspace".into(),
        ]);
        for (k, v) in [
            ("HOME", "/tmp/home"),
            ("TMPDIR", "/tmp"),
            ("PATH", "/usr/bin:/bin"),
            ("LANG", "C.UTF-8"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
        ] {
            a.extend(["--setenv".into(), k.into(), v.into()]);
        }
        a.extend([
            "--".into(),
            "/usr/bin/prlimit".into(),
            "--core=0:0".into(),
            "--nofile=512:512".into(),
            "--nproc=512:512".into(),
            "--as=4294967296:4294967296".into(),
            "--fsize=134217728:134217728".into(),
            format!("--cpu={timeout}:{timeout}"),
            "--".into(),
            "/usr/bin/bash".into(),
            "--noprofile".into(),
            "--norc".into(),
            "-c".into(),
            format!("exec 2>&1\n{command}"),
        ]);
        a
    }
    fn tools() -> io::Result<Value> {
        Ok(
            json!({"bwrap":trusted(Path::new(BWRAP))?,"bash":trusted(Path::new("/usr/bin/bash"))?,
            "prlimit":trusted(Path::new("/usr/bin/prlimit"))?}),
        )
    }
    fn executable_identity(path: &Path) -> io::Result<Value> {
        let m = std::fs::metadata(path)?;
        if !m.is_file() {
            return Err(invalid("Invalid native executable"));
        }
        Ok(
            json!({"dev":m.dev(),"ino":m.ino(),"len":m.len(),"mtime":m.mtime(),"mtime_ns":m.mtime_nsec()}),
        )
    }

    pub(crate) struct Sandbox {
        exe: PathBuf,
        exe_id: Value,
        tools: Value,
    }
    impl Sandbox {
        fn new() -> io::Result<Self> {
            if rustix::process::getuid().is_root() {
                return Err(invalid("Sandbox requires an unprivileged desktop user"));
            }
            let exe = std::env::current_exe()?.canonicalize()?;
            host_layout()?;
            Ok(Self {
                exe_id: executable_identity(&exe)?,
                exe,
                tools: tools()?,
            })
        }
        pub(crate) fn binding(&self) -> Value {
            json!({"kind":"bubblewrap-bash-v1","network":"off","timeout_max":MAX_TIMEOUT})
        }
        async fn capture(
            &self,
            path: &Path,
            expected: &Value,
            command: &str,
            timeout: u64,
            cancel: watch::Receiver<bool>,
        ) -> io::Result<crate::process_fixture::Captured> {
            if *cancel.borrow() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Command cancelled before launch",
                ));
            }
            if self.exe.starts_with(path)
                || executable_identity(&self.exe)? != self.exe_id
                || tools()? != self.tools
            {
                return Err(invalid(
                    "Sandbox executable identity changed or lies within writable project",
                ));
            }
            let dir = root(path)?;
            let id = identity(&dir)?;
            if &id != expected {
                return Err(invalid("Approved sandbox root identity changed"));
            }
            let marker = format!("FREEHAND_SANDBOX_STARTED_{}", crate::token()?);
            let mut child = tokio::process::Command::new(&self.exe);
            // Only the dedicated child receives this descriptor specification;
            // the child independently checks the root and reopens it.
            child
                .args([
                    "__native-sandbox-child",
                    &std::process::id().to_string(),
                    path.to_str()
                        .ok_or_else(|| invalid("Non-Unicode workspace"))?,
                    &id.to_string(),
                    &self.tools.to_string(),
                    &timeout.to_string(),
                    &marker,
                    command,
                ])
                .env_clear();
            let mut captured = crate::process_fixture::capture(
                child,
                Duration::from_secs(timeout),
                OUTPUT,
                cancel,
            )
            .await?;
            if identity(&dir)? != id || identity(&root(path)?)? != id {
                return Err(invalid(
                    "Workspace identity changed during command; effects may have occurred",
                ));
            }
            let prefix = format!("{marker}\n");
            if !captured.stdout.starts_with(prefix.as_bytes()) {
                // The sandbox command never confirmed entry (or output was
                // interrupted). Do not claim the model command executed.
                let diag = String::from_utf8_lossy(&captured.stderr);
                let reason =
                    if diag.contains("Unknown option") || diag.contains("unrecognized option") {
                        "Installed Bubblewrap does not support the required isolation options"
                    } else if diag.contains("Operation not permitted")
                        || diag.contains("Permission denied")
                    {
                        "Linux denied required sandbox setup or workspace access"
                    } else {
                        "Sandbox execution was not confirmed"
                    };
                return Err(invalid(&format!("{reason}; no unsafe fallback")));
            }
            captured.stdout.drain(..prefix.len());
            Ok(captured)
        }
        pub(crate) fn preflight(
            &self,
            workspace: &crate::bound_workspace::Workspace,
        ) -> io::Result<()> {
            let binding = workspace.binding();
            let path = Path::new(
                binding["path"]
                    .as_str()
                    .ok_or_else(|| invalid("Missing workspace path"))?,
            );
            if self.exe.starts_with(path) {
                return Err(invalid(
                    "Native executable must be outside the approved writable workspace",
                ));
            }
            let dir = root(path)?;
            let identity = identity(&dir)?;
            if identity != workspace.shell_identity()? {
                return Err(invalid("Workspace changed"));
            }
            scan(&dir, &identity, 0, &mut 0)
        }
        /// The actual gate runs fixed benign commands in a fresh private tree.
        /// If any kernel boundary is unavailable, never construct a live actor.
        pub(crate) async fn verified() -> io::Result<Self> {
            let sandbox = Self::new()?;
            let temp = tempfile::Builder::new()
                .prefix("freehand-sandbox-check-")
                .tempdir_in("/tmp")?;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o700))?;
            let project = temp.path().join("project");
            std::fs::create_dir(&project)?;
            std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o700))?;
            let outside = temp.path().join("outside-canary");
            std::fs::write(&outside, b"outside")?;
            std::fs::write(project.join("input"), b"inside")?;
            let mut probe = String::from(
                "set -eu\ntest \"$(pwd -P)\" = /workspace\ntest \"$(cat input)\" = inside\ntest \"$HOME\" = /tmp/home\n",
            );
            let quote = |v: &str| format!("'{}'", v.replace('\'', "'\"'\"'"));
            probe += r#"for fd in /proc/$$/fd/*; do case "${fd##*/}" in 0|1|2) ;; *) test ! -e "$fd" || exit 23;; esac; done
test -z "${SSH_AUTH_SOCK-}${OPENAI_API_KEY-}${ANTHROPIC_API_KEY-}${DISPLAY-}${WAYLAND_DISPLAY-}"
"#;
            probe += &format!(
                "test ! -e {}\n",
                quote(
                    outside
                        .to_str()
                        .ok_or_else(|| invalid("Invalid probe path"))?
                )
            );
            for ns in ["user", "pid", "net", "mnt", "ipc", "uts", "cgroup"] {
                let host = std::fs::read_link(format!("/proc/self/ns/{ns}"))?;
                probe += &format!(
                    "test \"$(readlink /proc/self/ns/{ns})\" != {}\n",
                    quote(host.to_str().ok_or_else(|| invalid("Invalid namespace"))?)
                );
            }
            probe += "test \"$(awk '/^NoNewPrivs:/{print $2}' /proc/self/status)\" = 1\ntest \"$(awk '/^CapEff:/{print $2}' /proc/self/status)\" = 0000000000000000\nawk '$5==\"/usr\" && $6 ~ /(^|,)ro(,|$)/ {ok=1} END{exit !ok}' /proc/self/mountinfo\nprintf verified > result\n(sleep 2; printf leaked > escaped) </dev/null >/dev/null 2>&1 &\nprintf 'BOUNDARY_OK\\n'\n";
            let id = identity(&root(&project)?)?;
            let (_tx, rx) = watch::channel(false);
            let c = sandbox.capture(&project, &id, &probe, 10, rx).await?;
            if c.status != "exited"
                || c.exit_code != Some(0)
                || c.stdout != b"BOUNDARY_OK\n"
                || std::fs::read(project.join("result"))? != b"verified"
                || std::fs::read(&outside)? != b"outside"
            {
                return Err(invalid(
                    "Sandbox isolation self-check failed; no model-controlled Bash enabled",
                ));
            }
            tokio::time::sleep(Duration::from_millis(2200)).await;
            if project.join("escaped").exists() {
                return Err(invalid("Sandbox background process survived"));
            }
            let (_tx, rx) = watch::channel(false);
            let c = sandbox
                .capture(
                    &project,
                    &id,
                    "printf started > timed-start; sleep 3; printf leaked > timed-escape",
                    1,
                    rx,
                )
                .await?;
            if c.status != "timeout" || !project.join("timed-start").is_file() {
                return Err(invalid("Sandbox timeout self-check failed"));
            }
            tokio::time::sleep(Duration::from_millis(2300)).await;
            if project.join("timed-escape").exists() {
                return Err(invalid("Sandbox timeout did not terminate commands"));
            }
            Ok(sandbox)
        }
        pub(crate) async fn run(
            &self,
            workspace: &crate::bound_workspace::Workspace,
            args: &Value,
            cancel: watch::Receiver<bool>,
        ) -> io::Result<Value> {
            let (command, timeout) = match validate(args) {
                Ok(v) => v,
                Err(e) => {
                    return Ok(
                        json!({"status":"not_run","result":e.to_string(),"executed":false,"error":true}),
                    );
                }
            };
            workspace.verify_root()?;
            let path = workspace.binding()["path"]
                .as_str()
                .ok_or_else(|| invalid("Missing workspace path"))?
                .to_owned();
            let c = self
                .capture(
                    Path::new(&path),
                    &workspace.shell_identity()?,
                    command,
                    timeout,
                    cancel,
                )
                .await?;
            workspace.verify_root()?;
            let mut output = String::from_utf8_lossy(&c.stdout).into_owned();
            if !c.stderr.is_empty() {
                output.push('\n');
                output.push_str(&String::from_utf8_lossy(&c.stderr));
            }
            let ending = format!(
                "\n[isolated Bash: {}, exit {:?}, {} ms]",
                c.status, c.exit_code, c.duration_ms
            );
            let result = bash_format_rs::port::truncate_middle(output, json!(40_000), None)
                .map_err(io::Error::other)?
                + &ending;
            Ok(
                json!({"status":c.status,"result":result,"executed":true,"error":c.status!="exited"||c.exit_code!=Some(0),
                "exit_code":c.exit_code,"duration_ms":c.duration_ms,"observed_bytes":c.observed}),
            )
        }
    }

    /// Dedicated single-threaded child entry, called before either async
    /// desktop startup or CLI runtime. It only execs the fixed sandbox binary.
    pub fn child(args: &[String]) -> io::Result<()> {
        let [
            parent,
            path,
            expected,
            expected_tools,
            timeout,
            marker,
            command,
        ] = args
        else {
            return Err(invalid("Invalid sandbox child invocation"));
        };
        let parent = parent
            .parse::<u32>()
            .map_err(|_| invalid("Invalid sandbox parent"))?;
        rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::KILL))?;
        if rustix::process::getppid().is_none_or(|p| p.as_raw_pid() as u32 != parent)
            || rustix::process::getuid().is_root()
        {
            return Err(invalid("Sandbox child parent unavailable or privileged"));
        }
        let timeout = timeout
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=MAX_TIMEOUT).contains(n))
            .ok_or_else(|| invalid("Invalid sandbox timeout"))?;
        validate(&json!({"command":command,"timeout_s":timeout}))?;
        let marker_id = marker
            .strip_prefix("FREEHAND_SANDBOX_STARTED_")
            .filter(|s| s.len() >= 32 && s.len() <= 80 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| invalid("Invalid sandbox handshake"))?;
        let prefix = format!("printf '%s\\n' 'FREEHAND_SANDBOX_STARTED_{marker_id}'\n{command}");
        let dir = root(Path::new(path))?;
        let id = identity(&dir)?;
        if serde_json::from_str::<Value>(expected).map_err(io::Error::other)? != id
            || serde_json::from_str::<Value>(expected_tools).map_err(io::Error::other)? != tools()?
        {
            return Err(invalid("Sandbox root or tools changed"));
        }
        scan(&dir, &id, 0, &mut 0)?;
        let opened = dir.open(".")?.into_std();
        let m = opened.metadata()?;
        if Some(m.dev()) != id["dev"].as_u64()
            || Some(m.ino()) != id["ino"].as_u64()
            || Some(mount_id(&opened, "")?) != id["mount"].as_u64()
        {
            return Err(invalid("Sandbox workdir descriptor changed"));
        }
        let layout = host_layout()?;
        // This process has no runtime threads or other spawned processes.
        // Open exactly this one descriptor across exec; bwrap consumes it.
        rustix::io::fcntl_setfd(&opened, rustix::io::FdFlags::empty())?;
        let fd = opened.as_raw_fd();
        if fd < 3 {
            return Err(invalid("Invalid sandbox bind descriptor"));
        }
        let result = std::process::Command::new(BWRAP)
            .args(command_args(&layout, fd, &prefix, timeout))
            .env_clear()
            .exec();
        Err(result)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn launcher_has_fixed_boundary_and_only_one_command_argument() {
            let payload = "printf '%s' --share-net --bind / /; exit 7";
            let args = command_args(
                &["--ro-bind".into(), "/usr".into(), "/usr".into()],
                9,
                payload,
                30,
            );
            let split = args.iter().position(|x| x == "--").unwrap();
            let flags = &args[..split];
            for key in [
                "--unshare-user",
                "--unshare-pid",
                "--unshare-net",
                "--unshare-ipc",
                "--disable-userns",
                "--assert-userns-disabled",
                "--new-session",
                "--die-with-parent",
                "--clearenv",
                "--cap-drop",
                "--bind-fd",
            ] {
                assert!(flags.iter().any(|x| x == key), "{key}")
            }
            assert!(!flags.iter().any(|x| matches!(
                x.as_str(),
                "--share-net" | "--not-a-security-boundary" | "--unshare-user-try" | "--bind-try"
            )));
            assert_eq!(&args[args.len() - 2], "-c");
            assert_eq!(&args[args.len() - 1], &format!("exec 2>&1\n{payload}"));
            assert_eq!(flags.windows(3).filter(|w| w[0] == "--bind-fd").count(), 1);
        }
        #[test]
        fn rejects_host_hardlinks_and_special_files_before_command() {
            use std::os::unix::fs::PermissionsExt;
            let t = tempfile::tempdir().unwrap();
            std::fs::set_permissions(t.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
            let project = t.path().join("project");
            std::fs::create_dir(&project).unwrap();
            std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o700)).unwrap();
            let outside = t.path().join("outside");
            std::fs::write(&outside, "secret").unwrap();
            std::fs::hard_link(&outside, project.join("alias")).unwrap();
            let dir = root(&project).unwrap();
            let id = identity(&dir).unwrap();
            assert!(scan(&dir, &id, 0, &mut 0).is_err());
            std::fs::remove_file(project.join("alias")).unwrap();
            // FIFO represents a special file without opening a socket.
            rustix::fs::mkfifoat(
                &dir,
                "pipe",
                rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            )
            .unwrap();
            assert!(scan(&dir, &id, 0, &mut 0).is_err());
            std::fs::remove_file(project.join("pipe")).unwrap();
            std::fs::write(project.join("ok"), "ok").unwrap();
            assert!(scan(&dir, &id, 0, &mut 0).is_ok());
        }
    }
}
#[cfg(target_os = "linux")]
pub(crate) use linux::Sandbox;
#[cfg(target_os = "linux")]
pub use linux::child;
#[cfg(not(target_os = "linux"))]
pub(crate) struct Sandbox;
#[cfg(not(target_os = "linux"))]
impl Sandbox {
    pub(crate) async fn verified() -> io::Result<Self> {
        Err(invalid("Isolated Bash currently requires Linux"))
    }
    pub(crate) fn binding(&self) -> Value {
        Value::Null
    }
    pub(crate) fn preflight(&self, _: &crate::bound_workspace::Workspace) -> io::Result<()> {
        Err(invalid("Isolated Bash unavailable"))
    }
    pub(crate) async fn run(
        &self,
        _: &crate::bound_workspace::Workspace,
        _: &Value,
        _: watch::Receiver<bool>,
    ) -> io::Result<Value> {
        Err(invalid("Isolated Bash unavailable"))
    }
}
#[cfg(not(target_os = "linux"))]
pub fn child(_: &[String]) -> io::Result<()> {
    Err(invalid("Isolated Bash currently requires Linux"))
}
pub async fn check() -> io::Result<Value> {
    let sandbox = Sandbox::verified().await?;
    Ok(json!({"status":"verified","sandbox":sandbox.binding(),"provider_calls":0}))
}

#[cfg(test)]
mod input_tests {
    use super::*;
    #[test]
    fn invalid_command_options_never_reach_launcher() {
        for bad in [
            json!({}),
            json!({"command":""}),
            json!({"command":"x\0"}),
            json!({"command":"ok","timeout_s":121}),
            json!({"command":"ok","timeout_s":0}),
            json!({"command":"ok","timeout_s":1.4}),
            json!({"command":"ok","sandbox_flags":["--share-net"]}),
        ] {
            assert!(validate(&bad).is_err());
        }
        assert_eq!(
            validate(&json!({"command":"printf ok"})).unwrap(),
            ("printf ok", 30)
        );
    }
}
