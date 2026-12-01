//! A tiny HTTP abstraction, so the Web API client, the OAuth flow and file transfers can be
//! tested against scripted responses without a network.
//!
//! The real implementation is blocking `ureq` with rustls. HTTP statuses are never turned into
//! errors here: Slack answers `429` with a `Retry-After` header and most failures as
//! `200 {"ok":false,"error":"..."}`; callers decide what a status means.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, Result};

/// User agent for every request.
pub const USER_AGENT: &str = concat!("natter/", env!("CARGO_PKG_VERSION"));

/// Largest body we read into memory (file previews and uploads included).
pub const MAX_BODY: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Body {
    Empty,
    /// `application/x-www-form-urlencoded`
    Form(Vec<(String, String)>),
    /// Raw bytes with a content type (file uploads).
    Bytes {
        content_type: String,
        data: Vec<u8>,
    },
}

/// One request.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            body: Body::Empty,
        }
    }

    pub fn post_form<K: AsRef<str>, V: AsRef<str>>(
        url: impl Into<String>,
        form: &[(K, V)],
    ) -> Self {
        Self {
            method: Method::Post,
            url: url.into(),
            headers: Vec::new(),
            body: Body::Form(
                form.iter()
                    .map(|(k, v)| (k.as_ref().to_string(), v.as_ref().to_string()))
                    .collect(),
            ),
        }
    }

    pub fn post_bytes(url: impl Into<String>, content_type: &str, data: Vec<u8>) -> Self {
        Self {
            method: Method::Post,
            url: url.into(),
            headers: Vec::new(),
            body: Body::Bytes {
                content_type: content_type.to_string(),
                data,
            },
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    pub fn header_value(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn form_value(&self, name: &str) -> Option<&str> {
        match &self.body {
            Body::Form(form) => form
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str()),
            _ => None,
        }
    }

    /// The path of the URL without host and query: `/api/chat.postMessage`.
    pub fn path(&self) -> &str {
        let rest = self
            .url
            .split_once("://")
            .map(|(_, r)| r)
            .unwrap_or(&self.url);
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        rest.find('/').map(|i| &rest[i..]).unwrap_or("/")
    }
}

/// Requests carry tokens (headers, form fields): never print them.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:?} {} (headers and body redacted)",
            self.method,
            self.path()
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    pub status: u16,
    /// Header names are lower-case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(&self.body).context("parse JSON response")
    }
}

/// Anything that can perform a [`Request`]. Network failures are `Err`; any HTTP status is `Ok`.
pub trait Http: Send + Sync {
    fn send(&self, req: &Request) -> Result<Response>;
}

impl<T: Http + ?Sized> Http for Arc<T> {
    fn send(&self, req: &Request) -> Result<Response> {
        (**self).send(req)
    }
}

/// `application/x-www-form-urlencoded` / query-string encoding of one value.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Decodes `%XX` escapes and `+` (query strings from the OAuth redirect).
pub fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn encode_pairs(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// rustls client config with the Mozilla root store (webpki-roots), ring provider.
pub fn tls_config() -> Result<Arc<rustls::ClientConfig>> {
    static CFG: OnceLock<std::result::Result<Arc<rustls::ClientConfig>, String>> = OnceLock::new();
    CFG.get_or_init(|| {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map(|b| Arc::new(b.with_root_certificates(roots).with_no_client_auth()))
            .map_err(|e| e.to_string())
    })
    .clone()
    .map_err(|e| anyhow::anyhow!("TLS setup: {e}"))
}

/// The real thing: blocking `ureq`, rustls, 30 s timeout, statuses are not errors.
pub struct UreqHttp {
    agent: ureq::Agent,
}

impl Default for UreqHttp {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .timeout_global(Some(Duration::from_secs(60)))
            .timeout_connect(Some(Duration::from_secs(15)))
            .http_status_as_error(false)
            .build()
            .into();
        Self { agent }
    }
}

impl Http for UreqHttp {
    fn send(&self, req: &Request) -> Result<Response> {
        let path = req.path().to_string();
        let mut resp = match (&req.method, &req.body) {
            (Method::Get, _) => {
                let mut b = self.agent.get(&req.url);
                for (k, v) in &req.headers {
                    b = b.header(k, v);
                }
                b.call()
            }
            (Method::Post, body) => {
                let mut b = self.agent.post(&req.url);
                for (k, v) in &req.headers {
                    b = b.header(k, v);
                }
                match body {
                    Body::Empty => b.send_empty(),
                    Body::Form(form) => b
                        .header("Content-Type", "application/x-www-form-urlencoded")
                        .send(encode_pairs(form)),
                    Body::Bytes { content_type, data } => {
                        b.header("Content-Type", content_type).send(&data[..])
                    }
                }
            }
        }
        .with_context(|| format!("request to {path}"))?;
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| {
                Some((
                    k.as_str().to_ascii_lowercase(),
                    v.to_str().ok()?.to_string(),
                ))
            })
            .collect();
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .with_context(|| format!("read body of {path}"))?;
        Ok(Response {
            status,
            headers,
            body,
        })
    }
}

pub mod mock {
    //! Scripted responses for tests and the offline demo. Replies are queued per route (a
    //! substring of the request path, such as `conversations.history`); every request is
    //! recorded so tests can check what was sent.

    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    use anyhow::{anyhow, Result};

