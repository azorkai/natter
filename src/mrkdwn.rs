//! Slack "mrkdwn" text and Block Kit (`rich_text`, `section`, ...) parsing.
//!
//! The module turns Slack message text into a small, renderer-friendly tree
//! ([`Block`] / [`Inline`]) without any I/O and without panicking on arbitrary
//! input:
//!
//! * [`parse`] understands mrkdwn (<https://docs.slack.dev/messaging/formatting-message-text>):
//!   code blocks, quotes, lists, `*bold*`, `_italic_`, `~strike~`, `` `code` ``,
//!   `<...>` entities (users, channels, broadcasts, user groups, dates, links),
//!   `:emoji:` short codes and `&amp; &lt; &gt;` escapes.
//! * [`from_blocks`] converts the `blocks` array of a message (Block Kit).
//! * [`plain_text`] flattens a tree into a single line for notifications.
//!
//! All scanning is done on `char` slices, so multi-byte UTF-8 is safe.

use serde_json::Value;

/// Text style flags of a [`Inline::Text`] or [`Inline::Link`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
}

/// An inline element inside a paragraph, quote or list item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text {
        text: String,
        style: Style,
    },
    Link {
        url: String,
        label: Option<String>,
        style: Style,
    },
    /// `<@U123>` or `<@U123|name>` (the name is ignored).
    User {
        id: String,
    },
    /// `<#C123>` or `<#C123|general>`.
    Channel {
        id: String,
        label: Option<String>,
    },
    /// `<!here>`, `<!channel>`, `<!everyone>` -> "here" / "channel" / "everyone".
    Broadcast(String),
    /// `<!subteam^S123|@team>`.
    UserGroup {
        id: String,
        label: Option<String>,
    },
    /// `:tada:`; `:thumbsup::skin-tone-3:` -> name `thumbsup::skin-tone-3`.
    Emoji {
        name: String,
    },
    LineBreak,
}

/// A block-level element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    Quote(Vec<Inline>),
    Code(String),
    List {
        ordered: bool,
        items: Vec<Vec<Inline>>,
    },
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Parses Slack mrkdwn text into blocks. Never panics.
pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut rest = text;
    loop {
        let Some(open) = rest.find("```") else {
            blocks.extend(parse_lines(rest));
            break;
        };
        let after = &rest[open + 3..];
        let Some(close) = after.find("```") else {
            // Unclosed fence: the whole remainder is plain text.
            blocks.extend(parse_lines(rest));
            break;
        };
        blocks.extend(parse_lines(&rest[..open]));
        blocks.push(Block::Code(clean_code(&after[..close])));
        rest = &after[close + 3..];
    }
    blocks
}

