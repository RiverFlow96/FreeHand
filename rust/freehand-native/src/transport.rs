//! Origin-bound HTTPS capability for production-shaped provider calls.
//! The CLI only exposes the restricted local test constructor, not a live provider command.
#![forbid(unsafe_code)]
use crate::provider::{self, Bounds, Failure, Protocol, Result};
use reqwest::{
    Certificate, Client, Url,
    header::{self, HeaderMap, HeaderValue},
};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::watch;

fn config(message: &'static str) -> Failure {
    Failure::new("Configuration", message)
}

/// A trusted caller must supply the exact origin it has independently authorized.
/// Userinfo, arbitrary URI queries/fragments and cross-origin targets are refused.
/// Paths may include a gateway prefix, but only the fixed protocol suffix is appended.
#[derive(Clone)]
pub struct ApprovedHttpsEndpoint {
    url: Url,
    pub(crate) protocol: Protocol,
}
pub(crate) fn approved_base(base: &str, approved_origin: &str) -> Result<Url> {
    let parse = |raw: &str| -> Result<Url> {
        if raw.len() > 4096 || raw.contains('\\') || raw.contains(['\r', '\n', '\t']) {
            return Err(config("invalid HTTPS endpoint"));
        }
        let url = Url::parse(raw).map_err(|_| config("invalid HTTPS endpoint"))?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(config(
                "HTTPS endpoint must not contain userinfo, query or fragment",
            ));
        }
        // Empty userinfo is normalized away by URL parsing. Reject it too.
        let authority = raw
            .split_once("://")
            .map(|(_, rest)| rest.split('/').next().unwrap_or(rest))
            .unwrap_or("");
        if authority.contains('@') {
            return Err(config("HTTPS endpoint must not contain userinfo"));
        }
        Ok(url)
    };
    let url = parse(base)?;
    let origin = parse(approved_origin)?;
    if origin.path() != "/" || url.origin() != origin.origin() {
        return Err(config("provider origin was not approved"));
    }
    Ok(url)
}
impl ApprovedHttpsEndpoint {
    pub fn new(base: &str, approved_origin: &str, protocol: Protocol) -> Result<Self> {
        let mut url = approved_base(base, approved_origin)?;
        let origin = url.origin();
        // Match the original Python base + suffix. Anthropic's beta SDK sends
        // /v1/messages?beta=true; its fixed nonsecret query is not caller input.
        let suffix = match protocol {
            Protocol::Responses => "/responses",
            Protocol::Chat => "/chat/completions",
            Protocol::Anthropic => "/v1/messages",
        };
        // set_path would interpret already-percent-encoded path bytes. Construct
        // by appending to the canonical serialized URL, preserving gateway paths.
        let target = format!("{}{}", url.as_str().trim_end_matches('/'), suffix);
        url = Url::parse(&target).map_err(|_| config("invalid provider path"))?;
        if url.origin() != origin {
            return Err(config("provider origin was not approved"));
        }
        if matches!(protocol, Protocol::Anthropic) {
            url.set_query(Some("beta=true"));
        }
        Ok(Self { url, protocol })
    }
    pub fn url(&self) -> &Url {
        &self.url
    }
}

