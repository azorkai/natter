//! Slack Web API client.
//!
//! Every call goes through [`SlackApi::call`]: a form POST to `https://slack.com/api/<method>`
//! with the token in an `Authorization: Bearer` header, client-side pacing per method tier,
//! `429`/`Retry-After` handling, and one transparent refresh when a rotating token expired.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::http::{Http, Request, Response};
use super::ratelimit::{retry_after, RateLimiter};
use super::types::{self, Conversation, Message, User};

pub const API_BASE: &str = "https://slack.com/api";

/// How many times one call is retried after a 429 before the error reaches the UI.
const MAX_RATE_RETRIES: usize = 3;

/// Errors a user can understand. `Display` is the text shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    Network(String),
    RateLimited(Duration),
    Slack {
        code: String,
        needed: Option<String>,
    },
    Http(u16),
    Parse(String),
}

impl ApiError {
    pub fn code(&self) -> Option<&str> {
        match self {
            ApiError::Slack { code, .. } => Some(code),
            _ => None,
        }
    }

    /// The token is no good any more: the user has to sign in again.
    pub fn is_auth(&self) -> bool {
        matches!(
            self.code(),
            Some(
                "invalid_auth"
                    | "not_authed"
                    | "token_revoked"
                    | "token_expired"
                    | "account_inactive"
            )
        )
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Network(e) => write!(f, "Can't reach Slack ({e}). Check your connection."),
            ApiError::RateLimited(d) => write!(
                f,
                "Slack is rate limiting requests; try again in {} s.",
                d.as_secs().max(1)
            ),
            ApiError::Http(s) => write!(f, "Slack answered with HTTP {s}."),
            ApiError::Parse(e) => write!(f, "Unexpected answer from Slack ({e})."),
            ApiError::Slack { code, needed } => {
                let text = match code.as_str() {
                    "missing_scope" => {
                        return write!(
                            f,
                            "The Slack app is missing a permission{}. Add it under OAuth & Permissions (or re-create the app from natter's manifest) and reinstall.",
                            needed.as_deref().map(|n| format!(" ({n})")).unwrap_or_default()
                        )
                    }
                    "invalid_auth" | "not_authed" => "The token was rejected. Sign in again.",
                    "token_revoked" => "This token was revoked. Sign in again.",
                    "token_expired" => "The session expired. Sign in again.",
                    "account_inactive" => "This account is deactivated.",
                    "channel_not_found" => "That conversation doesn't exist or you can't see it.",
                    "not_in_channel" => "You are not a member of this channel.",
                    "is_archived" => "This channel is archived.",
                    "msg_too_long" => "The message is too long.",
                    "cant_update_message" | "edit_window_closed" => "This message can no longer be edited.",
                    "cant_delete_message" => "You can't delete this message.",
                    "message_not_found" => "That message no longer exists.",
                    "already_reacted" => "You already reacted with that emoji.",
                    "no_reaction" => "That reaction is already gone.",
                    "invalid_name" => "Unknown emoji.",
                    "restricted_action" => "A workspace admin has restricted this action.",
                    "ekm_access_denied" => "Your workspace administrators blocked this action.",
                    "team_access_not_granted" => "The app isn't installed for this workspace.",
                    "ratelimited" => "Slack is rate limiting requests; try again shortly.",
                    "invalid_app_token" | "not_allowed_token_type" => {
                        "The app-level token (xapp-…) is invalid or lacks connections:write."
                    }
                    other => return write!(f, "Slack said: {other}"),
                };
                f.write_str(text)
            }
        }
    }
}

impl std::error::Error for ApiError {}

pub type ApiResult<T> = Result<T, ApiError>;

/// Where the user token comes from. Rotating (PKCE) sessions can refresh themselves.
pub trait TokenProvider: Send + Sync {
    fn token(&self) -> ApiResult<String>;
    /// Slack said `token_expired`: try to get a fresh access token. True on success.
    fn refresh(&self) -> bool {
        false
    }
}

