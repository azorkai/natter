//! The backend: everything that touches the network runs here, never on the UI thread.
//!
//! The UI sends [`Command`]s and receives [`Event`]s over channels. A dispatcher thread owns the
//! signed-in workspaces; Web API calls run on a small worker pool, image downloads on a second
//! one, and each workspace has one Socket Mode thread. All network access goes through the
//! [`Http`] and [`Connector`] traits, so the whole backend runs against mocks in tests.

pub mod demo;
mod pool;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use crate::images::{self, Decoded};
use crate::model::{Conversation, Message, SearchHits, User, WorkspaceInfo};
use crate::secrets::{SecretStore, Session, SessionToken};
use crate::slack::api::{ApiError, Clock, SlackApi, SystemClock, TokenProvider};
use crate::slack::events::{self, Live};
use crate::slack::http::Http;
use crate::slack::oauth;
use crate::slack::socket::{self, Connector, Status};
use crate::slack::types;

pub use pool::Pool;

/// Requests from the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Sign in with pasted tokens.
    AddTokens {
        user_token: String,
        app_token: String,
    },
    /// Sign in with Slack (OAuth v2 + PKCE + loopback redirect).
    StartOAuth {
        client_id: String,
        app_token: String,
    },
    CancelOAuth,
    /// Load a saved workspace from the keychain and connect.
    Restore {
        team_id: String,
    },
    SignOut {
        team: String,
    },
    ReloadConversations {
        team: String,
    },
    OpenConversation {
        team: String,
        channel: String,
    },
    LoadOlder {
        team: String,
        channel: String,
        cursor: String,
    },
    OpenThread {
        team: String,
        channel: String,
        ts: String,
    },
    Send {
        team: String,
        channel: String,
        thread_ts: Option<String>,
        text: String,
        local: String,
    },
    Edit {
        team: String,
        channel: String,
        ts: String,
        text: String,
    },
    Delete {
        team: String,
        channel: String,
        ts: String,
    },
    React {
        team: String,
        channel: String,
        ts: String,
        name: String,
        add: bool,
    },
    MarkRead {
        team: String,
        channel: String,
        ts: String,
    },
    Search {
        team: String,
        query: String,
        page: u32,
    },
    LoadUser {
        team: String,
        user: String,
    },
    FetchImage {
        team: String,
        url: String,
        max_side: u32,
    },
    Upload {
        team: String,
        channel: String,
        thread_ts: Option<String>,
        path: PathBuf,
        comment: String,
    },
}

/// Results for the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A workspace is signed in (new or restored). `fresh` = just added by the user.
    WorkspaceReady {
        info: WorkspaceInfo,
        fresh: bool,
    },
    SignedOut {
        team: String,
        reason: Option<String>,
    },
    OAuthWaiting {
        url: String,
    },
    SignInFailed(String),
    Users {
        team: String,
        users: Vec<User>,
    },
    Conversations {
        team: String,
        conversations: Vec<Conversation>,
    },
    Emoji {
        team: String,
        emoji: HashMap<String, String>,
    },
    History {
        team: String,
        channel: String,
        messages: Vec<Message>,
        next_cursor: Option<String>,
        older: bool,
    },
    Thread {
        team: String,
        channel: String,
        ts: String,
        messages: Vec<Message>,
    },
    Sent {
        team: String,
        channel: String,
        thread_ts: Option<String>,
        local: String,
        message: Message,
    },
    SendFailed {
        team: String,
        channel: String,
        thread_ts: Option<String>,
        local: String,
        error: String,
    },
    Unread {
        team: String,
        channel: String,
        unread: u32,
        mentions: u32,
        last_read: String,
    },
    Live {
        team: String,
        live: Live,
    },
    Connection {
        team: String,
        status: Status,
        note: Option<String>,
    },
    SearchResults {
        team: String,
        query: String,
        page: SearchHits,
    },
    UserLoaded {
        team: String,
        user: User,
    },
    Image {
        url: String,
        image: Result<Decoded, String>,
    },
    UploadDone {
        team: String,
        channel: String,
        name: String,
    },
    /// Something failed; shown as a dismissible banner.
    Error {
        team: Option<String>,
        message: String,
    },
}

/// Talks to the backend. Cheap to clone.
#[derive(Clone)]
pub struct Handle {
    tx: Sender<Command>,
}

