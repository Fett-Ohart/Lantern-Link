// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! How big a picture and how many a second the connection and this PC can
//! carry right now.

/// The most the person asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wish {
    pub max: (usize, usize),
    pub fps: u32,
    /// Text and desktops: keep the size as long as possible and show fewer
    /// pictures a second instead. Games and films: the other way round.
    pub sharp: bool,
}

/// What to send now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub max: (usize, usize),
    pub fps: u32,
}

/// The steps down from a wish, best first.
fn steps(w: Wish) -> Vec<Plan> {
    const HEIGHTS: [usize; 7] = [2160, 1440, 1080, 720, 540, 360, 240];
    const RATES: [u32; 5] = [60, 30, 20, 10, 5];
    let mut sizes = vec![w.max];
    sizes.extend(
        HEIGHTS
            .iter()
            .filter(|h| **h < w.max.1)
            .map(|h| (w.max.0 * h / w.max.1.max(1), *h)),
    );
    let mut rates = vec![w.fps];
    rates.extend(RATES.iter().filter(|r| **r < w.fps));
    let floor = if w.sharp { 5 } else { 30 };
    rates.retain(|r| *r >= floor || *r == w.fps);
    let mut out = vec![Plan {
        max: sizes[0],
        fps: rates[0],
    }];
    let (mut s, mut r) = (0, 0);
    while s + 1 < sizes.len() || r + 1 < rates.len() {
        // Sharp: fewer pictures first. Smooth: smaller first, down to 720
        // rows, then half the pictures, then smaller again.
        let slower = r + 1 < rates.len()
            && (s + 1 >= sizes.len()
                || if w.sharp {
                    rates[r + 1] >= 10 || s + 2 >= sizes.len()
                } else {
                    sizes[s].1 <= 720
                });
        if slower {
            r += 1
        } else {
            s += 1
        }
        out.push(Plan {
            max: sizes[s],
            fps: rates[r],
        });
    }
    out
}

/// Bits a second a picture that size needs to look good live in VP9.
fn needs(p: Plan, sharp: bool) -> f64 {
    let bits = if sharp { 0.045 } else { 0.055 };
    (p.max.0 * p.max.1) as f64 * p.fps as f64 * bits
}

/// The top speed worth using for a wish, in bits a second.
pub fn most_bps(w: Wish) -> u32 {
    (needs(
        Plan {
            max: w.max,
            fps: w.fps,
        },
        w.sharp,
    ) * 3.5)
        .clamp(3e6, 80e6) as u32
}

/// There has to be room for this long before it goes up. After a size that
/// didn't last, which is when it went down again this soon, it takes longer,
/// at most this long, until one lasts.
const WAIT_US: u64 = 3_000_000;
const WAIT_MOST_US: u64 = 12_000_000;
const LASTED_US: u64 = 8_000_000;

/// A size that was too much is tried again after this long. When that goes
/// wrong too, twice as long, up to this: a PC that was busy for a while must
/// not leave the picture small long after.
const BUSY_US: u64 = 10_000_000;
const BUSY_MOST_US: u64 = 120_000_000;
const AGAIN_US: u64 = 60_000_000;

/// Picks the plan, and only changes it when it's clearly worth it: every
/// change of size starts with a key frame.
pub struct Planner {
    wish: Wish,
    steps: Vec<Plan>,
    at: usize,
    /// The highest step this PC keeps up with, and when to try better.
    busy: usize,
    busy_until: u64,
    /// How long it's left alone: longer each time it fails again.
    busy_for: u64,
    slow: u32,
    good_since: u64,
    /// When it last went up, and how long there has to be room first: longer
    /// each time that didn't last.
    went_up: u64,
    wait: u64,
    /// When the other PC may be listened to again.
    told: u64,
}

impl Planner {
    pub fn new(wish: Wish, bps: u32) -> Planner {
        let steps = steps(wish);
        let at = steps
            .iter()
            .position(|p| needs(*p, wish.sharp) <= bps as f64)
            .unwrap_or(steps.len() - 1);
        Planner {
            wish,
            steps,
            at,
            busy: 0,
            busy_until: 0,
            busy_for: BUSY_US,
            slow: 0,
            good_since: 0,
            went_up: 0,
            wait: WAIT_US,
            told: 0,
        }
    }