    use super::{Http, Request, Response};

    #[derive(Default)]
    pub struct MockHttp {
        routes: Mutex<HashMap<String, VecDeque<Result<Response, String>>>>,
        sticky: Mutex<HashMap<String, Response>>,
        requests: Mutex<Vec<Request>>,
    }

    impl MockHttp {
        pub fn new() -> Self {
            Self::default()
        }

        /// Queue one JSON reply with status 200 for requests whose path contains `route`.
        pub fn on(&self, route: &str, body: &str) -> &Self {
            self.on_response(route, Response::new(200, body.as_bytes().to_vec()))
        }

        pub fn on_status(
            &self,
            route: &str,
            status: u16,
            body: &str,
            headers: &[(&str, &str)],
        ) -> &Self {
            let mut r = Response::new(status, body.as_bytes().to_vec());
            r.headers = headers
                .iter()
                .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
                .collect();
            self.on_response(route, r)
        }

        pub fn on_response(&self, route: &str, response: Response) -> &Self {
            if let Ok(mut routes) = self.routes.lock() {
                routes
                    .entry(route.to_string())
                    .or_default()
                    .push_back(Ok(response));
            }
            self
        }

        /// A reply used for every request on `route` once the queue is empty.
        pub fn always(&self, route: &str, body: &str) -> &Self {
            if let Ok(mut s) = self.sticky.lock() {
                s.insert(
                    route.to_string(),
                    Response::new(200, body.as_bytes().to_vec()),
                );
            }
            self
        }

        pub fn network_error(&self, route: &str) -> &Self {
            if let Ok(mut routes) = self.routes.lock() {
                routes
                    .entry(route.to_string())
                    .or_default()
                    .push_back(Err("connection refused".into()));
            }
            self
        }

        pub fn requests(&self) -> Vec<Request> {
            self.requests.lock().map(|r| r.clone()).unwrap_or_default()
        }

        /// Requests whose path contains `route`.
        pub fn requests_to(&self, route: &str) -> Vec<Request> {
            self.requests()
                .into_iter()
                .filter(|r| r.path().contains(route))
                .collect()
        }

        pub fn remaining(&self) -> usize {
            self.routes
                .lock()
                .map(|r| r.values().map(|q| q.len()).sum())
                .unwrap_or(0)
        }
    }

    impl Http for MockHttp {
        fn send(&self, req: &Request) -> Result<Response> {
            if let Ok(mut r) = self.requests.lock() {
                r.push(req.clone());
            }
            let path = req.path().to_string();
            // Longest matching route wins, so `files.completeUploadExternal` and `files` can coexist.
            let mut routes = self.routes.lock().map_err(|_| anyhow!("mock poisoned"))?;
            let mut keys: Vec<&String> = routes
                .iter()
                .filter(|(k, q)| path.contains(k.as_str()) && !q.is_empty())
                .map(|(k, _)| k)
                .collect();
            keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
            if let Some(key) = keys.first().map(|k| (*k).clone()) {
                if let Some(next) = routes.get_mut(&key).and_then(|q| q.pop_front()) {
                    return next.map_err(|e| anyhow!(e));
                }
            }
            drop(routes);
            let sticky = self.sticky.lock().map_err(|_| anyhow!("mock poisoned"))?;
            let mut keys: Vec<&String> = sticky
                .keys()
                .filter(|k| path.contains(k.as_str()))
                .collect();
            keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
            if let Some(r) = keys.first().and_then(|k| sticky.get(*k)) {
                return Ok(r.clone());
            }
            Err(anyhow!("mock: unexpected request {req:?}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_encoding_roundtrip() {
        assert_eq!(
            encode("chat:write users:read"),
            "chat%3Awrite%20users%3Aread"
        );
        assert_eq!(encode("a-b_c.d~"), "a-b_c.d~");
        assert_eq!(decode("chat%3Awrite+x%20y"), "chat:write x y");
        assert_eq!(decode("%zz%"), "%zz%");
        assert_eq!(decode(&encode("ünïcode & = ?")), "ünïcode & = ?");
    }

    #[test]
    fn debug_never_shows_secrets() {
        let r = Request::post_form(
            "https://slack.com/api/auth.test?token=secret",
            &[("token", "secret")],
        )
        .header("Authorization", "Bearer secret");
        let s = format!("{r:?}");
        assert!(!s.contains("secret"), "{s}");
        assert!(s.contains("/api/auth.test"));
    }

    #[test]
    fn path_extraction() {
        assert_eq!(
            Request::get("https://slack.com/api/x.y?a=1").path(),
            "/api/x.y"
        );
        assert_eq!(Request::get("https://files.slack.com").path(), "/");
    }

    #[test]
    fn mock_prefers_longest_route_and_records() {
        let m = mock::MockHttp::new();
        m.on("files", r#"{"a":1}"#)
            .on("files.completeUploadExternal", r#"{"b":2}"#);
        let r = m
            .send(&Request::get(
                "https://slack.com/api/files.completeUploadExternal",
            ))
            .unwrap();
        assert_eq!(r.text(), r#"{"b":2}"#);
        assert_eq!(m.requests_to("files").len(), 1);
        assert!(m
            .send(&Request::get("https://slack.com/api/other"))
            .is_err());
    }
}
