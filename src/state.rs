//! Per-workspace client state and the rules around it: ordering, grouping, unread counts,
//! optimistic sends, live updates. Pure logic, no UI and no network, so it is unit tested.

use std::collections::{BTreeSet, HashMap};

use crate::model::{
    ts_cmp, ts_millis, ConvKind, Conversation, Message, Pending, Reaction, User, WorkspaceInfo,
};
use crate::mrkdwn;
use crate::slack::events::Live;
use crate::slack::socket::Status;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChannelView {
    /// Oldest first.
    pub messages: Vec<Message>,
    /// Cursor for older history; `None` once the beginning was reached.
    pub next_cursor: Option<String>,
    pub loaded: bool,
    pub loading_older: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadView {
    /// Parent first.
    pub messages: Vec<Message>,
    pub loaded: bool,
}

/// What the sidebar lists, as conversation ids.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sidebar {
    pub starred: Vec<String>,
    pub channels: Vec<String>,
    pub directs: Vec<String>,
}

/// An OS notification to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notify {
    pub title: String,
    pub body: String,
    pub channel: String,
}

pub struct Workspace {
    pub info: WorkspaceInfo,
    pub conversations: Vec<Conversation>,
    pub users: HashMap<String, User>,
    /// Custom emoji: name → URL or `alias:name`.
    pub emoji: HashMap<String, String>,
    pub channels: HashMap<String, ChannelView>,
    pub threads: HashMap<(String, String), ThreadView>,
    pub status: Status,
    pub status_note: Option<String>,
    pub starred: BTreeSet<String>,
    next_local: u64,
}

impl Workspace {
    pub fn new(info: WorkspaceInfo) -> Self {
        Self {
            info,
            conversations: Vec::new(),
            users: HashMap::new(),
            emoji: HashMap::new(),
            channels: HashMap::new(),
            threads: HashMap::new(),
            status: Status::Connecting,
            status_note: None,
            starred: BTreeSet::new(),
            next_local: 0,
        }
    }

    pub fn conv(&self, id: &str) -> Option<&Conversation> {
        self.conversations.iter().find(|c| c.id == id)
    }

    fn conv_mut(&mut self, id: &str) -> Option<&mut Conversation> {
        self.conversations.iter_mut().find(|c| c.id == id)
    }

    /// Replaces the conversation list, keeping counts we already know.
    pub fn set_conversations(&mut self, list: Vec<Conversation>) {
        let old: HashMap<String, Conversation> = self
            .conversations
            .drain(..)
            .map(|c| (c.id.clone(), c))
            .collect();
        self.conversations = list
            .into_iter()
            .map(|mut c| {
                if let Some(o) = old.get(&c.id) {
                    c.unread = c.unread.max(o.unread);
                    c.mentions = o.mentions;
                    if c.last_read.is_empty() {
                        c.last_read = o.last_read.clone();
                    }
                    if ts_cmp(&o.latest, &c.latest).is_gt() {
                        c.latest = o.latest.clone();
                    }
                }
                c
            })
            .collect();
    }

    pub fn set_users(&mut self, users: Vec<User>) {
        for mut u in users {
            if let Some(old) = self.users.get(&u.id) {
                u.presence = u.presence.or(old.presence);
            }
            self.users.insert(u.id.clone(), u);
        }
    }

    pub fn user_label(&self, id: &str) -> String {
        match self.users.get(id) {
            Some(u) => u.label().to_string(),
            None => id.to_string(),
        }
    }

    /// The name of the author of a message.
    pub fn author_label(&self, m: &Message) -> String {
        if let Some(b) = &m.bot_name {
            if !self.users.contains_key(&m.user) {
                return b.clone();
            }
        }
        self.user_label(&m.user)
    }

    fn user_by_handle(&self, handle: &str) -> Option<&User> {
        self.users.values().find(|u| u.name == handle)
    }