/// In-memory secret supplied by a trusted account/credential boundary, never
/// derived from provider response, model data, process environment or URI.
pub enum Credential {
    None,
    Bearer(String),
    AnthropicKey(String),
}
impl Drop for Credential {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        if let Self::Bearer(s) | Self::AnthropicKey(s) = self {
            s.zeroize();
        }
    }
}
impl Credential {
    pub(crate) fn token(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Bearer(s) | Self::AnthropicKey(s) => Some(s),
        }
    }
    fn validate(&self, protocol: Protocol) -> Result<()> {
        if let Some(s) = self.token()
            && (s.is_empty() || s.len() > 8192 || !s.bytes().all(|b| (b'!'..=b'~').contains(&b)))
        {
            return Err(config("invalid credential format"));
        }
        if matches!(
            (self, protocol),
            (Self::Bearer(_), Protocol::Anthropic)
                | (Self::AnthropicKey(_), Protocol::Responses | Protocol::Chat)
        ) {
            return Err(config("authentication type does not match protocol"));
        }
        Ok(())
    }
}
pub(crate) fn uuid_header(raw: &str) -> Result<String> {
    let raw = raw
        .strip_prefix("urn:uuid:")
        .or_else(|| raw.strip_prefix("uuid:"))
        .unwrap_or(raw);
    let raw = raw
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(raw);
    let hex = raw
        .chars()
        .filter(|c| *c != '-')
        .collect::<String>()
        .to_ascii_lowercase();
    if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(config("invalid session affinity UUID"));
    }
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}
pub(crate) fn make_headers(
    endpoint: &ApprovedHttpsEndpoint,
    credential: &Credential,
    session_id: Option<&str>,
    body: &Value,
    user_agent: Option<&str>,
) -> Result<HeaderMap> {
    credential.validate(endpoint.protocol)?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let ua = user_agent.unwrap_or(concat!("freehand/", env!("CARGO_PKG_VERSION")));
    if ua.len() > 1024 {
        return Err(config("invalid user agent"));
    }
    if credential.token().is_some_and(|secret| ua.contains(secret)) {
        return Err(config("credential must not appear in user agent"));
    }
    headers.insert(
        header::USER_AGENT,
        HeaderValue::from_str(ua).map_err(|_| config("invalid user agent"))?,
    );
    match credential {
        Credential::None => {}
        Credential::Bearer(s) => {
            let bearer = zeroize::Zeroizing::new(format!("Bearer {s}"));
            let mut h =
                HeaderValue::from_str(&bearer).map_err(|_| config("invalid bearer credential"))?;
            h.set_sensitive(true);
            headers.insert(header::AUTHORIZATION, h);
        }
        Credential::AnthropicKey(s) => {
            let mut h =
                HeaderValue::from_str(s).map_err(|_| config("invalid Anthropic credential"))?;
            h.set_sensitive(true);
            headers.insert("x-api-key", h);
        }
    }
    if matches!(endpoint.protocol, Protocol::Anthropic) {
        headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
    }
    let affinity = match endpoint.protocol {
        Protocol::Responses if body.get("prompt_cache_key").is_some() => Some("session_id"),
        Protocol::Chat
            if endpoint
                .url
                .host_str()
                .is_some_and(|s| s.contains("openrouter.ai")) =>
        {
            Some("x-session-id")
        }
        _ => None,
    };
    if let Some(name) = affinity {
        let id = uuid_header(session_id.ok_or(config("session affinity requires a UUID"))?)?;
        if credential.token().is_some_and(|secret| id.contains(secret)) {
            return Err(config("credential must not appear in affinity header"));
        }
        headers.insert(
            name,
            HeaderValue::from_str(&id).map_err(|_| config("invalid session affinity UUID"))?,
        );
    }
    Ok(headers)
}
pub(crate) fn contains_secret(v: &Value, secret: &str) -> bool {
    match v {
        Value::String(s) => s.contains(secret),
        Value::Array(a) => a.iter().any(|x| contains_secret(x, secret)),
        Value::Object(o) => o
            .iter()
            .any(|(k, v)| k.contains(secret) || contains_secret(v, secret)),
        _ => false,
    }
}

/// Do not publish a suffix that could be the beginning of a header credential.
/// The provider may split an echoed token across arbitrarily small SSE deltas.
/// This guards literal echoes, not arbitrary encodings by a malicious provider.
struct BoundTextGuard<'a> {
    secret: &'a str,
    pending: zeroize::Zeroizing<String>,
}
impl<'a> BoundTextGuard<'a> {
    fn new(secret: &'a str) -> Self {
        Self {
            secret,
            pending: zeroize::Zeroizing::new(String::new()),
        }
    }
    fn push(&mut self, delta: &str, sink: &mut provider::LiveObserver<'_>) -> Result<()> {
        self.pending.push_str(delta);
        if self.pending.contains(self.secret) {
            return Err(Failure::new(
                "Protocol",
                "provider preview echoed credential material",
            ));
        }
        let bytes = self.pending.as_bytes();
        let secret = self.secret.as_bytes();
        // Credential validation guarantees nonempty printable ASCII.
        let retain = (1..=bytes.len().min(secret.len().saturating_sub(1)))
            .rev()
            .find(|&n| bytes.ends_with(&secret[..n]))
            .unwrap_or(0);
        let safe = bytes.len() - retain;
        if safe > 0 {
            sink(&self.pending[..safe])?;
            let rest = self.pending[safe..].to_owned();
            self.pending = zeroize::Zeroizing::new(rest);
        }
        Ok(())
    }
}

