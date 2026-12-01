//! `:shortcode:` resolution: standard emoji (Unicode, from the `emojis` crate's gemoji names,
//! which Slack's names largely follow) and a workspace's custom emoji (images, with aliases).

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmojiRef {
    Unicode(String),
    /// A custom emoji image URL.
    Image(String),
    Unknown,
}

/// The reactions offered first in the picker.
pub const QUICK: &[&str] = &[
    "+1",
    "heart",
    "joy",
    "tada",
    "eyes",
    "white_check_mark",
    "raised_hands",
    "pray",
    "fire",
    "rocket",
    "100",
    "thinking_face",
];

/// Slack names that differ from the gemoji set.
fn slack_alias(name: &str) -> &str {
    match name {
        "thumbsup" => "+1",
        "thumbsdown" => "-1",
        "simple_smile" => "slightly_smiling_face",
        "white_frowning_face" => "frowning_face",
        "squirrel" => "chipmunk",
        "thinking_face" => "thinking",
        "hugging_face" => "hugs",
        "face_with_rolling_eyes" => "roll_eyes",
        "robot_face" => "robot",
        "the_horns" => "metal",
        "sign_of_the_horns" => "metal",
        "heavy_heart_exclamation_mark_ornament" => "heavy_heart_exclamation",
        other => other,
    }
}

fn skin_tone(n: &str) -> Option<emojis::SkinTone> {
    Some(match n {
        "2" => emojis::SkinTone::Light,
        "3" => emojis::SkinTone::MediumLight,
        "4" => emojis::SkinTone::Medium,
        "5" => emojis::SkinTone::MediumDark,
        "6" => emojis::SkinTone::Dark,
        _ => return None,
    })
}

/// The Unicode for a standard shortcode, honouring `::skin-tone-N`.
pub fn standard(name: &str) -> Option<String> {
    let (base, tone) = match name.split_once("::skin-tone-") {
        Some((b, t)) => (b, skin_tone(t)),
        None => (name, None),
    };
    let e = emojis::get_by_shortcode(slack_alias(base))?;
    if let Some(t) = tone {
        if let Some(toned) = e.with_skin_tone(t) {
            return Some(toned.as_str().to_string());
        }
    }
    Some(e.as_str().to_string())
}

/// Resolves a shortcode against custom emoji first (they can shadow standard ones), following
/// `alias:` chains.
pub fn resolve(name: &str, custom: &HashMap<String, String>) -> EmojiRef {
    let mut current = name.to_string();
    for _ in 0..5 {
        match custom.get(&current) {
            Some(v) => match v.strip_prefix("alias:") {
                Some(target) => current = target.to_string(),
                None => return EmojiRef::Image(v.clone()),
            },
            None => break,
        }
    }
    match standard(&current) {
        Some(u) => EmojiRef::Unicode(u),
        None => EmojiRef::Unknown,
    }
}

/// Picker search: shortcodes containing `query` (standard and custom), best matches first.
pub fn search(
    query: &str,
    custom: &HashMap<String, String>,
    limit: usize,
) -> Vec<(String, EmojiRef)> {
    let q = query.trim().trim_matches(':').to_lowercase();
    let mut out: Vec<(u8, String, EmojiRef)> = Vec::new();
    let rank = |name: &str| -> Option<u8> {
        if q.is_empty() {
            Some(2)
        } else if name == q {
            Some(0)
        } else if name.starts_with(&q) {
            Some(1)
        } else if name.contains(&q) {
            Some(2)
        } else {
            None
        }
    };
    let mut names: Vec<&String> = custom.keys().collect();
    names.sort();
    for name in names {
        if let Some(r) = rank(name) {
            let e = resolve(name, custom);
            if e != EmojiRef::Unknown {
                out.push((r, name.clone(), e));
            }
        }
    }
    for e in emojis::iter() {
        if let Some(code) = e.shortcode() {
            if let Some(r) = rank(code) {
                out.push((
                    r,
                    code.to_string(),
                    EmojiRef::Unicode(e.as_str().to_string()),
                ));
            }
        }
        if out.len() > limit * 8 {
            break;
        }
    }
    out.sort_by_key(|(r, _, _)| *r);
    out.into_iter()
        .take(limit)
        .map(|(_, n, e)| (n, e))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_names() {
        assert_eq!(standard("tada").as_deref(), Some("🎉"));
        assert_eq!(standard("+1").as_deref(), Some("👍"));
        assert_eq!(standard("thumbsup").as_deref(), Some("👍"));
        assert_eq!(standard("thumbsup::skin-tone-3").as_deref(), Some("👍🏼"));
        assert_eq!(
            standard("wave::skin-tone-9").as_deref(),
            Some("👋"),
            "unknown tone falls back"
        );
        assert_eq!(standard("definitely_not_an_emoji"), None);
    }

    #[test]
    fn custom_and_aliases() {
        let mut c = HashMap::new();
        c.insert(
            "partyparrot".to_string(),
            "https://emoji.slack-edge.com/T1/partyparrot/abc.gif".to_string(),
        );
        c.insert("pp".to_string(), "alias:partyparrot".to_string());
        c.insert("yay".to_string(), "alias:tada".to_string());
        c.insert("ping".to_string(), "alias:pong".to_string());
        c.insert("pong".to_string(), "alias:ping".to_string());
        assert_eq!(
            resolve("pp", &c),
            EmojiRef::Image("https://emoji.slack-edge.com/T1/partyparrot/abc.gif".into())
        );
        assert_eq!(resolve("yay", &c), EmojiRef::Unicode("🎉".into()));
        assert_eq!(resolve("ping", &c), EmojiRef::Unknown, "alias cycles end");
        assert_eq!(resolve("eyes", &c), EmojiRef::Unicode("👀".into()));
    }

    #[test]
    fn picker_search_ranks_prefix_first() {
        let mut c = HashMap::new();
        c.insert("tadaa".to_string(), "https://x/tadaa.png".to_string());
        let r = search("tada", &c, 5);
        assert_eq!(r[0].0, "tada");
        assert!(r.iter().any(|(n, _)| n == "tadaa"));
        assert!(search("", &c, 10).len() == 10);
    }

    #[test]
    fn quick_reactions_all_resolve() {
        for q in QUICK {
            assert!(standard(q).is_some(), "{q}");
        }
    }
}
