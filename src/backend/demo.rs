//! A made-up workspace for screenshots, UI tests and `natter --demo`. Every person, company
//! and message here is fictional; nothing touches the network.

use std::collections::HashMap;

use crate::images::Decoded;
use crate::model::{Conversation, Message, User, WorkspaceInfo};
use crate::slack::types;

/// 2026-11-30 09:00:00 UTC.
pub const BASE: i64 = 1_796_029_200;

pub const TEAM: &str = "T0DEMO0001";
pub const ME: &str = "U0DEMOROBN";

pub fn info() -> WorkspaceInfo {
    WorkspaceInfo {
        team_id: TEAM.into(),
        team_name: "Lanternworks".into(),
        user_id: ME.into(),
        user_name: "robin".into(),
        url: "https://lanternworks.example/".into(),
    }
}

pub fn second_info() -> WorkspaceInfo {
    WorkspaceInfo {
        team_id: "T0DEMO0002".into(),
        team_name: "Open Source Guild".into(),
        user_id: "U0DEMOGLD1".into(),
        user_name: "robin".into(),
        url: "https://osguild.example/".into(),
    }
}

const PEOPLE: &[(&str, &str, &str, &str, &str, &str)] = &[
    // id, handle, real name, title, status emoji, status text
    (
        ME,
        "robin",
        "Robin Hale",
        "Product engineer",
        ":house_with_garden:",
        "Working from home",
    ),
    (
        "U0DEMOMARA",
        "mara",
        "Mara Velez",
        "Design lead",
        ":art:",
        "Polishing the launch page",
    ),
    ("U0DEMOJUNP", "jun", "Jun Park", "Backend engineer", "", ""),
    (
        "U0DEMOTOMS",
        "tomas",
        "Tomás Okoro",
        "Engineering manager",
        ":airplane:",
        "Travelling until Wednesday",
    ),
    (
        "U0DEMOELIF",
        "elif",
        "Elif Aydın",
        "Support",
        ":headphones:",
        "On the support rota",
    ),
    ("U0DEMOSAMR", "sam", "Sam Rivera", "Marketing", "", ""),
];

pub fn users() -> Vec<User> {
    PEOPLE
        .iter()
        .map(|(id, name, real, title, emoji, status)| {
            let mut u = User::from_slack(&types::User {
                id: id.to_string(),
                name: name.to_string(),
                real_name: real.to_string(),
                tz_label: "Central European Time".into(),
                ..Default::default()
            });
            u.title = title.to_string();
            u.status_emoji = emoji.to_string();
            u.status_text = status.to_string();
            u.tz_label = "Central European Time".into();
            u.presence = Some(!matches!(*name, "tomas" | "sam"));
            u
        })
        .collect()
}

pub fn mara() -> &'static str {
    "U0DEMOMARA"
}

fn conv(json: serde_json::Value) -> Conversation {
    Conversation::from_slack(&serde_json::from_value(json).unwrap_or_default())
}

pub const LAUNCH: &str = "C0DEMOLNCH";
pub const DM_MARA: &str = "D0DEMOMARA";

pub fn conversations() -> Vec<Conversation> {
    let mut list = vec![
        conv(
            serde_json::json!({"id": "C0DEMOGNRL", "name": "general", "is_channel": true, "is_general": true, "num_members": 42,
            "topic": {"value": "Company-wide announcements"}}),
        ),
        conv(
            serde_json::json!({"id": LAUNCH, "name": "launch-plan", "is_channel": true, "num_members": 9,
            "topic": {"value": "v2 launch on Dec 9 · checklist pinned"}}),
        ),
        conv(
            serde_json::json!({"id": "C0DEMODSGN", "name": "design", "is_channel": true, "num_members": 12}),
        ),
        conv(
            serde_json::json!({"id": "C0DEMOENGR", "name": "engineering", "is_channel": true, "num_members": 18}),
        ),
        conv(
            serde_json::json!({"id": "C0DEMORAND", "name": "random", "is_channel": true, "num_members": 40}),
        ),
        conv(
            serde_json::json!({"id": "G0DEMOOPS1", "name": "ops-alerts", "is_channel": true, "is_private": true, "num_members": 5}),
        ),
        conv(serde_json::json!({"id": DM_MARA, "is_im": true, "user": "U0DEMOMARA"})),
        conv(serde_json::json!({"id": "D0DEMOJUNP", "is_im": true, "user": "U0DEMOJUNP"})),
        conv(serde_json::json!({"id": "D0DEMOELIF", "is_im": true, "user": "U0DEMOELIF"})),
        conv(
            serde_json::json!({"id": "G0DEMOMPIM", "name": "mpdm-robin--mara--jun-1", "is_mpim": true}),
        ),
    ];
    let latest = |id: &str, mins: i64| (id.to_string(), format!("{}.000100", BASE + mins * 60));
    let recency: HashMap<String, String> = [
        latest(DM_MARA, 95),
        latest("D0DEMOJUNP", 50),
        latest("G0DEMOMPIM", 20),
        latest("D0DEMOELIF", -600),
    ]
    .into_iter()
    .collect();
    for c in &mut list {
        if let Some(l) = recency.get(&c.id) {
            c.latest = l.clone();
        }
        match c.id.as_str() {
            "C0DEMOENGR" => c.unread = 4,
            "C0DEMODSGN" => {
                c.unread = 2;
                c.mentions = 1;
            }
            "D0DEMOJUNP" => {
                c.unread = 1;
                c.mentions = 1;
            }
            _ => {}
        }
    }
    list
}

