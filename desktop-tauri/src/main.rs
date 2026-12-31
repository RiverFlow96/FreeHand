#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod launch;
use launch::{Command, Mode};
use std::{
    io::{self, Read},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{
    Manager, RunEvent, WebviewUrl, WebviewWindowBuilder,
    webview::{NewWindowResponse, PageLoadEvent, PermissionResponse},
};
use tempfile::TempDir;

/// Owns the backend and isolated browser profile until the actual app exits.
struct Runtime {
    server: Mutex<Option<freehand_native::NativeServer>>,
    _session_tmp: Option<TempDir>,
    _webview_tmp: TempDir,
    account_manager: Mutex<Option<(freehand_native::NativeServer, TempDir)>>,
    account_context: Option<freehand_native::accounts::oauth::manager::LaunchContext>,
}
impl Runtime {
    fn close_accounts(&self) {
        if let Ok(mut manager) = self.account_manager.lock() {
            manager.take();
        }
    }
    fn stop(&self) {
        self.close_accounts();
        if let Ok(mut server) = self.server.lock() {
            server.take();
        }
    }
}
fn account_context(
    mode: &Mode,
) -> Option<freehand_native::accounts::oauth::manager::LaunchContext> {
    use freehand_native::accounts::oauth::manager::LaunchContext;
    let (state, auth, origin, workspace, api_key, quota, shell) = match mode {
        Mode::ConnectedText(s, a, o, _) => (s, a, o, None, false, None, false),
        Mode::ConnectedWorkspace(s, a, w, o, _) => (s, a, o, Some(w.clone()), false, None, false),
        Mode::ConnectedApiKey(s, a, o, _, w) => (s, a, o, w.clone(), true, None, false),
        Mode::ConnectedQuota(s, a, o, _, w, e, h) => (
            s,
            a,
            o,
            w.clone(),
            false,
            Some((e.clone(), h.clone())),
            false,
        ),
        Mode::ConnectedShell(s, a, w, o, _, k, q) => {
            (s, a, o, Some(w.clone()), *k, q.clone(), true)
        }
        _ => return None,
    };
    Some(LaunchContext {
        executable: std::env::current_exe().ok()?,
        state: state.clone(),
        auth: auth.clone(),
        origin: origin.clone(),
        workspace,
        api_key,
        shell,
        quota,
    })
}
fn open_account_window(app: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(window) = app.get_webview_window("connected-accounts") {
        window.set_focus()?;
        return Ok(());
    }
    let runtime = app.state::<Runtime>();
    let context = runtime
        .account_context
        .clone()
        .ok_or_else(|| io::Error::other("Connected account manager unavailable"))?;
    let mut manager = runtime
        .account_manager
        .lock()
        .map_err(|_| io::Error::other("Account window unavailable"))?;
    if manager.is_some() {
        return Err(io::Error::other("Wait for the previous account window to close").into());
    }
    let server = runtime
        .server
        .lock()
        .map_err(|_| io::Error::other("Agent unavailable"))?;
    let source = server
        .as_ref()
        .ok_or_else(|| io::Error::other("Agent unavailable"))?;
    let account_server = tauri::async_runtime::block_on(source.open_connected_accounts(context))?;
    drop(server);
    let address: tauri::Url = account_server.address.parse()?;
    let origin = address.origin();
    let profile = private_temp("freehand-connected-accounts-")?;
    let window =
        WebviewWindowBuilder::new(app, "connected-accounts", WebviewUrl::External(address))
            .title("Threadcrest — Accounts and next connection")
            .inner_size(800.0, 760.0)
            .min_inner_size(460.0, 500.0)
            .data_directory(profile.path().to_path_buf())
            .devtools(false)
            .on_navigation(move |url| {
                url.origin() == origin && url.username().is_empty() && url.password().is_none()
            })
            .on_new_window(|_, _| NewWindowResponse::Deny)
            .on_permission_request(|_, _| PermissionResponse::Deny)
            .build()?;
    *manager = Some((account_server, profile));
    window.set_focus()?;
    Ok(())
}
fn private_temp(prefix: &str) -> io::Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir()
}
fn ensure_private_lab(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) => {
            if !m.is_dir() || m.file_type().is_symlink() {
                return Err(io::Error::other("lab path must be an actual directory"));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if m.permissions().mode() & 0o077 != 0 {
                    return Err(io::Error::other(
                        "existing lab directory must be private (chmod 700, or choose a new path)",
                    ));
                }
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
fn fixture_spec(path: &Path) -> io::Result<serde_json::Value> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > 65536 {
        return Err(io::Error::other(
            "quota fixture must be a regular JSON file up to 64 KiB",
        ));
    }
    let mut raw = Vec::new();
    std::fs::File::open(path)?
        .take(65537)
        .read_to_end(&mut raw)?;
    if raw.len() > 65536 {
        return Err(io::Error::other("fixture JSON too large"));
    }
    serde_json::from_slice(&raw).map_err(io::Error::other)
}
async fn start_expected(
    mode: Mode,
    expected: Option<String>,
) -> io::Result<(freehand_native::NativeServer, Option<TempDir>)> {
    let Some(expected) = expected else {
        return start(mode).await;
    };
    if let Mode::ConnectedShell(s, a, w, o, c, k, q) = mode {
        return Ok((
            freehand_native::start_connected_shell(
                s,
                a,
                o,
                c,
                w,
                k,
                true,
                true,
                Some(expected),
                q.map(|(e, h)| freehand_native::quota::ApprovedQuota::new(e, h))
                    .transpose()
                    .map_err(io::Error::other)?,
            )
            .await?,
            None,
        ));
    }
    let (state, auth, origin, connection, workspace, api_key, quota) = match mode {
        Mode::ConnectedText(s, a, o, c) => (s, a, o, c, None, false, None),
        Mode::ConnectedWorkspace(s, a, w, o, c) => (s, a, o, c, Some(w), false, None),
        Mode::ConnectedApiKey(s, a, o, c, w) => (s, a, o, c, w, true, None),
        Mode::ConnectedQuota(s, a, o, c, w, e, h) => (
            s,
            a,
            o,
            c,
            w,
            false,
            Some(freehand_native::quota::ApprovedQuota::new(e, h).map_err(io::Error::other)?),
        ),
        _ => return Err(io::Error::other("Prepared route requires connected mode")),
    };
    Ok((
        freehand_native::start_connected_checked(
            state, auth, origin, connection, workspace, true, api_key, quota, expected,
        )
        .await?,
        None,
    ))
}
async fn start(mode: Mode) -> io::Result<(freehand_native::NativeServer, Option<TempDir>)> {
    match mode {
        Mode::Scratch => {
            let dir = private_temp("freehand-tauri-lab-")?;
            let server = freehand_native::start_lab(dir.path().to_path_buf()).await?;
            Ok((server, Some(dir)))
        }
        Mode::DemoQuota => {
            let root = private_temp("freehand-tauri-quota-demo-")?;
            let auth = root.path().join("auth");
            std::fs::create_dir(&auth)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&auth, std::fs::Permissions::from_mode(0o700))?;
            }
            freehand_native::accounts::AuthLab::initialize(&auth,serde_json::json!({"active":"demo","accounts":{"demo":{"email":"demo@example.invalid","client_id":"fixture-demo-client","refresh_token":"fixture-demo-refresh","access_token":"fixture-demo-access","plan_usage":true}}})).map_err(io::Error::other)?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let spec = serde_json::json!({"identity":{"result":{"account":{"type":"chatgpt","email":"demo@example.invalid"}}},"limits":{"result":{"rateLimits":{"planType":"plus","primary":{"usedPercent":4,"windowDurationMins":300,"resetsAt":now+7200},"secondary":{"usedPercent":41,"windowDurationMins":10080,"resetsAt":now+400000}}}}});
            let server = freehand_native::start_lab_quota(
                root.path().join("sessions-lab"),
                auth,
                spec,
                Duration::from_secs(5),
            )
            .await?;
            Ok((server, Some(root)))
        }
        Mode::AccountManager(path) => Ok((
            freehand_native::accounts::oauth::manager::live(&path, true).await?,
            None,
        )),
        Mode::AccountManagerFixture(path, spec) => Ok((
            freehand_native::accounts::oauth::manager::fixture(&path, fixture_spec(&spec)?).await?,
            None,
        )),
        Mode::Lab(dir) => {
            ensure_private_lab(&dir)?;
            Ok((freehand_native::start_lab(dir).await?, None))
        }
        Mode::Snapshot(dir) => Ok((freehand_native::start_sessions(dir).await?, None)),
        Mode::ReadOnly => Ok((freehand_native::start_fixture().await?, None)),
        Mode::Projects(dir, roots) => {
            ensure_private_lab(&dir)?;
            Ok((freehand_native::start_lab_projects(dir, roots).await?, None))
        }
        Mode::GitWorkspace(root) => {
            let lab = private_temp("freehand-tauri-git-lab-")?;
            let server = freehand_native::start_lab_git(lab.path().to_path_buf(), root).await?;
            Ok((server, Some(lab)))
        }
        Mode::Agent(dir, port) => {
            ensure_private_lab(&dir)?;
            Ok((freehand_native::start_lab_agent(dir, port).await?, None))
        }
        Mode::Ws(dir, spec) => {
            ensure_private_lab(&dir)?;
            Ok((
                freehand_native::start_lab_ws(dir, fixture_spec(&spec)?).await?,
                None,
            ))
        }
        Mode::BoundFixture(state, auth, spec) => Ok((
            freehand_native::start_bound_fixture(state, auth, fixture_spec(&spec)?).await?,
            None,
        )),
        Mode::BoundWorkspaceFixture(state, auth, root, spec) => Ok((
            freehand_native::start_bound_workspace_fixture(state, auth, root, fixture_spec(&spec)?)
                .await?,
            None,
        )),
        Mode::ConnectedShell(state, auth, root, origin, connection, api_key, q) => Ok((
            freehand_native::start_connected_shell(
                state,
                auth,
                origin,
                connection,
                root,
                api_key,
                true,
                true,
                None,
                q.map(|(e, h)| freehand_native::quota::ApprovedQuota::new(e, h))
                    .transpose()
                    .map_err(io::Error::other)?,
            )
            .await?,
            None,
        )),
        Mode::ConnectedWorkspace(state, auth, root, origin, connection) => Ok((
            freehand_native::start_connected_workspace(state, auth, origin, connection, root, true)
                .await?,
            None,
        )),
        Mode::ConnectedText(state, auth, origin, connection) => Ok((
            freehand_native::start_connected_text(state, auth, origin, connection, true).await?,
            None,
        )),
        Mode::ConnectedApiKey(state, auth, origin, connection, root) => Ok((
            freehand_native::start_connected_api_key(state, auth, origin, connection, root, true)
                .await?,
            None,
        )),
        Mode::ConnectedQuota(state, auth, origin, connection, root, exe, home) => {
            let quota =
                freehand_native::quota::ApprovedQuota::new(exe, home).map_err(io::Error::other)?;
            Ok((
                freehand_native::start_connected_with_quota(
                    state, auth, origin, connection, root, true, quota,
                )
                .await?,
                None,
            ))
        }
        Mode::Quota(dir, auth, spec) => {
            ensure_private_lab(&dir)?;
            Ok((
                freehand_native::start_lab_quota(
                    dir,
                    auth,
                    fixture_spec(&spec)?,
                    Duration::from_secs(5),
                )
                .await?,
                None,
            ))
        }
    }
}
// A bounded local HTTP check of the exact server opened by the desktop.
fn request_json(
    server: &freehand_native::NativeServer,
    path: &str,
    body: Option<serde_json::Value>,
) -> io::Result<serde_json::Value> {
    use std::{io::Write, net::TcpStream};
    let address: tauri::Url = server.address.parse().map_err(io::Error::other)?;
    if address.host_str() != Some("127.0.0.1") || address.scheme() != "http" {
        return Err(io::Error::other("unexpected preview server"));
    }
    let host = format!(
        "127.0.0.1:{}",
        address
            .port()
            .ok_or_else(|| io::Error::other("missing preview port"))?
    );
    let token = address
        .query_pairs()
        .find(|(k, _)| k == "token")
        .ok_or_else(|| io::Error::other("missing preview ticket"))?
        .1;
    let mut conn = TcpStream::connect(&host)?;
    conn.set_read_timeout(Some(Duration::from_secs(6)))?;
    conn.set_write_timeout(Some(Duration::from_secs(6)))?;
    let data = body
        .as_ref()
        .map(serde_json::Value::to_string)
        .unwrap_or_default();
    let method = if body.is_some() { "POST" } else { "GET" };
    write!(
        conn,
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\nOrigin: http://{host}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{data}",
        data.len()
    )?;
    let mut raw = Vec::new();
    conn.take(1_000_001).read_to_end(&mut raw)?;
    if raw.len() > 1_000_000 {
        return Err(io::Error::other("preview response too large"));
    }
    let response = std::str::from_utf8(&raw).map_err(io::Error::other)?;
    if !response.starts_with("HTTP/1.1 200") {
        return Err(io::Error::other("preview request failed"));
    }
    let body = response
        .split_once("\r\n\r\n")
        .ok_or_else(|| io::Error::other("missing preview response"))?
        .1;
    serde_json::from_str(body).map_err(io::Error::other)
}
fn headless_check(mode: Mode) -> io::Result<()> {
    let manager = matches!(mode, Mode::AccountManagerFixture(..));
    let demo = matches!(mode, Mode::DemoQuota);
    let bound = matches!(
        mode,
        Mode::BoundFixture(..) | Mode::BoundWorkspaceFixture(..)
    );
    let workspace = matches!(mode, Mode::BoundWorkspaceFixture(..));
    let (server, _dir) = tauri::async_runtime::block_on(start(mode))?;
    if manager {
        let data = request_json(&server, "/api/accounts", None)?;
        if data["mode"] != "synthetic"
            || data["operation"]["status"] != "idle"
            || !data["accounts"].is_array()
        {
            return Err(io::Error::other("synthetic account manager state invalid"));
        }
        println!(
            "Headless native account manager check passed: synthetic store, no sign-in or provider."
        );
        return Ok(());
    }
    let state = request_json(&server, "/api/state", None)?;
    if state["model"] != "offline-fixture" || state["ready"] != true {
        return Err(io::Error::other("unexpected preview state"));
    }
    if demo {
        let limits = request_json(&server, "/api/workbench/limits", None)?;
        let r = &limits["items"][0];
        if r["state"] != "ok"
            || r["fixture"] != true
            || r["windows"][0]["minutes"] != 300
            || r["windows"][1]["minutes"] != 10080
        {
            return Err(io::Error::other("synthetic quota check failed"));
        }
        println!(
            "Headless Workbench check passed: synthetic 5h and 7d limits; no GUI or real account."
        );
    } else {
        let id = request_json(&server, "/api/sessions", Some(serde_json::json!({})))?["id"]
            .as_str()
            .ok_or_else(|| io::Error::other("preview session missing"))?
            .to_owned();
        request_json(
            &server,
            &format!("/api/sessions/{id}/message"),
            Some(serde_json::json!({"text":"offline desktop check","mode":"steer"})),
        )?;
        let mut page = request_json(&server, &format!("/api/sessions/{id}"), None)?;
        if bound {
            if state["native_bound_mode"] != "fixture" {
                return Err(io::Error::other("unexpected bound mode"));
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(8);
            while page["state"]["busy"] == true && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(25));
                page = request_json(&server, &format!("/api/sessions/{id}"), None)?;
            }
            if page["state"]["busy"] == true
                || (workspace
                    && !page["history"]
                        .as_array()
                        .is_some_and(|entries| entries.iter().any(|e| e["type"] == "tool")))
                || !page["history"]
                    .as_array()
                    .is_some_and(|entries| entries.iter().any(|e| e["type"] == "assistant"))
            {
                return Err(io::Error::other(
                    "synthetic bound provider response missing",
                ));
            }
        }
        if !page["history"]
            .to_string()
            .contains("offline desktop check")
        {
            return Err(io::Error::other("offline conversation not found"));
        }
        if bound {
            println!(
                "Headless Workbench check passed: bound synthetic TLS agent; no GUI or real account."
            );
        } else {
            println!(
                "Headless Workbench check passed: offline session and composer; no GUI or provider."
            );
        }
    }
    drop(server);
    drop(_dir);
    Ok(())
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    // The same executable supplies the bounded synthetic app-server peer.
    // Handle child mode before any GUI/runtime initialization.
    if let [arg, rest @ ..] = args.as_slice()
        && arg == "__native-sandbox-child"
    {
        freehand_native::sandbox::child(rest)?;
        return Ok(());
    }
    if args.as_slice() == ["--sandbox-check", "--operator-approved-sandbox"] {
        println!(
            "{}",
            tauri::async_runtime::block_on(freehand_native::sandbox::check())?
        );
        return Ok(());
    }
    if args.as_slice() == ["__quota-fixture-child"] {
        freehand_native::quota::fixture_child()?;
        return Ok(());
    }
    let launch = match launch::parse(args).map_err(io::Error::other)? {
        Command::Help => {
            println!("{}", launch::HELP);
            return Ok(());
        }
        Command::Version => {
            println!("Threadcrest Rust preview {}", freehand_native::version());
            return Ok(());
        }
        Command::InspectConfig(path, origin, connection) => {
            let selection = connection
                .map(|s| serde_json::json!({"connection_id":s}))
                .unwrap_or(serde_json::json!({}));
            let result = freehand_native::legacy_store::inspect(&path, &selection, &origin)
                .map_err(io::Error::other)?;
            println!("{result}");
            return Ok(());
        }
        Command::Accounts(path) => {
            let result =
                freehand_native::accounts::oauth::account_list(&path).map_err(io::Error::other)?;
            println!("{result}");
            return Ok(());
        }
        Command::Login(path, subject) => {
            eprintln!("Continue with ChatGPT in your system browser (Ctrl+C to cancel).");
            let result = tauri::async_runtime::block_on(
                freehand_native::accounts::oauth::login_interactive(&path, subject, true),
            )
            .map_err(io::Error::other)?;
            println!("{result}");
            return Ok(());
        }
        Command::Select(path, subject) => {
            let result = tauri::async_runtime::block_on(
                freehand_native::accounts::oauth::select_account(&path, &subject, true),
            )
            .map_err(io::Error::other)?;
            println!("{result}");
            return Ok(());
        }
        Command::Logout(path, subject) => {
            let result = tauri::async_runtime::block_on(
                freehand_native::accounts::oauth::logout_interactive(&path, &subject, true),
            )
            .map_err(io::Error::other)?;
            println!("{result}");
            return Ok(());
        }
        Command::Run(l) => l,
    };
    if launch.headless {
        headless_check(launch.mode)?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    if ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .all(|key| std::env::var_os(key).is_none_or(|v| v.is_empty()))
    {
        return Err(io::Error::other(
            "No graphical display is available. Launch from the desktop, or use --headless-check.",
        )
        .into());
    }
    let account_manager = matches!(
        &launch.mode,
        Mode::AccountManager(..) | Mode::AccountManagerFixture(..)
    );
    let smoke = launch.smoke;
    let next_connection = account_context(&launch.mode);
    let app = tauri::Builder::default()
        .on_menu_event(|app, event| {
            if event.id() == "connected-accounts"
                && let Err(e) = open_account_window(app)
            {
                // Never render raw provider/auth errors or prompt text.
                eprintln!("Account manager unavailable: {e}");
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.set_title(
                        "Threadcrest — Finish active tasks or close the existing account manager",
                    );
                }
            }
        })
        .setup(move |app| {
            if next_connection.is_some() {
                use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
                let accounts = MenuItemBuilder::with_id(
                    "connected-accounts",
                    "Manage accounts and next connection…",
                )
                .accelerator("Ctrl+Shift+A")
                .build(app)?;
                let submenu = SubmenuBuilder::new(app, "Connections")
                    .item(&accounts)
                    .build()?;
                app.set_menu(MenuBuilder::new(app).item(&submenu).build()?)?;
            }
            let (server, session_tmp) =
                tauri::async_runtime::block_on(start_expected(launch.mode, launch.expected_route))?;
            let address: tauri::Url = server.address.parse()?;
            let origin = address.origin();
            let page_origin = origin.clone();
            let loaded = Arc::new(AtomicBool::new(false));
            let page_loaded = loaded.clone();
            let webview_tmp = private_temp("freehand-tauri-profile-")?;
            let profile = webview_tmp.path().to_path_buf();
            app.manage(Runtime {
                server: Mutex::new(Some(server)),
                _session_tmp: session_tmp,
                _webview_tmp: webview_tmp,
                account_manager: Mutex::new(None),
                account_context: next_connection,
            });
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(address))
                .title(if account_manager {
                    "Threadcrest — ChatGPT accounts"
                } else if app.state::<Runtime>().account_context.is_some() {
                    "Threadcrest — Connected Rust preview"
                } else {
                    "Threadcrest — Rust preview (offline)"
                })
                .inner_size(1280.0, 800.0)
                .min_inner_size(640.0, 480.0)
                .data_directory(profile)
                .devtools(false)
                .on_navigation(move |url| {
                    url.origin() == origin && url.username().is_empty() && url.password().is_none()
                })
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .on_permission_request(|_, _| PermissionResponse::Deny)
                .on_page_load(move |_window, payload| {
                    if smoke.is_some()
                        && payload.event() == PageLoadEvent::Finished
                        && payload.url().origin() == page_origin
                        && payload.url().path() == "/"
                    {
                        page_loaded.store(true, Ordering::Release);
                        println!("Threadcrest preview page loaded");
                    }
                })
                .build()?;
            if let Some(delay) = smoke {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(delay);
                    handle.exit(if loaded.load(Ordering::Acquire) { 0 } else { 2 });
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!())?;
    app.run(|handle, event| {
        if matches!(&event, RunEvent::WindowEvent {label,event:tauri::WindowEvent::Destroyed,..} if label=="connected-accounts")
            && let Some(runtime)=handle.try_state::<Runtime>()
        {
            runtime.close_accounts();
            if let Some(main)=handle.get_webview_window("main") {
                let _=main.set_title("Threadcrest — Connected Rust preview");
            }
        }

        if matches!(event, RunEvent::Exit)
            && let Some(runtime) = handle.try_state::<Runtime>()
        {
            runtime.stop();
        }
    });
    Ok(())
}
fn main() {
    if let Err(err) = run() {
        eprintln!("Threadcrest Rust preview could not start: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Real HTTP to the started native server; independent of the GUI display.
    fn request(
        server: &freehand_native::NativeServer,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> serde_json::Value {
        request_json(server, path, body).unwrap()
    }
    #[cfg(unix)]
    #[test]
    fn connected_manager_pauses_actor_and_prepares_checked_new_profile() {
        use serde_json::json;
        use std::os::unix::fs::PermissionsExt;
        let auth = private_temp("freehand-accounts-auth-").unwrap();
        let state = private_temp("freehand-accounts-state-").unwrap();
        let next = private_temp("freehand-accounts-next-").unwrap();
        let put = |name: &str, data: serde_json::Value| {
            let p = auth.path().join(name);
            std::fs::write(&p, data.to_string()).unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
        };
        let record = |email: &str, k: &str| json!({"email":email,"refresh_token":format!("not-a-real-token-{k}"),"plan_usage":true});
        put(
            "auth.json",
            json!({"active":"bob","accounts":{"alice":record("alice@example.invalid","a"),"bob":record("bob@example.invalid","b")}}),
        );
        let profile = |subject: &str| json!({"provider":"openai-responses","auth":"chatgpt","chatgpt_account":subject,"model":"gpt-6.3-astra"});
        let cfg = |alice: &str| {
            json!({"provider":"openai-responses","auth":"chatgpt","chatgpt_account":"bob","model":"gpt-6.3-astra",
            "active_connection":"bob-profile","connections":{"bob-profile":{"name":"Bob","config":profile("bob")},"alice-profile":{"name":"Alice","config":profile(alice)}}})
        };
        put("config.json", cfg("alice"));
        let mode = Mode::ConnectedText(
            state.path().into(),
            auth.path().into(),
            "https://api.openai.com".into(),
            Some("bob-profile".into()),
        );
        let ctx = account_context(&mode).unwrap();
        let (server, _) = tauri::async_runtime::block_on(start(mode)).unwrap();
        let id = request(&server, "/api/sessions", Some(json!({})))["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let manager =
            tauri::async_runtime::block_on(server.open_connected_accounts(ctx.clone())).unwrap();
        assert!(tauri::async_runtime::block_on(server.open_connected_accounts(ctx)).is_err());
        assert_eq!(
            request(&server, "/api/state", None)["native_accounts_paused"],
            true
        );
        assert!(request_json(&server, "/api/sessions", Some(json!({}))).is_err());
        assert!(
            request_json(
                &server,
                &format!("/api/sessions/{id}/message"),
                Some(json!({"text":"must not run"}))
            )
            .is_err()
        );
        let info = request(&manager, "/api/accounts", None);
        assert_eq!(info["connected"]["current"]["route"]["account"], "bob");
        assert!(!info.to_string().contains("not-a-real-token"));
        request(
            &manager,
            "/api/accounts/action",
            Some(json!({"action":"select","subject":"alice"})),
        );
        for _ in 0..100 {
            if request(&manager, "/api/accounts", None)["operation"]["status"] == "done" {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(request(&manager, "/api/accounts", None)["active"], "alice");
        assert_eq!(
            request(&server, "/api/state", None)["chatgpt_account"],
            "bob"
        );
        let wrong = json!({"profile":"alice-profile","state":state.path()});
        assert!(request_json(&manager, "/api/accounts/prepare", Some(wrong)).is_err());
        let plan = request(
            &manager,
            "/api/accounts/prepare",
            Some(json!({"profile":"alice-profile","state":next.path()})),
        );
        assert_eq!(plan["route"]["route"]["account"], "alice");
        assert!(!plan.to_string().contains("not-a-real-token"));
        assert_eq!(std::fs::read_dir(next.path()).unwrap().count(), 0);
        let args = plan["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .skip(1)
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        let Command::Run(prepared) = launch::parse(args).unwrap() else {
            panic!("invalid prepared command")
        };
        assert!(prepared.expected_route.is_some());
        drop(manager);
        for _ in 0..100 {
            if request(&server, "/api/state", None)["native_accounts_paused"] == false {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            request(&server, "/api/state", None)["native_accounts_paused"],
            false
        );
        put("config.json", cfg("bob"));
        assert!(
            tauri::async_runtime::block_on(start_expected(prepared.mode, prepared.expected_route))
                .is_err()
        );
        assert_eq!(std::fs::read_dir(next.path()).unwrap().count(), 0);
        put("config.json", cfg("alice"));
        let args = plan["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .skip(1)
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        let Command::Run(prepared) = launch::parse(args).unwrap() else {
            panic!("invalid prepared command")
        };
        let (another, _) =
            tauri::async_runtime::block_on(start_expected(prepared.mode, prepared.expected_route))
                .unwrap();
        assert_eq!(
            request(&another, "/api/state", None)["chatgpt_account"],
            "alice"
        );
        assert_eq!(
            request(&server, "/api/state", None)["chatgpt_account"],
            "bob"
        );
        assert_eq!(
            request(&server, &format!("/api/sessions/{id}"), None)["state"]["chatgpt_account"],
            "bob"
        );
        assert!(state.path().join("sessions").join(id).is_dir());
    }
    #[test]
    fn temporary_desktop_launch_has_writable_offline_composer() {
        let (server, tmp) = tauri::async_runtime::block_on(start(Mode::Scratch)).unwrap();
        let root = tmp.unwrap();
        ensure_private_lab(root.path()).unwrap();
        let state = request(&server, "/api/state", None);
        assert_eq!(state["ready"], true);
        assert_eq!(state["model"], "offline-fixture");
        let id = request(
            &server,
            "/api/sessions",
            Some(serde_json::json!({"no_project":true})),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        request(
            &server,
            &format!("/api/sessions/{id}/message"),
            Some(serde_json::json!({"text":"tauri offline check","mode":"steer"})),
        );
        let page = request(&server, &format!("/api/sessions/{id}?history=recent"), None);
        assert!(page["history"].to_string().contains("tauri offline check"));
        assert!(root.path().join("native-lab.lock").is_file());
        drop(server);
    }
    #[test]
    fn native_projects_launch_binds_two_projects_without_editing() {
        let root = private_temp("freehand-tauri-project-lab-").unwrap();
        let a = private_temp("freehand-tauri-project-a-").unwrap();
        let b = private_temp("freehand-tauri-project-b-").unwrap();
        let (server, tmp) = tauri::async_runtime::block_on(start(Mode::Projects(
            root.path().into(),
            vec![a.path().into(), b.path().into()],
        )))
        .unwrap();
        assert!(tmp.is_none());
        assert_eq!(
            request(&server, "/api/projects", None)["items"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let id = request(
            &server,
            "/api/sessions",
            Some(serde_json::json!({"cwd":a.path()})),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        request(
            &server,
            &format!("/api/sessions/{id}/title"),
            Some(serde_json::json!({"title":"Project preview"})),
        );
        let page = request(&server, &format!("/api/sessions/{id}"), None);
        assert_eq!(page["state"]["cwd"], serde_json::json!(a.path()));
        assert_eq!(page["state"]["title"], "Project preview");
        assert_eq!(std::fs::read_dir(a.path()).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(b.path()).unwrap().count(), 0);
    }
    #[test]
    fn project_preview_settings_and_model_choices_use_no_provider() {
        let lab = private_temp("freehand-tauri-settings-").unwrap();
        let root = private_temp("freehand-tauri-project-").unwrap();
        let (server, _) = tauri::async_runtime::block_on(start(Mode::Projects(
            lab.path().into(),
            vec![root.path().into()],
        )))
        .unwrap();
        request(
            &server,
            "/api/settings",
            Some(serde_json::json!({"key":"web_theme","value":"light"})),
        );
        assert_eq!(request(&server, "/api/state", None)["theme"], "light");
        let id = request(
            &server,
            "/api/sessions",
            Some(serde_json::json!({"cwd":root.path()})),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let result = request(
            &server,
            &format!("/api/sessions/{id}/config"),
            Some(serde_json::json!({"key":"model","value":"gpt-5-pro"})),
        );
        assert_eq!(result["state"]["model"], "gpt-5-pro");
        assert_eq!(result["state"]["reasoning_effort"], "high");
        assert_eq!(result["state"]["model_calls"], 0);
        assert!(
            result["state"]["service"]
                .as_str()
                .unwrap()
                .starts_with("TEST")
        );
    }
    #[test]
    fn project_files_and_picture_attachments_work_through_desktop_server() {
        let lab = private_temp("freehand-tauri-files-").unwrap();
        let root = private_temp("freehand-tauri-project-").unwrap();
        std::fs::write(root.path().join("README.md"), "offline file").unwrap();
        let (server, _) = tauri::async_runtime::block_on(start(Mode::Projects(
            lab.path().into(),
            vec![root.path().into()],
        )))
        .unwrap();
        let id = request(
            &server,
            "/api/sessions",
            Some(serde_json::json!({"cwd":root.path()})),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let files = request(
            &server,
            &format!("/api/workbench/files?session={id}&root=work&path=."),
            None,
        );
        assert_eq!(files["items"][0]["name"], "README.md");
        assert_eq!(files["read_only"], true);
        let preview = request(
            &server,
            &format!("/api/sessions/{id}/file-preview?path=README.md"),
            None,
        );
        assert_eq!(preview["text"], "offline file");
        request(
            &server,
            &format!("/api/sessions/{id}/message"),
            Some(
                serde_json::json!({"text":"attached","images":[{"data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwAB/YP9WAAAAABJRU5ErkJggg=="}]}),
            ),
        );
        let page = request(&server, &format!("/api/sessions/{id}?history=recent"), None);
        assert!(page["history"].to_string().contains("0001.png"));
        assert_eq!(page["state"]["model_calls"], 0);
        assert_eq!(
            std::fs::read(root.path().join("README.md")).unwrap(),
            b"offline file"
        );
    }
    #[test]
    fn persistent_desktop_mode_reopens_conversation() {
        let root = private_temp("freehand-tauri-test-").unwrap();
        let (server, tmp) =
            tauri::async_runtime::block_on(start(Mode::Lab(root.path().into()))).unwrap();
        assert!(tmp.is_none());
        let id = request(&server, "/api/sessions", Some(serde_json::json!({})))["id"]
            .as_str()
            .unwrap()
            .to_owned();
        drop(server);
        let mut next = None;
        for _ in 0..30 {
            match tauri::async_runtime::block_on(start(Mode::Lab(root.path().into()))) {
                Ok((s, _)) => {
                    next = Some(s);
                    break;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        let reopened = next.expect("desktop session lab did not close and reopen");
        assert_eq!(
            request(&reopened, &format!("/api/sessions/{id}"), None)["state"]["id"],
            id
        );
    }
    #[cfg(unix)]
    #[test]
    fn persistent_mode_rejects_symlink_and_shared_root() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = private_temp("freehand-tauri-test-").unwrap();
        let shared = root.path().join("shared");
        std::fs::create_dir(&shared).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(ensure_private_lab(&shared).is_err());
        let alias = root.path().join("alias");
        symlink(root.path(), &alias).unwrap();
        assert!(ensure_private_lab(&alias).is_err());
        assert!(ensure_private_lab(&root.path().join("new-dir")).is_ok());
    }
    #[test]
    fn explicit_quota_mode_announces_fixture_without_real_login() {
        let lab = private_temp("freehand-tauri-test-").unwrap();
        let auth = private_temp("freehand-tauri-test-").unwrap();
        let _auth=freehand_native::accounts::AuthLab::initialize(auth.path(),serde_json::json!({"active":"alice","accounts":{"alice":{"email":"alice@example.invalid","client_id":"fixture-client","refresh_token":"fixture-refresh","access_token":"fixture-access","plan_usage":true}}})).unwrap();
        let spec = auth.path().join("fixture.json");
        std::fs::write(&spec,serde_json::json!({"identity":{"result":{"account":{"email":"alice@example.invalid"}}},"limits":{"result":{"rateLimits":{"primary":{"usedPercent":4,"windowDurationMins":300}}}}}).to_string()).unwrap();
        let (server, _) = tauri::async_runtime::block_on(start(Mode::Quota(
            lab.path().into(),
            auth.path().into(),
            spec,
        )))
        .unwrap();
        let state = request(&server, "/api/state", None);
        assert_eq!(state["service"], freehand_native::quota::SERVICE);
        assert_eq!(state["chatgpt_account"], "alice");
    }
}
