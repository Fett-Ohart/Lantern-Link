// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Video between two paired PCs: how already packed pictures ("frames")
//! are cut into network packets, put back together, asked for again when a
//! piece goes missing, and kept to what the connection can carry.
//!
//! This file knows nothing about cameras, screens or video formats: a frame
//! is just bytes plus the time it was captured. It also never touches the
//! network. [`VideoOut`] gives packet bodies to send and [`VideoIn`] takes
//! the ones that came; [`crate::link_udp`] seals and moves them. Video is
//! only ever sent locked, also when "Lock the sound" is off.
//!
//! See docs/VIDEO.md for the design.

use std::collections::{BTreeMap, VecDeque};

/// Most bytes of a frame in one packet, so a whole locked packet stays under
/// 1200 bytes, which every home and internet connection carries in one go.
pub const PIECE: usize = 1120;
/// Most pieces in one frame (about 4 MB). Bigger ones are refused.
pub const MAX_PIECES: usize = 3800;
/// Before the frame's bytes: stream, flags, frame, piece, pieces, captured,
/// packet number, sent.
const HEAD: usize = 1 + 1 + 4 + 2 + 2 + 8 + 4 + 4;
/// Most frames kept part-way at once, and most bytes in them.
const MAX_WAITING: usize = 90;
const MAX_WAITING_BYTES: usize = 24 << 20;
/// Most pieces those frames may say they have, all together (13 MB).
const MAX_WAITING_PIECES: usize = 12_000;
/// "No packet came to measure."
const NO_DELAY: u16 = u16::MAX;
/// Most whole frames waiting to be taken by the app; older ones than a key
/// frame are dropped when it can't keep up.
const MAX_READY: usize = 60;
/// How long a frame may wait for a missing piece before a fresh key frame is
/// asked for instead (250 ms).
const GIVE_UP_US: u64 = 250_000;
/// The longest it may take while pieces of it still come in (8 s).
const MOST_STUCK_US: u64 = 8_000_000;
/// Out-of-order packets get this long before they count as missing (3 ms),
/// and the end of the newest frame this long (20 ms).
const REORDER_US: u64 = 3_000;
const TAIL_US: u64 = 20_000;
/// Most missing pieces asked for in one message.
const MAX_ASKS: usize = 120;
/// How often the receiver says how it's going, and least time between asks.
const REPORT_US: u64 = 100_000;
const ASK_GAP_US: u64 = 5_000;
/// "Every piece of this frame", when none of it came.
const ALL: u16 = u16::MAX;
/// How long sent frames are kept to send pieces again (1 s), and at most
/// this many bytes.
const KEEP_US: u64 = 1_000_000;
const KEEP_BYTES: usize = 24 << 20;
/// Reports taken in a second, and at once: many come together after a hiccup
/// of the network, each naming other pieces. More than this isn't honest.
const REPORTS_A_SECOND: f64 = 300.0;
const REPORTS_AT_ONCE: f64 = 40.0;
/// Frames further apart than this don't belong together.
const MAX_SPAN: u32 = 600;
/// While waiting for a key frame, a frame nothing more came of is let go.
const STALE_US: u64 = 2_000_000;
/// How long a line that was full isn't tried again, and the longest.
const UNDER_US: u64 = 2_000_000;
const UNDER_MOST_US: u64 = 20_000_000;
/// Least time between key frames made on request.
const KEY_GAP_US: u64 = 400_000;
/// Most frames looked at for how late they usually are (4 s of them).
const MOST_LAGS: usize = 256;

/// Video formats, as bits a PC says it can show.
pub const VP9: u8 = 1;
pub const AV1: u8 = 2;

/// What a PC offers to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Screen,
    Window,
    Camera,
}

impl What {
    pub fn key(self) -> &'static str {
        match self {
            What::Screen => "screen",
            What::Window => "window",
            What::Camera => "camera",
        }
    }
    pub(crate) fn byte(self) -> u8 {
        match self {
            What::Screen => 1,
            What::Window => 2,
            What::Camera => 3,
        }
    }
    pub(crate) fn from_byte(b: u8) -> Option<What> {
        Some(match b {
            1 => What::Screen,
            2 => What::Window,
            3 => What::Camera,
            _ => return None,
        })
    }
}

/// One packed picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Packed {
    /// [`VP9`] or [`AV1`].
    pub codec: u8,
    /// A picture that needs no earlier one.
    pub key: bool,
    /// When it was captured, in microseconds of the sender's clock (the same
    /// clock as sound blocks, so the two can be kept in step).
    pub captured_us: u64,
    pub data: Vec<u8>,
}

/// Counts and measures for video, for the window and the report.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VideoStats {
    pub frames: u64,
    pub bytes: u64,
    /// Pieces that had to be sent again.
    pub resent: u64,
    /// Frames given up on.
    pub lost: u64,
    /// Key frames asked for because something was lost.
    pub key_asks: u64,
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

// ---- Sending ---------------------------------------------------------------

struct Sent {
    frame: u32,
    codec: u8,
    key: bool,
    captured: u64,
    data: Vec<u8>,
    at: u64,
    /// When each piece last went out (0: not yet).
    went: Vec<u64>,
    /// Which pieces wait in `again`.
    queued: Vec<bool>,
}

/// How fast to send, from what the receiver says arrives. Slows down when
/// packets are lost or start to queue on the way, and speeds up again
/// gently.
#[derive(Debug, Clone)]
pub struct Rate {
    bps: f64,
    min: f64,
    max: f64,
    /// No speeding up before this, and none past what was really carried
    /// before the other.
    hold: u64,
    hold_unproven: u64,
    window: u64,
    expected: u32,
    received: u32,
    bytes: u32,
    /// What came through while packets queued: all the line can carry.
    line: f64,
    /// That line was full before: no faster than just under it, until this
    /// time; then a little more is tried.
    under: (f64, u64),
    /// How long that lasts: longer each time the line fills up again soon.
    under_for: u64,
    /// The loss at the last cut made for loss alone (0: none lately).
    loss_cut: f64,
    /// The most there was at any of those cuts.
    loss_most: f64,
    /// Packets expected and missing lately, older ones counting less.
    lately: (f64, f64),
    /// The least any packet of this window was held up. A line that's full
    /// holds up every packet; a hiccup of the Wi-Fi only a few.
    least_delay_ms: u16,
    /// The same of the window before.
    late_before: u16,
}

impl Rate {
    fn new(start: u32, max: u32) -> Rate {
        let max = (max as f64).max(300_000.0);
        Rate {
            bps: (start as f64).min(max),
            min: 300_000.0,
            max,
            hold: 0,
            hold_unproven: 0,
            window: 0,
            expected: 0,
            received: 0,
            bytes: 0,
            line: 0.0,
            under: (0.0, 0),
            under_for: UNDER_US,
            loss_cut: 0.0,
            loss_most: 0.0,
            lately: (0.0, 0.0),
            least_delay_ms: NO_DELAY,
            late_before: 0,
        }
    }