/// A plain, non-expiring token (pasted `xoxp-…`).
pub struct StaticToken(pub String);

impl TokenProvider for StaticToken {
    fn token(&self) -> ApiResult<String> {
        Ok(self.0.clone())
    }
}

/// Time for the rate limiter; faked in tests so nothing really sleeps.
pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
    fn sleep(&self, d: Duration);
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d)
    }
}

/// A clock that only moves when someone "sleeps". Records every sleep.
pub struct FakeClock {
    now: Mutex<Instant>,
    pub slept: Mutex<Vec<Duration>>,
}

impl Default for FakeClock {
    fn default() -> Self {
        Self {
            now: Mutex::new(Instant::now()),
            slept: Mutex::new(Vec::new()),
        }
    }
}

impl FakeClock {
    pub fn slept(&self) -> Vec<Duration> {
        self.slept.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.now
            .lock()
            .map(|n| *n)
            .unwrap_or_else(|_| Instant::now())
    }
    fn sleep(&self, d: Duration) {
        if let Ok(mut n) = self.now.lock() {
            *n += d;
        }
        if let Ok(mut s) = self.slept.lock() {
            s.push(d);
        }
    }
}

/// Who we are in a workspace (`auth.test`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuthInfo {
    pub user_id: String,
    pub user: String,
    pub team_id: String,
    pub team: String,
    pub url: String,
}

/// One page of `conversations.history`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HistoryPage {
    /// Newest first, as Slack returns them.
    pub messages: Vec<Message>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SearchPage {
    pub matches: Vec<Message>,
    pub total: u32,
    pub page: u32,
    pub pages: u32,
}

/// The Web API for one workspace.
pub struct SlackApi {
    http: Arc<dyn Http>,
    token: Arc<dyn TokenProvider>,
    limiter: Mutex<RateLimiter>,
    clock: Arc<dyn Clock>,
    base: String,
}

impl SlackApi {
    pub fn new(http: Arc<dyn Http>, token: Arc<dyn TokenProvider>) -> Self {
        Self::with_clock(http, token, Arc::new(SystemClock))
    }