impl Handle {
    pub fn send(&self, c: Command) {
        if self.tx.send(c).is_err() {
            log::warn!("backend is gone");
        }
    }
}

/// A handle whose commands go nowhere but can be observed (UI tests, screenshots).
pub fn detached() -> (Handle, Receiver<Command>) {
    let (tx, rx) = channel();
    (Handle { tx }, rx)
}

/// Everything the backend needs from the outside world.
#[derive(Clone)]
pub struct Services {
    pub http: Arc<dyn Http>,
    pub secrets: Arc<dyn SecretStore>,
    pub connector: Arc<dyn Connector>,
    pub clock: Arc<dyn Clock>,
    /// Opens the sign-in page in the user's browser.
    pub open_browser: Arc<dyn Fn(&str) + Send + Sync>,
    /// Users/channels cache (no secrets). `None` disables it.
    pub cache_dir: Option<PathBuf>,
    /// How many pages of `users.list` (200 each) to load up front.
    pub user_pages: usize,
    /// Whether to start Socket Mode (off in some tests).
    pub socket: bool,
    /// Sweep unread counts for every conversation after connecting.
    pub unread_sweep: bool,
}

impl Services {
    pub fn real() -> Self {
        Self {
            http: Arc::new(crate::slack::http::UreqHttp::default()),
            secrets: Arc::new(crate::secrets::KeyringStore::default()),
            connector: Arc::new(socket::TungsteniteConnector),
            clock: Arc::new(SystemClock),
            open_browser: Arc::new(|url: &str| {
                if let Err(e) = open::that_detached(url) {
                    log::warn!("could not open the browser: {e}");
                }
            }),
            cache_dir: crate::config::cache_dir(),
            user_pages: 5,
            socket: true,
            unread_sweep: true,
        }
    }
}

struct Ws {
    info: WorkspaceInfo,
    api: Arc<SlackApi>,
    app_token: String,
    socket_stop: Arc<AtomicBool>,
}

impl Drop for Ws {
    fn drop(&mut self) {
        self.socket_stop.store(true, Ordering::SeqCst);
    }
}

enum Internal {
    Ui(Command),
    Verify(Session),
    Registered {
        session: Session,
        info: WorkspaceInfo,
        fresh: bool,
    },
}

