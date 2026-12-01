//! "Sign in with Slack" for a desktop app: OAuth v2 with PKCE and a loopback redirect.
//!
//! Slack supports PKCE for public clients (docs.slack.dev/authentication/using-pkce): the app
//! is created with `oauth_config.pkce_enabled: true`, no client secret is embedded, and a
//! `http://localhost:<port>/...` redirect is treated as a desktop redirect. Desktop redirects may
//! only request **user** scopes, which is exactly what natter needs. Tokens issued this way
//! rotate: the access token expires (typically after 12 h) and is refreshed with the refresh
//! token and the client id alone.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use base64::Engine as _;
use rand::Rng as _;
use sha2::{Digest, Sha256};

use super::http::{decode, encode, Http, Request};

pub const AUTHORIZE_URL: &str = "https://slack.com/oauth/v2/authorize";
pub const ACCESS_URL: &str = "https://slack.com/api/oauth.v2.access";

/// The loopback port registered in `slack-app-manifest.yaml`.
pub const REDIRECT_PORT: u16 = 47823;
pub const REDIRECT_PATH: &str = "/natter/callback";

pub fn redirect_uri() -> String {
    format!("http://localhost:{REDIRECT_PORT}{REDIRECT_PATH}")
}

/// The user scopes natter asks for. Keep in sync with the manifest.
pub const USER_SCOPES: &[&str] = &[
    "channels:history",
    "groups:history",
    "im:history",
    "mpim:history",
    "channels:read",
    "groups:read",
    "im:read",
    "mpim:read",
    "channels:write",
    "groups:write",
    "im:write",
    "mpim:write",
    "users:read",
    "users.profile:read",
    "chat:write",
    "reactions:read",
    "reactions:write",
    "files:read",
    "files:write",
    "search:read",
    "emoji:read",
    "team:read",
];

/// A PKCE verifier and its S256 challenge (RFC 7636).
#[derive(Clone)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    pub fn generate() -> Self {
        const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
        let mut rng = rand::rng();
        let verifier: String = (0..64)
            .map(|_| CHARS[rng.random_range(0..CHARS.len())] as char)
            .collect();
        Self::from_verifier(verifier)
    }

    pub fn from_verifier(verifier: String) -> Self {
        let digest = Sha256::digest(verifier.as_bytes());
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);
        Self {
            verifier,
            challenge,
        }
    }
}

pub fn random_state() -> String {
    let bytes: [u8; 16] = rand::random();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// The URL to open in the browser.
pub fn authorize_url(client_id: &str, pkce: &Pkce, state: &str) -> String {
    format!(
        "{AUTHORIZE_URL}?client_id={}&user_scope={}&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256",
        encode(client_id),
        encode(&USER_SCOPES.join(",")),
        encode(&redirect_uri()),
        encode(state),
        encode(&pkce.challenge),
    )
}

/// What the browser brought back to the loopback listener.
#[derive(Debug, PartialEq, Eq)]
pub enum Callback {
    Code(String),
    Denied(String),
    /// Not our redirect (favicon, wrong path, wrong state): keep listening.
    Ignore,
}

/// Parses the request line of the redirect, e.g. `GET /natter/callback?code=..&state=.. HTTP/1.1`.
pub fn parse_callback(request_line: &str, expected_state: &str) -> Callback {
    let mut parts = request_line.split_whitespace();
    if parts.next() != Some("GET") {
        return Callback::Ignore;
    }
    let target = parts.next().unwrap_or("");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != REDIRECT_PATH {
        return Callback::Ignore;
    }
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "code" => code = Some(decode(v)),
            "state" => state = Some(decode(v)),
            "error" => error = Some(decode(v)),
            _ => {}
        }
    }
    // A request without our state could come from any page on this machine: ignore it.
    if state.as_deref() != Some(expected_state) {
        return Callback::Ignore;
    }
    match (code, error) {
        (_, Some(e)) => Callback::Denied(e),
        (Some(c), None) if !c.is_empty() => Callback::Code(c),
        _ => Callback::Ignore,
    }
}

const PAGE_OK: &str = "<!doctype html><meta charset=utf-8><title>natter</title><body style=\"font:16px system-ui;margin:4em;color:#333\"><h2>Signed in</h2><p>You can close this tab and go back to natter.</p>";
const PAGE_DENIED: &str = "<!doctype html><meta charset=utf-8><title>natter</title><body style=\"font:16px system-ui;margin:4em;color:#333\"><h2>Sign-in cancelled</h2><p>You can close this tab.</p>";

fn respond(stream: &mut TcpStream, page: &str) {
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    stream.write_all(resp.as_bytes()).ok();
    stream.flush().ok();
}

/// Binds the loopback port. Done before the browser opens so a busy port fails early.
pub fn listen() -> Result<TcpListener, String> {
    TcpListener::bind(("127.0.0.1", REDIRECT_PORT)).map_err(|e| {
        format!("Can't listen on localhost:{REDIRECT_PORT} for the Slack redirect ({e}). Is another natter sign-in open?")
    })
}

