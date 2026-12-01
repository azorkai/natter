//! Socket Mode: Slack pushes events over a WebSocket instead of HTTP callbacks, so a desktop
//! app needs no public URL.
//!
//! The flow (docs.slack.dev/apis/events-api/using-socket-mode):
//! 1. `apps.connections.open` with the app-level token returns a one-off `wss://` URL.
//! 2. Slack sends `hello`, then envelopes `{"envelope_id", "type", "payload", ...}`.
//! 3. Every envelope must be acknowledged with `{"envelope_id": ...}` within 3 seconds,
//!    or Slack retries it (`retry_attempt` > 0).
//! 4. `disconnect` (reason `warning`, `refresh_requested`, `link_disabled`) means: connect again.
//!
//! The transport is behind [`Connector`] so the loop is tested with scripted frames.

use std::collections::VecDeque;
use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context as _, Result};
use serde_json::Value;

/// What one frame from Slack means.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    Hello,
    /// `reason`: `warning`, `refresh_requested`, `link_disabled`, ...
    Disconnect {
        reason: String,
    },
    /// An envelope that must be acknowledged. `event` is the inner Events API event for
    /// `events_api` envelopes (the `payload.event` object), `None` for other types.
    Envelope {
        envelope_id: String,
        kind: String,
        event_id: Option<String>,
        event: Option<Value>,
        retry_attempt: u32,
    },
    /// Anything else (unknown types are ignored, never fatal).
    Other,
}

/// Parses one text frame.
pub fn parse_frame(text: &str) -> Result<Frame> {
    let v: Value = serde_json::from_str(text).context("socket frame is not JSON")?;
    let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
    Ok(match kind {
        "hello" => Frame::Hello,
        "disconnect" => Frame::Disconnect {
            reason: v
                .get("reason")
                .and_then(|r| r.as_str())
                .unwrap_or("unknown")
                .to_string(),
        },
        _ => match v.get("envelope_id").and_then(|e| e.as_str()) {
            Some(id) => {
                let payload = v.get("payload");
                Frame::Envelope {
                    envelope_id: id.to_string(),
                    kind: kind.to_string(),
                    event_id: payload
                        .and_then(|p| p.get("event_id"))
                        .and_then(|e| e.as_str())
                        .map(str::to_string),
                    event: if kind == "events_api" {
                        payload.and_then(|p| p.get("event")).cloned()
                    } else {
                        None
                    },
                    retry_attempt: v.get("retry_attempt").and_then(|r| r.as_u64()).unwrap_or(0)
                        as u32,
                }
            }
            None => Frame::Other,
        },
    })
}

/// The acknowledgement for an envelope.
pub fn ack(envelope_id: &str) -> String {
    serde_json::json!({ "envelope_id": envelope_id }).to_string()
}

/// One open WebSocket.
pub trait Connection: Send {
    /// The next text frame. `Ok(None)` on a read timeout (nothing arrived yet).
    fn read(&mut self) -> Result<Option<String>>;
    fn send(&mut self, text: &str) -> Result<()>;
    fn close(&mut self);
}

/// Opens connections to a `wss://` URL.
pub trait Connector: Send + Sync {
    fn connect(&self, url: &str) -> Result<Box<dyn Connection>>;
}

/// State changes the UI shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    /// Waiting before the next attempt.
    Reconnecting,
    /// Gave up: the app token is invalid. Needs the user.
    Failed,
}

/// What the socket loop needs from the outside world.
pub struct SocketDeps {
    /// Returns a fresh `wss://` URL (calls `apps.connections.open`). `Err((message, fatal))`.
    pub open_url: Box<dyn Fn() -> Result<String, (String, bool)> + Send>,
    pub connector: Arc<dyn Connector>,
    pub on_event: Box<dyn Fn(Value) + Send>,
    pub on_status: Box<dyn Fn(Status, Option<String>) + Send>,
    pub sleep: Box<dyn Fn(Duration) + Send>,
    pub stop: Arc<AtomicBool>,
}

/// Backoff after the n-th failed attempt in a row: 1, 2, 4, ... capped at 60 s.
pub fn backoff(failures: u32) -> Duration {
    Duration::from_secs(1u64 << failures.min(6)).min(Duration::from_secs(60))
}