pub fn starred() -> Vec<&'static str> {
    vec![LAUNCH]
}

pub fn emoji() -> HashMap<String, String> {
    let mut m = HashMap::new();
    m.insert("lantern".to_string(), "demo://emoji/lantern".to_string());
    m.insert("shipit".to_string(), "demo://emoji/shipit".to_string());
    m.insert("ship_it".to_string(), "alias:shipit".to_string());
    m
}

fn ts(mins: i64, n: u32) -> String {
    format!("{}.{:06}", BASE + mins * 60, n)
}

fn message(json: serde_json::Value) -> Message {
    Message::from_slack(&serde_json::from_value(json).unwrap_or_default())
}

pub const THREAD_TS: &str = "1796032800.000300";

/// Newest first, like `conversations.history`.
pub fn history(channel: &str) -> Vec<Message> {
    let mut list = match channel {
        LAUNCH => vec![
            message(
                serde_json::json!({"type": "message", "user": "U0DEMOTOMS", "ts": ts(-1380, 1),
                "text": "Reminder: the v2 launch is *December 9*. Please keep this channel for launch work only :pray:"}),
            ),
            message(
                serde_json::json!({"type": "message", "user": "U0DEMOMARA", "ts": ts(-1370, 1),
                "text": "Noted. Final hero artwork lands tomorrow morning.",
                "reactions": [{"name": "+1", "count": 3, "users": ["U0DEMOTOMS", "U0DEMOJUNP", ME]}]}),
            ),
            message(
                serde_json::json!({"type": "message", "user": "U0DEMOJUNP", "ts": ts(20, 1),
                "text": "Morning! Status of the *release checklist*:\n• API freeze: _done_\n• Migration dry run: done, took `4m 12s`\n• Load test: running now"}),
            ),
            message(
                serde_json::json!({"type": "message", "user": "U0DEMOJUNP", "ts": ts(21, 1),
                "text": "Command if anyone wants to repeat it:\n```cargo run --release -p loadgen -- --users 5000 --ramp 60s```"}),
            ),
            message(
                serde_json::json!({"type": "message", "user": "U0DEMOMARA", "ts": THREAD_TS,
                "text": "Here is the final launch banner :lantern: Feedback welcome before I export the social sizes. <@U0DEMOSAMR> can you check the copy?",
                "thread_ts": THREAD_TS, "reply_count": 3, "reply_users": ["U0DEMOSAMR", ME], "latest_reply": ts(72, 1),
                "files": [{"id": "F0DEMO0001", "name": "launch-banner.png", "title": "launch-banner.png", "mimetype": "image/png",
                    "size": 248_000, "url_private": "demo://files/banner", "thumb_480": "demo://files/banner", "original_w": 960, "original_h": 400}],
                "reactions": [{"name": "fire", "count": 4, "users": ["U0DEMOJUNP", "U0DEMOTOMS", "U0DEMOELIF", "U0DEMOSAMR"]},
                              {"name": "lantern", "count": 2, "users": [ME, "U0DEMOJUNP"]}]}),
            ),
            message(
                serde_json::json!({"type": "message", "subtype": "bot_message", "bot_id": "B0DEMODPLY", "ts": ts(85, 1),
                "bot_profile": {"name": "Deploybot"},
                "text": ":white_check_mark: `staging` deployed <https://example.com/builds/1841|build #1841> in 3m 05s"}),
            ),
            message(
                serde_json::json!({"type": "message", "user": ME, "ts": ts(92, 1),
                "text": "Load test passed: p95 *182 ms* at 5k users. Writing it up in <#C0DEMOENGR>.",
                "edited": {"user": ME, "ts": ts(93, 1)},
                "reactions": [{"name": "tada", "count": 5, "users": ["U0DEMOJUNP", "U0DEMOTOMS", "U0DEMOMARA", "U0DEMOELIF", "U0DEMOSAMR"]},
                              {"name": "shipit", "count": 1, "users": ["U0DEMOTOMS"]}]}),
            ),
            message(
                serde_json::json!({"type": "message", "user": "U0DEMOELIF", "ts": ts(97, 1),
                "text": "> Load test passed\nSupport macros for the new billing page are ready too. Doc: <https://example.com/docs/billing-faq|Billing FAQ draft>",
                "files": [{"id": "F0DEMO0002", "name": "billing-faq.pdf", "title": "Billing FAQ draft.pdf", "mimetype": "application/pdf",
                    "size": 1_340_000, "url_private": "demo://files/faq.pdf"}]}),
            ),
            message(
                serde_json::json!({"type": "message", "user": "U0DEMOTOMS", "ts": ts(101, 1),
                "text": "Great work everyone. ~Thursday~ *Friday* go/no-go, 15:00 :calendar:"}),
            ),
        ],
        DM_MARA => vec![
            message(
                serde_json::json!({"type": "message", "user": "U0DEMOMARA", "ts": ts(90, 1), "text": "Do you have five minutes for the onboarding flow?"}),
            ),
            message(
                serde_json::json!({"type": "message", "user": ME, "ts": ts(93, 1), "text": "Sure, after standup :coffee:"}),
            ),
            message(
                serde_json::json!({"type": "message", "user": "U0DEMOMARA", "ts": ts(95, 1), "text": "Perfect, thanks!"}),
            ),
        ],
        _ => vec![message(
            serde_json::json!({"type": "message", "user": "U0DEMOJUNP", "ts": ts(10, 1), "text": "Nothing to see here yet."}),
        )],
    };
    list.reverse();
    list
}