/// Starts the backend. `wake` asks the UI to repaint after events were queued.
pub fn spawn(
    services: Services,
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Handle {
    let (tx, rx) = channel::<Command>();
    let (itx, irx) = channel::<Internal>();
    // Forward UI commands into the internal queue.
    let fwd = itx.clone();
    std::thread::Builder::new()
        .name("natter-commands".into())
        .spawn(move || {
            while let Ok(c) = rx.recv() {
                if fwd.send(Internal::Ui(c)).is_err() {
                    break;
                }
            }
        })
        .ok();
    let emit: Emitter = Arc::new(move |e: Event| {
        if events.send(e).is_ok() {
            wake();
        }
    });
    std::thread::Builder::new()
        .name("natter-backend".into())
        .spawn(move || Dispatcher::new(services, emit, itx).run(irx))
        .ok();
    Handle { tx }
}

type Emitter = Arc<dyn Fn(Event) + Send + Sync>;

struct Dispatcher {
    services: Services,
    emit: Emitter,
    internal: Sender<Internal>,
    workspaces: HashMap<String, Arc<Ws>>,
    api_pool: Pool,
    image_pool: Pool,
    oauth_cancel: Arc<AtomicBool>,
}

fn err_event(team: &str, e: &ApiError) -> Event {
    Event::Error {
        team: Some(team.to_string()),
        message: e.to_string(),
    }
}

impl Dispatcher {
    fn new(services: Services, emit: Emitter, internal: Sender<Internal>) -> Self {
        Self {
            services,
            emit,
            internal,
            workspaces: HashMap::new(),
            api_pool: Pool::new("natter-api", 4),
            image_pool: Pool::new("natter-img", 3),
            oauth_cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    fn run(mut self, rx: Receiver<Internal>) {
        while let Ok(msg) = rx.recv() {
            match msg {
                Internal::Ui(c) => self.command(c),
                Internal::Verify(session) => self.verify(session, true),
                Internal::Registered {
                    session,
                    info,
                    fresh,
                } => self.register(session, info, fresh),
            }
        }
    }

    fn ws(&self, team: &str) -> Option<Arc<Ws>> {
        let ws = self.workspaces.get(team).cloned();
        if ws.is_none() {
            log::warn!("command for unknown workspace {team}");
        }
        ws
    }

    /// Runs `f` with the workspace's API on the worker pool.
    fn job(&self, team: &str, f: impl FnOnce(&Ws, &Emitter) + Send + 'static) {
        let Some(ws) = self.ws(team) else { return };
        let emit = self.emit.clone();
        self.api_pool.run(move || f(&ws, &emit));
    }

    fn make_api(&self, session: &Session) -> (Arc<SlackApi>, Arc<SessionToken>) {
        let token = Arc::new(SessionToken::new(
            session.clone(),
            self.services.http.clone(),
            self.services.secrets.clone(),
        ));
        let api = Arc::new(SlackApi::with_clock(
            self.services.http.clone(),
            token.clone() as Arc<dyn TokenProvider>,
            self.services.clock.clone(),
        ));
        (api, token)
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::AddTokens {
                user_token,
                app_token,
            } => {
                let session = Session {
                    user_token: user_token.trim().to_string(),
                    app_token: app_token.trim().to_string(),
                    ..Default::default()
                };
                self.verify(session, true);
            }
            Command::StartOAuth {
                client_id,
                app_token,
            } => self.start_oauth(client_id, app_token),
            Command::CancelOAuth => self.oauth_cancel.store(true, Ordering::SeqCst),
            Command::Restore { team_id } => match self.services.secrets.load(&team_id) {
                Ok(Some(session)) => self.verify(session, false),
                Ok(None) => (self.emit)(Event::SignedOut {
                    team: team_id,
                    reason: Some("No saved token for this workspace. Sign in again.".into()),
                }),
                Err(e) => (self.emit)(Event::Error {
                    team: Some(team_id),
                    message: e,
                }),
            },
            Command::SignOut { team } => {
                self.workspaces.remove(&team);
                if let Err(e) = self.services.secrets.delete(&team) {
                    (self.emit)(Event::Error {
                        team: Some(team.clone()),
                        message: e,
                    });
                }
                (self.emit)(Event::SignedOut { team, reason: None });
            }
            Command::ReloadConversations { team } => {
                self.job(&team, |ws, emit| match ws.api.conversations() {
                    Ok(list) => emit(Event::Conversations {
                        team: ws.info.team_id.clone(),
                        conversations: list.iter().map(Conversation::from_slack).collect(),
                    }),
                    Err(e) => emit(err_event(&ws.info.team_id, &e)),
                })
            }
            Command::OpenConversation { team, channel } => {
                self.job(&team, move |ws, emit| {
                    match ws.api.history(&channel, None, 50, None) {
                        Ok(page) => emit(Event::History {
                            team: ws.info.team_id.clone(),
                            channel,
                            messages: page.messages.iter().map(Message::from_slack).collect(),
                            next_cursor: page.next_cursor,
                            older: false,
                        }),
                        Err(e) => emit(err_event(&ws.info.team_id, &e)),
                    }
                })
            }
            Command::LoadOlder {
                team,
                channel,
                cursor,
            } => self.job(&team, move |ws, emit| {
                match ws.api.history(&channel, Some(&cursor), 100, None) {
                    Ok(page) => emit(Event::History {
                        team: ws.info.team_id.clone(),
                        channel,
                        messages: page.messages.iter().map(Message::from_slack).collect(),
                        next_cursor: page.next_cursor,
                        older: true,
                    }),
                    Err(e) => emit(err_event(&ws.info.team_id, &e)),
                }
            }),
            Command::OpenThread { team, channel, ts } => {
                self.job(&team, move |ws, emit| match ws.api.replies(&channel, &ts) {
                    Ok(list) => emit(Event::Thread {
                        team: ws.info.team_id.clone(),
                        channel,
                        ts,
                        messages: list.iter().map(Message::from_slack).collect(),
                    }),
                    Err(e) => emit(err_event(&ws.info.team_id, &e)),
                })
            }
            Command::Send {
                team,
                channel,
                thread_ts,
                text,
                local,
            } => self.job(&team, move |ws, emit| {
                let team = ws.info.team_id.clone();
                match ws.api.post_message(&channel, &text, thread_ts.as_deref()) {
                    Ok(m) => {
                        let mut message = Message::from_slack(&m);
                        if message.user.is_empty() {
                            message.user = ws.info.user_id.clone();
                        }
                        emit(Event::Sent {
                            team,
                            channel,
                            thread_ts,
                            local,
                            message,
                        })
                    }
                    Err(e) => emit(Event::SendFailed {
                        team,
                        channel,
                        thread_ts,
                        local,
                        error: e.to_string(),
                    }),
                }
            }),
            Command::Edit {
                team,
                channel,
                ts,
                text,
            } => self.job(&team, move |ws, emit| {
                if let Err(e) = ws.api.update_message(&channel, &ts, &text) {
                    emit(err_event(&ws.info.team_id, &e));
                }
            }),
            Command::Delete { team, channel, ts } => self.job(&team, move |ws, emit| {
                match ws.api.delete_message(&channel, &ts) {
                    // Socket Mode will also tell us; deleting locally right away feels instant.
                    Ok(()) => emit(Event::Live {
                        team: ws.info.team_id.clone(),
                        live: Live::Deleted { channel, ts },
                    }),
                    Err(e) => emit(err_event(&ws.info.team_id, &e)),
                }
            }),
            Command::React {
                team,
                channel,
                ts,
                name,
                add,
            } => self.job(&team, move |ws, emit| {
                if let Err(e) = ws.api.react(&channel, &ts, &name, add) {
                    // Undo the optimistic change.
                    emit(Event::Live {
                        team: ws.info.team_id.clone(),
                        live: Live::Reaction {
                            channel,
                            ts,
                            name,
                            user: ws.info.user_id.clone(),
                            added: !add,
                        },
                    });
                    emit(err_event(&ws.info.team_id, &e));
                }
            }),
            Command::MarkRead { team, channel, ts } => self.job(&team, move |ws, _| {
                if let Err(e) = ws.api.mark(&channel, &ts) {
                    log::info!("conversations.mark: {e}");
                }
            }),
            Command::Search { team, query, page } => {
                self.job(&team, move |ws, emit| match ws.api.search(&query, page) {
                    Ok(page) => emit(Event::SearchResults {
                        team: ws.info.team_id.clone(),
                        query,
                        page: SearchHits::from_slack(&page),
                    }),
                    Err(e) => emit(err_event(&ws.info.team_id, &e)),
                })
            }
            Command::LoadUser { team, user } => self.job(&team, move |ws, emit| {
                let team = ws.info.team_id.clone();
                match ws.api.user_info(&user) {
                    Ok(u) => {
                        let mut u = User::from_slack(&u);
                        u.presence = ws.api.presence(&user).ok();
                        emit(Event::UserLoaded { team, user: u });
                    }
                    Err(e) => emit(err_event(&team, &e)),
                }
            }),
            Command::FetchImage {
                team,
                url,
                max_side,
            } => {
                let Some(ws) = self.workspaces.get(&team).cloned() else {
                    (self.emit)(Event::Image {
                        url,
                        image: Err("not signed in".into()),
                    });
                    return;
                };
                let emit = self.emit.clone();
                self.image_pool.run(move || {
                    let image = ws
                        .api
                        .download(&url)
                        .map_err(|e| e.to_string())
                        .and_then(|b| images::decode(&b, max_side));
                    emit(Event::Image { url, image });
                });
            }
            Command::Upload {
                team,
                channel,
                thread_ts,
                path,
                comment,
            } => self.job(&team, move |ws, emit| {
                let team = ws.info.team_id.clone();
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "file".into());
                let data = match std::fs::metadata(&path) {
                    Ok(m) if m.len() > 1024 * 1024 * 1024 => {
                        Err("Files over 1 GB can't be uploaded from natter.".to_string())
                    }
                    _ => std::fs::read(&path).map_err(|e| format!("Can't read {name}: {e}")),
                };
                let result = data.and_then(|d| {
                    ws.api
                        .upload(&channel, &name, d, thread_ts.as_deref(), Some(&comment))
                        .map_err(|e| e.to_string())
                });
                match result {
                    Ok(_) => emit(Event::UploadDone {
                        team,
                        channel,
                        name,
                    }),
                    Err(message) => emit(Event::Error {
                        team: Some(team),
                        message,
                    }),
                }
            }),
        }
    }

    /// Checks a session with `auth.test` on the pool, then registers it.
    fn verify(&self, mut session: Session, fresh: bool) {
        let (api, _) = self.make_api(&session);
        let emit = self.emit.clone();
        let internal = self.internal.clone();
        let secrets = self.services.secrets.clone();
        self.api_pool.run(move || match api.auth_test() {
            Ok(auth) => {
                session.team_id = auth.team_id.clone();
                if fresh {
                    if let Err(e) = secrets.save(&session) {
                        emit(Event::SignInFailed(e));
                        return;
                    }
                }
                let info = WorkspaceInfo {
                    team_id: auth.team_id,
                    team_name: auth.team,
                    user_id: auth.user_id,
                    user_name: auth.user,
                    url: auth.url,
                };
                internal
                    .send(Internal::Registered {
                        session,
                        info,
                        fresh,
                    })
                    .ok();
            }
            Err(e) if fresh => emit(Event::SignInFailed(e.to_string())),
            Err(e) if e.is_auth() => emit(Event::SignedOut {
                team: session.team_id.clone(),
                reason: Some(e.to_string()),
            }),
            Err(e) => {
                // Offline at start-up: show the workspace as disconnected, keep the session.
                emit(Event::Connection {
                    team: session.team_id.clone(),
                    status: Status::Reconnecting,
                    note: Some(e.to_string()),
                });
            }
        });
    }

    fn register(&mut self, session: Session, info: WorkspaceInfo, fresh: bool) {
        let (api, _) = self.make_api(&session);
        let ws = Arc::new(Ws {
            info: info.clone(),
            api,
            app_token: session.app_token.clone(),
            socket_stop: Arc::new(AtomicBool::new(false)),
        });
        self.workspaces.insert(info.team_id.clone(), ws.clone());
        (self.emit)(Event::WorkspaceReady { info, fresh });
        let services = self.services.clone();
        let emit = self.emit.clone();
        let boot = ws.clone();
        self.api_pool
            .run(move || bootstrap(&boot, &services, &emit));
        if self.services.socket {
            self.start_socket(ws);
        }
    }

    fn start_socket(&self, ws: Arc<Ws>) {
        let team = ws.info.team_id.clone();
        let own = ws.info.user_id.clone();
        let emit_ev = self.emit.clone();
        let emit_st = self.emit.clone();
        let api = ws.api.clone();
        let app_token = ws.app_token.clone();
        let (t1, t2) = (team.clone(), team.clone());
        let deps = socket::SocketDeps {
            open_url: Box::new(move || {
                api.connections_open(&app_token).map_err(|e| {
                    let fatal = matches!(
                        e.code(),
                        Some(
                            "invalid_auth"
                                | "not_authed"
                                | "invalid_app_token"
                                | "not_allowed_token_type"
                                | "token_revoked"
                        )
                    );
                    (e.to_string(), fatal)
                })
            }),
            connector: self.services.connector.clone(),
            on_event: Box::new(move |v| {
                if let Some(live) = events::translate(&v, &own) {
                    emit_ev(Event::Live {
                        team: t1.clone(),
                        live,
                    });
                }
            }),
            on_status: Box::new(move |status, note| {
                emit_st(Event::Connection {
                    team: t2.clone(),
                    status,
                    note,
                })
            }),
            sleep: Box::new(std::thread::sleep),
            stop: ws.socket_stop.clone(),
        };
        std::thread::Builder::new()
            .name(format!("natter-socket-{team}"))
            .spawn(move || socket::run(deps))
            .ok();
    }

    fn start_oauth(&mut self, client_id: String, app_token: String) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.oauth_cancel = cancel.clone();
        let emit = self.emit.clone();
        let http = self.services.http.clone();
        let open = self.services.open_browser.clone();
        let internal = self.internal.clone();
        let client_id = client_id.trim().to_string();
        let app_token = app_token.trim().to_string();
        // Its own thread: waiting for the browser can take minutes.
        std::thread::Builder::new()
            .name("natter-oauth".into())
            .spawn(move || {
                let listener = match oauth::listen() {
                    Ok(l) => l,
                    Err(e) => return emit(Event::SignInFailed(e)),
                };
                let pkce = oauth::Pkce::generate();
                let state = oauth::random_state();
                let url = oauth::authorize_url(&client_id, &pkce, &state);
                emit(Event::OAuthWaiting { url: url.clone() });
                open(&url);
                let code =
                    match oauth::wait_for_code(&listener, &state, Duration::from_secs(600), &|| {
                        cancel.load(Ordering::SeqCst)
                    }) {
                        Ok(c) => c,
                        Err(e) => return emit(Event::SignInFailed(e)),
                    };
                match oauth::exchange(&*http, &client_id, &code, &pkce) {
                    Ok(t) => {
                        let session = Session {
                            team_id: t.team_id,
                            user_token: t.access_token,
                            app_token,
                            refresh_token: t.refresh_token,
                            expires_at: t.expires_at,
                            client_id: Some(client_id),
                        };
                        // Same path as pasted tokens: auth.test, save, connect.
                        internal.send(Internal::Verify(session)).ok();
                    }
                    Err(e) => emit(Event::SignInFailed(e)),
                }
            })
            .ok();
    }
}