/// Remembers recently seen `event_id`s so Slack's retries are not shown twice.
#[derive(Default)]
pub struct Dedup {
    seen: VecDeque<String>,
}

impl Dedup {
    const KEEP: usize = 500;

    /// True the first time an id is seen.
    pub fn first_time(&mut self, id: &str) -> bool {
        if self.seen.iter().any(|s| s == id) {
            return false;
        }
        if self.seen.len() >= Self::KEEP {
            self.seen.pop_front();
        }
        self.seen.push_back(id.to_string());
        true
    }
}

/// Runs until `stop` is set: connect, read, ack, deliver, reconnect.
pub fn run(deps: SocketDeps) {
    let mut failures: u32 = 0;
    let mut dedup = Dedup::default();
    while !deps.stop.load(Ordering::SeqCst) {
        (deps.on_status)(Status::Connecting, None);
        let url = match (deps.open_url)() {
            Ok(u) => u,
            Err((msg, fatal)) => {
                if fatal {
                    (deps.on_status)(Status::Failed, Some(msg));
                    return;
                }
                (deps.on_status)(Status::Reconnecting, Some(msg));
                (deps.sleep)(backoff(failures));
                failures += 1;
                continue;
            }
        };
        let mut conn = match deps.connector.connect(&url) {
            Ok(c) => c,
            Err(e) => {
                (deps.on_status)(Status::Reconnecting, Some(format!("{e:#}")));
                (deps.sleep)(backoff(failures));
                failures += 1;
                continue;
            }
        };
        match session(&mut *conn, &deps, &mut dedup, &mut failures) {
            Ok(()) => {}
            Err(e) => {
                log::info!("socket mode: connection ended: {e:#}");
                if !deps.stop.load(Ordering::SeqCst) {
                    (deps.on_status)(Status::Reconnecting, Some(format!("{e:#}")));
                    (deps.sleep)(backoff(failures));
                    failures += 1;
                }
            }
        }
        conn.close();
    }
}

/// One connection. `Ok` when Slack asked us to reconnect (or we were stopped).
fn session(
    conn: &mut dyn Connection,
    deps: &SocketDeps,
    dedup: &mut Dedup,
    failures: &mut u32,
) -> Result<()> {
    loop {
        if deps.stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        let Some(text) = conn.read()? else { continue };
        let frame = match parse_frame(&text) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("socket mode: {e:#}");
                continue;
            }
        };
        match frame {
            Frame::Hello => {
                *failures = 0;
                (deps.on_status)(Status::Connected, None);
            }
            Frame::Disconnect { reason } => {
                log::info!("socket mode: disconnect ({reason}), reconnecting");
                if reason == "link_disabled" {
                    (deps.on_status)(
                        Status::Failed,
                        Some("Socket Mode was turned off for this app.".into()),
                    );
                    deps.stop.store(true, Ordering::SeqCst);
                }
                return Ok(());
            }
            Frame::Envelope {
                envelope_id,
                event_id,
                event,
                ..
            } => {
                // Ack first: Slack retries anything not acknowledged within 3 seconds.
                conn.send(&ack(&envelope_id))?;
                let fresh = event_id
                    .as_deref()
                    .map(|id| dedup.first_time(id))
                    .unwrap_or(true);
                if let (true, Some(ev)) = (fresh, event) {
                    (deps.on_event)(ev);
                }
            }
            Frame::Other => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The real transport: tungstenite over rustls, blocking with a read timeout.

type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_millis(500);

pub struct TungsteniteConnector;

struct TungsteniteConnection {
    ws: tungstenite::WebSocket<Tls>,
    idle: Duration,
}

impl Connector for TungsteniteConnector {
    fn connect(&self, url: &str) -> Result<Box<dyn Connection>> {
        let rest = url
            .strip_prefix("wss://")
            .ok_or_else(|| anyhow!("Socket Mode URL is not wss://"))?;
        let host = rest
            .split(['/', '?'])
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .to_string();
        let addr = (host.as_str(), 443u16)
            .to_socket_addrs()
            .context("resolve Socket Mode host")?
            .next()
            .ok_or_else(|| anyhow!("no address for {host}"))?;
        let tcp = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).context("tcp connect")?;
        tcp.set_nodelay(true).ok();
        tcp.set_read_timeout(Some(CONNECT_TIMEOUT)).ok();
        tcp.set_write_timeout(Some(CONNECT_TIMEOUT)).ok();
        let name = rustls::pki_types::ServerName::try_from(host.clone())
            .map_err(|e| anyhow!("bad server name: {e}"))?;
        let conn = rustls::ClientConnection::new(super::http::tls_config()?, name)
            .context("tls client")?;
        let tls: Tls = rustls::StreamOwned::new(conn, tcp);
        let (ws, _resp) = tungstenite::client(url, tls).map_err(|e| match e {
            tungstenite::HandshakeError::Failure(e) => anyhow!("websocket handshake: {e}"),
            tungstenite::HandshakeError::Interrupted(_) => {
                anyhow!("websocket handshake interrupted")
            }
        })?;
        ws.get_ref().sock.set_read_timeout(Some(READ_TIMEOUT)).ok();
        Ok(Box::new(TungsteniteConnection {
            ws,
            idle: Duration::ZERO,
        }))
    }
}

