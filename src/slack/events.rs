//! Turns Events API events (delivered over Socket Mode) into model updates.

use serde_json::Value;

use crate::model::{Message, User};
use crate::slack::types;

#[derive(Debug, Clone, PartialEq)]
pub enum Live {
    Posted {
        channel: String,
        message: Message,
    },
    Changed {
        channel: String,
        message: Message,
    },
    Deleted {
        channel: String,
        ts: String,
    },
    Reaction {
        channel: String,
        ts: String,
        name: String,
        user: String,
        added: bool,
    },
    UserChanged(User),
    EmojiAdded {
        name: String,
        url: String,
    },
    EmojiRemoved(Vec<String>),
    /// Channel list changed in a way that is simplest to reload (joined, renamed, created).
    ConversationsChanged,
    /// We left or were removed from a conversation.
    Left {
        channel: String,
    },
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn message_of(v: &Value) -> Option<Message> {
    let m: types::Message = serde_json::from_value(v.clone()).ok()?;
    Some(Message::from_slack(&m))
}

/// `None` for events natter doesn't show.
pub fn translate(ev: &Value, own_user: &str) -> Option<Live> {
    match ev.get("type")?.as_str()? {
        "message" => {
            let channel = s(ev, "channel");
            match ev.get("subtype").and_then(|x| x.as_str()).unwrap_or("") {
                "message_changed" => {
                    let message = message_of(ev.get("message")?)?;
                    Some(Live::Changed { channel, message })
                }
                "message_deleted" => Some(Live::Deleted {
                    channel,
                    ts: s(ev, "deleted_ts"),
                }),
                // A reply's parent got a new reply count: Slack sends it as a change.
                "message_replied" => {
                    let message = message_of(ev.get("message")?)?;
                    Some(Live::Changed { channel, message })
                }
                "channel_join" | "group_join" if s(ev, "user") == own_user => {
                    Some(Live::ConversationsChanged)
                }
                _ => {
                    let message = message_of(ev)?;
                    if message.ts.is_empty() {
                        return None;
                    }
                    Some(Live::Posted { channel, message })
                }
            }
        }
        kind @ ("reaction_added" | "reaction_removed") => {
            let item = ev.get("item")?;
            if s(item, "type") != "message" {
                return None;
            }
            Some(Live::Reaction {
                channel: s(item, "channel"),
                ts: s(item, "ts"),
                name: s(ev, "reaction"),
                user: s(ev, "user"),
                added: kind == "reaction_added",
            })
        }
        "user_change" | "user_status_changed" | "user_profile_changed" => {
            let u: types::User = serde_json::from_value(ev.get("user")?.clone()).ok()?;
            Some(Live::UserChanged(User::from_slack(&u)))
        }
        "emoji_changed" => match s(ev, "subtype").as_str() {
            "add" => Some(Live::EmojiAdded {
                name: s(ev, "name"),
                url: s(ev, "value"),
            }),
            "remove" => Some(Live::EmojiRemoved(
                ev.get("names")?
                    .as_array()?
                    .iter()
                    .filter_map(|n| n.as_str().map(str::to_string))
                    .collect(),
            )),
            _ => None,
        },
        "channel_created" | "channel_rename" | "group_rename" | "im_created"
        | "channel_unarchive" | "group_unarchive" => Some(Live::ConversationsChanged),
        "member_joined_channel" if s(ev, "user") == own_user => Some(Live::ConversationsChanged),
        "member_left_channel" if s(ev, "user") == own_user => Some(Live::Left {
            channel: s(ev, "channel"),
        }),
        "channel_left" | "group_left" | "channel_archive" | "group_archive" | "channel_deleted"
        | "group_close" | "im_close" => Some(Live::Left {
            channel: ev
                .get("channel")
                .and_then(|c| {
                    c.as_str()
                        .map(str::to_string)
                        .or_else(|| c.get("id")?.as_str().map(str::to_string))
                })
                .unwrap_or_default(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(json: &str) -> Option<Live> {
        translate(&serde_json::from_str(json).unwrap(), "U1")
    }

    #[test]
    fn plain_message() {
        match t(
            r#"{"type":"message","channel":"C2147483705","user":"U2147483697","text":"Hello world","ts":"1355517523.000005"}"#,
        ) {
            Some(Live::Posted { channel, message }) => {
                assert_eq!(channel, "C2147483705");
                assert_eq!(message.ts, "1355517523.000005");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn changed_and_deleted() {
        // Shapes from the message_changed / message_deleted reference pages.
        let changed = t(
            r#"{"type":"message","subtype":"message_changed","hidden":true,"channel":"C1","ts":"1358878755.000001",
            "message":{"type":"message","user":"U2","text":"Hello, world!","ts":"1355517523.000005","edited":{"user":"U2","ts":"1358878755.000001"}}}"#,
        );
        match changed {
            Some(Live::Changed { message, .. }) => {
                assert!(message.edited);
                assert_eq!(message.ts, "1355517523.000005");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            t(
                r#"{"type":"message","subtype":"message_deleted","hidden":true,"channel":"C1","ts":"1358878755.000001","deleted_ts":"1358878749.000002"}"#
            ),
            Some(Live::Deleted {
                channel: "C1".into(),
                ts: "1358878749.000002".into()
            })
        );
    }

    #[test]
    fn reactions() {
        assert_eq!(
            t(
                r#"{"type":"reaction_added","user":"U2","reaction":"thumbsup","item_user":"U1","item":{"type":"message","channel":"C1","ts":"1360782400.498405"},"event_ts":"1360782804.083113"}"#
            ),
            Some(Live::Reaction {
                channel: "C1".into(),
                ts: "1360782400.498405".into(),
                name: "thumbsup".into(),
                user: "U2".into(),
                added: true
            })
        );
        assert!(t(r#"{"type":"reaction_removed","user":"U2","reaction":"x","item":{"type":"file","file":"F1"}}"#).is_none());
    }

    #[test]
    fn emoji_and_users() {
        assert_eq!(
            t(
                r#"{"type":"emoji_changed","subtype":"add","name":"picard_facepalm","value":"https://my.slack.com/emoji/picard_facepalm/db8e287430eaa459.gif","event_ts":"1361482916.000004"}"#
            ),
            Some(Live::EmojiAdded {
                name: "picard_facepalm".into(),
                url: "https://my.slack.com/emoji/picard_facepalm/db8e287430eaa459.gif".into()
            })
        );
        assert_eq!(
            t(
                r#"{"type":"emoji_changed","subtype":"remove","names":["picard_facepalm"],"event_ts":"1361482916.000004"}"#
            ),
            Some(Live::EmojiRemoved(vec!["picard_facepalm".into()]))
        );
        match t(
            r#"{"type":"user_change","user":{"id":"U2","name":"jun","profile":{"status_text":"lunch","status_emoji":":taco:"}}}"#,
        ) {
            Some(Live::UserChanged(u)) => assert_eq!(u.status_emoji, ":taco:"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn membership() {
        assert_eq!(
            t(r#"{"type":"member_joined_channel","user":"U1","channel":"C9"}"#),
            Some(Live::ConversationsChanged)
        );
        assert_eq!(
            t(r#"{"type":"member_joined_channel","user":"U5","channel":"C9"}"#),
            None
        );
        assert_eq!(
            t(r#"{"type":"member_left_channel","user":"U1","channel":"C9"}"#),
            Some(Live::Left {
                channel: "C9".into()
            })
        );
        assert_eq!(
            t(r#"{"type":"channel_left","channel":"C9"}"#),
            Some(Live::Left {
                channel: "C9".into()
            })
        );
        assert_eq!(t(r#"{"type":"something_else"}"#), None);
    }
}