/// After sign-in: users, conversations, custom emoji, then unread counts.
fn bootstrap(ws: &Ws, services: &Services, emit: &Emitter) {
    let team = ws.info.team_id.clone();
    let cache = services.cache_dir.as_ref().map(|d| d.join(&team));
    if let Some(users) = cache
        .as_ref()
        .and_then(|d| read_cache::<Vec<types::User>>(&d.join("users.json")))
    {
        emit(Event::Users {
            team: team.clone(),
            users: users.iter().map(User::from_slack).collect(),
        });
    }
    match ws.api.conversations() {
        Ok(list) => emit(Event::Conversations {
            team: team.clone(),
            conversations: list.iter().map(Conversation::from_slack).collect(),
        }),
        Err(e) => {
            emit(err_event(&team, &e));
            return;
        }
    }
    match ws.api.users(services.user_pages) {
        Ok(users) => {
            if let Some(d) = &cache {
                write_cache(&d.join("users.json"), &users);
            }
            emit(Event::Users {
                team: team.clone(),
                users: users.iter().map(User::from_slack).collect(),
            });
        }
        Err(e) => emit(err_event(&team, &e)),
    }
    match ws.api.emoji() {
        Ok(emoji) => emit(Event::Emoji {
            team: team.clone(),
            emoji,
        }),
        Err(e) => log::info!("emoji.list: {e}"),
    }
    if services.unread_sweep {
        unread_sweep(ws, emit);
    }
}