/// No frame (not even a ping) for this long means the connection is dead.
const DEAD_AFTER: Duration = Duration::from_secs(90);

impl Connection for TungsteniteConnection {
    fn read(&mut self) -> Result<Option<String>> {
        match self.ws.read() {
            Ok(tungstenite::Message::Text(t)) => {
                self.idle = Duration::ZERO;
                Ok(Some(t.to_string()))
            }
            Ok(tungstenite::Message::Close(_)) => Err(anyhow!("closed by Slack")),
            Ok(_) => {
                // Pings are answered by tungstenite on the next write/flush.
                self.idle = Duration::ZERO;
                self.ws.flush().ok();
                Ok(None)
            }
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                self.idle += READ_TIMEOUT;
                self.ws.flush().ok();
                if self.idle >= DEAD_AFTER {
                    return Err(anyhow!("no traffic for {} s", DEAD_AFTER.as_secs()));
                }
                Ok(None)
            }
            Err(e) => Err(anyhow!("websocket: {e}")),
        }
    }

    fn send(&mut self, text: &str) -> Result<()> {
        self.ws
            .send(tungstenite::Message::text(text.to_string()))
            .context("websocket send")
    }

    fn close(&mut self) {
        self.ws.close(None).ok();
        self.ws.flush().ok();
    }
}

pub mod mock {
    //! Scripted connections: each `connect` hands out the next script; every sent frame is kept.

    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use anyhow::{anyhow, Result};

    use super::{Connection, Connector};

    #[derive(Default)]
    pub struct MockConnector {
        scripts: Mutex<VecDeque<Vec<String>>>,
        pub sent: Arc<Mutex<Vec<String>>>,
        pub urls: Mutex<Vec<String>>,
    }

    impl MockConnector {
        pub fn script(&self, frames: &[&str]) -> &Self {
            if let Ok(mut s) = self.scripts.lock() {
                s.push_back(frames.iter().map(|f| f.to_string()).collect());
            }
            self
        }
        pub fn sent(&self) -> Vec<String> {
            self.sent.lock().map(|s| s.clone()).unwrap_or_default()
        }
        pub fn urls(&self) -> Vec<String> {
            self.urls.lock().map(|s| s.clone()).unwrap_or_default()
        }
    }

    struct MockConnection {
        frames: VecDeque<String>,
        sent: Arc<Mutex<Vec<String>>>,
    }

    impl Connector for MockConnector {
        fn connect(&self, url: &str) -> Result<Box<dyn Connection>> {
            if let Ok(mut u) = self.urls.lock() {
                u.push(url.to_string());
            }
            let frames = self
                .scripts
                .lock()
                .ok()
                .and_then(|mut s| s.pop_front())
                .ok_or_else(|| anyhow!("mock: no more connections"))?;
            Ok(Box::new(MockConnection {
                frames: frames.into(),
                sent: self.sent.clone(),
            }))
        }
    }

