//! Tokens live in the operating system's credential store (Windows Credential Manager, macOS
//! Keychain, Secret Service on Linux) via the `keyring` crate. Never in the config file, never in
//! logs: [`Session`]'s `Debug` output is redacted.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::slack::api::{ApiError, ApiResult, TokenProvider};
use crate::slack::http::Http;
use crate::slack::oauth;

/// Everything secret about one workspace.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Session {
    pub team_id: String,
    /// `xoxp-…` (or `xoxe.xoxp-…` for rotating tokens).
    pub user_token: String,
    /// `xapp-…`, for Socket Mode.
    pub app_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Unix seconds when `user_token` expires (rotating tokens only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// Needed to refresh a rotating token (PKCE sign-in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("team_id", &self.team_id)
            .field("user_token", &"<redacted>")
            .field("app_token", &"<redacted>")
            .field("rotating", &self.refresh_token.is_some())
            .finish()
    }
}

/// Checks the shape of pasted tokens before anything is sent anywhere.
pub fn validate_pasted(user_token: &str, app_token: &str) -> Result<(), String> {
    let u = user_token.trim();
    let a = app_token.trim();
    if u.starts_with("xoxb-") {
        return Err(
            "That is a bot token (xoxb-). natter needs the User OAuth Token (xoxp-).".into(),
        );
    }
    if u.starts_with("xoxc-") || u.starts_with("xoxd-") {
        return Err("Browser session tokens are not supported. Use the User OAuth Token (xoxp-) of your own Slack app.".into());
    }
    if !(u.starts_with("xoxp-") || u.starts_with("xoxe.xoxp-")) {
        return Err("The User OAuth Token starts with xoxp-.".into());
    }
    if !a.starts_with("xapp-") {
        return Err("The App-Level Token starts with xapp- (Basic Information → App-Level Tokens, scope connections:write).".into());
    }
    if u.chars().any(char::is_whitespace) || a.chars().any(char::is_whitespace) {
        return Err("Tokens can't contain spaces.".into());
    }
    Ok(())
}

pub trait SecretStore: Send + Sync {
    fn load(&self, team_id: &str) -> Result<Option<Session>, String>;
    fn save(&self, session: &Session) -> Result<(), String>;
    fn delete(&self, team_id: &str) -> Result<(), String>;
}

/// The OS keychain. Service `natter`, one entry per workspace (account = team id).
pub struct KeyringStore {
    service: String,
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self {
            service: "natter".into(),
        }
    }
}

impl KeyringStore {
    fn entry(&self, team_id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(&self.service, team_id)
            .map_err(|e| format!("OS keychain unavailable: {e}"))
    }
}

impl SecretStore for KeyringStore {
    fn load(&self, team_id: &str) -> Result<Option<Session>, String> {
        match self.entry(team_id)?.get_password() {
            Ok(text) => Ok(serde_json::from_str(&text).ok()),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(format!("Can't read the OS keychain: {e}")),
        }
    }

    fn save(&self, session: &Session) -> Result<(), String> {
        let text = serde_json::to_string(session).map_err(|e| e.to_string())?;
        self.entry(&session.team_id)?
            .set_password(&text)
            .map_err(|e| format!("Can't write to the OS keychain: {e}"))
    }

    fn delete(&self, team_id: &str) -> Result<(), String> {
        match self.entry(team_id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("Can't delete from the OS keychain: {e}")),
        }
    }
}

/// In-memory store for tests and the demo.
#[derive(Default)]
pub struct MemoryStore(pub Mutex<HashMap<String, Session>>);

impl SecretStore for MemoryStore {
    fn load(&self, team_id: &str) -> Result<Option<Session>, String> {
        Ok(self.0.lock().map_err(|_| "poisoned")?.get(team_id).cloned())
    }
    fn save(&self, session: &Session) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|_| "poisoned")?
            .insert(session.team_id.clone(), session.clone());
        Ok(())
    }
    fn delete(&self, team_id: &str) -> Result<(), String> {
        self.0.lock().map_err(|_| "poisoned")?.remove(team_id);
        Ok(())
    }
}

/// The user token of a session, refreshed before it expires when it rotates.
pub struct SessionToken {
    session: Mutex<Session>,
    http: Arc<dyn Http>,
    store: Arc<dyn SecretStore>,
    now: Box<dyn Fn() -> i64 + Send + Sync>,
}

/// Refresh this long before the access token expires.
const REFRESH_MARGIN_SECS: i64 = 300;

impl SessionToken {
    pub fn new(session: Session, http: Arc<dyn Http>, store: Arc<dyn SecretStore>) -> Self {
        Self::with_now(session, http, store, Box::new(unix_now))
    }

    pub fn with_now(
        session: Session,
        http: Arc<dyn Http>,
        store: Arc<dyn SecretStore>,
        now: Box<dyn Fn() -> i64 + Send + Sync>,
    ) -> Self {
        Self {
            session: Mutex::new(session),
            http,
            store,
            now,
        }
    }

    pub fn session(&self) -> Option<Session> {
        self.session.lock().ok().map(|s| s.clone())
    }