/// Parent first, like `conversations.replies`.
pub fn thread() -> Vec<Message> {
    let parent = history(LAUNCH)
        .into_iter()
        .find(|m| m.ts == THREAD_TS)
        .unwrap_or_else(|| message(serde_json::json!({"ts": THREAD_TS})));
    vec![
        parent,
        message(
            serde_json::json!({"type": "message", "user": "U0DEMOSAMR", "ts": ts(65, 1), "thread_ts": THREAD_TS,
            "text": "Copy looks good! One nit: \"natively fast\" → *\"fast, natively\"*?"}),
        ),
        message(
            serde_json::json!({"type": "message", "user": "U0DEMOMARA", "ts": ts(68, 1), "thread_ts": THREAD_TS,
            "text": "Ha, fair. Changed :ok_hand:"}),
        ),
        message(
            serde_json::json!({"type": "message", "user": ME, "ts": ts(72, 1), "thread_ts": THREAD_TS,
            "text": "Looks great. Can we get a dark variant for the docs site as well?",
            "reactions": [{"name": "eyes", "count": 1, "users": ["U0DEMOMARA"]}]}),
        ),
    ]
}

/// The demo answers every query with the same few hits.
pub fn search(_query: &str) -> crate::model::SearchHits {
    let hits = [
        (
            "C0DEMOENGR",
            "engineering",
            "U0DEMOJUNP",
            -2900,
            "The *load test* harness now supports ramp-up profiles.",
        ),
        (
            LAUNCH,
            "launch-plan",
            ME,
            92,
            "Load test passed: p95 *182 ms* at 5k users.",
        ),
        (
            LAUNCH,
            "launch-plan",
            "U0DEMOJUNP",
            20,
            "Status of the release checklist: … Load test: running now",
        ),
        (
            "C0DEMORAND",
            "random",
            "U0DEMOSAMR",
            -9000,
            "Who wants to *test* the new coffee machine? :coffee:",
        ),
    ];
    let matches: Vec<Message> = hits
        .iter()
        .map(|(cid, cname, user, mins, text)| {
            message(serde_json::json!({"type": "message", "user": user, "ts": ts(*mins, 7), "text": text,
                "channel": {"id": cid, "name": cname}, "permalink": "https://lanternworks.example/archives/x"}))
        })
        .collect();
    crate::model::SearchHits {
        total: matches.len() as u32,
        page: 1,
        pages: 1,
        matches,
    }
}