    /// What the sidebar and header show for a conversation.
    pub fn conversation_label(&self, c: &Conversation) -> String {
        match c.kind {
            ConvKind::Channel | ConvKind::Private => c.name.clone(),
            ConvKind::Dm => match &c.dm_user {
                Some(u) if *u == self.info.user_id => format!("{} (you)", self.user_label(u)),
                Some(u) => self.user_label(u),
                None => c.id.clone(),
            },
            ConvKind::Group => {
                let own = self
                    .users
                    .get(&self.info.user_id)
                    .map(|u| u.name.clone())
                    .unwrap_or_else(|| self.info.user_name.clone());
                c.group_handles(&own)
                    .iter()
                    .map(|h| {
                        self.user_by_handle(h)
                            .map(|u| u.label().to_string())
                            .unwrap_or_else(|| h.clone())
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
    }

    pub fn sidebar(&self) -> Sidebar {
        let mut channels: Vec<&Conversation> = self
            .conversations
            .iter()
            .filter(|c| {
                matches!(c.kind, ConvKind::Channel | ConvKind::Private)
                    && !self.starred.contains(&c.id)
            })
            .collect();
        channels.sort_by_key(|c| c.name.to_lowercase());
        let mut directs: Vec<&Conversation> = self
            .conversations
            .iter()
            .filter(|c| c.kind.is_direct() && !self.starred.contains(&c.id))
            .filter(|c| match &c.dm_user {
                Some(u) => !self.users.get(u).is_some_and(|u| u.deleted),
                None => true,
            })
            .collect();
        // Most recent activity first, then by name.
        directs.sort_by(|a, b| {
            ts_cmp(&b.latest, &a.latest)
                .then_with(|| self.conversation_label(a).cmp(&self.conversation_label(b)))
        });
        let mut starred: Vec<&Conversation> = self
            .conversations
            .iter()
            .filter(|c| self.starred.contains(&c.id))
            .collect();
        starred.sort_by_key(|c| self.conversation_label(c).to_lowercase());
        Sidebar {
            starred: starred.iter().map(|c| c.id.clone()).collect(),
            channels: channels.iter().map(|c| c.id.clone()).collect(),
            directs: directs.iter().map(|c| c.id.clone()).collect(),
        }
    }

    pub fn toggle_star(&mut self, id: &str) -> bool {
        if !self.starred.remove(id) {
            self.starred.insert(id.to_string());
            true
        } else {
            false
        }
    }

    pub fn view(&self, channel: &str) -> Option<&ChannelView> {
        self.channels.get(channel)
    }

    /// A page from `conversations.history` (newest first). `older` pages go in front.
    pub fn apply_history(
        &mut self,
        channel: &str,
        newest_first: Vec<Message>,
        next_cursor: Option<String>,
        older: bool,
    ) {
        let view = self.channels.entry(channel.to_string()).or_default();
        let mut page: Vec<Message> = newest_first
            .into_iter()
            .rev()
            .filter(|m| !m.is_thread_reply())
            .collect();
        if older {
            page.retain(|m| !view.messages.iter().any(|x| x.ts == m.ts));
            page.append(&mut view.messages);
            view.messages = page;
        } else {
            // A fresh first page: keep pending sends, replace the rest.
            let pending: Vec<Message> = view
                .messages
                .drain(..)
                .filter(|m| m.pending.is_some())
                .collect();
            view.messages = page;
            view.messages.extend(pending);
        }
        view.next_cursor = next_cursor;
        view.loaded = true;
        view.loading_older = false;
        if let Some(last) = view
            .messages
            .iter()
            .rev()
            .find(|m| m.pending.is_none())
            .map(|m| m.ts.clone())
        {
            if let Some(c) = self.conv_mut(channel) {
                if ts_cmp(&last, &c.latest).is_gt() {
                    c.latest = last;
                }
            }
        }
    }

    pub fn apply_thread(&mut self, channel: &str, thread_ts: &str, messages: Vec<Message>) {
        let mut msgs = messages;
        msgs.sort_by(|a, b| ts_cmp(&a.ts, &b.ts));
        let t = self
            .threads
            .entry((channel.to_string(), thread_ts.to_string()))
            .or_default();
        let pending: Vec<Message> = t
            .messages
            .drain(..)
            .filter(|m| m.pending.is_some())
            .collect();
        t.messages = msgs;
        t.messages.extend(pending);
        t.loaded = true;
    }

    pub fn thread(&self, channel: &str, thread_ts: &str) -> Option<&ThreadView> {
        self.threads
            .get(&(channel.to_string(), thread_ts.to_string()))
    }

    /// Puts a message in time order, replacing one with the same `ts`.
    fn insert_sorted(list: &mut Vec<Message>, m: Message) {
        if let Some(existing) = list.iter_mut().find(|x| x.ts == m.ts) {
            *existing = m;
            return;
        }
        // Pending messages stay at the end.
        let pos = list
            .iter()
            .position(|x| x.pending.is_some() || ts_cmp(&x.ts, &m.ts).is_gt())
            .unwrap_or(list.len());
        list.insert(pos, m);
    }

    /// Our own message arrived (via Socket Mode or the send result): drop the matching pending copy.
    fn drop_pending_twin(list: &mut Vec<Message>, own: &str, m: &Message) {
        if m.user != own {
            return;
        }
        if let Some(i) = list
            .iter()
            .position(|x| x.pending == Some(Pending::Sending) && x.text == m.text)
        {
            list.remove(i);
        }
    }

    /// A new message (live or sent). Returns a notification when one should be shown.
    pub fn add_message(
        &mut self,
        channel: &str,
        m: Message,
        active: Option<&str>,
        focused: bool,
    ) -> Option<Notify> {
        let own = self.info.user_id.clone();
        let from_me = m.user == own;
        let is_reply = m.is_thread_reply();
        if let Some(thread_ts) = m.thread_ts.clone() {
            if let Some(t) = self
                .threads
                .get_mut(&(channel.to_string(), thread_ts.clone()))
            {
                Self::drop_pending_twin(&mut t.messages, &own, &m);
                Self::insert_sorted(&mut t.messages, m.clone());
            }
            if is_reply {
                if let Some(view) = self.channels.get_mut(channel) {
                    if let Some(parent) = view.messages.iter_mut().find(|p| p.ts == thread_ts) {
                        // A redelivered event must not count twice.
                        if parent.latest_reply.as_deref() != Some(m.ts.as_str()) {
                            parent.reply_count += 1;
                        }
                        parent.thread_ts = Some(thread_ts.clone());
                        parent.latest_reply = Some(m.ts.clone());
                        if !parent.reply_users.contains(&m.user) {
                            parent.reply_users.push(m.user.clone());
                        }
                    }
                }
            }
        }
        if !is_reply {
            let view = self.channels.entry(channel.to_string()).or_default();
            Self::drop_pending_twin(&mut view.messages, &own, &m);
            Self::insert_sorted(&mut view.messages, m.clone());
        }

        let viewing = active == Some(channel) && focused;
        let kind = self.conv(channel).map(|c| c.kind);
        let mentions_me = m.mentions(&own);
        if let Some(c) = self.conv_mut(channel) {
            if ts_cmp(&m.ts, &c.latest).is_gt() {
                c.latest = m.ts.clone();
            }
            if !from_me && !viewing && !m.is_notice() && (!is_reply || mentions_me) {
                c.unread += 1;
                if c.kind.is_direct() || mentions_me {
                    c.mentions += 1;
                }
            }
        }
        if from_me || viewing || m.is_notice() {
            return None;
        }
        let kind = kind?;
        if !(kind.is_direct() || mentions_me) {
            return None;
        }
        let conv = self.conv(channel)?;
        let author = self.author_label(&m);
        let title = match kind {
            ConvKind::Dm => author.clone(),
            ConvKind::Group => format!("{author} in a group message"),
            _ => format!("{author} in #{}", conv.name),
        };
        let mut body = mrkdwn::plain_text(&m.blocks, &|i| self.inline_name(i));
        if body.is_empty() && !m.files.is_empty() {
            body = format!("sent {}", m.files[0].title);
        }
        Some(Notify {
            title,
            body: truncate(&body, 180),
            channel: channel.to_string(),
        })
    }

    /// Names for mentions in plain-text previews.
    pub fn inline_name(&self, i: &mrkdwn::Inline) -> Option<String> {
        match i {
            mrkdwn::Inline::User { id } => self.users.get(id).map(|u| format!("@{}", u.label())),
            mrkdwn::Inline::Channel { id, label } => label
                .clone()
                .or_else(|| self.conv(id).map(|c| c.name.clone()))
                .map(|n| format!("#{n}")),
            _ => None,
        }
    }

    fn for_each_copy(&mut self, channel: &str, ts: &str, mut f: impl FnMut(&mut Message)) {
        if let Some(view) = self.channels.get_mut(channel) {
            view.messages
                .iter_mut()
                .filter(|m| m.ts == ts)
                .for_each(&mut f);
        }
        for ((ch, _), t) in self.threads.iter_mut() {
            if ch == channel {
                t.messages
                    .iter_mut()
                    .filter(|m| m.ts == ts)
                    .for_each(&mut f);
            }
        }
    }

    pub fn change_message(&mut self, channel: &str, new: Message) {
        let ts = new.ts.clone();
        self.for_each_copy(channel, &ts, |m| {
            let pending = m.pending.take();
            *m = new.clone();
            m.pending = pending.filter(|p| *p != Pending::Sending);
        });
    }

    pub fn delete_message(&mut self, channel: &str, ts: &str) {
        if let Some(view) = self.channels.get_mut(channel) {
            view.messages.retain(|m| m.ts != ts);
        }
        self.threads
            .retain(|(ch, t), _| !(ch == channel && t == ts));
        for ((ch, _), t) in self.threads.iter_mut() {
            if ch == channel {
                t.messages.retain(|m| m.ts != ts);
            }
        }
    }

    pub fn set_reaction(&mut self, channel: &str, ts: &str, name: &str, user: &str, added: bool) {
        self.for_each_copy(channel, ts, |m| {
            apply_reaction(&mut m.reactions, name, user, added)
        });
    }

    /// Adds our own message right away, before Slack confirms it. Returns its local id.
    pub fn begin_send(&mut self, channel: &str, thread_ts: Option<&str>, text: &str) -> String {
        self.next_local += 1;
        let local = format!("local-{}", self.next_local);
        let m = Message {
            ts: local.clone(),
            user: self.info.user_id.clone(),
            bot_name: None,
            text: text.to_string(),
            blocks: mrkdwn::parse(text),
            subtype: None,
            thread_ts: thread_ts.map(str::to_string),
            reply_count: 0,
            reply_users: Vec::new(),
            latest_reply: None,
            edited: false,
            reactions: Vec::new(),
            files: Vec::new(),
            channel: None,
            permalink: String::new(),
            pending: Some(Pending::Sending),
        };
        match thread_ts {
            Some(t) => self
                .threads
                .entry((channel.to_string(), t.to_string()))
                .or_default()
                .messages
                .push(m),
            None => self
                .channels
                .entry(channel.to_string())
                .or_default()
                .messages
                .push(m),
        }
        local
    }

    fn pending_list(
        &mut self,
        channel: &str,
        thread_ts: Option<&str>,
    ) -> Option<&mut Vec<Message>> {
        match thread_ts {
            Some(t) => self
                .threads
                .get_mut(&(channel.to_string(), t.to_string()))
                .map(|t| &mut t.messages),
            None => self.channels.get_mut(channel).map(|v| &mut v.messages),
        }
    }

    /// Slack accepted the message: swap the local copy for the real one (unless Socket Mode was faster).
    pub fn send_done(&mut self, channel: &str, thread_ts: Option<&str>, local: &str, m: Message) {
        let real_ts = m.ts.clone();
        if let Some(list) = self.pending_list(channel, thread_ts) {
            list.retain(|x| x.ts != local);
            if !list.iter().any(|x| x.ts == real_ts) {
                Self::insert_sorted(list, m.clone());
            }
        }
        if thread_ts.is_some() {
            // Count the reply on the parent too.
            let own = self.info.user_id.clone();
            if let (Some(view), Some(t)) = (self.channels.get_mut(channel), thread_ts) {
                if let Some(parent) = view.messages.iter_mut().find(|p| p.ts == t) {
                    if parent.latest_reply.as_deref() != Some(real_ts.as_str()) {
                        parent.reply_count += 1;
                        parent.latest_reply = Some(real_ts.clone());
                        if !parent.reply_users.contains(&own) {
                            parent.reply_users.push(own);
                        }
                    }
                }
            }
        }
        if let Some(c) = self.conv_mut(channel) {
            if ts_cmp(&real_ts, &c.latest).is_gt() {
                c.latest = real_ts.clone();
            }
            c.last_read = real_ts;
        }
    }

    pub fn send_failed(
        &mut self,
        channel: &str,
        thread_ts: Option<&str>,
        local: &str,
        error: String,
    ) {
        if let Some(list) = self.pending_list(channel, thread_ts) {
            if let Some(m) = list.iter_mut().find(|x| x.ts == local) {
                m.pending = Some(Pending::Failed(error));
            }
        }
    }

    /// Removes a failed local message (after "retry" re-sends it, or "discard").
    pub fn discard_local(
        &mut self,
        channel: &str,
        thread_ts: Option<&str>,
        local: &str,
    ) -> Option<String> {
        let list = self.pending_list(channel, thread_ts)?;
        let i = list.iter().position(|x| x.ts == local)?;
        Some(list.remove(i).text)
    }

    pub fn set_unread(&mut self, channel: &str, unread: u32, mentions: u32, last_read: &str) {
        if let Some(c) = self.conv_mut(channel) {
            c.unread = unread;
            c.mentions = if c.kind.is_direct() { unread } else { mentions };
            if !last_read.is_empty() {
                c.last_read = last_read.to_string();
            }
        }
    }

    /// The conversation was viewed: clears its counters. Returns the `ts` to send to
    /// `conversations.mark` when the read position moved.
    pub fn mark_read(&mut self, channel: &str) -> Option<String> {
        let newest = self
            .channels
            .get(channel)
            .and_then(|v| v.messages.iter().rev().find(|m| m.pending.is_none()))
            .map(|m| m.ts.clone());
        let c = self.conv_mut(channel)?;
        c.unread = 0;
        c.mentions = 0;
        let newest = newest?;
        if c.last_read.is_empty() || ts_cmp(&newest, &c.last_read).is_gt() {
            c.last_read = newest.clone();
            Some(newest)
        } else {
            None
        }
    }

    pub fn total_mentions(&self) -> u32 {
        self.conversations.iter().map(|c| c.mentions).sum()
    }

    pub fn has_unread(&self) -> bool {
        self.conversations.iter().any(|c| c.unread > 0)
    }

    /// Applies a Socket Mode event. Returns a notification when one should be shown, and
    /// whether the conversation list should be reloaded.
    pub fn apply_live(
        &mut self,
        live: Live,
        active: Option<&str>,
        focused: bool,
    ) -> (Option<Notify>, bool) {
        match live {
            Live::Posted { channel, message } => {
                (self.add_message(&channel, message, active, focused), false)
            }
            Live::Changed { channel, message } => {
                self.change_message(&channel, message);
                (None, false)
            }
            Live::Deleted { channel, ts } => {
                self.delete_message(&channel, &ts);
                (None, false)
            }
            Live::Reaction {
                channel,
                ts,
                name,
                user,
                added,
            } => {
                self.set_reaction(&channel, &ts, &name, &user, added);
                (None, false)
            }
            Live::UserChanged(u) => {
                self.set_users(vec![u]);
                (None, false)
            }
            Live::EmojiAdded { name, url } => {
                self.emoji.insert(name, url);
                (None, false)
            }
            Live::EmojiRemoved(names) => {
                for n in names {
                    self.emoji.remove(&n);
                }
                (None, false)
            }
            Live::ConversationsChanged => (None, true),
            Live::Left { channel } => {
                self.conversations.retain(|c| c.id != channel);
                self.channels.remove(&channel);
                (None, false)
            }
        }
    }
}

/// Adds or removes one user's reaction.
pub fn apply_reaction(list: &mut Vec<Reaction>, name: &str, user: &str, added: bool) {
    match list.iter_mut().position(|r| r.name == name) {
        Some(i) => {
            let r = &mut list[i];
            let had = r.users.iter().any(|u| u == user);
            if added && !had {
                r.users.push(user.to_string());
                r.count += 1;
            } else if !added && had {
                r.users.retain(|u| u != user);
                r.count = r.count.saturating_sub(1);
            }
            if r.count == 0 {
                list.remove(i);
            }
        }
        None if added => list.push(Reaction {
            name: name.to_string(),
            count: 1,
            users: vec![user.to_string()],
        }),
        None => {}
    }
}

/// One row of the message list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A day separator: (year, month, day).
    Day(i32, u32, u32),
    /// A message; `grouped` means "same author as the row above, shown without a header".
    Message { index: usize, grouped: bool },
}

/// Messages closer than this from the same author are grouped under one header.
pub const GROUP_WINDOW_MS: i64 = 5 * 60 * 1000;

/// Day separators and grouping. `day_of` maps epoch milliseconds to a local calendar day.
pub fn rows(messages: &[Message], day_of: &dyn Fn(i64) -> (i32, u32, u32)) -> Vec<Row> {
    let mut out = Vec::with_capacity(messages.len() + 4);
    let mut last_day = None;
    let mut prev: Option<&Message> = None;
    let mut prev_ms = 0;
    for (index, m) in messages.iter().enumerate() {
        // Pending messages have local ids; place them at "now", after the previous message.
        let ms = if m.pending.is_some() {
            prev_ms
        } else {
            ts_millis(&m.ts)
        };
        let day = day_of(ms);
        let new_day = last_day != Some(day);
        if new_day {
            out.push(Row::Day(day.0, day.1, day.2));
            last_day = Some(day);
        }
        let grouped = !new_day
            && prev.is_some_and(|p| {
                p.user == m.user
                    && !p.is_notice()
                    && !m.is_notice()
                    && p.bot_name == m.bot_name
                    && ms - prev_ms < GROUP_WINDOW_MS
                    && p.reply_count == 0
            });
        out.push(Row::Message { index, grouped });
        prev = Some(m);
        prev_ms = ms;
    }
    out
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
    t.push('…');
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slack::types;

    fn ws() -> Workspace {
        let mut w = Workspace::new(WorkspaceInfo {
            team_id: "T1".into(),
            team_name: "Acme".into(),
            user_id: "U1".into(),
            user_name: "me".into(),
            url: String::new(),
        });
        let conv = |json: &str| {
            Conversation::from_slack(&serde_json::from_str::<types::Conversation>(json).unwrap())
        };
        w.set_conversations(vec![
            conv(r#"{"id":"C1","name":"general","is_channel":true}"#),
            conv(r#"{"id":"C2","name":"design","is_channel":true}"#),
            conv(r#"{"id":"G1","name":"Leads","is_channel":true,"is_private":true}"#),
            conv(r#"{"id":"D1","is_im":true,"user":"U2"}"#),
            conv(r#"{"id":"D2","is_im":true,"user":"U3"}"#),
        ]);
        w.set_users(
            [
                ("U1", "me", "Me Myself"),
                ("U2", "mara", "Mara Velez"),
                ("U3", "jun", "Jun Park"),
            ]
            .iter()
            .map(|(id, name, real)| {
                User::from_slack(&types::User {
                    id: id.to_string(),
                    name: name.to_string(),
                    real_name: real.to_string(),
                    ..Default::default()
                })
            })
            .collect(),
        );
        w
    }

    fn msg(ts: &str, user: &str, text: &str) -> Message {
        Message::from_slack(&types::Message {
            ts: ts.into(),
            user: user.into(),
            text: text.into(),
            ..Default::default()
        })
    }

    fn reply(ts: &str, parent: &str, user: &str, text: &str) -> Message {
        let mut m = msg(ts, user, text);
        m.thread_ts = Some(parent.into());
        m
    }

    #[test]
    fn sidebar_sections_and_order() {
        let mut w = ws();
        w.add_message("D2", msg("100.0", "U3", "hi"), None, true);
        w.toggle_star("C2");
        let s = w.sidebar();
        assert_eq!(s.starred, ["C2"]);
        assert_eq!(s.channels, ["C1", "G1"]);
        assert_eq!(s.directs, ["D2", "D1"], "most recent DM first");
        assert_eq!(w.conversation_label(w.conv("D1").unwrap()), "Mara Velez");
        assert!(!w.toggle_star("C2"));
    }

    #[test]
    fn history_pages_prepend_and_skip_replies() {
        let mut w = ws();
        w.apply_history(
            "C1",
            vec![
                msg("3.0", "U2", "c"),
                reply("2.5", "1.0", "U3", "r"),
                msg("2.0", "U2", "b"),
            ],
            Some("cur".into()),
            false,
        );
        w.apply_history(
            "C1",
            vec![msg("2.0", "U2", "b"), msg("1.0", "U3", "a")],
            None,
            true,
        );
        let v = w.view("C1").unwrap();
        assert_eq!(
            v.messages.iter().map(|m| m.ts.as_str()).collect::<Vec<_>>(),
            ["1.0", "2.0", "3.0"]
        );
        assert_eq!(v.next_cursor, None);
        assert!(v.loaded);
    }

    #[test]
    fn live_message_counts_unread_and_mentions() {
        let mut w = ws();
        let n = w.add_message("C1", msg("5.0", "U2", "lunch?"), Some("C2"), true);
        assert!(n.is_none(), "plain channel messages don't notify");
        let c = w.conv("C1").unwrap();
        assert_eq!((c.unread, c.mentions), (1, 0));

        let n = w
            .add_message(
                "C1",
                msg("6.0", "U2", "<@U1> can you check?"),
                Some("C2"),
                true,
            )
            .unwrap();
        assert_eq!(n.title, "Mara Velez in #general");
        assert_eq!(n.body, "@Me Myself can you check?");
        assert_eq!(w.conv("C1").unwrap().mentions, 1);

        let n = w
            .add_message("D1", msg("7.0", "U2", "ping"), None, false)
            .unwrap();
        assert_eq!(n.title, "Mara Velez");
        assert_eq!(
            w.conv("D1").unwrap().mentions,
            1,
            "every DM counts as a mention"
        );
        assert_eq!(w.total_mentions(), 2);
    }

    #[test]
    fn viewing_or_own_messages_do_not_count() {
        let mut w = ws();
        assert!(w
            .add_message("D1", msg("5.0", "U2", "hey"), Some("D1"), true)
            .is_none());
        assert_eq!(w.conv("D1").unwrap().unread, 0);
        // Open but window not focused: counts and notifies.
        assert!(w
            .add_message("D1", msg("6.0", "U2", "hey?"), Some("D1"), false)
            .is_some());
        assert!(w
            .add_message("D1", msg("7.0", "U1", "here"), None, false)
            .is_none());
        assert_eq!(w.conv("D1").unwrap().unread, 1);
    }

    #[test]
    fn thread_reply_updates_parent_not_channel() {
        let mut w = ws();
        w.apply_history("C1", vec![msg("1.0", "U2", "parent")], None, false);
        w.apply_thread("C1", "1.0", vec![msg("1.0", "U2", "parent")]);
        w.add_message("C1", reply("2.0", "1.0", "U3", "answer"), Some("C1"), true);
        let v = w.view("C1").unwrap();
        assert_eq!(v.messages.len(), 1);
        assert_eq!(v.messages[0].reply_count, 1);
        assert_eq!(v.messages[0].reply_users, ["U3"]);
        assert_eq!(w.thread("C1", "1.0").unwrap().messages.len(), 2);
        assert_eq!(
            w.conv("C1").unwrap().unread,
            0,
            "replies don't count unless they mention you"
        );
    }

    #[test]
    fn optimistic_send_then_confirm() {
        let mut w = ws();
        w.apply_history("C1", vec![msg("1.0", "U2", "hi")], None, false);
        let local = w.begin_send("C1", None, "hello *all*");
        let v = w.view("C1").unwrap();
        assert_eq!(v.messages.last().unwrap().pending, Some(Pending::Sending));
        w.send_done("C1", None, &local, msg("2.0", "U1", "hello *all*"));
        let v = w.view("C1").unwrap();
        assert_eq!(v.messages.len(), 2);
        assert_eq!(v.messages[1].ts, "2.0");
        assert!(v.messages[1].pending.is_none());
        assert_eq!(w.conv("C1").unwrap().last_read, "2.0");
    }

    #[test]
    fn socket_echo_before_send_result_is_not_duplicated() {
        let mut w = ws();
        let local = w.begin_send("C1", None, "fast");
        // Socket Mode delivers our own message before chat.postMessage returns.
        w.add_message("C1", msg("3.0", "U1", "fast"), Some("C1"), true);
        w.send_done("C1", None, &local, msg("3.0", "U1", "fast"));
        let v = w.view("C1").unwrap();
        assert_eq!(v.messages.len(), 1);
        assert_eq!(v.messages[0].ts, "3.0");
    }

    #[test]
    fn failed_send_stays_visible_and_can_be_discarded() {
        let mut w = ws();
        let local = w.begin_send("C1", None, "oops");
        w.send_failed("C1", None, &local, "not_in_channel".into());
        assert_eq!(
            w.view("C1").unwrap().messages[0].pending,
            Some(Pending::Failed("not_in_channel".into()))
        );
        assert_eq!(w.discard_local("C1", None, &local).as_deref(), Some("oops"));
        assert!(w.view("C1").unwrap().messages.is_empty());
    }

    #[test]
    fn thread_send_counts_on_parent() {
        let mut w = ws();
        w.apply_history("C1", vec![msg("1.0", "U2", "parent")], None, false);
        w.apply_thread("C1", "1.0", vec![msg("1.0", "U2", "parent")]);
        let local = w.begin_send("C1", Some("1.0"), "reply");
        assert_eq!(w.thread("C1", "1.0").unwrap().messages.len(), 2);
        w.send_done(
            "C1",
            Some("1.0"),
            &local,
            reply("2.0", "1.0", "U1", "reply"),
        );
        assert_eq!(w.view("C1").unwrap().messages[0].reply_count, 1);
        // The socket echo of the same reply doesn't count twice.
        w.add_message("C1", reply("2.0", "1.0", "U1", "reply"), Some("C1"), true);
        assert_eq!(w.view("C1").unwrap().messages[0].reply_count, 1);
        assert_eq!(w.thread("C1", "1.0").unwrap().messages.len(), 2);
    }

    #[test]
    fn edits_deletes_and_reactions_apply_everywhere() {
        let mut w = ws();
        w.apply_history("C1", vec![msg("1.0", "U2", "parent")], None, false);
        w.apply_thread("C1", "1.0", vec![msg("1.0", "U2", "parent")]);
        let mut edited = msg("1.0", "U2", "parent (fixed)");
        edited.edited = true;
        w.apply_live(
            Live::Changed {
                channel: "C1".into(),
                message: edited,
            },
            None,
            true,
        );
        assert!(w.view("C1").unwrap().messages[0].edited);
        assert_eq!(
            w.thread("C1", "1.0").unwrap().messages[0].text,
            "parent (fixed)"
        );

        w.set_reaction("C1", "1.0", "tada", "U3", true);
        w.set_reaction("C1", "1.0", "tada", "U3", true);
        w.set_reaction("C1", "1.0", "tada", "U1", true);
        let r = &w.view("C1").unwrap().messages[0].reactions;
        assert_eq!((r[0].name.as_str(), r[0].count), ("tada", 2));
        w.set_reaction("C1", "1.0", "tada", "U3", false);
        w.set_reaction("C1", "1.0", "tada", "U1", false);
        assert!(w.view("C1").unwrap().messages[0].reactions.is_empty());

        w.apply_live(
            Live::Deleted {
                channel: "C1".into(),
                ts: "1.0".into(),
            },
            None,
            true,
        );
        assert!(w.view("C1").unwrap().messages.is_empty());
        assert!(w.thread("C1", "1.0").is_none());
    }

    #[test]
    fn mark_read_returns_ts_once() {
        let mut w = ws();
        w.apply_history(
            "C1",
            vec![msg("2.0", "U2", "b"), msg("1.0", "U2", "a")],
            None,
            false,
        );
        w.set_unread("C1", 2, 1, "0.5");
        assert_eq!(w.mark_read("C1").as_deref(), Some("2.0"));
        assert_eq!(w.conv("C1").unwrap().unread, 0);
        assert_eq!(w.mark_read("C1"), None);
    }

    #[test]
    fn grouping_and_day_separators() {
        // A fixed "time zone": days are UTC days.
        let day_of = |ms: i64| {
            let d = chrono::DateTime::from_timestamp_millis(ms)
                .unwrap()
                .date_naive();
            use chrono::Datelike;
            (d.year(), d.month(), d.day())
        };
        let base = 1_700_000_000; // 2023-11-14 22:13:20 UTC
        let m = |dt: i64, user: &str| msg(&format!("{}.000000", base + dt), user, "x");
        let mut notice = m(200, "U2");
        notice.subtype = Some("channel_join".into());
        let list = vec![
            m(0, "U2"),
            m(60, "U2"),       // grouped
            m(60 + 301, "U2"), // > 5 min: new header
            m(500, "U3"),
            notice,
            m(7200, "U3"), // next day (UTC)
        ];
        let r = rows(&list, &day_of);
        assert_eq!(
            r,
            vec![
                Row::Day(2023, 11, 14),
                Row::Message {
                    index: 0,
                    grouped: false
                },
                Row::Message {
                    index: 1,
                    grouped: true
                },
                Row::Message {
                    index: 2,
                    grouped: false
                },
                Row::Message {
                    index: 3,
                    grouped: false
                },
                Row::Message {
                    index: 4,
                    grouped: false
                },
                Row::Day(2023, 11, 15),
                Row::Message {
                    index: 5,
                    grouped: false
                },
            ]
        );
    }

    #[test]
    fn left_conversation_disappears_and_reload_is_requested() {
        let mut w = ws();
        let (_, reload) = w.apply_live(
            Live::Left {
                channel: "C2".into(),
            },
            None,
            true,
        );
        assert!(!reload);
        assert!(w.conv("C2").is_none());
        let (_, reload) = w.apply_live(Live::ConversationsChanged, None, true);
        assert!(reload);
    }

    #[test]
    fn reloading_conversations_keeps_counts() {
        let mut w = ws();
        w.add_message("C1", msg("5.0", "U2", "x"), None, true);
        let fresh = w
            .conversations
            .iter()
            .map(|c| Conversation {
                unread: 0,
                latest: String::new(),
                ..c.clone()
            })
            .collect();
        w.set_conversations(fresh);
        assert_eq!(w.conv("C1").unwrap().unread, 1);
        assert_eq!(w.conv("C1").unwrap().latest, "5.0");
    }

    #[test]
    fn truncation_is_char_safe() {
        assert_eq!(truncate("héllo wörld", 6), "héllo…");
        assert_eq!(truncate("short", 10), "short");
    }
}