    pub fn plan(&self) -> Plan {
        self.steps[self.at]
    }

    /// Down from what was asked for right now.
    pub fn reduced(&self) -> bool {
        self.at > 0
    }

    fn too_much(&mut self, now: u64) -> bool {
        self.slow = 0;
        if self.at + 1 >= self.steps.len() {
            return false;
        }
        self.at += 1;
        self.busy = self.at;
        if now >= self.busy_until {
            // Not still the same bad spell. Soon after the last one, trying
            // again was what went wrong.
            let again = self.busy_until != 0 && now - self.busy_until < AGAIN_US;
            self.busy_for = if again {
                (self.busy_for * 2).min(BUSY_MOST_US)
            } else {
                BUSY_US
            };
        }
        self.busy_until = now + self.busy_for;
        self.good_since = 0;
        true
    }

    /// The other PC says it can't unpack this much. Asked with every
    /// picture; it gets a few seconds to catch up after each step.
    pub fn watcher_slow(&mut self, now: u64) -> bool {
        if now < self.told {
            return false;
        }
        self.told = now + 3_000_000;
        self.too_much(now)
    }

    /// Look again, at `now` (µs), with the speed the connection carries and
    /// how long the last picture took to make (µs, everything together).
    /// True when the plan changed.
    pub fn look(&mut self, now: u64, bps: u32, took_us: u64) -> bool {
        // This PC can't keep up: a second of pictures that took too long.
        let time = 1_000_000 / self.plan().fps.max(1) as u64;
        if took_us > time * 9 / 10 {
            self.slow += 1;
        } else {
            self.slow = self.slow.saturating_sub(2);
        }
        if self.slow > self.plan().fps && self.too_much(now) {
            return true;
        }
        if now >= self.busy_until {
            self.busy = 0;
        }
        let need = |i: usize| needs(self.steps[i], self.wish.sharp);
        // Down when even a rough picture doesn't fit any more.
        if self.at + 1 < self.steps.len() && (bps as f64) < need(self.at) * 0.55 {
            while self.at + 1 < self.steps.len() && (bps as f64) < need(self.at) * 0.8 {
                self.at += 1;
            }
            self.good_since = 0;
            if self.went_up != 0 {
                self.wait = if now - self.went_up < LASTED_US {
                    (self.wait * 3).min(WAIT_MOST_US)
                } else {
                    WAIT_US
                };
                self.went_up = 0;
            }
            return true;
        }
        // The size it went up to lasted: no reason to wait longer next time.
        if self.went_up != 0 && now - self.went_up > LASTED_US {
            (self.went_up, self.wait) = (0, WAIT_US);
        }
        // Up again once there has been room for a while.
        if self.at > self.busy && bps as f64 > need(self.at - 1) * 1.1 {
            if self.good_since == 0 {
                self.good_since = now.max(1);
            } else if now - self.good_since > self.wait {
                self.at -= 1;
                self.went_up = now;
                self.good_since = 0;
                return true;
            }
        } else {
            self.good_since = 0;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Wish = Wish {
        max: (1920, 1080),
        fps: 60,
        sharp: false,
    };

    #[test]
    fn steps_go_down_to_something_tiny() {
        for w in [
            HD,
            Wish { sharp: true, ..HD },
            Wish {
                max: (3840, 2160),
                fps: 30,
                sharp: false,
            },
            Wish {
                max: (640, 200),
                fps: 5,
                sharp: false,
            },
        ] {
            let s = steps(w);
            assert_eq!(
                s[0],
                Plan {
                    max: w.max,
                    fps: w.fps
                }
            );
            for p in s.windows(2) {
                assert!(needs(p[1], w.sharp) < needs(p[0], w.sharp), "{w:?} {p:?}");
            }
            assert!(
                needs(*s.last().unwrap(), w.sharp) < 300_000.0 || w.max.1 <= 240,
                "{w:?} {:?}",
                s.last()
            );
        }
        assert_eq!(steps(HD)[1].max.1, 720, "games get smaller first");
        assert_eq!(
            steps(Wish { sharp: true, ..HD })[1],
            Plan {
                max: (1920, 1080),
                fps: 30
            },
            "text gets slower first"
        );
    }

    #[test]
    fn it_follows_the_connection_without_flapping() {
        let mut p = Planner::new(HD, 12_000_000);
        assert_eq!(p.plan().max.1, 1080);
        let mut changes = 0;
        let mut now = 0;
        // Wobbling around the edge isn't a reason to change.
        for i in 0..3000u64 {
            now += 16_000;
            changes += p.look(now, if i % 100 < 50 { 5_000_000 } else { 7_000_000 }, 5000) as u32;
        }
        assert!(changes <= 1, "{changes}");
        for _ in 0..500 {
            now += 16_000;
            p.look(now, 900_000, 5000);
        }
        let low = p.plan();
        assert!(low.max.1 <= 540, "{low:?}");
        for _ in 0..3000 {
            now += 16_000;
            p.look(now, 20_000_000, 5000);
        }
        assert_eq!(p.plan().max.1, 1080);
        assert_eq!(p.plan().fps, 60);
    }

    #[test]
    fn many_bad_moments_dont_keep_it_small() {
        let mut p = Planner::new(HD, 20_000_000);
        let mut now = 1;
        let mut look = |p: &mut Planner, ms: u64, bps| {
            for _ in 0..ms / 16 {
                now += 16_000;
                p.look(now, bps, 5000);
            }
        };
        for _ in 0..10 {
            look(&mut p, 2000, 900_000);
            look(&mut p, 5000, 20_000_000);
        }
        // The first step up takes longer by now, the others don't.
        look(&mut p, 45_000, 20_000_000);
        assert_eq!((p.plan().max.1, p.plan().fps), (1080, 60));
    }

    #[test]
    fn a_pc_that_cant_keep_up_gets_less_to_do() {
        let mut p = Planner::new(HD, 20_000_000);
        let mut now = 0;
        for _ in 0..200 {
            now += 25_000;
            // 1080 rows take too long here; 720 don't.
            let took = if p.plan().max.1 >= 1080 {
                25_000
            } else {
                9_000
            };
            p.look(now, 20_000_000, took);
        }
        assert_eq!(p.plan().max.1, 720);
        // It stays there for a while, though the connection has room.
        for _ in 0..400 {
            now += 16_000;
            p.look(now, 20_000_000, 9_000);
        }
        assert_eq!(p.plan().max.1, 720);
        // Then it tries again, and stays up when the PC has time now.
        for _ in 0..600 {
            now += 16_000;
            p.look(now, 20_000_000, 9_000);
        }
        assert_eq!(p.plan().max.1, 1080);
    }

    /// A PC that was busy on and off for ten minutes: once it has time again,
    /// the picture is whole again soon, without starting afresh.
    #[test]
    fn a_long_busy_spell_doesnt_leave_the_picture_small() {
        let mut p = Planner::new(HD, 20_000_000);
        let mut now = 0;
        for i in 0..36_000 {
            now += 16_667;
            p.look(now, 20_000_000, if i % 600 < 400 { 60_000 } else { 9_000 });
        }
        assert!(p.reduced());
        for _ in 0..150 * 60 {
            now += 16_667;
            p.look(now, 20_000_000, 9_000);
        }
        assert!(!p.reduced(), "{:?}", p.plan());
    }

    #[test]
    fn a_watcher_that_falls_behind_gets_less_and_less_often_more() {
        let mut p = Planner::new(HD, 40_000_000);
        let mut now = 1;
        // It says so for a while, until what was sent before is through.
        for _ in 0..120 {
            now += 16_000;
            p.watcher_slow(now);
        }
        assert_eq!(p.at, 1, "one step, then time to catch up");
        // Tried again after a while, waiting longer each time, up to two minutes.
        let mut tries = Vec::new();
        for _ in 0..40_000 {
            now += 16_000;
            if p.at == 0 {
                tries.push(now);
                assert!(p.watcher_slow(now));
            }
            p.look(now, 40_000_000, 5000);
        }
        assert!((6..=10).contains(&tries.len()), "{tries:?}");
        assert!(tries[1] - tries[0] > 20_000_000, "{tries:?}");
        assert!(tries[4] - tries[3] > 60_000_000, "{tries:?}");
    }
}
