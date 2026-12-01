//! The real backend (dispatcher, worker pools, Socket Mode loop) against a mocked Slack:
//! scripted Web API responses and a scripted WebSocket. No network.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use natter::backend::{self, Command, Event, Services};
use natter::secrets::{MemoryStore, SecretStore};
use natter::slack::api::FakeClock;
use natter::slack::events::Live;
use natter::slack::http::mock::MockHttp;
use natter::slack::socket::mock::MockConnector;
use natter::slack::socket::Status;

const AUTH: &str = r#"{"ok":true,"url":"https://acme.slack.com/","team":"Acme","user":"robin","team_id":"T0ACME","user_id":"U0ROBIN"}"#;
const CONVERSATIONS: &str = r#"{"ok":true,"channels":[
    {"id":"C0GENERAL","name":"general","is_channel":true,"is_general":true,"is_member":true,"num_members":3},
    {"id":"D0MARA","is_im":true,"user":"U0MARA"}],"response_metadata":{"next_cursor":""}}"#;
const USERS: &str = r#"{"ok":true,"members":[
    {"id":"U0ROBIN","name":"robin","profile":{"real_name":"Robin Hale","display_name":"robin"}},
    {"id":"U0MARA","name":"mara","profile":{"real_name":"Mara Velez","display_name":""}}],"response_metadata":{"next_cursor":""}}"#;
const HISTORY: &str = r#"{"ok":true,"messages":[
    {"type":"message","user":"U0MARA","text":"second","ts":"1700000100.000200"},
    {"type":"message","user":"U0ROBIN","text":"first","ts":"1700000000.000100"}],"has_more":true,
    "response_metadata":{"next_cursor":"bmV4dF90czoxNzAw"}}"#;

fn services(
    http: Arc<MockHttp>,
    connector: Arc<MockConnector>,
    secrets: Arc<MemoryStore>,
) -> Services {
    Services {
        http,
        secrets,
        connector,
        clock: Arc::new(FakeClock::default()),
        open_browser: Arc::new(|_| {}),
        cache_dir: None,
        user_pages: 2,
        socket: true,
        unread_sweep: false,
    }
}

/// Events in arrival order; waiting for one keeps the others for later checks, because the
/// worker pool and the socket thread run concurrently.
struct Events {
    rx: Receiver<Event>,
    seen: Vec<Event>,
}

impl Events {
    fn new(rx: Receiver<Event>) -> Self {
        Self {
            rx,
            seen: Vec::new(),
        }
    }

    fn wait(&mut self, what: &str, pred: impl Fn(&Event) -> bool) -> Event {
        if let Some(i) = self.seen.iter().position(&pred) {
            return self.seen.remove(i);
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(e) if pred(&e) => return e,
                Ok(e) => self.seen.push(e),
                Err(_) => panic!("timed out waiting for {what}; saw {:?}", self.seen),
            }
        }
    }
}

