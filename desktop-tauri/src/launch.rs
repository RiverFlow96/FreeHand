use std::{path::PathBuf, time::Duration};

pub const HELP: &str = "Threadcrest Rust preview (offline unless explicitly launched in connected text mode)
Usage:
  freehand-tauri-fixture                  temporary writable offline lab
  freehand-tauri-fixture --lab DIR        persistent marked offline lab
  freehand-tauri-fixture --snapshot DIR   explicitly selected read-only session snapshot
  freehand-tauri-fixture --read-only      read-only sample
  freehand-tauri-fixture --projects DIR ROOT...  persistent offline sessions in explicitly approved projects
  freehand-tauri-fixture --git-workspace REPO  read-only Git History for one approved repository
  freehand-tauri-fixture --demo-quota     temporary offline lab with clearly synthetic 5h/7d indicators
  freehand-tauri-fixture --agent-fixture DIR PORT  local synthetic agent peer
  freehand-tauri-fixture --ws-fixture DIR SPEC_JSON  local TLS WebSocket agent peer
  freehand-tauri-fixture --quota-fixture DIR AUTH_DIR SPEC_JSON  synthetic quota peer
  Optional: --smoke-exit-ms 1000..60000 (automated startup check)
  --bound-fixture STATE AUTH SPEC_JSON  marked synthetic TLS text session
  --api-key-text STATE AUTH ORIGIN CONNECTION|- --operator-approved-api-key  explicit billable API mode
  --api-key-workspace STATE AUTH ROOT ORIGIN CONNECTION|- --operator-approved-api-key --operator-approved-workspace
  --connected-text STATE AUTH ORIGIN CONNECTION|- --operator-approved-live  live text only; can use plan quota
  --connected-workspace STATE AUTH ROOT ORIGIN CONNECTION|- --operator-approved-live --operator-approved-workspace
  --connected-shell STATE AUTH ROOT ORIGIN CONNECTION|- --operator-approved-live --operator-approved-workspace --operator-approved-sandbox
  --api-key-shell STATE AUTH ROOT ORIGIN CONNECTION|- --operator-approved-api-key --operator-approved-workspace --operator-approved-sandbox
  --bound-workspace-fixture STATE AUTH MARKED_ROOT SPEC_JSON
  Append --operator-approved-quota ABS_CODEX ABS_CODEX_HOME to connected web modes to read plan limits.
  --headless-check (only temporary or marked synthetic modes; no window)
  --inspect-config ABSOLUTE_HOME APPROVED_ORIGIN [CONNECTION]  read-only startup preflight; no model or sign-in
  --account-manager ABS_AUTH --operator-approved-oauth  graphical account management
  --account-manager-fixture ABS_AUTH SPEC_JSON  synthetic signed account manager
  --accounts-native ABS_AUTH  list account metadata only
  --login-native ABS_AUTH --operator-approved-oauth --new-account | --account SUBJECT
  --select-native ABS_AUTH --operator-approved-oauth SUBJECT
  --logout-native ABS_AUTH --operator-approved-oauth SUBJECT
  --help | --version
The existing Electron application is unchanged; account operations require explicit approval.";

