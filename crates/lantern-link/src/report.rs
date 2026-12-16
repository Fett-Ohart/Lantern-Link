// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! The short report the Link test app saves, for the tester to send back.
//! Plain words first, then the exact numbers. No names of people.

use crate::link_api::{BLOCK_US, LinkStats, LinkTotals};
use crate::net::NetKind;
use crate::test_sound::Sound;

#[derive(Debug, Clone, Default)]
pub struct TestReport {
    pub app_version: String,
    pub platform: String,
    /// When the test started, in UTC, like 2026-12-15 22:40.
    pub started: String,
    pub seconds: f64,
    /// Where the sound came from: the network kind of its address.
    pub from_kind: Option<NetKind>,
    pub stats: LinkStats,
    pub totals: LinkTotals,
    /// The test sound that arrived, and how many blocks matched it exactly.
    pub sound: Option<Sound>,
    pub exact: u64,
    /// Blocks that arrived but didn't match any test sound.
    pub wrong: u64,
    /// How the sound was played (speakers found or not).
    pub output: String,
    /// How fast the two clocks drift apart, in parts per million.
    pub drift_ppm: Option<f64>,
    /// The tester's own answers, if given.
    pub smooth: Option<bool>,
    pub obs: Option<bool>,
    /// How the test ended, in plain words ("the other PC ended it", ...).
    pub ended: String,
    /// True for a save made while the test was still running, in case the
    /// window gets closed before the end.
    pub partial: bool,
    /// How the link was locked, in plain words, like "locked with keys
    /// (Noise + SPAKE2)". Never holds a key or a code.
    pub lock: String,
}

fn pct(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 * 100.0 / whole as f64).min(100.0)
    }
}

/// "1 block", "2 blocks".
fn count(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn yes_no(a: Option<bool>) -> &'static str {
    match a {
        Some(true) => "yes",
        Some(false) => "no",
        None => "not answered",
    }
}

impl TestReport {
    /// One line: did it work? A save made while the test was still running
    /// says so first, since it only covers the test so far.
    pub fn verdict(&self) -> String {
        let s = &self.stats;
        let missing = pct(s.lost + s.late, s.received + s.lost);
        let main = if s.received == 0 && self.partial {
            "NOT FINISHED: no sound had arrived yet when this was saved.".to_string()
        } else if s.received == 0 {
            "DIDN'T WORK: no sound arrived (was \"Send the test sound\" turned on?).".to_string()
        } else if self.exact + self.wrong == 0 {
            "UNCLEAR: sound arrived, but none was played, so it couldn't be checked.".to_string()
        } else if self.wrong > 0 {
            "PROBLEM: some sound arrived changed (not exactly as sent).".to_string()
        } else if missing > 20.0 {
            format!("PROBLEM: much of the sound went missing ({missing:.0}%).")
        } else if missing > 2.0 || s.underruns as f64 > (self.seconds / 60.0).max(1.0) * 3.0 {
            "WORKED, WITH GAPS: sound arrived exactly, but some went missing or paused.".to_string()
        } else {
            "WORKED: sound arrived exactly as sent, with few or no gaps.".to_string()
        };
        let main = if self.partial && s.received > 0 {
            format!("SO FAR: {main}")
        } else {
            main
        };
        if self.smooth == Some(false) && main.starts_with("WORKED") {
            format!("{main} (But the tester said it didn't sound smooth.)")
        } else {
            main
        }
    }

