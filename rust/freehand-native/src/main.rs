mod acp;
mod cli_text;
use std::io::{self, Read};
const MAX: u64 = 64_000_000;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if let [arg, rest @ ..] = args.as_slice()
        && arg == "__process-fixture-child"
    {
        let code = freehand_native::process_fixture::child(rest)?;
        std::process::exit(code);
    }
    if let [arg, rest @ ..] = args.as_slice()
        && arg == "__native-sandbox-child"
    {
        freehand_native::sandbox::child(rest)?;
        return Ok(());
    }
    if args.as_slice() == ["__quota-fixture-child"] {
        freehand_native::quota::fixture_child()?;
        return Ok(());
    }
    app(args)
}
#[tokio::main]
async fn app(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    match args.as_slice() {
        [arg,approval] if arg=="sandbox-check" && approval=="--operator-approved-sandbox"=>{
            println!("{}",freehand_native::sandbox::check().await?);
        }
        [arg,state,auth,root,origin,connection,live,workspace,sandbox,rest @ ..]
            if matches!(arg.as_str(),"web-connected-shell"|"terminal-connected-shell"|"ask-connected-shell"|"acp-connected-shell"|"web-api-key-shell"|"terminal-api-key-shell"|"ask-api-key-shell"|"acp-api-key-shell")
            && live==(if arg.contains("api-key"){"--operator-approved-api-key"}else{"--operator-approved-live"})
            && workspace=="--operator-approved-workspace" && sandbox=="--operator-approved-sandbox"
            && (rest.is_empty() || (arg.starts_with("ask-")&&rest.len()==1))=>{
            let prompt=if arg.starts_with("ask-"){Some(cli_text::read_prompt()?)}else{None};
            let running=freehand_native::start_connected_shell(state.into(),auth.into(),origin.to_owned(),(connection!="-").then(||connection.to_owned()),root.into(),arg.contains("api-key"),true,true,None,None).await?;
            if arg.starts_with("ask-"){cli_text::ask(running,rest.first().map(String::as_str),prompt.expect("prompt")).await?;}
            else if arg.starts_with("terminal-"){cli_text::interactive(running).await?;}
            else if arg.starts_with("acp-"){acp::run(running).await?;}
            else{println!("{}",running.address);tokio::signal::ctrl_c().await?;}
        }
        [arg,source,id,dest] if arg=="plan-import-snapshot" => {
            println!("{}", freehand_native::session_import::plan(source.as_ref(),id,dest.as_ref())?);
        }
        [arg,source,id,dest,digest,approval] if arg=="import-snapshot" && approval=="--operator-approved-import" => {
            println!("{}", freehand_native::session_import::adopt(source.as_ref(),id,dest.as_ref(),digest)?);
        }
        [arg,source,dest,ids @ ..] if arg=="plan-import-sessions" => {
            println!("{}", freehand_native::session_import::plan_batch(source.as_ref(),ids,dest.as_ref())?);
        }
        [arg,source,dest,digest,approval,ids @ ..]
            if arg=="import-sessions" && approval=="--operator-approved-import" => {
            println!("{}", freehand_native::session_import::adopt_batch(source.as_ref(),ids,dest.as_ref(),digest)?);
        }
        [arg] if arg == "--version" => println!("freehand-native {}", freehand_native::version()),
        [arg] if arg == "inspect-history" => {
            let mut raw = Vec::new();
            io::stdin().take(MAX + 1).read_to_end(&mut raw)?;
            if raw.len() as u64 > MAX {
                return Err("transcript exceeds 64 MB".into());
            }
            let parsed = serde_json::from_slice(&raw)?;
            println!("{}", freehand_native::inspect_history(parsed)?);
        }
        [arg] if arg == "build-responses-request" => {
            let mut raw = Vec::new();
            io::stdin().take(MAX + 1).read_to_end(&mut raw)?;
            if raw.len() as u64 > MAX {
                return Err("request exceeds 64 MB".into());
            }
            let spec = serde_json::from_slice(&raw)?;
            println!("{}", freehand_native::build_responses_request(spec)?);
        }
        [arg] if matches!(arg.as_str(), "build-chat-request" | "build-anthropic-request") => {
            let mut raw = Vec::new();
            io::stdin().take(MAX + 1).read_to_end(&mut raw)?;
            if raw.len() as u64 > MAX { return Err("request exceeds 64 MB".into()); }
            let spec = serde_json::from_slice(&raw)?;
            let protocol = if arg == "build-chat-request" { freehand_native::provider::Protocol::Chat } else { freehand_native::provider::Protocol::Anthropic };
            println!("{}", freehand_native::build_other_request(protocol, spec)?);
        }
        [arg] if arg == "web-fixture" => {
            let running = freehand_native::start_fixture().await?;
            println!("{}", running.address);
            tokio::signal::ctrl_c().await?;
        }
        [arg,path] if arg=="web-sessions" => {
            let running=freehand_native::start_sessions(std::path::PathBuf::from(path)).await?;
            println!("{}",running.address);
            tokio::signal::ctrl_c().await?;
        }
        [arg,state,auth,origin,connection,live,flag,exe,home]
            if matches!(arg.as_str(),"web-connected-text"|"quota-connected") && live=="--operator-approved-live" && flag=="--operator-approved-quota"=>{
            let quota=freehand_native::quota::ApprovedQuota::new(exe.into(),home.into())?;
            let connection=(connection!="-").then(||connection.to_owned());
            let running=freehand_native::start_connected_with_quota(state.into(),auth.into(),origin.to_owned(),connection,None,true,quota).await?;
            if arg=="quota-connected"{cli_text::quota(running).await?;}
            else{println!("{}",running.address);tokio::signal::ctrl_c().await?;}
        }
        [arg,state,auth,root,origin,connection,live,workspace,flag,exe,home]
            if arg=="web-connected-workspace" && live=="--operator-approved-live"
                && workspace=="--operator-approved-workspace" && flag=="--operator-approved-quota"=>{
            let quota=freehand_native::quota::ApprovedQuota::new(exe.into(),home.into())?;
            let connection=(connection!="-").then(||connection.to_owned());
            let running=freehand_native::start_connected_with_quota(state.into(),auth.into(),origin.to_owned(),connection,Some(root.into()),true,quota).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,state,auth,origin,connection,approval,rest @ ..]
            if matches!(arg.as_str(),"web-api-key-text"|"terminal-api-key-text"|"ask-api-key-text")
                && approval=="--operator-approved-api-key"
                && (rest.is_empty() || (arg=="ask-api-key-text" && rest.len()==1))=>{
            let prompt=if arg=="ask-api-key-text"{Some(cli_text::read_prompt()?)}else{None};
            let connection=(connection!="-").then(||connection.to_owned());
            let running=freehand_native::start_connected_api_key(state.into(),auth.into(),origin.to_owned(),connection,None,true).await?;
            if let Some(prompt)=prompt{cli_text::ask(running,rest.first().map(String::as_str),prompt).await?;}
            else if arg=="terminal-api-key-text"{cli_text::interactive(running).await?;}
            else{println!("{}",running.address);tokio::signal::ctrl_c().await?;}
        }
        [arg,state,auth,root,origin,connection,approval,workspace,rest @ ..]
            if matches!(arg.as_str(),"web-api-key-workspace"|"terminal-api-key-workspace"|"ask-api-key-workspace"|"acp-api-key-workspace")
                && approval=="--operator-approved-api-key" && workspace=="--operator-approved-workspace"
                && (rest.is_empty() || (arg=="ask-api-key-workspace" && rest.len()==1))=>{
            let prompt=if arg=="ask-api-key-workspace"{Some(cli_text::read_prompt()?)}else{None};
            let connection=(connection!="-").then(||connection.to_owned());
            let running=freehand_native::start_connected_api_key(state.into(),auth.into(),origin.to_owned(),connection,Some(root.into()),true).await?;
            if let Some(prompt)=prompt{cli_text::ask(running,rest.first().map(String::as_str),prompt).await?;}
            else if arg=="terminal-api-key-workspace"{cli_text::interactive(running).await?;}
            else if arg=="acp-api-key-workspace"{acp::run(running).await?;}
            else{println!("{}",running.address);tokio::signal::ctrl_c().await?;}
        }
        [arg,state,auth,root,origin,connection,live,workspace]
            if arg=="acp-connected-workspace" && live=="--operator-approved-live"
                && workspace=="--operator-approved-workspace"=>{
            let connection=(connection!="-").then(||connection.to_owned());
            let running=freehand_native::start_connected_workspace(state.into(),auth.into(),origin.to_owned(),connection,root.into(),true).await?;
            acp::run(running).await?;
        }
        [arg,state,auth,root,spec_file] if arg=="acp-bound-workspace-fixture"=>{
            let spec=read_fixture_spec(spec_file)?;
            let running=freehand_native::start_bound_workspace_fixture(state.into(),auth.into(),root.into(),spec).await?;
            acp::run(running).await?;
        }
        [arg,state,auth,root,origin,connection,live,workspace]
            if arg=="terminal-connected-workspace" && live=="--operator-approved-live"
                && workspace=="--operator-approved-workspace"=>{
            let connection=(connection!="-").then(||connection.to_owned());
            let running=freehand_native::start_connected_workspace(state.into(),auth.into(),origin.to_owned(),connection,root.into(),true).await?;
            cli_text::interactive(running).await?;
        }
        [arg,state,auth,origin,connection,live]
            if arg=="terminal-connected-text" && live=="--operator-approved-live"=>{
            let connection=(connection!="-").then(||connection.to_owned());
            let running=freehand_native::start_connected_text(state.into(),auth.into(),origin.to_owned(),connection,true).await?;
            cli_text::interactive(running).await?;
        }
        [arg,state,auth,root,spec_file] if arg=="terminal-bound-workspace-fixture"=>{
            let spec=read_fixture_spec(spec_file)?;
            let running=freehand_native::start_bound_workspace_fixture(state.into(),auth.into(),root.into(),spec).await?;
            cli_text::interactive(running).await?;
        }
        [arg,state,auth,spec_file] if arg=="terminal-bound-fixture"=>{
            let spec=read_fixture_spec(spec_file)?;
            let running=freehand_native::start_bound_fixture(state.into(),auth.into(),spec).await?;
            cli_text::interactive(running).await?;
        }
        [arg,state,auth,root,origin,connection,live,workspace,rest @ ..]
            if matches!(arg.as_str(),"web-connected-workspace"|"ask-connected-workspace")
                && live=="--operator-approved-live" && workspace=="--operator-approved-workspace"
                && ((arg=="web-connected-workspace" && rest.is_empty()) || (arg=="ask-connected-workspace" && rest.len()<=1))=>{
            let prompt=if arg=="ask-connected-workspace"{Some(cli_text::read_prompt()?)}else{None};
            let connection=(connection!="-").then(||connection.to_owned());
            let running=freehand_native::start_connected_workspace(state.into(),auth.into(),origin.to_owned(),connection,root.into(),true).await?;
            if let Some(prompt)=prompt{cli_text::ask(running,rest.first().map(String::as_str),prompt).await?;}
            else{println!("{}",running.address);tokio::signal::ctrl_c().await?;}
        }
        [arg,state,auth,root,spec_file,rest @ ..]
            if arg=="ask-bound-workspace-fixture" && rest.len()<=1=>{
            let prompt=cli_text::read_prompt()?;
            let spec=read_fixture_spec(spec_file)?;
            let running=freehand_native::start_bound_workspace_fixture(state.into(),auth.into(),root.into(),spec).await?;
            cli_text::ask(running,rest.first().map(String::as_str),prompt).await?;
        }
        [arg,state,auth,root] if arg=="web-bound-workspace-fixture"=>{
            let mut raw=Vec::new();io::stdin().take(131073).read_to_end(&mut raw)?;
            if raw.len()>131072{return Err("bound fixture exceeds limit".into());}
            let spec=serde_json::from_slice(&raw)?;
            let running=freehand_native::start_bound_workspace_fixture(state.into(),auth.into(),root.into(),spec).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,state,auth,origin,connection,approved,rest @ ..] if arg=="ask-connected-text" && approved=="--operator-approved-live" && rest.len()<=1=>{
            let prompt=cli_text::read_prompt()?;
            let connection=(connection!="-").then(||connection.to_owned());
            let running=freehand_native::start_connected_text(state.into(),auth.into(),origin.to_owned(),connection,true).await?;
            cli_text::ask(running,rest.first().map(String::as_str),prompt).await?;
        }
        [arg,state,auth,spec_file,rest @ ..] if arg=="ask-bound-fixture" && rest.len()<=1=>{
            let prompt=cli_text::read_prompt()?;
            let path=std::path::Path::new(spec_file);
            if !std::fs::symlink_metadata(path)?.is_file(){return Err("fixture specification must be a regular file".into());}
            let mut raw=Vec::new();
            std::fs::File::open(path)?.take(131073).read_to_end(&mut raw)?;
            if raw.len()>131072{return Err("bound fixture exceeds limit".into());}
            let spec=serde_json::from_slice(&raw)?;
            let running=freehand_native::start_bound_fixture(state.into(),auth.into(),spec).await?;
            cli_text::ask(running,rest.first().map(String::as_str),prompt).await?;
        }
        [arg,state,auth,origin,connection,approved] if arg=="web-connected-text" && approved=="--operator-approved-live"=>{
            let connection=(connection!="-").then(||connection.to_owned());
            let running=freehand_native::start_connected_text(state.into(),auth.into(),origin.to_owned(),connection,true).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,state,auth] if arg=="web-bound-fixture"=>{
            let mut raw=Vec::new();io::stdin().take(131073).read_to_end(&mut raw)?;
            if raw.len()>131072{return Err("bound fixture exceeds limit".into());}
            let spec=serde_json::from_slice(&raw)?;
            let running=freehand_native::start_bound_fixture(state.into(),auth.into(),spec).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,path,auth_path,timeout] if arg=="web-lab-quota"=>{
            let mut raw=Vec::new();io::stdin().take(65537).read_to_end(&mut raw)?;
            if raw.len()>65536{return Err("quota fixture exceeds limit".into());}
            let spec=serde_json::from_slice(&raw)?;
            let running=freehand_native::start_lab_quota(std::path::PathBuf::from(path),std::path::PathBuf::from(auth_path),spec,std::time::Duration::from_millis(timeout.parse()?)).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,path,roots @ ..] if arg=="web-lab-projects" && !roots.is_empty()=>{
            let running=freehand_native::start_lab_projects(path.into(),roots.iter().map(std::path::PathBuf::from).collect()).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,path,root] if arg=="web-lab-git"=>{
            let running=freehand_native::start_lab_git(std::path::PathBuf::from(path),std::path::PathBuf::from(root)).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,path] if arg=="web-lab-ws"=>{
            let mut raw=Vec::new();io::stdin().take(131073).read_to_end(&mut raw)?;
            if raw.len()>131072{return Err("TLS fixture exceeds limit".into());}
            let spec=serde_json::from_slice(&raw)?;
            let running=freehand_native::start_lab_ws(std::path::PathBuf::from(path),spec).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,path] if arg=="web-lab" => {
            let running=freehand_native::start_lab(std::path::PathBuf::from(path)).await?;
            println!("{}",running.address);
            tokio::signal::ctrl_c().await?;
        }
        [arg,path,port] if arg=="web-lab-provider"=>{
            let running=freehand_native::start_lab_provider(std::path::PathBuf::from(path),port.parse()?).await?;
            println!("{}",running.address);
            tokio::signal::ctrl_c().await?;
        }
        [arg,path,port] if arg=="web-lab-agent"=>{
            let running=freehand_native::start_lab_agent(std::path::PathBuf::from(path),port.parse()?).await?;
            println!("{}",running.address);
            tokio::signal::ctrl_c().await?;
        }
        [arg,path,port,approved] if arg=="web-lab-workspace" && approved=="--operator-approved"=>{
            let running=freehand_native::start_lab_workspace(path.into(),port.parse()?).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,path,port] if arg=="web-lab-process"=>{
            let running=freehand_native::start_lab_process(std::path::PathBuf::from(path),port.parse()?).await?;
            println!("{}",running.address);
            tokio::signal::ctrl_c().await?;
        }
        [arg,path,cancel,approved] if arg=="bash-fixture"&&approved=="--operator-approved"=>{
            let workspace=freehand_native::process_fixture::Workspace::empty(std::path::Path::new(path))?;
            let mut raw=Vec::new();io::stdin().take(100_001).read_to_end(&mut raw)?;
            if raw.len()>100_000{return Err("fixture input too large".into());}
            let args=serde_json::from_slice(&raw)?;
            let (tx,rx)=tokio::sync::watch::channel(false);
            let cancel=cancel.parse::<u64>()?;
            if cancel!=0{let tx=tx.clone();tokio::spawn(async move{tokio::time::sleep(std::time::Duration::from_millis(cancel)).await;let _=tx.send(true);});}
            let result=freehand_native::bash_adapter::run(&workspace,args,rx).await?;
            drop(tx);println!("{result}");
        }
        [arg,path,cancel] if arg=="process-fixture"=>{
            let workspace=freehand_native::process_fixture::Workspace::empty(std::path::Path::new(path))?;
            let mut raw=Vec::new();io::stdin().take(100_001).read_to_end(&mut raw)?;
            if raw.len()>100_000{return Err("fixture input too large".into());}
            let args=serde_json::from_slice(&raw)?;
            let (tx,rx)=tokio::sync::watch::channel(false);
            let cancel=cancel.parse::<u64>()?;
            if cancel!=0{let tx=tx.clone();tokio::spawn(async move{tokio::time::sleep(std::time::Duration::from_millis(cancel)).await;let _=tx.send(true);});}
            let result=freehand_native::process_fixture::run(&workspace,&args,rx).await?;
            drop(tx);println!("{result}");
        }
        [arg,path,origin,connection @ ..] if arg == "inspect-config" && connection.len() <= 1 => {
            let selection=connection.first().map(|s|serde_json::json!({"connection_id":s})).unwrap_or(serde_json::json!({}));
            match freehand_native::legacy_store::inspect(std::path::Path::new(path), &selection, origin) {
                Ok(value)=>println!("{value}"),
                Err(err)=>{println!("{}",err.value());return Err(err.into());}
            }
        }
        [arg] if arg == "inspect-session-route" => {
            let mut raw=Vec::new();io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("Profile exceeds 1 MB".into());}
            let spec:serde_json::Value=serde_json::from_slice(&raw)?;
            let route=freehand_native::session_route::PreparedSession::resolve(
                &spec["settings"],&spec["selection"],&spec["availability"],
                spec["approved_origin"].as_str().ok_or("missing approved origin")?);
            match route{Ok(route)=>println!("{}",route.metadata()),Err(err)=>{println!("{}",err.value());return Err(err.into());}}
        }
        [arg] if arg == "inspect-auth-route" => {
            let mut raw=Vec::new();io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("Profile exceeds 1 MB".into());}
            let spec:serde_json::Value=serde_json::from_slice(&raw)?;
            let route=freehand_native::accounts::Route::plan(&spec["config"],&spec["availability"],spec["approved_origin"].as_str().ok_or("missing approved origin")?);
            match route{Ok(route)=>println!("{}",route.metadata()),Err(err)=>{println!("{}",err.value());return Err(err.into());}}
        }
        [arg,path] if arg == "auth-lab-init" => {
            let mut raw=Vec::new();io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("Auth fixture exceeds 1 MB".into());}
            let data=serde_json::from_slice(&raw)?;
            let result=freehand_native::accounts::AuthLab::initialize(std::path::Path::new(path),data).and_then(|lab|lab.metadata());
            match result{Ok(v)=>println!("{v}"),Err(err)=>{println!("{}",err.value());return Err(err.into());}}
        }
        [arg,path,approval] if arg=="web-account-manager" && approval=="--operator-approved-oauth"=>{
            let running=freehand_native::accounts::oauth::manager::live(std::path::Path::new(path),true).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,path] if arg=="web-account-manager-fixture"=>{
            let mut raw=Vec::new();io::stdin().take(65537).read_to_end(&mut raw)?;
            if raw.len()>65536{return Err("account manager fixture exceeds 64 KiB".into());}
            let running=freehand_native::accounts::oauth::manager::fixture(std::path::Path::new(path),serde_json::from_slice(&raw)?).await?;
            println!("{}",running.address);tokio::signal::ctrl_c().await?;
        }
        [arg,path] if arg=="accounts-native"=>{
            println!("{}",freehand_native::accounts::oauth::account_list(std::path::Path::new(path))?);
        }
        [arg,path,approval,subject] if arg=="select-native" && approval=="--operator-approved-oauth"
            && !subject.starts_with("--") && !subject.is_empty()=>{
            let result=freehand_native::accounts::oauth::select_account(std::path::Path::new(path),subject,true).await?;
            println!("{result}");
        }
        [arg,path,approval,selection,rest @ ..] if arg=="login-native" && approval=="--operator-approved-oauth"
            && ((selection=="--new-account" && rest.is_empty()) || (selection=="--account" && rest.len()==1 && !rest[0].starts_with("--") && !rest[0].is_empty()))=>{
            eprintln!("Continue with ChatGPT in the system browser (Ctrl+C to cancel).");
            let result=freehand_native::accounts::oauth::login_interactive(std::path::Path::new(path),rest.first().cloned(),true).await?;
            println!("{result}");
        }
        [arg,path,approval,subject] if arg=="logout-native" && approval=="--operator-approved-oauth"
            && !subject.starts_with("--") && !subject.is_empty()=>{
            let result=freehand_native::accounts::oauth::logout_interactive(std::path::Path::new(path),subject,true).await?;
            println!("{result}");
        }
        [arg,path,total,cancel] if matches!(arg.as_str(),"auth-lab-login"|"auth-lab-revoke"|"auth-signed-fixture-login"|"auth-signed-fixture-revoke") => {
            use freehand_native::{accounts::{AuthLab,oauth::{OAuthClient,LoginOptions}},provider::{Bounds,Failure}};
            use std::io::Write;
            let total=total.parse::<u64>()?;let cancel=cancel.parse::<u64>()?;
            if total==0||total>120_000{return Err("Invalid fixture deadline".into());}
            let mut raw=Vec::new();io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("OAuth fixture exceeds 1 MB".into());}
            let spec:serde_json::Value=serde_json::from_slice(&raw)?;
            let bounds=Bounds{total:std::time::Duration::from_millis(total),idle:std::time::Duration::from_millis(total.min(5000))};
            let (tx,rx)=tokio::sync::watch::channel(false);
            if cancel!=0{let tx=tx.clone();tokio::spawn(async move{tokio::time::sleep(std::time::Duration::from_millis(cancel)).await;let _=tx.send(true);});}
            let result=async{
                let conf=|message:&str|Failure{kind:"Configuration",message:message.to_owned(),status:None,code:None,retry_after:None};
                let signed=arg.starts_with("auth-signed-fixture-");
                let lab=if signed{AuthLab::open_oauth(std::path::Path::new(path),true,true)?}
                    else{AuthLab::open(std::path::Path::new(path))?};
                let constructor=if signed{OAuthClient::signed_fixture}else{OAuthClient::local_test};
                let peer=constructor(spec["base"].as_str().ok_or_else(||conf("missing base"))?,spec["origin"].as_str().ok_or_else(||conf("missing origin"))?,spec["ca_pem"].as_str().ok_or_else(||conf("missing CA"))?.as_bytes(),bounds.idle)?;
                if arg.ends_with("-login") {
                    let port=spec["port"].as_u64().unwrap_or(1455);if port>65535{return Err(conf("invalid callback port"));}
                    lab.authorize(&peer,LoginOptions{subject:spec["subject"].as_str().map(str::to_owned),new_account:spec["new_account"].as_bool().unwrap_or(false),keep_active:spec["keep_active"].as_bool().unwrap_or(false),port:port as u16},bounds,rx,|url|{println!("{}",serde_json::json!({"authorization_url":url}));io::stdout().flush().map_err(|_|conf("cannot notify fixture authorization"))}).await
                }else{lab.revoke(&peer,spec["subject"].as_str(),bounds,rx).await}
            }.await;
            drop(tx);
            match result{Ok(v)=>println!("{v}"),Err(err)=>{println!("{}",err.value());return Err(err.into());}}
        }
        [arg,path,idle,total,cancel] if arg == "auth-lab-call" => {
            use freehand_native::{accounts::{AuthLab,Kind,RefreshClient,Route},provider::{Bounds,Failure},transport::{ApprovedHttpsEndpoint,Credential,HttpsTransport}};
            let idle=idle.parse::<u64>()?;let total=total.parse::<u64>()?;let cancel=cancel.parse::<u64>()?;
            if idle==0||total==0||idle>60_000||total>120_000{return Err("Invalid fixture deadlines".into());}
            let mut raw=Vec::new();io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("Auth fixture exceeds 1 MB".into());}
            let spec:serde_json::Value=serde_json::from_slice(&raw)?;
            let bounds=Bounds{idle:std::time::Duration::from_millis(idle),total:std::time::Duration::from_millis(total)};
            let (tx,rx)=tokio::sync::watch::channel(false);
            if cancel!=0{let tx=tx.clone();tokio::spawn(async move{tokio::time::sleep(std::time::Duration::from_millis(cancel)).await;let _=tx.send(true);});}
            let started=tokio::time::Instant::now();
            let result=async{
                let conf=|message:&str|Failure{kind:"Configuration",message:message.to_owned(),status:None,code:None,retry_after:None};
                if spec["body"]["model"]!="offline-fixture"{return Err(conf("only the offline fixture model is allowed"));}
                let lab=AuthLab::open(std::path::Path::new(path))?;
                let availability=lab.metadata()?;
                let origin=spec["approved_origin"].as_str().ok_or_else(||conf("missing profile approved origin"))?;
                let mut body=spec["body"].clone();
                let route=if spec["saved_config"]==true {
                    if spec.get("settings").is_some()||spec.get("config").is_some(){return Err(conf("saved config cannot use inline routing overrides"));}
                    let bound=lab.bind_saved(&spec["selection"],origin)?;
                    return bound.dispatch_fixture(&spec,bounds,rx.clone()).await;
                }else if spec.get("settings").is_some() {
                    let prepared=freehand_native::session_route::PreparedSession::resolve(
                        &spec["settings"],&spec["selection"],&availability,origin)?;
                    prepared.prepare_request(&mut body)?;
                    prepared.route
                }else{
                    Route::plan(&spec["config"],&availability,origin)?
                };
                let ca=spec["ca_pem"].as_str().ok_or_else(||conf("missing test CA"))?.as_bytes();
                // Only mock loopback endpoint, never the live endpoint from the validated profile.
                let endpoint=ApprovedHttpsEndpoint::new(spec["provider_base"].as_str().ok_or_else(||conf("missing fixture provider base"))?,
                    spec["provider_origin"].as_str().ok_or_else(||conf("missing fixture provider origin"))?,route.protocol)?;
                let transport=HttpsTransport::local_test(endpoint,ca,bounds.idle)?;
                let mut refreshed=false;
                let credential=match route.kind{
                    Kind::ChatGpt=>{
                        let refresh=RefreshClient::local_test(spec["refresh_base"].as_str().ok_or_else(||conf("missing fixture refresh base"))?,
                            spec["refresh_origin"].as_str().ok_or_else(||conf("missing fixture refresh origin"))?,ca,bounds.idle)?;
                        let access=lab.access(route.account.as_deref(),spec["force"].as_bool().unwrap_or(false),&refresh,bounds,rx.clone()).await?;
                        refreshed=access.refreshed;access.credential
                    },
                    Kind::ApiKey=>lab.api_key(route.key_name.as_deref().ok_or_else(||conf("missing key name"))?,route.protocol)?,
                    Kind::None=>Credential::None,
                };
                let remaining=bounds.total.saturating_sub(started.elapsed());
                if remaining.is_zero(){return Err(Failure{kind:"Timeout",message:"auth and request deadline exceeded".into(),status:None,code:None,retry_after:None});}
                let response=transport.call(&credential,spec["session_id"].as_str(),body,Bounds{idle:bounds.idle,total:remaining},rx).await?;
                Ok::<_,Failure>(serde_json::json!({"route":route.metadata(),"refreshed":refreshed,"result":response}))
            }.await;
            drop(tx);
            match result{Ok(v)=>println!("{v}"),Err(err)=>{println!("{}",err.value());return Err(err.into());}}
        }
        [arg,idle,total,cancel] if arg=="provider-ws-fixture" => {
            use freehand_native::{provider::{Bounds,Protocol,Failure},transport::{ApprovedHttpsEndpoint,Credential,HttpsTransport},websocket::{ResponsesConnection,SteerControl},steering::{SteerInput,SteeringInbox}};
            let idle=idle.parse::<u64>()?;let total=total.parse::<u64>()?;let cancel=cancel.parse::<u64>()?;
            if idle==0||total==0||idle>60_000||total>120_000{return Err("Invalid fixture deadlines".into());}
            let mut raw=Vec::new();io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("Fixture request exceeds 1 MB".into());}
            let spec:serde_json::Value=serde_json::from_slice(&raw)?;
            let bounds=Bounds{idle:std::time::Duration::from_millis(idle),total:std::time::Duration::from_millis(total)};
            let (tx,rx)=tokio::sync::watch::channel(false);
            if cancel!=0{let tx=tx.clone();tokio::spawn(async move{tokio::time::sleep(std::time::Duration::from_millis(cancel)).await;let _=tx.send(true);});}
            let mut checkpoints=Vec::new();
            let mut journal_id:Option<String>=None;
            let outcome=async {
                let conf=|message:&str|Failure{kind:"Configuration",message:message.to_owned(),status:None,code:None,retry_after:None};
                if spec["body"]["model"]!="offline-fixture"{return Err(conf("only the offline fixture model is allowed"));}
                let endpoint=ApprovedHttpsEndpoint::new(spec["base"].as_str().ok_or_else(||conf("missing fixture base"))?,
                    spec["approved_origin"].as_str().ok_or_else(||conf("missing fixture origin"))?,Protocol::Responses)?;
                let transport=HttpsTransport::local_test(endpoint,spec["ca_pem"].as_str().ok_or_else(||conf("missing test CA"))?.as_bytes(),bounds.idle)?;
                let secret=spec["token"].as_str().unwrap_or("");
                let credential=match spec["auth"].as_str(){
                    None|Some("none") if secret.is_empty()=>Credential::None,
                    Some("bearer") if secret.starts_with("fixture-")=>Credential::Bearer(secret.to_owned()),
                    _=>return Err(conf("WebSocket fixture accepts synthetic bearer only")),
                };
                let mut session=ResponsesConnection::new(&transport,&credential,spec["session_id"].as_str())?;
                let repeat=spec["repeat"].as_u64().unwrap_or(1);
                if !(1..=3).contains(&repeat){return Err(conf("invalid fixture repeat"));}
                let mut results=Vec::new();
                if let Some(steers)=spec.get("steers") {
                    if repeat!=1{return Err(conf("steering fixture runs one chain"));}
                    let steers=steers.as_array().filter(|a|a.len()<=64).ok_or_else(||conf("invalid steering fixture"))?;
                    let mut inbox=if let Some(snapshot)=spec.get("restore") {
                        SteeringInbox::restore(snapshot)?
                    } else {SteeringInbox::default()};
                    if !secret.is_empty()&&inbox.contains_secret(secret){return Err(conf("fixture secret in restored inbox"));}
                    let mut journal=if let Some(path)=spec["journal_root"].as_str(){
                        let mut lab=freehand_native::lab::Lab::open(std::path::Path::new(path))
                            .map_err(|_|conf("invalid marked steering lab"))?;
                        let id=if let Some(id)=spec["journal_session"].as_str(){id.to_owned()}else{lab.create().map_err(|_|conf("could not create steering lab session"))?};
                        journal_id=Some(id.clone());
                        lab.begin_agent(&id,"Steering fixture test").map_err(|_|Failure{kind:"Ambiguous",message:"session steering journal needs reconciliation".into(),status:None,code:None,retry_after:None})?;
                        Some((lab,id))
                    }else{None};
                    let mut persist=|snapshot:&serde_json::Value| {
                        if !secret.is_empty()&&snapshot.to_string().contains(secret) {
                            return Err(conf("fixture secret in checkpoint"));
                        }
                        if spec["fail_persist_at"].as_u64()==Some(checkpoints.len() as u64){
                            return Err(Failure{kind:"Storage",message:"synthetic checkpoint failure".into(),status:None,code:None,retry_after:None});
                        }
                        if let Some((lab,id))=&mut journal{
                            lab.checkpoint_steering(id,snapshot).map_err(|_|Failure{kind:"Storage",message:"could not commit steering journal".into(),status:None,code:None,retry_after:None})?;
                        }
                        checkpoints.push(snapshot.clone());Ok(())
                    };
                    let (sender,mut receiver)=tokio::sync::mpsc::channel(64);
                    let mut later=Vec::new();
                    for item in steers {
                        let input=SteerInput{id:item["id"].as_str().ok_or_else(||conf("invalid steer ID"))?.into(),
                            text:item["text"].as_str().ok_or_else(||conf("invalid steer text"))?.into()};
                        if !secret.is_empty()&&(input.id.contains(secret)||input.text.contains(secret)){return Err(conf("fixture secret in steering input"));}
                        let delay=item["delay_ms"].as_u64().unwrap_or(0);
                        if delay>60_000{return Err(conf("invalid steer delay"));}
                        if delay==0 {inbox.enqueue(input,&mut persist)?;} else {later.push((delay,input));}
                    }
                    later.sort_by_key(|(delay,_)|*delay);
                    tokio::spawn(async move{
                        let start=tokio::time::Instant::now();
                        for (delay,input) in later {
                            tokio::time::sleep_until(start+std::time::Duration::from_millis(delay)).await;
                            if sender.send(input).await.is_err(){break;}
                        }
                    });
                    let result=session.call_steered(spec["body"].clone(),bounds,rx.clone(),SteerControl{inbox:&mut inbox,receiver:&mut receiver,persist:&mut persist}).await?;
                    results.push(result);
                    return Ok(serde_json::json!({"results":results,"checkpoints":checkpoints,"journal_session":journal_id}));
                }
                for _ in 0..repeat {
                    results.push(session.call(spec["body"].clone(),bounds,rx.clone()).await?);
                }
                Ok(serde_json::json!(results))
            }.await;
            drop(tx);
            match outcome{Ok(result)=>println!("{result}"),Err(err)=>{let mut error=err.value();if spec.get("steers").is_some(){error["checkpoints"]=serde_json::json!(checkpoints);error["journal_session"]=serde_json::json!(journal_id);}println!("{error}");return Err(err.into());}}
        }
        [arg,protocol,idle,total,cancel] if arg=="provider-tls-fixture" => {
            use freehand_native::{provider::{Bounds,Protocol,Failure},transport::{ApprovedHttpsEndpoint,Credential,HttpsTransport}};
            let protocol=match protocol.as_str(){"responses"=>Protocol::Responses,"chat"=>Protocol::Chat,"anthropic"=>Protocol::Anthropic,_=>return Err("Invalid fixture protocol".into())};
            let idle=idle.parse::<u64>()?;let total=total.parse::<u64>()?;let cancel=cancel.parse::<u64>()?;
            if idle==0||total==0||idle>60_000||total>120_000{return Err("Invalid fixture deadlines".into());}
            let mut raw=Vec::new();io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("Fixture request exceeds 1 MB".into());}
            let spec:serde_json::Value=serde_json::from_slice(&raw)?;
            let bounds=Bounds{idle:std::time::Duration::from_millis(idle),total:std::time::Duration::from_millis(total)};
            let (tx,rx)=tokio::sync::watch::channel(false);
            if cancel!=0{let tx=tx.clone();tokio::spawn(async move{tokio::time::sleep(std::time::Duration::from_millis(cancel)).await;let _=tx.send(true);});}
            let outcome=async {
                let conf=|message:&str|Failure{kind:"Configuration",message:message.to_owned(),status:None,code:None,retry_after:None};
                if spec["body"]["model"]!="offline-fixture"{return Err(conf("only the offline fixture model is allowed"));}
                let endpoint=ApprovedHttpsEndpoint::new(spec["base"].as_str().ok_or_else(||conf("missing fixture base"))?,
                    spec["approved_origin"].as_str().ok_or_else(||conf("missing fixture origin"))?,protocol)?;
                let transport=HttpsTransport::local_test(endpoint,spec["ca_pem"].as_str().ok_or_else(||conf("missing test CA"))?.as_bytes(),bounds.idle)?;
                let secret=spec["token"].as_str().unwrap_or("");
                // Never accept an actual application credential through the fixture CLI.
                let credential=match spec["auth"].as_str(){
                    None|Some("none") if secret.is_empty()=>Credential::None,
                    Some("bearer") if secret.starts_with("fixture-")=>Credential::Bearer(secret.to_owned()),
                    Some("anthropic-key") if secret.starts_with("fixture-")=>Credential::AnthropicKey(secret.to_owned()),
                    _=>return Err(conf("TLS fixture accepts synthetic credentials only")),
                };
                transport.call(&credential,spec["session_id"].as_str(),spec["body"].clone(),bounds,rx).await
            }.await;
            drop(tx);
            match outcome{Ok(result)=>println!("{result}"),Err(err)=>{println!("{}",err.value());return Err(err.into());}}
        }
        [arg,port,idle,total,cancel] if matches!(arg.as_str(),"provider-fixture"|"provider-chat-fixture"|"provider-anthropic-fixture") => {
            let port=port.parse::<u16>()?;
            let idle=idle.parse::<u64>()?;
            let total=total.parse::<u64>()?;
            let cancel=cancel.parse::<u64>()?;
            if idle==0||total==0||idle>60_000||total>120_000{return Err("Invalid fixture deadlines".into());}
            let mut raw=Vec::new();
            io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("Fixture request exceeds 1 MB".into());}
            let body=serde_json::from_slice(&raw)?;
            let (tx,rx)=tokio::sync::watch::channel(false);
            let cancel_tx=tx.clone();
            if cancel!=0{
                tokio::spawn(async move{tokio::time::sleep(std::time::Duration::from_millis(cancel)).await;let _=cancel_tx.send(true);});
            }
            let bounds=freehand_native::provider::Bounds{idle:std::time::Duration::from_millis(idle),total:std::time::Duration::from_millis(total)};
            let protocol=match arg.as_str(){"provider-chat-fixture"=>freehand_native::provider::Protocol::Chat,"provider-anthropic-fixture"=>freehand_native::provider::Protocol::Anthropic,_=>freehand_native::provider::Protocol::Responses};
            let outcome=freehand_native::provider::call_protocol_fixture(protocol,port,body,bounds,rx).await;
            drop(tx);
            match outcome{
                Ok(result)=>println!("{result}"),
                Err(err)=>{println!("{}",err.value());return Err(err.into());}
            }
        }
        [arg,protocol,port,rounds,cancel] if arg=="agent-fixture" => {
            let protocol=match protocol.as_str(){"responses"=>freehand_native::provider::Protocol::Responses,"chat"=>freehand_native::provider::Protocol::Chat,"anthropic"=>freehand_native::provider::Protocol::Anthropic,_=>return Err("Invalid fixture protocol".into())};
            let mut raw=Vec::new();io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("Fixture input exceeds 1 MB".into());}
            let input=serde_json::from_slice(&raw)?;
            let (tx,rx)=tokio::sync::watch::channel(false);
            let cancel=cancel.parse::<u64>()?;
            if cancel>0{let tx=tx.clone();tokio::spawn(async move{tokio::time::sleep(std::time::Duration::from_millis(cancel)).await;let _=tx.send(true);});}
            let outcome=freehand_native::agent_fixture::run(protocol,port.parse()?,input,rounds.parse()?,freehand_native::provider::Bounds::default(),rx).await;
            drop(tx);
            match outcome{Ok(result)=>println!("{result}"),Err(err)=>{println!("{}",err.value());return Err(err.into());}}
        }
        [arg,protocol] if arg=="repair-fixture" => {
            let protocol=match protocol.as_str(){"responses"=>freehand_native::provider::Protocol::Responses,"chat"=>freehand_native::provider::Protocol::Chat,"anthropic"=>freehand_native::provider::Protocol::Anthropic,_=>return Err("Invalid fixture protocol".into())};
            let mut raw=Vec::new();io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("Fixture input exceeds 1 MB".into());}
            let input:serde_json::Value=serde_json::from_slice(&raw)?;
            let items=input["items"].as_array().ok_or("history must be an array")?.clone();
            let text=input["text"].as_str().ok_or("missing repair text")?;
            let (items,repaired)=freehand_native::agent_fixture::repair(protocol,items,text)?;
            println!("{}",serde_json::json!({"items":items,"repaired":repaired}));
        }
        _ => return Err("Usage: freehand-native --version | plan-import-snapshot <detached-snapshot> <session-id> <new-lab> | import-snapshot <detached-snapshot> <session-id> <new-lab> <reviewed-digest> --operator-approved-import | plan-import-sessions <detached-snapshot> <new-lab> <session-id>... | import-sessions <detached-snapshot> <new-lab> <reviewed-digest> --operator-approved-import <session-id>... | inspect-history | build-responses-request | build-chat-request | build-anthropic-request | web-fixture | web-sessions <snapshot-directory> | sandbox-check --operator-approved-sandbox | web/terminal/ask/acp-connected-shell <state> <auth> <root> <origin> <connection-or-> --operator-approved-live --operator-approved-workspace --operator-approved-sandbox | web-connected-text <private-state-dir> <private-auth-home> <approved-origin> <connection-id-or-> --operator-approved-live (optional --operator-approved-quota ABS_CODEX ABS_CODEX_HOME) | quota-connected <same arguments with quota approval> | web-api-key-text/terminal-api-key-text/ask-api-key-text <state> <auth> <origin> <connection-or-> --operator-approved-api-key [session for ask] | web-api-key-workspace/terminal-api-key-workspace/ask-api-key-workspace/acp-api-key-workspace <state> <auth> <root> <origin> <connection-or-> --operator-approved-api-key --operator-approved-workspace [session for ask] | acp-connected-workspace <state> <auth> <root> <origin> <connection-or-> --operator-approved-live --operator-approved-workspace | terminal-connected-text <state> <auth> <origin> <connection-or-> --operator-approved-live | terminal-connected-workspace <state> <auth> <root> <origin> <connection-or-> --operator-approved-live --operator-approved-workspace | ask-connected-text <state> <auth> <origin> <connection-or-> --operator-approved-live [session] | ask-bound-fixture <state> <marked-auth-dir> <spec-file> [session] | web-connected-workspace <state> <auth> <root> <origin> <connection-or-> --operator-approved-live --operator-approved-workspace | ask-connected-workspace <same arguments> [session] | web-bound-workspace-fixture <state> <auth> <marked-root> | ask-bound-workspace-fixture <state> <auth> <marked-root> <spec-file> [session] | web-bound-fixture <private-state-dir> <marked-auth-dir> | web-lab <dedicated-directory> | web-lab-ws <dedicated-directory> | web-lab-git <dedicated-directory> <approved-repo> | web-lab-projects <dedicated-directory> <approved-project>... | web-lab-quota <dedicated-dir> <auth-fixture-dir> <timeout-ms> | web-lab-provider <dedicated-directory> <port> | web-lab-agent <dedicated-directory> <port> | web-lab-workspace <dedicated-directory> <port> --operator-approved | web-lab-process <dedicated-directory> <port> | process-fixture <empty-dir> <cancel-ms> | bash-fixture <empty-dir> <cancel-ms> --operator-approved | agent-fixture <protocol> <port> <rounds> <cancel-ms> | repair-fixture <protocol> | inspect-config <absolute-private-home> <approved-origin> [connection] | inspect-session-route | inspect-auth-route | web-account-manager <private-auth-home> --operator-approved-oauth | accounts-native <private-auth-home> | login-native <private-auth-home> --operator-approved-oauth --new-account | login-native <private-auth-home> --operator-approved-oauth --account SUBJECT | select-native <private-auth-home> --operator-approved-oauth SUBJECT | logout-native <private-auth-home> --operator-approved-oauth SUBJECT | auth-lab-init <empty-dir> | auth-lab-login <dir> <total-ms> <cancel-ms> | auth-lab-revoke <dir> <total-ms> <cancel-ms> | auth-lab-call <dir> <idle-ms> <total-ms> <cancel-ms> | provider-ws-fixture <idle-ms> <total-ms> <cancel-ms> | provider-tls-fixture <protocol> <idle-ms> <total-ms> <cancel-ms> | provider-fixture | provider-chat-fixture | provider-anthropic-fixture <port> <idle-ms> <total-ms> <cancel-ms>".into()),
    }
    Ok(())
}

fn read_fixture_spec(spec_file: &str) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let path = std::path::Path::new(spec_file);
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err("fixture specification must be a regular file".into());
    }
    let mut raw = Vec::new();
    std::fs::File::open(path)?
        .take(131073)
        .read_to_end(&mut raw)?;
    if raw.len() > 131072 {
        return Err("bound fixture exceeds limit".into());
    }
    Ok(serde_json::from_slice(&raw)?)
}