    fn report(&mut self, now: u64, r: &Report) {
        self.least_delay_ms = self.least_delay_ms.min(r.delay_ms);
        if self.window == 0 {
            self.window = now;
            (self.expected, self.received, self.bytes) = (r.expected, r.received, r.bytes);
            return;
        }
        let dt = now.saturating_sub(self.window);
        if dt < 300_000 {
            return;
        }
        let expected = r.expected.wrapping_sub(self.expected);
        let received = r.received.wrapping_sub(self.received);
        let bytes = r.bytes.wrapping_sub(self.bytes);
        // Numbers from a broken or hostile PC: worth nothing.
        let sane = expected < 1 << 20 && received <= expected.saturating_add(2000);
        self.lately = (self.lately.0 * 0.6, self.lately.1 * 0.6);
        if sane {
            self.lately.0 += expected as f64;
            self.lately.1 += expected.saturating_sub(received) as f64;
        }
        let loss = if self.lately.0 >= 40.0 {
            self.lately.1 / self.lately.0
        } else {
            0.0
        };
        let got = if sane {
            bytes as f64 * 8.0 * 1e6 / dt as f64
        } else {
            0.0
        };
        // A still picture sends a packet or two at a time: one of them held
        // up says nothing about the line.
        let late = match self.least_delay_ms {
            NO_DELAY => 0,
            _ if expected < 10 => 0,
            l => l,
        };
        // After a stall all that waited comes at once, each packet less late
        // than the last: that's a line catching up, not a full one. On a full
        // one packets come later and later, or stay as late.
        let before = std::mem::replace(&mut self.late_before, late);
        let catching_up = before == 0 || (late as f64) < before as f64 * 0.75;
        // Loss alone is mostly weak Wi-Fi, where going slower doesn't help;
        // with packets queueing too, or a lot of it, the line is full.
        if loss < 0.05 {
            (self.loss_cut, self.loss_most) = (0.0, 0.0);
        }
        if (late > 60 && !catching_up) || (loss > 0.04 && late > 25) {
            // Just under what the line carries; well under it while a lot
            // still waits on the way.
            let part = if late > 250 { 0.5 } else { 0.8 };
            self.line = self.line.max(got);
            let to = (self.bps * if late > 150 { 0.7 } else { 0.85 }).min(got * part);
            self.bps = to.max(self.bps * 0.4).max(self.min);
            self.hold = now + 900_000;
            self.hold_unproven = now + 8_000_000;
        } else if loss > 0.12
            && (self.loss_cut == 0.0 || loss < self.loss_cut * 0.7 || loss > self.loss_most * 1.2)
        {
            // A line that throws away what's too much: down to what gets
            // through. When it stays about the same, or only goes up and
            // down, it's just a bad line, and going slower still wouldn't
            // help either.
            self.loss_cut = loss;
            self.loss_most = self.loss_most.max(loss);
            self.lately = (0.0, 0.0);
            self.bps = (self.bps * (1.0 - loss) * 0.95).max(self.min);
            self.hold = now + 900_000;
            self.hold_unproven = now + 8_000_000;
        } else if now >= self.hold && late < 35 && loss < 0.06 {
            // Back to just under what the line was seen to carry. A line
            // that fills up again soon is left alone for longer.
            let line = std::mem::take(&mut self.line) * 0.92;
            if line > 0.0 {
                let soon = now.saturating_sub(self.under.1) < 20_000_000;
                self.under_for = if soon {
                    (self.under_for * 3).min(UNDER_MOST_US)
                } else {
                    UNDER_US
                };
                self.bps = self.bps.max(line).min(self.max);
                self.under = (line, now + self.under_for);
            }
            let faster = if now < self.under.1 {
                1.0
            } else if self.under_for > UNDER_US && self.bps < self.under.0 * 1.2 {
                1.015
            } else {
                1.06
            };
            // Quickly up to twice what has really been carried. A still
            // picture needs little and proves little: from there on slowly,
            // and only to about what a good picture needs.
            let proven = (got * 2.0).max(4_000_000.0);
            if self.bps < proven {
                self.bps = (self.bps * faster + (faster - 1.0) * 800_000.0).min(self.max);
            } else if faster > 1.0 && now >= self.hold_unproven && self.bps < self.max / 2.0 {
                self.bps = (self.bps * 1.03).min(self.max);
            }
        }
        self.window = now;
        (self.expected, self.received, self.bytes) = (r.expected, r.received, r.bytes);
        self.least_delay_ms = NO_DELAY;
    }
}

/// The receiver's message about the video it gets.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    stream: u8,
    need_key: bool,
    /// The receiver can't unpack pictures as fast as they come.
    slow: bool,
    expected: u32,
    received: u32,
    bytes: u32,
    /// The least a packet was held up on the way since the last report, in
    /// ms.
    delay_ms: u16,
    /// The last frame handed on, plus one (0: none yet).
    done: u32,
    missing: Vec<(u32, u16)>,
}

impl Report {
    fn write(&self) -> Vec<u8> {
        let mut b = vec![self.stream, self.need_key as u8 | (self.slow as u8) << 1];
        for v in [self.expected, self.received, self.bytes] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&self.delay_ms.to_le_bytes());
        b.extend_from_slice(&self.done.to_le_bytes());
        b.push(self.missing.len().min(MAX_ASKS) as u8);
        for (f, p) in self.missing.iter().take(MAX_ASKS) {
            b.extend_from_slice(&f.to_le_bytes());
            b.extend_from_slice(&p.to_le_bytes());
        }
        b
    }

    /// Read a report; `None` for junk.
    pub fn read(b: &[u8]) -> Option<Report> {
        const FIXED: usize = 2 + 12 + 2 + 4 + 1;
        if b.len() < FIXED {
            return None;
        }
        let n = b[FIXED - 1] as usize;
        if n > MAX_ASKS || b.len() != FIXED + n * 6 {
            return None;
        }
        Some(Report {
            stream: b[0],
            need_key: b[1] & 1 != 0,
            slow: b[1] & 2 != 0,
            expected: u32_at(b, 2),
            received: u32_at(b, 6),
            bytes: u32_at(b, 10),
            delay_ms: u16_at(b, 14),
            done: u32_at(b, 16),
            missing: b[FIXED..]
                .chunks_exact(6)
                .map(|c| (u32_at(c, 0), u16_at(c, 4)))
                .collect(),
        })
    }
}

/// Video going to one PC.
pub struct VideoOut {
    stream: u8,
    next_frame: u32,
    kept: VecDeque<Sent>,
    /// Pieces waiting to go out the first time, and again.
    fresh: VecDeque<(u32, u16)>,
    again: VecDeque<(u32, u16)>,
    packet_no: u32,
    /// Bytes that may go out now, and when that was last worked out.
    budget: f64,
    budget_at: u64,
    /// Bytes that may be sent again now: a watcher that keeps asking can't
    /// make this PC send much more than the video itself.
    again_budget: f64,
    reports_left: f64,
    reported: u64,
    rate: Rate,
    key_wanted: bool,
    last_key: u64,
    last_key_bytes: usize,
    /// How long it takes to go out, at the speed there was then: when the
    /// line gets thin meanwhile, a new smaller one is better than waiting.
    last_key_takes: u64,
    last_key_frame: Option<u32>,
    watcher_slow: bool,
    pub stats: VideoStats,
}

impl VideoOut {
    /// `stream` differs each time sending starts, so late packets of an
    /// earlier start are never mixed in. Speeds are in bits a second.
    pub fn new(stream: u8, start_bps: u32, max_bps: u32) -> VideoOut {
        VideoOut {
            stream,
            next_frame: 0,
            kept: VecDeque::new(),
            fresh: VecDeque::new(),
            again: VecDeque::new(),
            packet_no: 0,
            budget: (3 * PIECE) as f64,
            budget_at: 0,
            again_budget: start_bps as f64 / 8.0,
            reports_left: REPORTS_AT_ONCE,
            reported: 0,
            rate: Rate::new(start_bps, max_bps),
            key_wanted: true,
            last_key: 0,
            last_key_bytes: 0,
            last_key_takes: 0,
            last_key_frame: None,
            watcher_slow: false,
            stats: VideoStats::default(),
        }
    }

    /// The speed the packer should aim for, in bits a second.
    pub fn bps(&self) -> u32 {
        self.rate.bps as u32
    }

    /// A new top speed (the person picked another quality).
    pub fn set_max(&mut self, max_bps: u32) {
        self.rate.max = (max_bps as f64).max(self.rate.min);
        self.rate.bps = self.rate.bps.min(self.rate.max);
    }

    /// How long what's waiting takes to go out, in ms. While it's long the
    /// app should skip capturing rather than pile more on.
    pub fn backlog_ms(&self) -> u32 {
        let bytes = (self.fresh.len() + self.again.len()) * PIECE;
        (bytes as f64 * 8000.0 / self.pace()) as u32
    }