    pub fn with_clock(
        http: Arc<dyn Http>,
        token: Arc<dyn TokenProvider>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            http,
            token,
            limiter: Mutex::new(RateLimiter::new()),
            clock,
            base: API_BASE.to_string(),
        }
    }

    pub fn http(&self) -> &Arc<dyn Http> {
        &self.http
    }

    fn wait_turn(&self, method: &str) {
        loop {
            let delay = match self.limiter.lock() {
                Ok(mut l) => {
                    let now = self.clock.now();
                    let d = l.delay(method, now);
                    if d.is_zero() {
                        l.record(method, now);
                    }
                    d
                }
                Err(_) => Duration::ZERO,
            };
            if delay.is_zero() {
                return;
            }
            log::debug!("pacing {method}: waiting {delay:?}");
            self.clock.sleep(delay);
        }
    }

    /// Calls a Web API method with the user token.
    pub fn call(&self, method: &str, params: &[(&str, String)]) -> ApiResult<Value> {
        match self.call_once(method, params, None) {
            Err(e) if e.code() == Some("token_expired") && self.token.refresh() => {
                self.call_once(method, params, None)
            }
            other => other,
        }
    }

    /// Calls a method with an explicit token (the app-level `xapp-…` token for Socket Mode).
    pub fn call_with_token(
        &self,
        method: &str,
        params: &[(&str, String)],
        token: &str,
    ) -> ApiResult<Value> {
        self.call_once(method, params, Some(token))
    }

    fn call_once(
        &self,
        method: &str,
        params: &[(&str, String)],
        token: Option<&str>,
    ) -> ApiResult<Value> {
        let token = match token {
            Some(t) => t.to_string(),
            None => self.token.token()?,
        };
        let url = format!("{}/{method}", self.base);
        let mut attempts = 0;
        loop {
            self.wait_turn(method);
            let req =
                Request::post_form(&url, params).header("Authorization", format!("Bearer {token}"));
            let resp = self
                .http
                .send(&req)
                .map_err(|e| ApiError::Network(root_cause(&e)))?;
            if resp.status == 429 {
                let wait = retry_after(resp.header("retry-after"));
                if let Ok(mut l) = self.limiter.lock() {
                    l.block(method, self.clock.now(), wait);
                }
                attempts += 1;
                log::info!("{method}: rate limited, retry after {wait:?} (attempt {attempts})");
                if attempts > MAX_RATE_RETRIES {
                    return Err(ApiError::RateLimited(wait));
                }
                continue;
            }
            return parse_response(&resp);
        }
    }

    /// Follows `response_metadata.next_cursor`, collecting the array under `key`.
    pub fn paginate(
        &self,
        method: &str,
        params: &[(&str, String)],
        key: &str,
        max_pages: usize,
    ) -> ApiResult<Vec<Value>> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..max_pages.max(1) {
            let mut p: Vec<(&str, String)> = params.to_vec();
            if let Some(c) = &cursor {
                p.push(("cursor", c.clone()));
            }
            let v = self.call(method, &p)?;
            if let Some(items) = v.get(key).and_then(|i| i.as_array()) {
                out.extend(items.iter().cloned());
            }
            cursor = types::next_cursor(&v);
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    pub fn auth_test(&self) -> ApiResult<AuthInfo> {
        let v = self.call("auth.test", &[])?;
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        Ok(AuthInfo {
            user_id: s("user_id"),
            user: s("user"),
            team_id: s("team_id"),
            team: s("team"),
            url: s("url"),
        })
    }

    /// Every conversation the user is a member of: channels, private channels, DMs, group DMs.
    pub fn conversations(&self) -> ApiResult<Vec<Conversation>> {
        let items = self.paginate(
            "users.conversations",
            &[
                (
                    "types",
                    "public_channel,private_channel,mpim,im".to_string(),
                ),
                ("exclude_archived", "true".to_string()),
                ("limit", "200".to_string()),
            ],
            "channels",
            50,
        )?;
        Ok(items
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect())
    }

    /// Workspace members, up to `max_pages` × 200 (the rest are fetched one by one when seen).
    pub fn users(&self, max_pages: usize) -> ApiResult<Vec<User>> {
        let items = self.paginate(
            "users.list",
            &[("limit", "200".to_string())],
            "members",
            max_pages,
        )?;
        Ok(items
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect())
    }

    pub fn user_info(&self, user: &str) -> ApiResult<User> {
        let v = self.call("users.info", &[("user", user.to_string())])?;
        serde_json::from_value(v.get("user").cloned().unwrap_or_default())
            .map_err(|e| ApiError::Parse(e.to_string()))
    }

    /// `true` when the user is active.
    pub fn presence(&self, user: &str) -> ApiResult<bool> {
        let v = self.call("users.getPresence", &[("user", user.to_string())])?;
        Ok(v.get("presence").and_then(|p| p.as_str()) == Some("active"))
    }

    /// Custom emoji: name → image URL (or `alias:other`).
    pub fn emoji(&self) -> ApiResult<HashMap<String, String>> {
        let v = self.call("emoji.list", &[])?;
        Ok(v.get("emoji")
            .and_then(|e| e.as_object())
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn conversation_info(&self, channel: &str) -> ApiResult<Conversation> {
        let v = self.call("conversations.info", &[("channel", channel.to_string())])?;
        serde_json::from_value(v.get("channel").cloned().unwrap_or_default())
            .map_err(|e| ApiError::Parse(e.to_string()))
    }

    /// One page of history, newest first. `oldest` limits it to messages after a timestamp.
    pub fn history(
        &self,
        channel: &str,
        cursor: Option<&str>,
        limit: u32,
        oldest: Option<&str>,
    ) -> ApiResult<HistoryPage> {
        let mut p = vec![
            ("channel", channel.to_string()),
            ("limit", limit.to_string()),
        ];
        if let Some(c) = cursor {
            p.push(("cursor", c.to_string()));
        }
        if let Some(o) = oldest {
            p.push(("oldest", o.to_string()));
        }
        let v = self.call("conversations.history", &p)?;
        Ok(HistoryPage {
            messages: messages_of(&v, "messages"),
            next_cursor: if v.get("has_more").and_then(|h| h.as_bool()) == Some(false) {
                None
            } else {
                types::next_cursor(&v)
            },
        })
    }

    /// A whole thread, parent first.
    pub fn replies(&self, channel: &str, ts: &str) -> ApiResult<Vec<Message>> {
        let items = self.paginate(
            "conversations.replies",
            &[
                ("channel", channel.to_string()),
                ("ts", ts.to_string()),
                ("limit", "200".to_string()),
            ],
            "messages",
            10,
        )?;
        Ok(items
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect())
    }

    pub fn post_message(
        &self,
        channel: &str,
        text: &str,
        thread_ts: Option<&str>,
    ) -> ApiResult<Message> {
        let mut p = vec![("channel", channel.to_string()), ("text", text.to_string())];
        if let Some(t) = thread_ts {
            p.push(("thread_ts", t.to_string()));
        }
        let v = self.call("chat.postMessage", &p)?;
        let mut m: Message = serde_json::from_value(v.get("message").cloned().unwrap_or_default())
            .map_err(|e| ApiError::Parse(e.to_string()))?;
        if m.ts.is_empty() {
            m.ts = v
                .get("ts")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string();
        }
        Ok(m)
    }

    pub fn update_message(&self, channel: &str, ts: &str, text: &str) -> ApiResult<()> {
        self.call(
            "chat.update",
            &[
                ("channel", channel.to_string()),
                ("ts", ts.to_string()),
                ("text", text.to_string()),
            ],
        )
        .map(|_| ())
    }

    pub fn delete_message(&self, channel: &str, ts: &str) -> ApiResult<()> {
        self.call(
            "chat.delete",
            &[("channel", channel.to_string()), ("ts", ts.to_string())],
        )
        .map(|_| ())
    }

    pub fn react(&self, channel: &str, ts: &str, name: &str, add: bool) -> ApiResult<()> {
        let method = if add {
            "reactions.add"
        } else {
            "reactions.remove"
        };
        match self.call(
            method,
            &[
                ("channel", channel.to_string()),
                ("timestamp", ts.to_string()),
                ("name", name.to_string()),
            ],
        ) {
            // Already in the wanted state: not worth an error banner.
            Err(e) if matches!(e.code(), Some("already_reacted" | "no_reaction")) => Ok(()),
            other => other.map(|_| ()),
        }
    }

    pub fn mark(&self, channel: &str, ts: &str) -> ApiResult<()> {
        self.call(
            "conversations.mark",
            &[("channel", channel.to_string()), ("ts", ts.to_string())],
        )
        .map(|_| ())
    }

    pub fn search(&self, query: &str, page: u32) -> ApiResult<SearchPage> {
        let v = self.call(
            "search.messages",
            &[
                ("query", query.to_string()),
                ("count", "20".to_string()),
                ("page", page.max(1).to_string()),
                ("sort", "timestamp".to_string()),
                ("sort_dir", "desc".to_string()),
            ],
        )?;
        let m = v.get("messages").cloned().unwrap_or_default();
        let paging = m.get("paging").cloned().unwrap_or_default();
        let n = |k: &str| paging.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as u32;
        Ok(SearchPage {
            matches: messages_of(&m, "matches"),
            total: m
                .get("total")
                .and_then(|x| x.as_u64())
                .map(|t| t as u32)
                .unwrap_or(n("total")),
            page: n("page"),
            pages: n("pages"),
        })
    }

    /// Socket Mode: a fresh WebSocket URL, using the app-level token.
    pub fn connections_open(&self, app_token: &str) -> ApiResult<String> {
        let v = self.call_with_token("apps.connections.open", &[], app_token)?;
        v.get("url")
            .and_then(|u| u.as_str())
            .map(str::to_string)
            .ok_or_else(|| ApiError::Parse("no url in apps.connections.open".into()))
    }

    /// Downloads a file or image. The token is only sent to Slack's own file hosts.
    pub fn download(&self, url: &str) -> ApiResult<Vec<u8>> {
        let mut req = Request::get(url);
        if sends_token_to(url) {
            req = req.header("Authorization", format!("Bearer {}", self.token.token()?));
        }
        let resp = self
            .http
            .send(&req)
            .map_err(|e| ApiError::Network(root_cause(&e)))?;
        if resp.status != 200 {
            return Err(ApiError::Http(resp.status));
        }
        // Slack serves its sign-in page (HTML, 200) when the token can't see the file.
        if resp
            .header("content-type")
            .is_some_and(|c| c.starts_with("text/html"))
        {
            return Err(ApiError::Slack {
                code: "missing_scope".into(),
                needed: Some("files:read".into()),
            });
        }
        Ok(resp.body)
    }

    /// Uploads a file with the `files.getUploadURLExternal` → POST → `files.completeUploadExternal` flow.
    pub fn upload(
        &self,
        channel: &str,
        filename: &str,
        data: Vec<u8>,
        thread_ts: Option<&str>,
        comment: Option<&str>,
    ) -> ApiResult<String> {
        let v = self.call(
            "files.getUploadURLExternal",
            &[
                ("filename", filename.to_string()),
                ("length", data.len().to_string()),
            ],
        )?;
        let upload_url = v
            .get("upload_url")
            .and_then(|u| u.as_str())
            .unwrap_or("")
            .to_string();
        let file_id = v
            .get("file_id")
            .and_then(|u| u.as_str())
            .unwrap_or("")
            .to_string();
        if upload_url.is_empty() || file_id.is_empty() {
            return Err(ApiError::Parse(
                "no upload_url in files.getUploadURLExternal".into(),
            ));
        }
        let req = Request::post_bytes(&upload_url, "application/octet-stream", data);
        let resp = self
            .http
            .send(&req)
            .map_err(|e| ApiError::Network(root_cause(&e)))?;
        if resp.status != 200 {
            return Err(ApiError::Http(resp.status));
        }
        let files = serde_json::json!([{ "id": file_id, "title": filename }]).to_string();
        let mut p = vec![("files", files), ("channel_id", channel.to_string())];
        if let Some(t) = thread_ts {
            p.push(("thread_ts", t.to_string()));
        }
        if let Some(c) = comment.filter(|c| !c.trim().is_empty()) {
            p.push(("initial_comment", c.to_string()));
        }
        self.call("files.completeUploadExternal", &p)?;
        Ok(file_id)
    }
}

/// Only Slack's own file hosts get the token: never avatar CDNs, gravatar or link previews.
pub fn sends_token_to(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    host == "files.slack.com"
        || host == "slack-files.com"
        || (host.starts_with("files") && host.ends_with(".slack.com"))
}

fn messages_of(v: &Value, key: &str) -> Vec<Message> {
    v.get(key)
        .and_then(|m| m.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|m| serde_json::from_value(m.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_response(resp: &Response) -> ApiResult<Value> {
    if !(200..300).contains(&resp.status) {
        // Slack still sends `{"ok":false,"error":...}` with some error statuses.
        if let Ok(v) = resp.json::<Value>() {
            if let Some(code) = v.get("error").and_then(|e| e.as_str()) {
                return Err(ApiError::Slack {
                    code: code.to_string(),
                    needed: v.get("needed").and_then(|n| n.as_str()).map(str::to_string),
                });
            }
        }
        return Err(ApiError::Http(resp.status));
    }
    let v: Value = resp.json().map_err(|e| ApiError::Parse(root_cause(&e)))?;
    if v.get("ok").and_then(|o| o.as_bool()) == Some(true) {
        if let Some(w) = v.get("warning").and_then(|w| w.as_str()) {
            log::debug!("slack warning: {w}");
        }
        Ok(v)
    } else {
        Err(ApiError::Slack {
            code: v
                .get("error")
                .and_then(|e| e.as_str())
                .unwrap_or("unknown_error")
                .to_string(),
            needed: v.get("needed").and_then(|n| n.as_str()).map(str::to_string),
        })
    }
}

fn root_cause(e: &anyhow::Error) -> String {
    e.root_cause().to_string()
}

#[cfg(test)]
mod tests {
    use super::super::http::mock::MockHttp;
    use super::*;

    fn api(m: &Arc<MockHttp>) -> (SlackApi, Arc<FakeClock>) {
        let clock = Arc::new(FakeClock::default());
        let api = SlackApi::with_clock(
            m.clone(),
            Arc::new(StaticToken("xoxp-test".into())),
            clock.clone(),
        );
        (api, clock)
    }

    #[test]
    fn sends_bearer_and_form() {
        let m = Arc::new(MockHttp::new());
        m.on("auth.test", r#"{"ok":true,"url":"https://acme.slack.com/","team":"Acme","user":"mara","team_id":"T1","user_id":"U1"}"#);
        let (api, _) = api(&m);
        let info = api.auth_test().unwrap();
        assert_eq!(info.team_id, "T1");
        assert_eq!(info.user_id, "U1");
        let req = &m.requests()[0];
        assert_eq!(req.header_value("Authorization"), Some("Bearer xoxp-test"));
        assert_eq!(req.url, "https://slack.com/api/auth.test");
    }

    #[test]
    fn slack_errors_become_readable() {
        let m = Arc::new(MockHttp::new());
        m.on(
            "chat.postMessage",
            r#"{"ok":false,"error":"missing_scope","needed":"chat:write","provided":"users:read"}"#,
        );
        let (api, _) = api(&m);
        let err = api.post_message("C1", "hi", None).unwrap_err();
        assert_eq!(err.code(), Some("missing_scope"));
        let text = err.to_string();
        assert!(text.contains("chat:write"), "{text}");
        assert!(!err.is_auth());
        let auth = ApiError::Slack {
            code: "invalid_auth".into(),
            needed: None,
        };
        assert!(auth.is_auth());
    }

    #[test]
    fn rate_limited_call_waits_retry_after_then_succeeds() {
        let m = Arc::new(MockHttp::new());
        m.on_status("conversations.history", 429, "", &[("Retry-After", "7")]);
        m.on(
            "conversations.history",
            r#"{"ok":true,"messages":[{"type":"message","ts":"1.0","text":"x"}],"has_more":false}"#,
        );
        let (api, clock) = api(&m);
        let page = api.history("C1", None, 50, None).unwrap();
        assert_eq!(page.messages.len(), 1);
        assert_eq!(page.next_cursor, None);
        assert_eq!(clock.slept(), vec![Duration::from_secs(7)]);
        assert_eq!(m.requests_to("conversations.history").len(), 2);
    }

    #[test]
    fn gives_up_after_repeated_429() {
        let m = Arc::new(MockHttp::new());
        for _ in 0..=MAX_RATE_RETRIES {
            m.on_status("search.messages", 429, "", &[("Retry-After", "2")]);
        }
        let (api, _) = api(&m);
        assert!(matches!(api.search("x", 1), Err(ApiError::RateLimited(_))));
    }

    #[test]
    fn client_side_pacing_spaces_bursts() {
        let m = Arc::new(MockHttp::new());
        m.always("emoji.list", r#"{"ok":true,"emoji":{}}"#);
        let (api, clock) = api(&m);
        // Tier 2: the 21st call within a minute waits for the window.
        for _ in 0..21 {
            api.emoji().unwrap();
        }
        assert_eq!(clock.slept().len(), 1);
        assert_eq!(clock.slept()[0], Duration::from_secs(60));
    }

    #[test]
    fn pagination_follows_cursor_until_empty() {
        let m = Arc::new(MockHttp::new());
        m.on("users.conversations", r#"{"ok":true,"channels":[{"id":"C1","name":"general","is_channel":true}],"response_metadata":{"next_cursor":"page2"}}"#);
        m.on("users.conversations", r#"{"ok":true,"channels":[{"id":"D1","is_im":true,"user":"U2"}],"response_metadata":{"next_cursor":""}}"#);
        let (api, _) = api(&m);
        let convs = api.conversations().unwrap();
        assert_eq!(
            convs.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["C1", "D1"]
        );
        let reqs = m.requests_to("users.conversations");
        assert_eq!(reqs[0].form_value("cursor"), None);
        assert_eq!(reqs[1].form_value("cursor"), Some("page2"));
        assert_eq!(
            reqs[0].form_value("types"),
            Some("public_channel,private_channel,mpim,im")
        );
    }

    #[test]
    fn history_page_carries_cursor() {
        let m = Arc::new(MockHttp::new());
        m.on("conversations.history", r#"{"ok":true,"messages":[{"ts":"2.0"},{"ts":"1.0"}],"has_more":true,"response_metadata":{"next_cursor":"bmV4dF90czoxNTEyMDg1ODYxMDAwNTQz"}}"#);
        let (api, _) = api(&m);
        let page = api.history("C1", Some("abc"), 2, None).unwrap();
        assert_eq!(
            page.next_cursor.as_deref(),
            Some("bmV4dF90czoxNTEyMDg1ODYxMDAwNTQz")
        );
        assert_eq!(m.requests()[0].form_value("cursor"), Some("abc"));
    }

    struct Rotating {
        current: Mutex<String>,
    }
    impl TokenProvider for Rotating {
        fn token(&self) -> ApiResult<String> {
            Ok(self.current.lock().unwrap().clone())
        }
        fn refresh(&self) -> bool {
            *self.current.lock().unwrap() = "xoxe.xoxp-new".into();
            true
        }
    }

    #[test]
    fn expired_rotating_token_is_refreshed_once() {
        let m = Arc::new(MockHttp::new());
        m.on(
            "conversations.mark",
            r#"{"ok":false,"error":"token_expired"}"#,
        );
        m.on("conversations.mark", r#"{"ok":true}"#);
        let api = SlackApi::with_clock(
            m.clone(),
            Arc::new(Rotating {
                current: Mutex::new("xoxe.xoxp-old".into()),
            }),
            Arc::new(FakeClock::default()),
        );
        api.mark("C1", "1.0").unwrap();
        let reqs = m.requests();
        assert_eq!(
            reqs[0].header_value("Authorization"),
            Some("Bearer xoxe.xoxp-old")
        );
        assert_eq!(
            reqs[1].header_value("Authorization"),
            Some("Bearer xoxe.xoxp-new")
        );
    }

    #[test]
    fn token_only_goes_to_slack_file_hosts() {
        assert!(sends_token_to(
            "https://files.slack.com/files-pri/T1-F1/image.png"
        ));
        assert!(sends_token_to("https://files-origin.slack.com/files-pri/x"));
        assert!(!sends_token_to(
            "https://emoji.slack-edge.com/T1/party/abc.png"
        ));
        assert!(!sends_token_to("https://avatars.slack-edge.com/2020/a.png"));
        assert!(!sends_token_to("https://files.slack.com.evil.example/x"));
        assert!(!sends_token_to("http://files.slack.com/x"));
        assert!(!sends_token_to("https://secure.gravatar.com/avatar/x"));

        let m = Arc::new(MockHttp::new());
        m.on("/files-pri/", "PNGDATA").on("/T1/party", "PNG2");
        let (api, _) = api(&m);
        assert_eq!(
            api.download("https://files.slack.com/files-pri/T1-F1/a.png")
                .unwrap(),
            b"PNGDATA"
        );
        assert_eq!(
            api.download("https://emoji.slack-edge.com/T1/party/a.png")
                .unwrap(),
            b"PNG2"
        );
        let reqs = m.requests();
        assert!(reqs[0].header_value("Authorization").is_some());
        assert!(reqs[1].header_value("Authorization").is_none());
    }

    #[test]
    fn html_instead_of_a_file_means_no_access() {
        let m = Arc::new(MockHttp::new());
        let mut r = Response::new(200, b"<html>sign in</html>".to_vec());
        r.headers
            .push(("content-type".into(), "text/html; charset=utf-8".into()));
        m.on_response("files-pri", r);
        let (api, _) = api(&m);
        let e = api
            .download("https://files.slack.com/files-pri/x")
            .unwrap_err();
        assert_eq!(e.code(), Some("missing_scope"));
    }

    #[test]
    fn upload_uses_the_external_flow() {
        let m = Arc::new(MockHttp::new());
        m.on("files.getUploadURLExternal", r#"{"ok":true,"upload_url":"https://files.slack.com/upload/v1/ABC123","file_id":"F123ABC456"}"#);
        m.on("/upload/v1/", "OK - 11");
        m.on(
            "files.completeUploadExternal",
            r#"{"ok":true,"files":[{"id":"F123ABC456","title":"notes.txt"}]}"#,
        );
        let (api, _) = api(&m);
        let id = api
            .upload(
                "C1",
                "notes.txt",
                b"hello world".to_vec(),
                Some("1.5"),
                Some("here you go"),
            )
            .unwrap();
        assert_eq!(id, "F123ABC456");
        let reqs = m.requests();
        assert_eq!(reqs[0].form_value("length"), Some("11"));
        assert!(
            matches!(&reqs[1].body, super::super::http::Body::Bytes { data, .. } if data == b"hello world")
        );
        assert!(
            reqs[1].header_value("Authorization").is_none(),
            "upload URL is pre-signed"
        );
        let files: Value = serde_json::from_str(reqs[2].form_value("files").unwrap()).unwrap();
        assert_eq!(files[0]["id"], "F123ABC456");
        assert_eq!(reqs[2].form_value("channel_id"), Some("C1"));
        assert_eq!(reqs[2].form_value("thread_ts"), Some("1.5"));
        assert_eq!(reqs[2].form_value("initial_comment"), Some("here you go"));
    }

    #[test]
    fn search_reads_paging() {
        let m = Arc::new(MockHttp::new());
        m.on(
            "search.messages",
            r#"{"ok":true,"query":"deploy","messages":{"total":31,"matches":[{"type":"message","user":"U1","ts":"1.0","text":"deploy done","channel":{"id":"C1","name":"ops"},"permalink":"https://x"}],
                "paging":{"count":20,"total":31,"page":1,"pages":2}}}"#,
        );
        let (api, _) = api(&m);
        let page = api.search("deploy", 1).unwrap();
        assert_eq!(page.total, 31);
        assert_eq!(page.pages, 2);
        assert_eq!(page.matches[0].channel.as_ref().unwrap().name, "ops");
    }

    #[test]
    fn network_failure_is_reported() {
        let m = Arc::new(MockHttp::new());
        m.network_error("auth.test");
        let (api, _) = api(&m);
        let e = api.auth_test().unwrap_err();
        assert!(matches!(e, ApiError::Network(_)));
        assert!(e.to_string().contains("Can't reach Slack"));
    }
}