pub struct HttpsTransport {
    pub(crate) endpoint: ApprovedHttpsEndpoint,
    pub(crate) client: Client,
}
impl HttpsTransport {
    pub(crate) fn builder(connect: Duration) -> reqwest::ClientBuilder {
        Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .tls_backend_rustls()
            .tls_version_min(reqwest::tls::Version::TLS_1_2)
            .tls_sslkeylogfile(false)
            .connect_timeout(connect)
    }
    /// Production-capable transport with platform trust roots and direct connections.
    /// A trusted native connection is required before use.
    pub fn new(endpoint: ApprovedHttpsEndpoint, connect: Duration) -> Result<Self> {
        if connect.is_zero() {
            return Err(config("positive connect timeout required"));
        }
        let client = Self::builder(connect)
            .build()
            .map_err(|_| Failure::new("Transport", "could not initialize HTTPS client"))?;
        Ok(Self { endpoint, client })
    }
    /// Local HTTPS test only: numeric loopback, explicit dedicated test CA,
    /// no system proxy or external DNS, no other trust roots. Hostname and
    /// certificate verification remain enabled.
    pub fn local_test(
        endpoint: ApprovedHttpsEndpoint,
        ca_pem: &[u8],
        connect: Duration,
    ) -> Result<Self> {
        if endpoint.url.host_str() != Some("127.0.0.1")
            || endpoint.url.port().is_none()
            || connect.is_zero()
        {
            return Err(config(
                "TLS fixture requires an explicit numeric loopback port",
            ));
        }
        if ca_pem.len() > 64 * 1024 || ca_pem.is_empty() {
            return Err(config("invalid test trust root"));
        }
        let ca = Certificate::from_pem(ca_pem).map_err(|_| config("invalid test trust root"))?;
        let client = Self::builder(connect)
            .tls_certs_only([ca])
            .build()
            .map_err(|_| Failure::new("Transport", "could not initialize test HTTPS client"))?;
        Ok(Self { endpoint, client })
    }
    pub(crate) fn can_observe_fixture(&self, credential: &Credential, body: &Value) -> bool {
        credential.token().is_none()
            && self.endpoint.url.host_str() == Some("127.0.0.1")
            && body["model"] == "offline-fixture"
    }
    pub async fn call(
        &self,
        credential: &Credential,
        session_id: Option<&str>,
        body: Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
    ) -> Result<Value> {
        self.call_observed(credential, session_id, body, bounds, cancel, None)
            .await
    }
    pub(crate) async fn call_observed(
        &self,
        credential: &Credential,
        session_id: Option<&str>,
        body: Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
        observer: Option<&mut provider::LiveObserver<'_>>,
    ) -> Result<Value> {
        if observer.is_some() && !self.can_observe_fixture(credential, &body) {
            return Err(config(
                "live observer is limited to unauthenticated loopback fixtures",
            ));
        }
        self.call_inner(
            credential, session_id, body, bounds, cancel, observer, false,
        )
        .await
    }