/// Waits for the redirect and returns the authorization code.
pub fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let start = Instant::now();
    loop {
        if cancelled() {
            return Err("Sign-in cancelled.".into());
        }
        if start.elapsed() > timeout {
            return Err("Sign-in timed out. Try again.".into());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).ok();
                stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).ok();
                match parse_callback(&line, state) {
                    Callback::Code(code) => {
                        respond(&mut stream, PAGE_OK);
                        return Ok(code);
                    }
                    Callback::Denied(e) => {
                        respond(&mut stream, PAGE_DENIED);
                        return Err(if e == "access_denied" {
                            "Sign-in was cancelled in the browser.".into()
                        } else {
                            format!("Slack refused the sign-in: {e}")
                        });
                    }
                    Callback::Ignore => {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Err(e) => return Err(format!("loopback listener: {e}")),
        }
    }
}

/// Tokens from `oauth.v2.access`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Unix seconds.
    pub expires_at: Option<i64>,
    pub team_id: String,
    pub team_name: String,
    pub user_id: String,
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Reads a token response. User tokens sit under `authed_user` on the first exchange; refresh
/// responses for user tokens may put them at the top level instead, so both are accepted.
pub fn parse_tokens(body: &serde_json::Value, now: i64) -> Result<Tokens, String> {
    if body.get("ok").and_then(|o| o.as_bool()) != Some(true) {
        let code = body
            .get("error")
            .and_then(|e| e.as_str())
            .unwrap_or("unknown_error");
        return Err(match code {
            "invalid_code" | "code_already_used" => "The sign-in code expired. Try again.".into(),
            "invalid_grant_type" | "invalid_refresh_token" => {
                "The session can't be refreshed. Sign in again.".into()
            }
            "bad_redirect_uri" => format!("The app's redirect URL must be {}.", redirect_uri()),
            "invalid_client_id" => {
                "Unknown client ID. Copy it from the app's Basic Information page.".into()
            }
            "pkce_required" | "invalid_code_verifier" => {
                "PKCE is not enabled for this Slack app (oauth_config.pkce_enabled).".into()
            }
            other => format!("Slack refused the sign-in: {other}"),
        });
    }
    let user = body
        .get("authed_user")
        .filter(|u| u.get("access_token").is_some());
    let src = user.unwrap_or(body);
    let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let access_token = s(src, "access_token").ok_or("Slack sent no user token.")?;
    if !(access_token.starts_with("xoxp-") || access_token.starts_with("xoxe.xoxp-")) {
        return Err("Slack sent a token that is not a user token.".into());
    }
    let team = body.get("team").cloned().unwrap_or_default();
    Ok(Tokens {
        access_token,
        refresh_token: s(src, "refresh_token"),
        expires_at: src
            .get("expires_in")
            .and_then(|e| e.as_i64())
            .map(|e| now + e),
        team_id: s(&team, "id")
            .or_else(|| s(body, "team_id"))
            .unwrap_or_default(),
        team_name: s(&team, "name").unwrap_or_default(),
        user_id: s(src, "id")
            .or_else(|| s(body, "user_id"))
            .unwrap_or_default(),
    })
}

/// Exchanges the authorization code (no client secret: PKCE).
pub fn exchange(
    http: &dyn Http,
    client_id: &str,
    code: &str,
    pkce: &Pkce,
) -> Result<Tokens, String> {
    let req = Request::post_form(
        ACCESS_URL,
        &[
            ("client_id", client_id),
            ("code", code),
            ("code_verifier", pkce.verifier.as_str()),
            ("redirect_uri", redirect_uri().as_str()),
        ],
    );
    let resp = http
        .send(&req)
        .map_err(|e| format!("Can't reach Slack: {}", e.root_cause()))?;
    let v: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
    parse_tokens(&v, now_unix())
}

/// Trades a refresh token for a new access + refresh token pair.
pub fn refresh(http: &dyn Http, client_id: &str, refresh_token: &str) -> Result<Tokens, String> {
    let req = Request::post_form(
        ACCESS_URL,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
        ],
    );
    let resp = http
        .send(&req)
        .map_err(|e| format!("Can't reach Slack: {}", e.root_cause()))?;
    let v: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
    parse_tokens(&v, now_unix())
}

#[cfg(test)]
mod tests {
    use super::super::http::mock::MockHttp;
    use super::*;