    /// Packets go out a good deal faster than the average speed, so a big
    /// frame isn't late, but never all at once: a burst would push sound
    /// packets out of the router.
    fn pace(&self) -> f64 {
        (self.rate.bps * 2.5).max(4_000_000.0)
    }

    /// The other PC says it can't unpack this many pictures this big.
    pub fn watcher_slow(&self) -> bool {
        self.watcher_slow
    }

    /// True (once) when the next frame must be a key frame.
    pub fn take_key_request(&mut self) -> bool {
        std::mem::take(&mut self.key_wanted)
    }

    /// Queue a frame. False if it was refused (empty or far too big, or one
    /// that builds on a frame that was never sent).
    pub fn push(&mut self, now: u64, f: Packed) -> bool {
        let pieces = f.data.len().div_ceil(PIECE);
        if pieces == 0 || pieces > MAX_PIECES || (!f.key && self.last_key_frame.is_none()) {
            self.key_wanted = true;
            return false;
        }
        let n = self.next_frame;
        self.next_frame = n.wrapping_add(1);
        if f.key {
            // Whatever waits from before is no use any more.
            self.fresh.clear();
            self.again.clear();
            for s in &mut self.kept {
                s.queued.fill(false);
            }
            self.last_key = now;
            self.last_key_bytes = f.data.len();
            self.last_key_takes =
                ((f.data.len() as f64 * 8e6 / self.rate.bps) as u64).min(5_000_000);
            // Enough to send it all once more.
            self.again_budget = self.again_budget.max(f.data.len() as f64);
            self.last_key_frame = Some(n);
        }
        self.stats.frames += 1;
        self.stats.bytes += f.data.len() as u64;
        self.fresh.extend((0..pieces as u16).map(|p| (n, p)));
        self.kept.push_back(Sent {
            frame: n,
            codec: f.codec,
            key: f.key,
            captured: f.captured_us,
            data: f.data,
            at: now,
            went: vec![0; pieces],
            queued: vec![false; pieces],
        });
        self.trim(now);
        true
    }

    /// Let go of what's too old to be asked for again.
    fn trim(&mut self, now: u64) {
        let mut bytes: usize = self.kept.iter().map(|s| s.data.len()).sum();
        while let Some(old) = self.kept.front() {
            let waiting = self.fresh.front().is_some_and(|(f, _)| *f == old.frame);
            let keep = KEEP_US + if old.key { self.last_key_takes } else { 0 };
            if (now.saturating_sub(old.at) < keep || waiting) && bytes <= KEEP_BYTES {
                break;
            }
            bytes -= old.data.len();
            self.kept.pop_front();
        }
    }

    /// Take in what the receiver says. `rtt_us` is the round trip.
    pub fn report(&mut self, now: u64, r: &Report, rtt_us: u64) {
        if r.stream != self.stream {
            return;
        }
        let since = now.saturating_sub(self.reported) as f64 / 1e6;
        self.reported = now;
        self.reports_left = (self.reports_left + since * REPORTS_A_SECOND).min(REPORTS_AT_ONCE);
        if self.reports_left < 1.0 {
            return;
        }
        self.reports_left -= 1.0;
        self.rate.report(now, r);
        self.watcher_slow = r.slow;
        let mut need_key = r.need_key;
        for &(frame, piece) in &r.missing {
            let Some(s) = self.kept.iter_mut().find(|s| s.frame == frame) else {
                // Too old to send again (or never sent).
                need_key |= frame < self.next_frame;
                continue;
            };
            let all = piece == ALL;
            let range = if all {
                0..s.went.len()
            } else if (piece as usize) < s.went.len() {
                piece as usize..piece as usize + 1
            } else {
                continue;
            };
            for p in range {
                let went = s.went[p];
                // Still waiting to go out, or just sent again.
                if went == 0 || now.saturating_sub(went) < rtt_us * 3 / 4 {
                    continue;
                }
                if !s.queued[p] && self.again.len() < 2 * MAX_PIECES {
                    s.queued[p] = true;
                    self.again.push_back((frame, p as u16));
                }
            }
        }
        // A key frame already on its way answers the ask, and they never
        // follow each other quickly, whatever is asked.
        let since = now.saturating_sub(self.last_key);
        let most = KEY_GAP_US + 2 * rtt_us.min(1_000_000) + self.last_key_takes;
        let on_its_way = self
            .last_key_frame
            .is_some_and(|k| since < KEY_GAP_US || (k >= r.done && since < most));
        if need_key && !on_its_way {
            self.key_wanted = true;
        }
    }

    /// The packet bodies to send now.
    pub fn packets(&mut self, now: u64) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let dt = now.saturating_sub(self.budget_at).min(20_000);
        self.budget_at = now;
        // Half the speed on top, and up to a second's worth at once for a
        // bad moment, or the newest whole picture: nothing shows without it.
        let second = self.rate.bps / 8.0;
        let most = second.max(self.last_key_bytes as f64 * 1.2);
        self.again_budget = (self.again_budget + second * 0.5 * dt as f64 / 1e6).min(most);
        self.trim(now);
        if self.fresh.is_empty() && self.again.is_empty() {
            self.budget = (3 * PIECE) as f64;
            return out;
        }
        self.budget = (self.budget + self.pace() * dt as f64 / 8e6).min(64.0 * PIECE as f64);
        while self.budget > 0.0 {
            // Missing pieces first: a whole frame waits for them.
            let again = if self.again_budget > 0.0 {
                self.again.pop_front()
            } else {
                None
            };
            let (item, again) = match again {
                Some(i) => (i, true),
                None => match self.fresh.pop_front() {
                    Some(i) => (i, false),
                    None => break,
                },
            };
            let no = self.packet_no;
            let Some(s) = self.kept.iter_mut().rev().find(|s| s.frame == item.0) else {
                continue;
            };
            let p = item.1 as usize;
            if again {
                s.queued[p] = false;
            }
            let part = &s.data[p * PIECE..((p + 1) * PIECE).min(s.data.len())];
            let mut b = Vec::with_capacity(HEAD + part.len());
            b.push(self.stream);
            b.push(s.key as u8 | s.codec << 4);
            b.extend_from_slice(&s.frame.to_le_bytes());
            b.extend_from_slice(&item.1.to_le_bytes());
            b.extend_from_slice(&(s.went.len() as u16).to_le_bytes());
            b.extend_from_slice(&s.captured.to_le_bytes());
            b.extend_from_slice(&no.to_le_bytes());
            b.extend_from_slice(&(now as u32).to_le_bytes());
            b.extend_from_slice(part);
            s.went[p] = now.max(1);
            self.packet_no = no.wrapping_add(1);
            self.stats.resent += again as u64;
            self.budget -= b.len() as f64;
            if again {
                self.again_budget -= b.len() as f64;
            }
            out.push(b);
        }
        out
    }
}

// ---- Receiving -------------------------------------------------------------

struct Partial {
    codec: u8,
    key: bool,
    captured: u64,
    /// How many it has, and those that came: memory only for these.
    pieces: usize,
    came: BTreeMap<u16, Vec<u8>>,
    /// Highest piece that came, plus one.
    top: usize,
    first_at: u64,
    last_at: u64,
    /// When each piece was last asked for; empty until one is.
    asked: Vec<u64>,
}

