//! Resolve a session's provider identity from a legacy config.json snapshot.
//! No ambient environment, credential file, network, or mutable global account.
use crate::{
    accounts::{Kind, Route},
    provider::{Failure, Protocol, Result},
};
use serde_json::{Value, json};

const ROUTING: &[&str] = &[
    "provider",
    "model",
    "reasoning_effort",
    "api_base",
    "api_key_env",
    "auth",
    "chatgpt_account",
    "gateway",
    "request_extra",
    "context_window",
    "max_output_tokens",
    "image_max_bytes",
    "model_options",
    "service_tier",
];
const LEVELS: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];

fn invalid(message: &str) -> Failure {
    Failure::new("Configuration", message)
}

fn identifier(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .ok_or_else(|| invalid("invalid connection identifier"))
}

/// Immutable, session-scoped route. The caller must acquire exactly the
/// credential identified by route (never look up the active account again).
pub struct PreparedSession {
    pub route: Route,
    pub connection_id: String,
    pub model: String,
    pub reasoning_effort: Value,
    service_tier: Option<String>,
    pub(crate) cache_enabled: bool,
    pub(crate) stream_idle_ms: u64,
}
impl PreparedSession {
    /// Only selected named profile or the active flat settings are consulted.
    /// Unsupported advanced settings fail closed rather than silently changing
    /// provider behavior. The approved origin comes from the operator boundary.
    pub fn resolve(
        settings: &Value,
        selection: &Value,
        availability: &Value,
        approved_origin: &str,
    ) -> Result<Self> {
        let root = settings
            .as_object()
            .ok_or_else(|| invalid("settings must be an object"))?;
        let sel = selection
            .as_object()
            .ok_or_else(|| invalid("selection must be an object"))?;
        if sel
            .keys()
            .any(|k| !["connection_id", "model", "reasoning_effort"].contains(&k.as_str()))
        {
            return Err(invalid("unknown selection field"));
        }
        let profiles = match root.get("connections") {
            None => serde_json::Map::new(),
            Some(v) => v
                .as_object()
                .filter(|m| m.len() <= 100)
                .ok_or_else(|| invalid("invalid connection profiles"))?
                .clone(),
        };
        for (id, profile) in &profiles {
            identifier(&json!(id))?;
            if !profile["name"].is_string() || !profile["config"].is_object() {
                return Err(invalid("invalid connection profile"));
            }
        }
        let active = root
            .get("active_connection")
            .filter(|v| !v.is_null())
            .map(identifier)
            .transpose()?;
        let requested = sel
            .get("connection_id")
            .filter(|v| !v.is_null())
            .map(identifier)
            .transpose()?;
        // The legacy Python materialize() synchronizes the active profile from
        // the flat config. Inactive profiles never inherit any flat routing key.
        let active_exists = active.filter(|id| profiles.contains_key(*id));
        let current = active_exists.unwrap_or("current");
        let id = requested.unwrap_or(current);
        let flat = requested.is_none()
            || active_exists == Some(id)
            || (profiles.is_empty() && id == "current");
        let mut cfg = if flat {
            root.iter()
                .filter(|(k, _)| ROUTING.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<serde_json::Map<_, _>>()
        } else {
            profiles
                .get(id)
                .and_then(|p| p["config"].as_object())
                .ok_or_else(|| invalid("selected connection does not exist"))?
                .clone()
        };
        // No guessing when legacy profiles collide with the synthetic default.
        if active_exists.is_none() && requested.is_none() && profiles.contains_key("current") {
            return Err(invalid(
                "select an explicit connection; active connection is ambiguous",
            ));
        }
        if cfg.keys().any(|k| !ROUTING.contains(&k.as_str())) {
            return Err(invalid("unsupported connection setting"));
        }
        for k in [
            "gateway",
            "request_extra",
            "context_window",
            "max_output_tokens",
            "image_max_bytes",
            "model_options",
        ] {
            if cfg.get(k).is_some_and(|v| !v.is_null()) {
                return Err(invalid(
                    "advanced provider settings are not supported in native routing yet",
                ));
            }
        }
        if cfg
            .get("service_tier")
            .is_some_and(|v| !v.is_null() && v != "default" && v != "standard")
        {
            return Err(invalid("non-standard service tier is not supported"));
        }
        let provider = cfg
            .get("provider")
            .filter(|v| !v.is_null())
            .map(|v| v.as_str().ok_or_else(|| invalid("invalid provider")))
            .transpose()?
            .unwrap_or("openai-responses")
            .to_owned();
        let default = match provider.as_str() {
            "openai-responses" => Some("gpt-6.1-sol"),
            "anthropic" => Some("claude-opus-5-5"),
            "openai-chat" => None,
            _ => return Err(invalid("unsupported native provider")),
        };
        cfg.insert("provider".into(), json!(provider));
        let chosen = sel
            .get("model")
            .filter(|v| !v.is_null())
            .or_else(|| cfg.get("model").filter(|v| !v.is_null()))
            .cloned()
            .or_else(|| default.map(|m| json!(m)))
            .ok_or_else(|| invalid("choose a model for this connection"))?;
        let parsed = session_config_rs::port::model_list(json!([chosen]))
            .map_err(|_| invalid("invalid model identifier"))?;
        let model = parsed["models"][0]
            .as_str()
            .ok_or_else(|| invalid("invalid model identifier"))?
            .to_owned();
        let effort = sel
            .get("reasoning_effort")
            .filter(|v| !v.is_null())
            .or_else(|| cfg.get("reasoning_effort").filter(|v| !v.is_null()))
            .cloned()
            .unwrap_or(json!("high"));
        if !effort.as_str().is_some_and(|e| LEVELS.contains(&e)) {
            return Err(invalid("unsupported native reasoning effort"));
        }
        let route = Route::plan(&Value::Object(cfg.clone()), availability, approved_origin)?;
        if route.kind == Kind::None
            && (!matches!(route.protocol, Protocol::Chat)
                || cfg.get("auth") != Some(&json!("none")))
        {
            return Err(Failure::new(
                "NeedLogin",
                "selected connection needs explicit authentication",
            ));
        }
        let base = cfg
            .get("api_base")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(match route.protocol {
                Protocol::Responses => "https://api.openai.com/v1",
                Protocol::Anthropic => "https://api.anthropic.com",
                Protocol::Chat => "",
            });
        // Use the original catalog's service matching, not a provider-wide
        // table that would apply official effort limits to arbitrary gateways.
        let catalog: Value =
            serde_json::from_str(include_str!("../../../src/freehand/model-metadata.json"))
                .map_err(|_| invalid("invalid bundled model catalog"))?;
        let levels = modelmetadata_rs::port::efforts(
            json!([catalog["efforts"]]),
            json!(base),
            model.clone(),
        )
        .map_err(|_| invalid("invalid model effort catalog"))?
        .unwrap_or_else(|| LEVELS[1..].iter().map(|s| s.to_string()).collect());
        let reasoning_effort = session_config_rs::port::fit_effort(
            effort,
            levels,
            LEVELS.iter().map(|s| s.to_string()).collect(),
            "high".into(),
        )
        .map_err(|_| invalid("invalid model effort"))?;
        let service_tier = cfg
            .get("service_tier")
            .and_then(Value::as_str)
            .map(|_| "default".to_string());
        // The original runtime stores cache affinity as a global preference,
        // not a connection identifier. Default on; honor an explicit opt-out.
        let cache_enabled = match root.get("prompt_cache_key") {
            None => true,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| invalid("invalid prompt cache preference"))?,
        };
        let stream_idle_ms = match root.get("stream_idle_timeout_ms").filter(|v| !v.is_null()) {
            None => 300_000,
            Some(v) => v
                .as_u64()
                .filter(|n| (1..=600_000).contains(n))
                .ok_or_else(|| invalid("invalid native stream idle timeout"))?,
        };
        Ok(Self {
            route,
            connection_id: id.to_owned(),
            model,
            reasoning_effort,
            service_tier,
            cache_enabled,
            stream_idle_ms,
        })
    }