/// Unread counts per conversation: `conversations.info` gives the read position; if Slack
/// doesn't include a count, the messages after it are counted (up to 100).
fn unread_sweep(ws: &Ws, emit: &Emitter) {
    let team = ws.info.team_id.clone();
    let Ok(mut list) = ws.api.conversations() else {
        return;
    };
    // DMs first: they matter most and are usually few.
    list.sort_by_key(|c| !(c.is_im || c.is_mpim));
    for c in list.iter().take(200) {
        if ws.socket_stop.load(Ordering::SeqCst) {
            return;
        }
        let info = match ws.api.conversation_info(&c.id) {
            Ok(i) => i,
            Err(e) => {
                log::debug!("conversations.info {}: {e}", c.id);
                continue;
            }
        };
        if info.last_read.is_empty() {
            continue;
        }
        let (unread, mentions) = match info.unread_count_display {
            Some(0) => (0, 0),
            _ => match ws.api.history(&c.id, None, 100, Some(&info.last_read)) {
                Ok(page) => {
                    let msgs: Vec<Message> = page
                        .messages
                        .iter()
                        .map(Message::from_slack)
                        .filter(|m| {
                            m.user != ws.info.user_id && !m.is_thread_reply() && !m.is_notice()
                        })
                        .filter(|m| crate::model::ts_cmp(&m.ts, &info.last_read).is_gt())
                        .collect();
                    let mentions =
                        msgs.iter().filter(|m| m.mentions(&ws.info.user_id)).count() as u32;
                    (msgs.len() as u32, mentions)
                }
                Err(_) => continue,
            },
        };
        emit(Event::Unread {
            team: team.clone(),
            channel: c.id.clone(),
            unread,
            mentions,
            last_read: info.last_read.clone(),
        });
    }
}

fn read_cache<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_cache<T: serde::Serialize>(path: &std::path::Path, v: &T) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    if let Ok(bytes) = serde_json::to_vec(v) {
        std::fs::write(path, bytes).ok();
    }
}