/// Video coming from one PC.
#[derive(Default)]
pub struct VideoIn {
    stream: Option<u8>,
    last_at: u64,
    waiting: BTreeMap<u32, Partial>,
    waiting_bytes: usize,
    /// Pieces the waiting frames have in all, come or not.
    waiting_pieces: usize,
    /// The next frame to hand on; `None` until a key frame came.
    next: Option<u32>,
    /// When a frame none of which came was last asked for.
    asked_whole: BTreeMap<u32, u64>,
    /// When the next frame started to hold things up.
    stuck_since: u64,
    ready: VecDeque<Packed>,
    /// Something was lost for good: only a key frame helps.
    need_key: bool,
    key_asked: bool,
    /// Packet numbers: the newest plus one, and how many came.
    top_no: Option<u32>,
    first_no: u32,
    came: u32,
    bytes: u32,
    /// Unpacking doesn't keep up.
    slow: bool,
    /// The quickest trip lately (two pieces of 5 s), and the current one.
    base: [Option<i32>; 2],
    base_at: u64,
    first_trip: Option<u32>,
    /// The least a packet was late since the last report.
    delay_ms: Option<u16>,
    /// How much later than the quickest packets come now, smoothed.
    late_us: f64,
    last_report: u64,
    /// How long after its capture a frame is whole here, on this PC's
    /// clock: follows the slowest lately.
    lag_us: f64,
    lag_at: u64,
    /// The same for each frame since it was last asked for (see usual_lag).
    lags: Vec<u32>,
    pub stats: VideoStats,
}

impl VideoIn {
    fn start(&mut self, stream: u8) {
        let stats = self.stats;
        *self = VideoIn {
            stream: Some(stream),
            need_key: true,
            stats,
            ..VideoIn::default()
        };
    }

    /// Take in a packet body at `now`. `offset` is the sender's clock minus
    /// this one's, once measured. False for junk.
    pub fn packet(&mut self, now: u64, b: &[u8], offset: Option<i64>) -> bool {
        if b.len() <= HEAD || b.len() > HEAD + PIECE {
            return false;
        }
        let (stream, flags) = (b[0], b[1]);
        let (frame, piece) = (u32_at(b, 2), u16_at(b, 6) as usize);
        let pieces = u16_at(b, 8) as usize;
        let captured = u64::from_le_bytes(b[10..18].try_into().unwrap());
        let (no, sent) = (u32_at(b, 18), u32_at(b, 22));
        let part = &b[HEAD..];
        let codec = flags >> 4;
        if pieces == 0
            || pieces > MAX_PIECES
            || piece >= pieces
            || !matches!(codec, VP9 | AV1)
            // Every piece but the last is full.
            || (piece + 1 < pieces && part.len() != PIECE)
            // Frames are counted from 0: this would be years of video.
            || frame > u32::MAX / 2
        {
            return false;
        }
        match self.stream {
            Some(s) if s == stream => {}
            // A late packet of an earlier start, unless this start has gone
            // quiet (the sender restarted with any number).
            Some(s)
                if stream.wrapping_sub(s) > 127 && now.saturating_sub(self.last_at) < 1_000_000 =>
            {
                return true;
            }
            _ => self.start(stream),
        }
        self.last_at = now;
        self.count(now, no, sent, b.len());
        if self.next.is_some_and(|n| frame < n) {
            return true;
        }
        // Nothing older than a key frame is any use while waiting for one.
        let ahead = self.next.or(self.waiting.keys().next().copied());
        if ahead.is_some_and(|n| frame > n.saturating_add(MAX_SPAN)) {
            // Far ahead: what came before is gone.
            self.drop_waiting();
        }
        let last = self.waiting.keys().next_back().copied();
        if last.is_some_and(|n| n > frame.saturating_add(MAX_SPAN)) {
            // Far behind everything else: no packet is that late.
            return true;
        }
        if self.waiting_bytes + part.len() > MAX_WAITING_BYTES
            || (!self.waiting.contains_key(&frame)
                && (self.waiting.len() >= MAX_WAITING
                    || self.waiting_pieces + pieces > MAX_WAITING_PIECES))
        {
            self.drop_waiting();
        }
        let p = self.waiting.entry(frame).or_insert_with(|| {
            self.waiting_pieces += pieces;
            Partial {
                codec,
                key: flags & 1 != 0,
                captured,
                pieces,
                came: BTreeMap::new(),
                top: 0,
                first_at: now,
                last_at: now,
                asked: Vec::new(),
            }
        });
        if p.pieces != pieces || p.key != (flags & 1 != 0) || p.codec != codec {
            return false;
        }
        self.asked_whole.remove(&frame);
        if let std::collections::btree_map::Entry::Vacant(v) = p.came.entry(piece as u16) {
            v.insert(part.to_vec());
            p.top = p.top.max(piece + 1);
            p.last_at = now;
            self.waiting_bytes += part.len();
            if p.whole()
                && let Some(offset) = offset
            {
                let here = (captured as i128 - offset as i128).max(0);
                let lag = (now as i128 - here).clamp(0, 2_000_000) as f64;
                let since = now.saturating_sub(self.lag_at) as f64 / 1e6;
                self.lag_at = now;
                if self.lags.len() < MOST_LAGS {
                    self.lags.push(lag as u32);
                }
                self.lag_us += (lag - self.lag_us)
                    * if lag > self.lag_us {
                        // Up at once, but a single hiccup only part of the way.
                        0.5
                    } else {
                        // Down within a second or so, however many pictures
                        // that is: a still screen sends few.
                        1.0 - (-since).exp()
                    };
            }
        }
        self.hand_on(now);
        true
    }

    fn count(&mut self, now: u64, no: u32, sent: u32, bytes: usize) {
        self.bytes = self.bytes.wrapping_add(bytes as u32);
        self.came = self.came.wrapping_add(1);
        match self.top_no {
            None => {
                self.first_no = no;
                self.top_no = Some(no.wrapping_add(1));
            }
            Some(t) if no.wrapping_sub(t) < 1 << 31 => self.top_no = Some(no.wrapping_add(1)),
            _ => {}
        }
        // Trip times only mean something compared with each other: the two
        // clocks aren't the same.
        let trip = (now as u32).wrapping_sub(sent);
        let first = *self.first_trip.get_or_insert(trip);
        let t = trip.wrapping_sub(first) as i32;
        if now.saturating_sub(self.base_at) > 5_000_000 {
            self.base = [None, self.base[0]];
            self.base_at = now;
        }
        self.base[0] = Some(self.base[0].map_or(t, |b| b.min(t)));
        let quickest = self.base.iter().flatten().min().copied().unwrap_or(t);
        let late = (t as i64 - quickest as i64).clamp(0, 2_000_000);
        self.late_us += (late as f64 - self.late_us) * 0.1;
        let ms = late / 1000;
        let ms = ms.clamp(0, 60_000) as u16;
        self.delay_ms = Some(self.delay_ms.map_or(ms, |d| d.min(ms)));
    }

    fn drop_waiting(&mut self) {
        self.stats.lost += self.waiting.len() as u64;
        self.waiting.clear();
        (self.waiting_bytes, self.waiting_pieces) = (0, 0);
        self.asked_whole.clear();
        self.next = None;
        self.need_key = true;
        self.stuck_since = 0;
    }

    /// Hand whole frames on, in order.
    fn hand_on(&mut self, now: u64) {
        loop {
            let whole = Partial::whole;
            // A whole key frame ahead: nothing before it is needed when this
            // one holds things up.
            let next_whole = self
                .next
                .is_some_and(|n| self.waiting.get(&n).is_some_and(whole));
            if !next_whole {
                let key = self
                    .waiting
                    .iter()
                    .find(|(_, p)| p.key && whole(p))
                    .map(|(k, _)| *k);
                match key {
                    Some(k) => {
                        if let Some(n) = self.next {
                            self.stats.lost += (k - n) as u64;
                        }
                        let keep = self.waiting.split_off(&k);
                        self.waiting = keep;
                        self.weigh();
                        self.asked_whole = self.asked_whole.split_off(&k);
                        self.next = Some(k);
                    }
                    None => {
                        let behind = self.next.is_some_and(|n| {
                            self.waiting.last_key_value().is_some_and(|(t, _)| *t >= n)
                        });
                        if !behind {
                            self.stuck_since = 0;
                        } else if self.stuck_since == 0 {
                            self.stuck_since = now.max(1);
                        }
                        return;
                    }
                }
            }
            let n = self.next.unwrap();
            let p = self.waiting.remove(&n).unwrap();
            self.waiting_bytes -= bytes_in(&p);
            self.waiting_pieces -= p.pieces;
            self.next = Some(n + 1);
            self.stuck_since = 0;
            let mut data = Vec::with_capacity(p.pieces * PIECE);
            for part in p.came.values() {
                data.extend_from_slice(part);
            }
            if p.key {
                self.need_key = false;
                self.key_asked = false;
            }
            self.stats.frames += 1;
            self.stats.bytes += data.len() as u64;
            if self.ready.len() >= MAX_READY {
                // The app doesn't take them: start over from a key frame.
                self.stats.lost += self.ready.len() as u64;
                self.ready.clear();
                if !p.key {
                    self.drop_waiting();
                    return;
                }
            }
            self.ready.push_back(Packed {
                codec: p.codec,
                key: p.key,
                captured_us: p.captured,
                data,
            });
        }
    }