    impl Connection for MockConnection {
        fn read(&mut self) -> Result<Option<String>> {
            self.frames
                .pop_front()
                .map(Some)
                .ok_or_else(|| anyhow!("mock: end of script"))
        }
        fn send(&mut self, text: &str) -> Result<()> {
            if let Ok(mut s) = self.sent.lock() {
                s.push(text.to_string());
            }
            Ok(())
        }
        fn close(&mut self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::mock::MockConnector;
    use super::*;
    use std::sync::Mutex;

    // Envelope shapes from the Socket Mode documentation.
    const HELLO: &str = r#"{"type":"hello","num_connections":1,"debug_info":{"host":"applink-1","build_number":10,"approximate_connection_time":18060},"connection_info":{"app_id":"A01K58AR4RF"}}"#;
    const MESSAGE: &str = r#"{"envelope_id":"dbdd0ef3-1543-4f94-bfb4-133d0e6c1545","payload":{"token":"x","team_id":"T1","api_app_id":"A1","event":{"type":"message","channel":"C1","user":"U2","text":"hello <@U1>","ts":"1700000000.000100","channel_type":"channel"},"type":"event_callback","event_id":"Ev01","event_time":1700000000},"type":"events_api","accepts_response_payload":false,"retry_attempt":0,"retry_reason":""}"#;
    const MESSAGE_RETRY: &str = r#"{"envelope_id":"aaaa-retry","payload":{"event":{"type":"message","channel":"C1","user":"U2","text":"hello <@U1>","ts":"1700000000.000100"},"type":"event_callback","event_id":"Ev01"},"type":"events_api","retry_attempt":1,"retry_reason":"timeout"}"#;
    const REACTION: &str = r#"{"envelope_id":"e2","payload":{"event":{"type":"reaction_added","user":"U2","reaction":"tada","item":{"type":"message","channel":"C1","ts":"1700000000.000100"},"event_ts":"1700000001.0"},"type":"event_callback","event_id":"Ev02"},"type":"events_api","retry_attempt":0}"#;
    const SLASH: &str = r#"{"envelope_id":"e3","payload":{"command":"/x"},"type":"slash_commands","accepts_response_payload":true}"#;
    const REFRESH: &str =
        r#"{"type":"disconnect","reason":"refresh_requested","debug_info":{"host":"applink-3"}}"#;
    const DISABLED: &str =
        r#"{"type":"disconnect","reason":"link_disabled","debug_info":{"host":"applink-3"}}"#;

    #[test]
    fn parses_documented_frames() {
        assert_eq!(parse_frame(HELLO).unwrap(), Frame::Hello);
        assert_eq!(
            parse_frame(REFRESH).unwrap(),
            Frame::Disconnect {
                reason: "refresh_requested".into()
            }
        );
        match parse_frame(MESSAGE).unwrap() {
            Frame::Envelope {
                envelope_id,
                kind,
                event_id,
                event,
                retry_attempt,
            } => {
                assert_eq!(envelope_id, "dbdd0ef3-1543-4f94-bfb4-133d0e6c1545");
                assert_eq!(kind, "events_api");
                assert_eq!(event_id.as_deref(), Some("Ev01"));
                assert_eq!(event.unwrap()["text"], "hello <@U1>");
                assert_eq!(retry_attempt, 0);
            }
            other => panic!("{other:?}"),
        }
        match parse_frame(SLASH).unwrap() {
            Frame::Envelope { kind, event, .. } => {
                assert_eq!(kind, "slash_commands");
                assert!(event.is_none());
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            parse_frame(r#"{"type":"something_new"}"#).unwrap(),
            Frame::Other
        );
        assert!(parse_frame("not json").is_err());
    }

    #[test]
    fn ack_shape() {
        let v: Value = serde_json::from_str(&ack("abc")).unwrap();
        assert_eq!(v, serde_json::json!({"envelope_id": "abc"}));
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff(0), Duration::from_secs(1));
        assert_eq!(backoff(3), Duration::from_secs(8));
        assert_eq!(backoff(20), Duration::from_secs(60));
    }

    struct Recorder {
        events: Arc<Mutex<Vec<Value>>>,
        statuses: Arc<Mutex<Vec<Status>>>,
        sleeps: Arc<Mutex<Vec<Duration>>>,
        opens: Arc<Mutex<u32>>,
    }

    fn deps(
        connector: Arc<MockConnector>,
        opens_ok: u32,
        fatal_after: bool,
    ) -> (SocketDeps, Recorder) {
        let rec = Recorder {
            events: Default::default(),
            statuses: Default::default(),
            sleeps: Default::default(),
            opens: Default::default(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (e, s, sl, o) = (
            rec.events.clone(),
            rec.statuses.clone(),
            rec.sleeps.clone(),
            rec.opens.clone(),
        );
        let stop_open = stop.clone();
        let d = SocketDeps {
            open_url: Box::new(move || {
                let mut n = o.lock().unwrap();
                *n += 1;
                if *n > opens_ok {
                    stop_open.store(true, Ordering::SeqCst);
                    return Err(("invalid_app_token".into(), fatal_after));
                }
                Ok(format!(
                    "wss://wss-primary.slack.com/link/?ticket=t{n}&app_id=A1"
                ))
            }),
            connector,
            on_event: Box::new(move |v| e.lock().unwrap().push(v)),
            on_status: Box::new(move |st, _| s.lock().unwrap().push(st)),
            sleep: Box::new(move |d| sl.lock().unwrap().push(d)),
            stop,
        };
        (d, rec)
    }

    #[test]
    fn acks_every_envelope_dedups_retries_and_reconnects_on_refresh() {
        let c = Arc::new(MockConnector::default());
        c.script(&[HELLO, MESSAGE, MESSAGE_RETRY, SLASH, REFRESH]);
        c.script(&[HELLO, REACTION, DISABLED]);
        let (d, rec) = deps(c.clone(), 10, true);
        run(d);

        // Every envelope acked, in order, including the retry and the slash command.
        let acked: Vec<String> = c
            .sent()
            .iter()
            .map(|s| {
                serde_json::from_str::<Value>(s).unwrap()["envelope_id"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(
            acked,
            [
                "dbdd0ef3-1543-4f94-bfb4-133d0e6c1545",
                "aaaa-retry",
                "e3",
                "e2"
            ]
        );

        // The retried message is delivered once; the slash command not at all.
        let events = rec.events.lock().unwrap();
        let kinds: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["message", "reaction_added"]);

        // refresh_requested → a second apps.connections.open and a second URL, no backoff sleep.
        assert_eq!(c.urls().len(), 2);
        assert!(c.urls()[1].contains("ticket=t2"));
        assert!(rec.sleeps.lock().unwrap().is_empty());
        let st = rec.statuses.lock().unwrap();
        assert_eq!(st.iter().filter(|s| **s == Status::Connected).count(), 2);
        assert_eq!(
            st.last(),
            Some(&Status::Failed),
            "link_disabled stops the loop"
        );
    }

    #[test]
    fn dropped_connection_backs_off_and_retries() {
        let c = Arc::new(MockConnector::default());
        // First connection dies right after hello (end of script = read error), second too.
        c.script(&[HELLO]);
        c.script(&[]);
        let (d, rec) = deps(c.clone(), 2, true);
        run(d);
        assert_eq!(
            *rec.sleeps.lock().unwrap(),
            vec![Duration::from_secs(1), Duration::from_secs(2)]
        );
        assert_eq!(*rec.opens.lock().unwrap(), 3);
        assert_eq!(rec.statuses.lock().unwrap().last(), Some(&Status::Failed));
    }

    #[test]
    fn transient_open_failure_is_retried() {
        let c = Arc::new(MockConnector::default());
        let (d, rec) = deps(c, 0, false);
        run(d);
        // Non-fatal error: status Reconnecting with a backoff, then the stop flag ends the loop.
        assert!(rec.statuses.lock().unwrap().contains(&Status::Reconnecting));
        assert_eq!(rec.sleeps.lock().unwrap().len(), 1);
    }

    #[test]
    fn dedup_forgets_old_ids() {
        let mut d = Dedup::default();
        assert!(d.first_time("a"));
        assert!(!d.first_time("a"));
        for i in 0..Dedup::KEEP {
            d.first_time(&i.to_string());
        }
        assert!(d.first_time("a"), "evicted after KEEP newer ids");
    }
}