fn mock_slack() -> Arc<MockHttp> {
    let http = Arc::new(MockHttp::new());
    http.always("auth.test", AUTH)
        .always("users.conversations", CONVERSATIONS)
        .always("users.list", USERS)
        .always("emoji.list", r#"{"ok":true,"emoji":{"partyparrot":"https://emoji.slack-edge.com/T0ACME/partyparrot/1.gif"}}"#)
        .always("apps.connections.open", r#"{"ok":true,"url":"wss://wss-primary.slack.com/link/?ticket=abc&app_id=A1"}"#);
    http
}

#[test]
fn sign_in_bootstrap_and_live_events() {
    let http = mock_slack();
    let connector = Arc::new(MockConnector::default());
    connector.script(&[
        r#"{"type":"hello","num_connections":1}"#,
        r#"{"envelope_id":"env-1","type":"events_api","payload":{"event_id":"Ev1","event":{"type":"message","channel":"C0GENERAL","user":"U0MARA","text":"hello <@U0ROBIN>","ts":"1700000200.000300"}}}"#,
        r#"{"envelope_id":"env-2","type":"events_api","payload":{"event_id":"Ev2","event":{"type":"reaction_added","user":"U0MARA","reaction":"tada","item":{"type":"message","channel":"C0GENERAL","ts":"1700000200.000300"}}}}"#,
        r#"{"type":"disconnect","reason":"link_disabled"}"#,
    ]);
    let secrets = Arc::new(MemoryStore::default());
    let (tx, rx) = channel();
    let mut rx = Events::new(rx);
    let handle = backend::spawn(
        services(http.clone(), connector.clone(), secrets.clone()),
        tx,
        Arc::new(|| {}),
    );

    handle.send(Command::AddTokens {
        user_token: " xoxp-1-test ".into(),
        app_token: "xapp-1-test".into(),
    });
    match rx.wait("WorkspaceReady", |e| {
        matches!(e, Event::WorkspaceReady { .. })
    }) {
        Event::WorkspaceReady { info, fresh } => {
            assert!(fresh);
            assert_eq!(info.team_id, "T0ACME");
            assert_eq!(info.user_id, "U0ROBIN");
        }
        _ => unreachable!(),
    }
    // The session went to the secret store (trimmed), not anywhere else.
    let saved = secrets.load("T0ACME").unwrap().expect("session saved");
    assert_eq!(saved.user_token, "xoxp-1-test");
    assert_eq!(saved.app_token, "xapp-1-test");

    match rx.wait("Conversations", |e| {
        matches!(e, Event::Conversations { .. })
    }) {
        Event::Conversations { conversations, .. } => assert_eq!(conversations.len(), 2),
        _ => unreachable!(),
    }
    rx.wait(
        "Users",
        |e| matches!(e, Event::Users { users, .. } if users.len() == 2),
    );
    rx.wait(
        "Emoji",
        |e| matches!(e, Event::Emoji { emoji, .. } if emoji.contains_key("partyparrot")),
    );

    // Live events from Socket Mode arrive as model updates, and every envelope is acked.
    match rx.wait("live message", |e| {
        matches!(
            e,
            Event::Live {
                live: Live::Posted { .. },
                ..
            }
        )
    }) {
        Event::Live {
            team,
            live: Live::Posted { channel, message },
        } => {
            assert_eq!(team, "T0ACME");
            assert_eq!(channel, "C0GENERAL");
            assert!(message.mentions("U0ROBIN"));
        }
        _ => unreachable!(),
    }
    rx.wait("live reaction", |e| {
        matches!(
            e,
            Event::Live {
                live: Live::Reaction { added: true, .. },
                ..
            }
        )
    });
    rx.wait("socket failed", |e| {
        matches!(
            e,
            Event::Connection {
                status: Status::Failed,
                ..
            }
        )
    });
    let sent = connector.sent();
    assert!(sent.iter().any(|s| s.contains("env-1")) && sent.iter().any(|s| s.contains("env-2")));
    // apps.connections.open used the app-level token, the Web API the user token.
    let open = &http.requests_to("apps.connections.open")[0];
    assert_eq!(
        open.header_value("Authorization"),
        Some("Bearer xapp-1-test")
    );
    let conv = &http.requests_to("users.conversations")[0];
    assert_eq!(
        conv.header_value("Authorization"),
        Some("Bearer xoxp-1-test")
    );
}

#[test]
fn history_paging_send_and_failures() {
    let http = mock_slack();
    http.on("conversations.history", HISTORY);
    http.on(
        "conversations.history",
        r#"{"ok":true,"messages":[{"type":"message","user":"U0MARA","text":"zeroth","ts":"1699999000.000100"}],"has_more":false}"#,
    );
    http.on("chat.postMessage", r#"{"ok":true,"channel":"C0GENERAL","ts":"1700000300.000400","message":{"type":"message","user":"U0ROBIN","text":"hi &lt;all&gt;","ts":"1700000300.000400"}}"#);
    http.on(
        "chat.postMessage",
        r#"{"ok":false,"error":"not_in_channel"}"#,
    );
    let connector = Arc::new(MockConnector::default());
    let secrets = Arc::new(MemoryStore::default());
    let mut s = services(http.clone(), connector, secrets);
    s.socket = false;
    let (tx, rx) = channel();
    let mut rx = Events::new(rx);
    let handle = backend::spawn(s, tx, Arc::new(|| {}));
    handle.send(Command::AddTokens {
        user_token: "xoxp-1".into(),
        app_token: "xapp-1".into(),
    });
    rx.wait("ready", |e| matches!(e, Event::WorkspaceReady { .. }));
    let team = "T0ACME".to_string();

    handle.send(Command::OpenConversation {
        team: team.clone(),
        channel: "C0GENERAL".into(),
    });
    let cursor = match rx.wait("history", |e| {
        matches!(e, Event::History { older: false, .. })
    }) {
        Event::History {
            messages,
            next_cursor,
            ..
        } => {
            assert_eq!(messages.len(), 2);
            next_cursor.expect("has more")
        }
        _ => unreachable!(),
    };
    handle.send(Command::LoadOlder {
        team: team.clone(),
        channel: "C0GENERAL".into(),
        cursor: cursor.clone(),
    });
    match rx.wait("older history", |e| {
        matches!(e, Event::History { older: true, .. })
    }) {
        Event::History {
            messages,
            next_cursor,
            ..
        } => {
            assert_eq!(messages[0].text, "zeroth");
            assert_eq!(next_cursor, None);
        }
        _ => unreachable!(),
    }
    let reqs = http.requests_to("conversations.history");
    assert_eq!(reqs[1].form_value("cursor"), Some(cursor.as_str()));

    handle.send(Command::Send {
        team: team.clone(),
        channel: "C0GENERAL".into(),
        thread_ts: None,
        text: "hi &lt;all&gt;".into(),
        local: "local-1".into(),
    });
    match rx.wait("sent", |e| matches!(e, Event::Sent { .. })) {
        Event::Sent { local, message, .. } => {
            assert_eq!(local, "local-1");
            assert_eq!(message.ts, "1700000300.000400");
        }
        _ => unreachable!(),
    }
    handle.send(Command::Send {
        team,
        channel: "C0GENERAL".into(),
        thread_ts: Some("1700000000.000100".into()),
        text: "again".into(),
        local: "local-2".into(),
    });
    match rx.wait("send failed", |e| matches!(e, Event::SendFailed { .. })) {
        Event::SendFailed {
            local,
            error,
            thread_ts,
            ..
        } => {
            assert_eq!(local, "local-2");
            assert_eq!(thread_ts.as_deref(), Some("1700000000.000100"));
            assert!(error.contains("not a member"), "{error}");
        }
        _ => unreachable!(),
    }
}

#[test]
fn bad_token_reports_a_readable_error() {
    let http = Arc::new(MockHttp::new());
    http.on("auth.test", r#"{"ok":false,"error":"invalid_auth"}"#);
    let (tx, rx) = channel();
    let mut rx = Events::new(rx);
    let mut s = services(
        http,
        Arc::new(MockConnector::default()),
        Arc::new(MemoryStore::default()),
    );
    s.socket = false;
    let handle = backend::spawn(s, tx, Arc::new(|| {}));
    handle.send(Command::AddTokens {
        user_token: "xoxp-bad".into(),
        app_token: "xapp-1".into(),
    });
    match rx.wait("sign-in failure", |e| matches!(e, Event::SignInFailed(_))) {
        Event::SignInFailed(msg) => assert!(msg.contains("rejected"), "{msg}"),
        _ => unreachable!(),
    }
}

#[test]
fn restore_without_saved_session_signs_out() {
    let (tx, rx) = channel();
    let mut rx = Events::new(rx);
    let mut s = services(
        Arc::new(MockHttp::new()),
        Arc::new(MockConnector::default()),
        Arc::new(MemoryStore::default()),
    );
    s.socket = false;
    let handle = backend::spawn(s, tx, Arc::new(|| {}));
    handle.send(Command::Restore {
        team_id: "T0GONE".into(),
    });
    rx.wait(
        "signed out",
        |e| matches!(e, Event::SignedOut { team, reason: Some(_) } if team == "T0GONE"),
    );
}

#[test]
fn unread_sweep_counts_messages_after_last_read() {
    let http = mock_slack();
    http.always("conversations.info", r#"{"ok":true,"channel":{"id":"C0GENERAL","name":"general","is_channel":true,"last_read":"1700000000.000100"}}"#);
    http.always(
        "conversations.history",
        r#"{"ok":true,"messages":[
            {"type":"message","user":"U0MARA","text":"<@U0ROBIN> look","ts":"1700000200.000300"},
            {"type":"message","user":"U0MARA","text":"two","ts":"1700000100.000200"},
            {"type":"message","user":"U0ROBIN","text":"mine","ts":"1700000050.000200"}],"has_more":false}"#,
    );
    let (tx, rx) = channel();
    let mut rx = Events::new(rx);
    let mut s = services(
        http,
        Arc::new(MockConnector::default()),
        Arc::new(MemoryStore::default()),
    );
    s.socket = false;
    s.unread_sweep = true;
    let handle = backend::spawn(s, tx, Arc::new(|| {}));
    handle.send(Command::AddTokens {
        user_token: "xoxp-1".into(),
        app_token: "xapp-1".into(),
    });
    match rx.wait(
        "unread",
        |e| matches!(e, Event::Unread { channel, .. } if channel == "C0GENERAL"),
    ) {
        Event::Unread {
            unread,
            mentions,
            last_read,
            ..
        } => {
            assert_eq!((unread, mentions), (2, 1), "own messages don't count");
            assert_eq!(last_read, "1700000000.000100");
        }
        _ => unreachable!(),
    }
}

#[test]
fn image_download_is_decoded_off_thread() {
    let http = mock_slack();
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        4,
        2,
        image::Rgba([1, 2, 3, 255]),
    ))
    .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
    .unwrap();
    http.on_response("files-pri", natter::slack::http::Response::new(200, png));
    let (tx, rx) = channel();
    let mut rx = Events::new(rx);
    let mut s = services(
        http.clone(),
        Arc::new(MockConnector::default()),
        Arc::new(MemoryStore::default()),
    );
    s.socket = false;
    let handle = backend::spawn(s, tx, Arc::new(|| {}));
    handle.send(Command::AddTokens {
        user_token: "xoxp-1".into(),
        app_token: "xapp-1".into(),
    });
    rx.wait("ready", |e| matches!(e, Event::WorkspaceReady { .. }));
    handle.send(Command::FetchImage {
        team: "T0ACME".into(),
        url: "https://files.slack.com/files-pri/T0ACME-F1/a.png".into(),
        max_side: 64,
    });
    match rx.wait("image", |e| matches!(e, Event::Image { .. })) {
        Event::Image { image, .. } => {
            let d = image.expect("decoded");
            assert_eq!((d.width, d.height), (4, 2));
        }
        _ => unreachable!(),
    }
    let req = &http.requests_to("files-pri")[0];
    assert_eq!(req.header_value("Authorization"), Some("Bearer xoxp-1"));
}
