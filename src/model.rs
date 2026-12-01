//! natter's own data model. The UI only sees these types, never raw Slack JSON, so it can be
//! driven by the demo workspace in tests and screenshots.

use crate::mrkdwn::{self, Block};
use crate::slack::types;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ConvKind {
    Channel,
    Private,
    Dm,
    Group,
}

impl ConvKind {
    pub fn is_direct(self) -> bool {
        matches!(self, ConvKind::Dm | ConvKind::Group)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkspaceInfo {
    pub team_id: String,
    pub team_name: String,
    pub user_id: String,
    pub user_name: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    pub id: String,
    pub kind: ConvKind,
    /// Channel name without `#`; the raw `mpdm-…` name for group DMs; empty for DMs.
    pub name: String,
    /// The other person in a DM.
    pub dm_user: Option<String>,
    pub topic: String,
    pub purpose: String,
    pub members: u32,
    pub last_read: String,
    pub unread: u32,
    pub mentions: u32,
    /// Newest activity we know about (ts), for ordering DMs.
    pub latest: String,
    pub is_general: bool,
}

impl Conversation {
    pub fn from_slack(c: &types::Conversation) -> Self {
        let kind = if c.is_im {
            ConvKind::Dm
        } else if c.is_mpim {
            ConvKind::Group
        } else if c.is_private || c.is_group {
            ConvKind::Private
        } else {
            ConvKind::Channel
        };
        Self {
            id: c.id.clone(),
            kind,
            name: c.name.clone(),
            dm_user: (kind == ConvKind::Dm && !c.user.is_empty()).then(|| c.user.clone()),
            topic: c
                .topic
                .as_ref()
                .map(|t| t.value.clone())
                .unwrap_or_default(),
            purpose: c
                .purpose
                .as_ref()
                .map(|t| t.value.clone())
                .unwrap_or_default(),
            members: c.num_members,
            last_read: c.last_read.clone(),
            unread: c.unread_count_display.unwrap_or(0),
            mentions: 0,
            latest: if c.updated > 0.0 {
                format!("{:.6}", c.updated / 1000.0)
            } else {
                String::new()
            },
            is_general: c.is_general,
        }
    }

    /// Group DM members from the `mpdm-ann--bob--carl-1` name, minus `own_handle`.
    pub fn group_handles(&self, own_handle: &str) -> Vec<String> {
        let inner = self.name.strip_prefix("mpdm-").unwrap_or(&self.name);
        let inner = match inner.rsplit_once('-') {
            Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) => head,
            _ => inner,
        };
        inner
            .split("--")
            .filter(|h| !h.is_empty() && *h != own_handle)
            .map(str::to_string)
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub id: String,
    /// The `@handle`.
    pub name: String,
    pub real_name: String,
    pub display_name: String,
    pub title: String,
    pub status_text: String,
    pub status_emoji: String,
    pub avatar: String,
    pub avatar_big: String,
    pub tz_label: String,
    pub is_bot: bool,
    pub deleted: bool,
    /// `Some(true)` active, `Some(false)` away, `None` unknown.
    pub presence: Option<bool>,
}

impl User {
    pub fn from_slack(u: &types::User) -> Self {
        Self {
            id: u.id.clone(),
            name: u.name.clone(),
            real_name: if u.profile.real_name.is_empty() {
                u.real_name.clone()
            } else {
                u.profile.real_name.clone()
            },
            display_name: u.profile.display_name.clone(),
            title: u.profile.title.clone(),
            status_text: u.profile.status_text.clone(),
            status_emoji: u.profile.status_emoji.clone(),
            avatar: u.profile.image_72.clone(),
            avatar_big: u.profile.image_192.clone(),
            tz_label: u.tz_label.clone(),
            is_bot: u.is_bot,
            deleted: u.deleted,
            presence: None,
        }
    }

    /// The name Slack shows: display name, else real name, else handle.
    pub fn label(&self) -> &str {
        if !self.display_name.is_empty() {
            &self.display_name
        } else if !self.real_name.is_empty() {
            &self.real_name
        } else {
            &self.name
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reaction {
    pub name: String,
    pub count: u32,
    pub users: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRef {
    pub id: String,
    pub name: String,
    pub title: String,
    pub mimetype: String,
    pub size: u64,
    pub url: String,
    pub permalink: String,
    /// Best thumbnail for an inline preview (≤ 720 px), with its size if known.
    pub thumb: Option<String>,
    pub thumb_size: Option<(u32, u32)>,
    pub tombstone: bool,
}

impl FileRef {
    pub fn from_slack(f: &types::File) -> Self {
        let thumb = [&f.thumb_720, &f.thumb_480, &f.thumb_360]
            .into_iter()
            .find(|t| !t.is_empty())
            .cloned();
        let is_image = f.mimetype.starts_with("image/");
        let thumb =
            thumb.or_else(|| (is_image && f.size < 5_000_000).then(|| f.url_private.clone()));
        let thumb_size = match (f.original_w, f.original_h) {
            (w, h) if w > 0 && h > 0 => Some((w, h)),
            _ if f.thumb_360_w > 0 => Some((f.thumb_360_w, f.thumb_360_h)),
            _ => None,
        };
        Self {
            id: f.id.clone(),
            name: f.name.clone(),
            title: if f.title.is_empty() {
                f.name.clone()
            } else {
                f.title.clone()
            },
            mimetype: f.mimetype.clone(),
            size: f.size,
            url: if f.url_private_download.is_empty() {
                f.url_private.clone()
            } else {
                f.url_private_download.clone()
            },
            permalink: f.permalink.clone(),
            thumb: if is_image { thumb } else { None },
            thumb_size,
            tombstone: f.mode == "tombstone" || f.mode == "hidden_by_limit",
        }
    }

    pub fn is_image(&self) -> bool {
        self.thumb.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    Sending,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub ts: String,
    /// User id, or the bot id for bot messages.
    pub user: String,
    pub bot_name: Option<String>,
    pub text: String,
    pub blocks: Vec<Block>,
    pub subtype: Option<String>,
    pub thread_ts: Option<String>,
    pub reply_count: u32,
    pub reply_users: Vec<String>,
    pub latest_reply: Option<String>,
    pub edited: bool,
    pub reactions: Vec<Reaction>,
    pub files: Vec<FileRef>,
    /// Set for search results.
    pub channel: Option<(String, String)>,
    pub permalink: String,
    /// Our own message that is still being sent (local `ts` until Slack answers).
    pub pending: Option<Pending>,
}

impl Message {
    pub fn from_slack(m: &types::Message) -> Self {
        let blocks = m
            .blocks
            .as_ref()
            .and_then(mrkdwn::from_blocks)
            .unwrap_or_else(|| mrkdwn::parse(&m.text));
        let user = if !m.user.is_empty() {
            m.user.clone()
        } else {
            m.bot_id.clone()
        };
        let bot_name = m
            .bot_profile
            .as_ref()
            .map(|b| b.name.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| (!m.username.is_empty()).then(|| m.username.clone()));
        Self {
            ts: m.ts.clone(),
            user,
            bot_name,
            text: m.text.clone(),
            blocks,
            subtype: (!m.subtype.is_empty()).then(|| m.subtype.clone()),
            thread_ts: (!m.thread_ts.is_empty()).then(|| m.thread_ts.clone()),
            reply_count: m.reply_count,
            reply_users: m.reply_users.clone(),
            latest_reply: (!m.latest_reply.is_empty()).then(|| m.latest_reply.clone()),
            edited: m.edited.is_some(),
            reactions: m
                .reactions
                .iter()
                .map(|r| Reaction {
                    name: r.name.clone(),
                    count: r.count,
                    users: r.users.clone(),
                })
                .collect(),
            files: m.files.iter().map(FileRef::from_slack).collect(),
            channel: m.channel.as_ref().map(|c| (c.id.clone(), c.name.clone())),
            permalink: m.permalink.clone(),
            pending: None,
        }
    }

    /// A reply inside a thread (not the parent, not a reply also sent to the channel).
    pub fn is_thread_reply(&self) -> bool {
        match &self.thread_ts {
            Some(t) => *t != self.ts && self.subtype.as_deref() != Some("thread_broadcast"),
            None => false,
        }
    }

    pub fn is_thread_parent(&self) -> bool {
        self.reply_count > 0 || self.thread_ts.as_deref() == Some(self.ts.as_str())
    }

    /// Join/leave/topic notices are shown small and never grouped.
    pub fn is_notice(&self) -> bool {
        matches!(
            self.subtype.as_deref(),
            Some(
                "channel_join"
                    | "channel_leave"
                    | "channel_topic"
                    | "channel_purpose"
                    | "channel_name"
                    | "group_join"
                    | "group_leave"
                    | "channel_archive"
                    | "channel_unarchive"
                    | "pinned_item"
            )
        )
    }

    pub fn mentions(&self, user_id: &str) -> bool {
        self.text.contains(&format!("<@{user_id}>"))
            || self.text.contains(&format!("<@{user_id}|"))
            || self.text.contains("<!here")
            || self.text.contains("<!channel")
            || self.text.contains("<!everyone")
    }
}

/// One page of `search.messages` results, ready for the UI.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchHits {
    pub matches: Vec<Message>,
    pub total: u32,
    pub page: u32,
    pub pages: u32,
}

impl SearchHits {
    pub fn from_slack(page: &crate::slack::api::SearchPage) -> Self {
        Self {
            matches: page.matches.iter().map(Message::from_slack).collect(),
            total: page.total,
            page: page.page,
            pages: page.pages,
        }
    }
}

/// Slack timestamps are `"<seconds>.<micros>"`; they sort numerically.
pub fn ts_key(ts: &str) -> (i64, i64) {
    if ts.is_empty() {
        // "No message yet" sorts before everything.
        return (0, 0);
    }
    let (s, f) = ts.split_once('.').unwrap_or((ts, "0"));
    (s.parse().unwrap_or(i64::MAX), f.parse().unwrap_or(0))
}

pub fn ts_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    ts_key(a).cmp(&ts_key(b))
}

/// Milliseconds since the Unix epoch.
pub fn ts_millis(ts: &str) -> i64 {
    let (s, f) = ts_key(ts);
    if s == i64::MAX {
        return 0;
    }
    s * 1000 + f / 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_sort_numerically() {
        assert!(ts_cmp("1700000000.000200", "1700000000.000100").is_gt());
        assert!(ts_cmp("999999999.9", "1000000000.0").is_lt());
        assert_eq!(ts_millis("1700000000.123456"), 1_700_000_000_123);
    }

    #[test]
    fn conversation_kinds() {
        let c = |json: &str| Conversation::from_slack(&serde_json::from_str(json).unwrap());
        assert_eq!(
            c(r#"{"id":"C1","name":"general","is_channel":true}"#).kind,
            ConvKind::Channel
        );
        assert_eq!(
            c(r#"{"id":"G1","name":"secret","is_channel":true,"is_private":true}"#).kind,
            ConvKind::Private
        );
        let dm = c(r#"{"id":"D1","is_im":true,"user":"U7"}"#);
        assert_eq!(dm.kind, ConvKind::Dm);
        assert_eq!(dm.dm_user.as_deref(), Some("U7"));
        let g = c(r#"{"id":"G2","name":"mpdm-mara--jun--tomas-1","is_mpim":true}"#);
        assert_eq!(g.kind, ConvKind::Group);
        assert_eq!(g.group_handles("jun"), ["mara", "tomas"]);
    }

    #[test]
    fn message_conversion_from_docs_shapes() {
        let raw: types::Message = serde_json::from_str(
            r#"{"type":"message","user":"U1","text":"see *this*","ts":"1.5","thread_ts":"1.5","reply_count":3,"reply_users":["U2"],
                "latest_reply":"1.9","edited":{"user":"U1","ts":"1.6"},
                "reactions":[{"name":"eyes","count":1,"users":["U2"]}],
                "files":[{"id":"F1","name":"chart.png","title":"Chart","mimetype":"image/png","size":2048,"url_private":"https://files.slack.com/files-pri/T-F1/chart.png","thumb_480":"https://files.slack.com/files-tmb/T-F1/chart_480.png","original_w":800,"original_h":600}]}"#,
        )
        .unwrap();
        let m = Message::from_slack(&raw);
        assert!(m.edited);
        assert!(m.is_thread_parent());
        assert!(!m.is_thread_reply());
        assert_eq!(
            m.files[0].thumb.as_deref(),
            Some("https://files.slack.com/files-tmb/T-F1/chart_480.png")
        );
        assert_eq!(m.files[0].thumb_size, Some((800, 600)));
        assert_eq!(m.reactions[0].name, "eyes");
        assert!(!m.blocks.is_empty());
    }

    #[test]
    fn thread_broadcast_is_not_a_hidden_reply() {
        let raw: types::Message =
            serde_json::from_str(r#"{"type":"message","subtype":"thread_broadcast","user":"U1","text":"x","ts":"2.0","thread_ts":"1.0"}"#).unwrap();
        assert!(!Message::from_slack(&raw).is_thread_reply());
        let raw: types::Message = serde_json::from_str(
            r#"{"type":"message","user":"U1","text":"x","ts":"2.0","thread_ts":"1.0"}"#,
        )
        .unwrap();
        assert!(Message::from_slack(&raw).is_thread_reply());
    }

    #[test]
    fn bot_messages_have_a_name() {
        let raw: types::Message = serde_json::from_str(
            r#"{"type":"message","subtype":"bot_message","bot_id":"B1","text":"build passed","ts":"1.0","bot_profile":{"name":"CI"}}"#,
        )
        .unwrap();
        let m = Message::from_slack(&raw);
        assert_eq!(m.user, "B1");
        assert_eq!(m.bot_name.as_deref(), Some("CI"));
    }

    #[test]
    fn mention_detection() {
        let mut m = Message::from_slack(&types::Message {
            ts: "1.0".into(),
            text: "hey <@U1> look".into(),
            ..Default::default()
        });
        assert!(m.mentions("U1"));
        assert!(!m.mentions("U2"));
        m.text = "<!here> standup".into();
        assert!(m.mentions("U2"));
    }

    #[test]
    fn user_label_fallbacks() {
        let mut u = User::from_slack(&types::User {
            id: "U1".into(),
            name: "mara".into(),
            ..Default::default()
        });
        assert_eq!(u.label(), "mara");
        u.real_name = "Mara Velez".into();
        assert_eq!(u.label(), "Mara Velez");
        u.display_name = "mara.v".into();
        assert_eq!(u.label(), "mara.v");
    }
}