    pub fn text(&self) -> String {
        let s = &self.stats;
        let minutes = self.seconds / 60.0;
        let mut t = String::new();
        t.push_str("Lantern Link test report\n========================\n\n");
        if self.partial {
            t.push_str("THE TEST WAS STILL RUNNING when this was saved (the window may have been closed early).\n\n");
        }
        t.push_str(&format!("{}\n\n", self.verdict()));
        if !self.ended.is_empty() && !self.partial {
            t.push_str(&format!("How it ended: {}\n\n", self.ended));
        }
        let checked = self.exact + self.wrong;
        t.push_str(&format!(
            "The test ran for {:.1} minutes. {} of {} sound blocks played matched a test sound exactly{}.\n",
            minutes,
            self.exact,
            checked,
            self.sound.map(|x| format!(" (mostly {})", x.label())).unwrap_or_default()
        ));
        t.push_str(&format!(
            "{} never arrived ({:.2}%) and {}. The sound paused {} to wait for more.\n",
            count(s.lost, "block", "blocks"),
            pct(s.lost, s.received + s.lost),
            count(
                s.late,
                "came too late or was dropped",
                "came too late or were dropped"
            ),
            count(s.underruns, "time", "times")
        ));
        t.push_str(&format!(
            "Delay from sending to handing the sound to the speakers: {:.0} ms on average, {:.0} ms at worst (the speakers add a little more). A message took {:.0} ms to go there and back.\n",
            s.delay_ms_avg, s.delay_ms_max, s.round_trip_ms
        ));
        t.push_str(&format!(
            "The test app held back about {:.0} ms of sound at the end, to cover an uneven connection (it grows and shrinks by itself).\n",
            s.buffer_ms
        ));
        match self.from_kind {
            Some(k) if k.over_internet() => t.push_str(
                "\nThis test went over the internet between two homes, so the delay is higher than it will be at home with both PCs on one network. Don't judge the home delay from this number.\n",
            ),
            Some(NetKind::Home) => t.push_str("\nThis test ran on one home network.\n"),
            _ => {}
        }
        if let Some(d) = self.drift_ppm {
            t.push_str(&format!(
                "The two PCs' clocks drift apart by about {:.1} parts per million ({:.1} ms per minute). {} skipped on purpose to keep the delay short.\n",
                d.abs(),
                d.abs() * 60.0 / 1000.0,
                count(s.trimmed, "block was", "blocks were")
            ));
        }
        if !self.lock.is_empty() {
            t.push_str(&format!("\nLock: {}\n", self.lock));
        }
        t.push_str(&format!("\nSound output: {}\n", self.output));
        if !self.partial {
            t.push_str(&format!(
                "Did it sound smooth to the tester? {}\n",
                yes_no(self.smooth)
            ));
            t.push_str(&format!("Did OBS show the sound? {}\n", yes_no(self.obs)));
        }
        t.push_str("\nExact numbers (for the developers)\n----------------------------------\n");
        let rows: Vec<(&str, String)> = vec![
            ("app", self.app_version.clone()),
            ("platform", self.platform.clone()),
            (
                "lock",
                if self.lock.is_empty() {
                    "unknown".into()
                } else {
                    self.lock.clone()
                },
            ),
            ("started_utc", self.started.clone()),
            ("seconds", format!("{:.1}", self.seconds)),
            (
                "finished",
                if self.partial {
                    "no (saved while running)".into()
                } else {
                    "yes".to_string()
                },
            ),
            (
                "network",
                self.from_kind
                    .map(|k| k.label().to_string())
                    .unwrap_or_else(|| "unknown".into()),
            ),
            (
                "sound",
                self.sound
                    .map(|x| x.key().to_string())
                    .unwrap_or_else(|| "none".into()),
            ),
            ("block_ms", format!("{}", BLOCK_US as f64 / 1000.0)),
            ("received", s.received.to_string()),
            ("played", s.played.to_string()),
            ("exact", self.exact.to_string()),
            ("wrong", self.wrong.to_string()),
            ("lost", s.lost.to_string()),
            ("late", s.late.to_string()),
            ("duplicates", s.duplicates.to_string()),
            ("underruns", s.underruns.to_string()),
            ("trimmed", s.trimmed.to_string()),
            ("delay_ms_avg", format!("{:.2}", s.delay_ms_avg)),
            ("delay_ms_max", format!("{:.2}", s.delay_ms_max)),
            ("round_trip_ms", format!("{:.2}", s.round_trip_ms)),
            ("buffer_ms", format!("{:.0}", s.buffer_ms)),
            (
                "drift_ppm",
                self.drift_ppm
                    .map(|d| format!("{d:.1}"))
                    .unwrap_or_else(|| "not measured (run 11+ minutes)".into()),
            ),
            ("refused_packets", self.totals.refused.to_string()),
            ("outside_packets", self.totals.outside.to_string()),
            ("junk_packets", self.totals.malformed.to_string()),
            (
                "other_version_packets",
                self.totals.other_version.to_string(),
            ),
        ];
        for (k, v) in rows {
            t.push_str(&format!("{k}: {v}\n"));
        }
        t
    }
}

/// A UTC date and time like 2026-12-15 22:40, from seconds since 1970.
pub fn utc_text(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days (Howard Hinnant's method).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(utc_text(0), "1970-01-01 00:00");
        assert_eq!(utc_text(1_797_374_400), "2026-12-15 22:40");
        assert_eq!(utc_text(951_782_400), "2000-02-29 00:00");
    }

    #[test]
    fn report_reads_plainly() {
        let mut r = TestReport {
            seconds: 600.0,
            from_kind: Some(NetKind::Outside),
            sound: Some(Sound::Music),
            exact: 119_000,
            ..Default::default()
        };
        r.stats.received = 119_000;
        r.stats.played = 119_000;
        r.stats.lost = 12;
        r.stats.delay_ms_avg = 48.0;
        assert!(r.verdict().starts_with("WORKED:"), "{}", r.verdict());
        let t = r.text();
        assert!(t.contains("higher than it will be at home"), "{t}");
        assert!(
            t.contains("matched a test sound exactly (mostly Music)"),
            "{t}"
        );
        assert!(t.contains("12 blocks never arrived"), "{t}");
        assert!(t.contains("paused 0 times"), "{t}");
        r.stats.underruns = 1;
        assert!(r.text().contains("paused 1 time to"), "{}", r.text());
        assert!(
            r.text().contains("and 0 came too late or were dropped."),
            "{}",
            r.text()
        );
        r.stats.late = 1;
        assert!(
            r.text().contains("and 1 came too late or was dropped."),
            "{}",
            r.text()
        );
        r.stats.late = 0;
        r.smooth = Some(false);
        assert!(r.verdict().contains("didn't sound smooth"));
        r.smooth = None;
        r.stats.lost = 40_000;
        assert!(r.verdict().starts_with("PROBLEM: much"), "{}", r.verdict());
        r.stats.lost = 12;
        assert!(t.contains("lost: 12"));
        r.wrong = 1;
        assert!(r.verdict().starts_with("PROBLEM"));
        r.wrong = 0;
        r.exact = 0;
        assert!(
            r.verdict().starts_with("UNCLEAR"),
            "arrived but nothing checked"
        );
        r.stats.received = 0;
        assert!(r.verdict().starts_with("DIDN'T"));
        r.partial = true;
        assert!(
            r.verdict().starts_with("NOT FINISHED"),
            "a save before any sound isn't a failure"
        );
        r.stats.received = 10;
        r.stats.lost = 0;
        r.exact = 10;
        assert!(r.verdict().starts_with("SO FAR: WORKED"), "{}", r.verdict());
        r.ended = "still running".into();
        assert!(!r.text().contains("How it ended"));
        assert!(r.text().contains("STILL RUNNING"));
        assert!(!r.text().contains("Did it sound smooth"));
    }
}