    /// Bind the cost/reasoning fields to the immutable session before credential acquisition.
    /// Existing caller fields must agree with the provider-specific builder. Missing fields are filled.
    pub fn prepare_request(&self, body: &mut Value) -> Result<()> {
        if body["model"].as_str() != Some(&self.model) {
            return Err(invalid("request model does not match the pinned session"));
        }
        let expected = crate::build_other_request(
            self.route.protocol,
            json!({
                "model":self.model, "effort":self.reasoning_effort,
                "host":self.route.endpoint.url().host_str().unwrap_or(""),
                "service_tier":self.service_tier,
            }),
        )
        .map_err(|_| invalid("cannot build pinned provider controls"))?;
        // Every field that can alter the selected cost or thinking policy is either
        // generated by the existing provider builder or must be absent.
        let fields = [
            "reasoning",
            "reasoning_effort",
            "thinking",
            "enable_thinking",
            "output_config",
            "service_tier",
            "max_output_tokens",
            "max_completion_tokens",
            "max_tokens",
        ];
        let object = body
            .as_object_mut()
            .ok_or_else(|| invalid("invalid request body"))?;
        for key in fields {
            let want = expected.get(key);
            if let Some(given) = object.get(key)
                && Some(given) != want
            {
                return Err(invalid("request controls do not match the pinned session"));
            }
        }
        for key in fields {
            if let Some(want) = expected.get(key) {
                object.insert(key.to_owned(), want.clone());
            }
        }
        Ok(())
    }

    pub fn metadata(&self) -> Value {
        json!({"connection_id":self.connection_id,"model":self.model,
            "reasoning_effort":self.reasoning_effort,"route":self.route.metadata()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_protocols_derive_controls_and_reject_drift() {
        for (provider, base, origin, model, variable, key) in [
            (
                "openai-responses",
                "https://api.openai.com/v1",
                "https://api.openai.com",
                "gpt-6.3-astra",
                "OPENAI_API_KEY",
                "reasoning",
            ),
            (
                "openai-chat",
                "https://example.invalid/v1",
                "https://example.invalid",
                "gpt-6.2-sol",
                "CUSTOM_KEY",
                "reasoning_effort",
            ),
            (
                "anthropic",
                "https://api.anthropic.com",
                "https://api.anthropic.com",
                "claude-opus-5-5",
                "ANTHROPIC_API_KEY",
                "output_config",
            ),
        ] {
            let prepared = PreparedSession::resolve(
                &json!({"provider":provider,"api_base":base,"model":model,"auth":"api_key",
                    "api_key_env":variable,"reasoning_effort":"high"}),
                &json!({}),
                &json!({"available_keys":[variable]}),
                origin,
            )
            .unwrap();
            let mut body = json!({"model":model});
            prepared.prepare_request(&mut body).unwrap();
            assert!(body.get(key).is_some(), "{provider} did not generate {key}");
            let mut bad = body.clone();
            bad[key] = json!("unexpected");
            assert!(prepared.prepare_request(&mut bad).is_err());
            let mut paid = body.clone();
            paid["service_tier"] = json!("priority");
            assert!(prepared.prepare_request(&mut paid).is_err());
        }
    }
}