/// Converts the `blocks` array of a Slack message. Returns `None` when the
/// input is not an array or no recognised block produced any content.
pub fn from_blocks(blocks: &Value) -> Option<Vec<Block>> {
    let arr = blocks.as_array()?;
    let mut out = Vec::new();
    for block in arr {
        match block.get("type").and_then(Value::as_str) {
            Some("rich_text") => rich_text(block, &mut out),
            Some("section") => {
                if let Some(t) = block.get("text") {
                    text_object(t, false, &mut out);
                }
                if let Some(fields) = block.get("fields").and_then(Value::as_array) {
                    for f in fields {
                        text_object(f, false, &mut out);
                    }
                }
            }
            Some("header") => {
                if let Some(t) = block.get("text") {
                    text_object(t, true, &mut out);
                }
            }
            Some("context") => {
                if let Some(els) = block.get("elements").and_then(Value::as_array) {
                    for e in els {
                        text_object(e, false, &mut out);
                    }
                }
            }
            _ => {}
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// One-line plain text for notifications and previews.
///
/// `names` may resolve users / channels / groups to display names (for
/// example `"@Mara"`); when it returns `None` a generic fallback is used.
pub fn plain_text(blocks: &[Block], names: &dyn Fn(&Inline) -> Option<String>) -> String {
    let flat = |inlines: &[Inline]| -> String {
        inlines
            .iter()
            .map(|i| inline_plain(i, names, " "))
            .collect::<String>()
    };
    let mut parts: Vec<String> = Vec::new();
    for block in blocks {
        match block {
            Block::Paragraph(inl) | Block::Quote(inl) => parts.push(flat(inl)),
            Block::Code(code) => parts.push(code.clone()),
            Block::List { items, .. } => {
                for item in items {
                    parts.push(flat(item));
                }
            }
        }
    }
    parts
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Replaces `&amp;`, `&lt;` and `&gt;` with `&`, `<` and `>` (single pass).
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        if let Some(r) = tail.strip_prefix("&amp;") {
            out.push('&');
            rest = r;
        } else if let Some(r) = tail.strip_prefix("&lt;") {
            out.push('<');
            rest = r;
        } else if let Some(r) = tail.strip_prefix("&gt;") {
            out.push('>');
            rest = r;
        } else {
            out.push('&');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// Block level (mrkdwn)
// ---------------------------------------------------------------------------

/// Removes at most one leading and one trailing newline, then unescapes.
fn clean_code(raw: &str) -> String {
    unescape(strip_edge_newlines(raw))
}

fn strip_edge_newlines(raw: &str) -> &str {
    let s = raw
        .strip_prefix("\r\n")
        .or_else(|| raw.strip_prefix('\n'))
        .unwrap_or(raw);
    s.strip_suffix("\r\n")
        .or_else(|| s.strip_suffix('\n'))
        .unwrap_or(s)
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    para: Vec<Vec<Inline>>,
    quote: Vec<Vec<Inline>>,
    list: Option<(bool, Vec<Vec<Inline>>)>,
}

impl Builder {
    fn flush_para(&mut self) {
        let inl = join_lines(std::mem::take(&mut self.para));
        if !is_blank(&inl) {
            self.blocks.push(Block::Paragraph(inl));
        }
    }

    fn flush_quote(&mut self) {
        let inl = join_lines(std::mem::take(&mut self.quote));
        if !is_blank(&inl) {
            self.blocks.push(Block::Quote(inl));
        }
    }

    fn flush_list(&mut self) {
        if let Some((ordered, items)) = self.list.take() {
            self.blocks.push(Block::List { ordered, items });
        }
    }
}

/// Parses text that contains no code fences.
fn parse_lines(text: &str) -> Vec<Block> {
    let mut b = Builder::default();
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut idx = 0;
    while idx < lines.len() {
        let line = lines[idx];
        idx += 1;
        if let Some((big, rest)) = strip_quote_marker(line) {
            b.flush_para();
            b.flush_list();
            b.quote.push(inline_line(rest));
            if big {
                // `>>>` quotes everything that follows.
                for l in &lines[idx..] {
                    b.quote.push(inline_line(l));
                }
                idx = lines.len();
                b.flush_quote();
            }
            continue;
        }
        if let Some((ordered, content)) = list_item(line) {
            b.flush_para();
            b.flush_quote();
            let same = matches!(&b.list, Some((o, _)) if *o == ordered);
            if !same {
                b.flush_list();
                b.list = Some((ordered, Vec::new()));
            }
            if let Some((_, items)) = &mut b.list {
                items.push(inline_line(content));
            }
            continue;
        }
        b.flush_quote();
        b.flush_list();
        b.para.push(inline_line(line));
    }
    b.flush_para();
    b.flush_quote();
    b.flush_list();
    b.blocks
}

/// Returns `(is_big_quote, content)` for a quote line.
fn strip_quote_marker(line: &str) -> Option<(bool, &str)> {
    for marker in ["&gt;&gt;&gt;", ">>>"] {
        if let Some(r) = line.strip_prefix(marker) {
            return Some((true, r.strip_prefix(' ').unwrap_or(r)));
        }
    }
    for marker in ["&gt;", ">"] {
        if let Some(r) = line.strip_prefix(marker) {
            return Some((false, r.strip_prefix(' ').unwrap_or(r)));
        }
    }
    None
}

/// Returns `(ordered, content)` for a list line.
fn list_item(line: &str) -> Option<(bool, &str)> {
    let t = line.trim_start_matches([' ', '\t']);
    let first = t.chars().next()?;
    if matches!(first, '•' | '-' | '*') {
        let rest = &t[first.len_utf8()..];
        if rest.chars().next()?.is_whitespace() {
            return Some((false, rest.trim_start()));
        }
        return None;
    }
    if first.is_ascii_digit() {
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 3 {
            return None;
        }
        let after = &t[digits..];
        let sep = after.chars().next()?;
        if sep == '.' || sep == ')' {
            let rest = &after[1..];
            if rest.chars().next()?.is_whitespace() {
                return Some((true, rest.trim_start()));
            }
        }
    }
    None
}

fn join_lines(lines: Vec<Vec<Inline>>) -> Vec<Inline> {
    let mut out = Vec::new();
    for (k, l) in lines.into_iter().enumerate() {
        if k > 0 {
            out.push(Inline::LineBreak);
        }
        out.extend(l);
    }
    trim_breaks(&mut out);
    out
}

fn trim_breaks(v: &mut Vec<Inline>) {
    while matches!(v.last(), Some(Inline::LineBreak)) {
        v.pop();
    }
    let lead = v
        .iter()
        .take_while(|i| matches!(i, Inline::LineBreak))
        .count();
    v.drain(..lead);
}

fn is_blank(v: &[Inline]) -> bool {
    v.iter().all(|i| match i {
        Inline::LineBreak => true,
        Inline::Text { text, .. } => text.trim().is_empty(),
        _ => false,
    })
}

/// Appends text, merging with a preceding `Text` of the same style.
fn push_text(out: &mut Vec<Inline>, text: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    if let Some(Inline::Text {
        text: prev,
        style: prev_style,
    }) = out.last_mut()
    {
        if *prev_style == style {
            prev.push_str(text);
            return;
        }
    }
    out.push(Inline::Text {
        text: text.to_string(),
        style,
    });
}

// ---------------------------------------------------------------------------
// Inline level (mrkdwn)
// ---------------------------------------------------------------------------

/// One line of text plus lookup tables that make every scan O(1) per step.
///
/// Sub-slices (the content of an outer marker) are addressed with absolute
/// indices `lo..hi` into the same line. Characters just outside a slice are
/// the surrounding markers, which behave exactly like slice edges
/// (non-alphanumeric boundaries), so full-line lookups are equivalent.
struct Line {
    chars: Vec<char>,
    /// Index just past a `<...>` entity or code span starting here (0 = none).
    atom_end: Vec<usize>,
    /// First index >= p where `atom_end` is non-zero (`n` = none).
    next_atom: Vec<usize>,
    /// For `*`, `_`, `~`: first valid closer at index >= p (`n` = none).
    next_close: [Vec<usize>; 3],
}

fn marker_index(marker: char) -> usize {
    match marker {
        '*' => 0,
        '_' => 1,
        _ => 2,
    }
}

/// Whether `chars[j]` can close a `marker` span.
fn is_closer(chars: &[char], j: usize, marker: char) -> bool {
    j > 0
        && chars[j] == marker
        && !chars[j - 1].is_whitespace()
        && chars.get(j + 1).is_none_or(|c| is_boundary(*c))
}

impl Line {
    fn new(line: &str) -> Line {
        let chars: Vec<char> = line.chars().collect();
        let n = chars.len();
        let mut next_close = [vec![n; n + 2], vec![n; n + 2], vec![n; n + 2]];
        let mut code_next = vec![n; n + 2];
        for j in (0..n).rev() {
            for (k, m) in ['*', '_', '~'].into_iter().enumerate() {
                next_close[k][j] = if is_closer(&chars, j, m) {
                    j
                } else {
                    next_close[k][j + 1]
                };
            }
            code_next[j] = if is_closer(&chars, j, '`') {
                j
            } else {
                code_next[j + 1]
            };
        }
        let mut atom_end = vec![0; n + 2];
        for p in 0..n {
            match chars[p] {
                '<' => {
                    if let Some((_, end)) = parse_angle(&chars, p) {
                        atom_end[p] = end;
                    }
                }
                '`' => {
                    if let Some(end) = code_span_end(&chars, p, &code_next) {
                        atom_end[p] = end;
                    }
                }
                _ => {}
            }
        }
        let mut next_atom = vec![n; n + 2];
        for p in (0..n).rev() {
            next_atom[p] = if atom_end[p] != 0 {
                p
            } else {
                next_atom[p + 1]
            };
        }
        Line {
            chars,
            atom_end,
            next_atom,
            next_close,
        }
    }

    /// End (exclusive) of the atomic span starting at `i`, if it fits in `..hi`.
    fn atom(&self, i: usize, hi: usize) -> Option<usize> {
        let end = self.atom_end[i];
        (end != 0 && end <= hi).then_some(end)
    }
}

fn inline_line(line: &str) -> Vec<Inline> {
    let l = Line::new(line);
    let mut out = Vec::new();
    parse_inline(&l, 0, l.chars.len(), Style::default(), &mut out);
    out
}

/// A character that may precede an opening / follow a closing marker.
fn is_boundary(c: char) -> bool {
    !c.is_alphanumeric()
}

fn is_active(style: Style, marker: char) -> bool {
    match marker {
        '*' => style.bold,
        '_' => style.italic,
        '~' => style.strike,
        _ => false,
    }
}

fn with_marker(mut style: Style, marker: char) -> Style {
    match marker {
        '*' => style.bold = true,
        '_' => style.italic = true,
        '~' => style.strike = true,
        _ => {}
    }
    style
}

fn flush_buf(buf: &mut String, style: Style, out: &mut Vec<Inline>) {
    if !buf.is_empty() {
        push_text(out, &unescape(buf), style);
        buf.clear();
    }
}

/// Parses `l.chars[lo..hi]` (one line, no newlines) of mrkdwn.
fn parse_inline(l: &Line, lo: usize, hi: usize, style: Style, out: &mut Vec<Inline>) {
    let chars = &l.chars;
    let mut buf = String::new();
    let mut i = lo;
    while i < hi {
        let c = chars[i];
        match c {
            '<' if l.atom(i, hi).is_some() => {
                if let Some((tok, end)) = parse_angle(chars, i) {
                    flush_buf(&mut buf, style, out);
                    match tok {
                        Angle::Item(inline) => out.push(inline),
                        Angle::Link { url, label } => out.push(Inline::Link { url, label, style }),
                        Angle::Text(t) => push_text(out, &t, style),
                    }
                    i = end;
                    continue;
                }
            }
            '`' => {
                if let Some(end) = l.atom(i, hi) {
                    flush_buf(&mut buf, style, out);
                    let raw: String = chars[i + 1..end - 1].iter().collect();
                    let code_style = Style {
                        code: true,
                        ..style
                    };
                    push_text(out, &unescape(&raw), code_style);
                    i = end;
                    continue;
                }
            }
            '*' | '_' | '~' if !is_active(style, c) => {
                if let Some(end) = find_closer(l, i, hi, c) {
                    flush_buf(&mut buf, style, out);
                    parse_inline(l, i + 1, end, with_marker(style, c), out);
                    i = end + 1;
                    continue;
                }
            }
            ':' => {
                if let Some((name, end)) = try_emoji(l, i, hi) {
                    flush_buf(&mut buf, style, out);
                    out.push(Inline::Emoji { name });
                    i = end;
                    continue;
                }
            }
            _ => {}
        }
        buf.push(c);
        i += 1;
    }
    flush_buf(&mut buf, style, out);
}

/// End (exclusive) of a code span opening at `p`, given the table of valid
/// backtick closers.
fn code_span_end(chars: &[char], p: usize, code_next: &[usize]) -> Option<usize> {
    if p > 0 && !is_boundary(chars[p - 1]) {
        return None;
    }
    let next = *chars.get(p + 1)?;
    if next.is_whitespace() || next == '`' {
        return None;
    }
    let closer = code_next[p + 2];
    (closer < chars.len()).then_some(closer + 1)
}

/// Index of the closing marker matching the opener at `i` (within `..hi`), if
/// the opener is valid and a valid closer exists on the same line. Closers
/// inside `<...>` entities and code spans do not count.
fn find_closer(l: &Line, i: usize, hi: usize, marker: char) -> Option<usize> {
    let chars = &l.chars;
    if i > 0 && !is_boundary(chars[i - 1]) {
        return None;
    }
    if i + 1 >= hi {
        return None;
    }
    let next = chars[i + 1];
    if next.is_whitespace() || next == marker {
        return None;
    }
    let closers = &l.next_close[marker_index(marker)];
    let mut cur = i + 1;
    loop {
        let cand = closers[cur.max(i + 2)];
        if cand >= hi {
            return None;
        }
        let atom = l.next_atom[cur];
        if atom < cand {
            cur = l.atom(atom, hi).unwrap_or(atom + 1);
            continue;
        }
        return Some(cand);
    }
}

fn is_emoji_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '+' | '\'' | '-')
}

/// Parses `:name:` (optionally followed by `::skin-tone-N`, i.e. one more
/// `:skin-tone-N:` right after the closing colon). Returns the emoji name and
/// the index just past the short code.
fn try_emoji(l: &Line, i: usize, hi: usize) -> Option<(String, usize)> {
    let chars = &l.chars;
    let mut j = i + 1;
    while j < hi && is_emoji_char(chars[j]) {
        j += 1;
    }
    if j == i + 1 || j >= hi || chars[j] != ':' {
        return None;
    }
    let mut name: String = chars[i + 1..j].iter().collect();
    let has_letter = name.chars().any(|c| c.is_ascii_lowercase());
    let prev_alnum = i > 0 && chars[i - 1].is_alphanumeric();
    let next_alnum = chars.get(j + 1).is_some_and(|c| c.is_alphanumeric());
    // Times like `12:30:45` and words glued to colons are not emoji.
    if prev_alnum && (!has_letter || next_alnum) {
        return None;
    }
    if !name.chars().any(|c| c.is_ascii_alphanumeric() || c == '+') {
        return None;
    }
    let mut end = j + 1;
    const TONE: &str = ":skin-tone-";
    let tone_len = TONE.chars().count();
    if end + tone_len + 2 <= hi
        && chars[end..end + tone_len].iter().copied().eq(TONE.chars())
        && chars[end + tone_len].is_ascii_digit()
        && chars[end + tone_len + 1] == ':'
    {
        name.push(':');
        name.push_str(TONE);
        name.push(chars[end + tone_len]);
        end += tone_len + 2;
    }
    Some((name, end))
}

enum Angle {
    Item(Inline),
    Link { url: String, label: Option<String> },
    Text(String),
}

/// Parses a `<...>` entity starting at `i`; returns it and the index past `>`.
fn parse_angle(chars: &[char], i: usize) -> Option<(Angle, usize)> {
    let mut k = i + 1;
    while k < chars.len() && chars[k] != '>' {
        if chars[k] == '<' {
            return None;
        }
        k += 1;
    }
    if k >= chars.len() || k == i + 1 {
        return None;
    }
    let inner: String = chars[i + 1..k].iter().collect();
    classify_angle(&inner).map(|a| (a, k + 1))
}

fn is_id(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric())
}

fn non_empty_label(label: Option<&str>) -> Option<String> {
    label.map(unescape).filter(|l| !l.is_empty())
}

fn classify_angle(inner: &str) -> Option<Angle> {
    let (head, label) = match inner.split_once('|') {
        Some((h, l)) => (h, Some(l)),
        None => (inner, None),
    };
    if let Some(id) = head.strip_prefix('@') {
        return is_id(id).then(|| Angle::Item(Inline::User { id: id.to_string() }));
    }
    if let Some(id) = head.strip_prefix('#') {
        return is_id(id).then(|| {
            Angle::Item(Inline::Channel {
                id: id.to_string(),
                label: non_empty_label(label),
            })
        });
    }
    if let Some(cmd) = head.strip_prefix('!') {
        if matches!(cmd, "here" | "channel" | "everyone") {
            return Some(Angle::Item(Inline::Broadcast(cmd.to_string())));
        }
        if let Some(id) = cmd.strip_prefix("subteam^") {
            return is_id(id).then(|| {
                Angle::Item(Inline::UserGroup {
                    id: id.to_string(),
                    label: non_empty_label(label),
                })
            });
        }
        if let Some(parts) = cmd.strip_prefix("date^") {
            let fallback = non_empty_label(label)
                .unwrap_or_else(|| parts.split('^').next().unwrap_or("").to_string());
            return Some(Angle::Text(fallback));
        }
        return None;
    }
    // Link: `scheme:rest`, no whitespace in the URL part.
    if head.chars().any(char::is_whitespace) {
        return None;
    }
    let (scheme, rest) = head.split_once(':')?;
    let mut sc = scheme.chars();
    let scheme_ok = scheme.len() >= 2
        && sc.next().is_some_and(|c| c.is_ascii_alphabetic())
        && sc.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    if !scheme_ok || rest.is_empty() {
        return None;
    }
    Some(Angle::Link {
        url: unescape(head),
        label: non_empty_label(label),
    })
}

// ---------------------------------------------------------------------------
// Plain text
// ---------------------------------------------------------------------------

fn with_prefix(label: &str, prefix: char) -> String {
    if label.starts_with(prefix) {
        label.to_string()
    } else {
        format!("{prefix}{label}")
    }
}

fn inline_plain(i: &Inline, names: &dyn Fn(&Inline) -> Option<String>, line_break: &str) -> String {
    match i {
        Inline::Text { text, .. } => text.clone(),
        Inline::Link { url, label, .. } => label
            .as_ref()
            .filter(|l| !l.is_empty())
            .unwrap_or(url)
            .clone(),
        Inline::User { .. } => names(i).unwrap_or_else(|| "@user".to_string()),
        Inline::Channel { label, .. } => names(i).unwrap_or_else(|| match label {
            Some(l) => with_prefix(l, '#'),
            None => "#channel".to_string(),
        }),
        Inline::UserGroup { label, .. } => names(i).unwrap_or_else(|| match label {
            Some(l) => with_prefix(l, '@'),
            None => "@usergroup".to_string(),
        }),
        Inline::Broadcast(range) => format!("@{range}"),
        Inline::Emoji { name } => format!(":{name}:"),
        Inline::LineBreak => line_break.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Block Kit
// ---------------------------------------------------------------------------

fn rich_text(block: &Value, out: &mut Vec<Block>) {
    let Some(els) = block.get("elements").and_then(Value::as_array) else {
        return;
    };
    for el in els {
        match el.get("type").and_then(Value::as_str) {
            Some("rich_text_section") => {
                let inl = rt_inlines(el.get("elements"));
                if !is_blank(&inl) {
                    out.push(Block::Paragraph(inl));
                }
            }
            Some("rich_text_preformatted") => {
                let raw = rt_inlines_raw(el.get("elements"));
                let code: String = raw
                    .iter()
                    .map(|i| inline_plain(i, &|_| None, "\n"))
                    .collect();
                let code = strip_edge_newlines(&code);
                if !code.is_empty() {
                    out.push(Block::Code(code.to_string()));
                }
            }
            Some("rich_text_quote") => {
                let inl = rt_inlines(el.get("elements"));
                if !is_blank(&inl) {
                    out.push(Block::Quote(inl));
                }
            }
            Some("rich_text_list") => {
                let ordered = el.get("style").and_then(Value::as_str) == Some("ordered");
                let mut items = Vec::new();
                if let Some(children) = el.get("elements").and_then(Value::as_array) {
                    for child in children {
                        let inl = rt_inlines(child.get("elements"));
                        if !is_blank(&inl) {
                            items.push(inl);
                        }
                    }
                }
                if !items.is_empty() {
                    out.push(Block::List { ordered, items });
                }
            }
            _ => {}
        }
    }
}

fn rt_inlines(elements: Option<&Value>) -> Vec<Inline> {
    let mut v = rt_inlines_raw(elements);
    trim_breaks(&mut v);
    v
}

fn rt_style(el: &Value) -> Style {
    let style = el.get("style");
    let flag = |key: &str| {
        style
            .and_then(|s| s.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    Style {
        bold: flag("bold"),
        italic: flag("italic"),
        strike: flag("strike"),
        code: flag("code"),
    }
}

fn str_field<'a>(el: &'a Value, key: &str) -> Option<&'a str> {
    el.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// Pushes `text`, turning `\n` into line breaks.
fn push_multiline(out: &mut Vec<Inline>, text: &str, style: Style) {
    for (k, part) in text.split('\n').enumerate() {
        if k > 0 {
            out.push(Inline::LineBreak);
        }
        push_text(out, part.strip_suffix('\r').unwrap_or(part), style);
    }
}

fn rt_inlines_raw(elements: Option<&Value>) -> Vec<Inline> {
    let mut out = Vec::new();
    let Some(arr) = elements.and_then(Value::as_array) else {
        return out;
    };
    for el in arr {
        let style = rt_style(el);
        match el.get("type").and_then(Value::as_str) {
            Some("text") => {
                push_multiline(
                    &mut out,
                    el.get("text").and_then(Value::as_str).unwrap_or(""),
                    style,
                );
            }
            Some("link") => {
                if let Some(url) = str_field(el, "url") {
                    out.push(Inline::Link {
                        url: url.to_string(),
                        label: str_field(el, "text").map(str::to_string),
                        style,
                    });
                }
            }
            Some("user") => {
                if let Some(id) = str_field(el, "user_id") {
                    out.push(Inline::User { id: id.to_string() });
                }
            }
            Some("channel") => {
                if let Some(id) = str_field(el, "channel_id") {
                    out.push(Inline::Channel {
                        id: id.to_string(),
                        label: None,
                    });
                }
            }
            Some("usergroup") => {
                if let Some(id) = str_field(el, "usergroup_id") {
                    out.push(Inline::UserGroup {
                        id: id.to_string(),
                        label: None,
                    });
                }
            }
            Some("broadcast") => {
                if let Some(range) = str_field(el, "range") {
                    out.push(Inline::Broadcast(range.to_string()));
                }
            }
            Some("emoji") => {
                if let Some(name) = str_field(el, "name") {
                    let mut name = name.to_string();
                    // Tone 1 is the default (no suffix); 2..=6 are real tones.
                    if let Some(tone) = el.get("skin_tone").and_then(Value::as_u64) {
                        if (2..=6).contains(&tone) {
                            name.push_str(&format!("::skin-tone-{tone}"));
                        }
                    }
                    out.push(Inline::Emoji { name });
                }
            }
            Some("date") => {
                let text = match str_field(el, "fallback") {
                    Some(f) => f.to_string(),
                    None => el
                        .get("timestamp")
                        .map(|t| t.to_string())
                        .unwrap_or_default(),
                };
                push_multiline(&mut out, &text, style);
            }
            _ => {}
        }
    }
    out
}

/// Handles a Block Kit text object (`mrkdwn` / `plain_text`).
fn text_object(obj: &Value, bold: bool, out: &mut Vec<Block>) {
    let Some(text) = obj.get("text").and_then(Value::as_str) else {
        return;
    };
    match obj.get("type").and_then(Value::as_str) {
        Some("mrkdwn") if !bold => out.extend(parse(text)),
        Some("mrkdwn") | Some("plain_text") => {
            let style = Style {
                bold,
                ..Style::default()
            };
            let mut inl = Vec::new();
            push_multiline(&mut inl, text, style);
            trim_breaks(&mut inl);
            if !is_blank(&inl) {
                out.push(Block::Paragraph(inl));
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn style(bold: bool, italic: bool, strike: bool, code: bool) -> Style {
        Style {
            bold,
            italic,
            strike,
            code,
        }
    }

    fn t(s: &str) -> Inline {
        Inline::Text {
            text: s.to_string(),
            style: Style::default(),
        }
    }
    fn bold(s: &str) -> Inline {
        Inline::Text {
            text: s.to_string(),
            style: style(true, false, false, false),
        }
    }
    fn italic(s: &str) -> Inline {
        Inline::Text {
            text: s.to_string(),
            style: style(false, true, false, false),
        }
    }
    fn strike(s: &str) -> Inline {
        Inline::Text {
            text: s.to_string(),
            style: style(false, false, true, false),
        }
    }
    fn code(s: &str) -> Inline {
        Inline::Text {
            text: s.to_string(),
            style: style(false, false, false, true),
        }
    }
    fn para(v: Vec<Inline>) -> Vec<Block> {
        vec![Block::Paragraph(v)]
    }
    fn user(id: &str) -> Inline {
        Inline::User { id: id.to_string() }
    }
    fn emoji(name: &str) -> Inline {
        Inline::Emoji {
            name: name.to_string(),
        }
    }
    fn link(url: &str, label: Option<&str>) -> Inline {
        Inline::Link {
            url: url.to_string(),
            label: label.map(str::to_string),
            style: Style::default(),
        }
    }
    fn no_names(_: &Inline) -> Option<String> {
        None
    }

    // --- basics ---

    #[test]
    fn empty_input_gives_no_blocks() {
        assert!(parse("").is_empty());
        assert!(parse("   ").is_empty());
        assert!(parse("\n\n").is_empty());
    }

    #[test]
    fn plain_paragraph() {
        assert_eq!(parse("hello world"), para(vec![t("hello world")]));
    }

    #[test]
    fn bold_italic_strike_code() {
        assert_eq!(
            parse("a *b* _c_ ~d~ `e` f"),
            para(vec![
                t("a "),
                bold("b"),
                t(" "),
                italic("c"),
                t(" "),
                strike("d"),
                t(" "),
                code("e"),
                t(" f"),
            ])
        );
    }

    #[test]
    fn formats_next_to_punctuation() {
        assert_eq!(
            parse("(*b*), \"_c_\"!"),
            para(vec![t("("), bold("b"), t("), \""), italic("c"), t("\"!")])
        );
    }

    #[test]
    fn nested_bold_italic() {
        let both = Inline::Text {
            text: "ikisi".into(),
            style: style(true, true, false, false),
        };
        assert_eq!(parse("*_ikisi_*"), para(vec![both]));
    }

    #[test]
    fn nested_inside_longer_text() {
        let bi = Inline::Text {
            text: "c".into(),
            style: style(true, true, false, false),
        };
        assert_eq!(
            parse("a *b _c_ d* e"),
            para(vec![t("a "), bold("b "), bi, bold(" d"), t(" e")])
        );
    }

    #[test]
    fn code_inside_bold_keeps_bold() {
        let bc = Inline::Text {
            text: "x".into(),
            style: style(true, false, false, true),
        };
        assert_eq!(parse("*`x`*"), para(vec![bc]));
    }

    // --- negative marker cases ---

    #[test]
    fn intraword_markers_are_plain() {
        assert_eq!(parse("2*3*4"), para(vec![t("2*3*4")]));
        assert_eq!(parse("snake_case_name"), para(vec![t("snake_case_name")]));
        assert_eq!(parse("a~b~c"), para(vec![t("a~b~c")]));
    }

    #[test]
    fn unclosed_markers_are_plain() {
        assert_eq!(parse("*not closed"), para(vec![t("*not closed")]));
        assert_eq!(parse("_a and ~b"), para(vec![t("_a and ~b")]));
        assert_eq!(parse("a `tick"), para(vec![t("a `tick")]));
    }

    #[test]
    fn opener_followed_by_space_or_closer_preceded_by_space() {
        assert_eq!(parse("x * not bold*"), para(vec![t("x * not bold*")]));
        assert_eq!(parse("say *bold *"), para(vec![t("say *bold *")]));
        assert_eq!(parse("a * b * c"), para(vec![t("a * b * c")]));
    }

    #[test]
    fn empty_marker_pair_is_plain() {
        assert_eq!(parse("**"), para(vec![t("**")]));
        assert_eq!(parse("a __ b"), para(vec![t("a __ b")]));
    }

    #[test]
    fn formatting_does_not_span_lines() {
        assert_eq!(
            parse("*a\nb*"),
            para(vec![t("*a"), Inline::LineBreak, t("b*")])
        );
    }

    #[test]
    fn inline_code_content_is_not_parsed() {
        assert_eq!(
            parse("`*not bold* <@U1> :tada:`"),
            para(vec![code("*not bold* <@U1> :tada:")])
        );
    }

    #[test]
    fn closer_inside_code_or_link_is_skipped() {
        assert_eq!(
            parse("*a `b*c` d*"),
            para(vec![
                bold("a "),
                Inline::Text {
                    text: "b*c".into(),
                    style: style(true, false, false, true)
                },
                bold(" d")
            ])
        );
        let l = Inline::Link {
            url: "https://x.io/a_".into(),
            label: None,
            style: style(false, true, false, false),
        };
        assert_eq!(parse("_<https://x.io/a_>_"), para(vec![l]));
    }

    // --- entities ---

    #[test]
    fn unescape_entities() {
        assert_eq!(unescape("a &amp; b &lt;c&gt;"), "a & b <c>");
        assert_eq!(unescape("no entities"), "no entities");
        assert_eq!(unescape("&amp;lt;"), "&lt;");
        assert_eq!(unescape("&unknown; & &"), "&unknown; & &");
        assert_eq!(unescape(""), "");
    }

    #[test]
    fn text_is_unescaped() {
        assert_eq!(parse("a &amp; b &lt;tag&gt;"), para(vec![t("a & b <tag>")]));
    }

    #[test]
    fn escaped_angle_is_not_an_entity() {
        assert_eq!(parse("&lt;@U123&gt;"), para(vec![t("<@U123>")]));
    }

    #[test]
    fn code_span_is_unescaped() {
        assert_eq!(parse("`a &lt; b`"), para(vec![code("a < b")]));
    }

    // --- angle entities ---

    #[test]
    fn user_mentions() {
        assert_eq!(
            parse("hi <@U123> and <@W9|mara>!"),
            para(vec![t("hi "), user("U123"), t(" and "), user("W9"), t("!")])
        );
    }

    #[test]
    fn channel_mentions() {
        assert_eq!(
            parse("<#C123> <#C456|genel>"),
            para(vec![
                Inline::Channel {
                    id: "C123".into(),
                    label: None
                },
                t(" "),
                Inline::Channel {
                    id: "C456".into(),
                    label: Some("genel".into())
                },
            ])
        );
    }

    #[test]
    fn broadcasts() {
        assert_eq!(
            parse("<!here> <!channel> <!everyone> <!here|@here>"),
            para(vec![
                Inline::Broadcast("here".into()),
                t(" "),
                Inline::Broadcast("channel".into()),
                t(" "),
                Inline::Broadcast("everyone".into()),
                t(" "),
                Inline::Broadcast("here".into()),
            ])
        );
    }

    #[test]
    fn usergroup() {
        assert_eq!(
            parse("<!subteam^S123|@ekip> <!subteam^S9>"),
            para(vec![
                Inline::UserGroup {
                    id: "S123".into(),
                    label: Some("@ekip".into())
                },
                t(" "),
                Inline::UserGroup {
                    id: "S9".into(),
                    label: None
                },
            ])
        );
    }

    #[test]
    fn date_uses_fallback_text() {
        assert_eq!(
            parse("at <!date^1392734382^{date_short}|Feb 18, 2014> ok"),
            para(vec![t("at Feb 18, 2014 ok")])
        );
        assert_eq!(
            parse("<!date^1392734382^{time}>"),
            para(vec![t("1392734382")])
        );
    }

    #[test]
    fn links() {
        assert_eq!(
            parse("<https://x.io> <http://a.com|etiket> <mailto:a@b.c|a@b.c>"),
            para(vec![
                link("https://x.io", None),
                t(" "),
                link("http://a.com", Some("etiket")),
                t(" "),
                link("mailto:a@b.c", Some("a@b.c")),
            ])
        );
    }

    #[test]
    fn link_url_is_unescaped() {
        assert_eq!(
            parse("<https://x.io/?a=1&amp;b=2|a &amp; b>"),
            para(vec![link("https://x.io/?a=1&b=2", Some("a & b"))])
        );
    }

    #[test]
    fn link_inherits_style() {
        let l = Inline::Link {
            url: "https://a".into(),
            label: Some("b".into()),
            style: style(true, false, false, false),
        };
        assert_eq!(parse("*<https://a|b>*"), para(vec![l]));
    }

    #[test]
    fn unrecognised_angles_are_plain() {
        assert_eq!(parse("<not a link>"), para(vec![t("<not a link>")]));
        assert_eq!(parse("<b>bold</b>"), para(vec![t("<b>bold</b>")]));
        assert_eq!(parse("a < b > c"), para(vec![t("a < b > c")]));
        assert_eq!(parse("<!unknown>"), para(vec![t("<!unknown>")]));
        assert_eq!(parse("<@>"), para(vec![t("<@>")]));
        assert_eq!(parse("<>"), para(vec![t("<>")]));
        assert_eq!(parse("1 <2 and 3> 4"), para(vec![t("1 <2 and 3> 4")]));
    }

    // --- emoji ---

    #[test]
    fn emoji_short_codes() {
        assert_eq!(
            parse("go :tada: now :+1: :white_check_mark:"),
            para(vec![
                t("go "),
                emoji("tada"),
                t(" now "),
                emoji("+1"),
                t(" "),
                emoji("white_check_mark"),
            ])
        );
    }

    #[test]
    fn emoji_skin_tone() {
        assert_eq!(
            parse(":thumbsup::skin-tone-3: ok"),
            para(vec![emoji("thumbsup::skin-tone-3"), t(" ok")])
        );
        // Not a tone suffix: two separate emoji.
        assert_eq!(parse(":a::b:"), para(vec![emoji("a"), emoji("b")]));
    }

    #[test]
    fn times_are_not_emoji() {
        assert_eq!(parse("12:30:45"), para(vec![t("12:30:45")]));
        assert_eq!(parse("at 12:30:45 ok"), para(vec![t("at 12:30:45 ok")]));
        assert_eq!(parse("key:value:rest"), para(vec![t("key:value:rest")]));
    }

    #[test]
    fn emoji_edge_cases() {
        assert_eq!(parse(":100:"), para(vec![emoji("100")]));
        assert_eq!(parse("Note:TODO:x"), para(vec![t("Note:TODO:x")]));
        assert_eq!(parse("::"), para(vec![t("::")]));
        assert_eq!(parse(":no space:"), para(vec![t(":no space:")]));
        assert_eq!(parse("*:tada:*"), para(vec![emoji("tada")]));
    }

    // --- code blocks ---

    #[test]
    fn multiline_code_block() {
        assert_eq!(
            parse("```\nlet a = 1 &lt; 2;\n*x*\n```"),
            vec![Block::Code("let a = 1 < 2;\n*x*".into())]
        );
    }

    #[test]
    fn same_line_code_block() {
        assert_eq!(parse("```kod```"), vec![Block::Code("kod".into())]);
        assert_eq!(
            parse("a ```kod``` b"),
            vec![
                Block::Paragraph(vec![t("a ")]),
                Block::Code("kod".into()),
                Block::Paragraph(vec![t(" b")]),
            ]
        );
    }

    #[test]
    fn code_block_between_paragraphs() {
        assert_eq!(
            parse("before\n```\ncode\n```\nafter"),
            vec![
                Block::Paragraph(vec![t("before")]),
                Block::Code("code".into()),
                Block::Paragraph(vec![t("after")]),
            ]
        );
    }

    #[test]
    fn unclosed_fence_is_plain_text() {
        assert_eq!(parse("```oops"), para(vec![t("```oops")]));
        assert_eq!(
            parse("a ```b``` ```c"),
            vec![
                Block::Paragraph(vec![t("a ")]),
                Block::Code("b".into()),
                Block::Paragraph(vec![t(" ```c")]),
            ]
        );
    }

    #[test]
    fn two_code_blocks() {
        assert_eq!(
            parse("```a``` ```b```"),
            vec![Block::Code("a".into()), Block::Code("b".into())]
        );
    }

    // --- quotes ---

    #[test]
    fn single_and_consecutive_quote_lines() {
        assert_eq!(
            parse("&gt; one\n&gt; two"),
            vec![Block::Quote(vec![t("one"), Inline::LineBreak, t("two")])]
        );
        assert_eq!(
            parse("> one\n>two\nafter"),
            vec![
                Block::Quote(vec![t("one"), Inline::LineBreak, t("two")]),
                Block::Paragraph(vec![t("after")]),
            ]
        );
    }

    #[test]
    fn quote_content_is_formatted() {
        assert_eq!(
            parse("> *b* <@U1>"),
            vec![Block::Quote(vec![bold("b"), t(" "), user("U1")])]
        );
    }

    #[test]
    fn triple_quote_takes_the_rest() {
        assert_eq!(
            parse("intro\n>>> a\n\nb\n- c"),
            vec![
                Block::Paragraph(vec![t("intro")]),
                Block::Quote(vec![
                    t("a"),
                    Inline::LineBreak,
                    Inline::LineBreak,
                    t("b"),
                    Inline::LineBreak,
                    t("- c"),
                ]),
            ]
        );
        assert_eq!(parse("&gt;&gt;&gt; x"), vec![Block::Quote(vec![t("x")])]);
    }

    #[test]
    fn mid_line_gt_is_not_a_quote() {
        assert_eq!(parse("a > b"), para(vec![t("a > b")]));
    }

    // --- lists ---

    #[test]
    fn unordered_lists_all_markers() {
        assert_eq!(
            parse("• a\n- b\n* c"),
            vec![Block::List {
                ordered: false,
                items: vec![vec![t("a")], vec![t("b")], vec![t("c")]],
            }]
        );
    }

    #[test]
    fn ordered_list() {
        assert_eq!(
            parse("1. a\n2) *b*\n10. c"),
            vec![Block::List {
                ordered: true,
                items: vec![vec![t("a")], vec![bold("b")], vec![t("c")]],
            }]
        );
    }

    #[test]
    fn list_kind_change_starts_new_list() {
        assert_eq!(
            parse("- a\n1. b"),
            vec![
                Block::List {
                    ordered: false,
                    items: vec![vec![t("a")]]
                },
                Block::List {
                    ordered: true,
                    items: vec![vec![t("b")]]
                },
            ]
        );
    }

    #[test]
    fn star_without_space_is_bold_not_list() {
        assert_eq!(parse("*bold* line"), para(vec![bold("bold"), t(" line")]));
        assert_eq!(
            parse("* item"),
            vec![Block::List {
                ordered: false,
                items: vec![vec![t("item")]]
            }]
        );
        assert_eq!(parse("-5 degrees"), para(vec![t("-5 degrees")]));
        assert_eq!(parse("2020.12"), para(vec![t("2020.12")]));
    }

    #[test]
    fn transitions_start_new_blocks() {
        assert_eq!(
            parse("intro\n- a\n- b\noutro"),
            vec![
                Block::Paragraph(vec![t("intro")]),
                Block::List {
                    ordered: false,
                    items: vec![vec![t("a")], vec![t("b")]]
                },
                Block::Paragraph(vec![t("outro")]),
            ]
        );
    }

    // --- paragraphs, line breaks ---

    #[test]
    fn line_breaks_and_blank_lines() {
        assert_eq!(parse("a\nb"), para(vec![t("a"), Inline::LineBreak, t("b")]));
        assert_eq!(
            parse("a\n\nb"),
            para(vec![t("a"), Inline::LineBreak, Inline::LineBreak, t("b")])
        );
        assert_eq!(
            parse("a\r\nb\r\n"),
            para(vec![t("a"), Inline::LineBreak, t("b")])
        );
    }

    // --- utf-8 ---

    #[test]
    fn utf8_text() {
        assert_eq!(
            parse("*çok güzel* 🎉 :tada:"),
            para(vec![bold("çok güzel"), t(" 🎉 "), emoji("tada")])
        );
        assert_eq!(
            parse("🎉*x*🎉 ışık_ğ_ü"),
            para(vec![t("🎉"), bold("x"), t("🎉 ışık_ğ_ü")])
        );
        assert_eq!(
            parse("İstanbul’da ~şöyle~"),
            para(vec![t("İstanbul’da "), strike("şöyle")])
        );
    }

    // --- robustness ---

    fn lcg(seed: &mut u64) -> usize {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (*seed >> 33) as usize
    }

    #[test]
    fn no_panic_on_hostile_input() {
        let alphabet: Vec<char> = "*_~`<>:@!#^|&;- \n1.>aç🎉€".chars().collect();
        for s in 0..40u64 {
            let mut seed = s + 1;
            let len = 2000;
            let text: String = (0..len)
                .map(|_| alphabet[lcg(&mut seed) % alphabet.len()])
                .collect();
            let blocks = parse(&text);
            let _ = plain_text(&blocks, &no_names);
        }
        let pure: String = "*_~`<>:".chars().cycle().take(2000).collect();
        let _ = parse(&pure);
        let _ = parse(&"*".repeat(2000));
        let _ = parse(&"<".repeat(2000));
        let _ = parse(&"`".repeat(2001));
        let _ = parse(&":a".repeat(1000));
        let _ = parse(&"*a _b ".repeat(400));
    }

    #[test]
    fn stress_runs_quickly() {
        let start = std::time::Instant::now();
        let big: String = "*a _b ~c `d <e :f ".repeat(1500);
        let _ = parse(&big);
        assert!(start.elapsed().as_secs() < 10);
    }

    // --- Block Kit ---

    #[test]
    fn rich_text_realistic_message() {
        let blocks = json!([{
            "type": "rich_text",
            "block_id": "Xk1",
            "elements": [
                {"type": "rich_text_section", "elements": [
                    {"type": "text", "text": "Deploy ", "style": {"bold": true}},
                    {"type": "text", "text": "finished"},
                    {"type": "text", "text": " for "},
                    {"type": "link", "url": "https://example.com/app", "text": "the app", "style": {"italic": true}},
                    {"type": "text", "text": " ping "},
                    {"type": "user", "user_id": "U024BE7LH"},
                    {"type": "text", "text": " "},
                    {"type": "emoji", "name": "tada"},
                    {"type": "text", "text": "\nsecond line"}
                ]},
                {"type": "rich_text_list", "style": "bullet", "indent": 0, "elements": [
                    {"type": "rich_text_section", "elements": [{"type": "text", "text": "one"}]},
                    {"type": "rich_text_section", "elements": [{"type": "text", "text": "two", "style": {"code": true}}]}
                ]},
                {"type": "rich_text_preformatted", "elements": [
                    {"type": "text", "text": "cargo test\ncargo fmt"}
                ]},
                {"type": "rich_text_quote", "elements": [
                    {"type": "text", "text": "quoted words"}
                ]},
                {"type": "rich_text_section", "elements": [{"type": "text", "text": "\n"}]}
            ]
        }]);
        let got = from_blocks(&blocks).expect("blocks");
        assert_eq!(
            got,
            vec![
                Block::Paragraph(vec![
                    bold("Deploy "),
                    t("finished for "),
                    Inline::Link {
                        url: "https://example.com/app".into(),
                        label: Some("the app".into()),
                        style: style(false, true, false, false),
                    },
                    t(" ping "),
                    user("U024BE7LH"),
                    t(" "),
                    emoji("tada"),
                    Inline::LineBreak,
                    t("second line"),
                ]),
                Block::List {
                    ordered: false,
                    items: vec![vec![t("one")], vec![code("two")]],
                },
                Block::Code("cargo test\ncargo fmt".into()),
                Block::Quote(vec![t("quoted words")]),
            ]
        );
    }

    #[test]
    fn rich_text_ordered_list_and_inline_kinds() {
        let blocks = json!([{
            "type": "rich_text",
            "elements": [
                {"type": "rich_text_list", "style": "ordered", "elements": [
                    {"type": "rich_text_section", "elements": [{"type": "text", "text": "a"}]},
                    {"type": "rich_text_section", "elements": []}
                ]},
                {"type": "rich_text_section", "elements": [
                    {"type": "channel", "channel_id": "C1"},
                    {"type": "usergroup", "usergroup_id": "S1"},
                    {"type": "broadcast", "range": "here"},
                    {"type": "emoji", "name": "wave", "skin_tone": 4},
                    {"type": "emoji", "name": "ok", "skin_tone": 1},
                    {"type": "date", "timestamp": 1628, "fallback": "Aug 3"},
                    {"type": "color", "value": "#fff"},
                    {"type": "link", "url": "https://x.io"}
                ]}
            ]
        }]);
        assert_eq!(
            from_blocks(&blocks).unwrap(),
            vec![
                Block::List {
                    ordered: true,
                    items: vec![vec![t("a")]]
                },
                Block::Paragraph(vec![
                    Inline::Channel {
                        id: "C1".into(),
                        label: None
                    },
                    Inline::UserGroup {
                        id: "S1".into(),
                        label: None
                    },
                    Inline::Broadcast("here".into()),
                    emoji("wave::skin-tone-4"),
                    emoji("ok"),
                    t("Aug 3"),
                    link("https://x.io", None),
                ]),
            ]
        );
    }

    #[test]
    fn section_mrkdwn_and_fields() {
        let blocks = json!([
            {"type": "section", "text": {"type": "mrkdwn", "text": "*Hello* <@U1>"},
             "fields": [
                {"type": "mrkdwn", "text": "_left_"},
                {"type": "plain_text", "text": "right &amp; more"}
             ]},
            {"type": "divider"},
            {"type": "image", "image_url": "https://x/y.png", "alt_text": "y"}
        ]);
        assert_eq!(
            from_blocks(&blocks).unwrap(),
            vec![
                Block::Paragraph(vec![bold("Hello"), t(" "), user("U1")]),
                Block::Paragraph(vec![italic("left")]),
                Block::Paragraph(vec![t("right &amp; more")]),
            ]
        );
    }

    #[test]
    fn section_plain_text_and_header_and_context() {
        let blocks = json!([
            {"type": "header", "text": {"type": "plain_text", "text": "Release"}},
            {"type": "section", "text": {"type": "plain_text", "text": "line1\nline2"}},
            {"type": "context", "elements": [
                {"type": "mrkdwn", "text": "posted by <@U2>"},
                {"type": "image", "image_url": "https://x/a.png", "alt_text": "a"},
                {"type": "plain_text", "text": "today"}
            ]},
            {"type": "actions", "elements": []}
        ]);
        assert_eq!(
            from_blocks(&blocks).unwrap(),
            vec![
                Block::Paragraph(vec![bold("Release")]),
                Block::Paragraph(vec![t("line1"), Inline::LineBreak, t("line2")]),
                Block::Paragraph(vec![t("posted by "), user("U2")]),
                Block::Paragraph(vec![t("today")]),
            ]
        );
    }

    #[test]
    fn from_blocks_none_cases() {
        assert_eq!(from_blocks(&json!(null)), None);
        assert_eq!(from_blocks(&json!({"type": "section"})), None);
        assert_eq!(from_blocks(&json!([])), None);
        assert_eq!(
            from_blocks(&json!([{"type": "divider"}, {"type": "actions"}, 5, "x"])),
            None
        );
        assert_eq!(
            from_blocks(&json!([{"type": "rich_text", "elements": [
                {"type": "rich_text_section", "elements": []}
            ]}])),
            None
        );
        assert_eq!(
            from_blocks(&json!([{"type": "section", "text": {"type": "mrkdwn", "text": ""}}])),
            None
        );
    }

    #[test]
    fn from_blocks_tolerates_malformed_input() {
        let blocks = json!([
            {"type": "rich_text", "elements": "nope"},
            {"type": "rich_text", "elements": [
                {"type": "rich_text_section", "elements": [
                    {"type": "text", "text": 5},
                    {"type": "text", "text": "ok", "style": "bad"},
                    {"type": "user"},
                    {"type": "emoji", "name": "x", "skin_tone": "two"},
                    {"type": "mystery"}
                ]},
                {"type": "unknown_element"}
            ]}
        ]);
        assert_eq!(
            from_blocks(&blocks).unwrap(),
            vec![Block::Paragraph(vec![t("ok"), emoji("x")])]
        );
    }

    // --- plain_text ---

    #[test]
    fn plain_text_fallbacks() {
        let blocks = parse(
            "*hi* <@U1> in <#C1> <#C2|genel> <!here> <!subteam^S1|@ekip> :tada: <https://a.io> <https://a.io|site>",
        );
        assert_eq!(
            plain_text(&blocks, &no_names),
            "hi @user in #channel #genel @here @ekip :tada: https://a.io site"
        );
    }

    #[test]
    fn plain_text_uses_names_callback() {
        let blocks = parse("ping <@U1> and <@U2> in <#C1>");
        let names = |i: &Inline| match i {
            Inline::User { id } if id == "U1" => Some("@Mara".to_string()),
            Inline::Channel { .. } => Some("#dev".to_string()),
            _ => None,
        };
        assert_eq!(plain_text(&blocks, &names), "ping @Mara and @user in #dev");
    }

    #[test]
    fn plain_text_blocks_and_whitespace() {
        let blocks = parse("line one\nline  two\n> quoted\n- a\n- b\n```\nfn x() {}\n```");
        assert_eq!(
            plain_text(&blocks, &no_names),
            "line one line two quoted a b fn x() {}"
        );
        assert_eq!(plain_text(&[], &no_names), "");
    }

    #[test]
    fn plain_text_from_rich_text() {
        let blocks = from_blocks(&json!([{"type": "rich_text", "elements": [
            {"type": "rich_text_section", "elements": [
                {"type": "text", "text": "hey "},
                {"type": "user", "user_id": "U7"},
                {"type": "emoji", "name": "wave"}
            ]}
        ]}]))
        .unwrap();
        let names = |i: &Inline| matches!(i, Inline::User { .. }).then(|| "@Ada".to_string());
        assert_eq!(plain_text(&blocks, &names), "hey @Ada:wave:");
    }
}
