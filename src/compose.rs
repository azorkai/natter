//! Outgoing text: what the user typed → Slack's message format.
//!
//! Slack requires `&`, `<` and `>` to be escaped, and mentions to be written as `<@U123>`,
//! `<#C123>` and `<!here>`. natter turns `@handle`, `#channel` and `@here` into those when the
//! name is known, and leaves everything inside backticks alone.

use std::collections::HashMap;

/// Known names for mention conversion.
#[derive(Default)]
pub struct Names {
    /// lower-case handle or display name (without spaces) → user id
    pub users: HashMap<String, String>,
    /// lower-case channel name → channel id
    pub channels: HashMap<String, String>,
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '_' | '-')
}

fn escape_into(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        c => out.push(c),
    }
}

pub fn encode_outgoing(text: &str, names: &Names) -> String {
    let chars: Vec<char> = text.trim_end().chars().collect();
    let mut out = String::with_capacity(text.len() + 8);
    let mut in_code = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            in_code = !in_code;
            out.push(c);
            i += 1;
            continue;
        }
        let at_word_start = i == 0 || !is_name_char(chars[i - 1]);
        if !in_code && at_word_start && (c == '@' || c == '#') {
            let mut j = i + 1;
            while j < chars.len() && is_name_char(chars[j]) {
                j += 1;
            }
            // Trailing dots/dashes are punctuation, not part of the name ("ping @mara.").
            while j > i + 1 && matches!(chars[j - 1], '.' | '-') {
                j -= 1;
            }
            let word: String = chars[i + 1..j].iter().collect();
            let key = word.to_lowercase();
            let replaced = match c {
                '@' if matches!(key.as_str(), "here" | "channel" | "everyone") => {
                    Some(format!("<!{key}>"))
                }
                '@' => names.users.get(&key).map(|id| format!("<@{id}>")),
                _ => names.channels.get(&key).map(|id| format!("<#{id}>")),
            };
            if let (Some(r), false) = (replaced, word.is_empty()) {
                out.push_str(&r);
                i = j;
                continue;
            }
        }
        escape_into(&mut out, c);
        i += 1;
    }
    out
}

/// Slack text → what goes back into the editor when editing a message (mentions as `@name`).
pub fn decode_for_edit(
    text: &str,
    user_name: &dyn Fn(&str) -> Option<String>,
    channel_name: &dyn Fn(&str) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let inner = &after[..end];
        let (target, label) = inner.split_once('|').unwrap_or((inner, ""));
        let piece = if let Some(id) = target.strip_prefix('@') {
            format!(
                "@{}",
                user_name(id).unwrap_or_else(|| if label.is_empty() {
                    id.to_string()
                } else {
                    label.to_string()
                })
            )
        } else if let Some(id) = target.strip_prefix('#') {
            format!(
                "#{}",
                channel_name(id).unwrap_or_else(|| if label.is_empty() {
                    id.to_string()
                } else {
                    label.to_string()
                })
            )
        } else if let Some(special) = target.strip_prefix('!') {
            let base = special.split('^').next().unwrap_or(special);
            if label.is_empty() {
                format!("@{base}")
            } else {
                label.to_string()
            }
        } else {
            // Links keep their URL so a re-sent edit still links somewhere.
            target.to_string()
        };
        out.push_str(&piece);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Names {
        let mut n = Names::default();
        n.users.insert("mara".into(), "U2".into());
        n.users.insert("jun.park".into(), "U3".into());
        n.channels.insert("design".into(), "C2".into());
        n
    }

    #[test]
    fn escapes_control_characters() {
        assert_eq!(
            encode_outgoing("a < b && c > d", &names()),
            "a &lt; b &amp;&amp; c &gt; d"
        );
    }

    #[test]
    fn converts_known_mentions() {
        assert_eq!(
            encode_outgoing("hey @mara, see #design", &names()),
            "hey <@U2>, see <#C2>"
        );
        assert_eq!(encode_outgoing("ping @Jun.Park.", &names()), "ping <@U3>.");
        assert_eq!(
            encode_outgoing("@here standup", &names()),
            "<!here> standup"
        );
        assert_eq!(
            encode_outgoing("@nobody #nowhere", &names()),
            "@nobody #nowhere"
        );
        assert_eq!(
            encode_outgoing("mail me@mara.dev", &names()),
            "mail me@mara.dev",
            "not at a word start"
        );
    }

    #[test]
    fn leaves_code_alone() {
        assert_eq!(
            encode_outgoing("run `x @mara <y>` now @mara", &names()),
            "run `x @mara &lt;y&gt;` now <@U2>"
        );
    }

    #[test]
    fn trims_trailing_whitespace() {
        assert_eq!(encode_outgoing("hi\n\n", &names()), "hi");
    }

    #[test]
    fn edit_text_round_trip() {
        let user = |id: &str| (id == "U2").then(|| "mara".to_string());
        let chan = |id: &str| (id == "C2").then(|| "design".to_string());
        let text = "hey <@U2> see <#C2|design> &amp; <https://x.dev|docs> <!here> 1 &lt; 2";
        let decoded = decode_for_edit(text, &user, &chan);
        assert_eq!(decoded, "hey @mara see #design & https://x.dev @here 1 < 2");
        assert_eq!(decode_for_edit("broken <tag", &user, &chan), "broken <tag");
    }
}
