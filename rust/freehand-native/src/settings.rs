//! Native offline settings and connection metadata. No credentials, endpoint calls or provider selection.
use serde_json::{Value, json};
use std::{io, sync::OnceLock};

const PROVIDERS: &[&str] = &["openai-responses", "openai-chat", "anthropic"];
const LEVELS: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];
const DEFAULT_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const GENERAL: &[&str] = &[
    "show_thinking",
    "web_theme",
    "notify",
    "progress_updates",
    "next_question",
];

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}
fn not_found() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "Unknown preview connection")
}
fn conflict(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, msg)
}
fn fields(v: &Value, allowed: &[&str]) -> io::Result<()> {
    if v.as_object()
        .is_none_or(|o| o.keys().any(|k| !allowed.contains(&k.as_str())))
    {
        return Err(bad("Unknown or unsafe preview setting"));
    }
    Ok(())
}
fn short_text(v: &Value, max: usize) -> io::Result<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(|| bad("Invalid preview label"))
}
fn model_list(v: &Value) -> io::Result<Vec<String>> {
    if v.as_array()
        .is_none_or(|a| a.iter().any(|x| !x.is_string()))
    {
        return Err(bad("Model IDs must be strings"));
    }
    let p = session_config_rs::port::model_list(v.clone()).map_err(io::Error::other)?;
    if let Some(e) = p["error"].as_str() {
        return Err(bad(e));
    }
    p["models"]
        .as_array()
        .ok_or_else(|| bad("Invalid model list"))?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| bad("Invalid model ID"))
        })
        .collect()
}
fn model(v: &Value) -> io::Result<String> {
    model_list(&json!([v]))?
        .into_iter()
        .next()
        .ok_or_else(|| bad("Choose a model"))
}
fn provider(v: &Value) -> io::Result<&str> {
    v.as_str()
        .filter(|s| PROVIDERS.contains(s))
        .ok_or_else(|| bad("Unsupported preview provider"))
}
fn default_model(provider: &str) -> &str {
    if provider == "anthropic" {
        "claude-opus-5-5"
    } else {
        "gpt-6-astra"
    }
}
fn table(provider: &str) -> &str {
    if provider == "anthropic" {
        "anthropic"
    } else {
        "openai"
    }
}
fn catalog() -> &'static Value {
    static CATALOG: OnceLock<Value> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../../../src/freehand/model-metadata.json"))
            .expect("bundled model catalog")
    })
}
pub fn efforts(provider: &str, model: &str) -> io::Result<Vec<String>> {
    // Static metadata lookup only. The fixed URLs identify catalog tables, never a transport.
    let base = if provider == "anthropic" {
        "https://api.anthropic.com/v1"
    } else {
        "https://api.openai.com/v1"
    };
    let table = json!({(table(provider)):catalog()["efforts"][table(provider)].clone()});
    Ok(
        modelmetadata_rs::port::efforts(json!([table]), json!(base), model.to_owned())
            .map_err(io::Error::other)?
            .unwrap_or_else(|| DEFAULT_EFFORTS.iter().map(|s| s.to_string()).collect()),
    )
}
fn fit(effort: &Value, provider: &str, model: &str) -> io::Result<Value> {
    session_config_rs::port::fit_effort(
        effort.clone(),
        efforts(provider, model)?,
        LEVELS.iter().map(|s| s.to_string()).collect(),
        "high".into(),
    )
    .map_err(io::Error::other)
}
pub fn default_profile() -> Value {
    json!({"id":"current","name":"Account A (test)","test_account":"test-a","account_label":"Account A (test)","config":{"provider":"openai-responses","model":"gpt-6-astra","reasoning_effort":"high"},"models":[]})
}
pub fn new_store() -> Value {
    json!({"schema":1,"values":{},"active":"current","items":[default_profile()],"accounts":[{"id":"test-a","label":"Account A (test)"}]})
}
fn valid_general(k: &str, v: &Value) -> bool {
    v.is_null() && GENERAL.contains(&k)
        || match k {
            "show_thinking" => matches!(v.as_str(), Some("titles" | "full" | "off")),
            "web_theme" => matches!(v.as_str(), Some("system" | "dark" | "light")),
            "notify" => matches!(v.as_str(), Some("bell" | "system" | "off")),
            "progress_updates" | "next_question" => v.is_boolean(),
            _ => false,
        }
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn validate_config(c: &Value) -> io::Result<Value> {
    fields(c, &["provider", "model", "reasoning_effort"])?;
    let p = provider(&c["provider"])?;
    let m = if c["model"].is_null() {
        default_model(p).to_owned()
    } else {
        model(&c["model"])?
    };
    let eff = c.get("reasoning_effort").unwrap_or(&Value::Null);
    if !eff.is_null() && !eff.as_str().is_some_and(|e| LEVELS.contains(&e)) {
        return Err(bad("Invalid reasoning effort"));
    }
    let eff = fit(
        &if eff.is_null() {
            json!("high")
        } else {
            eff.clone()
        },
        p,
        &m,
    )?;
    Ok(json!({"provider":p,"model":m,"reasoning_effort":eff}))
}
pub fn validate_profile(p: &Value) -> io::Result<()> {
    fields(
        p,
        &[
            "id",
            "name",
            "config",
            "models",
            "test_account",
            "account_label",
        ],
    )?;
    if !p["test_account"].is_null()
        && (!p["test_account"].as_str().is_some_and(valid_id)
            || short_text(&p["account_label"], 80)? != p["account_label"])
    {
        return Err(bad("Invalid synthetic account binding"));
    }
    if p["test_account"].is_null() && !p["account_label"].is_null() {
        return Err(bad("Missing synthetic account ID"));
    }
    if !p["id"].as_str().is_some_and(valid_id)
        || short_text(&p["name"], 80)? != p["name"]
        || validate_config(&p["config"])? != p["config"]
        || json!(model_list(&p["models"])?) != p["models"]
    {
        return Err(bad("Invalid preview profile"));
    }
    Ok(())
}
pub fn validate_store(s: &Value) -> io::Result<()> {
    fields(s, &["schema", "values", "active", "items", "accounts"])?;
    let accounts = s["accounts"]
        .as_array()
        .filter(|a| a.len() <= 100)
        .ok_or_else(|| bad("Invalid test account list"))?;
    let mut account_ids = std::collections::HashSet::new();
    for a in accounts {
        fields(a, &["id", "label"])?;
        if !a["id"].as_str().is_some_and(valid_id)
            || short_text(&a["label"], 80)? != a["label"]
            || !account_ids.insert(a["id"].as_str().unwrap())
        {
            return Err(bad("Invalid synthetic account"));
        }
    }
    if s["schema"] != 1
        || s["values"]
            .as_object()
            .is_none_or(|o| o.iter().any(|(k, v)| !valid_general(k, v)))
    {
        return Err(bad("Invalid preview settings store"));
    }
    let rows = s["items"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 100)
        .ok_or_else(|| bad("Invalid profile list"))?;
    let mut ids = std::collections::HashSet::new();
    for p in rows {
        validate_profile(p)?;
        if let Some(account) = p["test_account"].as_str()
            && !accounts
                .iter()
                .any(|a| a["id"] == account && a["label"] == p["account_label"])
        {
            return Err(bad("Unknown synthetic account binding"));
        }
        if !ids.insert(p["id"].as_str().unwrap()) {
            return Err(bad("Duplicate preview profile ID"));
        }
    }
    if !s["active"].as_str().is_some_and(|i| ids.contains(i)) {
        return Err(bad("No active preview profile"));
    }
    Ok(())
}
pub fn profile(s: &Value, id: Option<&str>) -> io::Result<Value> {
    let id = id.or_else(|| s["active"].as_str()).ok_or_else(not_found)?;
    s["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .cloned()
        .ok_or_else(not_found)
}
pub fn general(s: &Value) -> Value {
    json!(
        GENERAL
            .iter()
            .map(|k| (*k, s["values"][*k].clone()))
            .collect::<std::collections::BTreeMap<_, _>>()
    )
}
pub fn set_general(s: &mut Value, key: &str, v: &Value) -> io::Result<()> {
    if !valid_general(key, v) {
        return Err(bad("Unsupported setting value"));
    }
    if v.is_null() {
        s["values"].as_object_mut().unwrap().remove(key);
    } else {
        s["values"][key] = v.clone();
    }
    Ok(())
}
pub fn public_settings(s: &Value) -> io::Result<Value> {
    let p = profile(s, None)?;
    Ok(
        json!({"native_offline":true,"version":crate::version(),"credentials":[],"signin":{},"provider":"offline-fixture","model":p["config"]["model"],"current":"TEST · Offline preview","gateway":false,"api_base":null,"connection_name":p["name"],"connection_credential":{"ready":true,"source":"TEST only","saved":false},"values":general(s),"mcp":[],"skills":[],"instructions":null,"home":"","paths":{"config":"Native preview lab","sessions":"Native preview lab"}}),
    )
}
pub fn connections(s: &Value) -> Value {
    let items = s["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let mut item = p.clone();
            item["credential"] =
                json!({"ready":true,"source":"TEST only","saved":false,"variable":""});
            item["default_model"] = p["config"]["model"].clone();
            if p["models"].as_array().unwrap().is_empty() {
                item["models"] = Value::Null;
            }
            item
        })
        .collect::<Vec<_>>();
    json!({"native_offline":true,"active":s["active"],"items":items,"presets":[],"chatgpt_accounts":[],"test_accounts":s["accounts"]})
}
pub fn models(p: &Value) -> io::Result<Value> {
    validate_profile(p)?;
    let config = &p["config"];
    let provider = config["provider"].as_str().unwrap();
    let current = config["model"].as_str().unwrap();
    let mut models = model_list(&p["models"])?;
    if models.is_empty() {
        models = catalog()["efforts"][table(provider)]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
    }
    if !models.iter().any(|m| m == current) {
        models.insert(0, current.to_owned());
    }
    let mut per = serde_json::Map::new();
    for name in &models {
        per.insert(name.clone(), json!(efforts(provider, name)?));
    }
    Ok(
        json!({"models":models,"current":current,"models_scope":format!("native-preview:{}",p["id"].as_str().unwrap()),"efforts":per,"native_offline":true}),
    )
}
pub fn mutate(s: &mut Value, d: &Value) -> io::Result<Value> {
    // No API key fields, URLs, auth mode or secrets are accepted (including null).
    fields(
        d,
        &[
            "session",
            "operation",
            "id",
            "name",
            "config",
            "default",
            "models",
            "model",
            "confirm",
            "test_account",
        ],
    )?;
    let op = d
        .get("operation")
        .map_or(Some("save"), Value::as_str)
        .ok_or_else(|| bad("Invalid operation"))?;
    let supplied = d.get("id").filter(|v| !v.is_null());
    let id = if let Some(v) = supplied {
        let id = v
            .as_str()
            .filter(|s| valid_id(s))
            .ok_or_else(|| bad("Invalid profile ID"))?;
        profile(s, Some(id))?;
        id.to_owned()
    } else {
        crate::token()?[..12].to_owned()
    };
    for flag in ["default", "confirm"] {
        if d.get(flag).is_some_and(|v| !v.is_boolean()) {
            return Err(bad("Invalid boolean flag"));
        }
    }
    match op {
        "save" => {
            let name = short_text(&d["name"], 80)?;
            let cfg = validate_config(&d["config"])?;
            let prior = s["items"]
                .as_array()
                .unwrap()
                .iter()
                .position(|p| p["id"] == id);
            let account = d
                .get("test_account")
                .cloned()
                .or_else(|| prior.map(|i| s["items"][i]["test_account"].clone()))
                .unwrap_or(Value::Null);
            let label = if account.is_null() {
                Value::Null
            } else {
                let id = account
                    .as_str()
                    .filter(|s| valid_id(s))
                    .ok_or_else(|| bad("Invalid synthetic account ID"))?;
                s["accounts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|a| a["id"] == id)
                    .ok_or_else(not_found)?["label"]
                    .clone()
            };
            let rows = s["items"].as_array_mut().unwrap();
            let mut item = json!({"id":id,"name":name,"config":cfg,"models":[],"test_account":account,"account_label":label});
            if let Some(i) = prior {
                item["models"] = rows[i]["models"].clone();
                rows[i] = item;
            } else {
                if rows.len() >= 100 {
                    return Err(bad("At most 100 preview connections"));
                }
                rows.push(item);
            }
            if d["default"] == true {
                s["active"] = json!(id);
            }
        }
        "activate" => {
            if supplied.is_none() {
                return Err(bad("Choose a connection"));
            }
            if let Some(m) = d.get("model").filter(|v| !v.is_null()) {
                let mut p = profile(s, Some(&id))?;
                set_selection(&mut p, "model", m)?;
                let row = s["items"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|p| p["id"] == id)
                    .unwrap();
                *row = p;
            }
            s["active"] = json!(id);
        }
        "models" => {
            if supplied.is_none() {
                return Err(bad("Choose a connection"));
            }
            let models = model_list(&d["models"])?;
            let row = s["items"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|p| p["id"] == id)
                .unwrap();
            row["models"] = json!(models);
        }
        "delete" => {
            if supplied.is_none() || s["active"] == id {
                return Err(conflict("Choose another default connection first"));
            }
            if d["confirm"] != true {
                return Err(bad("Confirm profile removal"));
            }
            s["items"].as_array_mut().unwrap().retain(|p| p["id"] != id);
        }
        _ => return Err(bad("Unsupported preview operation")),
    }
    validate_store(s)?;
    Ok(json!({"id":id,"ok":true,"check_required":false,"native_offline":true}))
}
pub fn mutate_account(s: &mut Value, d: &Value) -> io::Result<Value> {
    fields(d, &["session", "operation", "id", "label", "confirm"])?;
    let op = d
        .get("operation")
        .map_or(Some("save"), Value::as_str)
        .ok_or_else(|| bad("Invalid account operation"))?;
    let supplied = d.get("id").filter(|v| !v.is_null());
    let id = if let Some(v) = supplied {
        v.as_str()
            .filter(|s| valid_id(s))
            .ok_or_else(|| bad("Invalid test account ID"))?
            .to_owned()
    } else {
        format!("test-{}", &crate::token()?[..12])
    };
    let idx = s["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .position(|a| a["id"] == id);
    if supplied.is_some() && idx.is_none() {
        return Err(not_found());
    }
    match op {
        "save" => {
            let label = short_text(&d["label"], 80)?;
            let rows = s["accounts"].as_array_mut().unwrap();
            if let Some(i) = idx {
                rows[i]["label"] = json!(label);
            } else {
                if rows.len() >= 100 {
                    return Err(bad("At most 100 test accounts"));
                }
                rows.push(json!({"id":id,"label":label}));
            }
            for p in s["items"].as_array_mut().unwrap() {
                if p["test_account"] == id {
                    p["account_label"] = json!(label);
                }
            }
        }
        "delete" => {
            if idx.is_none() {
                return Err(not_found());
            }
            if d["confirm"] != true {
                return Err(bad("Confirm test account removal"));
            }
            if s["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["test_account"] == id)
            {
                return Err(conflict(
                    "Disconnect the test account from its profiles first",
                ));
            }
            s["accounts"]
                .as_array_mut()
                .unwrap()
                .retain(|a| a["id"] != id);
        }
        _ => return Err(bad("Unsupported synthetic account action")),
    }
    validate_store(s)?;
    Ok(json!({"id":id,"ok":true,"native_offline":true}))
}
pub fn set_selection(p: &mut Value, key: &str, v: &Value) -> io::Result<()> {
    validate_profile(p)?;
    let c = &mut p["config"];
    match key {
        "model" => {
            let m = model(v)?;
            let eff = fit(&c["reasoning_effort"], c["provider"].as_str().unwrap(), &m)?;
            c["model"] = json!(m);
            c["reasoning_effort"] = eff;
        }
        "reasoning_effort" => {
            if !v.as_str().is_some_and(|e| {
                efforts(
                    c["provider"].as_str().unwrap(),
                    c["model"].as_str().unwrap(),
                )
                .is_ok_and(|a| a.iter().any(|x| x == e))
            }) {
                return Err(bad("Reasoning effort unsupported by this model"));
            }
            c["reasoning_effort"] = v.clone();
        }
        _ => return Err(bad("Unsupported session selection")),
    }
    validate_profile(p)
}
pub fn session_preferences(s: &Value) -> Value {
    json!({"progress_updates":s["values"]["progress_updates"].as_bool().unwrap_or(true),"next_question":s["values"]["next_question"].as_bool().unwrap_or(false)})
}
pub fn decorate(state: &mut Value, p: &Value, prefs: &Value) -> io::Result<()> {
    validate_profile(p)?;
    let c = &p["config"];
    let id = p["id"].as_str().unwrap();
    state["model"] = c["model"].clone();
    state["reasoning_effort"] = c["reasoning_effort"].clone();
    state["efforts"] = json!(efforts(
        c["provider"].as_str().unwrap(),
        c["model"].as_str().unwrap()
    )?);
    state["default_efforts"] = json!(DEFAULT_EFFORTS);
    state["models_scope"] = json!(format!("native-preview:{id}"));
    state["connection"] = json!(id);
    state["service"] = json!(format!(
        "TEST · {} · no provider",
        p["name"].as_str().unwrap()
    ));
    state["chatgpt_account"] = Value::Null;
    state["account"] = p["account_label"]
        .as_str()
        .map_or(Value::Null, |label| json!(format!("TEST · {label}")));
    state["test_account"] = p["test_account"].clone();
    state["progress_updates"] = json!(prefs["progress_updates"].as_bool().unwrap_or(true));
    state["next_question"] = json!(prefs["next_question"].as_bool().unwrap_or(false));
    state["native_offline"] = json!(true);
    Ok(())
}