    #[test]
    fn pkce_matches_rfc7636_appendix_b() {
        let p = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(p.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let g = Pkce::generate();
        assert_eq!(g.verifier.len(), 64);
        assert_ne!(g.verifier, Pkce::generate().verifier);
    }

    #[test]
    fn authorize_url_asks_user_scopes_with_s256() {
        let p = Pkce::from_verifier("v".repeat(50));
        let url = authorize_url("123.456", &p, "st4te");
        assert!(url.starts_with("https://slack.com/oauth/v2/authorize?client_id=123.456&"));
        assert!(url.contains("&user_scope=channels%3Ahistory%2C"));
        assert!(
            !url.contains("&scope="),
            "desktop redirects may not request bot scopes"
        );
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains(&format!("code_challenge={}", p.challenge)));
        assert!(url.contains("redirect_uri=http%3A%2F%2Flocalhost%3A47823%2Fnatter%2Fcallback"));
    }

    #[test]
    fn callback_parsing() {
        assert_eq!(
            parse_callback(
                "GET /natter/callback?code=1234.abcd&state=xyz HTTP/1.1",
                "xyz"
            ),
            Callback::Code("1234.abcd".into())
        );
        assert_eq!(
            parse_callback(
                "GET /natter/callback?error=access_denied&state=xyz HTTP/1.1",
                "xyz"
            ),
            Callback::Denied("access_denied".into())
        );
        // Wrong state, wrong path, favicon, other methods: ignored.
        assert_eq!(
            parse_callback("GET /natter/callback?code=1&state=evil HTTP/1.1", "xyz"),
            Callback::Ignore
        );
        assert_eq!(
            parse_callback("GET /favicon.ico HTTP/1.1", "xyz"),
            Callback::Ignore
        );
        assert_eq!(
            parse_callback("POST /natter/callback?code=1&state=xyz HTTP/1.1", "xyz"),
            Callback::Ignore
        );
        assert_eq!(parse_callback("", "xyz"), Callback::Ignore);
    }

    #[test]
    fn exchange_sends_verifier_not_secret() {
        let m = MockHttp::new();
        m.on(
            "oauth.v2.access",
            r#"{"ok":true,"app_id":"A0KRD7HC3","authed_user":{"id":"U1234","scope":"chat:write","access_token":"xoxe.xoxp-1-abc","token_type":"user","refresh_token":"xoxe-1-def","expires_in":43200},"team":{"name":"Acme","id":"T9TK3CUKW"},"enterprise":null,"is_enterprise_install":false}"#,
        );
        let p = Pkce::from_verifier("w".repeat(50));
        let t = exchange(&m, "123.456", "code-1", &p).unwrap();
        assert_eq!(t.access_token, "xoxe.xoxp-1-abc");
        assert_eq!(t.refresh_token.as_deref(), Some("xoxe-1-def"));
        assert_eq!(t.team_id, "T9TK3CUKW");
        assert_eq!(t.user_id, "U1234");
        assert!(t.expires_at.unwrap() > now_unix() + 43000);
        let req = &m.requests()[0];
        assert_eq!(
            req.form_value("code_verifier"),
            Some("w".repeat(50).as_str())
        );
        assert_eq!(req.form_value("client_secret"), None);
        assert_eq!(
            req.form_value("redirect_uri"),
            Some(redirect_uri().as_str())
        );
    }

    #[test]
    fn refresh_accepts_top_level_tokens() {
        let m = MockHttp::new();
        m.on(
            "oauth.v2.access",
            r#"{"ok":true,"access_token":"xoxe.xoxp-2-new","refresh_token":"xoxe-1-next","token_type":"user","expires_in":43200,"team":{"id":"T1","name":"Acme"},"user_id":"U1"}"#,
        );
        let t = refresh(&m, "123.456", "xoxe-1-def").unwrap();
        assert_eq!(t.access_token, "xoxe.xoxp-2-new");
        assert_eq!(t.refresh_token.as_deref(), Some("xoxe-1-next"));
        let req = &m.requests()[0];
        assert_eq!(req.form_value("grant_type"), Some("refresh_token"));
        assert_eq!(req.form_value("client_id"), Some("123.456"));
    }

    #[test]
    fn token_errors_are_readable() {
        let v = serde_json::json!({"ok": false, "error": "bad_redirect_uri"});
        assert!(parse_tokens(&v, 0).unwrap_err().contains("localhost:47823"));
        let bot = serde_json::json!({"ok": true, "access_token": "xoxb-1", "team": {"id": "T1"}});
        assert!(parse_tokens(&bot, 0).is_err(), "bot tokens are refused");
    }

    #[test]
    fn loopback_listener_returns_the_code() {
        // Bind an ephemeral port instead of the fixed one so tests never collide.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let browser = std::thread::spawn(move || {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"GET /favicon.ico HTTP/1.1\r\n\r\n").unwrap();
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(
                b"GET /natter/callback?code=abc%2E1&state=S HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
            .unwrap();
            let mut body = String::new();
            std::io::Read::read_to_string(&mut s, &mut body).ok();
            body
        });
        let code = wait_for_code(&listener, "S", Duration::from_secs(10), &|| false).unwrap();
        assert_eq!(code, "abc.1");
        assert!(browser.join().unwrap().contains("Signed in"));
    }
}