    /// The next whole frame, in order.
    pub fn take(&mut self) -> Option<Packed> {
        self.ready.pop_front()
    }

    /// The app couldn't unpack a frame: start over from a key frame.
    pub fn start_over(&mut self) {
        self.ready.clear();
        self.drop_waiting();
    }

    /// Whether this PC falls behind unpacking, for the sender to know.
    pub fn set_slow(&mut self, slow: bool) {
        self.slow = slow;
    }

    fn weigh(&mut self) {
        self.waiting_bytes = self.waiting.values().map(bytes_in).sum();
        self.waiting_pieces = self.waiting.values().map(|p| p.pieces).sum();
    }

    /// How long after its capture a frame is usually whole here.
    pub fn lag_us(&self) -> u64 {
        self.lag_us as u64
    }

    /// The same for the frame in the middle of those since this was last asked:
    /// a few slow ones don't count. `None` when hardly any came (a still
    /// screen).
    pub fn usual_lag_us(&mut self) -> Option<u64> {
        let mut all = std::mem::take(&mut self.lags);
        if all.len() < 8 {
            return None;
        }
        let mid = all.len() / 2;
        Some(*all.select_nth_unstable(mid).1 as u64)
    }

    /// True while video came in during the last second.
    pub fn live(&self, now: u64) -> bool {
        self.stream.is_some() && now.saturating_sub(self.last_at) < 1_000_000
    }

    /// The message for the sender, when one is due: pieces to send again,
    /// and how the connection does.
    pub fn report(&mut self, now: u64, rtt_us: u64) -> Option<Vec<u8>> {
        let stream = self.stream?;
        // Given up on: a piece that won't come.
        // While more of it, or of a key frame after it, still comes in it's
        // only slow: a big frame takes its time on a thin line.
        let moved = self
            .waiting
            .iter()
            .filter(|(n, p)| p.key || Some(**n) == self.next)
            .map(|(_, p)| p.last_at)
            .max()
            .unwrap_or(0)
            .min(self.stuck_since.saturating_add(MOST_STUCK_US));
        if self.stuck_since != 0
            && now.saturating_sub(self.stuck_since.max(moved))
                > GIVE_UP_US.max(rtt_us * 3 + self.late_us as u64)
        {
            self.drop_waiting();
        }
        if self.next.is_none() {
            let was = self.waiting.len();
            self.waiting
                .retain(|_, p| now.saturating_sub(p.last_at) < STALE_US);
            if self.waiting.len() < was {
                self.stats.lost += (was - self.waiting.len()) as u64;
                self.weigh();
            }
        }
        if self.need_key && !self.key_asked {
            self.key_asked = true;
            self.stats.key_asks += 1;
        }
        let since = now.saturating_sub(self.last_report);
        if since < ASK_GAP_US {
            return None;
        }
        let missing = self.missing(now, rtt_us);
        // Quiet for a while: nothing to say, unless a key frame is needed.
        let quiet = now.saturating_sub(self.last_at) > 2_000_000 && !self.need_key;
        if quiet || !(since >= REPORT_US || (!missing.is_empty() && since >= ASK_GAP_US)) {
            return None;
        }
        for &(f, p) in &missing {
            if p == ALL {
                self.asked_whole.insert(f, now);
            } else if let Some(w) = self.waiting.get_mut(&f) {
                w.asked.resize(w.pieces, 0);
                w.asked[p as usize] = now;
            }
        }
        self.last_report = now;
        let r = Report {
            stream,
            need_key: self.need_key,
            slow: self.slow,
            expected: self.top_no.unwrap_or(0).wrapping_sub(self.first_no),
            received: self.came,
            bytes: self.bytes,
            delay_ms: self.delay_ms.take().unwrap_or(NO_DELAY),
            done: self.next.unwrap_or(0),
            missing,
        };
        Some(r.write())
    }

    fn missing(&self, now: u64, rtt_us: u64) -> Vec<(u32, u16)> {
        let mut out = Vec::new();
        let Some((&top, _)) = self.waiting.last_key_value() else {
            return out;
        };
        // While waiting for a key frame only its pieces are worth asking for.
        let from = self
            .next
            .or_else(|| self.waiting.iter().find(|(_, p)| p.key).map(|(k, _)| *k));
        let Some(from) = from else { return out };
        // As long as the ask and the answer take, queues on the way included.
        let again = (rtt_us * 3 / 2).max(10_000) + self.late_us as u64 * 3 / 2;
        let due = |asked: u64| asked == 0 || now.saturating_sub(asked) >= again;
        for f in from..=top {
            if out.len() >= MAX_ASKS {
                break;
            }
            let Some(p) = self.waiting.get(&f) else {
                let later = self.waiting.range(f..).next().map(|(_, p)| p.first_at);
                if later.is_some_and(|t| now.saturating_sub(t) >= REORDER_US)
                    && due(self.asked_whole.get(&f).copied().unwrap_or(0))
                {
                    out.push((f, ALL));
                }
                continue;
            };
            if p.whole() || now.saturating_sub(p.last_at) < REORDER_US {
                continue;
            }
            // The end of the newest frame may just not have been sent yet.
            let ended = f < top || now.saturating_sub(p.last_at) >= TAIL_US;
            let end = if ended { p.pieces } else { p.top };
            let mut came = p.came.keys().copied().peekable();
            for i in 0..end {
                if came.next_if_eq(&(i as u16)).is_none()
                    && due(p.asked.get(i).copied().unwrap_or(0))
                {
                    out.push((f, i as u16));
                    if out.len() >= MAX_ASKS {
                        break;
                    }
                }
            }
        }
        out
    }
}

impl Partial {
    fn whole(&self) -> bool {
        self.came.len() == self.pieces
    }
}