    /// Only the immutable account-bound actor can invoke this path. Generic
    /// fixtures and WebSocket streaming retain their existing unauthenticated gate.
    pub(crate) async fn call_bound_observed(
        &self,
        credential: &Credential,
        session_id: Option<&str>,
        body: Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
        observer: &mut provider::LiveObserver<'_>,
    ) -> Result<Value> {
        if credential.token().is_none() {
            return Err(config(
                "bound observer requires an authenticated provider route",
            ));
        }
        credential.validate(self.endpoint.protocol)?;
        let mut guard = BoundTextGuard::new(
            credential
                .token()
                .ok_or(config("missing bound credential"))?,
        );
        let mut filtered = |delta: &str| guard.push(delta, observer);
        // Any retained partial prefix is deliberately not flushed: committed
        // assistant text comes only from the validated final response.
        self.call_inner(
            credential,
            session_id,
            body,
            bounds,
            cancel,
            Some(&mut filtered),
            true,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn call_inner(
        &self,
        credential: &Credential,
        session_id: Option<&str>,
        body: Value,
        bounds: Bounds,
        cancel: watch::Receiver<bool>,
        observer: Option<&mut provider::LiveObserver<'_>>,
        strict_usage: bool,
    ) -> Result<Value> {
        // An account secret is header-only. No raw URI, logging or payload use.
        if credential
            .token()
            .is_some_and(|secret| !secret.is_empty() && contains_secret(&body, secret))
        {
            return Err(config("credential must not appear in request body"));
        }
        let headers = make_headers(&self.endpoint, credential, session_id, &body, None)?;
        let result = provider::call_http(
            self.endpoint.protocol,
            &self.client,
            self.endpoint.url.clone(),
            headers,
            body,
            bounds,
            cancel,
            observer,
            strict_usage,
        )
        .await;
        // Defensive protection when an upstream error or response literally echoes the credential.
        // This does not make an arbitrary malicious endpoint trustworthy.
        match (result, credential.token()) {
            (Ok(v), Some(secret)) if contains_secret(&v, secret) => Err(Failure::new(
                "Protocol",
                "provider response echoed credential material",
            )),
            (Err(mut e), Some(secret)) => {
                let decoded = serde_json::from_str::<Value>(&e.message).ok();
                if e.message.contains(secret)
                    || e.code.as_ref().is_some_and(|c| c.contains(secret))
                    || decoded.as_ref().is_some_and(|v| contains_secret(v, secret))
                {
                    e.message = "provider error contained credential material".into();
                    e.code = None;
                }
                Err(e)
            }
            (other, _) => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn exact_origin_and_fixed_paths() {
        for base in [
            "http://example.test/v1",
            "https://example.test@evil.test/v1",
            "https://@example.test/v1",
            "https://example.test/v1?token=no",
            "https://example.test/v1#frag",
            "https://evil.test/v1",
            "https://example.test:444/v1",
            "https://example.test\\evil/v1",
        ] {
            assert!(
                ApprovedHttpsEndpoint::new(base, "https://example.test", Protocol::Responses)
                    .is_err()
            );
        }
        assert!(
            ApprovedHttpsEndpoint::new(
                "https://example.test/v1",
                "https://example.test/path",
                Protocol::Responses
            )
            .is_err()
        );
        let e = ApprovedHttpsEndpoint::new(
            "https://example.test/gateway/v1/",
            "https://example.test",
            Protocol::Responses,
        )
        .unwrap();
        assert_eq!(
            e.url().as_str(),
            "https://example.test/gateway/v1/responses"
        );
        let e = ApprovedHttpsEndpoint::new(
            "https://example.test/prefix",
            "https://example.test",
            Protocol::Anthropic,
        )
        .unwrap();
        assert_eq!(
            e.url().as_str(),
            "https://example.test/prefix/v1/messages?beta=true"
        );
    }
    #[test]
    fn auth_and_affinity_headers_are_protocol_specific() {
        let e = ApprovedHttpsEndpoint::new(
            "https://api.openai.com/v1",
            "https://api.openai.com",
            Protocol::Responses,
        )
        .unwrap();
        let key = Credential::Bearer("fixture-bearer-secret".into());
        let id = "AABBCCDDEEFF00112233445566778899";
        let h = make_headers(&e, &key, Some(id), &json!({"prompt_cache_key":id}), None).unwrap();
        assert!(h[header::AUTHORIZATION].is_sensitive());
        assert_eq!(h["session_id"], "aabbccdd-eeff-0011-2233-445566778899");
        assert!(make_headers(&e, &key, None, &json!({"prompt_cache_key":id}), None).is_err());
        assert!(
            !make_headers(&e, &key, None, &json!({}), None)
                .unwrap()
                .contains_key("session_id")
        );
        let e = ApprovedHttpsEndpoint::new(
            "https://openrouter.ai/api/v1",
            "https://openrouter.ai",
            Protocol::Chat,
        )
        .unwrap();
        let h = make_headers(&e, &key, Some(id), &json!({}), None).unwrap();
        assert!(h.contains_key("x-session-id"));
        let e = ApprovedHttpsEndpoint::new(
            "https://api.anthropic.com",
            "https://api.anthropic.com",
            Protocol::Anthropic,
        )
        .unwrap();
        assert!(make_headers(&e, &key, None, &json!({}), None).is_err());
        let h = make_headers(
            &e,
            &Credential::AnthropicKey("fixture-anthropic-secret".into()),
            None,
            &json!({}),
            None,
        )
        .unwrap();
        assert!(h["x-api-key"].is_sensitive());
        assert!(!h.contains_key(header::AUTHORIZATION));
        assert_eq!(h["anthropic-version"], "2023-06-01");
        assert!(
            make_headers(
                &e,
                &Credential::AnthropicKey("bad\nheader".into()),
                None,
                &json!({}),
                None
            )
            .is_err()
        );
    }
}