    fn do_refresh(&self, s: &mut Session) -> bool {
        let (Some(client_id), Some(refresh_token)) = (s.client_id.clone(), s.refresh_token.clone())
        else {
            return false;
        };
        match oauth::refresh(&*self.http, &client_id, &refresh_token) {
            Ok(t) => {
                s.user_token = t.access_token;
                if t.refresh_token.is_some() {
                    s.refresh_token = t.refresh_token;
                }
                s.expires_at = t.expires_at;
                if let Err(e) = self.store.save(s) {
                    log::warn!("refreshed token not saved: {e}");
                }
                log::info!("user token refreshed for {}", s.team_id);
                true
            }
            Err(e) => {
                log::warn!("token refresh failed: {e}");
                false
            }
        }
    }
}

impl TokenProvider for SessionToken {
    fn token(&self) -> ApiResult<String> {
        let mut s = self
            .session
            .lock()
            .map_err(|_| ApiError::Parse("session lock poisoned".into()))?;
        if let Some(exp) = s.expires_at {
            if exp - (self.now)() < REFRESH_MARGIN_SECS
                && !self.do_refresh(&mut s)
                && exp <= (self.now)()
            {
                return Err(ApiError::Slack {
                    code: "token_expired".into(),
                    needed: None,
                });
            }
        }
        Ok(s.user_token.clone())
    }

    fn refresh(&self) -> bool {
        match self.session.lock() {
            Ok(mut s) => self.do_refresh(&mut s),
            Err(_) => false,
        }
    }
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slack::http::mock::MockHttp;

    fn rotating(expires_at: i64) -> Session {
        Session {
            team_id: "T1".into(),
            user_token: "xoxe.xoxp-old".into(),
            app_token: "xapp-1".into(),
            refresh_token: Some("xoxe-1-r1".into()),
            expires_at: Some(expires_at),
            client_id: Some("123.456".into()),
        }
    }

    #[test]
    fn debug_is_redacted() {
        let s = format!("{:?}", rotating(0));
        assert!(!s.contains("xoxe"), "{s}");
        assert!(!s.contains("xapp"), "{s}");
    }

    #[test]
    fn pasted_token_checks() {
        assert!(validate_pasted("xoxp-1-2-3", "xapp-1-A-2").is_ok());
        assert!(validate_pasted("xoxb-1", "xapp-1")
            .unwrap_err()
            .contains("bot token"));
        assert!(validate_pasted("xoxc-1", "xapp-1")
            .unwrap_err()
            .contains("not supported"));
        assert!(validate_pasted("xoxp-1", "xoxp-2")
            .unwrap_err()
            .contains("xapp-"));
        assert!(validate_pasted("hello", "xapp-1").is_err());
        assert!(
            validate_pasted("  xoxp-1  ", " xapp-1 ").is_ok(),
            "surrounding spaces are trimmed"
        );
    }

    #[test]
    fn memory_store_roundtrip() {
        let store = MemoryStore::default();
        store.save(&rotating(1)).unwrap();
        assert_eq!(
            store.load("T1").unwrap().unwrap().user_token,
            "xoxe.xoxp-old"
        );
        store.delete("T1").unwrap();
        assert_eq!(store.load("T1").unwrap(), None);
    }

    #[test]
    fn rotating_token_refreshes_before_expiry_and_persists() {
        let http = Arc::new(MockHttp::new());
        http.on(
            "oauth.v2.access",
            r#"{"ok":true,"access_token":"xoxe.xoxp-new","refresh_token":"xoxe-1-r2","token_type":"user","expires_in":43200,"team":{"id":"T1"}}"#,
        );
        let store = Arc::new(MemoryStore::default());
        let tok = SessionToken::with_now(
            rotating(1_000_100),
            http.clone(),
            store.clone(),
            Box::new(|| 1_000_000),
        );
        assert_eq!(tok.token().unwrap(), "xoxe.xoxp-new");
        let saved = store.load("T1").unwrap().unwrap();
        assert_eq!(saved.refresh_token.as_deref(), Some("xoxe-1-r2"));
        assert_eq!(
            http.requests()[0].form_value("refresh_token"),
            Some("xoxe-1-r1")
        );
    }

    #[test]
    fn fresh_token_is_not_refreshed() {
        let http = Arc::new(MockHttp::new());
        let tok = SessionToken::with_now(
            rotating(2_000_000),
            http.clone(),
            Arc::new(MemoryStore::default()),
            Box::new(|| 1_000_000),
        );
        assert_eq!(tok.token().unwrap(), "xoxe.xoxp-old");
        assert!(http.requests().is_empty());
    }

    #[test]
    fn expired_token_that_cannot_refresh_is_an_auth_error() {
        let http = Arc::new(MockHttp::new());
        http.on(
            "oauth.v2.access",
            r#"{"ok":false,"error":"invalid_refresh_token"}"#,
        );
        let tok = SessionToken::with_now(
            rotating(999_000),
            http,
            Arc::new(MemoryStore::default()),
            Box::new(|| 1_000_000),
        );
        assert!(tok.token().unwrap_err().is_auth());
    }

    #[test]
    #[ignore = "touches the OS credential store"]
    fn os_keychain_roundtrip() {
        let store = KeyringStore {
            service: "natter-test".into(),
        };
        let s = rotating(5);
        store.save(&s).unwrap();
        assert_eq!(store.load("T1").unwrap(), Some(s));
        store.delete("T1").unwrap();
        assert_eq!(store.load("T1").unwrap(), None);
    }
}