fn bytes_in(p: &Partial) -> usize {
    p.came.values().map(|b| b.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(n: u64, key: bool, size: usize) -> Packed {
        Packed {
            codec: VP9,
            key,
            captured_us: n * 16_667,
            data: (0..size).map(|i| (i as u64 * 31 + n * 7) as u8).collect(),
        }
    }

    /// A pretend connection, stepped one millisecond at a time.
    struct Net {
        delay: u64,
        /// Drop every packet for which this says true.
        drop: Box<dyn FnMut(u64) -> bool>,
        /// Most bytes a millisecond; more queues up.
        cap: usize,
        /// Most bytes that wait there; what comes on top is lost.
        most: usize,
        credit: usize,
        /// Where the next run's time starts.
        t0: u64,
        queue: VecDeque<Vec<u8>>,
        there: VecDeque<(u64, Vec<u8>)>,
        back: VecDeque<(u64, Vec<u8>)>,
        n: u64,
    }

    impl Net {
        fn new(delay_ms: u64) -> Net {
            Net {
                delay: delay_ms * 1000,
                drop: Box::new(|_| false),
                cap: 1 << 30,
                most: 1 << 30,
                credit: 0,
                t0: 1_000_000,
                queue: VecDeque::new(),
                there: VecDeque::new(),
                back: VecDeque::new(),
                n: 0,
            }
        }
        fn step(&mut self, now: u64, o: &mut VideoOut, i: &mut VideoIn) {
            let rtt = self.delay * 2 + 1000;
            for p in o.packets(now) {
                let waiting: usize = self.queue.iter().map(Vec::len).sum();
                if waiting + p.len() <= self.most {
                    self.queue.push_back(p);
                }
            }
            self.credit = (self.credit + self.cap).min(self.cap.max(3000));
            while let Some(p) = self.queue.front() {
                if p.len() > self.credit {
                    break;
                }
                self.credit -= p.len();
                let p = self.queue.pop_front().unwrap();
                self.n += 1;
                if !(self.drop)(self.n) {
                    self.there.push_back((now + self.delay, p));
                }
            }
            while self.there.front().is_some_and(|(t, _)| *t <= now) {
                let p = self.there.pop_front().unwrap().1;
                assert!(i.packet(now, &p, Some(0)));
            }
            if let Some(r) = i.report(now, rtt) {
                self.back.push_back((now + self.delay, r));
            }
            while self.back.front().is_some_and(|(t, _)| *t <= now) {
                let r = Report::read(&self.back.pop_front().unwrap().1).unwrap();
                o.report(now, &r, rtt);
            }
        }
    }

    /// 60 frames a second for `secs`, the way the app does it: the size of
    /// each frame follows the speed asked for, and capturing is skipped
    /// while too much waits. Gives (frames sent, frames that came).
    fn run(
        net: &mut Net,
        o: &mut VideoOut,
        i: &mut VideoIn,
        secs: u64,
    ) -> (Vec<Packed>, Vec<Packed>) {
        let (mut sent, mut got) = (Vec::new(), Vec::new());
        let base = net.t0;
        net.t0 += secs * 1_000_000;
        for ms in 0..secs * 1000 {
            let now = base + ms * 1000;
            if ms % 17 == 0 && o.backlog_ms() < 100 {
                let key = o.take_key_request();
                let per = (o.bps() as usize / 8 / 59).max(200);
                let mut f = frame(ms, key, if key { per * 5 } else { per });
                f.captured_us = now;
                assert!(o.push(now, f.clone()));
                sent.push(f);
            }
            net.step(now, o, i);
            while let Some(f) = i.take() {
                got.push(f);
            }
        }
        (sent, got)
    }

    #[test]
    fn frames_come_out_whole_and_in_order() {
        let (mut o, mut i) = (VideoOut::new(1, 8_000_000, 20_000_000), VideoIn::default());
        let (sent, got) = run(&mut Net::new(2), &mut o, &mut i, 3);
        assert!(got.len() + 2 >= sent.len(), "{} {}", got.len(), sent.len());
        assert_eq!(got[..], sent[..got.len()]);
        assert_eq!(i.stats.lost, 0);
        assert_eq!(o.stats.resent, 0, "nothing was lost, so nothing is resent");
        assert_eq!(i.stats.key_asks, 1, "only the first key frame");
        // It speeds up while all goes well.
        assert!(o.bps() > 9_000_000, "{}", o.bps());
    }

    #[test]
    fn lost_packets_are_sent_again_without_a_new_key_frame() {
        let (mut o, mut i) = (VideoOut::new(1, 8_000_000, 8_000_000), VideoIn::default());
        let mut net = Net::new(5);
        net.drop = Box::new(|n| n % 50 == 7);
        let (sent, got) = run(&mut net, &mut o, &mut i, 4);
        assert!(got.len() + 4 >= sent.len(), "{} {}", got.len(), sent.len());
        assert_eq!(got[..], sent[..got.len()]);
        assert_eq!(sent.iter().filter(|f| f.key).count(), 1);
        assert!(o.stats.resent > 20);
        // 2% loss alone isn't a reason to slow down.
        assert!(o.bps() > 7_000_000, "{}", o.bps());
    }

    #[test]
    fn a_hole_too_long_to_mend_gets_a_new_key_frame() {
        let (mut o, mut i) = (VideoOut::new(1, 4_000_000, 4_000_000), VideoIn::default());
        let mut net = Net::new(3);
        // Nothing gets through for a good while.
        net.drop = Box::new(|n| (500..1200).contains(&n));
        let (sent, got) = run(&mut net, &mut o, &mut i, 6);
        assert!(sent.iter().filter(|f| f.key).count() >= 2);
        // It works again to the end, and every stretch starts at a key frame.
        assert_eq!(
            got.last().unwrap().captured_us / 100_000,
            sent.last().unwrap().captured_us / 100_000
        );
        let mut at = 0;
        for (k, f) in got.iter().enumerate() {
            let j = at
                + sent[at..]
                    .iter()
                    .position(|s| s == f)
                    .expect("a frame that was sent");
            assert!(
                k == 0 || j == at || f.key,
                "a frame without the one before it"
            );
            at = j + 1;
        }
    }

    #[test]
    fn a_thin_connection_slows_the_video_instead_of_queueing() {
        let (mut o, mut i) = (VideoOut::new(1, 12_000_000, 20_000_000), VideoIn::default());
        let mut net = Net::new(10);
        // 4 Mbit a second.
        net.cap = 500;
        run(&mut net, &mut o, &mut i, 8);
        assert!(o.bps() < 5_000_000, "{}", o.bps());
        let t0 = net.t0;
        let (_, got) = run(&mut net, &mut o, &mut i, 6);
        let got: Vec<_> = got.iter().filter(|f| f.captured_us >= t0).collect();
        // Most frames still come, and the line in the router stays short.
        assert!(got.len() > 200, "{}", got.len());
        let queued: usize = net.queue.iter().map(|p| p.len()).sum();
        assert!(queued / 500 < 250, "{queued} bytes waiting");
        assert!(i.lag_us() < 300_000, "{}", i.lag_us());
        // The line gets wide again: so does the video.
        let slow = o.bps();
        net.cap = 1 << 30;
        run(&mut net, &mut o, &mut i, 30);
        assert!(o.bps() > slow * 3 / 2, "{slow} {}", o.bps());
    }

    #[test]
    fn junk_and_hostile_packets_do_no_harm() {
        let mut i = VideoIn::default();
        assert!(!i.packet(1, &[], Some(0)));
        assert!(!i.packet(1, &[0; HEAD], Some(0)));
        assert!(!i.packet(1, &[0xff; HEAD + 5], Some(0)));
        assert!(!i.packet(1, &[1; HEAD + PIECE + 1], Some(0)));
        // Any bytes at all, from a small made-up random source.
        let mut x = 0x1234_5678_9abc_def0u64;
        let mut rnd = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for t in 0..200_000u64 {
            let n = HEAD + 1 + (rnd() as usize % 40);
            let mut b: Vec<u8> = (0..n).map(|_| rnd() as u8).collect();
            // Mostly the right shape, so it gets past the first checks.
            b[0] = (rnd() % 3) as u8;
            b[1] = VP9 << 4 | (rnd() % 2) as u8;
            b[2..6].copy_from_slice(&((rnd() % 5000) as u32).to_le_bytes());
            let pieces = 1 + (rnd() % 3) as u16;
            b[6..8].copy_from_slice(&(pieces - 1).to_le_bytes());
            b[8..10].copy_from_slice(&pieces.to_le_bytes());
            i.packet(t * 100, &b, Some(rnd() as i64));
            i.report(t * 100, rnd() % 1_000_000);
            assert!(i.waiting.len() <= MAX_WAITING);
            assert!(i.ready.len() <= MAX_READY);
            assert!(i.waiting_bytes <= MAX_WAITING_BYTES);
            assert_eq!(
                i.waiting_pieces,
                i.waiting.values().map(|p| p.pieces).sum::<usize>()
            );
            assert_eq!(
                i.waiting_bytes,
                i.waiting.values().map(bytes_in).sum::<usize>()
            );
        }
        // Reports: junk is refused, wild numbers are survived.
        assert!(Report::read(&[]).is_none());
        assert!(Report::read(&[9; 21]).is_none());
        let mut o = VideoOut::new(0, 5_000_000, 5_000_000);
        o.push(1, frame(0, true, 5000));
        for t in 0..20_000u64 {
            let r = Report {
                stream: 0,
                need_key: rnd() & 1 == 0,
                slow: rnd() & 1 == 0,
                expected: rnd() as u32,
                received: rnd() as u32,
                bytes: rnd() as u32,
                delay_ms: rnd() as u16,
                done: rnd() as u32,
                missing: (0..rnd() % 120)
                    .map(|_| {
                        (
                            (rnd() % 3) as u32,
                            if rnd() & 1 == 0 { ALL } else { rnd() as u16 },
                        )
                    })
                    .collect(),
            };
            assert_eq!(Report::read(&r.write()), Some(r.clone()));
            o.report(t * 1000, &r, rnd() % 100_000);
            o.packets(t * 1000);
            assert!((300_000..=5_000_000).contains(&o.bps()));
            assert!(o.again.len() <= 2 * MAX_PIECES);
        }
    }

    /// A piece as a sender who doesn't play fair writes it.
    fn piece(frame: u32, key: bool, piece: usize, pieces: usize) -> Vec<u8> {
        let mut b = vec![1, VP9 << 4 | key as u8];
        b.extend_from_slice(&frame.to_le_bytes());
        b.extend_from_slice(&(piece as u16).to_le_bytes());
        b.extend_from_slice(&(pieces as u16).to_le_bytes());
        b.resize(HEAD + PIECE, 0);
        b
    }

    #[test]
    fn wild_frame_numbers_and_unfinished_frames_cost_little() {
        let mut i = VideoIn::default();
        // Two frames as far apart as can be, the key frame last.
        for (a, b) in [(2_000_000_000, 0), (0, 2_000_000_000), (900, 0), (0, 900)] {
            i.start_over();
            let t = std::time::Instant::now();
            i.packet(5_000_000, &piece(a, false, 0, 2), Some(0));
            i.packet(5_000_000, &piece(b, true, 0, 2), Some(0));
            i.report(5_020_000, 10_000);
            assert!(t.elapsed().as_millis() < 50, "{a} {b}: {:?}", t.elapsed());
        }
        // Many frames, all but whole, and no key frame ever.
        let mut i = VideoIn::default();
        for p in 0..600 {
            for f in 0..MAX_WAITING as u32 {
                i.packet(6_000_000, &piece(f, false, p, MAX_PIECES), Some(0));
                assert!(i.waiting_bytes <= MAX_WAITING_BYTES);
            }
        }
        assert!(i.waiting_bytes > 0);
        i.report(9_000_000, 10_000);
        assert_eq!((i.waiting.len(), i.waiting_bytes), (0, 0));
    }

    #[test]
    fn a_watcher_that_keeps_asking_gets_no_more_than_its_share() {
        let bps = 8_000_000;
        let mut o = VideoOut::new(1, bps, bps);
        let ask = Report {
            stream: 1,
            need_key: false,
            slow: false,
            expected: 0,
            received: 0,
            bytes: 0,
            delay_ms: 0,
            done: 0,
            missing: (0..120).map(|k| (k % 60, ALL)).collect(),
        };
        let (mut sent, mut took) = (0, std::time::Duration::ZERO);
        for ms in 0..10_000u64 {
            let now = 1_000_000 + ms * 1000;
            // One second of video, then nothing but asking.
            if ms < 1000 && ms % 17 == 0 {
                o.push(now, frame(ms, ms == 0, 16_000));
            }
            let t = std::time::Instant::now();
            for _ in 0..20 {
                o.report(now, &ask, 0);
            }
            took += t.elapsed();
            sent += o.packets(now).iter().map(|p| p.len()).sum::<usize>();
        }
        // A second of video, and at most as much again and a half on top.
        assert!(sent < bps as usize / 8 * 3, "{sent} bytes");
        assert!(o.kept.is_empty(), "nothing is kept for ever");
        assert!(took.as_millis() < 2500, "{took:?}");
    }

    /// Every `every` ms the network holds everything back for `held` ms.
    fn stalls(every: u64, held: u64, secs: u64) -> u32 {
        let (mut o, mut i) = (VideoOut::new(1, 14_000_000, 32_000_000), VideoIn::default());
        let mut late: VecDeque<Vec<u8>> = VecDeque::new();
        for ms in 0..secs * 1000 {
            let now = 1_000_000 + ms * 1000;
            if ms % 17 == 0 && o.backlog_ms() < 100 {
                let key = o.take_key_request();
                let per = (o.bps() as usize / 8 / 59).max(200);
                o.push(now, frame(ms, key, if key { per * 5 } else { per }));
            }
            late.extend(o.packets(now));
            if ms % every >= held {
                for p in late.drain(..) {
                    i.packet(now, &p, Some(0));
                }
            }
            if let Some(r) = i.report(now, 4000) {
                o.report(now, &Report::read(&r).unwrap(), 4000);
            }
            while i.take().is_some() {}
        }
        o.bps()
    }

    #[test]
    fn hiccups_and_light_loss_dont_make_the_picture_small() {
        for (every, held) in [(1000, 80), (2000, 160), (5000, 80), (700, 60)] {
            let bps = stalls(every, held, 30);
            assert!(bps > 12_000_000, "{held} ms every {every} ms: {bps}");
        }
        for percent in [3, 5] {
            let (mut o, mut i) = (VideoOut::new(1, 14_000_000, 32_000_000), VideoIn::default());
            let mut net = Net::new(5);
            // 50 Mbit a second.
            net.cap = 6250;
            let mut x = 9u64;
            net.drop = Box::new(move |_| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (x >> 33) % 100 < percent
            });
            let (sent, got) = run(&mut net, &mut o, &mut i, 20);
            assert!(o.bps() > 12_000_000, "{percent}% lost: {}", o.bps());
            assert!(
                got.len() * 10 > sent.len() * 9,
                "{percent}%: {} of {}",
                got.len(),
                sent.len()
            );
        }
    }

    /// Weak Wi-Fi with 40 Mbit a second, that stands still 20 times a minute
    /// for up to half a second: what waited comes at once, and that isn't a
    /// line too thin for the picture.
    #[test]
    fn many_long_stalls_dont_make_the_picture_small() {
        let (mut o, mut i) = (VideoOut::new(1, 14_000_000, 24_000_000), VideoIn::default());
        let mut net = Net::new(2);
        let mut r = 12345u64;
        let mut next = move || {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            r
        };
        let stalls: Vec<(u64, u64)> = (0..40)
            .map(|_| {
                let a = next() % 120_000;
                (a, a + 40 + next() % 460)
            })
            .collect();
        let (mut sum, mut low) = (0, u32::MAX);
        for ms in 0..120_000u64 {
            let now = 1_000_000 + ms * 1000;
            let still = stalls.iter().any(|(a, b)| (*a..*b).contains(&ms));
            net.cap = if still { 0 } else { 5000 };
            if ms % 17 == 0 && o.backlog_ms() < 100 {
                let key = o.take_key_request();
                let per = (o.bps() as usize / 8 / 59).max(200);
                o.push(now, frame(ms, key, if key { per * 5 } else { per }));
            }
            net.step(now, &mut o, &mut i);
            while i.take().is_some() {}
            sum += o.bps() as u64;
            low = low.min(o.bps());
        }
        let mean = sum / 120_000;
        assert!(mean > 18_000_000 && low > 4_000_000, "{mean}, least {low}");
    }

    /// A line that gets thin and drops what's too much, not queueing it.
    #[test]
    fn a_line_that_drops_packets_isnt_kept_too_full() {
        for (before, after) in [(60, 12), (30, 15), (20, 8)] {
            let start = before * 1_000_000 / 2;
            let (mut o, mut i) = (VideoOut::new(1, start, 32_000_000), VideoIn::default());
            let mut net = Net::new(3);
            // 10 ms of waiting at most.
            (net.cap, net.most) = (before as usize * 125, before as usize * 1250);
            run(&mut net, &mut o, &mut i, 4);
            // The next pictures are still as big as before.
            (net.cap, net.most) = (after as usize * 125, after as usize * 1250);
            run(&mut net, &mut o, &mut i, 6);
            assert!(
                o.bps() < after * 1_300_000,
                "{before} to {after}: {}",
                o.bps()
            );
        }
    }

    /// Wi-Fi at the edge of its range loses now more, now less. Going slower
    /// doesn't help there, so the picture keeps most of its size.
    #[test]
    fn loss_that_goes_up_and_down_doesnt_make_the_picture_tiny() {
        let (mut o, mut i) = (VideoOut::new(1, 14_000_000, 32_000_000), VideoIn::default());
        let mut net = Net::new(3);
        net.cap = 12_500;
        let mut x = 9u64;
        net.drop = Box::new(move |n| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            // About every second another one.
            (x >> 33) % 100 < [26, 14, 27, 13, 24, 15][(n / 1500 % 6) as usize]
        });
        let mut sum = 0;
        for _ in 0..30 {
            run(&mut net, &mut o, &mut i, 1);
            sum += o.bps() / 30;
        }
        assert!(sum > 5_000_000, "{sum}");
    }

    /// The line gets thin just when a big key frame is on its way: that one
    /// isn't waited for, and the picture is soon back.
    #[test]
    fn a_short_bad_moment_doesnt_freeze_the_picture_for_long() {
        for dip in 0..10 {
            let (mut o, mut i) = (VideoOut::new(1, 20_000_000, 32_000_000), VideoIn::default());
            let mut net = Net::new(3);
            (net.cap, net.most) = (7500, 1_500_000);
            run(&mut net, &mut o, &mut i, 6);
            (net.cap, net.most) = (125 + dip * 12, 25_000 + dip * 2500);
            run(&mut net, &mut o, &mut i, 2);
            (net.cap, net.most) = (7500, 1_500_000);
            let back = net.t0;
            let (_, got) = run(&mut net, &mut o, &mut i, 4);
            let first = got.iter().find(|f| f.captured_us >= back).unwrap();
            let late = (first.captured_us - back) / 1000;
            assert!(late < 700, "{dip}: {late} ms");
        }
    }

    /// A page or desktop that hardly moves needs little speed, but after a
    /// bad moment it still gets its full size back.
    #[test]
    fn a_still_picture_gets_its_speed_back() {
        for start in [3_000_000, 14_000_000] {
            let (mut o, mut i) = (VideoOut::new(1, start, 32_000_000), VideoIn::default());
            let mut net = Net::new(3);
            for ms in 0..45_000u64 {
                let now = 1_000_000 + ms * 1000;
                net.cap = if (8000..9500).contains(&ms) {
                    60
                } else {
                    25_000
                };
                if ms % 400 == 0 && o.backlog_ms() < 100 {
                    let key = o.take_key_request();
                    o.push(now, frame(ms, key, if key { 90_000 } else { 9000 }));
                }
                net.step(now, &mut o, &mut i);
                while i.take().is_some() {}
            }
            assert!(o.bps() > 11_000_000, "from {start}: {}", o.bps());
        }
    }

    #[test]
    fn frames_that_only_say_they_are_big_cost_little() {
        let mut i = VideoIn::default();
        let t = std::time::Instant::now();
        for n in 0..100_000u32 {
            let mut b = piece(n % 400, false, MAX_PIECES - 1, MAX_PIECES);
            b.truncate(HEAD + 1);
            i.packet(5_000_000 + n as u64 * 20, &b, Some(0));
            i.report(5_000_000 + n as u64 * 20, 10_000_000);
            assert!(i.waiting_pieces <= MAX_WAITING_PIECES);
        }
        // Without optimizing, 5 us each on an ordinary PC; shared build
        // machines are much slower. Cost that grows with each piece would
        // take minutes.
        assert!(t.elapsed().as_secs() < 8, "{:?}", t.elapsed());
    }

    #[test]
    fn key_frames_cant_be_had_all_the_time() {
        let mut o = VideoOut::new(1, 8_000_000, 8_000_000);
        let mut keys = 0;
        for ms in 0..10_000u64 {
            let now = 1_000_000 + ms * 1000;
            if ms % 17 == 0 {
                let key = o.take_key_request();
                keys += key as u32;
                o.push(now, frame(ms, key, 3000));
            }
            let r = Report {
                stream: 1,
                need_key: true,
                slow: true,
                expected: 0,
                received: 0,
                bytes: 0,
                delay_ms: NO_DELAY,
                done: u32::MAX,
                missing: Vec::new(),
            };
            if ms % 5 == 0 {
                o.report(now, &r, 1000);
            }
            o.packets(now);
        }
        assert!(keys <= 26, "{keys}");
        assert!(o.watcher_slow());
    }

    /// Wi-Fi often hands several packets over at once: every report among
    /// them counts, as each asks for other pieces.
    #[test]
    fn reports_that_come_together_all_count() {
        let mut o = VideoOut::new(1, 20_000_000, 20_000_000);
        o.push(1_000_000, frame(0, true, 30 * PIECE));
        let mut out = 0;
        for ms in 0..60 {
            out += o.packets(1_000_000 + ms * 1000).len();
        }
        assert_eq!(out, 30);
        for piece in 0..30u16 {
            let r = Report {
                stream: 1,
                need_key: false,
                slow: false,
                expected: 30,
                received: 0,
                bytes: 0,
                delay_ms: 0,
                done: 0,
                missing: vec![(0, piece)],
            };
            o.report(1_200_000 + piece as u64 * 20, &r, 10_000);
        }
        let mut again = 0;
        for ms in 0..60 {
            again += o.packets(1_201_000 + ms * 1000).len();
        }
        assert_eq!(again, 30);
    }

    #[test]
    fn a_new_start_isnt_mixed_with_the_last_one() {
        let mut i = VideoIn::default();
        let mut a = VideoOut::new(5, 5_000_000, 5_000_000);
        a.push(1, frame(1, true, 3000));
        let old = a.packets(1);
        for p in &old {
            i.packet(1000, p, Some(0));
        }
        assert!(i.take().is_some());
        let mut b = VideoOut::new(6, 5_000_000, 5_000_000);
        b.push(2, frame(2, true, 3000));
        for p in b.packets(2) {
            i.packet(2000, &p, Some(0));
        }
        assert_eq!(i.take().unwrap().captured_us, 2 * 16_667);
        // Late packets of the first start change nothing.
        for p in &old {
            i.packet(3000, p, Some(0));
        }
        assert!(i.take().is_none());
        assert_eq!(i.stream, Some(6));
    }

    #[test]
    fn an_app_that_stops_taking_frames_uses_no_more_memory() {
        let (mut o, mut i) = (VideoOut::new(1, 8_000_000, 8_000_000), VideoIn::default());
        let mut net = Net::new(1);
        for ms in 0..10_000u64 {
            let now = 1_000_000 + ms * 1000;
            if ms % 17 == 0 {
                let key = o.take_key_request();
                o.push(now, frame(ms, key, 9000));
            }
            net.step(now, &mut o, &mut i);
            assert!(i.ready.len() <= MAX_READY);
        }
        // Taking them again works, from a key frame on.
        net.t0 = 12_000_000;
        while i.take().is_some() {}
        i.start_over();
        let (_, got) = run(&mut net, &mut o, &mut i, 1);
        assert!(got[0].key);
    }

    #[test]
    fn oversized_and_empty_frames_are_refused() {
        let mut o = VideoOut::new(1, 1_000_000, 1_000_000);
        assert!(!o.push(1, frame(0, true, 0)));
        assert!(!o.push(1, frame(0, true, PIECE * (MAX_PIECES + 1))));
        assert!(!o.push(1, frame(0, false, 100)), "no key frame went before");
        assert!(o.push(1, frame(0, true, 100)));
        assert!(o.push(1, frame(0, false, 100)));
    }
}