/// Procedural images for `demo://` URLs.
pub fn image(url: &str) -> Option<Decoded> {
    match url {
        "demo://files/banner" => Some(banner(960, 400)),
        "demo://emoji/lantern" => Some(lantern(64)),
        "demo://emoji/shipit" => Some(shipit(64)),
        _ => None,
    }
}

fn put(px: &mut [u8], w: usize, x: usize, y: usize, c: [u8; 4]) {
    let i = (y * w + x) * 4;
    if i + 3 < px.len() {
        px[i..i + 4].copy_from_slice(&c);
    }
}

fn banner(w: usize, h: usize) -> Decoded {
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            // A warm dusk gradient with soft "lantern" glows.
            let t = y as f32 / h as f32;
            let mut r = 24.0 + 40.0 * t;
            let mut g = 28.0 + 22.0 * t;
            let mut b = 56.0 - 20.0 * t;
            for (cx, cy, rad) in [
                (230.0, 170.0, 120.0),
                (520.0, 230.0, 90.0),
                (760.0, 140.0, 140.0),
            ] {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                let glow = (1.0 - d / rad).max(0.0).powf(1.6);
                r += 230.0 * glow;
                g += 150.0 * glow;
                b += 60.0 * glow;
            }
            // Horizon line.
            if (y as f32) > h as f32 * 0.78 {
                r *= 0.55;
                g *= 0.55;
                b *= 0.6;
            }
            put(
                &mut px,
                w,
                x,
                y,
                [
                    r.min(255.0) as u8,
                    g.min(255.0) as u8,
                    b.min(255.0) as u8,
                    255,
                ],
            );
        }
    }
    Decoded {
        width: w,
        height: h,
        rgba: px,
    }
}

fn lantern(s: usize) -> Decoded {
    let mut px = vec![0u8; s * s * 4];
    let c = s as f32 / 2.0;
    for y in 0..s {
        for x in 0..s {
            let dx = (x as f32 - c) / (s as f32 * 0.32);
            let dy = (y as f32 - c - 4.0) / (s as f32 * 0.40);
            if dx * dx + dy * dy <= 1.0 {
                let glow = 1.0 - (dx * dx + dy * dy);
                put(
                    &mut px,
                    s,
                    x,
                    y,
                    [
                        255,
                        (150.0 + 90.0 * glow) as u8,
                        (40.0 + 80.0 * glow) as u8,
                        255,
                    ],
                );
            } else if (y as f32) < c - s as f32 * 0.36 && (x as f32 - c).abs() < s as f32 * 0.14 {
                put(&mut px, s, x, y, [70, 60, 60, 255]);
            }
        }
    }
    Decoded {
        width: s,
        height: s,
        rgba: px,
    }
}

fn shipit(s: usize) -> Decoded {
    let mut px = vec![0u8; s * s * 4];
    for y in 0..s {
        for x in 0..s {
            let fy = y as f32 / s as f32;
            let fx = x as f32 / s as f32;
            // Hull
            if fy > 0.62 && fy < 0.8 && fx > 0.12 + (fy - 0.62) && fx < 0.88 - (fy - 0.62) {
                put(&mut px, s, x, y, [40, 90, 160, 255]);
            }
            // Sail
            if fy > 0.15 && fy < 0.6 && fx > 0.5 && fx < 0.5 + (fy - 0.15) * 0.8 {
                put(&mut px, s, x, y, [235, 235, 240, 255]);
            }
            // Mast
            if fy > 0.1 && fy < 0.65 && (fx - 0.48).abs() < 0.025 {
                put(&mut px, s, x, y, [90, 70, 50, 255]);
            }
        }
    }
    Decoded {
        width: s,
        height: s,
        rgba: px,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_data_is_consistent() {
        assert_eq!(history(LAUNCH).len(), 9);
        assert_eq!(thread().len(), 4);
        assert!(thread()[0].reply_count == 3);
        assert!(image("demo://files/banner").is_some());
        assert!(image("demo://nope").is_none());
        assert!(!search("load test").matches.is_empty());
        let ids: Vec<String> = conversations().iter().map(|c| c.id.clone()).collect();
        assert!(ids.contains(&LAUNCH.to_string()));
    }
}
