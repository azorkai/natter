//! Wire types: the parts of Slack's JSON that natter reads. Every field is optional or
//! defaulted, because Slack omits fields freely and adds new ones all the time.

use serde::{Deserialize, Serialize};
use serde_json::Value;

fn channel_object<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<SearchChannel>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(match v {
        Value::Object(_) => serde_json::from_value(v).ok(),
        _ => None,
    })
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Edited {
    pub user: String,
    pub ts: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Reaction {
    pub name: String,
    pub count: u32,
    pub users: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct File {
    pub id: String,
    pub name: String,
    pub title: String,
    pub mimetype: String,
    pub filetype: String,
    pub size: u64,
    pub url_private: String,
    pub url_private_download: String,
    pub permalink: String,
    pub thumb_360: String,
    pub thumb_480: String,
    pub thumb_720: String,
    pub thumb_360_w: u32,
    pub thumb_360_h: u32,
    pub original_w: u32,
    pub original_h: u32,
    /// "tombstone" for deleted files, "hidden_by_limit" on free plans.
    pub mode: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct BotProfile {
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Message {
    #[serde(rename = "type")]
    pub kind: String,
    pub subtype: String,
    pub ts: String,
    pub user: String,
    pub bot_id: String,
    pub username: String,
    pub bot_profile: Option<BotProfile>,
    pub text: String,
    pub blocks: Option<Value>,
    pub thread_ts: String,
    pub reply_count: u32,
    pub reply_users: Vec<String>,
    pub latest_reply: String,
    pub edited: Option<Edited>,
    pub reactions: Vec<Reaction>,
    pub files: Vec<File>,
    /// An object on search results. Events carry the channel id as a plain string instead,
    /// which is read separately, so a string here becomes `None`.
    #[serde(deserialize_with = "channel_object")]
    pub channel: Option<SearchChannel>,
    pub permalink: String,
    /// Only on `message` events: the channel the message is in.
    #[serde(skip)]
    pub channel_id: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct SearchChannel {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct TextValue {
    pub value: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Conversation {
    pub id: String,
    pub name: String,
    pub is_channel: bool,
    pub is_group: bool,
    pub is_im: bool,
    pub is_mpim: bool,
    pub is_private: bool,
    pub is_archived: bool,
    pub is_member: bool,
    pub is_general: bool,
    /// The other person, for IMs.
    pub user: String,
    pub topic: Option<TextValue>,
    pub purpose: Option<TextValue>,
    pub num_members: u32,
    pub last_read: String,
    pub unread_count: Option<u32>,
    pub unread_count_display: Option<u32>,
    pub updated: f64,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Profile {
    pub display_name: String,
    pub real_name: String,
    pub title: String,
    pub status_text: String,
    pub status_emoji: String,
    pub status_expiration: i64,
    pub image_72: String,
    pub image_192: String,
    pub email: String,
    pub phone: String,
    pub pronouns: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct User {
    pub id: String,
    pub name: String,
    pub real_name: String,
    pub deleted: bool,
    pub is_bot: bool,
    pub tz: String,
    pub tz_label: String,
    pub tz_offset: i64,
    pub profile: Profile,
}

/// `response_metadata.next_cursor`, empty when there are no more pages.
pub fn next_cursor(v: &Value) -> Option<String> {
    v.get("response_metadata")
        .and_then(|m| m.get("next_cursor"))
        .and_then(|c| c.as_str())
        .filter(|c| !c.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_from_docs_parses() {
        // Shape from the conversations.history reference page.
        let v: Message = serde_json::from_str(
            r#"{"type":"message","user":"U012AB3CDE","text":"I find you punny and would like to smell your nose letter",
                "ts":"1512085950.000216","edited":{"user":"U012AB3CDE","ts":"1512085960.000000"},
                "reactions":[{"name":"joy","users":["U1","U2"],"count":2}],"unknown_field":{"x":1}}"#,
        )
        .unwrap();
        assert_eq!(v.ts, "1512085950.000216");
        assert_eq!(v.edited.unwrap().ts, "1512085960.000000");
        assert_eq!(v.reactions[0].count, 2);
    }

    #[test]
    fn channel_is_an_object_in_search_and_a_string_in_events() {
        let hit: Message = serde_json::from_str(
            r#"{"type":"message","ts":"1.2","channel":{"id":"C1","name":"general"}}"#,
        )
        .unwrap();
        assert_eq!(hit.channel.unwrap().name, "general");
        let ev: Message =
            serde_json::from_str(r#"{"type":"message","ts":"1.2","channel":"C1"}"#).unwrap();
        assert_eq!(ev.channel, None);
    }

    #[test]
    fn cursor_reading() {
        let v: Value =
            serde_json::from_str(r#"{"response_metadata":{"next_cursor":"bmV4dA=="}}"#).unwrap();
        assert_eq!(next_cursor(&v).as_deref(), Some("bmV4dA=="));
        let v: Value = serde_json::from_str(r#"{"response_metadata":{"next_cursor":""}}"#).unwrap();
        assert_eq!(next_cursor(&v), None);
    }
}
