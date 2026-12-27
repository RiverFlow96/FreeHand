//! Offline model metadata and effort selection, ported from FreeHand.
//! The generated PyO3 bridge is temporary; this logic has no Python dependency.
#![forbid(unsafe_code)]
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
const LIMITS: [&str; 2] = ["context_window", "max_output_tokens"];
const LEVELS: [&str; 6] = ["none", "low", "medium", "high", "xhigh", "max"];
const HOST_PROVIDERS: [(&str, &str); 13] = [
    ("api.openai.com", "openai"),
    ("chatgpt.com", "openai"),
    ("api.anthropic.com", "anthropic"),
    ("generativelanguage.googleapis.com", "google"),
    ("api.x.ai", "xai"),
    ("api.groq.com", "groq"),
    ("api.mistral.ai", "mistral"),
    ("amazonaws.com", "amazon-bedrock"),
    ("openai.azure.com", "azure"),
    ("services.ai.azure.com", "azure-cognitive-services"),
    ("services.ai.azure.com", "azure"),
    ("aiplatform.googleapis.com", "google-vertex"),
    ("aiplatform.googleapis.com", "google-vertex-anthropic"),
];
fn empty() -> Value {
    Value::Object(Map::new())
}
fn attr(value: &Value, attr: &str) -> String {
    let name = match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        _ => "object",
    };
    format!("AttributeError: '{name}' object has no attribute '{attr}'")
}
fn object(value: &Value) -> Option<&Map<String, Value>> {
    if let Some(inner) = value.get("$object") {
        return inner.as_object();
    }
    if value.as_object().is_some_and(|m| {
        m.len() == 1
            && m.keys().next().is_some_and(|k| {
                matches!(
                    k.as_str(),
                    "$int"
                        | "$num"
                        | "$tuple"
                        | "$set"
                        | "$bytes"
                        | "$dict"
                        | "$utf16"
                        | "$codepoints"
                        | "$repr"
                )
            })
    }) {
        return None;
    }
    value.as_object()
}
fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    object(v).and_then(|m| m.get(k)).unwrap_or(&Value::Null)
}
pub fn clean(value: Value) -> Result<Value, String> {
    let mut result = Map::new();
    if let Some(m) = object(&value) {
        for k in LIMITS {
            if let Some(v) = m
                .get(k)
                .filter(|v| v.as_i64().is_some_and(|n| (1..=100_000_000).contains(&n)))
            {
                result.insert(k.into(), v.clone());
            }
        }
        if let Some(a) = m
            .get("input_modalities")
            .and_then(Value::as_array)
            .filter(|a| {
                !a.is_empty() && a.iter().all(|v| v.as_str().is_some_and(|s| !s.is_empty()))
            })
        {
            let values: BTreeSet<&str> = a.iter().filter_map(Value::as_str).collect();
            result.insert("input_modalities".into(), json!(values));
        }
        if let Some(v) = m.get("reasoning").filter(|v| v.is_boolean()) {
            result.insert("reasoning".into(), v.clone());
        }
    }
    Ok(Value::Object(result))
}
pub fn capabilities(info: Value) -> Result<Value, String> {
    if object(&info).is_none() {
        return Err(attr(&info, "get"));
    }
    let limits = get(&info, "limit");
    let modalities = get(&info, "modalities");
    clean(
        json!({"context_window":get(limits,"context"),"max_output_tokens":get(limits,"output"),
        "input_modalities":get(modalities,"input"),"reasoning":get(&info,"reasoning")}),
    )
}
pub fn build(catalog: Value) -> Result<Value, String> {
    let mut groups: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for provider in object(&catalog)
        .ok_or_else(|| attr(&catalog, "values"))?
        .values()
    {
        if let Some(models) = object(get(provider, "models")) {
            for (name, info) in models {
                if !name.is_empty() && object(info).is_some() {
                    let entry = capabilities(info.clone())?;
                    if entry != empty() {
                        groups.entry(name.clone()).or_default().push(entry);
                    }
                }
            }
        }
    }
    let mut aliases: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (name, entries) in &groups {
        let bare = name.rsplit('/').next().unwrap_or("");
        if !bare.is_empty() && !groups.contains_key(bare) {
            aliases
                .entry(bare.into())
                .or_default()
                .extend(entries.clone());
        }
    }
    groups.extend(aliases);
    let mut result = Map::new();
    for (name, entries) in groups {
        let mut merged = Map::new();
        for key in LIMITS {
            if let Some(n) = entries.iter().filter_map(|v| get(v, key).as_i64()).min() {
                merged.insert(key.into(), json!(n));
            }
        }
        let mut inputs = entries
            .iter()
            .filter_map(|v| get(v, "input_modalities").as_array())
            .map(|a| a.iter().filter_map(Value::as_str).collect::<BTreeSet<_>>());
        if let Some(first) = inputs.next() {
            let all = inputs.fold(first, |a, b| a.intersection(&b).copied().collect());
            merged.insert("input_modalities".into(), json!(all));
        }
        let reasons: Vec<bool> = entries
            .iter()
            .filter_map(|v| get(v, "reasoning").as_bool())
            .collect();
        if !reasons.is_empty() {
            merged.insert("reasoning".into(), json!(reasons.iter().all(|v| *v)));
        }
        result.insert(name, clean(Value::Object(merged))?);
    }
    Ok(Value::Object(result))
}
pub fn effort_levels(options: Value) -> Result<Option<String>, String> {
    let Some(opts) = options.as_array() else {
        return Ok(None);
    };
    if opts.is_empty() {
        return Ok(Some(String::new()));
    }
    let (mut known, mut toggle) = (false, false);
    let mut levels = BTreeSet::new();
    for option in opts {
        match get(option, "type").as_str() {
            Some("effort") => {
                if let Some(vals) = get(option, "values").as_array() {
                    known = true;
                    for v in vals {
                        if let Some(s) = v.as_str().filter(|s| LEVELS.contains(s)) {
                            levels.insert(s);
                        }
                    }
                }
            }
            Some("toggle") => {
                known = true;
                toggle = true;
            }
            _ => {}
        }
    }
    if !known {
        return Ok(None);
    }
    if toggle {
        levels.insert("none");
        if levels.len() == 1 {
            levels.insert("high");
        }
    }
    Ok(Some(
        LEVELS
            .into_iter()
            .filter(|x| levels.contains(x))
            .collect::<Vec<_>>()
            .join(" "),
    ))
}
pub fn clean_efforts(value: Value) -> Result<Value, String> {
    let mut result = Map::new();
    if let Some(services) = object(&value) {
        for (service, v) in services {
            if let Some(models) = object(v) {
                let mut out = Map::new();
                for (name, levels) in models {
                    if levels
                        .as_str()
                        .is_some_and(|s| s.split_whitespace().all(|l| LEVELS.contains(&l)))
                    {
                        out.insert(name.clone(), levels.clone());
                    }
                }
                result.insert(service.clone(), Value::Object(out));
            }
        }
    }
    Ok(Value::Object(result))
}
// Match urllib.parse's host extraction (no network, no WHATWG canonicalization).
fn host(api: &str) -> Result<Option<String>, String> {
    let s = api
        .trim_start_matches(|c: char| c <= ' ')
        .replace(['\n', '\r', '\t'], "");
    let rest = if let Some((scheme, r)) = s.split_once(':') {
        if !scheme.is_empty()
            && scheme.as_bytes()[0].is_ascii_alphabetic()
            && scheme
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(&c))
        {
            r
        } else {
            &s
        }
    } else {
        &s
    };
    let Some(rest) = rest.strip_prefix("//") else {
        return Ok(None);
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('[') != authority.contains(']') {
        return Err("ValueError: Invalid IPv6 URL".into());
    }
    let raw = authority.rsplit('@').next().unwrap_or("");
    let h = if let Some((_, after)) = raw.split_once('[') {
        after.split(']').next().unwrap_or("")
    } else {
        raw.split(':').next().unwrap_or("")
    };
    if h.is_empty() {
        return Ok(None);
    }
    let (base, zone) = h.split_once('%').map_or((h, None), |(a, b)| (a, Some(b)));
    let mut result = base.to_lowercase();
    if let Some(z) = zone {
        result.push('%');
        result.push_str(z);
    }
    Ok(Some(result))
}
pub fn build_efforts(catalog: Value) -> Result<Value, String> {
    let catalog = object(&catalog).ok_or_else(|| attr(&catalog, "items"))?;
    let ordered: BTreeMap<_, _> = catalog.iter().collect();
    let mut result = Map::new();
    for (name, provider) in ordered {
        let Some(models) = object(get(provider, "models")) else {
            continue;
        };
        let service = match get(provider, "api").as_str() {
            Some(s) => host(s)?.unwrap_or_else(|| name.clone()),
            None => name.clone(),
        };
        let entries = result
            .entry(service)
            .or_insert_with(empty)
            .as_object_mut()
            .ok_or_else(|| "ValueError: invalid service map".to_owned())?;
        for (model, info) in models {
            if let Some(mut levels) = effort_levels(get(info, "reasoning_options").clone())? {
                if let Some(prior) = entries.get(model).and_then(Value::as_str) {
                    levels = prior
                        .split_whitespace()
                        .filter(|s| levels.split_whitespace().any(|x| x == *s))
                        .collect::<Vec<_>>()
                        .join(" ");
                }
                entries.insert(model.clone(), json!(levels));
            }
        }
    }
    result.retain(|_, v| v != &empty());
    Ok(Value::Object(result))
}
pub fn efforts(
    tables: Value,
    api_base: Value,
    model: String,
) -> Result<Option<Vec<String>>, String> {
    let Some(host) = host(api_base.as_str().unwrap_or(""))? else {
        return Ok(None);
    };
    let host = host.to_lowercase();
    if model.is_empty() {
        return Ok(None);
    }
    let mut services: Vec<&str> = HOST_PROVIDERS
        .iter()
        .filter(|(suffix, _)| host == *suffix || host.ends_with(&format!(".{suffix}")))
        .map(|(_, n)| *n)
        .collect();
    services.push(&host);
    let plain = model.split('@').next().unwrap_or("");
    let default = format!("{plain}@default");
    let names = [
        model.as_str(),
        plain,
        plain.rsplit('/').next().unwrap_or(""),
        default.as_str(),
    ];
    let table_values: Vec<Value> = match &tables {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.keys().map(|k| json!(k)).collect(),
        Value::String(s) => s.chars().map(|c| json!(c.to_string())).collect(),
        _ => return Err("TypeError: tables is not iterable".into()),
    };
    for table in table_values {
        if object(&table).is_none() {
            return Err(attr(&table, "get"));
        }
        for service in &services {
            let found = get(&table, service);
            for name in names {
                if let Some(v) = object(found).and_then(|m| m.get(name)) {
                    let s = v.as_str().ok_or_else(|| attr(v, "split"))?;
                    return Ok(Some(s.split_whitespace().map(str::to_owned).collect()));
                }
            }
        }
    }
    Ok(None)
}
