//! HTTP adapter for the explicitly writable offline laboratory.
use super::*;
use axum::body::to_bytes;
const MAX_BODY: usize = 1_000_000;
const MAX_UI_BODY: usize = 16_000_000;
type Shared = Arc<std::sync::Mutex<lab::Lab>>;
async fn run<T: Send + 'static>(
    lab: Shared,
    f: impl FnOnce(&mut lab::Lab) -> io::Result<T> + Send + 'static,
) -> Result<T, Response> {
    match tokio::task::spawn_blocking(move || {
        f(&mut *lab
            .lock()
            .map_err(|_| io::Error::other("lab lock poisoned"))?)
    })
    .await
    {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) if e.kind() == io::ErrorKind::WouldBlock => Err(error(
            StatusCode::CONFLICT,
            if e.to_string() == "Close account manager first" {
                "Close the account manager before starting another task."
            } else {
                "Another process holds the session lock."
            },
            "refused",
        )),
        Ok(Err(e)) if e.kind() == io::ErrorKind::PermissionDenied => Err(error(
            StatusCode::FORBIDDEN,
            "Project is not approved or its identity changed.",
            "project_forbidden",
        )),
        Ok(Err(e)) if e.kind() == io::ErrorKind::FileTooLarge => Err(error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "File exceeds the preview size limit.",
            "file_too_large",
        )),
        Ok(Err(e))
            if e.kind() == io::ErrorKind::Unsupported
                && e.to_string() == crate::files::PREVIEW_UNAVAILABLE =>
        {
            Err(error(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                crate::files::PREVIEW_UNAVAILABLE,
                "preview_unavailable",
            ))
        }
        Ok(Err(e)) => Err(snapshot_error(e)),
        Err(_) => Err(error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Lab operation failed.",
            "error",
        )),
    }
}
macro_rules! result {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => return e,
        }
    };
}
async fn ws_actor(
    lab: Shared,
    id: String,
    ws: Arc<WsFixture>,
    mut start: lab::WsStart,
    mut closing: watch::Receiver<bool>,
) {
    loop {
        let (seed, cancel, receiver) = start;
        let mut connection =
            match websocket::ResponsesConnection::new(&ws.transport, &ws.credential, None) {
                Ok(c) => c,
                Err(_) => {
                    let _ = run(lab, move |l| {
                        l.abandon_agent(&id);
                        Ok(())
                    })
                    .await;
                    return;
                }
            };
        if seed["ws_off"] == true {
            connection.use_http_only();
        }
        let cp_lab = lab.clone();
        let cp_id = id.clone();
        let steer_lab = lab.clone();
        let steer_id = id.clone();
        let live_lab = lab.clone();
        let live_id = id.clone();
        let mut live = move |delta: &str| {
            live_lab
                .lock()
                .map_err(|_| provider::Failure::new("Storage", "lab lock poisoned"))?
                .live_agent_text(&live_id, delta)
                .map_err(|e| provider::Failure::new("Storage", e.to_string()))
        };
        let outcome = tokio::select! {
            v=agent_fixture::run_with_ws(agent_fixture::WsAgent{connection,receiver,persist:Box::new(move|snapshot|{
                steer_lab.lock().map_err(|_|provider::Failure::new("Storage","lab lock poisoned"))?
                    .checkpoint_steering(&steer_id,snapshot).map_err(|e|provider::Failure::new("Storage",e.to_string()))
            })},seed,12,provider::Bounds::default(),cancel,Some(&mut live),move|cp|{
                cp_lab.lock().map_err(|_|provider::Failure::new("Storage","lab lock poisoned"))?
                    .checkpoint_agent(&cp_id,cp).map_err(|e|provider::Failure::new("Storage",e.to_string()))
            })=>Some(v),
            _=closing.wait_for(|v|*v)=>None,
        };
        let Some(result) = outcome else {
            let _ = run(lab, move |l| {
                l.abandon_agent(&id);
                Ok(())
            })
            .await;
            return;
        };
        let v = result.unwrap_or_else(|e| json!({"status":"error","failure":e.value()}));
        let id2 = id.clone();
        let next = run(lab.clone(), move |l| {
            if let Err(e) = l.finish_agent(&id2, &v) {
                l.abandon_agent(&id2);
                return Err(e);
            }
            if v["status"] == "replied" {
                l.next_ws_turn(&id2)
            } else {
                Ok(None)
            }
        })
        .await;
        match next {
            Ok(Some(s)) => start = s,
            _ => return,
        }
    }
}
fn attach_ticket(f: &Fixture, id: &str, mut page: Value) -> Response {
    match f.issue(&format!("/api/sessions/{id}/")) {
        Ok(ticket) => {
            page["asset_ticket"] = json!(ticket);
            page["asset_ticket_expires_in"] = json!(TICKET_TTL.as_secs());
            ok(page)
        }
        Err(_) => error(
            StatusCode::TOO_MANY_REQUESTS,
            "Temporary ticket limit reached.",
            "ticket_limit",
        ),
    }
}
pub(super) async fn handle(
    f: Arc<Fixture>,
    method: Method,
    path: &str,
    headers: HeaderMap,
    query: HashMap<String, String>,
    body: Body,
) -> Response {
    let lab = f.lab.as_ref().unwrap().clone();
    if matches!(
        path,
        "/api/workbench/git"
            | "/api/workbench/git-graph"
            | "/api/workbench/git-commit"
            | "/api/workbench/git-summary"
            | "/api/workbench/scripts"
    ) {
        let project_mode = result!(run(lab.clone(), |l| Ok(l.project_mode())).await);
        if project_mode || f.git.is_some() {
            if !f.bearer(&headers) {
                return error(
                    StatusCode::FORBIDDEN,
                    "Bearer required for workspace reads.",
                    "forbidden",
                );
            }
            if method != Method::GET {
                return error(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "Read-only Git workspace.",
                    "forbidden",
                );
            }
            let header_only = matches!(
                path,
                "/api/workbench/git-summary" | "/api/workbench/scripts"
            );
            let git = if project_mode {
                let sid = query.get("session").cloned();
                let folder = query.get("folder").cloned();
                result!(
                    run(lab.clone(), move |l| l
                        .project_git(sid.as_deref(), folder.as_deref()))
                    .await
                )
            } else {
                let git = f.git.as_ref().unwrap();
                if let Some(id) = query
                    .get("session")
                    .filter(|id| sessions::valid_id(id))
                    .cloned()
                {
                    if query.contains_key("folder") {
                        return error(
                            StatusCode::BAD_REQUEST,
                            "Choose exactly one workspace scope.",
                            "workbench",
                        );
                    }
                    let binding = git.binding();
                    if !result!(
                        run(lab.clone(), move |l| l.git_session_allowed(&id, &binding)).await
                    ) {
                        return error(
                            StatusCode::FORBIDDEN,
                            "Session does not own this repository capability.",
                            "forbidden",
                        );
                    }
                } else if !(header_only
                    && !query.contains_key("session")
                    && query
                        .get("folder")
                        .is_some_and(|folder| folder == &git.display_root()))
                {
                    return error(
                        StatusCode::BAD_REQUEST,
                        "Approved workspace or session required.",
                        "workbench",
                    );
                }
                Some(git.clone())
            };
            let allowed = match path {
                "/api/workbench/git" => &["session"][..],
                "/api/workbench/git-graph" => &["session", "scope", "limit", "snapshot"][..],
                "/api/workbench/git-summary" => &["session", "folder", "pr"][..],
                "/api/workbench/scripts" => &["session", "folder"][..],
                _ => &["session", "commit"][..],
            };
            if query
                .keys()
                .any(|k| !allowed.contains(&k.as_str()) && !(project_mode && k == "folder"))
            {
                return error(
                    StatusCode::BAD_REQUEST,
                    "Unexpected Git query.",
                    "workbench",
                );
            }
            if path == "/api/workbench/scripts" {
                return ok(json!({"items":[],"read_only":true}));
            }
            let Some(git) = git else {
                if matches!(path, "/api/workbench/git" | "/api/workbench/git-summary") {
                    return ok(json!({"repo":false,"read_only":true}));
                }
                return error(
                    StatusCode::NOT_FOUND,
                    "No Git repository in this project.",
                    "error",
                );
            };
            let out = match path {
                "/api/workbench/git" | "/api/workbench/git-summary" => git.summary().await,
                "/api/workbench/scripts" => Ok(serde_json::json!({"items":[],"read_only":true})),
                "/api/workbench/git-graph" => git.graph(&query).await,
                _ => {
                    git.commit(query.get("commit").map_or("", String::as_str))
                        .await
                }
            };
            return match out {
                Ok(v) => ok(v),
                Err(e) => error(
                    StatusCode::from_u16(e.status).unwrap_or(StatusCode::CONFLICT),
                    &e.message,
                    e.code,
                ),
            };
        }
    }
    if method == Method::POST {
        if !f.bearer(&headers)
            || headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.split(';').next())
                .map(str::trim)
                != Some("application/json")
        {
            return error(
                StatusCode::FORBIDDEN,
                "Bearer and JSON content type required.",
                "forbidden",
            );
        }
        let project_message = path
            .strip_prefix("/api/sessions/")
            .and_then(|p| p.strip_suffix("/message"))
            .is_some_and(sessions::valid_id)
            && result!(run(lab.clone(), |l| Ok(l.project_mode())).await);
        let limit = if path == "/api/workbench/state" {
            MAX_UI_BODY
        } else if project_message {
            6_000_000
        } else {
            MAX_BODY
        };
        let bytes = match to_bytes(body, limit).await {
            Ok(v) => v,
            Err(_) => {
                return error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Lab request too large.",
                    "error",
                );
            }
        };
        let data: Value = match serde_json::from_slice(&bytes) {
            Ok(v) if Value::is_object(&v) => v,
            _ => return error(StatusCode::BAD_REQUEST, "Invalid JSON object.", "error"),
        };
        if path == "/api/settings" {
            return ok(result!(run(lab, move |l| l.settings_set(&data)).await));
        }
        if path == "/api/workbench/test-accounts" {
            return ok(result!(run(lab, move |l| l.test_accounts_set(&data)).await));
        }
        if path == "/api/workbench/connection" {
            return ok(result!(run(lab, move |l| l.connections_set(&data)).await));
        }
        if path == "/api/workbench/connection-models" {
            let Some(id) = data["id"].as_str().map(str::to_owned) else {
                return error(StatusCode::BAD_REQUEST, "Connection ID required.", "error");
            };
            return ok(result!(
                run(lab, move |l| l.offered_models(Some(&id), None)).await
            ));
        }
        if let Some(id) = path
            .strip_prefix("/api/sessions/")
            .and_then(|p| p.strip_suffix("/config"))
            .filter(|p| sessions::valid_id(p))
        {
            let id = id.to_owned();
            return ok(result!(
                run(lab, move |l| l.session_config(&id, &data)).await
            ));
        }
        if path == "/api/workbench/restore" {
            let Some(id) = data["id"].as_str().map(str::to_owned) else {
                return error(StatusCode::BAD_REQUEST, "Trash ID required.", "error");
            };
            return ok(result!(
                run(lab, move |l| l.restore_project_session(&id)).await
            ));
        }
        if let Some(id) = path
            .strip_prefix("/api/sessions/")
            .and_then(|p| p.strip_suffix("/delete"))
            .filter(|p| sessions::valid_id(p))
        {
            let id = id.to_owned();
            return ok(result!(
                run(lab, move |l| l.delete_project_session(&id)).await
            ));
        }
        if path == "/api/projects" {
            let Some(project) = data["path"].as_str().map(str::to_owned) else {
                return error(StatusCode::BAD_REQUEST, "Project path required.", "error");
            };
            let remove = match data.get("remove") {
                None => false,
                Some(v) => match v.as_bool() {
                    Some(v) => v,
                    None => return error(StatusCode::BAD_REQUEST, "Invalid remove flag.", "error"),
                },
            };
            return ok(result!(
                run(lab, move |l| l.list_project(&project, !remove)).await
            ));
        }
        if let Some(rest) = path.strip_prefix("/api/sessions/")
            && let Some((id, action)) = rest.split_once('/')
            && sessions::valid_id(id)
            && matches!(action, "title" | "flag")
        {
            let id = id.to_owned();
            let action = action.to_owned();
            return ok(result!(
                run(lab, move |l| l.edit_session_metadata(&id, &action, &data)).await
            ));
        }
        if path == "/api/sessions" {
            if let Some(bound) = &f.bound {
                let route = &bound.binding()["route"];
                if data.as_object().is_none_or(|o| {
                    o.keys().any(|k| {
                        ![
                            "cwd",
                            "project",
                            "connection",
                            "model",
                            "chatgpt_account",
                            "worktree",
                            "no_project",
                        ]
                        .contains(&k.as_str())
                    })
                }) || data.get("no_project").is_some_and(|v| v != &json!(true))
                    || ["cwd", "project", "worktree"].iter().any(|k| {
                        data.get(k)
                            .is_some_and(|v| !v.is_null() && v.as_str() != Some(""))
                    })
                    || [
                        ("connection", &route["connection_id"]),
                        ("model", &route["model"]),
                        ("chatgpt_account", &route["route"]["account"]),
                    ]
                    .iter()
                    .any(|(k, w)| data.get(k).is_some_and(|v| !v.is_null() && v != *w))
                {
                    return error(
                        StatusCode::FORBIDDEN,
                        "Bound text session cannot change its connection, account, model or project.",
                        "forbidden",
                    );
                }
                return ok(json!({"id":result!(run(lab,move|l|l.create()).await)}));
            }
            if result!(run(lab.clone(), |l| Ok(l.project_mode())).await) {
                return ok(
                    json!({"id":result!(run(lab,move|l|l.create_project_session(&data)).await)}),
                );
            }
            if data.get("cwd").is_some_and(|v| {
                !v.is_null()
                    && v.as_str() != Some("")
                    && f.git
                        .as_ref()
                        .is_none_or(|g| v.as_str() != Some(&g.display_root()))
            }) || data.get("worktree").is_some_and(|v| !v.is_null())
            {
                return error(
                    StatusCode::NOT_IMPLEMENTED,
                    "The native lab cannot create real workspaces.",
                    "not_implemented",
                );
            }
            if let Some(g) = &f.git
                && data.get("project").is_some_and(|v| {
                    !v.is_null() && v.as_str() != Some("") && v.as_str() != Some(&g.display_root())
                })
            {
                return error(
                    StatusCode::FORBIDDEN,
                    "Project is not the approved Git workspace.",
                    "forbidden",
                );
            }
            let account = data["chatgpt_account"].as_str().map(str::to_owned);
            if let Some(subject) = account.as_deref()
                && !f
                    .quota
                    .as_ref()
                    .is_some_and(|q| q.check_account(subject).is_ok())
            {
                return error(StatusCode::NOT_FOUND, "Unknown fixture account.", "error");
            }
            return ok(
                json!({"id":result!(run(lab,move|l|if account.is_some(){l.create_with_account(account)}else{l.create()}).await)}),
            );
        }
        if path == "/api/workbench/state" {
            return ok(result!(run(lab, move |l| l.save_ui(&data)).await));
        }
        if (f.agent_mode || f.ws.is_some())
            && let Some(id) = path
                .strip_prefix("/api/sessions/")
                .and_then(|p| p.strip_suffix("/interrupt"))
                .filter(|id| sessions::valid_id(id))
        {
            let id = id.to_owned();
            return ok(
                json!({"result":if result!(run(lab,move|l|Ok(l.interrupt_agent(&id))).await){"stopping"}else{"idle"}}),
            );
        }
        if f.ws.is_some()
            && let Some(id) = path
                .strip_prefix("/api/sessions/")
                .and_then(|p| p.strip_suffix("/unqueue"))
                .filter(|id| sessions::valid_id(id))
        {
            let id = id.to_owned();
            let Some(queue_id) = data["queue_id"].as_str().map(str::to_owned) else {
                return error(StatusCode::BAD_REQUEST, "queue_id required", "error");
            };
            return ok(json!({"state":result!(run(lab,move|l|l.unqueue_ws(&id,&queue_id)).await)}));
        }
        if let Some(id) = path
            .strip_prefix("/api/sessions/")
            .and_then(|p| p.strip_suffix("/message"))
            && sessions::valid_id(id)
        {
            let Some(text) = data["text"].as_str().map(str::to_owned) else {
                return error(
                    StatusCode::BAD_REQUEST,
                    "A text message is required.",
                    "error",
                );
            };
            if f.bound.is_some()
                && (data.as_object().is_none_or(|o| {
                    o.keys().any(|k| {
                        !["text", "mode", "images", "pictures", "files"].contains(&k.as_str())
                    })
                }) || data
                    .get("mode")
                    .is_some_and(|v| v.as_str() != Some("steer")))
            {
                return error(
                    StatusCode::FORBIDDEN,
                    "Bound text mode does not accept routing changes, tools or queued turns.",
                    "forbidden",
                );
            }
            if project_message
                && !data
                    .get("files")
                    .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()))
                && data
                    .get("mode")
                    .is_none_or(|v| matches!(v.as_str(), Some("steer" | "queue")))
            {
                let id = id.to_owned();
                result!(run(lab, move |l| l.submit_project_pictures(&id, &text, &data)).await);
                return ok(json!({"result":"started"}));
            }
            if ["images", "pictures", "files"].iter().any(|k| {
                data.get(k)
                    .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()))
            }) || data
                .get("mode")
                .is_some_and(|v| !matches!(v.as_str(), Some("steer" | "queue")))
            {
                return error(
                    StatusCode::NOT_IMPLEMENTED,
                    "The native lab accepts text-only turns.",
                    "not_implemented",
                );
            }
            let id = id.to_owned();
            if let Some(ws) = &f.ws {
                let sid = id.clone();
                let mode = data["mode"].as_str().unwrap_or("steer").to_owned();
                match result!(run(lab.clone(), move |l| l.submit_ws(&sid, &text, &mode)).await) {
                    lab::WsSubmit::Queued(queue_id) => {
                        return ok(json!({"result":"queued","queue_id":queue_id}));
                    }
                    lab::WsSubmit::Started(start) => {
                        tokio::spawn(ws_actor(lab, id, ws.clone(), start, f.closing.clone()));
                        return ok(json!({"result":"started"}));
                    }
                }
            }
            if f.agent_mode {
                let port = f.provider_port;
                let bound = f.bound.clone();
                if port.is_none() && bound.is_none() {
                    return error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Agent transport not configured.",
                        "error",
                    );
                }
                if let Some(agent) = &bound
                    && agent.check_selected_value(&json!(text)).is_err()
                {
                    return error(
                        StatusCode::FORBIDDEN,
                        "Selected credential material or unavailable credential.",
                        "forbidden",
                    );
                }
                let sid = id.clone();
                let msg = text.clone();
                let (seed, rx, workspace) = if f.workspace_mode {
                    let (seed, rx, ws) = result!(
                        run(lab.clone(), move |l| l.begin_workspace_agent(&sid, &msg)).await
                    );
                    (seed, rx, Some(ws))
                } else {
                    let (seed, rx) =
                        result!(run(lab.clone(), move |l| l.begin_agent(&sid, &msg)).await);
                    (seed, rx, None)
                };
                let mut closing = f.closing.clone();
                let process = f.process_workspace.clone();
                tokio::spawn(async move {
                    let checkpoint_lab = lab.clone();
                    let checkpoint_id = id.clone();
                    let live_lab = lab.clone();
                    let live_id = id.clone();
                    let mut live = move |delta: &str| {
                        live_lab
                            .lock()
                            .map_err(|_| provider::Failure::new("Storage", "lab lock poisoned"))?
                            .live_agent_text(&live_id, delta)
                            .map_err(|e| provider::Failure::new("Storage", e.to_string()))
                    };
                    let output_lab = lab.clone();
                    let output_id = id.clone();
                    let mut output = move |delta: &str| {
                        output_lab
                            .lock()
                            .map_err(|_| io::Error::other("lab lock poisoned"))?
                            .live_tool_text(&output_id, delta)
                    };
                    let persist = move |cp: agent_fixture::Checkpoint<'_>| {
                        checkpoint_lab
                            .lock()
                            .map_err(|_| provider::Failure::new("Storage", "lab lock poisoned"))?
                            .checkpoint_agent(&checkpoint_id, cp)
                            .map_err(|e| provider::Failure::new("Storage", e.to_string()))
                    };
                    let work = async {
                        if let Some(bound) = &bound {
                            agent_fixture::run_with_bound(
                                bound,
                                seed,
                                bound.bounds(),
                                rx,
                                Some(&mut live),
                                persist,
                            )
                            .await
                        } else {
                            agent_fixture::run_with_process(
                                provider::Protocol::Responses,
                                port.expect("checked transport"),
                                seed,
                                12,
                                provider::Bounds::default(),
                                rx,
                                process.as_ref(),
                                workspace.as_ref(),
                                Some(&mut live),
                                Some(&mut output),
                                persist,
                            )
                            .await
                        }
                    };
                    let outcome = tokio::select! {
                        v=work=>Some(v),
                        _=closing.wait_for(|v|*v)=>None
                    };
                    match outcome {
                        Some(result) => {
                            let v = result
                                .unwrap_or_else(|e| json!({"status":"error","failure":e.value()}));
                            let _ = run(lab, move |l| {
                                let result = l.finish_agent(&id, &v);
                                if result.is_err() {
                                    l.abandon_agent(&id);
                                }
                                result
                            })
                            .await;
                        }
                        _ => {
                            let _ = run(lab, move |l| {
                                l.abandon_agent(&id);
                                Ok(())
                            })
                            .await;
                        }
                    }
                });
                return ok(json!({"result":"started"}));
            }
            if let Some(port) = f.provider_port {
                // Serialize fixture provider turns to keep the request and persisted transcript consistent.
                let _gate = f.provider_gate.lock().await;
                let request_id = id.clone();
                let request_text = text.clone();
                let body = result!(
                    run(lab.clone(), move |l| l
                        .provider_request(&request_id, &request_text))
                    .await
                );
                let (_cancel, rx) = watch::channel(false);
                let provider = match provider::call_fixture(
                    port,
                    body,
                    provider::Bounds::default(),
                    rx,
                )
                .await
                {
                    Ok(v) => v,
                    Err(e) => {
                        return json_response(
                            StatusCode::BAD_GATEWAY,
                            json!({"error":e.message,"code":"fixture_provider_failed","provider":e.value()}),
                        );
                    }
                };
                result!(run(lab, move |l| l.submit_response(&id, &text, &provider)).await);
            } else {
                result!(run(lab, move |l| l.submit(&id, &text)).await);
            }
            return ok(json!({"result":"started"}));
        }
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Not implemented in writable offline lab.",
            "not_implemented",
        );
    }
    if method != Method::GET {
        return error(
            StatusCode::METHOD_NOT_ALLOWED,
            "Method not supported.",
            "error",
        );
    }
    match path {
        "/api/ping" => ok(
            json!({"build":"native-lab","version":version(),"busy":false,"pid":std::process::id()}),
        ),
        "/api/workbench/limits" => {
            if let Some(bound) = &f.bound {
                if !bound.is_chatgpt() {
                    return ok(json!({"items":[]}));
                }
                let selected = bound.binding()["route"]["route"]["account"].as_str();
                let requested = query
                    .get("account")
                    .filter(|s| !s.is_empty())
                    .map(String::as_str);
                let session = if let Some(sid) = query.get("session").filter(|s| !s.is_empty()) {
                    let sid = sid.clone();
                    result!(run(lab, move |l| l.quota_account(&sid)).await)
                } else {
                    selected.map(str::to_owned)
                };
                if selected != session.as_deref() || requested.is_some_and(|a| Some(a) != selected)
                {
                    return error(
                        StatusCode::CONFLICT,
                        "Quota belongs to the pinned account.",
                        "error",
                    );
                }
                let row = bound
                    .quota_row(
                        query.get("fresh").is_some_and(|v| v == "1"),
                        f.closing.clone(),
                    )
                    .await;
                return ok(json!({"items": row.into_iter().collect::<Vec<_>>()}));
            }
            let Some(quota) = f.quota.as_ref() else {
                return ok(json!({"items":[]}));
            };
            let requested = query.get("account").filter(|s| !s.is_empty()).cloned();
            let session = query.get("session").filter(|s| !s.is_empty()).cloned();
            let has_session = session.is_some();
            let bound = if let Some(sid) = session {
                result!(run(lab, move |l| l.quota_account(&sid)).await)
            } else {
                None
            };
            let effective = bound
                .clone()
                .or_else(|| has_session.then(|| quota.default_subject()).flatten());
            if has_session && requested.is_some() && effective != requested {
                return error(
                    StatusCode::CONFLICT,
                    "Quota belongs to the session's selected fixture account.",
                    "error",
                );
            }
            match quota
                .read(
                    if has_session {
                        bound.as_deref()
                    } else {
                        requested.as_deref()
                    },
                    if has_session {
                        effective.as_deref()
                    } else {
                        None
                    },
                    query.get("fresh").is_some_and(|v| v == "1"),
                    f.closing.clone(),
                )
                .await
            {
                Ok(v) => ok(v),
                Err(_) => error(
                    StatusCode::NOT_FOUND,
                    "Quota fixture account unavailable.",
                    "error",
                ),
            }
        }
        "/api/workbench/trash" => {
            if !f.bearer(&headers) {
                return error(StatusCode::FORBIDDEN, "Bearer required.", "forbidden");
            }
            ok(result!(run(lab, |l| l.trash()).await))
        }
        "/api/state" => ok(result!(run(lab, move |l| l.overview(&query)).await)),
        "/api/projects" | "/api/sidebar" | "/api/search" | "/api/archived" => {
            if !f.bearer(&headers) {
                return error(StatusCode::FORBIDDEN, "Bearer required.", "forbidden");
            }
            match path {
                "/api/projects" => ok(result!(run(lab, |l| l.available_projects()).await)),
                "/api/sidebar" => ok(result!(run(lab, move |l| l.sidebar(&query)).await)),
                "/api/search" => ok(result!(run(lab, move |l| l.search_projects(&query)).await)),
                _ => ok(result!(run(lab, move |l| l.archived(&query)).await)),
            }
        }
        "/api/workbench/files" | "/api/files" => {
            if !f.bearer(&headers) {
                return error(
                    StatusCode::FORBIDDEN,
                    "Bearer required for file listing.",
                    "forbidden",
                );
            }
            if path == "/api/workbench/files" {
                ok(result!(run(lab, move |l| l.file_list(&query)).await))
            } else {
                ok(result!(run(lab, move |l| l.file_search(&query)).await))
            }
        }
        "/api/settings" | "/api/workbench/connections" => {
            if !f.bearer(&headers) {
                return error(StatusCode::FORBIDDEN, "Bearer required.", "forbidden");
            }
            if path == "/api/settings" {
                ok(result!(run(lab, |l| l.settings_view()).await))
            } else {
                ok(result!(run(lab, |l| l.connections_view()).await))
            }
        }
        "/api/models" => {
            if let Some(bound) = &f.bound {
                let route = &bound.binding()["route"];
                let model = bound.model();
                return ok(
                    json!({"models":[model],"current":model,"models_scope":"native-bound","efforts":{(model):[route["reasoning_effort"].clone()]}}),
                );
            }
            if result!(run(lab.clone(), |l| Ok(l.project_mode())).await) {
                let id = query.get("connection").cloned();
                ok(result!(
                    run(lab, move |l| l.offered_models(id.as_deref(), None)).await
                ))
            } else {
                ok(
                    json!({"models":["offline-fixture"],"current":"offline-fixture","models_scope":"offline-snapshot","efforts":{"offline-fixture":[]}}),
                )
            }
        }
        "/api/commands" => ok(json!({"commands":[]})),
        "/api/workbench/bootstrap.js" => {
            let ui = result!(run(lab, |l| l.ui()).await);
            let safe = ui
                .to_string()
                .replace('<', "\\u003c")
                .replace('\u{2028}', "\\u2028")
                .replace('\u{2029}', "\\u2029");
            response(
                StatusCode::OK,
                "text/javascript; charset=utf-8",
                format!("window.freehandSavedState={safe};"),
            )
        }
        "/api/ticket" => {
            if !f.bearer(&headers) {
                return error(StatusCode::FORBIDDEN, "Bearer required.", "forbidden");
            }
            let scope = query.get("scope").cloned().unwrap_or_default();
            let check_scope = scope.clone();
            let valid = if check_scope == "/api/workbench/bootstrap.js" {
                true
            } else {
                if let Some(id) = check_scope
                    .strip_prefix("/api/sessions/")
                    .and_then(|p| p.strip_suffix('/'))
                    .filter(|id| sessions::valid_id(id))
                    .map(str::to_owned)
                {
                    result!(run(lab, move |l| Ok(l.snapshot()?.contains(&id))).await)
                } else {
                    false
                }
            };
            if !valid {
                return error(
                    StatusCode::BAD_REQUEST,
                    "That scope cannot receive a ticket.",
                    "error",
                );
            }
            match f.issue_held(&scope, query.get("held")) {
                Ok(ticket) => ok(json!({"ticket":ticket,"expires_in":TICKET_TTL.as_secs()})),
                Err(_) => error(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Temporary ticket limit reached.",
                    "ticket_limit",
                ),
            }
        }
        _ => {
            if let Some(rest) = path.strip_prefix("/api/sessions/") {
                let parts: Vec<_> = rest.split('/').collect();
                let id = parts[0].to_owned();
                if !sessions::valid_id(&id) {
                    return error(StatusCode::NOT_FOUND, "No such session.", "error");
                }
                match parts.as_slice() {
                    [_] => {
                        let mode = query.get("history").cloned().unwrap_or_default();
                        let before = query.get("before").cloned().unwrap_or_default();
                        if (mode == "sent" || !before.is_empty()) && !valid_cursor(&before) {
                            return error(
                                StatusCode::BAD_REQUEST,
                                "Invalid history cursor.",
                                "error",
                            );
                        }
                        let paginate = !before.is_empty() || mode == "sent";
                        let sid = id.clone();
                        let data =
                            result!(run(lab, move |l| l.history(&sid, &mode, &before)).await);
                        if paginate {
                            return ok(data);
                        }
                        return attach_ticket(&f, &id, data);
                    }
                    [_, "events"] => {
                        let after = headers
                            .get("last-event-id")
                            .and_then(|v| v.to_str().ok())
                            .or_else(|| query.get("after").map(String::as_str))
                            .and_then(|v| v.parse::<u64>().ok());
                        let (hello, replay, rx) =
                            result!(run(lab, move |l| l.subscribe(&id, after)).await);
                        let initial = futures_util::stream::iter(
                            std::iter::once(hello).chain(replay).map(to_event),
                        );
                        let live = futures_util::stream::unfold(rx, |mut rx| async move {
                            rx.recv().await.ok().map(|event| (to_event(event), rx))
                        });
                        let mut closing = f.closing.clone();
                        let stream = initial.chain(live).take_until(async move {
                            let _ = closing.wait_for(|stop| *stop).await;
                        });
                        return Sse::new(stream)
                            .keep_alive(
                                KeepAlive::new()
                                    .interval(Duration::from_secs(15))
                                    .text("fixture"),
                            )
                            .into_response();
                    }
                    [
                        _,
                        action @ ("file-info" | "file-preview" | "file" | "download"),
                    ] => {
                        // Text metadata and downloads require the bearer. Image
                        // elements use the existing session-scoped asset ticket.
                        if *action != "file" && !f.bearer(&headers) {
                            return error(StatusCode::FORBIDDEN, "Bearer required.", "forbidden");
                        }
                        if query
                            .keys()
                            .any(|k| !["path", "ticket"].contains(&k.as_str()))
                        {
                            return error(
                                StatusCode::BAD_REQUEST,
                                "Unexpected file query.",
                                "error",
                            );
                        }
                        let Some(p) = query.get("path").cloned() else {
                            return error(StatusCode::BAD_REQUEST, "Path required.", "error");
                        };
                        return match *action {
                            "file-info" => {
                                ok(result!(run(lab, move |l| l.file_info(&id, &p)).await))
                            }
                            "file-preview" => {
                                ok(result!(run(lab, move |l| l.file_preview(&id, &p)).await))
                            }
                            "file" => {
                                let (bytes, kind) =
                                    result!(run(lab, move |l| l.file_raster(&id, &p)).await);
                                response(StatusCode::OK, kind, bytes)
                            }
                            _ => {
                                let (bytes, name) =
                                    result!(run(lab, move |l| l.file_download(&id, &p)).await);
                                let mut out =
                                    response(StatusCode::OK, "application/octet-stream", bytes);
                                let encoded = name
                                    .as_bytes()
                                    .iter()
                                    .map(|b| {
                                        if b.is_ascii_alphanumeric() || b"-._".contains(b) {
                                            (*b as char).to_string()
                                        } else {
                                            format!("%{b:02X}")
                                        }
                                    })
                                    .collect::<String>();
                                out.headers_mut().insert(
                                    header::CONTENT_DISPOSITION,
                                    format!("attachment; filename*=UTF-8''{encoded}")
                                        .parse()
                                        .unwrap(),
                                );
                                out
                            }
                        };
                    }
                    [_, "images", name] => {
                        if query.keys().any(|k| k != "ticket") {
                            return error(
                                StatusCode::BAD_REQUEST,
                                "Unexpected attachment query.",
                                "error",
                            );
                        }
                        let name = (*name).to_owned();
                        let (bytes, kind) =
                            result!(run(lab, move |l| l.attached_picture(&id, &name)).await);
                        return response(StatusCode::OK, kind, bytes);
                    }
                    [_, "models"] => {
                        return ok(result!(
                            run(lab, move |l| l.offered_models(None, Some(&id))).await
                        ));
                    }
                    [_, "changes"] => return ok(json!({"files":[],"commit":null,"to":null})),
                    _ => {}
                }
            }
            error(
                StatusCode::NOT_IMPLEMENTED,
                "Not implemented in writable offline lab.",
                "not_implemented",
            )
        }
    }
}
fn to_event(event: Value) -> Result<Event, Infallible> {
    let seq = event["seq"].as_u64().unwrap_or(0);
    Ok(Event::default().id(seq.to_string()).data(event.to_string()))
}