#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    Scratch,
    Lab(PathBuf),
    Snapshot(PathBuf),
    ReadOnly,
    GitWorkspace(PathBuf),
    Projects(PathBuf, Vec<PathBuf>),
    DemoQuota,
    AccountManager(PathBuf),
    AccountManagerFixture(PathBuf, PathBuf),
    Agent(PathBuf, u16),
    Ws(PathBuf, PathBuf),
    Quota(PathBuf, PathBuf, PathBuf),
    BoundFixture(PathBuf, PathBuf, PathBuf),
    BoundWorkspaceFixture(PathBuf, PathBuf, PathBuf, PathBuf),
    ConnectedWorkspace(PathBuf, PathBuf, PathBuf, String, Option<String>),
    ConnectedShell(
        PathBuf,
        PathBuf,
        PathBuf,
        String,
        Option<String>,
        bool,
        Option<(PathBuf, PathBuf)>,
    ),
    ConnectedText(PathBuf, PathBuf, String, Option<String>),
    ConnectedApiKey(PathBuf, PathBuf, String, Option<String>, Option<PathBuf>),
    ConnectedQuota(
        PathBuf,
        PathBuf,
        String,
        Option<String>,
        Option<PathBuf>,
        PathBuf,
        PathBuf,
    ),
}
#[derive(Debug, PartialEq, Eq)]
pub struct Launch {
    pub mode: Mode,
    pub smoke: Option<Duration>,
    pub headless: bool,
    pub expected_route: Option<String>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Run(Launch),
    Help,
    Version,
    InspectConfig(PathBuf, String, Option<String>),
    Accounts(PathBuf),
    Login(PathBuf, Option<String>),
    Logout(PathBuf, String),
    Select(PathBuf, String),
}
pub fn parse(mut args: Vec<String>) -> Result<Command, String> {
    if args == ["--help"] || args == ["-h"] {
        return Ok(Command::Help);
    }
    if args == ["--version"] {
        return Ok(Command::Version);
    }
    match args.as_slice() {
        [flag, path] if flag == "--accounts-native" && !path.starts_with("--") => {
            return Ok(Command::Accounts(path.into()));
        }
        [flag, path, approved, selection, rest @ ..]
            if flag == "--login-native"
                && approved == "--operator-approved-oauth"
                && !path.starts_with("--")
                && ((selection == "--new-account" && rest.is_empty())
                    || (selection == "--account"
                        && rest.len() == 1
                        && !rest[0].starts_with("--")
                        && !rest[0].is_empty())) =>
        {
            return Ok(Command::Login(path.into(), rest.first().cloned()));
        }
        [flag, path, approved, subject]
            if flag == "--select-native"
                && approved == "--operator-approved-oauth"
                && !path.starts_with("--")
                && !subject.starts_with("--")
                && !subject.is_empty() =>
        {
            return Ok(Command::Select(path.into(), subject.clone()));
        }
        [flag, path, approved, subject]
            if flag == "--logout-native"
                && approved == "--operator-approved-oauth"
                && !path.starts_with("--")
                && !subject.starts_with("--")
                && !subject.is_empty() =>
        {
            return Ok(Command::Logout(path.into(), subject.clone()));
        }
        _ => (),
    }
    if let [flag, path, origin, rest @ ..] = args.as_slice()
        && flag == "--inspect-config"
        && rest.len() <= 1
        && !path.starts_with("--")
        && !origin.starts_with("--")
        && rest.iter().all(|s| !s.starts_with("--"))
    {
        return Ok(Command::InspectConfig(
            PathBuf::from(path),
            origin.clone(),
            rest.first().cloned(),
        ));
    }
    let expected_route = if let Some(i) = args.iter().position(|a| a == "--expect-route") {
        let digest = args
            .get(i + 1)
            .filter(|d| {
                d.len() == 64
                    && d.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            .ok_or("invalid prepared route fingerprint")?
            .clone();
        args.drain(i..=i + 1);
        Some(digest)
    } else {
        None
    };
    let headless = if let Some(i) = args.iter().position(|a| a == "--headless-check") {
        args.remove(i);
        true
    } else {
        false
    };
    let smoke = if let Some(i) = args.iter().position(|a| a == "--smoke-exit-ms") {
        let millis = args
            .get(i + 1)
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|m| (1000..=60000).contains(m))
            .ok_or("invalid smoke deadline")?;
        args.drain(i..=i + 1);
        Some(Duration::from_millis(millis))
    } else {
        None
    };
    let p = |x: &str| -> Result<PathBuf, String> {
        if x.is_empty() || x.starts_with("--") {
            Err("expected explicit path".into())
        } else {
            Ok(PathBuf::from(x))
        }
    };
    let mode = match args.as_slice() {
        [] => Mode::Scratch,
        [flag] if flag == "--read-only" => Mode::ReadOnly,
        [flag] if flag == "--demo-quota" => Mode::DemoQuota,
        [flag, path, approved]
            if flag == "--account-manager" && approved == "--operator-approved-oauth" =>
        {
            Mode::AccountManager(p(path)?)
        }
        [flag, path, spec] if flag == "--account-manager-fixture" => {
            Mode::AccountManagerFixture(p(path)?, p(spec)?)
        }
        [flag, path] if flag == "--lab" => Mode::Lab(p(path)?),
        [flag, path] if flag == "--snapshot" => Mode::Snapshot(p(path)?),
        [flag, path, roots @ ..] if flag == "--projects" && !roots.is_empty() => Mode::Projects(
            p(path)?,
            roots.iter().map(|r| p(r)).collect::<Result<Vec<_>, _>>()?,
        ),
        [flag, path] if flag == "--git-workspace" => Mode::GitWorkspace(p(path)?),
        [flag, path, port] if flag == "--agent-fixture" => Mode::Agent(
            p(path)?,
            port.parse::<u16>()
                .ok()
                .filter(|n| *n != 0)
                .ok_or("invalid loopback peer port")?,
        ),
        [flag, path, spec] if flag == "--ws-fixture" => Mode::Ws(p(path)?, p(spec)?),
        [flag, path, auth, spec] if flag == "--quota-fixture" => {
            Mode::Quota(p(path)?, p(auth)?, p(spec)?)
        }
        [flag, state, auth, spec] if flag == "--bound-fixture" => {
            Mode::BoundFixture(p(state)?, p(auth)?, p(spec)?)
        }
        [flag, state, auth, root, spec] if flag == "--bound-workspace-fixture" => {
            Mode::BoundWorkspaceFixture(p(state)?, p(auth)?, p(root)?, p(spec)?)
        }
        [
            flag,
            state,
            auth,
            origin,
            connection,
            live,
            quota,
            exe,
            home,
        ] if flag == "--connected-text"
            && live == "--operator-approved-live"
            && quota == "--operator-approved-quota"
            && !origin.starts_with("--")
            && !connection.starts_with("--")
            && !connection.is_empty() =>
        {
            Mode::ConnectedQuota(
                p(state)?,
                p(auth)?,
                origin.clone(),
                (connection != "-").then(|| connection.clone()),
                None,
                p(exe)?,
                p(home)?,
            )
        }
        [
            flag,
            state,
            auth,
            root,
            origin,
            connection,
            live,
            workspace,
            quota,
            exe,
            home,
        ] if flag == "--connected-workspace"
            && live == "--operator-approved-live"
            && workspace == "--operator-approved-workspace"
            && quota == "--operator-approved-quota"
            && !origin.starts_with("--")
            && !connection.starts_with("--")
            && !connection.is_empty() =>
        {
            Mode::ConnectedQuota(
                p(state)?,
                p(auth)?,
                origin.clone(),
                (connection != "-").then(|| connection.clone()),
                Some(p(root)?),
                p(exe)?,
                p(home)?,
            )
        }
        [
            flag,
            state,
            auth,
            root,
            origin,
            connection,
            approval,
            workspace,
            sandbox,
            rest @ ..,
        ] if matches!(flag.as_str(), "--connected-shell" | "--api-key-shell")
            && approval
                == (if flag == "--api-key-shell" {
                    "--operator-approved-api-key"
                } else {
                    "--operator-approved-live"
                })
            && workspace == "--operator-approved-workspace"
            && sandbox == "--operator-approved-sandbox"
            && !origin.starts_with("--")
            && !connection.starts_with("--")
            && !connection.is_empty() =>
        {
            let quota = match rest {
                [] => None,
                [q, exe, home]
                    if flag == "--connected-shell" && q == "--operator-approved-quota" =>
                {
                    Some((p(exe)?, p(home)?))
                }
                _ => return Err("invalid isolated Bash quota arguments".into()),
            };
            Mode::ConnectedShell(
                p(state)?,
                p(auth)?,
                p(root)?,
                origin.clone(),
                (connection != "-").then(|| connection.clone()),
                flag == "--api-key-shell",
                quota,
            )
        }
        [flag, state, auth, origin, connection, approval]
            if flag == "--api-key-text"
                && approval == "--operator-approved-api-key"
                && !origin.starts_with("--")
                && !connection.starts_with("--")
                && !connection.is_empty() =>
        {
            Mode::ConnectedApiKey(
                p(state)?,
                p(auth)?,
                origin.clone(),
                (connection != "-").then(|| connection.clone()),
                None,
            )
        }
        [
            flag,
            state,
            auth,
            root,
            origin,
            connection,
            approval,
            workspace,
        ] if flag == "--api-key-workspace"
            && approval == "--operator-approved-api-key"
            && workspace == "--operator-approved-workspace"
            && !origin.starts_with("--")
            && !connection.starts_with("--")
            && !connection.is_empty() =>
        {
            Mode::ConnectedApiKey(
                p(state)?,
                p(auth)?,
                origin.clone(),
                (connection != "-").then(|| connection.clone()),
                Some(p(root)?),
            )
        }
        [flag, state, auth, root, origin, connection, live, workspace]
            if flag == "--connected-workspace"
                && live == "--operator-approved-live"
                && workspace == "--operator-approved-workspace"
                && !origin.starts_with("--")
                && !connection.starts_with("--")
                && !connection.is_empty() =>
        {
            Mode::ConnectedWorkspace(
                p(state)?,
                p(auth)?,
                p(root)?,
                origin.clone(),
                (connection != "-").then(|| connection.clone()),
            )
        }
        [flag, state, auth, origin, connection, approval]
            if flag == "--connected-text"
                && approval == "--operator-approved-live"
                && !origin.starts_with("--")
                && !connection.starts_with("--")
                && !connection.is_empty() =>
        {
            Mode::ConnectedText(
                p(state)?,
                p(auth)?,
                origin.clone(),
                (connection != "-").then(|| connection.clone()),
            )
        }
        _ => return Err("invalid or unsupported argument".into()),
    };
    if headless
        && (smoke.is_some()
            || !matches!(
                mode,
                Mode::Scratch
                    | Mode::DemoQuota
                    | Mode::AccountManagerFixture(..)
                    | Mode::BoundFixture(..)
                    | Mode::BoundWorkspaceFixture(..)
            ))
    {
        return Err("headless check accepts only temporary synthetic modes".into());
    }
    if expected_route.is_some()
        && !matches!(
            mode,
            Mode::ConnectedText(..)
                | Mode::ConnectedWorkspace(..)
                | Mode::ConnectedShell(..)
                | Mode::ConnectedApiKey(..)
                | Mode::ConnectedQuota(..)
        )
    {
        return Err(
            "prepared route only applies to an explicitly approved connected launch".into(),
        );
    }
    Ok(Command::Run(Launch {
        expected_route,
        mode,
        smoke,
        headless,
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn cmd(s: &[&str]) -> Result<Command, String> {
        parse(s.iter().map(|x| x.to_string()).collect())
    }
    #[test]
    fn isolated_shell_requires_all_approvals_and_never_uses_headless_fixture() {
        let args = [
            "--connected-shell",
            "/state",
            "/auth",
            "/root",
            "https://api.openai.com",
            "profile",
            "--operator-approved-live",
            "--operator-approved-workspace",
            "--operator-approved-sandbox",
        ];
        assert!(matches!(
            cmd(&args),
            Ok(Command::Run(Launch {
                mode: Mode::ConnectedShell(_, _, _, _, _, false, None),
                ..
            }))
        ));
        for pos in 6..=8 {
            let mut bad = args.to_vec();
            bad.remove(pos);
            assert!(cmd(&bad).is_err());
        }
        let mut headless = args.to_vec();
        headless.push("--headless-check");
        assert!(cmd(&headless).is_err());
        let mut quota = args.to_vec();
        quota.extend(["--operator-approved-quota", "/codex", "/codex-home"]);
        assert!(matches!(
            cmd(&quota),
            Ok(Command::Run(Launch {
                mode: Mode::ConnectedShell(_, _, _, _, _, false, Some(_)),
                ..
            }))
        ));
        quota[0] = "--api-key-shell";
        quota[6] = "--operator-approved-api-key";
        assert!(cmd(&quota).is_err());
    }
    #[test]
    fn manager_launch_is_explicit_with_fixture_only_headless() {
        assert!(matches!(
            cmd(&["--account-manager", "/auth", "--operator-approved-oauth"]),
            Ok(Command::Run(Launch {
                mode: Mode::AccountManager(_),
                ..
            }))
        ));
        assert!(cmd(&["--account-manager", "/auth"]).is_err());
        assert!(
            cmd(&[
                "--account-manager",
                "/auth",
                "--operator-approved-oauth",
                "--headless-check"
            ])
            .is_err()
        );
        assert!(matches!(
            cmd(&[
                "--account-manager-fixture",
                "/auth",
                "/spec",
                "--headless-check"
            ]),
            Ok(Command::Run(Launch {
                mode: Mode::AccountManagerFixture(..),
                headless: true,
                ..
            }))
        ));
    }
    #[test]
    fn native_account_commands_require_explicit_selection_and_approval() {
        assert!(matches!(
            cmd(&["--accounts-native", "/auth"]),
            Ok(Command::Accounts(..))
        ));
        assert!(matches!(
            cmd(&[
                "--login-native",
                "/auth",
                "--operator-approved-oauth",
                "--new-account"
            ]),
            Ok(Command::Login(_, None))
        ));
        assert!(matches!(
            cmd(&[
                "--login-native",
                "/auth",
                "--operator-approved-oauth",
                "--account",
                "alice"
            ]),
            Ok(Command::Login(_, Some(_)))
        ));
        assert!(matches!(
            cmd(&[
                "--logout-native",
                "/auth",
                "--operator-approved-oauth",
                "alice"
            ]),
            Ok(Command::Logout(..))
        ));
        assert!(cmd(&["--login-native", "/auth", "--new-account"]).is_err());
        assert!(
            cmd(&[
                "--login-native",
                "/auth",
                "--operator-approved-oauth",
                "--account"
            ])
            .is_err()
        );
        assert!(
            cmd(&[
                "--login-native",
                "/auth",
                "--operator-approved-oauth",
                "--new-account",
                "--headless-check"
            ])
            .is_err()
        );
    }
    #[test]
    fn quota_is_explicit_and_refuses_headless_or_unapproved_launch() {
        let args = [
            "--connected-text",
            "/state",
            "/auth",
            "https://api.openai.com",
            "-",
            "--operator-approved-live",
            "--operator-approved-quota",
            "/bin/codex",
            "/codex",
        ];
        assert!(matches!(
            cmd(&args),
            Ok(Command::Run(Launch {
                mode: Mode::ConnectedQuota(..),
                ..
            }))
        ));
        let mut headless = args.to_vec();
        headless.push("--headless-check");
        assert!(cmd(&headless).is_err());
        let mut unapproved = args.to_vec();
        unapproved.remove(5);
        assert!(cmd(&unapproved).is_err());
    }
    #[test]
    fn default_is_temporary_not_real_data() {
        assert_eq!(
            cmd(&[]),
            Ok(Command::Run(Launch {
                mode: Mode::Scratch,
                smoke: None,
                headless: false,
                expected_route: None,
            }))
        );
        assert!(matches!(
            cmd(&["--lab", "x"]),
            Ok(Command::Run(Launch {
                mode: Mode::Lab(_),
                ..
            }))
        ));
    }
    #[test]
    fn explicit_modes_are_unambiguous() {
        assert!(matches!(
            cmd(&["--snapshot", "y"]),
            Ok(Command::Run(Launch {
                mode: Mode::Snapshot(_),
                ..
            }))
        ));
        assert!(matches!(
            cmd(&["--quota-fixture", "a", "b", "c"]),
            Ok(Command::Run(Launch {
                mode: Mode::Quota(..),
                ..
            }))
        ));
        assert!(matches!(
            cmd(&["--ws-fixture", "a", "spec.json"]),
            Ok(Command::Run(Launch {
                mode: Mode::Ws(..),
                ..
            }))
        ));
        assert!(matches!(
            cmd(&["--agent-fixture", "a", "1234"]),
            Ok(Command::Run(Launch {
                mode: Mode::Agent(_, 1234),
                ..
            }))
        ));
    }
    #[test]
    fn explicit_projects_requires_lab_and_roots() {
        assert!(
            matches!(cmd(&["--projects","lab","one","two"]),Ok(Command::Run(Launch{mode:Mode::Projects(_,roots),..})) if roots.len()==2)
        );
        assert!(cmd(&["--projects", "lab"]).is_err());
        assert!(cmd(&["--projects", "lab", "--other"]).is_err());
    }
    #[test]
    fn fails_closed_on_real_provider_or_bad_arguments() {
        for args in [
            &["--production"][..],
            &["--lab", "--snapshot"],
            &["--agent-fixture", "a", "0"],
            &["--agent-fixture", "a", "https://example.invalid"],
            &["--quota-fixture", "a", "b"],
            &["--ws-fixture", "a"],
            &["--ws-fixture", "a", "--snapshot"],
            &["--smoke-exit-ms", "-1"],
            &["--read-only", "--lab", "x"],
            &["--help", "--lab", "x"],
        ] {
            assert!(cmd(args).is_err(), "{args:?}");
        }
    }
    #[test]
    fn connected_workspace_needs_both_approvals_and_cannot_be_headless() {
        let args = [
            "--connected-workspace",
            "/state",
            "/auth",
            "/workspace",
            "https://api.openai.com",
            "bob",
            "--operator-approved-live",
            "--operator-approved-workspace",
        ];
        assert!(matches!(
            cmd(&args),
            Ok(Command::Run(Launch {
                mode: Mode::ConnectedWorkspace(..),
                headless: false,
                ..
            }))
        ));
        assert!(cmd(&args[..7]).is_err());
        let mut headless = args.to_vec();
        headless.push("--headless-check");
        assert!(cmd(&headless).is_err());
        assert!(matches!(
            cmd(&[
                "--bound-workspace-fixture",
                "/state",
                "/auth",
                "/workspace",
                "spec.json",
                "--headless-check"
            ]),
            Ok(Command::Run(Launch {
                mode: Mode::BoundWorkspaceFixture(..),
                headless: true,
                ..
            }))
        ));
    }
    #[test]
    fn connected_text_requires_explicit_approval_and_cannot_be_headless() {
        let args = [
            "--connected-text",
            "/state",
            "/auth",
            "https://api.openai.com",
            "bob",
            "--operator-approved-live",
        ];
        assert!(matches!(
            cmd(&args),
            Ok(Command::Run(Launch {
                mode: Mode::ConnectedText(..),
                headless: false,
                ..
            }))
        ));
        assert!(cmd(&args[..5]).is_err());
        let mut headless = args.to_vec();
        headless.push("--headless-check");
        assert!(cmd(&headless).is_err());
        assert!(matches!(
            cmd(&[
                "--bound-fixture",
                "/state",
                "/auth",
                "spec.json",
                "--headless-check"
            ]),
            Ok(Command::Run(Launch {
                mode: Mode::BoundFixture(..),
                headless: true,
                ..
            }))
        ));
    }
    #[test]
    fn api_key_modes_require_separate_approval_and_refuse_headless() {
        let args = [
            "--api-key-workspace",
            "/state",
            "/auth",
            "/workspace",
            "https://api.anthropic.com",
            "profile",
            "--operator-approved-api-key",
            "--operator-approved-workspace",
        ];
        assert!(matches!(
            cmd(&args),
            Ok(Command::Run(Launch {
                mode: Mode::ConnectedApiKey(..),
                headless: false,
                ..
            }))
        ));
        assert!(cmd(&args[..7]).is_err());
        let mut wrong = args;
        wrong[6] = "--operator-approved-live";
        assert!(cmd(&wrong).is_err());
        let mut headless = args.to_vec();
        headless.push("--headless-check");
        assert!(cmd(&headless).is_err());
        let text = [
            "--api-key-text",
            "/state",
            "/auth",
            "https://api.openai.com",
            "-",
            "--operator-approved-api-key",
        ];
        assert!(matches!(
            cmd(&text),
            Ok(Command::Run(Launch {
                mode: Mode::ConnectedApiKey(..),
                headless: false,
                ..
            }))
        ));
        assert!(cmd(&text[..5]).is_err());
    }
    #[test]
    fn smoke_is_bounded_and_separate() {
        assert!(matches!(
            cmd(&["--lab", "x", "--smoke-exit-ms", "2000"]),
            Ok(Command::Run(Launch { smoke: Some(_), .. }))
        ));
        assert!(cmd(&["--smoke-exit-ms", "999"]).is_err());
        assert!(cmd(&["--smoke-exit-ms", "60001"]).is_err());
    }
    #[test]
    fn config_preflight_is_explicit_and_not_a_window_mode() {
        assert!(
            matches!(cmd(&["--inspect-config", "/private", "https://api.openai.com", "bob"]),
            Ok(Command::InspectConfig(_, _, Some(id))) if id == "bob")
        );
        assert!(
            cmd(&[
                "--inspect-config",
                "/private",
                "https://api.openai.com",
                "--headless-check"
            ])
            .is_err()
        );
        assert!(cmd(&["--inspect-config", "/private"]).is_err());
    }
    #[test]
    fn headless_check_cannot_touch_persistent_or_snapshot_dirs() {
        assert!(matches!(
            cmd(&["--demo-quota", "--headless-check"]),
            Ok(Command::Run(Launch {
                mode: Mode::DemoQuota,
                headless: true,
                ..
            }))
        ));
        for args in [
            &["--lab", "data", "--headless-check"][..],
            &["--snapshot", "data", "--headless-check"],
            &["--headless-check", "--smoke-exit-ms", "2000"],
        ] {
            assert!(cmd(args).is_err());
        }
    }
}
