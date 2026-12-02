//! The egui front end. [`NatterApp`] holds client state, applies backend [`Event`]s and sends
//! [`Command`]s; the submodules draw.

mod frame;
mod icons;
mod login;
mod messages;
mod panels;
mod picker;
pub mod scenes;
mod sidebar;
pub mod theme;
pub mod time;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use crate::backend::{demo, Command, Event, Handle};
use crate::compose;
use crate::config::{Config, ThemePref, WorkspaceEntry};
use crate::images::ImageCache;
use crate::slack::socket::Status;
use crate::state::{Notify, Workspace};

pub use time::TimeFmt;

/// What the right-hand panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Panel {
    None,
    Thread { channel: String, ts: String },
    Profile { user: String },
    Search,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchState {
    pub query: String,
    pub submitted: String,
    pub results: Option<crate::model::SearchHits>,
    pub loading: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SignInTab {
    #[default]
    Tokens,
    OAuth,
}

#[derive(Debug, Clone, Default)]
pub struct SignInForm {
    pub tab: SignInTab,
    pub user_token: String,
    pub app_token: String,
    pub client_id: String,
    pub busy: bool,
    pub error: Option<String>,
    pub oauth_url: Option<String>,
    /// Shown over the main view when adding another workspace.
    pub open: bool,
}

/// What the emoji picker is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerTarget {
    Reaction { channel: String, ts: String },
    Composer { key: DraftKey },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DraftKey {
    pub team: String,
    pub channel: String,
    pub thread: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editing {
    pub channel: String,
    pub ts: String,
    pub text: String,
}

type Notifier = Box<dyn Fn(&Notify)>;

pub struct NatterApp {
    backend: Handle,
    events: Option<Receiver<Event>>,
    pub config: Config,
    config_path: Option<PathBuf>,
    pub workspaces: Vec<Workspace>,
    pub active: Option<String>,
    /// Open conversation per workspace.
    pub selected: HashMap<String, String>,
    pub panel: Panel,
    pub drafts: HashMap<DraftKey, String>,
    pub editing: Option<Editing>,
    pub search: SearchState,
    pub images: ImageCache,
    pub banners: Vec<String>,
    pub signin: SignInForm,
    pub picker: Option<PickerTarget>,
    pub picker_query: String,
    pub time: TimeFmt,
    notifier: Notifier,
    pub focused: bool,
    /// Images for `demo://` URLs come from the demo module.
    pub demo: bool,
    /// Restores sent to the backend that have not answered yet.
    pub restoring: usize,
    theme_applied: Option<ThemePref>,
    /// Scroll the message list to the bottom on the next frame.
    pub(crate) stick_bottom: bool,
    /// Last mark-read sent per channel, so it is sent once per new message.
    marked: HashMap<(String, String), String>,
    pending_images: Vec<(String, Result<crate::images::Decoded, String>)>,
    last_title: String,
    /// Older history was just prepended: keep the visible messages in place.
    pub(crate) prepend_fix: Option<f32>,
    pub(crate) prepend_pending: Option<(f32, f32)>,
    pub(crate) last_content_height: f32,
    pub(crate) last_offset: f32,
    pub(crate) pending_send: Option<DraftKey>,
    /// Text a hover action asked to put on the clipboard this frame.
    pub(crate) copy_text: Option<String>,
    pub(crate) stick_frames: u8,
}

impl NatterApp {
    /// An app wired to a backend. `events` is `None` when events are applied by hand (tests).
    pub fn new(backend: Handle, events: Option<Receiver<Event>>) -> Self {
        Self {
            backend,
            events,
            config: Config::default(),
            config_path: None,
            workspaces: Vec::new(),
            active: None,
            selected: HashMap::new(),
            panel: Panel::None,
            drafts: HashMap::new(),
            editing: None,
            search: SearchState::default(),
            images: ImageCache::default(),
            banners: Vec::new(),
            signin: SignInForm::default(),
            picker: None,
            picker_query: String::new(),
            time: TimeFmt::default(),
            notifier: Box::new(|_| {}),
            focused: true,
            demo: false,
            restoring: 0,
            theme_applied: None,
            stick_bottom: true,
            marked: HashMap::new(),
            pending_images: Vec::new(),
            last_title: String::new(),
            prepend_fix: None,
            prepend_pending: None,
            last_content_height: 0.0,
            last_offset: 0.0,
            pending_send: None,
            copy_text: None,
            stick_frames: 0,
        }
    }

    /// Asks for the page of history before the oldest loaded message.
    pub fn load_older(&mut self, channel: &str, cursor: String) {
        let Some(team) = self.active.clone() else {
            return;
        };
        if self.demo {
            return;
        }
        let Some(ws) = self.ws_mut() else { return };
        let Some(view) = ws.channels.get_mut(channel) else {
            return;
        };
        if view.loading_older {
            return;
        }
        view.loading_older = true;
        self.send(Command::LoadOlder {
            team,
            channel: channel.to_string(),
            cursor,
        });
    }

    pub fn with_config(mut self, config: Config, path: Option<PathBuf>) -> Self {
        self.signin.client_id = config.client_id.clone().unwrap_or_default();
        self.config = config;
        self.config_path = path;
        // Known workspaces show up immediately (from the config); the backend fills them in.
        for w in self.config.workspaces.clone() {
            let mut ws = Workspace::new(crate::model::WorkspaceInfo {
                team_id: w.team_id.clone(),
                team_name: w.team_name.clone(),
                user_id: w.user_id.clone(),
                user_name: w.user_name.clone(),
                url: w.url.clone(),
            });
            ws.starred = self
                .config
                .starred
                .get(&w.team_id)
                .cloned()
                .unwrap_or_default();
            self.workspaces.push(ws);
            self.restoring += 1;
            self.backend.send(Command::Restore { team_id: w.team_id });
        }
        self.active = self
            .config
            .active
            .clone()
            .filter(|a| self.workspaces.iter().any(|w| w.info.team_id == *a))
            .or_else(|| self.workspaces.first().map(|w| w.info.team_id.clone()));
        self
    }

    pub fn with_notifier(mut self, f: Notifier) -> Self {
        self.notifier = f;
        self
    }

    pub fn with_time(mut self, t: TimeFmt) -> Self {
        self.time = t;
        self
    }

    fn save_config(&mut self) {
        self.config.active = self.active.clone();
        self.config.starred = self
            .workspaces
            .iter()
            .filter(|w| !w.starred.is_empty())
            .map(|w| (w.info.team_id.clone(), w.starred.clone()))
            .collect();
        if let Some(p) = &self.config_path {
            if let Err(e) = self.config.save_to(p) {
                log::warn!("config not saved: {e}");
            }
        }
    }

    pub fn send(&self, c: Command) {
        self.backend.send(c);
    }

    pub fn ws(&self) -> Option<&Workspace> {
        let id = self.active.as_ref()?;
        self.workspaces.iter().find(|w| w.info.team_id == *id)
    }

    pub fn ws_mut(&mut self) -> Option<&mut Workspace> {
        let id = self.active.clone()?;
        self.workspaces.iter_mut().find(|w| w.info.team_id == id)
    }

    fn ws_by(&mut self, team: &str) -> Option<&mut Workspace> {
        self.workspaces.iter_mut().find(|w| w.info.team_id == team)
    }

    pub fn current_channel(&self) -> Option<String> {
        self.selected.get(self.active.as_ref()?).cloned()
    }

    pub fn switch_workspace(&mut self, team: &str) {
        if self.active.as_deref() == Some(team) {
            return;
        }
        self.active = Some(team.to_string());
        self.panel = Panel::None;
        self.search = SearchState::default();
        self.editing = None;
        self.stick_bottom = true;
        self.save_config();
    }

    pub fn open_conversation(&mut self, channel: &str) {
        let Some(team) = self.active.clone() else {
            return;
        };
        self.selected.insert(team.clone(), channel.to_string());
        self.editing = None;
        self.stick_bottom = true;
        if matches!(self.panel, Panel::Thread { .. }) {
            self.panel = Panel::None;
        }
        let loaded = self
            .ws()
            .and_then(|w| w.view(channel))
            .is_some_and(|v| v.loaded);
        if !loaded {
            if self.demo {
                let msgs = demo::history(channel);
                self.apply(Event::History {
                    team: team.clone(),
                    channel: channel.to_string(),
                    messages: msgs,
                    next_cursor: None,
                    older: false,
                });
            } else {
                self.send(Command::OpenConversation {
                    team,
                    channel: channel.to_string(),
                });
            }
        }
    }

    pub fn open_thread(&mut self, channel: &str, ts: &str) {
        let Some(team) = self.active.clone() else {
            return;
        };
        self.panel = Panel::Thread {
            channel: channel.to_string(),
            ts: ts.to_string(),
        };
        if self.demo {
            self.apply(Event::Thread {
                team,
                channel: channel.to_string(),
                ts: ts.to_string(),
                messages: demo::thread(),
            });
        } else {
            self.send(Command::OpenThread {
                team,
                channel: channel.to_string(),
                ts: ts.to_string(),
            });
        }
    }

    pub fn open_profile(&mut self, user: &str) {
        let Some(team) = self.active.clone() else {
            return;
        };
        self.panel = Panel::Profile {
            user: user.to_string(),
        };
        if !self.demo {
            self.send(Command::LoadUser {
                team,
                user: user.to_string(),
            });
        }
    }

    pub fn run_search(&mut self) {
        let Some(team) = self.active.clone() else {
            return;
        };
        let q = self.search.query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.panel = Panel::Search;
        self.search.submitted = q.clone();
        self.search.loading = true;
        if self.demo {
            let page = demo::search(&q);
            self.apply(Event::SearchResults {
                team,
                query: q,
                page,
            });
        } else {
            self.send(Command::Search {
                team,
                query: q,
                page: 1,
            });
        }
    }

    pub fn draft_mut(&mut self, key: DraftKey) -> &mut String {
        self.drafts.entry(key).or_default()
    }

    /// Mention names for outgoing text.
    fn names(&self) -> compose::Names {
        let mut n = compose::Names::default();
        if let Some(ws) = self.ws() {
            for u in ws.users.values() {
                if u.deleted {
                    continue;
                }
                n.users.insert(u.name.to_lowercase(), u.id.clone());
                if !u.display_name.is_empty() && !u.display_name.contains(' ') {
                    n.users
                        .entry(u.display_name.to_lowercase())
                        .or_insert_with(|| u.id.clone());
                }
            }
            for c in &ws.conversations {
                if !c.name.is_empty() && !c.kind.is_direct() {
                    n.channels.insert(c.name.to_lowercase(), c.id.clone());
                }
            }
        }
        n
    }

    /// Sends the draft for `key`. Returns false when there was nothing to send.
    pub fn send_draft(&mut self, key: &DraftKey) -> bool {
        let raw = self.drafts.get(key).cloned().unwrap_or_default();
        if raw.trim().is_empty() {
            return false;
        }
        let text = compose::encode_outgoing(raw.trim(), &self.names());
        self.drafts.remove(key);
        let demo = self.demo;
        let now = self.time.now_ms();
        self.stick_bottom = true;
        let Some(ws) = self.ws_by(&key.team) else {
            return false;
        };
        let local = ws.begin_send(&key.channel, key.thread.as_deref(), &text);
        if demo {
            // The demo has no server: confirm right away.
            let mut m = crate::model::Message::from_slack(&crate::slack::types::Message {
                ts: format!("{}.{:06}", now / 1000, (now % 1000) * 1000),
                user: ws.info.user_id.clone(),
                text: text.clone(),
                thread_ts: key.thread.clone().unwrap_or_default(),
                ..Default::default()
            });
            m.pending = None;
            ws.send_done(&key.channel, key.thread.as_deref(), &local, m);
            return true;
        }
        self.send(Command::Send {
            team: key.team.clone(),
            channel: key.channel.clone(),
            thread_ts: key.thread.clone(),
            text,
            local,
        });
        true
    }

    pub fn retry_send(&mut self, channel: &str, thread: Option<&str>, local: &str) {
        let Some(team) = self.active.clone() else {
            return;
        };
        let Some(ws) = self.ws_mut() else { return };
        let Some(text) = ws.discard_local(channel, thread, local) else {
            return;
        };
        let local = ws.begin_send(channel, thread, &text);
        self.send(Command::Send {
            team,
            channel: channel.to_string(),
            thread_ts: thread.map(str::to_string),
            text,
            local,
        });
    }

    pub fn start_edit(&mut self, channel: &str, ts: &str) {
        let Some(ws) = self.ws() else { return };
        let Some(m) = ws
            .view(channel)
            .and_then(|v| v.messages.iter().find(|m| m.ts == ts))
            .or_else(|| {
                ws.threads
                    .iter()
                    .filter(|((c, _), _)| c == channel)
                    .flat_map(|(_, t)| t.messages.iter())
                    .find(|m| m.ts == ts)
            })
        else {
            return;
        };
        let text = compose::decode_for_edit(
            &m.text,
            &|id| ws.users.get(id).map(|u| u.name.clone()),
            &|id| ws.conv(id).map(|c| c.name.clone()),
        );
        self.editing = Some(Editing {
            channel: channel.to_string(),
            ts: ts.to_string(),
            text,
        });
    }

    pub fn finish_edit(&mut self, save: bool) {
        let Some(edit) = self.editing.take() else {
            return;
        };
        if !save || edit.text.trim().is_empty() {
            return;
        }
        let Some(team) = self.active.clone() else {
            return;
        };
        let text = compose::encode_outgoing(edit.text.trim(), &self.names());
        // Optimistic: show the new text right away.
        if let Some(ws) = self.ws_mut() {
            let old = ws
                .view(&edit.channel)
                .and_then(|v| v.messages.iter().find(|m| m.ts == edit.ts))
                .cloned();
            if let Some(mut m) = old {
                m.text = text.clone();
                m.blocks = crate::mrkdwn::parse(&text);
                m.edited = true;
                ws.change_message(&edit.channel, m);
            }
        }
        if !self.demo {
            self.send(Command::Edit {
                team,
                channel: edit.channel,
                ts: edit.ts,
                text,
            });
        }
    }

    pub fn delete_message(&mut self, channel: &str, ts: &str) {
        let Some(team) = self.active.clone() else {
            return;
        };
        if self.demo {
            if let Some(ws) = self.ws_mut() {
                ws.delete_message(channel, ts);
            }
            return;
        }
        self.send(Command::Delete {
            team,
            channel: channel.to_string(),
            ts: ts.to_string(),
        });
    }

    /// Adds or removes our reaction (optimistically).
    pub fn toggle_reaction(&mut self, channel: &str, ts: &str, name: &str) {
        let Some(team) = self.active.clone() else {
            return;
        };
        let Some(ws) = self.ws_mut() else { return };
        let me = ws.info.user_id.clone();
        let has = ws
            .view(channel)
            .and_then(|v| v.messages.iter().find(|m| m.ts == ts))
            .or_else(|| {
                ws.threads
                    .iter()
                    .filter(|((c, _), _)| c == channel)
                    .flat_map(|(_, t)| t.messages.iter())
                    .find(|m| m.ts == ts)
            })
            .is_some_and(|m| {
                m.reactions
                    .iter()
                    .any(|r| r.name == name && r.users.contains(&me))
            });
        ws.set_reaction(channel, ts, name, &me, !has);
        if !self.demo {
            self.send(Command::React {
                team,
                channel: channel.to_string(),
                ts: ts.to_string(),
                name: name.to_string(),
                add: !has,
            });
        }
    }

    pub fn toggle_star(&mut self, channel: &str) {
        if let Some(ws) = self.ws_mut() {
            ws.toggle_star(channel);
        }
        self.save_config();
    }

    pub fn set_theme(&mut self, pref: ThemePref) {
        self.config.theme = pref;
        self.save_config();
    }

    pub fn sign_out(&mut self, team: &str) {
        self.send(Command::SignOut {
            team: team.to_string(),
        });
    }

    pub fn upload(&mut self, path: PathBuf, thread: Option<String>) {
        let (Some(team), Some(channel)) = (self.active.clone(), self.current_channel()) else {
            return;
        };
        let key = DraftKey {
            team: team.clone(),
            channel: channel.clone(),
            thread: thread.clone(),
        };
        let comment = self.drafts.remove(&key).unwrap_or_default();
        let comment = compose::encode_outgoing(&comment, &self.names());
        self.send(Command::Upload {
            team,
            channel,
            thread_ts: thread,
            path,
            comment,
        });
    }

    fn drain_events(&mut self) {
        let Some(rx) = self.events.take() else { return };
        while let Ok(e) = rx.try_recv() {
            self.apply(e);
        }
        self.events = Some(rx);
    }

    /// Applies one backend event.
    pub fn apply(&mut self, e: Event) {
        match e {
            Event::WorkspaceReady { info, fresh } => {
                let team = info.team_id.clone();
                self.restoring = self.restoring.saturating_sub(usize::from(!fresh));
                match self.ws_by(&team) {
                    Some(ws) => ws.info = info.clone(),
                    None => {
                        let mut ws = Workspace::new(info.clone());
                        ws.starred = self.config.starred.get(&team).cloned().unwrap_or_default();
                        self.workspaces.push(ws);
                    }
                }
                self.config.upsert_workspace(WorkspaceEntry {
                    team_id: info.team_id.clone(),
                    team_name: info.team_name.clone(),
                    user_id: info.user_id.clone(),
                    user_name: info.user_name.clone(),
                    url: info.url.clone(),
                });
                if fresh {
                    self.signin = SignInForm {
                        client_id: self.signin.client_id.clone(),
                        ..Default::default()
                    };
                    self.active = Some(team);
                }
                if self.active.is_none() {
                    self.active = Some(info.team_id);
                }
                self.save_config();
            }
            Event::SignedOut { team, reason } => {
                self.restoring = self.restoring.saturating_sub(1);
                self.workspaces.retain(|w| w.info.team_id != team);
                self.selected.remove(&team);
                self.config.remove_workspace(&team);
                if self.active.as_deref() == Some(team.as_str()) {
                    self.active = self.workspaces.first().map(|w| w.info.team_id.clone());
                    self.panel = Panel::None;
                }
                if let Some(r) = reason {
                    self.banners.push(r);
                }
                self.save_config();
            }
            Event::OAuthWaiting { url } => {
                self.signin.busy = true;
                self.signin.oauth_url = Some(url);
            }
            Event::SignInFailed(msg) => {
                self.signin.busy = false;
                self.signin.oauth_url = None;
                self.signin.error = Some(msg);
            }
            Event::Users { team, users } => {
                if let Some(ws) = self.ws_by(&team) {
                    ws.set_users(users);
                }
            }
            Event::Conversations {
                team,
                conversations,
            } => {
                let restore = self.selected.get(&team).cloned();
                if let Some(ws) = self.ws_by(&team) {
                    ws.set_conversations(conversations);
                    let first = ws
                        .conversations
                        .iter()
                        .find(|c| c.is_general)
                        .or_else(|| ws.conversations.first())
                        .map(|c| c.id.clone());
                    if restore.is_none() {
                        if let Some(first) = first {
                            let active = self.active.clone();
                            if active.as_deref() == Some(team.as_str()) {
                                self.open_conversation(&first);
                            } else {
                                self.selected.insert(team, first);
                            }
                        }
                    }
                }
            }
            Event::Emoji { team, emoji } => {
                if let Some(ws) = self.ws_by(&team) {
                    ws.emoji = emoji;
                }
            }
            Event::History {
                team,
                channel,
                messages,
                next_cursor,
                older,
            } => {
                if let Some(ws) = self.ws_by(&team) {
                    ws.apply_history(&channel, messages, next_cursor, older);
                }
                if older {
                    self.prepend_pending = Some((self.last_content_height, self.last_offset));
                } else {
                    self.stick_bottom = true;
                }
            }
            Event::Thread {
                team,
                channel,
                ts,
                messages,
            } => {
                if let Some(ws) = self.ws_by(&team) {
                    ws.apply_thread(&channel, &ts, messages);
                }
            }
            Event::Sent {
                team,
                channel,
                thread_ts,
                local,
                message,
            } => {
                if let Some(ws) = self.ws_by(&team) {
                    ws.send_done(&channel, thread_ts.as_deref(), &local, message);
                }
            }
            Event::SendFailed {
                team,
                channel,
                thread_ts,
                local,
                error,
            } => {
                if let Some(ws) = self.ws_by(&team) {
                    ws.send_failed(&channel, thread_ts.as_deref(), &local, error);
                }
            }
            Event::Unread {
                team,
                channel,
                unread,
                mentions,
                last_read,
            } => {
                let viewing = self.active.as_deref() == Some(team.as_str())
                    && self.selected.get(&team) == Some(&channel);
                if let Some(ws) = self.ws_by(&team) {
                    if !viewing {
                        ws.set_unread(&channel, unread, mentions, &last_read);
                    }
                }
            }
            Event::Live { team, live } => {
                let viewing_team = self.active.as_deref() == Some(team.as_str());
                let active_channel = if viewing_team {
                    self.selected.get(&team).cloned()
                } else {
                    None
                };
                let focused = self.focused;
                let notify_on = self.config.notifications;
                let mut reload = false;
                if let Some(ws) = self.ws_by(&team) {
                    let (notify, r) = ws.apply_live(live, active_channel.as_deref(), focused);
                    reload = r;
                    if let (Some(n), true) = (notify, notify_on) {
                        (self.notifier)(&n);
                    }
                }
                if reload {
                    self.send(Command::ReloadConversations { team });
                }
            }
            Event::Connection { team, status, note } => {
                if let Some(ws) = self.ws_by(&team) {
                    ws.status = status;
                    ws.status_note = note.clone();
                }
                if status == Status::Failed {
                    if let Some(n) = note {
                        self.banners.push(n);
                    }
                }
            }
            Event::SearchResults { team, query, page } => {
                if self.active.as_deref() == Some(team.as_str()) && self.search.submitted == query {
                    self.search.loading = false;
                    self.search.results = Some(page);
                }
            }
            Event::UserLoaded { team, user } => {
                if let Some(ws) = self.ws_by(&team) {
                    ws.set_users(vec![user]);
                }
            }
            Event::Image { url, image } => {
                // Needs a context for the texture; queued until the next frame.
                self.pending_images.push((url, image));
            }
            Event::UploadDone { .. } => {}
            Event::Error { message, .. } => {
                self.search.loading = false;
                if !self.banners.contains(&message) {
                    self.banners.push(message);
                }
                if self.banners.len() > 4 {
                    self.banners.remove(0);
                }
            }
        }
    }
}
