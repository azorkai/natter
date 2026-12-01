//! Client-side pacing for the Slack Web API.
//!
//! Slack limits each method per workspace per app in "tiers" (calls per minute) and answers
//! `429 Too Many Requests` with a `Retry-After` header when a client goes over. natter keeps a
//! sliding one-minute window per method so it rarely hits 429 at all, and honours `Retry-After`
//! exactly when it does. Everything here is pure (time is passed in) so it is unit tested.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Slack's published rate-limit tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// 1+ per minute
    T1,
    /// 20+ per minute
    T2,
    /// 50+ per minute
    T3,
    /// 100+ per minute
    T4,
    /// Roughly one per second (chat.postMessage per channel).
    Special,
}

impl Tier {
    pub fn per_minute(self) -> usize {
        match self {
            Tier::T1 => 1,
            Tier::T2 => 20,
            Tier::T3 => 50,
            Tier::T4 => 100,
            Tier::Special => 60,
        }
    }
}

/// The tier of each method natter calls (from the method reference pages on docs.slack.dev).
pub fn tier_of(method: &str) -> Tier {
    match method {
        "apps.connections.open" => Tier::T1,
        "users.list" | "conversations.list" | "search.messages" | "emoji.list"
        | "reactions.remove" | "team.info" => Tier::T2,
        "conversations.history"
        | "conversations.replies"
        | "conversations.info"
        | "conversations.mark"
        | "users.conversations"
        | "users.getPresence"
        | "chat.update"
        | "chat.delete"
        | "reactions.add"
        | "conversations.members" => Tier::T3,
        "users.info"
        | "users.profile.get"
        | "auth.test"
        | "files.getUploadURLExternal"
        | "files.completeUploadExternal"
        | "files.info" => Tier::T4,
        "chat.postMessage" => Tier::Special,
        _ => Tier::T3,
    }
}

const WINDOW: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub struct RateLimiter {
    calls: HashMap<String, VecDeque<Instant>>,
    blocked_until: HashMap<String, Instant>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// How long to wait before `method` may be called at `now`. Zero means go ahead.
    pub fn delay(&mut self, method: &str, now: Instant) -> Duration {
        let mut wait = Duration::ZERO;
        if let Some(until) = self.blocked_until.get(method) {
            if *until > now {
                wait = *until - now;
            } else {
                self.blocked_until.remove(method);
            }
        }
        let limit = tier_of(method).per_minute();
        if let Some(q) = self.calls.get_mut(method) {
            while q.front().is_some_and(|t| now.duration_since(*t) >= WINDOW) {
                q.pop_front();
            }
            if q.len() >= limit {
                if let Some(oldest) = q.front() {
                    wait = wait.max(WINDOW.saturating_sub(now.duration_since(*oldest)));
                }
            }
        }
        wait
    }

    /// Record that `method` was called at `now`.
    pub fn record(&mut self, method: &str, now: Instant) {
        self.calls
            .entry(method.to_string())
            .or_default()
            .push_back(now);
    }

    /// Slack said 429: nothing on `method` until `retry_after` has passed.
    pub fn block(&mut self, method: &str, now: Instant, retry_after: Duration) {
        let until = now + retry_after;
        let entry = self
            .blocked_until
            .entry(method.to_string())
            .or_insert(until);
        if *entry < until {
            *entry = until;
        }
    }
}

/// Parses a `Retry-After` header (seconds). Missing or odd values fall back to 30 s, capped at 10 min.
pub fn retry_after(header: Option<&str>) -> Duration {
    let secs = header
        .and_then(|h| h.trim().parse::<u64>().ok())
        .unwrap_or(30);
    Duration::from_secs(secs.clamp(1, 600))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_follow_the_docs() {
        assert_eq!(tier_of("conversations.history"), Tier::T3);
        assert_eq!(tier_of("users.list"), Tier::T2);
        assert_eq!(tier_of("apps.connections.open"), Tier::T1);
        assert_eq!(tier_of("users.info"), Tier::T4);
        assert_eq!(tier_of("chat.postMessage"), Tier::Special);
    }

    #[test]
    fn sliding_window_waits_for_the_oldest_call() {
        let mut rl = RateLimiter::new();
        let t0 = Instant::now();
        for i in 0..20 {
            let now = t0 + Duration::from_secs(i);
            assert_eq!(rl.delay("search.messages", now), Duration::ZERO, "call {i}");
            rl.record("search.messages", now);
        }
        // The 21st call within a minute (Tier 2) must wait until the first one leaves the window.
        let now = t0 + Duration::from_secs(20);
        assert_eq!(rl.delay("search.messages", now), Duration::from_secs(40));
        // Other methods are independent.
        assert_eq!(rl.delay("users.info", now), Duration::ZERO);
        // After the window has passed, it is free again.
        assert_eq!(
            rl.delay("search.messages", t0 + Duration::from_secs(60)),
            Duration::ZERO
        );
    }

    #[test]
    fn retry_after_blocks_the_method() {
        let mut rl = RateLimiter::new();
        let t0 = Instant::now();
        rl.block("conversations.history", t0, Duration::from_secs(12));
        assert_eq!(
            rl.delay("conversations.history", t0 + Duration::from_secs(2)),
            Duration::from_secs(10)
        );
        // A shorter later block never shortens an existing one.
        rl.block(
            "conversations.history",
            t0 + Duration::from_secs(2),
            Duration::from_secs(1),
        );
        assert_eq!(
            rl.delay("conversations.history", t0 + Duration::from_secs(4)),
            Duration::from_secs(8)
        );
        assert_eq!(
            rl.delay("conversations.history", t0 + Duration::from_secs(13)),
            Duration::ZERO
        );
    }

    #[test]
    fn retry_after_header_parsing() {
        assert_eq!(retry_after(Some("7")), Duration::from_secs(7));
        assert_eq!(retry_after(Some(" 0 ")), Duration::from_secs(1));
        assert_eq!(retry_after(Some("soon")), Duration::from_secs(30));
        assert_eq!(retry_after(None), Duration::from_secs(30));
        assert_eq!(retry_after(Some("99999")), Duration::from_secs(600));
    }
}
