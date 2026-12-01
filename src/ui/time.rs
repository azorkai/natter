//! Time formatting. The time zone and "now" can be fixed so screenshots and tests don't depend
//! on the machine they run on.

use chrono::{DateTime, Datelike, FixedOffset, Local, TimeZone, Timelike};

#[derive(Clone, Copy, Debug, Default)]
pub struct TimeFmt {
    /// `None` = the system's local time zone.
    pub offset_secs: Option<i32>,
    /// `None` = the real current time (epoch ms).
    pub now_ms: Option<i64>,
}

impl TimeFmt {
    pub fn fixed(offset_secs: i32, now_ms: i64) -> Self {
        Self {
            offset_secs: Some(offset_secs),
            now_ms: Some(now_ms),
        }
    }

    fn at(&self, ms: i64) -> DateTime<FixedOffset> {
        let utc = DateTime::from_timestamp_millis(ms).unwrap_or_default();
        match self.offset_secs.and_then(FixedOffset::east_opt) {
            Some(off) => utc.with_timezone(&off),
            None => {
                let local = utc.with_timezone(&Local);
                local.with_timezone(local.offset())
            }
        }
    }

    pub fn now_ms(&self) -> i64 {
        self.now_ms
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis())
    }

    pub fn day(&self, ms: i64) -> (i32, u32, u32) {
        let d = self.at(ms);
        (d.year(), d.month(), d.day())
    }

    /// `14:05`
    pub fn clock(&self, ms: i64) -> String {
        let d = self.at(ms);
        format!("{:02}:{:02}", d.hour(), d.minute())
    }

    /// "Today", "Yesterday", "Monday, November 30" or with the year when it isn't this year.
    pub fn day_label(&self, (y, m, d): (i32, u32, u32)) -> String {
        let today = self.day(self.now_ms());
        let off = self.at(self.now_ms()).offset().to_owned();
        let Some(date) = off.with_ymd_and_hms(y, m, d, 12, 0, 0).single() else {
            return format!("{y}-{m:02}-{d:02}");
        };
        let yesterday = self.day(self.now_ms() - 86_400_000);
        if (y, m, d) == today {
            "Today".into()
        } else if (y, m, d) == yesterday {
            "Yesterday".into()
        } else if y == today.0 {
            date.format("%A, %B %-d").to_string()
        } else {
            date.format("%B %-d, %Y").to_string()
        }
    }

    /// Short relative time for thread summaries: "5 min ago", "3 h ago", "Nov 28".
    pub fn ago(&self, ms: i64) -> String {
        let diff = (self.now_ms() - ms).max(0) / 1000;
        if diff < 60 {
            "just now".into()
        } else if diff < 3600 {
            format!("{} min ago", diff / 60)
        } else if diff < 86_400 {
            format!("{} h ago", diff / 3600)
        } else {
            self.at(ms).format("%b %-d").to_string()
        }
    }

    /// Full timestamp for tooltips.
    pub fn full(&self, ms: i64) -> String {
        self.at(ms).format("%A, %B %-d %Y at %H:%M").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_zone_formatting() {
        let base = 1_796_029_200_000; // 2026-11-30 09:00 UTC
        let t = TimeFmt::fixed(3600, base + 2 * 3_600_000);
        assert_eq!(t.clock(base), "10:00");
        assert_eq!(t.day_label(t.day(base)), "Today");
        assert_eq!(t.day_label(t.day(base - 86_400_000)), "Yesterday");
        assert_eq!(t.day_label((2026, 11, 2)), "Monday, November 2");
        assert_eq!(t.day_label((2025, 1, 5)), "January 5, 2025");
        assert_eq!(t.ago(base + 2 * 3_600_000 - 5 * 60_000), "5 min ago");
        assert_eq!(t.ago(base - 3 * 86_400_000), "Nov 27");
    }
}
