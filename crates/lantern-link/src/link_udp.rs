// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! `UdpLink`: Lantern Link over plain network packets (UDP).
//!
//! It finds other PCs (by address, or by a hello to the whole home
//! network), pairs with a six-digit code, sends 5 ms sound blocks, puts
//! them back in order, fills gaps with silence and counts everything.
//!
//! The cryptography lives in a [`Lock`] (see `lock.rs`): with the real one
//! (`lantern_lock::NoiseLock`, SPAKE2 for the code and Noise for keys and
//! sessions) the code never goes over the network and every packet after
//! pairing is locked. Saved pairings come back through [`UdpLink::remember`],
//! so they last after the app closes. See docs/LINK.md for the design.
//!
//! It does measure the round trip and the difference between the two PCs'
//! clocks (small Ping and Pong messages), so the delay it reports is right
//! between two PCs too, and it holds back more or less sound depending on
//! how even the connection is. It only talks to this PC, the home network
//! and private networks (see `net::allowed`), and to ordinary internet
//! addresses only while `allow_internet` is on.
//!
//! Paired PCs can send video too (see `video.rs` and docs/VIDEO.md). It's
//! always locked, only goes to a PC that asked to see it, and only while
//! this PC offers it.
//!
//! And files (see `files.rs` and docs/FILES.md): always locked too, and only
//! saved after the person on the other PC said yes.
//!
//! Packet layout (all numbers little-endian):
//! `"LLNK"`, version (1), kind, sender id (16 bytes), then the body.

use crate::files::{Files, Side};
use crate::link_api::*;
use crate::lock::{Handshake, KEY_LEN, Lock, Pairing, PretendLock, ReplayWindow, Sealer};
use crate::video::{Packed, Report, VideoIn, VideoOut, VideoStats, What};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::{SocketAddr, UdpSocket};

/// Two measurements of the other PC's clock this far apart: it was set, or
/// that PC slept.
const CLOCK_JUMP_US: u64 = 1_000_000;

const MAGIC: &[u8; 4] = b"LLNK";
/// 2: packets locked with the lock in lock.rs (version 1 had the stand-in
/// pairing and is refused).
const VERSION: u8 = 2;
const HEADER: usize = 4 + 1 + 1 + 16;
/// How many blocks wait in the buffer before sound starts at first (10 ms).
/// It grows when the connection is uneven (see `Buffer::play`).
pub const TARGET_DEPTH: usize = 2;
/// The most the waiting amount grows to (200 ms), for rough connections.
pub const MAX_TARGET: usize = 40;
/// Most blocks kept waiting (500 ms); older ones are dropped (counted as late).
const MAX_DEPTH: usize = 100;
/// Blocks played smoothly before the waiting amount shrinks by one (3 s).
const CALM_BLOCKS: u64 = 600;
/// After the sound has run dry, it shrinks more slowly: the wait grows four
/// times after each pause, up to this (10 s). Stalls that keep coming are
/// remembered on their own (see `Jitter`).
const CALM_BLOCKS_MAX: u64 = 2_000;
/// Blocks above the target before one is dropped at once to catch up.
const TRIM_SLACK: usize = 12;
/// How often (in blocks played, 1 s) unneeded extra sound is trimmed.
const SETTLE_BLOCKS: u64 = 200;
/// The delay shown is about the last two seconds'.
const DELAY_BLOCKS: u64 = 400;
/// Longest run of missing blocks filled with silence (1 s). A bigger jump in
/// the sequence numbers skips straight to the next block that arrived, so a
/// broken or hostile sender can't make this PC play silence for days.
const MAX_GAP: u32 = 200;
/// How often paired copies measure the round trip, and report what they hear.
const PING_US: u64 = 250_000;
/// A delay is shown this long after the last sound it was measured on.
const DELAY_OLD_US: u64 = 2_000_000;
const REPORT_US: u64 = 1_000_000;
/// Round-trip measurements kept; the quickest is used for the clock difference.
const PING_KEEP: usize = 24;
/// Bits of the flag byte at the end of a ping, which says what the PC that
/// sent it takes from the PC it went to (bits it doesn't know are ignored).
/// This one: it takes unlocked sound (its "lock the sound" switch is off).
const PING_PLAIN_OK: u8 = 1;
/// This one: it plays the sound of the PC the ping went to, so that PC
/// should send it. Without it nothing is sent, so a PC set to Off or Send
/// only gets no sound at all.
const PING_WANTS: u8 = 2;
/// Set in the last pings to a PC that was switched off here: the connection
/// ends, the pairing stays. (Copies that don't know it see this PC go
/// quiet.)
const PING_OFF: u8 = 4;
/// This PC shows the video of the PC the ping went to.
const PING_WANTS_VIDEO: u8 = 8;
/// This PC can be offered files.
const PING_FILES: u8 = 16;
/// Files keep out of the way for this long after sound or video moved.
const LIVE_US: u64 = 2_000_000;
/// Longest time spent on sending files before everything else gets its turn.
const FILES_FOR: std::time::Duration = std::time::Duration::from_micros(1_500);
/// Sound is held back at most this many blocks (120 ms) to stay in step
/// with video, and only while video is shown.
const MAX_STEP: usize = 24;
/// How many looks in a row (one each 2 s) video has to be late for that.
const STEP_LOOKS: u8 = 4;
/// Sound and video this close (30 ms) count as in step.
const STEP_SLACK_US: u64 = 30_000;
/// Longest time packets are read before everything else gets its turn.
const POLL_FOR: std::time::Duration = std::time::Duration::from_millis(3);
/// How long unpacking and showing a frame takes, roughly.
const SHOW_US: u64 = 12_000;
/// Most video packets kept when the system's own queue is full.
const MAX_UNSENT: usize = 512;
/// Most sound packets kept then. Older ones would come too late to play.
const MAX_UNSENT_SOUND: usize = 32;
/// Most PCs kept in the list at once, so a flood of made-up PCs can't use up
/// memory. A PC that hasn't paired and has been quiet for STALE_US makes room.
const MAX_PEERS: usize = 32;
const STALE_US: u64 = 10_000_000;
/// Most PCs that may be part-way through pairing at once, so strangers on
/// the network can't fill the list with pairing asks.
const MAX_PENDING: usize = 4;
/// In a "no" to a typed code: this pairing is over. (Copies before this one
/// also had 1 and 3, for typing or sending the same code again.)
const NO_OVER: u8 = 2;
/// A paired PC heard this long without linking has forgotten this one.
const FORGOT_US: u64 = 8_000_000;
/// How long a code stays valid (5 minutes) before pairing quietly stops.
const PAIR_TIMEOUT_US: u64 = 300_000_000;
/// How often a pairing step is sent again until the other PC answers, in
/// case a packet went missing on the way.
const RESEND_US: u64 = 1_000_000;
/// How long a paired PC that said hello from a new address has to prove it's
/// the same one, or to ask to pair again. Over the internet, and through a
/// VPN on the other side of the world, the answer alone can take a second.
const PROVE_US: u64 = 3 * RESEND_US;
/// A PC waiting to pair stops counting toward MAX_PENDING once it has been
/// quiet this long.
const PENDING_QUIET_US: u64 = 10_000_000;
/// Least time between two answers to session starts from one PC.
const ANSWER_GAP_US: u64 = 20_000;
/// A session that has carried nothing this long (3 s; paired PCs ping each
/// other four times a second) is dropped and a new one started, so a broken
/// session (an old start played back, or two starts that crossed) never
/// leaves the two PCs stuck. The saved key stays.
const SESSION_QUIET_US: u64 = 3 * RESEND_US;
/// While the session carried something this recently (1 s), a session
/// start from a new address is refused, so an old start played back from
/// elsewhere can't take over a working session. A PC that really moved is
/// taken a moment later, once its old address has gone quiet.
const MOVE_QUIET_US: u64 = 4 * PING_US;
/// After the lock turns down a session start from an address, further
/// starts from that address are ignored this long (1 s), so a stream of
/// junk starts can't keep this PC busy with key exchanges. Starts from
/// other addresses (the real PC's) are still read at once.
const START_HOLD_US: u64 = 1_000_000;
/// Most addresses held back at once; the oldest is let go first.
const MAX_HELD_STARTS: usize = 64;
/// Most session starts the lock is asked to check in one second from new
/// addresses, all together. A stream of junk starts from ever-changing
/// addresses then costs at most this many key exchanges a second, so it
/// can't freeze the app or its sound. Starts from the PC's known address
/// don't count and are never held back by it (the answer gap already
/// limits them), so a flood can't lock the real PC out.
const MAX_STARTS_PER_SEC: u32 = 24;
/// Least time between two answers to copies of another version (0.5 s).
const VERSION_ANSWER_GAP_US: u64 = 500_000;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Hello = 1,
    HelloBack = 2,
    PairAsk = 3,
    PairProof = 4,
    PairOk = 5,
    PairNo = 6,
    /// Locked only.
    Forget = 7,
    /// Locked, or unlocked at home when both PCs turned the lock off.
    Audio = 8,
    /// Locked only.
    Ping = 9,
    Pong = 10,
    Report = 11,
    PairDone = 12,
    SessionInit = 13,
    SessionReply = 14,
    /// A locked message: counter, then the sealed kind and body.
    Sealed = 15,
    /// Locked only: a piece of a video frame, and what the receiver says
    /// about the video it gets.
    Video = 16,
    VideoReport = 17,
    /// Locked only: everything about files (see `files.rs`).
    Files = 18,
}

impl Kind {
    fn from(b: u8) -> Option<Kind> {
        Some(match b {
            1 => Kind::Hello,
            2 => Kind::HelloBack,
            3 => Kind::PairAsk,
            4 => Kind::PairProof,
            5 => Kind::PairOk,
            6 => Kind::PairNo,
            7 => Kind::Forget,
            8 => Kind::Audio,
            9 => Kind::Ping,
            10 => Kind::Pong,
            11 => Kind::Report,
            12 => Kind::PairDone,
            13 => Kind::SessionInit,
            14 => Kind::SessionReply,
            15 => Kind::Sealed,
            16 => Kind::Video,
            17 => Kind::VideoReport,
            18 => Kind::Files,
            _ => return None,
        })
    }

    /// Kinds that may travel inside a locked message.
    fn sealed_inside(self) -> bool {
        matches!(
            self,
            Kind::Forget
                | Kind::Audio
                | Kind::Ping
                | Kind::Pong
                | Kind::Report
                | Kind::Video
                | Kind::VideoReport
                | Kind::Files
        )
    }
}

/// Test helper: make the network misbehave on purpose when sending sound.
#[derive(Debug, Clone, Default)]
pub struct Weather {
    /// Drop one block in every this many (0 = none).
    pub drop_every: u32,
    /// Send blocks in swapped pairs (1 before 0, 3 before 2, ...).
    pub swap_pairs: bool,
    /// Send one block in every this many twice (0 = none).
    pub duplicate_every: u32,
}

/// The sound waiting to be played from one PC, kept in order.
pub(crate) struct Buffer {
    next: Option<u32>,
    blocks: BTreeMap<u32, Block>,
    playing: bool,
    pub(crate) stats: LinkStats,
    /// Blocks the shown delay is averaged over so far (see DELAY_BLOCKS).
    delay_count: u64,
    /// Blocks to hold back before playing; adapts to the connection.
    target: usize,
    /// Blocks played since the last time the sound ran dry.
    calm: u64,
    /// Smooth blocks needed before holding back shrinks by one.
    calm_needed: u64,
    /// When this stretch of playing started, and blocks played since.
    run_start: u64,
    run_played: u64,
    /// Fewest blocks waiting since the last check, and plays since then.
    low: usize,
    since_check: u64,
    /// How unevenly sound arrives: the trip time of each block, compared
    /// with the quickest trip lately. Kept in one-minute pieces.
    jitter: Jitter,
    /// Blocks played since holding back was last raised for a late block.
    since_raise: u64,
    /// Turns still to wait (playing nothing) after holding back was raised.
    stall: u64,
    /// When the next block is due on this PC's clock (see `play_due`), and
    /// 0 while nothing is playing.
    due: u64,
    /// When it last ran dry, and the wait and calm needed before that.
    dry: Option<(u64, usize, u64)>,
    /// Turns to stretch a little, because hardly any sound is waiting.
    stretch: u64,
    /// Never hold back less than this (raised to stay in step with video).
    least: usize,
    /// The delay of the sound being played now (µs), and when it last was.
    delay_now: f64,
    played_at: u64,
}

/// One block is left out: the next one starts as that one would have and
/// turns into itself on the way, so the sound has no edge where it was cut.
fn blend(left_out: &Block, next: &mut Block) {
    let frames = (next.samples.len() / 2).max(1) as f32;
    for (i, (n, o)) in (next.samples.iter_mut()).zip(&left_out.samples).enumerate() {
        let part = (i / 2) as f32 / frames;
        *n = (f32::from(*o) * (1.0 - part) + f32::from(*n) * part).round() as i16;
    }
}

/// How far behind playing may get and still catch up block by block (100 ms).
const CATCH_UP_US: u64 = 20 * BLOCK_US;
/// Sound that comes back later than this after running dry (0.5 s) had been
/// stopped or was cut off: more than any wait here could have covered, so it
/// says nothing about how much to hold back.
const STOPPED_US: u64 = 500_000;
/// One block's time more, spread over this many blocks (0.5 s): a sender
/// whose clock runs a little slow then never runs this PC dry.
const STRETCH_BLOCKS: u64 = 100;

/// How long a stall is remembered, in blocks (two minutes), and how close
/// together late blocks count as one stall (1 s). Wi-Fi tends to stall now and
/// then, and a pause in the sound is worse than a little more delay.
const REMEMBER_BLOCKS: u64 = 24_000;
const ONE_STALL: u64 = 200;
/// How much of the longest stall is waited for again (60 ms), and of the next
/// one (100 ms): one bad moment would otherwise put a long delay on everything
/// said in the minutes after it. Three a minute are waited for in full.
const ONE_STALL_US: u64 = 60_000;
const TWO_STALLS_US: u64 = 100_000;

/// Measures how unevenly blocks arrive, from their trip times.
#[derive(Default)]
struct Jitter {
    /// Quickest trip (µs) this piece and the last, over ~10 s pieces.
    base: [Option<i64>; 2],
    base_count: u64,
    /// Blocks so far, and the stalls lately: when each began, and its slowest
    /// trip above the quickest (µs). At most one a second.
    count: u64,
    stalls: VecDeque<(u64, u64)>,
    needed: usize,
    /// The longest stall since the PCs connected (µs), for the report.
    longest: u64,
}

impl Jitter {
    fn add(&mut self, transit: i64) {
        let b = &mut self.base[0];
        *b = Some(b.map_or(transit, |x| x.min(transit)));
        self.base_count += 1;
        if self.base_count >= 2000 {
            self.base = [None, self.base[0]];
            self.base_count = 0;
        }
        let base = self.base.iter().flatten().min().copied().unwrap_or(transit);
        let late = transit.saturating_sub(base).max(0) as u64;
        self.longest = self.longest.max(late);
        self.count += 1;
        // Looked at again once a second too: "the last minute" moves on.
        let mut changed = self.count.is_multiple_of(ONE_STALL);
        if late > BLOCK_US {
            match self.stalls.back_mut() {
                Some((at, most)) if self.count - *at < ONE_STALL => {
                    changed = late > *most;
                    *most = late.max(*most);
                }
                _ => {
                    self.stalls.push_back((self.count, late));
                    changed = true;
                }
            }
        }
        while let Some((at, _)) = self.stalls.front()
            && self.count - at > REMEMBER_BLOCKS
        {
            self.stalls.pop_front();
        }
        if changed {
            let nth = |since: u64, n: usize| {
                let lately = |(at, _): &&(u64, u64)| self.count - at <= since;
                let mut all: Vec<u64> = self.stalls.iter().filter(lately).map(|s| s.1).collect();
                all.sort_unstable_by(|a, b| b.cmp(a));
                all.get(n).copied().unwrap_or(0)
            };
            let worst = nth(REMEMBER_BLOCKS, 0)
                .min(ONE_STALL_US)
                .max(nth(REMEMBER_BLOCKS, 1).min(TWO_STALLS_US))
                .max(nth(REMEMBER_BLOCKS / 2, 2));
            self.needed = worst.div_ceil(BLOCK_US) as usize + 1;
        }
    }

    /// Blocks to hold back so a block that comes as late as lately, again
    /// and again, still makes its turn.
    fn blocks_needed(&self) -> usize {
        self.needed.clamp(TARGET_DEPTH, MAX_TARGET)
    }
}

impl Default for Buffer {
    fn default() -> Buffer {
        let mut b = Buffer {
            next: None,
            blocks: BTreeMap::new(),
            playing: false,
            stats: LinkStats::default(),
            delay_count: 0,
            target: TARGET_DEPTH,
            calm: 0,
            calm_needed: CALM_BLOCKS,
            run_start: 0,
            run_played: 0,
            low: usize::MAX,
            since_check: 0,
            jitter: Jitter::default(),
            since_raise: u64::MAX,
            stall: 0,
            due: 0,
            dry: None,
            stretch: 0,
            least: TARGET_DEPTH,
            delay_now: 0.0,
            played_at: 0,
        };
        b.stats.buffer_ms = b.target_ms();
        b
    }
}

impl Buffer {
    #[cfg(test)]
    fn push(&mut self, b: Block) {
        self.push_at(b, None)
    }

    /// Hold back more sound from now on: while playing, wait (play nothing)
    /// for the extra blocks, so the extra really builds up.
    fn raise_target(&mut self, to: usize) {
        let to = to.min(MAX_TARGET);
        if to <= self.target {
            return;
        }
        if self.playing {
            self.stall += (to - self.target) as u64;
        }
        self.target = to;
        self.calm = 0;
        self.stats.buffer_ms = self.target_ms();
    }

    /// Add a block that arrived at `arrived` on this PC's clock, from a PC
    /// whose clock is `offset` ahead of this one's.
    fn push_at(&mut self, b: Block, arrived: Option<(u64, i64)>) {
        if let Some((now, offset)) = arrived {
            // Saturating: a broken or hostile sender may put any time here.
            let transit = (now as i64).saturating_sub((b.sent_us as i64).saturating_sub(offset));
            self.jitter.add(transit);
            self.stats.stalls = self.jitter.stalls.len() as u64;
            self.stats.stall_ms_max = self.jitter.longest as f64 / 1000.0;
            let need = self.jitter.blocks_needed();
            self.raise_target(need);
        }
        if let Some(n) = self.next {
            if b.seq < n {
                // Its turn has passed, or the sender started a new stream.
                if n - b.seq > 1000 {
                    self.restart();
                } else {
                    // It came after its turn: the connection is more uneven
                    // than the buffer allowed for, so hold back a bit more.
                    self.stats.late += 1;
                    self.calm = 0;
                    if self.since_raise >= 40 {
                        self.raise_target(self.target + 1);
                        self.since_raise = 0;
                    }
                    return;
                }
            } else if b.seq - n > 1000 {
                self.restart();
            }
        }
        if self.blocks.contains_key(&b.seq) {
            self.stats.duplicates += 1;
            return;
        }
        self.stats.received += 1;
        self.blocks.insert(b.seq, b);
        while self.blocks.len() > MAX_DEPTH {
            if let Some((k, _)) = self.blocks.pop_first() {
                self.stats.late += 1;
                // Its turn is gone: don't count it again as lost when
                // playing reaches it.
                if self.next.is_some_and(|n| n <= k) {
                    self.next = Some(k.wrapping_add(1));
                }
            }
        }
    }

    /// Start measuring the delay again (the clocks it's measured with moved).
    fn forget_delay(&mut self) {
        self.delay_count = 0;
        self.stats.delay_ms_avg = 0.0;
        self.stats.delay_ms_max = 0.0;
    }

    fn target_ms(&self) -> f64 {
        (self.target as u64 * BLOCK_US) as f64 / 1000.0
    }

    fn restart(&mut self) {
        // Blocks that came but will never be played.
        self.stats.late += self.blocks.len() as u64;
        self.blocks.clear();
        self.next = None;
        self.playing = false;
        self.due = 0;
    }

    /// A new session: the connection may be another one altogether (a cable
    /// instead of Wi-Fi, a PC that restarted), so what was learned about the
    /// old one is forgotten and the wait starts small again.
    fn fresh(&mut self) {
        self.restart();
        self.target = TARGET_DEPTH;
        self.calm = 0;
        self.calm_needed = CALM_BLOCKS;
        self.low = usize::MAX;
        self.since_check = 0;
        self.jitter = Jitter::default();
        self.since_raise = u64::MAX;
        self.stall = 0;
        self.stretch = 0;
        self.dry = None;
        self.stats.buffer_ms = self.target_ms();
    }

    /// The next block if its time has come, at the sound's real speed: one
    /// each 5 ms however often this is asked, and a few at once only to catch
    /// up after a short hold-up. Emptying the buffer as fast as sound arrives
    /// instead would pass every unevenness of the network on to the speakers,
    /// and a wait that grew once would never shrink.
    pub(crate) fn play_due(&mut self, now: u64, offset: i64) -> Option<Block> {
        if self.due == 0
            || now.saturating_sub(self.due) > CATCH_UP_US
            || self.due > now + CATCH_UP_US
        {
            self.due = now;
        }
        while now >= self.due {
            let b = self.play(now, offset);
            if !self.playing {
                // Filling up: it starts the moment enough has come.
                self.due = 0;
                return None;
            }
            self.due += BLOCK_US;
            if self.stretch > 0 {
                self.stretch -= 1;
                self.due += BLOCK_US / STRETCH_BLOCKS;
            }
            if b.is_some() {
                return b;
            }
        }
        None
    }

    /// The next block to play, at `now` on this PC's clock. `offset` is the
    /// sending PC's clock minus this one's, once measured.
    pub(crate) fn play(&mut self, now: u64, offset: i64) -> Option<Block> {
        if !self.playing {
            if let Some((at, target, calm_needed)) = self.dry
                && !self.blocks.is_empty()
            {
                self.dry = None;
                if now.saturating_sub(at) > STOPPED_US {
                    self.target = target.max(TARGET_DEPTH);
                    self.calm_needed = calm_needed;
                    self.stats.buffer_ms = self.target_ms();
                }
            }
            if self.blocks.len() < self.target {
                return None;
            }
            let first = *self.blocks.keys().next().unwrap();
            // Blocks skipped while the buffer was refilling never arrived.
            if let Some(n) = self.next
                && first > n
            {
                self.stats.lost += (first - n) as u64;
            }
            self.next = Some(first);
            self.playing = true;
            self.stall = 0;
            self.run_start = now;
            self.run_played = 0;
        }
        if self.stall > 0 {
            self.stall -= 1;
            return None;
        }
        // More sound is waiting than needed: skip one block to catch up, and
        // count it. Right away when far too much piled up; otherwise once a
        // second if the extra was never needed (the sender's clock runs a
        // little fast, or this PC was busy for a moment).
        self.low = self.low.min(self.blocks.len());
        self.since_check += 1;
        let mut skip = self.blocks.len() > self.target + TRIM_SLACK;
        if self.since_check >= SETTLE_BLOCKS {
            skip |= self.low > self.target + 1;
            // Never more than this one waiting: the sender's clock runs a
            // little slow, or its sound comes later than it did.
            if self.low <= 1 {
                self.stretch = STRETCH_BLOCKS;
            }
            self.low = usize::MAX;
            self.since_check = 0;
        }
        let n = self.next.unwrap();
        let mut skipped = None;
        if skip && let Some(b) = self.blocks.remove(&n) {
            self.stats.trimmed += 1;
            self.next = Some(n.wrapping_add(1));
            skipped = Some(b);
        }
        let n = self.next.unwrap();
        // Blocks from before this turn can never be played (the sender
        // jumped back): drop them.
        if self.blocks.first_key_value().is_some_and(|(k, _)| *k < n) {
            let keep = self.blocks.split_off(&n);
            self.stats.late += self.blocks.len() as u64;
            self.blocks = keep;
        }
        // A long jump ahead: skip to the next block that came.
        if let Some((&k, _)) = self.blocks.first_key_value()
            && k - n > MAX_GAP
        {
            self.stats.lost += (k - n) as u64;
            self.next = Some(k);
        }
        let n = self.next.unwrap();
        if let Some(mut b) = self.blocks.remove(&n) {
            if let Some(old) = skipped {
                blend(&old, &mut b);
            }
            self.next = Some(n.wrapping_add(1));
            self.stats.played += 1;
            self.run_played += 1;
            self.calm += 1;
            self.since_raise = self.since_raise.saturating_add(1);
            if self.calm >= self.calm_needed
                && self.target > self.least.max(self.jitter.blocks_needed())
            {
                // Smooth for a while: hold back less, in bigger steps while
                // it's far more than needed.
                let need = self.least.max(self.jitter.blocks_needed());
                self.target -= (self.target - need).div_ceil(4);
                self.calm = 0;
                self.stats.buffer_ms = self.target_ms();
            }
            // When the sender made it, on this PC's clock.
            let sent_here = b.sent_us as i128 - offset as i128;
            let d = ((now as i128 - sent_here).max(0) as f64) / 1000.0;
            // The delay lately, not since the PCs connected: that average
            // would still show a bad moment an hour later.
            self.delay_count = (self.delay_count + 1).min(DELAY_BLOCKS);
            self.stats.delay_ms_avg += (d - self.stats.delay_ms_avg) / self.delay_count as f64;
            self.stats.delay_ms_max = self.stats.delay_ms_max.max(d);
            self.delay_now = if self.played_at == 0 {
                d * 1000.0
            } else {
                self.delay_now + (d * 1000.0 - self.delay_now) * 0.05
            };
            self.played_at = now.max(1);
            return Some(b);
        }
        if self.blocks.is_empty() {
            // Ran dry: pause, and hold back more before starting again, since
            // the connection is less even than the buffer allowed for.
            self.stats.underruns += 1;
            self.playing = false;
            // Only when sound was being played at its real speed: a caller
            // emptying the buffer all at once (catching up, or a test) says
            // nothing about the connection.
            let real_pace = now.saturating_sub(self.run_start) * 2 >= self.run_played * BLOCK_US;
            if real_pace {
                self.calm = 0;
                self.dry = Some((now, self.target, self.calm_needed));
                self.target = (self.target + 2).min(MAX_TARGET);
                self.calm_needed = (self.calm_needed * 4).min(CALM_BLOCKS_MAX);
                self.stats.buffer_ms = self.target_ms();
            }
            return None;
        }
        // This block never came but later ones did: play silence in its place.
        self.stats.lost += 1;
        self.next = Some(n.wrapping_add(1));
        Some(Block::silence(n))
    }
}

/// One attempt at pairing on the PC showing the code. Its code is good for
/// one try: whatever comes back, right or wrong, uses it up.
struct Show {
    ask: [u8; 8],
    pairing: Box<dyn Pairing>,
    first: Vec<u8>,
    /// The proof that was accepted and the answer sent back, so a repeated
    /// proof (our answer went missing) gets the same answer.
    answered: Option<(Vec<u8>, Vec<u8>)>,
}

/// The other PC asked to pair and shows a code here.
struct Asked {
    ask: [u8; 8],
    first: Vec<u8>,
    /// Once a code is typed: the lock's pairing and the proof sent. There's
    /// one proof per ask, since each lets the other PC check one guess.
    typed: Option<(Box<dyn Pairing>, Vec<u8>)>,
}

/// A locked session with a paired PC.
struct Session {
    sealer: Box<dyn Sealer>,
    /// Counter for the next packet sent; never used twice in a session.
    counter: u64,
    window: ReplayWindow,
}

/// A paired PC that says hello, but doesn't link.
struct OnlyHello {
    since: u64,
    last: u64,
    from: SocketAddr,
}

/// An address a paired PC may have moved to, and the session start sent
/// there to find out.
struct Maybe {
    addr: SocketAddr,
    /// The start sent there: its stamp and the lock's handshake.
    start: Option<(u64, Box<dyn Handshake>)>,
    sent: u64,
}

struct Peer {
    info: PeerInfo,
    addr: SocketAddr,
    /// The other PC's key, saved once pairing proved it knew the code.
    /// Sessions only start with this key.
    key: Option<[u8; KEY_LEN]>,
    show: Option<Show>,
    asked: Option<Asked>,
    /// The ask that the current pairing came from, so a late copy of it
    /// isn't taken as a new ask.
    paired_ask: Option<[u8; 8]>,
    /// The last ask that ended in a wrong code: copies of it that still come
    /// are not a new ask, and proofs for it are told "no" again.
    failed_ask: Option<[u8; 8]>,
    /// On the typing side, the last pairing message, sent again until a
    /// session shows the other PC got it.
    confirm: Option<Vec<u8>>,
    /// When pairing started, and when the last pairing step was sent.
    pair_started: u64,
    last_resend: u64,
    session: Option<Session>,
    /// A session this PC started: its stamp and the lock's handshake.
    handshake: Option<(u64, Box<dyn Handshake>)>,
    hs_sent: u64,
    /// Where a hello in this paired PC's name came from, if not its known
    /// address. Only a hello: anyone can send one, so nothing moves there
    /// until the lock proves it's the same PC.
    maybe: Option<Maybe>,
    /// Where an answer to a hello of ours last came from in this paired PC's
    /// name, and when. Unproven, like `maybe`.
    answered_at: Option<(SocketAddr, u64)>,
    my_stamp: u64,
    /// The newest session start accepted from the other PC, and the reply
    /// sent, in case it went missing.
    their_stamp: u64,
    reply_cache: Option<(u64, Vec<u8>)>,
    last_answer: u64,
    /// When the session was set up, or last carried a new locked packet.
    opened: u64,
    /// The other PC said it takes unlocked sound (its own switch is off).
    plain_ok: bool,
    /// The other PC said it plays this PC's sound (see `PING_WANTS`). No
    /// sound goes to it until it says so.
    wants: bool,
    /// The other PC switched this one off: it isn't gone, and won't answer
    /// until it's switched on again there.
    off_there: bool,
    /// Paired, but it only says hello and doesn't link: since when, and where
    /// and when it last said so.
    only_hello: Option<OnlyHello>,
    buffer: Buffer,
    /// The video formats it can show (0: it can't show video), whether it
    /// shows this PC's video now, and what it offers to show here. All from
    /// its locked pings.
    video_codecs: u8,
    /// It said so in this session: 0 then means an older version.
    said_video: bool,
    wants_video: bool,
    /// It can be offered files.
    takes_files: bool,
    offers: Option<What>,
    /// What this PC offers it, and the video going each way.
    my_offer: Option<What>,
    video_out: Option<VideoOut>,
    video_stream: u8,
    video_in: VideoIn,
    /// When sound was last checked against the video.
    step_at: u64,
    /// At how many looks in a row until now the video was later than the
    /// sound, and the least it was late by its clock (µs).
    video_slower: (u8, u64),
    /// Recent (round trip, clock difference) measurements, in microseconds.
    pings: Vec<(u64, i64)>,
    last_ping: u64,
    last_report: u64,
    /// What the other PC last said about the sound we send it.
    remote: Option<LinkStats>,
    /// When this PC was last heard from, on this copy's clock. Once it has
    /// a saved key, only packets its key proved count (a session start the
    /// lock took, or a locked packet), so packets faked with its id and
    /// address can't make it look connected.
    heard: u64,
    /// A session start older than the last one taken was taken from the
    /// PC's known address (it restarted with its clock behind, see
    /// SessionInit). Allowed once until a locked packet proves the session,
    /// so one recorded start played back can't be taken again and again.
    came_back_used: bool,
}

impl Peer {
    fn new(info: PeerInfo, addr: SocketAddr) -> Peer {
        Peer {
            info,
            addr,
            key: None,
            show: None,
            asked: None,
            paired_ask: None,
            failed_ask: None,
            confirm: None,
            pair_started: 0,
            last_resend: 0,
            session: None,
            handshake: None,
            hs_sent: 0,
            maybe: None,
            answered_at: None,
            my_stamp: 0,
            their_stamp: 0,
            reply_cache: None,
            last_answer: 0,
            opened: 0,
            plain_ok: false,
            wants: false,
            off_there: false,
            only_hello: None,
            buffer: Buffer::default(),
            video_codecs: 0,
            said_video: false,
            wants_video: false,
            takes_files: false,
            offers: None,
            my_offer: None,
            video_out: None,
            video_stream: random_bytes::<1>()[0],
            video_in: VideoIn::default(),
            step_at: 0,
            video_slower: (0, 0),
            pings: Vec::new(),
            last_ping: 0,
            last_report: 0,
            remote: None,
            heard: 0,
            came_back_used: false,
        }
    }

    /// The other PC's clock minus this one's, from the quickest round trip
    /// (the one least thrown off by the network). 0 until measured.
    fn offset(&self) -> i64 {
        self.pings
            .iter()
            .min_by_key(|(rtt, _)| *rtt)
            .map(|(_, o)| *o)
            .unwrap_or(0)
    }

    fn reset_sound(&mut self) {
        self.buffer = Buffer::default();
        self.remote = None;
    }

    /// A new session with the other PC: what it takes is asked again (it
    /// may have restarted with other choices), so nothing goes to it until
    /// its first ping, and this PC pings it at once.
    fn new_session(&mut self) {
        self.off_there = false;
        self.wants = false;
        self.plain_ok = false;
        self.takes_files = false;
        self.last_ping = 0;
        self.forget_video();
    }

    /// Nothing is known any more about the video each PC wants or offers.
    /// What this PC offers stays, for when the other PC asks again.
    fn forget_video(&mut self) {
        self.wants_video = false;
        self.offers = None;
        self.video_codecs = 0;
        self.said_video = false;
        self.video_out = None;
        self.video_in = VideoIn::default();
        self.buffer.least = TARGET_DEPTH;
    }

    /// The quickest recent round trip, in µs.
    fn rtt(&self) -> u64 {
        self.pings.iter().map(|(r, _)| *r).min().unwrap_or(50_000)
    }

    /// Sound from this PC is playing right now.
    fn sound_plays(&self, now: u64) -> bool {
        self.buffer.played_at != 0 && now.saturating_sub(self.buffer.played_at) < 500_000
    }

    /// Hold sound back a little while video that arrives later than it is
    /// shown, so lips and voices match. Looked at every two seconds, and
    /// left alone when the two are close.
    ///
    /// Waiting makes a gap in the sound, so it only does when the pictures
    /// have been late for STEP_LOOKS looks in a row, and only as much as they
    /// were at least: a PC that's busy for a few seconds now and then would
    /// otherwise stop the sound each time and keep it late in between.
    fn keep_in_step(&mut self, now: u64) {
        if now.saturating_sub(self.step_at) < 2_000_000 {
            return;
        }
        self.step_at = now;
        let (looks, least_late) = std::mem::take(&mut self.video_slower);
        let usual = self.video_in.usual_lag_us();
        if !self.video_in.live(now) {
            self.buffer.least = TARGET_DEPTH;
            return;
        }
        if !self.sound_plays(now) {
            return;
        }
        let Some(video) = usual.map(|v| v + SHOW_US) else {
            return;
        };
        let sound = self.buffer.delay_now.max(0.0) as u64;
        if video > sound + STEP_SLACK_US {
            let late = if looks == 0 {
                video
            } else {
                video.min(least_late)
            };
            if looks + 1 < STEP_LOOKS {
                self.video_slower = (looks + 1, late);
                return;
            }
            let more = (late.saturating_sub(sound) / BLOCK_US) as usize;
            let to = (self.buffer.target + more).min(MAX_STEP);
            if to > self.buffer.target {
                self.buffer.least = to;
                self.buffer.raise_target(to);
            }
        } else if sound > video + STEP_SLACK_US {
            // Held back more than the video needs now: let it come down.
            self.buffer.least = (self.buffer.least - 1).max(TARGET_DEPTH);
        }
    }

    /// Paired and talking: a saved key and a session with it.
    fn ready(&self) -> bool {
        self.key.is_some() && self.session.is_some()
    }

    /// Part-way through pairing (asking, showing, or waiting for the
    /// session that finishes it).
    fn pending(&self) -> bool {
        self.show.is_some()
            || self.asked.is_some()
            || (self.confirm.is_some() && self.session.is_none())
    }

    /// Stop any pairing in progress (a saved key from before stays).
    /// The state it goes back to when a pairing ends without a new key.
    fn resting(&self) -> PeerState {
        if self.ready() {
            PeerState::Paired
        } else {
            PeerState::Found
        }
    }

    fn stop_pairing(&mut self) {
        // A code typed for it over there still gets its "no".
        if let Some(s) = self.show.take() {
            self.failed_ask = Some(s.ask);
        }
        // "Not now" holds: the other PC keeps sending this ask while it
        // shows its code, and that must not bring the question back.
        if let Some(a) = self.asked.take() {
            self.failed_ask = Some(a.ask);
        }
        self.confirm = None;
    }

    /// End the session, and keep the key.
    fn hang_up(&mut self) {
        self.session = None;
        self.handshake = None;
        self.maybe = None;
        self.reply_cache = None;
        self.wants = false;
        self.forget_video();
        self.reset_sound();
    }

    /// Drop the saved key and session: not paired any more.
    fn unpair(&mut self) {
        self.stop_pairing();
        self.key = None;
        self.session = None;
        self.handshake = None;
        self.maybe = None;
        self.paired_ask = None;
        self.their_stamp = 0;
        self.reply_cache = None;
        self.plain_ok = false;
        self.wants = false;
        self.my_offer = None;
        self.forget_video();
        self.pings.clear();
        self.reset_sound();
        self.info.state = PeerState::Found;
    }
}

/// Lantern Link over UDP. See the top of this file for what it does and
/// doesn't do yet.
pub struct UdpLink {
    id: LinkId,
    name: String,
    sock: UdpSocket,
    lock: Box<dyn Lock>,
    peers: HashMap<LinkId, Peer>,
    /// The codes typed here lately, and when: none is sent twice.
    used_codes: Vec<(String, u64)>,
    /// Pairing answers the lock checked this second (see `budget`).
    pair_budget: (u64, u32),
    totals: LinkTotals,
    pub weather: Weather,
    held: Option<(SocketAddr, Vec<u8>)>,
    events: Vec<LinkEvent>,
    /// Test helper: pretend this copy's clock is off by this much.
    pub clock_skew_us: i64,
    /// Also talk to ordinary internet addresses (a PC in another home).
    /// Off unless the user turned on Link with a PC somewhere else.
    allow_internet: bool,
    /// Talk to PCs on the home network and private networks (on unless the
    /// app turns home linking off; see `set_allow_home`).
    allow_home: bool,
    /// Lock sound on the home network too (on unless the user turned it
    /// off). Sound over the internet is always locked.
    lock_sound: bool,
    /// The paired PCs whose sound this copy plays, told to them in every
    /// ping. `None` until the app first says (see `set_wants_sound`): such
    /// a copy takes sound from every paired PC, as copies did before.
    wants_sound: Option<HashSet<LinkId>>,
    /// Paired PCs switched off here: no session, nothing sent, no answers.
    off: HashSet<LinkId>,
    /// The video formats this copy can show, and the paired PCs whose video
    /// it shows. None until the app says so.
    video_codecs: u8,
    shows_video: HashSet<LinkId>,
    /// This copy can be offered files. Off until the app says so.
    takes_files: bool,
    files: Files,
    /// A packet of files the system had no room for.
    unsent_file: Option<(LinkId, Vec<u8>)>,
    /// Sound the system had no room for, sent before anything else.
    unsent_sound: VecDeque<(SocketAddr, Vec<u8>)>,
    /// Tests: how many more packets the system takes before it's full.
    #[cfg(test)]
    room: Option<usize>,
    /// When sound or video last went to or came from any PC.
    live_at: u64,
    /// Video packets the system had no room for, sent first next time.
    /// The PC it goes to, for what shows video.
    unsent: VecDeque<(SocketAddr, Vec<u8>, Option<LinkId>)>,
    /// Addresses whose last session start the lock turned down, and when.
    held_starts: HashMap<SocketAddr, u64>,
    /// Session starts checked by the lock in the second that began at
    /// `.0` (see MAX_STARTS_PER_SEC).
    start_budget: (u64, u32),
    /// When a copy of another version was last answered (see `handle`).
    last_version_answer: u64,
}

/// A network error from the system in plain words for the window. The
/// system's own text can be in any language and ends in "(os error N)", so
/// the usual ones get fixed English sentences.
fn os_error(e: std::io::Error) -> LinkError {
    use std::io::ErrorKind as K;
    LinkError::Io(match e.kind() {
        K::AddrInUse => "That address is already in use.".into(),
        K::NetworkUnreachable | K::HostUnreachable => {
            "This PC isn't connected to a network that can reach that address.".into()
        }
        K::NetworkDown => "This PC's network is down. Please check it's connected.".into(),
        K::AddrNotAvailable => "This PC doesn't have that address.".into(),
        K::PermissionDenied => {
            "The system didn't let Link use the network. A firewall may be blocking it.".into()
        }
        _ => format!("Link couldn't use the network ({e})."),
    })
}

impl UdpLink {
    /// A copy named `name`, listening at `bind` (for example `127.0.0.1:0`
    /// for any free port on this PC only), with the pretend lock. For tests
    /// only: the pretend lock keeps nothing secret.
    pub fn new(name: &str, bind: &str) -> Result<UdpLink, LinkError> {
        Self::with_lock(name, bind, Box::new(PretendLock::new()))
    }

    /// A copy with the given lock. Its id comes from the lock's key.
    pub fn with_lock(name: &str, bind: &str, lock: Box<dyn Lock>) -> Result<UdpLink, LinkError> {
        // Fixed English text for a port in use: once the app sets its
        // language, the system's own text comes translated, and callers look
        // for "in use".
        let sock = UdpSocket::bind(bind).map_err(os_error)?;
        sock.set_nonblocking(true).map_err(os_error)?;
        crate::net::more_room(&sock);
        crate::net::in_a_hurry(&sock, true);
        Ok(UdpLink {
            id: LinkId::from_key(&lock.public_key()),
            name: clean_name(name),
            sock,
            lock,
            peers: HashMap::new(),
            used_codes: Vec::new(),
            pair_budget: (0, 0),
            totals: LinkTotals::default(),
            weather: Weather::default(),
            held: None,
            events: Vec::new(),
            clock_skew_us: 0,
            allow_internet: false,
            allow_home: true,
            lock_sound: true,
            wants_sound: None,
            off: HashSet::new(),
            video_codecs: 0,
            shows_video: HashSet::new(),
            takes_files: false,
            files: Files::default(),
            unsent_file: None,
            unsent_sound: VecDeque::new(),
            #[cfg(test)]
            room: None,
            live_at: 0,
            unsent: VecDeque::new(),
            held_starts: HashMap::new(),
            start_budget: (0, 0),
            last_version_answer: 0,
        })
    }

    /// Say hello to every Lantern Link copy on the home network at once, so
    /// they show up as found (each answers this PC directly). `to` is the
    /// network's broadcast address and Link's port, like
    /// `255.255.255.255:47801`; only home and private networks are allowed,
    /// so this never reaches the internet.
    pub fn find_on_network(&mut self, to: SocketAddr) -> Result<(), LinkError> {
        if !crate::net::allowed(to.ip())
            && to.ip() != std::net::IpAddr::V4(std::net::Ipv4Addr::BROADCAST)
        {
            return Err(LinkError::Io(
                "Only the home network can be searched.".into(),
            ));
        }
        self.sock.set_broadcast(true).map_err(os_error)?;
        let pkt = self.packet(Kind::Hello, &self.hello_body());
        if to.ip() == std::net::IpAddr::V4(std::net::Ipv4Addr::BROADCAST) {
            // The broadcast address only reaches this home network, but it
            // isn't a home address itself, so `send_to` would refuse it.
            // Let it through here, while linking at home is on, and
            // nowhere else.
            if !self.allow_home {
                return Err(LinkError::Io(
                    "Linking with that address is turned off here.".into(),
                ));
            }
            // 255.255.255.255 only goes out on the network with the way to
            // the internet: say hello on every other home network too. One
            // that goes out is enough.
            let mut sent = self.sock.send_to(&pkt, to).map(|_| ()).map_err(os_error);
            for b in crate::net::home_broadcasts() {
                if self
                    .sock
                    .send_to(&pkt, SocketAddr::new(b.into(), to.port()))
                    .is_ok()
                {
                    sent = Ok(());
                }
            }
            return sent;
        }
        self.send_to(to, &pkt)
    }

    /// True when this copy's lock really keeps sound private. Real sound
    /// is only ever sent with a real lock.
    pub fn lock_is_real(&self) -> bool {
        self.lock.real()
    }

    /// Lock sound on the home network too (the default), or not. Sound only
    /// goes unlocked when both PCs have this off and the other PC is on the
    /// home network; the pairing, saved keys and every other message stay
    /// locked either way.
    pub fn set_lock_sound(&mut self, on: bool) {
        if self.lock_sound != on {
            self.lock_sound = on;
            // Tell paired PCs at the next poll rather than at the next
            // ping, so sound goes (un)locked on both sides again quickly.
            self.ping_soon(None);
        }
    }

    /// Ping `peer` (or every PC) at the next poll, so it hears what this
    /// copy takes without waiting for the next ping.
    fn ping_soon(&mut self, peer: Option<LinkId>) {
        for (id, p) in self.peers.iter_mut() {
            if peer.is_none_or(|x| x == *id) {
                p.last_ping = 0;
            }
        }
    }

    /// From now on, take sound only from the PCs named with
    /// `set_wants_sound` (none yet). Paired PCs then send nothing until this
    /// copy says it plays their sound. Lantern Audio and the test app call
    /// this when they start, before any PC pairs; `set_wants_sound` does it
    /// too. A copy that never calls either takes sound from every paired PC.
    pub fn only_wanted_sound(&mut self) {
        if self.wants_sound.is_none() {
            self.wants_sound = Some(HashSet::new());
            self.ping_soon(None);
        }
    }

    /// End the connection to a paired PC and keep it ended (the pairing
    /// stays), or let it start again. The other PC is told.
    pub fn set_off(&mut self, peer: LinkId, off: bool) {
        if !off {
            if self.off.remove(&peer)
                && let Some(p) = self.peers.get_mut(&peer)
            {
                // Now, not at the next try.
                p.hs_sent = 0;
            }
            return;
        }
        if !self.off.insert(peer) {
            return;
        }
        let (me, now) = (self.id, self.clock());
        let flags = self.ping_flags(peer) & !PING_WANTS | PING_OFF;
        let hello = self.hello_body();
        let Some(p) = self.peers.get_mut(&peer) else {
            return;
        };
        let mut body = now.to_le_bytes().to_vec();
        body.push(flags);
        body.extend_from_slice(&hello);
        // Three times, as one can go missing.
        let bye: Vec<Vec<u8>> = (0..3)
            .filter_map(|_| seal(me, p, Kind::Ping, &body))
            .collect();
        let addr = p.addr;
        p.hang_up();
        self.files.gone(
            peer,
            "This PC's link to it was switched off, so it stopped.",
        );
        for b in bye {
            let _ = self.send_to(addr, &b);
        }
    }

    /// The other PC switched this one off.
    pub fn off_there(&self, peer: LinkId) -> bool {
        self.peers.get(&peer).is_some_and(|p| p.off_there)
    }

    /// A paired PC that's been heard here for a while without linking: most
    /// likely it forgot this one, and only a new code helps. (It may also be
    /// one where this PC is switched off: from here the two look the same,
    /// as a PC says "off" when it's closed too.)
    pub fn forgot_this_pc(&self, peer: LinkId) -> bool {
        let now = self.clock();
        (self.peers.get(&peer))
            .and_then(|p| p.only_hello.as_ref())
            .is_some_and(|h| now.saturating_sub(h.since) >= FORGOT_US)
    }

    /// A new name for this PC. Paired PCs hear it with the next ping, so
    /// nothing under way (sound, video, files) stops for it.
    pub fn set_name(&mut self, name: &str) {
        if self.name != name {
            self.name = name.to_string();
            self.ping_soon(None);
        }
    }

    /// What this copy tells `peer` in its pings.
    fn ping_flags(&self, peer: LinkId) -> u8 {
        let mut f = 0;
        if !self.lock_sound {
            f |= PING_PLAIN_OK;
        }
        if self.wants_sound.as_ref().is_none_or(|w| w.contains(&peer)) {
            f |= PING_WANTS;
        }
        if self.video_codecs != 0 && self.shows_video.contains(&peer) {
            f |= PING_WANTS_VIDEO;
        }
        if self.takes_files {
            f |= PING_FILES;
        }
        f
    }

    // ---- Files ------------------------------------------------------------
    //
    // The work is in `files.rs`. Here its messages are locked, sent, and
    // kept behind sound and video.

    /// Let paired PCs offer files to this one. An app that has no place to
    /// ask the person leaves it off.
    pub fn set_takes_files(&mut self, on: bool) {
        if self.takes_files != on {
            self.takes_files = on;
            self.ping_soon(None);
        }
    }

    /// Whether a paired PC can be offered files; `None` while that isn't
    /// known (it isn't connected, or just came back).
    pub fn peer_takes_files(&self, peer: LinkId) -> Option<bool> {
        let p = self.peers.get(&peer).filter(|p| p.ready())?;
        p.said_video.then_some(p.takes_files)
    }

    /// Offer files to a paired PC. An error is a sentence for the window.
    pub fn send_files(
        &mut self,
        peer: LinkId,
        paths: Vec<std::path::PathBuf>,
    ) -> Result<(), String> {
        let now = self.clock();
        let name = self.name_of(peer);
        match self.peer_takes_files(peer) {
            None => Err(format!("{name} isn't on right now.")),
            Some(false) => Err(format!(
                "To send files to {name}, update Lantern Link there."
            )),
            Some(true) => self.files.send(peer, now, paths),
        }
    }

    /// The person's answer about the files `batch` from this PC: a folder to
    /// save them in, or `None` for no.
    pub fn answer_files(
        &mut self,
        peer: LinkId,
        batch: u64,
        to: Option<crate::files::SaveTo>,
    ) -> bool {
        let now = self.clock();
        self.files.answer(peer, now, batch, to)
    }

    /// Stop sending files to this PC (`out`) or getting them from it. Once
    /// that's over, this puts the last word about it away.
    pub fn stop_files(&mut self, peer: LinkId, out: bool) {
        if out {
            self.files.stop_out(peer);
        } else {
            self.files.stop_in(peer);
        }
    }

    /// Files going to and coming from this PC, for the window.
    pub fn files(&self, peer: LinkId) -> (Option<Side>, Option<Side>) {
        self.files
            .view(peer, self.clock(), &self.name_of(peer), false)
    }

    /// The same, with no name of a file that comes from there: for while
    /// this PC shows its screen, a window or a camera.
    pub fn files_unnamed(&self, peer: LinkId) -> (Option<Side>, Option<Side>) {
        self.files
            .view(peer, self.clock(), &self.name_of(peer), true)
    }

    /// Files are moving: poll about every millisecond.
    pub fn files_busy(&self) -> bool {
        self.files.busy()
    }

    /// Everything about files, to give to the next copy when Link starts
    /// again (after a new name, say), so they go on by themselves.
    pub fn take_files(&mut self) -> Files {
        std::mem::take(&mut self.files)
    }
    pub fn keep_files(&mut self, files: Files) {
        self.files = files;
    }

    fn name_of(&self, peer: LinkId) -> String {
        self.peers
            .get(&peer)
            .map(|p| p.info.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "the other PC".into())
    }

    /// Send what files have waiting, once sound and video had their turn.
    fn move_files(&mut self) {
        let now = self.clock();
        let me = self.id;
        let peers = &self.peers;
        self.files.pass_time(now, |id| {
            peers
                .get(&id)
                .map_or("The other PC".into(), |p| p.info.name.clone())
        });
        let ready: Vec<LinkId> = self
            .files
            .pcs()
            .into_iter()
            .filter(|id| self.in_touch(*id))
            .collect();
        for id in &ready {
            for body in self.files.tick(*id, now) {
                let Some(p) = self.peers.get_mut(id) else {
                    continue;
                };
                let addr = p.addr;
                if let Some(pkt) = seal(me, p, Kind::Files, &body) {
                    let _ = self.send_to(addr, &pkt);
                }
            }
            self.files.fill(*id, now);
        }
        if !self.unsent.is_empty() || !self.files_busy() || self.leave_room() {
            return;
        }
        crate::net::in_a_hurry(&self.sock, false);
        self.pass_files_on(&ready);
        crate::net::in_a_hurry(&self.sock, true);
    }

    fn pass_files_on(&mut self, ready: &[LinkId]) {
        let me = self.id;
        let begun = std::time::Instant::now();
        // One packet for each PC in turn, so none waits for another.
        for n in 0.. {
            let mut any = false;
            for id in ready {
                if self.leave_room() {
                    return;
                }
                let kept = self.unsent_file.take_if(|(to, _)| to == id).map(|k| k.1);
                let now = self.clock();
                let Some(p) = self.peers.get_mut(id) else {
                    continue;
                };
                let addr = p.addr;
                let pkt = match kept {
                    Some(pkt) => Some(pkt),
                    None => self
                        .files
                        .next(*id, now)
                        .and_then(|body| seal(me, p, Kind::Files, &body)),
                };
                let Some(pkt) = pkt.filter(|_| self.accepts(addr.ip())) else {
                    continue;
                };
                any = true;
                if let Err(e) = self.hand_over(&pkt, addr)
                    && e.kind() == std::io::ErrorKind::WouldBlock
                {
                    self.unsent_file = Some((*id, pkt));
                    return;
                }
            }
            if !any || (n % 8 == 7 && begun.elapsed() > FILES_FOR) {
                return;
            }
        }
    }

    // ---- Video ------------------------------------------------------------
    //
    // Video goes to a paired PC only while this PC offers it (`offer_video`),
    // the other PC says it shows it, and both can use the format. It's always
    // locked.

    /// The video formats this copy can show (`video::VP9`, `video::AV1`),
    /// told to paired PCs. 0, the default, for a copy that doesn't do video.
    pub fn set_video_codecs(&mut self, codecs: u8) {
        if self.video_codecs != codecs {
            self.video_codecs = codecs;
            self.ping_soon(None);
        }
    }

    /// The video formats a paired PC can show; 0 when it can't show any (an
    /// older version, or not connected).
    pub fn peer_video_codecs(&self, peer: LinkId) -> u8 {
        self.peers
            .get(&peer)
            .filter(|p| p.ready())
            .map_or(0, |p| p.video_codecs)
    }

    /// A paired PC answers right now: false for one that went quiet a few
    /// seconds ago, before it counts as gone.
    pub fn in_touch(&self, peer: LinkId) -> bool {
        self.peers.get(&peer).is_some_and(Peer::ready)
    }

    /// This PC is there and can't do video: an older version. Not known
    /// right after it connects, or while it's quiet.
    pub fn peer_is_before_video(&self, peer: LinkId) -> bool {
        self.peers
            .get(&peer)
            .is_some_and(|p| p.ready() && p.said_video && p.video_codecs == 0)
    }

    /// Show this PC's video, or stop: it sends nothing while this is off.
    pub fn set_shows_video(&mut self, peer: LinkId, on: bool) {
        let changed = if on {
            self.shows_video.insert(peer)
        } else {
            self.shows_video.remove(&peer)
        };
        if self.shows_video.len() > 4 * MAX_PEERS {
            let known: HashSet<LinkId> = self.peers.keys().copied().collect();
            self.shows_video.retain(|id| known.contains(id));
        }
        if changed {
            if let Some(p) = self.peers.get_mut(&peer) {
                p.video_in = VideoIn::default();
                p.buffer.least = TARGET_DEPTH;
            }
            self.ping_soon(Some(peer));
        }
    }

    /// What a paired PC offers to show here right now.
    pub fn video_offered(&self, peer: LinkId) -> Option<What> {
        self.peers
            .get(&peer)
            .filter(|p| p.ready())
            .and_then(|p| p.offers)
    }

    /// Offer video to a paired PC, or stop (`None`). Stopping drops whatever
    /// was still waiting to go out.
    pub fn offer_video(&mut self, peer: LinkId, what: Option<What>) {
        if let Some(p) = self.peers.get_mut(&peer)
            && p.my_offer != what
        {
            p.my_offer = what;
            if what.is_none() {
                p.video_out = None;
                let addr = p.addr;
                self.unsent.retain(|(a, ..)| *a != addr);
            }
            self.ping_soon(Some(peer));
        }
    }

    /// Take back what was offered to this PC and say so at once, for when
    /// Link is about to be switched off: there is no next poll. Without
    /// this the other PC would wait for a picture that isn't coming.
    pub fn withdraw_video(&mut self, peer: LinkId) {
        self.offer_video(peer, None);
        let (now, me, codecs) = (self.clock(), self.id, self.video_codecs);
        let (flags, hello) = (self.ping_flags(peer), self.hello_body());
        let Some(p) = self.peers.get_mut(&peer).filter(|p| p.ready()) else {
            return;
        };
        let addr = p.addr;
        let body = ping_body(now, flags, &hello, codecs, None);
        // Three times, like Forget: one may go missing.
        let all: Vec<_> = (0..3)
            .filter_map(|_| seal(me, p, Kind::Ping, &body))
            .collect();
        for pkt in all {
            let _ = self.send_to(addr, &pkt);
        }
    }

    /// True while video sent to this PC really goes: it's offered, and the
    /// other PC shows it.
    pub fn peer_shows_video(&self, peer: LinkId) -> bool {
        self.peers
            .get(&peer)
            .is_some_and(|p| p.ready() && p.my_offer.is_some() && p.wants_video)
    }

    /// Start a fresh run of video to this PC, at these speeds (bits a
    /// second): its first frame must be a key frame.
    pub fn start_video(&mut self, peer: LinkId, start_bps: u32, max_bps: u32) {
        if let Some(p) = self.peers.get_mut(&peer) {
            p.video_stream = p.video_stream.wrapping_add(1);
            p.video_out = Some(VideoOut::new(p.video_stream, start_bps, max_bps));
        }
    }

    /// Queue a packed frame for this PC. `Ok(false)` when it didn't go: the
    /// other PC doesn't show it, or the frame can't be used.
    pub fn send_video(&mut self, peer: LinkId, frame: Packed) -> Result<bool, LinkError> {
        let now = self.clock();
        let p = self.peers.get_mut(&peer).ok_or(LinkError::UnknownPeer)?;
        if !p.ready() {
            return Err(LinkError::NotPaired);
        }
        if p.my_offer.is_none() || !p.wants_video || p.video_codecs & frame.codec == 0 {
            return Ok(false);
        }
        self.live_at = now;
        Ok(p.video_out.as_mut().is_some_and(|v| v.push(now, frame)))
    }

    /// The video going to this PC: its speed, what waits, key frame asks.
    pub fn video_out(&mut self, peer: LinkId) -> Option<&mut VideoOut> {
        self.peers.get_mut(&peer)?.video_out.as_mut()
    }

    /// The next whole frame from this PC, and when to show it on this copy's
    /// clock, in step with the sound that comes from the same PC.
    pub fn take_video(&mut self, peer: LinkId) -> Option<(Packed, u64)> {
        let now = self.clock();
        let p = self.peers.get_mut(&peer)?;
        let f = p.video_in.take()?;
        let taken = (f.captured_us as i128 - p.offset() as i128).max(0) as u64;
        let mut delay = p.video_in.lag_us() + SHOW_US;
        if p.sound_plays(now) {
            delay = delay.max(p.buffer.delay_now.max(0.0) as u64);
        }
        let at = if p.pings.is_empty() {
            now
        } else {
            // Never further ahead than this, whatever times the sender wrote.
            taken
                .saturating_add(delay.min(1_000_000))
                .min(now + 500_000)
        };
        Some((f, at))
    }

    /// A frame from this PC couldn't be unpacked: ask for a fresh start.
    pub fn video_broken(&mut self, peer: LinkId) {
        if let Some(p) = self.peers.get_mut(&peer) {
            p.video_in.start_over();
        }
    }

    /// Whether this PC falls behind unpacking that PC's video, so it sends
    /// less.
    pub fn set_video_slow(&mut self, peer: LinkId, slow: bool) {
        if let Some(p) = self.peers.get_mut(&peer) {
            p.video_in.set_slow(slow);
        }
    }

    /// Counts for video going to and coming from this PC.
    pub fn video_stats(&self, peer: LinkId) -> (VideoStats, VideoStats) {
        self.peers.get(&peer).map_or_else(Default::default, |p| {
            (
                p.video_out.as_ref().map(|v| v.stats).unwrap_or_default(),
                p.video_in.stats,
            )
        })
    }

    /// Send what video has waiting, as fast as the connection carries it.
    fn move_video(&mut self) {
        if self.unsent.is_empty() && !self.peers.values().any(|p| p.ready() && p.wants_video) {
            // Only reports, if anything: nothing sound would stand behind.
            self.pass_video_on();
            return;
        }
        crate::net::in_a_hurry(&self.sock, false);
        self.pass_video_on();
        crate::net::in_a_hurry(&self.sock, true);
    }

    fn pass_video_on(&mut self) {
        let now = self.clock();
        let me = self.id;
        while let Some((addr, pkt, video_to)) = self.unsent.pop_front() {
            // The person may have stopped it, or the other PC may have gone,
            // while it waited.
            if !self.accepts(addr.ip()) || video_to.is_some_and(|id| !self.peer_shows_video(id)) {
                continue;
            }
            if self.leave_room()
                || self
                    .hand_over(&pkt, addr)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
            {
                self.unsent.push_front((addr, pkt, video_to));
                return;
            }
        }
        let mut out = Vec::new();
        for p in self.peers.values_mut().filter(|p| p.ready()) {
            let rtt = p.rtt();
            if let Some(body) = p.video_in.report(now, rtt)
                && let Some(pkt) = seal(me, p, Kind::VideoReport, &body)
            {
                out.push((p.addr, pkt, None));
            }
            p.keep_in_step(now);
            if p.my_offer.is_none() || !p.wants_video {
                continue;
            }
            let bodies = match p.video_out.as_mut() {
                Some(v) => v.packets(now),
                None => continue,
            };
            for body in bodies {
                if let Some(pkt) = seal(me, p, Kind::Video, &body) {
                    out.push((p.addr, pkt, Some(p.info.id)));
                }
            }
        }
        for (addr, pkt, video_to) in out {
            if !self.accepts(addr.ip()) {
                continue;
            }
            // Once the system is full, keep the order.
            let full = !self.unsent.is_empty()
                || self.leave_room()
                || self
                    .hand_over(&pkt, addr)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock);
            if full && self.unsent.len() < MAX_UNSENT {
                self.unsent.push_back((addr, pkt, video_to));
            }
        }
    }

    /// True if sound to and from this PC is locked right now.
    pub fn sound_locked(&self, peer: LinkId) -> Option<bool> {
        let p = self.peers.get(&peer)?;
        Some(!self.plain_sound(p))
    }

    fn plain_sound(&self, p: &Peer) -> bool {
        !self.lock_sound && p.plain_ok && !crate::net::kind(p.addr.ip()).over_internet()
    }

    /// Remember a PC paired before (from the saved list), so a session
    /// starts when it's around.
    pub fn remember(
        &mut self,
        id: LinkId,
        key: [u8; KEY_LEN],
        name: &str,
        address: &str,
    ) -> Result<(), LinkError> {
        if LinkId::from_key(&key) != id {
            return Err(LinkError::UnknownPeer);
        }
        let addr = crate::net::parse_address_any(address).map_err(LinkError::Io)?;
        let name = clean_name(name);
        let p = self.peers.entry(id).or_insert_with(|| {
            Peer::new(
                PeerInfo {
                    id,
                    name: name.clone(),
                    address: addr.to_string(),
                    state: PeerState::Found,
                },
                addr,
            )
        });
        p.key = Some(key);
        Ok(())
    }

    /// Stop pairing with a PC. Unlike `forget`, one that was paired before
    /// stays paired.
    pub fn turn_down(&mut self, peer: LinkId) {
        if let Some(p) = self.peers.get_mut(&peer)
            && p.pending()
        {
            p.stop_pairing();
            p.info.state = p.resting();
        }
    }

    /// Leave a PC's ask to pair for later: it's as if it hadn't come yet,
    /// and its next copy (they come once a second) is told again. Turning it
    /// down for good is `forget`.
    pub fn put_off(&mut self, peer: LinkId) {
        if let Some(p) = self.peers.get_mut(&peer)
            && p.asked.take().is_some()
        {
            p.info.state = p.resting();
        }
    }

    /// The codes typed here lately, for `keep_used_codes`.
    pub fn used_codes(&self) -> Vec<String> {
        self.used_codes.iter().map(|(c, _)| c.clone()).collect()
    }

    /// A link that takes over from another one (after a rename, say) sends
    /// none of the codes typed there again.
    pub fn keep_used_codes(&mut self, codes: Vec<String>) {
        let now = self.clock();
        self.used_codes.extend(codes.into_iter().map(|c| (c, now)));
    }

    /// The PCs paired with this copy: id, key and name, for saving. One is
    /// paired from the moment `LinkEvent::Paired` says so, whether or not the
    /// two are in touch right now.
    pub fn pairings(&self) -> Vec<(LinkId, [u8; KEY_LEN], String)> {
        let mut v: Vec<_> = self
            .peers
            .values()
            .filter(|p| p.ready() || p.info.state == PeerState::Paired)
            .filter_map(|p| Some((p.info.id, p.key?, p.info.name.clone())))
            .collect();
        v.sort_by_key(|(id, _, _)| *id);
        v
    }

    /// Also take PCs on the open internet (a PC in another home), or stop.
    /// Turning it off forgets every PC that isn't on the home network or a
    /// private network, paired or not.
    pub fn set_allow_internet(&mut self, on: bool) {
        self.allow_internet = on;
        if !on {
            self.peers
                .retain(|_, p| p.key.is_some() || crate::net::allowed(p.addr.ip()));
            // A paired PC is only let go of, not forgotten: nothing goes to
            // its address on the internet any more, but when it's at home
            // it's found and proves itself there like any other.
            for p in self
                .peers
                .values_mut()
                .filter(|p| !crate::net::allowed(p.addr.ip()))
            {
                p.stop_pairing();
                p.session = None;
                p.handshake = None;
                p.maybe = None;
                p.info.state = p.resting();
            }
        }
    }

    /// Talk to PCs on the home network and private networks, or stop (on
    /// by default). While off, nothing from those addresses is read and
    /// nothing is sent to them, so a copy with home linking turned off
    /// doesn't answer PCs at home. Pairings are kept for when it's on again.
    pub fn set_allow_home(&mut self, on: bool) {
        self.allow_home = on;
        if !on {
            for p in self
                .peers
                .values_mut()
                .filter(|p| crate::net::allowed(p.addr.ip()))
            {
                p.session = None;
                p.handshake = None;
            }
        }
    }

    /// True when packets from `ip` are read at all.
    pub fn accepts(&self, ip: std::net::IpAddr) -> bool {
        (self.allow_home && crate::net::allowed(ip))
            || (self.allow_internet && crate::net::public_v4(ip))
    }

    /// The other PC's clock minus this one's, in microseconds, once measured.
    pub fn clock_offset_us(&self, peer: LinkId) -> Option<i64> {
        self.peers
            .get(&peer)
            .filter(|p| !p.pings.is_empty())
            .map(|p| p.offset())
    }

    /// Where a PC was last heard from.
    pub fn peer_addr(&self, peer: LinkId) -> Option<SocketAddr> {
        self.peers.get(&peer).map(|p| p.addr)
    }

    /// How long since a PC was last heard from, in microseconds. Paired PCs
    /// ping each other four times a second, so a long quiet means it has gone.
    pub fn quiet_us(&self, peer: LinkId) -> Option<u64> {
        let now = self.clock();
        self.peers.get(&peer).map(|p| now.saturating_sub(p.heard))
    }

    /// Where a paired PC (or one that says it is) just answered a hello from.
    pub fn answered_from(&self, peer: LinkId) -> Option<SocketAddr> {
        let (at, when) = self.peers.get(&peer)?.answered_at?;
        (self.clock().saturating_sub(when) < PROVE_US).then_some(at)
    }

    /// The person typed this address for a paired PC, and an answer came
    /// from there: look for it there from now on. Its saved key stays, so
    /// nobody else there can pass for it.
    pub fn look_at(&mut self, peer: LinkId, at: SocketAddr) {
        if let Some(p) = self.peers.get_mut(&peer).filter(|p| p.addr != at) {
            p.hang_up();
            p.hs_sent = 0;
            p.answered_at = None;
            p.addr = at;
            p.info.address = at.to_string();
        }
    }

    /// This copy's clock, in microseconds.
    pub fn clock(&self) -> u64 {
        (now_us() as i64 + self.clock_skew_us) as u64
    }

    /// Resend pairing steps, start sessions, measure round trips and report
    /// what we hear.
    fn keep_in_touch(&mut self) {
        let now = self.clock();
        let me = self.id;
        let mut out: Vec<(SocketAddr, Vec<u8>)> = Vec::new();
        let ids: Vec<LinkId> = self.peers.keys().copied().collect();
        let flags: HashMap<LinkId, u8> = ids.iter().map(|id| (*id, self.ping_flags(*id))).collect();
        let hello = self.hello_body();
        let video_codecs = self.video_codecs;
        for id in ids {
            let p = self.peers.get_mut(&id).unwrap();
            if p.pending() && now.saturating_sub(p.pair_started) >= PAIR_TIMEOUT_US {
                // Nobody finished pairing in time: stop quietly. A key
                // saved by this pairing but never confirmed goes too.
                let unconfirmed = p.confirm.is_some() && p.session.is_none();
                p.stop_pairing();
                if unconfirmed {
                    p.unpair();
                } else {
                    p.info.state = p.resting();
                }
                self.events.push(LinkEvent::PairingFailed(id));
                continue;
            }
            if p.pending() && now.saturating_sub(p.last_resend) >= RESEND_US {
                // Send the step again in case it went missing; the other PC
                // ignores a repeat.
                p.last_resend = now;
                if let Some(s) = &p.show {
                    match &s.answered {
                        Some((_, answer)) => out.push((
                            p.addr,
                            packet(me, Kind::PairOk, &[&s.ask[..], answer].concat()),
                        )),
                        None => out.push((
                            p.addr,
                            packet(me, Kind::PairAsk, &[&s.ask[..], &[0], &s.first].concat()),
                        )),
                    }
                } else if let Some(Asked {
                    ask,
                    typed: Some((_, proof)),
                    ..
                }) = &p.asked
                {
                    out.push((
                        p.addr,
                        packet(me, Kind::PairProof, &[&ask[..], &[0], proof].concat()),
                    ));
                } else if let Some(c) = &p.confirm {
                    out.push((p.addr, packet(me, Kind::PairDone, c)));
                }
            }
            if p.session.is_some() && now.saturating_sub(p.opened) >= SESSION_QUIET_US {
                // Nothing has come through the session for a while: the
                // other PC went away, or the session is broken. Start a new
                // one (just below) with the saved key. The other PC may
                // have restarted with its clock behind, so its next start
                // can carry an older stamp than the last one taken: that's
                // allowed once, from its known address (see SessionInit).
                // The last stamp taken is kept, so an old start recorded
                // and played back from anywhere else is still refused.
                p.session = None;
                p.hs_sent = 0;
                p.reply_cache = None;
            }
            // Linked, switched off here or gone quiet: it hasn't forgotten
            // this PC, as far as can be told (see `forgot_this_pc`).
            if p.session.is_some()
                || self.off.contains(&id)
                || (p.only_hello.as_ref()).is_some_and(|h| now.saturating_sub(h.last) >= FORGOT_US)
            {
                p.only_hello = None;
            }
            if self.off.contains(&id) {
                continue;
            }
            // A session with a saved key, started (again) when there isn't
            // one, until the other PC answers.
            if let Some(key) = p.key
                && p.session.is_none()
                && (p.hs_sent == 0 || now.saturating_sub(p.hs_sent) >= RESEND_US)
            {
                let stamp = now.max(p.my_stamp + 1);
                if let Ok((hs, msg)) = self.lock.session_start(me, id, &key, stamp) {
                    p.my_stamp = stamp;
                    p.hs_sent = now.max(1);
                    p.handshake = Some((stamp, hs));
                    out.push((p.addr, packet(me, Kind::SessionInit, &msg)));
                }
            }
            if let Some(m) = &mut p.maybe {
                if p.session.is_some() || (m.sent != 0 && now.saturating_sub(m.sent) >= PROVE_US) {
                    // In touch, or no answer from there: the next hello
                    // from anywhere gets its turn.
                    p.maybe = None;
                } else if m.sent == 0
                    && let Some(key) = p.key
                    && let stamp = now.max(p.my_stamp + 1)
                    && let Ok((hs, msg)) = self.lock.session_start(me, id, &key, stamp)
                {
                    p.my_stamp = stamp;
                    m.sent = now.max(1);
                    m.start = Some((stamp, hs));
                    out.push((m.addr, packet(me, Kind::SessionInit, &msg)));
                }
            }
            if !p.ready() {
                continue;
            }
            if now.saturating_sub(p.last_ping) >= PING_US {
                p.last_ping = now;
                let body = ping_body(now, flags[&id], &hello, video_codecs, p.my_offer);
                if let Some(pkt) = seal(me, p, Kind::Ping, &body) {
                    out.push((p.addr, pkt));
                }
            }
            if p.buffer.stats.received > 0 && now.saturating_sub(p.last_report) >= REPORT_US {
                p.last_report = now;
                let mut s = p.buffer.stats.clone();
                s.round_trip_ms = round_trip_ms(&p.pings);
                if let Some(pkt) = seal(me, p, Kind::Report, &report_body(&s)) {
                    out.push((p.addr, pkt));
                }
            }
        }
        for (addr, pkt) in out {
            let _ = self.send_to(addr, &pkt);
        }
    }

    fn packet(&self, kind: Kind, body: &[u8]) -> Vec<u8> {
        packet(self.id, kind, body)
    }

    /// Make room for one more PC in the list: true if there is room, after
    /// dropping the quietest unpaired PC that hasn't been heard lately.
    fn make_room(&mut self, now: u64) -> bool {
        if self.peers.len() < MAX_PEERS {
            return true;
        }
        let stale = self
            .peers
            .values()
            .filter(|p| p.key.is_none() && !p.pending() && now.saturating_sub(p.heard) >= STALE_US)
            .min_by_key(|p| p.heard)
            .map(|p| p.info.id);
        match stale {
            Some(id) => {
                self.peers.remove(&id);
                true
            }
            None => false,
        }
    }

    /// Ignore session starts from `from` for a moment (see START_HOLD_US).
    fn hold_starts_from(&mut self, from: SocketAddr, now: u64) {
        if self.held_starts.len() >= MAX_HELD_STARTS && !self.held_starts.contains_key(&from) {
            self.held_starts
                .retain(|_, t| now.saturating_sub(*t) < START_HOLD_US);
            if self.held_starts.len() >= MAX_HELD_STARTS
                && let Some(oldest) = self
                    .held_starts
                    .iter()
                    .min_by_key(|(_, t)| **t)
                    .map(|(a, _)| *a)
            {
                self.held_starts.remove(&oldest);
            }
        }
        self.held_starts.insert(from, now);
    }

    fn send_to(&mut self, addr: SocketAddr, data: &[u8]) -> Result<(), LinkError> {
        if !self.accepts(addr.ip()) {
            return Err(LinkError::Io(
                "Linking with that address is turned off here.".into(),
            ));
        }
        self.sock.send_to(data, addr).map(|_| ()).map_err(os_error)
    }

    /// Hand a packet to the system, which may be full (`WouldBlock`).
    fn hand_over(&mut self, pkt: &[u8], addr: SocketAddr) -> std::io::Result<usize> {
        #[cfg(test)]
        if let Some(n) = &mut self.room {
            if *n == 0 {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            *n -= 1;
        }
        self.sock.send_to(pkt, addr)
    }

    /// Send sound. While the system is full (of a big file, say) it waits in
    /// order and goes out before anything else.
    fn send_sound(&mut self, addr: SocketAddr, pkt: &[u8]) -> Result<(), LinkError> {
        if !self.accepts(addr.ip()) {
            return self.send_to(addr, pkt);
        }
        self.pass_sound_on();
        if self.unsent_sound.is_empty() {
            match self.hand_over(pkt, addr) {
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                r => return r.map(|_| ()).map_err(os_error),
            }
        }
        if self.unsent_sound.len() >= MAX_UNSENT_SOUND {
            self.unsent_sound.pop_front();
        }
        self.unsent_sound.push_back((addr, pkt.to_vec()));
        Ok(())
    }

    fn pass_sound_on(&mut self) {
        while let Some((addr, pkt)) = self.unsent_sound.pop_front() {
            if self.accepts(addr.ip())
                && let Err(e) = self.hand_over(&pkt, addr)
                && e.kind() == std::io::ErrorKind::WouldBlock
            {
                self.unsent_sound.push_front((addr, pkt));
                return;
            }
        }
    }

    /// Whether files and video wait now, so there's room for sound.
    fn leave_room(&self) -> bool {
        !self.unsent_sound.is_empty() || crate::net::nearly_full(&self.sock)
    }

    fn hello_body(&self) -> Vec<u8> {
        let name = self.name.as_bytes();
        let mut b = vec![name.len().min(255) as u8];
        b.extend_from_slice(&name[..name.len().min(255)]);
        b
    }

    /// A session is up: if it finishes a pairing, the PC is paired now.
    fn session_up(&mut self, sender: LinkId) {
        let Some(p) = self.peers.get_mut(&sender) else {
            return;
        };
        p.confirm = None;
        if p.show.is_none() && p.asked.is_none() && p.info.state != PeerState::Paired {
            p.info.state = PeerState::Paired;
            self.events.push(LinkEvent::Paired(sender));
        }
    }

    /// A pairing on this PC proved the other PC knew the code: save its key.
    /// The old session (if any) ends; a new one starts with the new key.
    fn pin(&mut self, sender: LinkId, key: [u8; KEY_LEN], ask: [u8; 8]) -> bool {
        let Some(p) = self.peers.get_mut(&sender) else {
            return false;
        };
        if LinkId::from_key(&key) != sender {
            // Its key doesn't give the id it uses: someone else.
            self.totals.refused += 1;
            return false;
        }
        p.key = Some(key);
        p.paired_ask = Some(ask);
        p.session = None;
        p.handshake = None;
        p.hs_sent = 0;
        p.their_stamp = 0;
        p.reply_cache = None;
        p.reset_sound();
        p.wants = false;
        true
    }

    fn handle(&mut self, from: SocketAddr, data: &[u8]) {
        if !self.accepts(from.ip()) {
            self.totals.outside += 1;
            return;
        }
        let Some((sender, kind, body)) = parse(data) else {
            if data.len() > 4 && &data[..4] == MAGIC && data[4] != VERSION {
                // A Lantern Link copy of another version: the person needs
                // to know, rather than blame the address.
                self.totals.other_version += 1;
                // Answer with a short hello of this version, so the other
                // copy can say so too. Never to its own answers (that kind
                // byte), so two copies don't keep answering each other; at
                // most twice a second, and never bigger than what came, so
                // a faked sender address can't turn this into a flood.
                let now = self.clock();
                let answer = self.packet(Kind::HelloBack, &[0]);
                if data.get(5) != Some(&(Kind::HelloBack as u8))
                    && data.len() >= answer.len()
                    && (self.last_version_answer == 0
                        || now.saturating_sub(self.last_version_answer) >= VERSION_ANSWER_GAP_US)
                {
                    self.last_version_answer = now.max(1);
                    let _ = self.send_to(from, &answer);
                }
            } else {
                self.totals.malformed += 1;
            }
            return;
        };
        if sender == self.id {
            return;
        }
        let now = self.clock();
        // A paired PC counts as heard only from packets its key proved (see
        // `heard`): anyone can send a packet with its id and address.
        if let Some(p) = self.peers.get_mut(&sender)
            && p.addr == from
            && p.key.is_none()
        {
            p.heard = now;
        }
        if !matches!(kind, Kind::Hello | Kind::HelloBack) {
            // Everything else only from a known PC at its known address.
            // A saved PC may start a session from a new address (it
            // restarted, or its address changed); the lock proves it's the
            // same PC before the new address is used.
            match self.peers.get(&sender) {
                Some(p) if p.addr == from => {}
                Some(p) if kind == Kind::SessionInit && p.key.is_some() && !p.pending() => {}
                Some(p)
                    if kind == Kind::SessionReply
                        && p.maybe.as_ref().is_some_and(|m| m.addr == from) => {}
                // A PC that forgot this one can't prove itself any more, only
                // pair again: it may ask from where it now says hello, unless
                // the PC it was is in touch.
                Some(p)
                    if kind == Kind::PairAsk
                        && body.len() > 9
                        && p.session.is_none()
                        && !p.pending()
                        && p.maybe.as_ref().is_some_and(|m| m.addr == from) =>
                {
                    let p = self.peers.get_mut(&sender).unwrap();
                    p.maybe = None;
                    p.addr = from;
                    p.info.address = from.to_string();
                }
                _ => {
                    self.totals.refused += 1;
                    return;
                }
            }
        }
        let me = self.id;
        match kind {
            Kind::Hello | Kind::HelloBack => {
                if kind == Kind::Hello && crate::net::public_v4(from.ip()) {
                    self.totals.far_hellos += 1;
                }
                let Some(name) = parse_name(body) else {
                    self.totals.malformed += 1;
                    return;
                };
                let new = !self.peers.contains_key(&sender);
                if new && !self.make_room(now) {
                    self.totals.refused += 1;
                    return;
                }
                let p = self.peers.entry(sender).or_insert_with(|| {
                    Peer::new(
                        PeerInfo {
                            id: sender,
                            name: name.clone(),
                            address: from.to_string(),
                            state: PeerState::Found,
                        },
                        from,
                    )
                });
                if p.key.is_some() && kind == Kind::HelloBack {
                    p.answered_at = Some((from, now));
                }
                if p.key.is_some() && p.session.is_none() && crate::net::allowed(from.ip()) {
                    let since = p.only_hello.as_ref().map_or(now, |h| h.since);
                    p.only_hello = Some(OnlyHello {
                        since,
                        last: now,
                        from,
                    });
                }
                if p.key.is_some() && p.addr != from {
                    // It may have moved (with both PCs at new addresses, a
                    // hello is all that gets through): asked to prove it.
                    if p.session.is_some() || p.pending() {
                        self.totals.refused += 1;
                        // Said hello over the internet while linked at
                        // home: nothing changes, but a word back lets it
                        // tell the person so.
                        if kind == Kind::Hello && !p.pending() && crate::net::public_v4(from.ip()) {
                            let reply = self.packet(Kind::HelloBack, &self.hello_body());
                            let _ = self.send_to(from, &reply);
                        }
                        return;
                    }
                    if p.maybe.is_none() {
                        p.maybe = Some(Maybe {
                            addr: from,
                            start: None,
                            sent: 0,
                        });
                    }
                    if kind == Kind::Hello {
                        let reply = self.packet(Kind::HelloBack, &self.hello_body());
                        let _ = self.send_to(from, &reply);
                    }
                    return;
                }
                // Only the PC at its known address may rename itself once
                // pairing has started or it's paired.
                let locked = p.info.state != PeerState::Found || p.pending() || p.session.is_some();
                if !new && p.addr != from && locked {
                    self.totals.refused += 1;
                    return;
                }
                // A paired PC's name only comes from its locked pings: a
                // hello can be faked by anyone on the network.
                if p.key.is_none() {
                    p.info.name = name;
                    p.heard = now;
                }
                // A PC that is pairing keeps its address; one that has only
                // said hello may move.
                if !locked {
                    p.addr = from;
                    p.info.address = from.to_string();
                }
                let info = p.info.clone();
                if new {
                    self.events.push(LinkEvent::Found(info));
                }
                if kind == Kind::Hello {
                    let reply = self.packet(Kind::HelloBack, &self.hello_body());
                    let _ = self.send_to(from, &reply);
                }
            }
            Kind::PairAsk => {
                // Only PCs still in touch count, so copies of the test app
                // that were closed mid-pairing don't use up the places.
                let pending = self
                    .peers
                    .values()
                    .filter(|p| p.pending() && now.saturating_sub(p.heard) < PENDING_QUIET_US)
                    .count();
                let p = self.peers.get_mut(&sender).unwrap();
                if body.len() < 9 + 1 {
                    self.totals.malformed += 1;
                    return;
                }
                let ask: [u8; 8] = body[..8].try_into().unwrap();
                let first = body[9..].to_vec();
                if p.asked.as_ref().is_some_and(|a| a.ask == ask)
                    || p.paired_ask == Some(ask)
                    || (p.failed_ask == Some(ask) && p.show.is_none())
                {
                    // The same ask again, or a late copy of one that's over:
                    // nothing new. But if this PC now asks too, both would
                    // show a code: then an ask put off before counts again.
                    return;
                }
                if p.show.as_ref().is_some_and(|s| s.answered.is_none()) && me < sender {
                    // Both PCs asked at once: the one with the lower id
                    // keeps showing its code, the other types it. (Not when
                    // the code was typed already: then the other PC stopped
                    // before it heard so, and starts anew.)
                    return;
                }
                if p.asked.as_ref().is_some_and(|a| a.typed.is_some()) {
                    // A code was typed for its last ask, and it asks anew
                    // rather than answer: that one failed, and the person
                    // hears so. The new ask is told when it comes again.
                    p.stop_pairing();
                    p.info.state = p.resting();
                    self.events.push(LinkEvent::PairingFailed(sender));
                    return;
                }
                if !p.pending() && pending >= MAX_PENDING {
                    self.totals.refused += 1;
                    return;
                }
                // A paired PC may ask to pair again (for example after a
                // reinstall). The old pairing keeps working until the new
                // code is typed and proven, so a faked ask can't cut it off.
                p.show = None;
                p.confirm = None;
                p.asked = Some(Asked {
                    ask,
                    first,
                    typed: None,
                });
                p.pair_started = now;
                p.last_resend = now;
                p.info.state = PeerState::WaitingForCode;
                self.events.push(LinkEvent::PairingAsked(sender));
            }
            Kind::PairProof => {
                let p = self.peers.get_mut(&sender).unwrap();
                if body.len() < 10 {
                    self.totals.malformed += 1;
                    return;
                }
                let ask: [u8; 8] = body[..8].try_into().unwrap();
                let addr = p.addr;
                let no = packet(me, Kind::PairNo, &[&ask[..], &[NO_OVER, 0]].concat());
                if p.failed_ask == Some(ask) {
                    // Our "no" went missing: say it again.
                    let _ = self.send_to(addr, &no);
                    return;
                }
                let Some(s) = p.show.as_mut() else { return };
                if ask != s.ask {
                    self.totals.malformed += 1;
                    return;
                }
                let proof = &body[9..];
                if let Some((done, answer)) = &s.answered {
                    if done == proof {
                        // Our answer went missing: say it again.
                        let pkt = packet(me, Kind::PairOk, &[&s.ask[..], answer].concat());
                        let _ = self.send_to(addr, &pkt);
                    }
                    return;
                }
                match s.pairing.read(proof) {
                    Ok(Some(answer)) => {
                        s.answered = Some((proof.to_vec(), answer.clone()));
                        let pkt = packet(me, Kind::PairOk, &[&s.ask[..], &answer].concat());
                        p.last_resend = now;
                        let _ = self.send_to(addr, &pkt);
                    }
                    // A wrong code, or junk: the code is used up either way,
                    // so nobody gets a second guess at it.
                    Ok(None) | Err(_) => {
                        p.show = None;
                        p.failed_ask = Some(ask);
                        p.info.state = p.resting();
                        let _ = self.send_to(addr, &no);
                        self.events.push(LinkEvent::PairingFailed(sender));
                    }
                }
            }
            Kind::PairOk => {
                let p = self.peers.get_mut(&sender).unwrap();
                if body.len() < 8 {
                    self.totals.malformed += 1;
                    return;
                }
                let ask: [u8; 8] = body[..8].try_into().unwrap();
                if p.paired_ask == Some(ask) && p.asked.is_none() {
                    // Already done, but our last message went missing.
                    if let Some(c) = p.confirm.clone() {
                        let addr = p.addr;
                        let _ = self.send_to(addr, &packet(me, Kind::PairDone, &c));
                    }
                    return;
                }
                let Some(a) = p.asked.as_mut() else { return };
                if a.ask != ask {
                    return;
                }
                let Some((pairing, _)) = a.typed.as_mut() else {
                    return;
                };
                if !budget(&mut self.pair_budget, now) {
                    return;
                }
                let last = match pairing.read(&body[8..]) {
                    Ok(Some(last)) => last,
                    _ => {
                        self.totals.malformed += 1;
                        return;
                    }
                };
                let Some(key) = pairing.their_key() else {
                    return;
                };
                if !self.pin(sender, key, ask) {
                    return;
                }
                let p = self.peers.get_mut(&sender).unwrap();
                p.asked = None;
                let done = [&ask[..], &last].concat();
                p.confirm = Some(done.clone());
                p.last_resend = now;
                let addr = p.addr;
                let _ = self.send_to(addr, &packet(me, Kind::PairDone, &done));
            }
            Kind::PairDone => {
                let p = self.peers.get_mut(&sender).unwrap();
                if body.len() < 8 {
                    self.totals.malformed += 1;
                    return;
                }
                let ask: [u8; 8] = body[..8].try_into().unwrap();
                let Some(s) = p.show.as_mut() else { return };
                if s.ask != ask || s.answered.is_none() {
                    return;
                }
                if !budget(&mut self.pair_budget, now) {
                    return;
                }
                if s.pairing.read(&body[8..]).is_err() {
                    self.totals.malformed += 1;
                    return;
                }
                let Some(key) = s.pairing.their_key() else {
                    return;
                };
                if self.pin(sender, key, ask) {
                    let p = self.peers.get_mut(&sender).unwrap();
                    p.show = None;
                    // Still "showing" until the session is up a moment later.
                }
            }
            Kind::PairNo => {
                let p = self.peers.get_mut(&sender).unwrap();
                if body.len() < 10 {
                    self.totals.malformed += 1;
                    return;
                }
                let Some(a) = p.asked.as_mut() else { return };
                if body[..8] != a.ask {
                    return;
                }
                if a.typed.is_none() && body[8] != NO_OVER {
                    return;
                }
                // The code typed here was turned down, or the other PC gave
                // up. (Copies before this one let the same code be tried
                // again; this one never does. See `enter_code`.)
                p.asked = None;
                p.failed_ask = Some(ask_of(body));
                p.info.state = p.resting();
                self.events.push(LinkEvent::PairingFailed(sender));
            }
            // Switched off here: not even a no.
            Kind::SessionInit | Kind::SessionReply if self.off.contains(&sender) => {}
            Kind::SessionInit => {
                let p = self.peers.get_mut(&sender).unwrap();
                let Some(key) = p.key else {
                    self.totals.refused += 1;
                    return;
                };
                let moved = p.addr != from;
                if moved && p.session.is_some() && now.saturating_sub(p.opened) < MOVE_QUIET_US {
                    // The session still works at the known address: a start
                    // from elsewhere is an old one played back.
                    self.totals.refused += 1;
                    return;
                }
                if p.handshake.is_some() && me < sender && !moved {
                    // Both started at once: the lower id's session wins. (A
                    // start from a new address wins: ours went to the old
                    // address, where nobody answers it.)
                    return;
                }
                if me < sender
                    && (p.maybe.as_ref()).is_some_and(|m| m.addr == from && m.start.is_some())
                {
                    // The same, with both at new addresses.
                    return;
                }
                if now.saturating_sub(p.last_answer) < ANSWER_GAP_US {
                    // At most a few answers a second, so replayed starts
                    // can't keep this PC busy. Only answers count, so junk
                    // starts the lock refuses can't hold up the real one.
                    return;
                }
                if self
                    .held_starts
                    .get(&from)
                    .is_some_and(|t| now.saturating_sub(*t) < START_HOLD_US)
                {
                    // The lock turned down a start from here a moment ago:
                    // don't spend another key exchange on this address yet.
                    self.totals.refused += 1;
                    return;
                }
                if moved {
                    if now.saturating_sub(self.start_budget.0) >= 1_000_000 {
                        self.start_budget = (now, 0);
                    }
                    if self.start_budget.1 >= MAX_STARTS_PER_SEC {
                        self.totals.refused += 1;
                        return;
                    }
                    self.start_budget.1 += 1;
                }
                let Ok(ans) = self.lock.session_answer(me, sender, body) else {
                    self.totals.refused += 1;
                    self.hold_starts_from(from, now);
                    return;
                };
                let p = self.peers.get_mut(&sender).unwrap();
                if ans.their_key != key {
                    self.totals.refused += 1;
                    self.hold_starts_from(from, now);
                    return;
                }
                // A PC that restarted with its clock behind sends older
                // stamps. Once the session here has gone quiet (and nothing
                // was taken since), such a start is taken from the PC's
                // known address only; it can't move the address.
                let came_back = p.session.is_none()
                    && p.reply_cache.is_none()
                    && from == p.addr
                    && !p.came_back_used;
                let old = ans.stamp <= p.their_stamp;
                if old && !came_back {
                    let addr = p.addr;
                    // An old start played back, or a repeat whose reply
                    // went missing.
                    if let Some((st, reply)) = &p.reply_cache
                        && *st == ans.stamp
                    {
                        p.last_answer = now;
                        let pkt = packet(
                            me,
                            Kind::SessionReply,
                            &[&st.to_le_bytes()[..], reply].concat(),
                        );
                        let _ = self.send_to(addr, &pkt);
                    } else if from == p.addr && p.session.is_some() {
                        // Not held while a session works at this address:
                        // a start played back with the PC's own address
                        // would hold up the real PC's next start (it
                        // restarted). Counted as an answer instead, so
                        // replays still cost at most a few key exchanges a
                        // second.
                        p.last_answer = now;
                    } else {
                        self.hold_starts_from(from, now);
                    }
                    return;
                }
                if old {
                    p.came_back_used = true;
                }
                if p.addr != from {
                    p.addr = from;
                    p.info.address = from.to_string();
                }
                let addr = p.addr;
                p.last_answer = now;
                // Never lowered: an older start is only taken as above.
                p.their_stamp = p.their_stamp.max(ans.stamp);
                p.reply_cache = Some((ans.stamp, ans.reply.clone()));
                p.session = Some(Session {
                    sealer: ans.sealer,
                    counter: 1,
                    window: ReplayWindow::default(),
                });
                p.opened = now;
                p.heard = now;
                p.handshake = None;
                p.maybe = None;
                // A new session: the other PC counts its blocks from
                // wherever it likes (from 0 if it restarted).
                p.buffer.fresh();
                p.new_session();
                let pkt = packet(
                    me,
                    Kind::SessionReply,
                    &[&ans.stamp.to_le_bytes()[..], &ans.reply].concat(),
                );
                let _ = self.send_to(addr, &pkt);
                self.session_up(sender);
            }
            Kind::SessionReply => {
                let p = self.peers.get_mut(&sender).unwrap();
                if body.len() < 8 {
                    self.totals.malformed += 1;
                    return;
                }
                let stamp = u64::from_le_bytes(body[..8].try_into().unwrap());
                let ours = |h: &Option<(u64, Box<dyn Handshake>)>| {
                    h.as_ref().is_some_and(|(st, _)| *st == stamp)
                };
                let hs = match &mut p.maybe {
                    Some(m) if m.addr == from && ours(&m.start) => m.start.take(),
                    _ if p.addr == from && ours(&p.handshake) => p.handshake.take(),
                    _ => return,
                };
                match hs.unwrap().1.finish(&body[8..]) {
                    Ok(sealer) => {
                        // Proven: it's the same PC, wherever it is now.
                        p.addr = from;
                        p.info.address = from.to_string();
                        p.handshake = None;
                        p.maybe = None;
                        p.session = Some(Session {
                            sealer,
                            counter: 1,
                            window: ReplayWindow::default(),
                        });
                        p.opened = now;
                        p.heard = now;
                        p.buffer.fresh();
                        p.new_session();
                        self.session_up(sender);
                    }
                    Err(_) => self.totals.refused += 1,
                }
            }
            Kind::Sealed => {
                let p = self.peers.get_mut(&sender).unwrap();
                let Some(s) = p.session.as_mut() else {
                    self.totals.refused += 1;
                    return;
                };
                if body.len() < 8 {
                    self.totals.malformed += 1;
                    return;
                }
                let counter = u64::from_le_bytes(body[..8].try_into().unwrap());
                let ad = &data[..HEADER + 8];
                let Some(plain) = s.sealer.open(counter, ad, &body[8..]) else {
                    self.totals.refused += 1;
                    return;
                };
                let Some(inner) = plain
                    .first()
                    .and_then(|b| Kind::from(*b))
                    .filter(|k| k.sealed_inside())
                else {
                    self.totals.malformed += 1;
                    return;
                };
                if !s.window.accept(counter) {
                    // The very same packet again.
                    if inner == Kind::Audio {
                        p.buffer.stats.duplicates += 1;
                    }
                    return;
                }
                p.opened = now;
                p.heard = now;
                // Real traffic: the session is the PC's own.
                p.came_back_used = false;
                self.inner(sender, inner, &plain[1..]);
            }
            Kind::Audio => {
                // Unlocked sound: only when both PCs' switches are off (the
                // same rule as for sending), from a paired PC at its address
                // (checked above) on the home network. A PC whose switch is
                // on never sends unlocked, so unlocked sound "from" it is
                // faked and is refused.
                let ok = self
                    .peers
                    .get(&sender)
                    .is_some_and(|p| p.ready() && self.plain_sound(p));
                if !ok {
                    self.totals.refused += 1;
                    return;
                }
                self.inner(sender, kind, body);
            }
            Kind::Forget
            | Kind::Ping
            | Kind::Pong
            | Kind::Report
            | Kind::Video
            | Kind::VideoReport
            | Kind::Files => {
                // Only ever accepted locked.
                self.totals.refused += 1;
            }
        }
    }

    /// A message from a paired PC, after its lock was checked.
    fn inner(&mut self, sender: LinkId, kind: Kind, body: &[u8]) {
        let now = self.clock();
        let me = self.id;
        let Some(p) = self.peers.get_mut(&sender) else {
            return;
        };
        if !p.ready() {
            return;
        }
        match kind {
            Kind::Forget => {
                p.unpair();
                self.files.forget(sender);
                self.events.push(LinkEvent::Forgotten(sender));
            }
            Kind::Ping => {
                // Time, flags, then (from copies that send it) the name.
                let name = if body.len() > 9 {
                    parse_name(&body[9..])
                } else {
                    None
                };
                if body.len() < 9 || (body.len() > 9 && name.as_deref().is_none_or(str::is_empty)) {
                    self.totals.malformed += 1;
                    return;
                }
                if let Some(name) = name {
                    p.info.name = name;
                }
                let flags = body[8];
                p.plain_ok = flags & PING_PLAIN_OK != 0;
                p.wants = flags & PING_WANTS != 0;
                p.takes_files = flags & PING_FILES != 0;
                if flags & PING_OFF != 0 {
                    p.hang_up();
                    let why = format!(
                        "Lantern Link was closed or switched off on {}, so it stopped.",
                        p.info.name
                    );
                    self.files.gone(sender, &why);
                    p.off_there = true;
                    p.hs_sent = now.max(1);
                    return;
                }
                // Older copies stop after the name: no video.
                let rest = body.get(10 + body.get(9).map_or(0, |n| *n as usize)..);
                let (codecs, offer) = match rest {
                    Some([c, o, ..]) => (*c, What::from_byte(*o)),
                    _ => (0, None),
                };
                p.video_codecs = codecs;
                p.said_video = true;
                p.offers = offer;
                let wants = flags & PING_WANTS_VIDEO != 0 && codecs != 0;
                if p.wants_video && !wants {
                    // It stopped showing it: nothing more goes out, and the
                    // next time starts afresh.
                    p.video_out = None;
                }
                p.wants_video = wants;
                let mut b = body[..8].to_vec();
                b.extend_from_slice(&now.to_le_bytes());
                if let Some(pkt) = seal(me, p, Kind::Pong, &b) {
                    let addr = p.addr;
                    let _ = self.send_to(addr, &pkt);
                }
            }
            Kind::Pong => {
                if body.len() != 16 {
                    self.totals.malformed += 1;
                    return;
                }
                let t1 = u64::from_le_bytes(body[..8].try_into().unwrap());
                let t2 = u64::from_le_bytes(body[8..].try_into().unwrap());
                if t1 > now || now - t1 > 10_000_000 {
                    return;
                }
                let rtt = now - t1;
                // Their clock minus ours, assuming the way there and back
                // take as long as each other.
                let offset = (t2 as i128 - (t1 as i128 + now as i128) / 2) as i64;
                // The other PC slept, or its program started again: its clock
                // jumped, and what was measured before says nothing now.
                if !p.pings.is_empty() && offset.abs_diff(p.offset()) > CLOCK_JUMP_US + rtt {
                    p.pings.clear();
                    p.buffer.forget_delay();
                }
                // No sound comes from there any more: its last delay would
                // stand there as if it were today's.
                if now.saturating_sub(p.buffer.played_at) > DELAY_OLD_US {
                    p.buffer.delay_count = 0;
                    p.buffer.stats.delay_ms_avg = 0.0;
                }
                p.pings.push((rtt, offset));
                if p.pings.len() > PING_KEEP {
                    p.pings.remove(0);
                }
                p.buffer.stats.round_trip_ms = round_trip_ms(&p.pings);
            }
            Kind::Report => match parse_report(body) {
                Some(s) => p.remote = Some(s),
                None => self.totals.malformed += 1,
            },
            Kind::Files => {
                // Only for a copy that said it takes them, or sends some.
                if !self.takes_files {
                    return;
                }
                let live = now.saturating_sub(self.live_at) < LIVE_US;
                let name = p.info.name.clone();
                if !self.files.message(sender, now, body, live, &name) {
                    self.totals.malformed += 1;
                }
            }
            Kind::Audio => {
                self.live_at = now;
                let Some(block) = parse_audio(body) else {
                    self.totals.malformed += 1;
                    return;
                };
                // The trip time only needs to be compared with itself, so the
                // two clocks' difference doesn't matter here.
                p.buffer.push_at(block, Some((now, 0)));
            }
            Kind::Video => {
                if !self.shows_video.contains(&sender) || self.video_codecs == 0 {
                    // Not asked for (or a late piece after Hide): dropped.
                    return;
                }
                self.live_at = now;
                let offset = (!p.pings.is_empty()).then(|| p.offset());
                if !p.video_in.packet(now, body, offset) {
                    self.totals.malformed += 1;
                }
            }
            Kind::VideoReport => match Report::read(body) {
                Some(r) => {
                    let rtt = p.rtt();
                    if let Some(v) = p.video_out.as_mut() {
                        v.report(now, &r, rtt);
                    }
                }
                None => self.totals.malformed += 1,
            },
            _ => {}
        }
    }
}

/// What a ping holds: the time, flags, this copy's name (locked with the
/// rest, so a paired PC only takes a new name the key proves, see
/// `Kind::Hello`), then the video formats it can show and what it offers to
/// show there. Copies from before video ignore those two.
fn ping_body(now: u64, flags: u8, hello: &[u8], codecs: u8, offer: Option<What>) -> Vec<u8> {
    let mut b = now.to_le_bytes().to_vec();
    b.push(flags);
    b.extend_from_slice(hello);
    b.push(codecs);
    b.push(offer.map_or(0, What::byte));
    b
}

/// Lock a message for a paired PC: its counter, then the sealed kind and
/// body. The header and counter are checked by the lock but not hidden.
fn seal(me: LinkId, p: &mut Peer, kind: Kind, body: &[u8]) -> Option<Vec<u8>> {
    let s = p.session.as_mut()?;
    let counter = s.counter;
    s.counter += 1;
    let mut pkt = packet(me, Kind::Sealed, &counter.to_le_bytes());
    let mut plain = Vec::with_capacity(1 + body.len());
    plain.push(kind as u8);
    plain.extend_from_slice(body);
    let sealed = s.sealer.seal(counter, &pkt, &plain)?;
    pkt.extend_from_slice(&sealed);
    Some(pkt)
}

impl LinkTransport for UdpLink {
    fn name(&self) -> &'static str {
        "udp-link"
    }

    fn id(&self) -> LinkId {
        self.id
    }

    fn pc_name(&self) -> String {
        self.name.clone()
    }

    fn address(&self) -> String {
        self.sock
            .local_addr()
            .map(|a| a.to_string())
            .unwrap_or_default()
    }

    fn introduce(&mut self, address: &str) -> Result<(), LinkError> {
        let mut addr = if self.allow_internet {
            crate::net::parse_address_any(address)
        } else {
            crate::net::parse_address(address)
        }
        .map_err(LinkError::Io)?;
        if let std::net::IpAddr::V6(v6) = addr.ip()
            && self.sock.local_addr().is_ok_and(|l| l.is_ipv4())
        {
            // This copy's socket only speaks IPv4. An IPv4 address written
            // the IPv6 way (::ffff:192.168.1.20) is the same address.
            match v6.to_ipv4_mapped() {
                Some(v4) => addr = SocketAddr::new(v4.into(), addr.port()),
                None => return Err(LinkError::Io("This PC's Link uses addresses with dots (IPv4). Type the other PC's address like 192.168.1.20.".into())),
            }
        }
        let pkt = self.packet(Kind::Hello, &self.hello_body());
        self.send_to(addr, &pkt)
    }

    fn peers(&self) -> Vec<PeerInfo> {
        let mut v: Vec<_> = self.peers.values().map(|p| p.info.clone()).collect();
        v.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        v
    }

    fn start_pairing(&mut self, peer: LinkId) -> Result<String, LinkError> {
        let me = self.id;
        if !self.peers.contains_key(&peer) {
            return Err(LinkError::UnknownPeer);
        }
        // The code is the pairing secret, so it only ever comes from the
        // system's own random source (never the clock fallback).
        let n = u32::from_le_bytes(
            crate::link_api::secret_random_bytes()
                .ok_or_else(|| LinkError::Io("Link's lock couldn't start the pairing.".into()))?,
        );
        let code = format!("{:06}", n % 1_000_000);
        let (pairing, first) = self
            .lock
            .pair_as_shower(&code, me, peer)
            .map_err(|_| LinkError::Io("Link's lock couldn't start the pairing.".into()))?;
        let ask: [u8; 8] = random_bytes();
        let now = self.clock();
        let forgot = self.forgot_this_pc(peer);
        let p = self.peers.get_mut(&peer).unwrap();
        // One that forgot this PC can't prove a new address with the old key:
        // the ask goes to where it says hello from, and the code proves it.
        if forgot && let Some(h) = p.only_hello.take() {
            p.addr = h.from;
            p.info.address = h.from.to_string();
            p.maybe = None;
        }
        p.asked = None;
        p.confirm = None;
        p.show = Some(Show {
            ask,
            pairing,
            first: first.clone(),
            answered: None,
        });
        p.pair_started = now;
        p.last_resend = now;
        p.info.state = PeerState::ShowingCode { code: code.clone() };
        let addr = p.addr;
        let pkt = self.packet(Kind::PairAsk, &[&ask[..], &[0], &first].concat());
        self.send_to(addr, &pkt)?;
        Ok(code)
    }

    fn enter_code(&mut self, peer: LinkId, code: &str) -> Result<(), LinkError> {
        let me = self.id;
        let now = self.clock();
        let p = self.peers.get(&peer).ok_or(LinkError::UnknownPeer)?;
        let a = p.asked.as_ref().ok_or(LinkError::NoPairingStarted)?;
        let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        if code.len() != 6 {
            return Err(LinkError::NotSixDigits);
        }
        if a.typed.is_some() {
            // Sent already; its answer is on the way.
            return Ok(());
        }
        // A code goes out once, whoever asks for it. The PC asking may only
        // say it's the one showing the code, and each time it's typed gives
        // that PC one guess.
        self.used_codes
            .retain(|(_, t)| now.saturating_sub(*t) < 2 * PAIR_TIMEOUT_US);
        if self.used_codes.iter().any(|(c, _)| *c == code) {
            return Err(LinkError::CodeUsed);
        }
        let (pairing, proof) =
            self.lock
                .pair_as_typer(&code, me, peer, &a.first)
                .map_err(|_| {
                    LinkError::Io(
                        "The other PC's pairing message was damaged. Please try pairing again."
                            .into(),
                    )
                })?;
        self.used_codes.push((code, now));
        let p = self.peers.get_mut(&peer).unwrap();
        let a = p.asked.as_mut().unwrap();
        let pkt = packet(me, Kind::PairProof, &[&a.ask[..], &[0], &proof].concat());
        a.typed = Some((pairing, proof));
        p.last_resend = now;
        let addr = p.addr;
        self.send_to(addr, &pkt)
    }

    fn forget(&mut self, peer: LinkId) -> Result<(), LinkError> {
        let me = self.id;
        let p = self.peers.get_mut(&peer).ok_or(LinkError::UnknownPeer)?;
        let mut out = Vec::new();
        if p.ready() {
            // Sent three times: over the internet one may go missing, and
            // the other PC ignores the extra ones.
            for _ in 0..3 {
                if let Some(pkt) = seal(me, p, Kind::Forget, &[]) {
                    out.push(pkt);
                }
            }
        }
        let addr = p.addr;
        p.unpair();
        self.files.forget(peer);
        // Paired again later, it isn't "Off" any more.
        self.off.remove(&peer);
        for pkt in out {
            let _ = self.send_to(addr, &pkt);
        }
        Ok(())
    }

    fn send(&mut self, peer: LinkId, block: &Block) -> Result<(), LinkError> {
        let me = self.id;
        let plain = {
            let p = self.peers.get(&peer).ok_or(LinkError::UnknownPeer)?;
            // A paired PC asking to pair again doesn't stop the sound: the
            // old pairing keeps working until a new code is proven.
            if !p.ready() {
                return Err(LinkError::NotPaired);
            }
            if block.samples.len() != BLOCK_SAMPLES {
                return Err(LinkError::BadBlock);
            }
            if !p.wants {
                // The other PC doesn't play this PC's sound (it's set to Off
                // or Send only there), or hasn't said yet: nothing goes.
                return Ok(());
            }
            self.plain_sound(p)
        };
        let p = self.peers.get_mut(&peer).unwrap();
        let addr = p.addr;
        let pkt = if plain {
            audio_packet(me, block)
        } else {
            seal(me, p, Kind::Audio, &audio_body(block)).ok_or(LinkError::NotPaired)?
        };
        self.totals.sent += 1;
        self.live_at = self.clock();
        let w = self.weather.clone();
        if w.drop_every > 0 && block.seq % w.drop_every == w.drop_every - 1 {
            return Ok(());
        }
        if w.swap_pairs {
            if block.seq.is_multiple_of(2) {
                self.held = Some((addr, pkt));
                return Ok(());
            }
            self.send_sound(addr, &pkt)?;
            if let Some((a, held)) = self.held.take() {
                self.send_sound(a, &held)?;
            }
        } else {
            self.send_sound(addr, &pkt)?;
        }
        if w.duplicate_every > 0 && block.seq.is_multiple_of(w.duplicate_every) {
            self.send_sound(addr, &pkt)?;
        }
        Ok(())
    }

    fn set_wants_sound(&mut self, peer: LinkId, on: bool) {
        let first = self.wants_sound.is_none();
        let w = self.wants_sound.get_or_insert_with(HashSet::new);
        let changed = if on { w.insert(peer) } else { w.remove(&peer) };
        // Entries for PCs that went from the list (removed, or pushed out by
        // a flood of made-up ones) aren't kept forever.
        if w.len() > 4 * MAX_PEERS {
            let known: HashSet<LinkId> = self.peers.keys().copied().collect();
            w.retain(|id| known.contains(id));
        }
        if first {
            // Every paired PC was told "send" until now.
            self.ping_soon(None);
        } else if changed {
            self.ping_soon(Some(peer));
        }
    }

    fn peer_wants_sound(&self, peer: LinkId) -> bool {
        self.peers.get(&peer).is_some_and(|p| p.ready() && p.wants)
    }

    fn poll(&mut self) -> Vec<LinkEvent> {
        let mut buf = [0u8; 2048];
        // Whoever sends far too much must not keep this PC's sound waiting:
        // the rest is read next time, a moment later.
        let begun = std::time::Instant::now();
        for n in 0..10_000 {
            if n % 32 == 31 && begun.elapsed() > POLL_FOR {
                break;
            }
            match self.sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    let data = buf[..n].to_vec();
                    self.handle(from, &data);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                // Other errors (for example a "port unreachable" echo from a
                // copy that went away) only affect that one packet.
                Err(_) => continue,
            }
        }
        self.pass_sound_on();
        self.keep_in_touch();
        self.move_video();
        self.move_files();
        std::mem::take(&mut self.events)
    }

    fn play(&mut self, peer: LinkId, now_us: u64) -> Option<Block> {
        let p = self.peers.get_mut(&peer)?;
        if !p.ready() {
            return None;
        }
        let offset = p.offset();
        p.buffer.play(now_us, offset)
    }

    fn play_due(&mut self, peer: LinkId, now_us: u64) -> Option<Block> {
        let p = self.peers.get_mut(&peer)?;
        if !p.ready() {
            return None;
        }
        let offset = p.offset();
        p.buffer.play_due(now_us, offset)
    }

    fn stats(&self, peer: LinkId) -> LinkStats {
        self.peers
            .get(&peer)
            .map(|p| p.buffer.stats.clone())
            .unwrap_or_default()
    }

    fn totals(&self) -> LinkTotals {
        self.totals.clone()
    }

    fn remote_stats(&self, peer: LinkId) -> Option<LinkStats> {
        self.peers.get(&peer).and_then(|p| p.remote.clone())
    }
}

/// Average of the recent round trips, in ms.
fn round_trip_ms(pings: &[(u64, i64)]) -> f64 {
    if pings.is_empty() {
        return 0.0;
    }
    pings.iter().map(|(r, _)| *r as f64).sum::<f64>() / pings.len() as f64 / 1000.0
}

/// A report about the sound heard: counts, then times in microseconds.
fn report_body(s: &LinkStats) -> Vec<u8> {
    let us = |ms: f64| (ms.max(0.0) * 1000.0) as u64;
    let f = [
        s.received,
        s.played,
        s.lost,
        s.late,
        s.duplicates,
        s.underruns,
        s.trimmed,
        us(s.delay_ms_avg),
        us(s.delay_ms_max),
        us(s.round_trip_ms),
        us(s.buffer_ms),
    ];
    f.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn parse_report(body: &[u8]) -> Option<LinkStats> {
    if body.len() != 11 * 8 {
        return None;
    }
    let v: Vec<u64> = body
        .chunks_exact(8)
        .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
        .collect();
    let ms = |x: u64| x as f64 / 1000.0;
    Some(LinkStats {
        received: v[0],
        played: v[1],
        lost: v[2],
        late: v[3],
        duplicates: v[4],
        underruns: v[5],
        trimmed: v[6],
        delay_ms_avg: ms(v[7]),
        delay_ms_max: ms(v[8]),
        round_trip_ms: ms(v[9]),
        buffer_ms: ms(v[10]),
        ..LinkStats::default()
    })
}

fn packet(id: LinkId, kind: Kind, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(HEADER + body.len());
    v.extend_from_slice(MAGIC);
    v.push(VERSION);
    v.push(kind as u8);
    v.extend_from_slice(&id.0);
    v.extend_from_slice(body);
    v
}

/// The body of a sound message: sequence, send time, count, samples.
fn audio_body(b: &Block) -> Vec<u8> {
    let mut body = Vec::with_capacity(14 + b.samples.len() * 2);
    body.extend_from_slice(&b.seq.to_le_bytes());
    body.extend_from_slice(&b.sent_us.to_le_bytes());
    body.extend_from_slice(&(b.samples.len() as u16).to_le_bytes());
    for s in &b.samples {
        body.extend_from_slice(&s.to_le_bytes());
    }
    body
}

/// An unlocked sound packet as `from` would send it. Public so the tests
/// (and the demo's "stranger") can try sending sound without pairing.
pub fn audio_packet(from: LinkId, b: &Block) -> Vec<u8> {
    packet(from, Kind::Audio, &audio_body(b))
}

fn parse(data: &[u8]) -> Option<(LinkId, Kind, &[u8])> {
    if data.len() < HEADER || &data[..4] != MAGIC || data[4] != VERSION {
        return None;
    }
    let kind = Kind::from(data[5])?;
    let id = LinkId(data[6..22].try_into().ok()?);
    Some((id, kind, &data[HEADER..]))
}

/// Whether the lock may check one more pairing answer this second: junk ones
/// would otherwise cost a key exchange each. Honest ones are few, and sent
/// again.
fn budget((since, used): &mut (u64, u32), now: u64) -> bool {
    if now.saturating_sub(*since) >= 1_000_000 {
        (*since, *used) = (now, 0);
    }
    *used += 1;
    *used <= MAX_STARTS_PER_SEC
}

/// The ask a pairing message belongs to (checked to be there).
fn ask_of(body: &[u8]) -> [u8; 8] {
    body[..8].try_into().unwrap()
}

fn parse_name(body: &[u8]) -> Option<String> {
    let n = *body.first()? as usize;
    let raw = body.get(1..1 + n)?;
    Some(clean_name(&String::from_utf8_lossy(raw)))
}

fn parse_audio(body: &[u8]) -> Option<Block> {
    if body.len() < 14 {
        return None;
    }
    let seq = u32::from_le_bytes(body[0..4].try_into().ok()?);
    let sent_us = u64::from_le_bytes(body[4..12].try_into().ok()?);
    let n = u16::from_le_bytes(body[12..14].try_into().ok()?) as usize;
    if n != BLOCK_SAMPLES || body.len() != 14 + n * 2 {
        return None;
    }
    let samples = body[14..]
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(Block {
        seq,
        sent_us,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link_api::contract;

    fn pair() -> (UdpLink, UdpLink) {
        pair_skewed(0)
    }

    /// Two paired copies; b's clock runs `skew` microseconds ahead of a's.
    fn pair_skewed(skew: i64) -> (UdpLink, UdpLink) {
        let mut a = UdpLink::new("This PC", "127.0.0.1:0").unwrap();
        let mut b = UdpLink::new("Streaming PC", "127.0.0.1:0").unwrap();
        b.clock_skew_us = skew;
        contract::find_each_other(&mut a, &mut b);
        contract::pair_with_code(&mut a, &mut b);
        (a, b)
    }

    /// Send `n` blocks from a to b, then play everything that arrived.
    fn send_and_play(a: &mut UdpLink, b: &mut UdpLink, n: u32) -> Vec<Block> {
        let (ai, bi) = (a.id(), b.id());
        // Sound only goes once b's ping said it plays it.
        assert!(
            contract::settle(a, b, |a, _| a.peer_wants_sound(bi)),
            "b never said it wants a's sound"
        );
        let mut got = Vec::new();
        let mut quiet = 0;
        let mut seq = 0;
        while quiet < 30 {
            // Ten blocks (50 ms) at a time, like a busy PC catching up.
            for _ in 0..10 {
                if seq < n {
                    a.send(bi, &demo_block(seq, now_us())).unwrap();
                    seq += 1;
                }
            }
            b.poll();
            let before = got.len();
            while let Some(blk) = b.play(ai, now_us()) {
                got.push(blk);
            }
            quiet = if got.len() == before { quiet + 1 } else { 0 };
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        got
    }

    #[test]
    fn two_copies_pass_the_shared_link_checks() {
        let mut a = UdpLink::new("This PC", "127.0.0.1:0").unwrap();
        let mut b = UdpLink::new("Streaming PC", "127.0.0.1:0").unwrap();
        contract::check_all(&mut a, &mut b);
    }

    fn asked(a: &mut UdpLink, b: &mut UdpLink) -> String {
        let (ai, bi) = (a.id(), b.id());
        let code = b.start_pairing(ai).unwrap();
        assert!(contract::settle(a, b, |a, _| a.peer(bi).unwrap().state
            == PeerState::WaitingForCode));
        code
    }

    fn not(code: &str) -> &'static str {
        if code == "000000" { "111111" } else { "000000" }
    }

    /// While a big file has the system full, sound waits in order and goes
    /// first once there's room; only the oldest is given up when it's long.
    #[test]
    fn sound_waits_for_room_and_goes_first() {
        let (mut a, mut b) = found_pair();
        let (ai, bi) = (a.id(), b.id());
        let code = asked(&mut a, &mut b);
        a.enter_code(bi, &code).unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, b| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::Paired
            && b.peer(ai).unwrap().state == PeerState::Paired));
        a.room = Some(0);
        for seq in 0..10 {
            a.send(bi, &demo_block(seq, now_us())).unwrap();
        }
        assert_eq!(a.unsent_sound.len(), 10);
        assert!(a.leave_room(), "files and video wait too");
        a.room = Some(4);
        a.poll();
        assert_eq!(a.unsent_sound.len(), 6, "the first ones went");
        a.send(bi, &demo_block(10, now_us())).unwrap();
        assert_eq!(a.unsent_sound.len(), 7, "a new one goes behind them");
        a.room = None;
        a.poll();
        assert!(a.unsent_sound.is_empty() && !a.leave_room());
        let mut got = Vec::new();
        for _ in 0..400 {
            b.poll();
            while let Some(blk) = b.play(ai, now_us()) {
                got.push(blk.seq);
            }
            if got.len() == 11 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(got, (0..=10).collect::<Vec<_>>());
        a.room = Some(0);
        for seq in 11..90 {
            a.send(bi, &demo_block(seq, now_us())).unwrap();
        }
        assert_eq!(a.unsent_sound.len(), MAX_UNSENT_SOUND);
    }

    /// One wrong code ends the pairing on both PCs, and neither the code
    /// shown nor the one typed is taken again.
    #[test]
    fn a_code_is_good_for_one_try() {
        let (mut a, mut b) = found_pair();
        let (ai, bi) = (a.id(), b.id());
        let code = asked(&mut a, &mut b);
        a.enter_code(bi, not(&code)).unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, b| [
            a.peer(bi),
            b.peer(ai)
        ]
        .iter()
        .all(|p| p.as_ref().unwrap().state == PeerState::Found)));
        // The right code is too late now.
        assert_eq!(a.enter_code(bi, &code), Err(LinkError::NoPairingStarted));
        // The next one has a new code; the one that failed isn't sent again.
        let next = asked(&mut a, &mut b);
        assert_eq!(a.enter_code(bi, not(&code)), Err(LinkError::CodeUsed));
        assert_eq!(a.enter_code(bi, "12345"), Err(LinkError::NotSixDigits));
        assert_eq!(a.peer(bi).unwrap().state, PeerState::WaitingForCode);
        // Codes typed with spaces still count.
        a.enter_code(bi, &format!("{} {}", &next[..3], &next[3..]))
            .unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, b| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::Paired
            && b.peer(ai).unwrap().state == PeerState::Paired));
        assert_eq!(a.enter_code(bi, "12345"), Err(LinkError::NoPairingStarted));
    }

    /// Pressing Pair again before the answer is there changes nothing.
    #[test]
    fn typing_the_code_twice_still_pairs() {
        let (mut a, mut b) = found_pair();
        let (ai, bi) = (a.id(), b.id());
        let code = asked(&mut a, &mut b);
        a.enter_code(bi, &code).unwrap();
        a.enter_code(bi, &code).unwrap();
        a.enter_code(bi, not(&code)).unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, b| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::Paired
            && b.peer(ai).unwrap().state == PeerState::Paired));
    }

    /// "Not now" holds while the other PC keeps showing its code; put off,
    /// the ask comes back.
    #[test]
    fn a_turned_down_ask_stays_down() {
        let (mut a, mut b) = found_pair();
        let bi = b.id();
        asked(&mut a, &mut b);
        a.poll();
        a.put_off(bi);
        assert_eq!(a.peer(bi).unwrap().state, PeerState::Found);
        let again = |a: &mut UdpLink, b: &mut UdpLink| {
            b.clock_skew_us += 1_100_000;
            b.poll();
            std::thread::sleep(std::time::Duration::from_millis(30));
            a.poll()
        };
        assert_eq!(again(&mut a, &mut b), vec![LinkEvent::PairingAsked(bi)]);
        a.forget(bi).unwrap();
        for _ in 0..3 {
            assert_eq!(again(&mut a, &mut b), vec![]);
        }
        // A new start on that PC is a new ask.
        let ai = a.id();
        b.forget(ai).unwrap();
        b.start_pairing(ai).unwrap();
        assert_eq!(again(&mut a, &mut b), vec![LinkEvent::PairingAsked(bi)]);
    }

    #[test]
    fn a_stranger_is_never_heard() {
        let (mut a, mut b) = pair();
        let (ai, bi) = (a.id(), b.id());
        // A copy that found b but never paired can't send at all...
        let mut stranger = UdpLink::new("Stranger", "127.0.0.1:0").unwrap();
        contract::find_each_other(&mut stranger, &mut b);
        assert_eq!(
            stranger.send(bi, &demo_block(0, now_us())),
            Err(LinkError::NotPaired)
        );
        // ...and packets it forges, under its own id or the paired PC's id,
        // are refused.
        let raw = UdpSocket::bind("127.0.0.1:0").unwrap();
        for seq in 0..20 {
            raw.send_to(
                &audio_packet(stranger.id(), &demo_block(seq, now_us())),
                b.address(),
            )
            .unwrap();
            raw.send_to(&audio_packet(ai, &demo_block(seq, now_us())), b.address())
                .unwrap();
        }
        assert!(
            contract::settle(&mut a, &mut b, |_, b| b.totals().refused >= 40),
            "refused {}",
            b.totals().refused
        );
        assert_eq!(
            b.stats(ai).received,
            0,
            "nothing from the stranger reached the paired PC's sound"
        );
        assert_eq!(b.stats(stranger.id()).received, 0);
        // The real paired PC still gets through.
        let got = send_and_play(&mut a, &mut b, 20);
        assert_eq!(got.len(), 20);
    }

    /// Made-up packets that look like they come from the paired PC itself
    /// (unlocked, and as if locked by it), with any numbers at all inside:
    /// nothing may crash, hang or grow
    /// without limit, and sound still works afterwards. (Run without
    /// --release too, where number overflows would stop the test.)
    #[test]
    fn hostile_packets_from_the_paired_pc_do_no_harm() {
        let (mut a, mut b) = pair();
        let (ai, bi) = (a.id(), b.id());
        let a_addr = b.peer_addr(ai).unwrap();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let started = std::time::Instant::now();
        for i in 0..20_000u32 {
            let kind = 1 + (rnd() % 15) as u8;
            let mut body = Vec::new();
            match kind {
                8 => {
                    // Sound with wild sequence numbers and times.
                    let seq = match i % 4 {
                        0 => rnd() as u32,
                        1 => u32::MAX - (rnd() % 3) as u32,
                        _ => (rnd() % 3000) as u32,
                    };
                    let sent = match i % 3 {
                        0 => rnd(),
                        1 => u64::MAX,
                        _ => now_us(),
                    };
                    body.extend_from_slice(&seq.to_le_bytes());
                    body.extend_from_slice(&sent.to_le_bytes());
                    body.extend_from_slice(&(BLOCK_SAMPLES as u16).to_le_bytes());
                    body.resize(14 + BLOCK_SAMPLES * 2, (rnd() & 0xff) as u8);
                }
                9..=11 => {
                    let n = [8, 16, 88][(kind - 9) as usize];
                    for _ in 0..n / 8 {
                        let v = if rnd() % 2 == 0 {
                            rnd()
                        } else {
                            u64::MAX - rnd() % 5
                        };
                        body.extend_from_slice(&v.to_le_bytes());
                    }
                    if kind == 9 {
                        body.push((rnd() % 3) as u8);
                    }
                }
                _ => {
                    let n = (rnd() % 40) as usize;
                    body.extend((0..n).map(|_| (rnd() & 0xff) as u8));
                }
            }
            // Forget and a fresh pairing ask would end the test early; they
            // are checked elsewhere.
            if kind == 3 || kind == 7 {
                continue;
            }
            let k = Kind::from(kind).unwrap();
            if k.sealed_inside() && i % 2 == 0 {
                // As if the paired PC itself (which holds the session's
                // keys) sent it locked: the checks after the lock.
                b.inner(ai, k, &body);
            } else {
                let pkt = packet(ai, k, &body);
                b.handle(a_addr, &pkt);
            }
            if i % 7 == 0 {
                let off = b.clock_offset_us(ai).unwrap_or(0);
                while b.play(ai, now_us()).is_some() {}
                let _ = off;
            }
            let p = &b.peers[&ai];
            assert!(p.buffer.blocks.len() <= MAX_DEPTH);
            assert!(p.buffer.target <= MAX_TARGET);
            assert!(p.pings.len() <= PING_KEEP);
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        assert_eq!(b.peers[&ai].info.state, PeerState::Paired);
        let _ = bi;
        // Sound from the real PC still gets through (after the buffer starts
        // over on the new sequence numbers).
        b.peers.get_mut(&ai).unwrap().reset_sound();
        let got = send_and_play(&mut a, &mut b, 30);
        assert_eq!(got.len(), 30);
    }

    /// A flood of made-up PCs saying hello can't grow the list without
    /// limit, and doesn't push out a paired PC.
    #[test]
    fn a_flood_of_made_up_pcs_is_capped() {
        let (a, mut b) = pair();
        let ai = a.id();
        let from: SocketAddr = "127.0.0.1:9".parse().unwrap();
        for i in 0..5000u32 {
            let mut id = [0u8; 16];
            id[..4].copy_from_slice(&i.to_le_bytes());
            id[15] = 0xee;
            let mut body = vec![4];
            body.extend_from_slice(b"fake");
            b.handle(from, &packet(LinkId(id), Kind::HelloBack, &body));
        }
        assert!(b.peers.len() <= MAX_PEERS);
        assert!(b.totals().refused > 0);
        assert_eq!(b.peers[&ai].info.state, PeerState::Paired);
        // Once the made-up PCs have been quiet a while, a real one fits.
        for p in b.peers.values_mut() {
            if p.info.id != ai {
                p.heard = 0;
            }
        }
        let mut id = [7u8; 16];
        id[0] = 1;
        b.handle(
            from,
            &packet(LinkId(id), Kind::HelloBack, &[3, b'n', b'e', b'w']),
        );
        assert!(b.peers.contains_key(&LinkId(id)));
    }

    /// Someone else can't rename a paired PC by saying hello with its id from
    /// another address.
    #[test]
    fn a_paired_pc_cant_be_renamed_from_elsewhere() {
        let (a, mut b) = pair();
        let ai = a.id();
        let before = b.peers[&ai].info.name.clone();
        let elsewhere: SocketAddr = "127.0.0.1:9".parse().unwrap();
        b.handle(
            elsewhere,
            &packet(ai, Kind::HelloBack, &[5, b'E', b'v', b'i', b'l', b'!']),
        );
        assert_eq!(b.peers[&ai].info.name, before);
        assert_eq!(
            b.peer_addr(ai),
            a.address().parse().ok().or(b.peer_addr(ai))
        );
    }

    /// A Link packet from a copy of another version is counted on its own,
    /// not as junk, so the test app can say what's wrong.
    #[test]
    fn packets_from_another_version_are_counted_apart() {
        let mut a = UdpLink::new("This PC", "127.0.0.1:0").unwrap();
        let from: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let mut old = packet(a.id(), Kind::Hello, &[0]);
        old[4] = VERSION - 1;
        old[6] ^= 0xff;
        a.handle(from, &old);
        assert_eq!(a.totals().other_version, 1);
        assert_eq!(a.totals().malformed, 0);
        a.last_version_answer = 0;
        a.handle(from, b"LLNK");
        a.handle(from, b"not a link packet at all");
        assert_eq!(a.totals().other_version, 1);
        assert_eq!(a.totals().malformed, 2);
    }

    /// A copy of another version is answered (a short hello of this
    /// version), so it can tell the person too; the answers are few and
    /// small, and a copy's own answer isn't answered.
    #[test]
    fn a_copy_of_another_version_is_told_too() {
        let mut a = UdpLink::new("This PC", "127.0.0.1:0").unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").unwrap();
        other
            .set_read_timeout(Some(std::time::Duration::from_millis(300)))
            .unwrap();
        let from = other.local_addr().unwrap();
        let mut hello = packet(
            LinkId([5; 16]),
            Kind::Hello,
            &[5, b'O', b'l', b'd', b'P', b'C'],
        );
        hello[4] = VERSION + 1;
        let mut buf = [0u8; 2048];
        a.handle(from, &hello);
        let (n, _) = other.recv_from(&mut buf).expect("an answer");
        assert!(n <= hello.len(), "the answer is no bigger than what came");
        assert_eq!(&buf[..4], MAGIC);
        assert_eq!(buf[4], VERSION);
        // A burst gets no more answers for a moment.
        for _ in 0..50 {
            a.handle(from, &hello);
        }
        assert!(
            other.recv_from(&mut buf).is_err(),
            "at most one answer per half second"
        );
        assert_eq!(a.totals().other_version, 51);
        // A copy's own answer (a HelloBack), and tiny packets, aren't answered.
        a.last_version_answer = 0;
        let mut back = packet(LinkId([5; 16]), Kind::HelloBack, &[0]);
        back[4] = VERSION + 1;
        a.handle(from, &back);
        a.handle(from, &[b'L', b'L', b'N', b'K', VERSION + 1, 1]);
        assert!(other.recv_from(&mut buf).is_err());
    }

    #[test]
    fn junk_packets_are_counted_and_ignored() {
        let (mut a, mut b) = pair();
        let raw = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut seed = 0x1234_5678u64;
        let mut junk = 0;
        for i in 0..3000usize {
            seed = fnv(&seed.to_le_bytes());
            let len = (seed as usize) % 1200;
            let mut data: Vec<u8> = (0..len)
                .map(|j| (fnv(&[(seed as u8), j as u8, i as u8]) & 0xff) as u8)
                .collect();
            // Half of them look like Link packets with a bad body.
            if i % 2 == 0 && data.len() > HEADER {
                data[..4].copy_from_slice(MAGIC);
                data[4] = VERSION;
                data[5] = 1 + (seed % 8) as u8;
            }
            raw.send_to(&data, b.address()).unwrap();
            junk += 1;
            if i % 200 == 0 {
                b.poll();
            }
        }
        contract::settle(&mut a, &mut b, |_, b| {
            b.totals().malformed + b.totals().refused > 0
        });
        assert!(junk > 0);
        // One poll stops after a moment (POLL_FOR), so on a slow PC some junk
        // is still waiting in front: read all of it first.
        for _ in 0..50 {
            b.poll();
        }
        // Still works afterwards.
        let got = send_and_play(&mut a, &mut b, 30);
        assert_eq!(got.len(), 30);
        assert!(
            got.iter()
                .all(|blk| blk.samples == demo_block(blk.seq, 0).samples)
        );
    }

    #[test]
    fn lost_blocks_become_counted_silence() {
        let (mut a, mut b) = pair();
        a.weather.drop_every = 10;
        let got = send_and_play(&mut a, &mut b, 100);
        let ai = a.id();
        let s = b.stats(ai);
        // Blocks 9, 19, ... 89 were dropped; 99 is the last, so it's not
        // known to be missing yet.
        assert_eq!(s.lost, 9, "{s:?}");
        // Every block is either played as sent or counted as lost. A lost
        // block in the middle of the sound is played as silence; one lost
        // while the buffer was refilling was already covered by the pause.
        let audible: Vec<u32> = got
            .iter()
            .filter(|b| b.samples.iter().any(|&x| x != 0))
            .map(|b| b.seq)
            .collect();
        let expected: Vec<u32> = (0..99).filter(|q| q % 10 != 9).collect();
        assert_eq!(audible, expected);
        for blk in &got {
            if blk.seq % 10 == 9 {
                assert!(
                    blk.samples.iter().all(|&x| x == 0),
                    "block {} should be silence",
                    blk.seq
                );
            } else {
                assert_eq!(blk.samples, demo_block(blk.seq, 0).samples);
            }
        }
        assert!(
            got.windows(2).all(|w| w[1].seq > w[0].seq),
            "blocks play in order"
        );
    }

    #[test]
    fn swapped_blocks_are_put_back_in_order() {
        let (mut a, mut b) = pair();
        a.weather.swap_pairs = true;
        let got = send_and_play(&mut a, &mut b, 40);
        let s = b.stats(a.id());
        assert_eq!(s.lost, 0, "{s:?}");
        assert_eq!(got.len(), 40);
        assert!(got.iter().enumerate().all(|(i, blk)| blk.seq == i as u32));
    }

    #[test]
    fn doubled_blocks_play_once() {
        let (mut a, mut b) = pair();
        a.weather.duplicate_every = 3;
        let got = send_and_play(&mut a, &mut b, 30);
        let s = b.stats(a.id());
        assert_eq!(got.len(), 30);
        assert_eq!(s.duplicates, 10);
        assert_eq!(s.received, 30);
    }

    #[test]
    fn late_blocks_are_dropped_not_played_twice() {
        let mut buf = Buffer::default();
        for seq in [0, 1, 2] {
            buf.push(demo_block(seq, 0));
        }
        assert_eq!(buf.play(0, 0).unwrap().seq, 0);
        assert_eq!(buf.play(0, 0).unwrap().seq, 1);
        buf.push(demo_block(0, 0));
        assert_eq!(buf.stats.late, 1);
        // It now holds back one block more, so it waits one turn first.
        assert!(buf.play(0, 0).is_none());
        assert_eq!(buf.play(0, 0).unwrap().seq, 2);
        assert!(buf.play(0, 0).is_none());
        assert_eq!(buf.stats.underruns, 1);
        // The late block made it hold back one more block (3 now).
        assert_eq!(buf.target, TARGET_DEPTH + 1);
        // A new stream (counting from 0 again much later) starts cleanly.
        for seq in [5000, 5001, 5002] {
            buf.push(demo_block(seq, 0));
        }
        assert_eq!(buf.play(0, 0).unwrap().seq, 5000);
        for seq in [0, 1, 2] {
            buf.push(demo_block(seq, 0));
        }
        assert_eq!(
            buf.play(0, 0).unwrap().seq,
            0,
            "restarted stream plays from its start"
        );
    }

    #[test]
    fn buffer_grows_on_an_uneven_connection_and_shrinks_when_calm() {
        let mut buf = Buffer::default();
        assert_eq!(buf.stats.buffer_ms, 10.0);
        // Sound played at its real speed, with the sender pausing every 50
        // blocks for 30 ms (an uneven connection).
        let mut now = 0u64;
        let mut seq = 0u32;
        for round in 0..6 {
            for _ in 0..50 {
                buf.push(demo_block(seq, now));
                seq += 1;
                let _ = buf.play(now, 0);
                now += BLOCK_US;
            }
            for _ in 0..6 {
                let _ = buf.play(now, 0);
                now += BLOCK_US;
            }
            if round == 0 {
                assert!(buf.stats.underruns >= 1);
            }
        }
        assert!(buf.target > TARGET_DEPTH, "held back {} blocks", buf.target);
        assert!(buf.stats.buffer_ms > 10.0);
        let grown = buf.target;
        assert!(grown <= MAX_TARGET);
        // Then a long smooth stretch: it shrinks again.
        let mut out = 0;
        for _ in 0..(CALM_BLOCKS_MAX as usize * 2) {
            buf.push(demo_block(seq, now));
            seq += 1;
            if buf.play(now, 0).is_some() {
                out += 1;
            }
            now += BLOCK_US;
        }
        assert!(buf.target < grown, "still {} blocks", buf.target);
        assert!(out > CALM_BLOCKS as usize * 2);
    }

    /// Wi-Fi at home: blocks take about 3 ms, but once a minute the
    /// connection stalls for 60 ms and the held-up blocks then arrive together.
    /// After the first stall, the next ones shouldn't make the sound pause.
    fn wifi_run(minutes: u64) -> Buffer {
        let mut buf = Buffer::default();
        let mut waiting: Vec<(u64, Block)> = Vec::new();
        let blocks = minutes * 60 * 200;
        let mut now = 0u64;
        for seq in 0..blocks as u32 {
            let sent = now;
            let second = (sent / 1_000_000) % 60;
            let in_stall = second == 30 && (sent % 1_000_000) < 60_000;
            let arrive = if in_stall {
                // Held until the stall ends.
                sent - (sent % 1_000_000) + 60_000 + 3_000
            } else {
                sent + 3_000
            };
            waiting.push((arrive, demo_block(seq, sent)));
            waiting.sort_by_key(|(t, _)| *t);
            while waiting.first().is_some_and(|(t, _)| *t <= now) {
                let (t, b) = waiting.remove(0);
                buf.push_at(b, Some((t, 0)));
            }
            let _ = buf.play(now, 0);
            now += BLOCK_US;
        }
        buf
    }

    #[test]
    fn wifi_stalls_now_and_then_pause_the_sound_once_at_most() {
        let buf = wifi_run(5);
        assert!(
            buf.stats.underruns <= 1,
            "paused {} times",
            buf.stats.underruns
        );
        assert_eq!(buf.stats.lost, 0);
        // And the wait stays reasonable.
        assert!(
            buf.stats.delay_ms_avg < 120.0,
            "delay {}",
            buf.stats.delay_ms_avg
        );
    }

    /// Sound over a network, asked for the way the programs do it (every
    /// millisecond, as much as is due) and played by a device that takes
    /// 1024 samples at a time and keeps 40 ms at most, as ours do. `arrive`
    /// says when a block sent at a time gets here (None: never), and
    /// `slow` how much slower the sender's clock runs, in millionths. Gives
    /// the buffer and, per second, the samples that were missing or thrown
    /// away.
    fn played_for_real(
        seconds: u64,
        slow: i64,
        arrive: impl Fn(u64) -> Option<u64>,
    ) -> (Buffer, Vec<u64>) {
        const BLOCK: u64 = 240;
        const PIECE: u64 = 1024;
        let mut buf = Buffer::default();
        let mut waiting: Vec<(u64, Block)> = Vec::new();
        let (mut seq, mut store, mut pieces) = (0u32, 0u64, 0u64);
        let mut wrong = vec![0u64; seconds as usize];
        for ms in 0..seconds * 1000 {
            let now = 1_000_000 + ms * 1000;
            loop {
                let made = 1_000_000
                    + (seq as i64 * (BLOCK_US as i64 * 1_000_000 + BLOCK_US as i64 * slow)
                        / 1_000_000) as u64;
                if made > now {
                    break;
                }
                if let Some(at) = arrive(made) {
                    waiting.push((at, demo_block(seq, made)));
                }
                seq += 1;
            }
            waiting.sort_by_key(|(t, _)| *t);
            while waiting.first().is_some_and(|(t, _)| *t <= now) {
                let (_, b) = waiting.remove(0);
                buf.push_at(b, Some((now, 0)));
            }
            while buf.play_due(now, 0).is_some() {
                store += BLOCK;
            }
            while ms * 48 >= pieces * PIECE {
                pieces += 1;
                let most = PIECE + 1920;
                if store > most {
                    wrong[(ms / 1000) as usize] += store - most;
                    store = most;
                }
                let got = store.min(PIECE);
                store -= got;
                wrong[(ms / 1000) as usize] += PIECE - got;
            }
        }
        (buf, wrong)
    }

    #[test]
    fn a_hiccup_doesnt_leave_chopped_sound_or_a_long_wait_behind() {
        // After 10 s everything is held up for 120 ms, once.
        let hiccup = |t: u64| {
            Some(if (11_000_000..11_120_000).contains(&t) {
                11_123_000
            } else {
                t + 3_000
            })
        };
        let (buf, wrong) = played_for_real(1200, 0, hiccup);
        assert_eq!(wrong[2..10].iter().sum::<u64>(), 0, "smooth before");
        assert!(
            wrong[10..13].iter().sum::<u64>() > 0,
            "a pause while nothing came"
        );
        // It works off the wait it built up with a single short skip now and
        // then, and is never chopped again and again.
        let after = &wrong[15..];
        assert!(after.iter().all(|w| *w <= 1024), "{:?}", after.iter().max());
        assert!(
            after.iter().filter(|w| **w > 0).count() <= 45,
            "{} seconds",
            after.iter().filter(|w| **w > 0).count()
        );
        assert!(
            buf.target <= TARGET_DEPTH + 1,
            "still holding back {} blocks",
            buf.target
        );
        assert!(
            buf.blocks.len() <= buf.target + 2,
            "{} waiting",
            buf.blocks.len()
        );
    }

    /// A dropout of half a second, and then a good connection again: the
    /// long wait it brought is gone within seconds, not half an hour later.
    #[test]
    fn a_long_wait_comes_down_soon_when_the_network_is_good_again() {
        // Bad for a minute: a stall of 180 ms every five seconds, then good.
        let bad = |t: u64| {
            let (at, in_it) = (t / 5_000_000 * 5_000_000, t % 5_000_000 < 180_000);
            Some(if t < 60_000_000 && in_it {
                at + 183_000
            } else {
                t + 3_000
            })
        };
        let (buf, wrong) = played_for_real(59, 0, bad);
        assert!(buf.target > 30, "{}", buf.target);
        assert_eq!(wrong[30..].iter().sum::<u64>(), 0, "waited for by now");
        let (buf, _) = played_for_real(240, 0, bad);
        assert!(buf.target <= 21, "after two minutes: {}", buf.target);
        let (buf, _) = played_for_real(420, 0, bad);
        assert!(buf.target <= 3, "{}", buf.target);
        assert!(buf.stats.delay_ms_avg < 40.0, "{}", buf.stats.delay_ms_avg);
        // One single dropout never makes it wait long.
        let once = |t: u64| {
            Some(if (10_000_000..10_400_000).contains(&t) {
                10_403_000
            } else {
                t + 3_000
            })
        };
        let (buf, _) = played_for_real(90, 0, once);
        assert!(buf.target <= 14, "{}", buf.target);
        assert!(buf.stats.delay_ms_avg < 90.0, "{}", buf.stats.delay_ms_avg);
    }

    #[test]
    fn an_uneven_network_is_evened_out_before_it_reaches_the_speakers() {
        // Everything comes in bundles, one every 80 ms.
        let (_, wrong) = played_for_real(120, 0, |t| Some(t.div_ceil(80_000) * 80_000));
        assert_eq!(wrong[10..].iter().sum::<u64>(), 0, "{wrong:?}");
    }

    #[test]
    fn a_sender_with_a_slow_or_fast_clock_never_runs_dry_or_piles_up() {
        for slow in [100, -100] {
            let (buf, wrong) =
                played_for_real(1800, slow, |t| Some(t + 2_000 + (t / 5_000 % 3) * 1_000));
            assert_eq!(buf.stats.underruns, 0, "{slow}: {:?}", buf.stats);
            assert_eq!(buf.target, TARGET_DEPTH, "{slow}");
            // 100 millionths are 180 ms in half an hour: that much has to
            // be left out or filled in, and little more.
            let all = wrong.iter().sum::<u64>();
            assert!(all <= 2 * 180 * 48, "{slow}: {all} samples");
        }
    }

    #[test]
    fn a_new_session_forgets_what_the_old_connection_was_like() {
        let (mut buf, _) = played_for_real(30, 0, |t| Some(t.div_ceil(80_000) * 80_000));
        assert!(buf.target > 10, "{}", buf.target);
        buf.fresh();
        assert_eq!(buf.target, TARGET_DEPTH);
        assert_eq!(buf.jitter.blocks_needed(), TARGET_DEPTH);
        assert_eq!(buf.stats.buffer_ms, 10.0);
    }

    #[test]
    fn stopping_and_starting_the_sound_doesnt_make_the_wait_longer() {
        // Sound for 9 s, none for 3 s, over and over.
        let (buf, _) = played_for_real(120, 0, |t| (t / 1_000_000 % 12 < 9).then_some(t + 3_000));
        assert!(buf.target <= TARGET_DEPTH + 2, "{}", buf.target);
    }

    /// Catching up leaves out a block, and nobody hears an edge: a pure tone
    /// never moves more between two samples than the tone itself does.
    #[test]
    fn a_left_out_block_has_no_edge() {
        let tone = |i: u32| (f64::from(i) * 440.0 * std::f64::consts::TAU / 48_000.0).sin();
        let mut buf = Buffer::default();
        for seq in 0..40u32 {
            let mut b = demo_block(seq, u64::from(seq) * BLOCK_US);
            for (i, s) in b.samples.iter_mut().enumerate() {
                *s = (tone(seq * 240 + i as u32 / 2) * 20_000.0).round() as i16;
            }
            buf.push(b);
        }
        let mut left = Vec::new();
        while let Some(b) = buf.play(40 * BLOCK_US, 0) {
            left.extend(b.samples.iter().step_by(2).map(|s| i32::from(*s)));
        }
        assert!(buf.stats.trimmed > 0, "{:?}", buf.stats);
        let most = left.windows(2).map(|w| (w[1] - w[0]).abs()).max().unwrap();
        // The tone's own steepest step is 1,152; blending adds a little.
        assert!(most < 1_400, "a step of {most}");
    }

    #[test]
    fn piled_up_sound_is_trimmed_and_counted() {
        let mut buf = Buffer::default();
        for seq in 0..40 {
            buf.push(demo_block(seq, 0));
        }
        let mut played = Vec::new();
        while let Some(b) = buf.play(0, 0) {
            played.push(b.seq);
        }
        assert!(buf.stats.trimmed > 0);
        assert_eq!(played.len() as u64 + buf.stats.trimmed, 40);
        assert!(played.windows(2).all(|w| w[0] < w[1]), "still in order");
        assert_eq!(buf.stats.lost, 0, "trimmed blocks aren't counted as lost");
    }

    #[test]
    fn extra_sound_from_a_slow_start_is_worked_off() {
        // Ten blocks piled up before playing began (the PC was busy), then
        // sound arrives and plays at the same steady speed.
        let mut buf = Buffer::default();
        let mut seq = 0u32;
        while seq < 10 {
            buf.push(demo_block(seq, 0));
            seq += 1;
        }
        let mut now = 0;
        for _ in 0..3000 {
            buf.push(demo_block(seq, now));
            seq += 1;
            buf.play(now, 0).unwrap();
            now += BLOCK_US;
        }
        assert!(
            buf.blocks.len() <= buf.target + 1,
            "still {} waiting",
            buf.blocks.len()
        );
        assert!(buf.stats.trimmed >= 7, "{:?}", buf.stats);
        assert_eq!(buf.stats.lost, 0);
        assert_eq!(buf.stats.underruns, 0);
    }

    #[test]
    fn delay_uses_the_measured_clock_difference() {
        let mut buf = Buffer::default();
        // The sender's clock is 3 s ahead; its blocks were made 20 ms ago.
        let ahead = 3_000_000i64;
        let now = 50_000_000u64;
        for seq in 0..2 {
            buf.push(demo_block(seq, (now as i64 - 20_000 + ahead) as u64));
        }
        buf.play(now, ahead).unwrap();
        assert!(
            (buf.stats.delay_ms_avg - 20.0).abs() < 0.01,
            "{}",
            buf.stats.delay_ms_avg
        );
    }

    #[test]
    fn two_pcs_with_different_clocks_measure_the_real_delay() {
        // b's clock runs 5 seconds ahead of a's.
        let (mut a, mut b) = pair_skewed(5_000_000);
        let (ai, bi) = (a.id(), b.id());
        // Let them measure round trips for a moment.
        for _ in 0..80 {
            a.poll();
            b.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
            if b.clock_offset_us(ai).is_some() && a.clock_offset_us(bi).is_some() {
                break;
            }
        }
        let off = b.clock_offset_us(ai).expect("measured");
        assert!((off + 5_000_000).abs() < 20_000, "offset {off}");
        let back = a.clock_offset_us(bi).expect("measured");
        assert!((back - 5_000_000).abs() < 20_000, "offset {back}");
        // Sound sent with a's clock is timed correctly on b.
        let start = std::time::Instant::now();
        for seq in 0..60u32 {
            let due = std::time::Duration::from_micros(seq as u64 * BLOCK_US);
            if let Some(w) = due.checked_sub(start.elapsed()) {
                std::thread::sleep(w);
            }
            a.send(bi, &demo_block(seq, a.clock())).unwrap();
            b.poll();
            a.poll();
            let now = b.clock();
            let _ = b.play(ai, now);
        }
        let s = b.stats(ai);
        assert!(
            s.delay_ms_avg < 100.0,
            "delay {} ms looks like the clock gap leaked in",
            s.delay_ms_avg
        );
        assert!(s.round_trip_ms > 0.0 && s.round_trip_ms < 50.0, "{s:?}");
        // b reports back what it hears, so a can show it too.
        for _ in 0..300 {
            a.poll();
            b.poll();
            if a.remote_stats(bi).is_some_and(|r| r.received >= 55) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let r = a.remote_stats(bi).expect("report arrived");
        assert!(r.received >= 55, "{r:?}");
        assert_eq!(r.lost, 0);
    }

    #[test]
    fn reports_survive_the_trip() {
        let s = LinkStats {
            received: 1,
            played: 2,
            lost: 3,
            late: 4,
            duplicates: 5,
            underruns: 6,
            trimmed: 7,
            delay_ms_avg: 12.5,
            delay_ms_max: 80.25,
            round_trip_ms: 33.0,
            buffer_ms: 40.0,
            ..LinkStats::default()
        };
        assert_eq!(parse_report(&report_body(&s)), Some(s));
        assert_eq!(parse_report(&[0; 7]), None);
    }

    #[test]
    fn real_time_sound_stays_quick_and_whole() {
        // One second of sound sent at its real speed, as the app does.
        let (mut a, mut b) = pair();
        let (ai, bi) = (a.id(), b.id());
        let start = std::time::Instant::now();
        let mut played = 0;
        for seq in 0..200u32 {
            let due = std::time::Duration::from_micros(seq as u64 * BLOCK_US);
            if let Some(wait) = due.checked_sub(start.elapsed()) {
                std::thread::sleep(wait);
            }
            a.send(bi, &demo_block(seq, now_us())).unwrap();
            b.poll();
            if let Some(blk) = b.play(ai, now_us()) {
                assert_eq!(blk.samples, demo_block(blk.seq, 0).samples);
                played += 1;
            }
        }
        let s = b.stats(ai);
        assert_eq!(s.lost, 0, "{s:?}");
        assert!(played >= 195, "played {played}");
        // On one PC the trip itself is tiny; the 10 ms buffer is most of it.
        assert!(s.delay_ms_avg < 25.0, "average delay {} ms", s.delay_ms_avg);
    }

    #[test]
    fn a_new_pairing_replaces_the_old_one() {
        let (mut a, mut b) = pair();
        let (ai, bi) = (a.id(), b.id());
        let code = b.start_pairing(ai).unwrap();
        assert!(matches!(
            b.peer(ai).unwrap().state,
            PeerState::ShowingCode { .. }
        ));
        assert!(contract::settle(&mut a, &mut b, |a, _| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::WaitingForCode));
        // The old pairing keeps working until the new code is proven, so an
        // ask (real or faked) doesn't cut the sound off.
        assert_eq!(
            send_and_play(&mut a, &mut b, 20).len(),
            20,
            "sound still flows while pairing again"
        );
        assert_eq!(b.send(ai, &demo_block(0, now_us())), Ok(()));
        a.enter_code(bi, &code).unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, b| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::Paired
            && b.peer(ai).unwrap().state == PeerState::Paired));
    }

    #[test]
    fn names_are_cleaned_up() {
        let mut a = UdpLink::new("Bad\u{7}name\nwith control characters", "127.0.0.1:0").unwrap();
        let mut b = UdpLink::new(&"x".repeat(300), "127.0.0.1:0").unwrap();
        contract::find_each_other(&mut a, &mut b);
        assert_eq!(
            b.peer(a.id()).unwrap().name,
            "Badnamewith control characters"
        );
        assert_eq!(a.peer(b.id()).unwrap().name.len(), 60);
    }

    /// A name sent by another PC loses direction overrides and other
    /// invisible characters, so it can't show reversed or hidden.
    #[test]
    fn names_from_other_pcs_lose_invisible_characters() {
        let mut a = UdpLink::new("This PC", "127.0.0.1:0").unwrap();
        let them = LinkId([9; 16]);
        let raw = "\u{202E}CP gnimaertS\u{200B}\u{2066}";
        let body = [&[raw.len() as u8][..], raw.as_bytes()].concat();
        a.handle(
            "127.0.0.1:9".parse().unwrap(),
            &packet(them, Kind::Hello, &body),
        );
        assert_eq!(a.peer(them).unwrap().name, "CP gnimaertS");
    }

    /// Throw away whatever has arrived for `l`, as if it went missing.
    fn lose_incoming(l: &UdpLink) {
        std::thread::sleep(std::time::Duration::from_millis(30));
        let mut buf = [0u8; 2048];
        while l.sock.recv_from(&mut buf).is_ok() {}
    }

    fn found_pair() -> (UdpLink, UdpLink) {
        let mut a = UdpLink::new("This PC", "127.0.0.1:0").unwrap();
        let mut b = UdpLink::new("Streaming PC", "127.0.0.1:0").unwrap();
        contract::find_each_other(&mut a, &mut b);
        (a, b)
    }

    /// The answer to the right code goes missing: the typing side sends its
    /// proof again and the other side answers again, so both end up paired.
    #[test]
    fn a_lost_pairing_answer_is_recovered() {
        let (mut a, mut b) = found_pair();
        let (ai, bi) = (a.id(), b.id());
        let code = b.start_pairing(ai).unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, _| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::WaitingForCode));
        a.enter_code(bi, &code).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        b.poll();
        assert!(
            b.peers[&ai]
                .show
                .as_ref()
                .is_some_and(|s| s.answered.is_some()),
            "b answered the right code"
        );
        lose_incoming(&a);
        assert_eq!(a.peer(bi).unwrap().state, PeerState::WaitingForCode);
        a.clock_skew_us += 1_100_000;
        assert!(contract::settle(&mut a, &mut b, |a, _| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::Paired));
        assert_eq!(b.peer(ai).unwrap().state, PeerState::Paired);
        assert_eq!(
            send_and_play(&mut a, &mut b, 50).len(),
            50,
            "sound flows after the recovery"
        );
    }

    /// The ask to pair goes missing: it's sent again, and a repeat doesn't
    /// start a second pairing on the other side.
    #[test]
    fn a_lost_pairing_ask_is_sent_again() {
        let (mut a, mut b) = found_pair();
        let (ai, bi) = (a.id(), b.id());
        let code = b.start_pairing(ai).unwrap();
        lose_incoming(&a);
        a.poll();
        assert_eq!(a.peer(bi).unwrap().state, PeerState::Found);
        b.clock_skew_us += 1_100_000;
        b.poll();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let ev = a.poll();
        assert_eq!(ev, vec![LinkEvent::PairingAsked(bi)]);
        b.clock_skew_us += 1_100_000;
        b.poll();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(a.poll().is_empty(), "the repeated ask is ignored");
        a.enter_code(bi, &code).unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, b| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::Paired
            && b.peer(ai).unwrap().state == PeerState::Paired));
    }

    /// The "no" to a wrong code went missing: it's said again until it's
    /// heard, and the person is told once.
    #[test]
    fn a_lost_no_is_said_again() {
        let (mut a, mut b) = found_pair();
        let (ai, bi) = (a.id(), b.id());
        let code = asked(&mut a, &mut b);
        a.poll();
        a.enter_code(bi, not(&code)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert_eq!(b.poll(), vec![LinkEvent::PairingFailed(ai)]);
        lose_incoming(&a);
        let mut seen = Vec::new();
        for _ in 0..4 {
            a.clock_skew_us += 1_100_000;
            seen.extend(a.poll());
            std::thread::sleep(std::time::Duration::from_millis(30));
            seen.extend(b.poll());
        }
        assert_eq!(seen, vec![LinkEvent::PairingFailed(bi)]);
    }

    /// Both PCs ask to pair at the same moment: one keeps its code, the
    /// other types it, and pairing still works.
    #[test]
    fn both_asking_at_once_still_pairs() {
        let (mut a, mut b) = found_pair();
        let (ai, bi) = (a.id(), b.id());
        let ca = a.start_pairing(bi).unwrap();
        let cb = b.start_pairing(ai).unwrap();
        contract::pump(&mut a, &mut b, 50);
        let (shower, code) = if ai < bi { (ai, ca) } else { (bi, cb) };
        if shower == ai {
            assert!(matches!(
                a.peer(bi).unwrap().state,
                PeerState::ShowingCode { .. }
            ));
            assert_eq!(b.peer(ai).unwrap().state, PeerState::WaitingForCode);
            b.enter_code(ai, &code).unwrap();
        } else {
            assert!(matches!(
                b.peer(ai).unwrap().state,
                PeerState::ShowingCode { .. }
            ));
            assert_eq!(a.peer(bi).unwrap().state, PeerState::WaitingForCode);
            a.enter_code(bi, &code).unwrap();
        }
        assert!(contract::settle(&mut a, &mut b, |a, b| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::Paired
            && b.peer(ai).unwrap().state == PeerState::Paired));
    }

    /// Strangers can't fill the list with pairing asks, and asks that are
    /// never finished run out.
    #[test]
    fn pairing_asks_are_capped_and_run_out() {
        let mut b = UdpLink::new("Owner", "127.0.0.1:0").unwrap();
        let bi = b.id();
        let mut strangers: Vec<UdpLink> = (0..8)
            .map(|_| UdpLink::new("x", "127.0.0.1:0").unwrap())
            .collect();
        for s in &mut strangers {
            contract::find_each_other(s, &mut b);
            s.start_pairing(bi).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
        b.poll();
        let waiting = b
            .peers
            .values()
            .filter(|p| p.info.state == PeerState::WaitingForCode)
            .count();
        assert_eq!(waiting, MAX_PENDING);
        assert!(b.totals().refused >= 4);
        // Five minutes later the unfinished asks have run out.
        b.clock_skew_us += (PAIR_TIMEOUT_US + 1_000_000) as i64;
        b.poll();
        assert!(b.peers.values().all(|p| p.info.state == PeerState::Found));
        // So a real PC can ask now.
        let mut a = UdpLink::new("Friend", "127.0.0.1:0").unwrap();
        a.clock_skew_us = b.clock_skew_us;
        contract::find_each_other(&mut a, &mut b);
        a.start_pairing(bi).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(b.poll().contains(&LinkEvent::PairingAsked(a.id())));
    }

    /// A made-up PC, driven packet by packet: it says it's `name` and does
    /// whatever a test wants, with a lock that guesses `code`.
    struct Fake {
        id: LinkId,
        raw: UdpSocket,
        lock: PretendLock,
    }

    impl Fake {
        fn new(b: &mut UdpLink, name: &str) -> Fake {
            let key = secret_key();
            let raw = UdpSocket::bind("127.0.0.1:0").unwrap();
            raw.set_nonblocking(true).unwrap();
            let f = Fake {
                id: LinkId::from_key(&key),
                raw,
                lock: PretendLock::with_key(key),
            };
            let hello = [&[name.len() as u8], name.as_bytes()].concat();
            f.say(b, Kind::Hello, &hello);
            b.poll();
            f
        }
        fn say(&self, b: &mut UdpLink, kind: Kind, body: &[u8]) {
            b.handle(self.raw.local_addr().unwrap(), &packet(self.id, kind, body));
        }
        fn first(&self, b: &UdpLink, code: &str) -> Vec<u8> {
            self.lock.pair_as_shower(code, self.id, b.id()).unwrap().1
        }
        fn ask(&self, b: &mut UdpLink, ask: [u8; 8], round: u8, code: &str) {
            let body = [&ask[..], &[round], &self.first(b, code)].concat();
            self.say(b, Kind::PairAsk, &body);
        }
        /// How many packets of this kind came since the last look.
        fn heard(&self, kind: Kind) -> usize {
            std::thread::sleep(std::time::Duration::from_millis(30));
            let mut buf = [0u8; 2000];
            let mut n = 0;
            while let Ok((len, _)) = self.raw.recv_from(&mut buf) {
                n += matches!(parse(&buf[..len]), Some((_, k, _)) if k == kind) as usize;
            }
            n
        }
    }

    fn secret_key() -> [u8; KEY_LEN] {
        let mut k = [0u8; KEY_LEN];
        for c in k.chunks_mut(8) {
            c.copy_from_slice(&random_bytes::<8>());
        }
        k
    }

    /// A PC that only says it's the one showing the code gets one guess for
    /// a code typed here, whatever it answers.
    #[test]
    fn a_false_pc_gets_one_guess_from_a_typed_code() {
        for reason in [1u8, 2, 3, 200] {
            let mut b = UdpLink::new("Owner", "127.0.0.1:0").unwrap();
            let f = Fake::new(&mut b, "Stream PC");
            let ask = [7u8; 8];
            f.ask(&mut b, ask, 0, "000000");
            assert_eq!(b.poll(), vec![LinkEvent::PairingAsked(f.id)]);
            b.enter_code(f.id, "314159").unwrap();
            for n in 1..=50u8 {
                let first = f.first(&b, &format!("{n:06}"));
                f.say(
                    &mut b,
                    Kind::PairNo,
                    &[&ask[..], &[reason, n], &first].concat(),
                );
                // The same ask with another guess in it, too.
                f.ask(&mut b, ask, n, &format!("{n:06}"));
            }
            assert_eq!(f.heard(Kind::PairProof), 1, "reason {reason}");
            assert_eq!(b.poll(), vec![LinkEvent::PairingFailed(f.id)]);
            // It asks anew, and so does a second false PC: the code that
            // was typed isn't sent to either.
            let g = Fake::new(&mut b, "Stream PC");
            for (x, ask) in [(&f, [8u8; 8]), (&g, [9u8; 8])] {
                x.ask(&mut b, ask, 0, "271828");
                assert_eq!(b.enter_code(x.id, "314159"), Err(LinkError::CodeUsed));
                assert_eq!(x.heard(Kind::PairProof), 0);
            }
            assert!(b.pairings().is_empty());
        }
    }

    /// The other way round: a false PC that types guesses at a code shown
    /// here gets one, and the real PC then needs a new code.
    #[test]
    fn a_false_pc_gets_one_guess_at_a_shown_code() {
        let mut b = UdpLink::new("Owner", "127.0.0.1:0").unwrap();
        let bi = b.id();
        let f = Fake::new(&mut b, "Stream PC");
        let code = b.start_pairing(f.id).unwrap();
        let s = b.peers[&f.id].show.as_ref().unwrap();
        let (ask, first) = (s.ask, s.first.clone());
        let guess = |b: &mut UdpLink, code: &str| {
            let proof = f.lock.pair_as_typer(code, f.id, bi, &first).unwrap().1;
            f.say(b, Kind::PairProof, &[&ask[..], &[0], &proof].concat());
        };
        guess(&mut b, not(&code));
        assert_eq!(b.poll(), vec![LinkEvent::PairingFailed(f.id)]);
        assert_eq!(b.peer(f.id).unwrap().state, PeerState::Found);
        f.heard(Kind::PairNo);
        // Even the right one is no use now, and it isn't told apart.
        guess(&mut b, &code);
        assert_eq!((f.heard(Kind::PairOk), b.poll()), (0, vec![]));
        assert!(b.pairings().is_empty());
        // Junk uses the code up as well, so it can't be a way to try more.
        b.start_pairing(f.id).unwrap();
        let ask = b.peers[&f.id].show.as_ref().unwrap().ask;
        f.say(&mut b, Kind::PairProof, &[&ask[..], &[0, 1, 2, 3]].concat());
        assert_eq!(b.poll(), vec![LinkEvent::PairingFailed(f.id)]);
    }

    /// A false PC that gets in between two real ones, on both sides at once
    /// and answering first, pairs with neither.
    #[test]
    fn a_false_pc_on_both_sides_at_once_gets_nowhere() {
        let (mut a, mut b) = found_pair();
        let (ai, bi) = (a.id(), b.id());
        // It asks a in b's name before b does.
        let f = Fake::new(&mut a, "Streaming PC");
        f.ask(&mut a, [7; 8], 0, "000000");
        a.poll();
        // Now b shows its code for a. The person types it into the question
        // that came first.
        let code = b.start_pairing(ai).unwrap();
        a.enter_code(f.id, &code).unwrap();
        // It also tries b, with a's id: b only listens to a's address, and
        // from there one wrong proof ends it.
        let ask = b.peers[&ai].show.as_ref().unwrap().ask;
        let first = b.peers[&ai].show.as_ref().unwrap().first.clone();
        let proof = f.lock.pair_as_typer(not(&code), ai, bi, &first).unwrap().1;
        let body = [&ask[..], &[0], &proof].concat();
        let elsewhere = f.raw.local_addr().unwrap();
        b.handle(elsewhere, &packet(ai, Kind::PairProof, &body));
        assert!(matches!(
            b.peer(ai).unwrap().state,
            PeerState::ShowingCode { .. }
        ));
        let from = b.peer_addr(ai).unwrap();
        b.handle(from, &packet(ai, Kind::PairProof, &body));
        assert_eq!(b.peer(ai).unwrap().state, PeerState::Found);
        // Told "no, again", a doesn't send the code a second time.
        let no = [&[7u8; 8][..], &[3, 1], &f.first(&a, "111111")].concat();
        f.say(&mut a, Kind::PairNo, &no);
        assert_eq!(f.heard(Kind::PairProof), 1);
        a.poll();
        assert!(a.peer(bi).unwrap().state != PeerState::Paired);
        assert_eq!(a.enter_code(bi, &code), Err(LinkError::NoPairingStarted));
        assert!(a.pairings().is_empty() && b.pairings().is_empty());
        // The two real ones pair with a new code, and only a new one.
        let next = asked(&mut a, &mut b);
        assert_eq!(a.enter_code(bi, &code), Err(LinkError::CodeUsed));
        a.enter_code(bi, &next).unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, b| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::Paired
            && b.peer(ai).unwrap().state == PeerState::Paired));
        assert_eq!(a.pairings().len(), 1);
    }

    /// A false PC that keeps quiet after a code was typed for it, and asks
    /// anew instead: the person hears that the code failed.
    #[test]
    fn a_new_ask_after_a_typed_code_is_a_failed_try() {
        let mut b = UdpLink::new("Owner", "127.0.0.1:0").unwrap();
        let f = Fake::new(&mut b, "Stream PC");
        f.ask(&mut b, [7; 8], 0, "000000");
        b.poll();
        b.enter_code(f.id, "314159").unwrap();
        f.ask(&mut b, [8; 8], 0, "000001");
        assert_eq!(b.poll(), vec![LinkEvent::PairingFailed(f.id)]);
        f.ask(&mut b, [7; 8], 0, "000000");
        assert_eq!(b.poll(), vec![], "the old one is over");
        f.ask(&mut b, [8; 8], 0, "000001");
        assert_eq!(b.poll(), vec![LinkEvent::PairingAsked(f.id)]);
    }

    /// Junk answers cost at most a few key exchanges a second.
    #[test]
    fn a_flood_of_junk_answers_is_mostly_ignored() {
        let mut b = UdpLink::new("Owner", "127.0.0.1:0").unwrap();
        let f = Fake::new(&mut b, "Stream PC");
        f.ask(&mut b, [7; 8], 0, "000000");
        b.enter_code(f.id, "314159").unwrap();
        let before = b.totals().malformed;
        for _ in 0..1000 {
            f.say(&mut b, Kind::PairOk, &[7; 60]);
        }
        let read = b.totals().malformed - before;
        assert!(
            (1..=2 * MAX_STARTS_PER_SEC as u64).contains(&read),
            "{read}"
        );
    }

    /// Pairing stopped on the PC with the code before it was typed: the
    /// other one hears so at once, not after five minutes.
    #[test]
    fn a_code_typed_after_the_other_pc_stopped_is_turned_down() {
        let (mut a, mut b) = found_pair();
        let (ai, bi) = (a.id(), b.id());
        let code = asked(&mut a, &mut b);
        a.poll();
        b.forget(ai).unwrap();
        a.enter_code(bi, &code).unwrap();
        assert_eq!(
            contract::pump(&mut a, &mut b, 100),
            vec![LinkEvent::PairingFailed(bi)]
        );
    }

    /// "Not now" to a PC that's paired already ends the ask and leaves the
    /// old pairing.
    #[test]
    fn turning_down_a_paired_pc_keeps_it_paired() {
        let (mut a, mut b) = ready_pair();
        let (ai, bi) = (a.id(), b.id());
        b.start_pairing(ai).unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, _| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::WaitingForCode));
        a.turn_down(bi);
        assert!(!a.peers[&bi].pending() && a.peers[&bi].key.is_some());
        assert_eq!(a.peer(bi).unwrap().state, PeerState::Paired);
        b.turn_down(ai);
        assert_eq!(send_and_play(&mut a, &mut b, 20).len(), 20);
    }

    /// With a copy from before, which lets a code be tried again: the right
    /// code pairs, and a wrong one ends it on this side.
    #[test]
    fn an_older_copy_cant_make_this_one_try_again() {
        let mut b = UdpLink::new("Owner", "127.0.0.1:0").unwrap();
        let old = Fake::new(&mut b, "Old copy");
        let ask = [7u8; 8];
        old.ask(&mut b, ask, 0, "271828");
        b.poll();
        b.enter_code(old.id, "314159").unwrap();
        // "Wrong code, here's a new start": what three tries looked like.
        let first = old.first(&b, "271828");
        old.say(&mut b, Kind::PairNo, &[&ask[..], &[1, 1], &first].concat());
        assert_eq!(b.poll(), vec![LinkEvent::PairingFailed(old.id)]);
        // It keeps showing its code and asking: not a new question.
        old.ask(&mut b, ask, 1, "271828");
        assert_eq!(b.poll(), vec![]);
        assert_eq!(
            b.enter_code(old.id, "271828"),
            Err(LinkError::NoPairingStarted)
        );
    }

    /// While pairing, someone else can't rename the other PC or move it to
    /// their own address with a hello.
    #[test]
    fn a_pairing_pc_cant_be_moved_or_renamed_from_elsewhere() {
        let (mut a, mut b) = found_pair();
        let (ai, bi) = (a.id(), b.id());
        let code = b.start_pairing(ai).unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, _| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::WaitingForCode));
        let elsewhere: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let before = b.peer_addr(ai);
        b.handle(
            elsewhere,
            &packet(ai, Kind::HelloBack, &[5, b'E', b'v', b'i', b'l', b'!']),
        );
        assert_eq!(b.peer_addr(ai), before);
        assert_ne!(b.peer(ai).unwrap().name, "Evil!");
        a.enter_code(bi, &code).unwrap();
        assert!(contract::settle(&mut a, &mut b, |a, b| a
            .peer(bi)
            .unwrap()
            .state
            == PeerState::Paired
            && b.peer(ai).unwrap().state == PeerState::Paired));
    }

    /// When far too much sound piles up, the dropped blocks are counted
    /// once (as late), not again as lost, and no silence is played for them.
    #[test]
    fn overflow_counts_each_block_once() {
        let mut buf = Buffer::default();
        for seq in 0..3 {
            buf.push(demo_block(seq, 0));
        }
        assert!(buf.play(0, 0).is_some());
        for seq in 3..302 {
            buf.push(demo_block(seq, 0));
        }
        let mut silent = 0;
        while let Some(b) = buf.play(0, 0) {
            if b.samples.iter().all(|&x| x == 0) {
                silent += 1;
            }
        }
        let s = &buf.stats;
        assert_eq!(s.lost, 0, "nothing went missing on the network");
        assert_eq!(s.received, 302);
        assert_eq!(s.played + s.late + s.trimmed, s.received, "{s:?}");
        assert_eq!(silent, 0);
    }

    #[test]
    fn the_open_internet_only_while_allowed() {
        let mut l = UdpLink::new("x", "127.0.0.1:0").unwrap();
        let far: std::net::IpAddr = "81.2.69.160".parse().unwrap();
        assert!(!l.accepts(far));
        assert!(
            l.introduce("81.2.69.160").is_err(),
            "nothing is sent to the internet while it's off"
        );
        l.set_allow_internet(true);
        assert!(l.accepts(far));
        for never in ["224.0.0.1", "255.255.255.255", "0.0.0.0", "100.70.0.1"] {
            let ip: std::net::IpAddr = never.parse().unwrap();
            assert_eq!(l.accepts(ip), crate::net::allowed(ip), "{never}");
        }
        assert!(l.introduce("224.0.0.1").is_err());
        // A hello from there is counted, for the report; one from home isn't.
        let hello = packet(LinkId([5; 16]), Kind::Hello, &l.hello_body());
        l.handle(SocketAddr::new(far, 47801), &hello);
        l.handle("127.0.0.1:9".parse().unwrap(), &hello);
        assert_eq!(l.totals().far_hellos, 1);
        l.set_allow_internet(false);
        assert!(!l.accepts(far));
        assert!(l.accepts("192.168.4.4".parse().unwrap()));
    }

    /// A PC last seen in another home is home today, and linking over the
    /// internet is off: it's found and connects like any other.
    #[test]
    fn a_pc_from_another_home_connects_at_home_with_the_internet_off() {
        let (mut a, mut b) = pair();
        let (ai, bi) = (a.id(), b.id());
        // Where a was last: somewhere on the internet.
        b.set_allow_internet(true);
        let p = b.peers.get_mut(&ai).unwrap();
        p.addr = "81.2.69.160:47802".parse().unwrap();
        b.set_allow_internet(false);
        assert_eq!(
            b.peer(ai).unwrap().state,
            PeerState::Found,
            "let go of, and still known"
        );
        a.set_off(bi, false);
        let to = b.address();
        let start = std::time::Instant::now();
        while start.elapsed().as_secs() < 12 && b.peer(ai).unwrap().state != PeerState::Paired {
            let _ = a.introduce(&to);
            a.poll();
            b.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(b.peer(ai).unwrap().state, PeerState::Paired);
        assert!(crate::net::allowed(b.peer_addr(ai).unwrap().ip()));
        assert!(a.peer(bi).is_some());
    }

    /// Unlocked messages are refused even from the paired PC's own address,
    /// so nobody else on the network can send sound, pings or "forget".
    #[test]
    fn unlocked_messages_are_refused() {
        let (a, mut b) = pair();
        let ai = a.id();
        let a_addr = b.peer_addr(ai).unwrap();
        let before = b.totals().refused;
        b.handle(a_addr, &packet(ai, Kind::Forget, &[]));
        b.handle(a_addr, &audio_packet(ai, &demo_block(0, now_us())));
        b.handle(a_addr, &packet(ai, Kind::Ping, &[0; 9]));
        assert_eq!(b.totals().refused, before + 3);
        assert_eq!(
            b.peer(ai).unwrap().state,
            PeerState::Paired,
            "a faked forget does nothing"
        );
        assert_eq!(b.stats(ai).received, 0);
    }

    /// A locked packet that was changed on the way, or locked for another
    /// session, is dropped unread; the same packet twice counts once.
    #[test]
    fn changed_and_replayed_locked_packets_are_dropped() {
        let (mut a, mut b) = pair();
        let (ai, bi) = (a.id(), b.id());
        let a_addr = b.peer_addr(ai).unwrap();
        let pkt = seal(
            ai,
            a.peers.get_mut(&bi).unwrap(),
            Kind::Audio,
            &audio_body(&demo_block(0, now_us())),
        )
        .unwrap();
        for i in [HEADER - 1, HEADER + 2, pkt.len() - 1] {
            let mut bent = pkt.clone();
            bent[i] ^= 0x40;
            let before = b.totals().refused;
            b.handle(a_addr, &bent);
            assert_eq!(b.totals().refused, before + 1, "byte {i} changed");
        }
        b.handle(a_addr, &pkt);
        b.handle(a_addr, &pkt);
        let s = b.stats(ai);
        assert_eq!((s.received, s.duplicates), (1, 1));
        // A fresh session (as after a restart) can't read the old packets.
        b.peers.get_mut(&ai).unwrap().session = None;
        b.handle(a_addr, &pkt);
        assert_eq!(b.stats(ai).received, 1);
    }

    /// A copy that starts over with its saved key and the saved pairing
    /// gets back in touch without a new code, and sound flows again.
    #[test]
    fn a_saved_pairing_comes_back_after_a_restart() {
        let key = [42u8; KEY_LEN];
        let mut a = UdpLink::with_lock(
            "This PC",
            "127.0.0.1:0",
            Box::new(PretendLock::with_key(key)),
        )
        .unwrap();
        let mut b = UdpLink::new("Streaming PC", "127.0.0.1:0").unwrap();
        contract::find_each_other(&mut a, &mut b);
        contract::pair_with_code(&mut a, &mut b);
        let (ai, bi) = (a.id(), b.id());
        let saved = a.pairings();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].0, bi);
        assert_eq!(send_and_play(&mut a, &mut b, 20).len(), 20);
        drop(a);
        let mut a = UdpLink::with_lock(
            "This PC",
            "127.0.0.1:0",
            Box::new(PretendLock::with_key(key)),
        )
        .unwrap();
        assert_eq!(a.id(), ai, "the same key gives the same id");
        // A wrong key for that id is refused.
        assert!(
            a.remember(bi, [1; KEY_LEN], "Streaming PC", &b.address())
                .is_err()
        );
        a.remember(bi, saved[0].1, &saved[0].2, &b.address())
            .unwrap();
        assert!(
            contract::settle(&mut a, &mut b, |a, _| a.peer(bi).unwrap().state
                == PeerState::Paired),
            "back in touch"
        );
        b.peers.get_mut(&ai).unwrap().reset_sound();
        assert_eq!(
            send_and_play(&mut a, &mut b, 20).len(),
            20,
            "sound flows again"
        );
    }

    /// Like `contract::settle`, with this transport's own calls in reach.
    fn settle_udp(
        a: &mut UdpLink,
        b: &mut UdpLink,
        cond: impl Fn(&UdpLink, &UdpLink) -> bool,
    ) -> bool {
        for _ in 0..400 {
            a.poll();
            b.poll();
            if cond(a, b) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        false
    }

    /// Looking for PCs at home sends its hello to the broadcast address.
    /// That address isn't a home address itself, but it only reaches this
    /// network, so it must not be refused like an internet address (when it
    /// was, "PCs found at home" stayed empty and paired PCs whose addresses
    /// changed never found each other again). With linking at home off,
    /// nothing is sent.
    #[test]
    fn looking_for_pcs_at_home_sends_to_the_broadcast_address() {
        let to = SocketAddr::from((std::net::Ipv4Addr::BROADCAST, 47_999));
        let mut a = UdpLink::new("This PC", "0.0.0.0:0").unwrap();
        match a.find_on_network(to) {
            Ok(()) => {}
            // A test machine with no network at all can't send it, but the
            // refusal must never be Link's own.
            Err(LinkError::Io(e)) => assert!(!e.contains("turned off"), "refused by Link: {e}"),
            Err(e) => panic!("{e:?}"),
        }
        a.set_allow_home(false);
        assert!(
            a.find_on_network(to).is_err(),
            "nothing goes out with linking at home off"
        );
        // Never an internet address, broadcast or not.
        a.set_allow_home(true);
        assert!(
            a.find_on_network(SocketAddr::from(([81, 2, 69, 160], 47_999)))
                .is_err()
        );
    }

    /// Two copies on this machine: one finds the other through the
    /// broadcast address, the way PCs at home do.
    #[test]
    fn a_hello_to_the_broadcast_address_is_heard() {
        let port = {
            let s = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
            s.local_addr().unwrap().port()
        };
        let mut b = UdpLink::new("Streaming PC", &format!("0.0.0.0:{port}")).unwrap();
        let mut a = UdpLink::new("This PC", "0.0.0.0:0").unwrap();
        let to = SocketAddr::from((std::net::Ipv4Addr::BROADCAST, port));
        // The hello comes from this machine's own network address. Only a
        // home address is listened to, so on a machine whose network isn't
        // a home one (some test machines) there is nothing to hear.
        let from = {
            let s = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
            s.set_broadcast(true).unwrap();
            s.connect(to)
                .ok()
                .and_then(|_| s.local_addr().ok())
                .map(|a| a.ip())
        };
        if a.find_on_network(to).is_err() || !from.is_some_and(crate::net::allowed) {
            eprintln!("no home network to broadcast on here; skipped");
            return;
        }
        let mut found = false;
        for _ in 0..200 {
            if b.poll().iter().any(|e| matches!(e, LinkEvent::Found(_))) {
                found = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(found, "the other copy heard the hello");
    }

    /// Two paired PCs both restart at new addresses (the router handed
    /// out new ones). Each remembers the other at its old address, where
    /// nobody answers; the hello that looking for PCs at home sends brings
    /// them back together without a new code.
    #[test]
    fn paired_pcs_whose_addresses_both_changed_find_each_other_again() {
        let (ka, kb) = ([42u8; KEY_LEN], [43u8; KEY_LEN]);
        let mut a = UdpLink::with_lock(
            "This PC",
            "127.0.0.1:0",
            Box::new(PretendLock::with_key(ka)),
        )
        .unwrap();
        let mut b = UdpLink::with_lock(
            "Streaming PC",
            "127.0.0.1:0",
            Box::new(PretendLock::with_key(kb)),
        )
        .unwrap();
        contract::find_each_other(&mut a, &mut b);
        contract::pair_with_code(&mut a, &mut b);
        let (ai, bi) = (a.id(), b.id());
        let (sa, sb) = (a.pairings(), b.pairings());
        let (old_a, old_b) = (a.address(), b.address());
        drop(a);
        drop(b);
        // Both come back somewhere else.
        let mut a = UdpLink::with_lock(
            "This PC",
            "127.0.0.1:0",
            Box::new(PretendLock::with_key(ka)),
        )
        .unwrap();
        let mut b = UdpLink::with_lock(
            "Streaming PC",
            "127.0.0.1:0",
            Box::new(PretendLock::with_key(kb)),
        )
        .unwrap();
        assert_ne!(a.address(), old_a);
        assert_ne!(b.address(), old_b);
        a.remember(bi, sa[0].1, &sa[0].2, &old_b).unwrap();
        b.remember(ai, sb[0].1, &sb[0].2, &old_a).unwrap();
        // On loopback the other copy's own address stands in for the
        // broadcast address.
        let b_now: SocketAddr = b.address().parse().unwrap();
        a.find_on_network(b_now).unwrap();
        assert!(
            settle_udp(&mut a, &mut b, |a, b| a.peers[&bi].ready()
                && b.peers[&ai].ready()),
            "back in touch at the new addresses"
        );
        assert_eq!(a.peer_addr(bi), Some(b_now));
        assert_eq!(
            send_and_play(&mut a, &mut b, 20).len(),
            20,
            "sound flows again"
        );
    }

    /// The same while both keep running (the router restarted, say).
    #[test]
    fn running_pcs_whose_addresses_both_changed_find_each_other_again() {
        let (mut a, mut b) = ready_pair();
        let (ai, bi) = (a.id(), b.id());
        let away = |l: &mut UdpLink| {
            l.sock = UdpSocket::bind("127.0.0.1:0").unwrap();
            l.sock.set_nonblocking(true).unwrap();
        };
        away(&mut a);
        away(&mut b);
        // Out of touch: nothing arrives at the old addresses.
        for l in [&mut a, &mut b] {
            l.clock_skew_us += 10_000_000;
            l.poll();
        }
        assert!(!a.peers[&bi].ready() && !b.peers[&ai].ready());
        a.find_on_network(b.sock.local_addr().unwrap()).unwrap();
        assert!(
            settle_udp(&mut a, &mut b, |a, b| a.peers[&bi].ready()
                && b.peers[&ai].ready()),
            "back in touch at the new addresses"
        );
        assert_eq!(send_and_play(&mut a, &mut b, 20).len(), 20);
    }

    /// One PC removed the other while that was off, and has a new address
    /// since: it has no key to prove itself with, but it can pair again.
    #[test]
    fn a_pc_that_forgot_this_one_can_pair_again_from_a_new_address() {
        let (mut a, mut b) = ready_pair();
        let (ai, bi) = (a.id(), b.id());
        a.clock_skew_us += 10_000_000;
        a.poll();
        assert!(!a.peers[&bi].ready());
        b.peers.clear();
        b.sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        b.sock.set_nonblocking(true).unwrap();
        let b_now = b.sock.local_addr().unwrap();
        b.find_on_network(a.sock.local_addr().unwrap()).unwrap();
        assert!(settle_udp(&mut a, &mut b, |_, b| b.peer(ai).is_some()));
        // Its ask takes a second and a half, by way of a far country.
        a.poll();
        a.clock_skew_us += 1_500_000;
        a.poll();
        // A question changes nothing until its code is typed and proven.
        let code = b.start_pairing(ai).unwrap();
        assert!(settle_udp(&mut a, &mut b, |a, _| a.peers[&bi]
            .asked
            .is_some()));
        assert!(a.peers[&bi].key.is_some());
        a.enter_code(bi, &code).unwrap();
        assert!(settle_udp(&mut a, &mut b, |a, b| a.peers[&bi].ready()
            && b.peers.get(&ai).is_some_and(|p| p.ready())));
        assert_eq!(a.peer_addr(bi), Some(b_now));
    }

    /// The right code was typed, but that PC stopped before it heard so and
    /// starts pairing itself: the first one gets its question.
    #[test]
    fn stopping_just_before_the_answer_never_leaves_both_showing_a_code() {
        let (mut a, mut b) = found_pair();
        if a.id() > b.id() {
            std::mem::swap(&mut a, &mut b);
        }
        let (ai, bi) = (a.id(), b.id());
        let code = a.start_pairing(bi).unwrap();
        assert!(settle_udp(&mut a, &mut b, |_, b| b.peers[&ai]
            .asked
            .is_some()));
        b.enter_code(ai, &code).unwrap();
        for _ in 0..100 {
            a.poll();
            if a.peers[&bi]
                .show
                .as_ref()
                .is_some_and(|s| s.answered.is_some())
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        b.turn_down(ai);
        let code = b.start_pairing(ai).unwrap();
        assert!(settle_udp(&mut a, &mut b, |a, _| a.peers[&bi]
            .asked
            .is_some()));
        a.enter_code(bi, &code).unwrap();
        assert!(settle_udp(&mut a, &mut b, |a, b| a.peers[&bi].ready()
            && b.peers[&ai].ready()));
    }

    /// "Not now", and then the same person starts from that PC: one PC
    /// shows a code and the other asks for it, whichever id is lower.
    #[test]
    fn a_question_put_off_never_leaves_both_showing_a_code() {
        let (mut a, mut b) = found_pair();
        for _ in 0..2 {
            let (ai, bi) = (a.id(), b.id());
            let from_a = a.start_pairing(bi).unwrap();
            assert!(settle_udp(&mut a, &mut b, |_, b| b.peers[&ai]
                .asked
                .is_some()));
            b.turn_down(ai);
            let from_b = b.start_pairing(ai).unwrap();
            assert!(settle_udp(&mut a, &mut b, |a, b| a.peers[&bi]
                .asked
                .is_some()
                != b.peers[&ai].asked.is_some()));
            if a.peers[&bi].asked.is_some() {
                a.enter_code(bi, &from_b).unwrap();
            } else {
                b.enter_code(ai, &from_a).unwrap();
            }
            assert!(settle_udp(&mut a, &mut b, |a, b| a.peers[&bi].ready()
                && b.peers[&ai].ready()));
            a.forget(bi).unwrap();
            b.forget(ai).unwrap();
            a.find_on_network(b.sock.local_addr().unwrap()).unwrap();
            assert!(settle_udp(&mut a, &mut b, |a, b| a.peer(bi).is_some()
                && b.peer(ai).is_some()));
            std::mem::swap(&mut a, &mut b);
        }
    }

    /// A hello can be faked, so one in a paired PC's name moves nothing by
    /// itself, whether or not the two are in touch.
    #[test]
    fn faked_hellos_never_part_two_paired_pcs() {
        let (mut a, mut b) = ready_pair();
        let (ai, bi) = (a.id(), b.id());
        let (at_a, at_b) = (b.peer_addr(ai), a.peer_addr(bi));
        let evil: SocketAddr = "127.0.0.1:9".parse().unwrap();
        for l in [&mut a, &mut b] {
            l.clock_skew_us += 10_000_000;
            l.keep_in_touch();
        }
        assert!(!a.peers[&bi].ready() && !b.peers[&ai].ready());
        for n in 0..40 {
            let kind = if n % 2 == 0 {
                Kind::Hello
            } else {
                Kind::HelloBack
            };
            a.handle(evil, &packet(bi, kind, &[1, b'x']));
            b.handle(evil, &packet(ai, kind, &[1, b'x']));
            assert_eq!((b.peer_addr(ai), a.peer_addr(bi)), (at_a, at_b));
        }
        let mut back = false;
        for _ in 0..100 {
            a.handle(evil, &packet(bi, Kind::Hello, &[1, b'x']));
            b.handle(evil, &packet(ai, Kind::Hello, &[1, b'x']));
            contract::pump(&mut a, &mut b, 20);
            back = a.peers[&bi].ready() && b.peers[&ai].ready();
            if back {
                break;
            }
        }
        assert!(back, "still in touch where they were");
        assert_eq!((b.peer_addr(ai), a.peer_addr(bi)), (at_a, at_b));
    }

    /// Both copies are paired with a session up.
    fn ready_pair() -> (UdpLink, UdpLink) {
        let (mut a, mut b) = pair();
        let (ai, bi) = (a.id(), b.id());
        assert!(settle_udp(&mut a, &mut b, |a, b| a.peers[&bi].ready()
            && b.peers[&ai].ready()));
        assert_eq!((a.pairings().len(), b.pairings().len()), (1, 1));
        (a, b)
    }

    /// The other PC slept, so its clock jumped: the delay shown is right
    /// again with the first ping, not hours for a while.
    #[test]
    fn a_clock_that_jumps_doesnt_spoil_the_delay() {
        let (mut a, mut b) = ready_pair();
        let bi = b.id();
        assert!(settle_udp(&mut a, &mut b, |a, _| a.peers[&bi].pings.len() > 3));
        b.clock_skew_us += 8 * 3_600_000_000;
        let p = a.peers.get_mut(&bi).unwrap();
        (p.buffer.stats.delay_ms_avg, p.buffer.stats.delay_ms_max) = (28_800_000.0, 28_800_000.0);
        assert!(settle_udp(&mut a, &mut b, |a, _| a
            .clock_offset_us(bi)
            .unwrap()
            > 3_600_000_000));
        let s = &a.peers[&bi].buffer.stats;
        assert!(s.delay_ms_avg < 1000.0 && s.delay_ms_max < 1000.0);
    }

    /// Sound stopped coming from there: its last delay isn't shown for ever.
    #[test]
    fn the_delay_of_sound_that_stopped_is_forgotten() {
        let (mut a, mut b) = ready_pair();
        let bi = b.id();
        let now = a.clock();
        let p = a.peers.get_mut(&bi).unwrap();
        p.buffer.stats.delay_ms_avg = 180.0;
        // (It's kept for one more second.)
        p.buffer.played_at = now + 1_000_000 - DELAY_OLD_US;
        let start = std::time::Instant::now();
        assert!(settle_udp(&mut a, &mut b, |a, _| a.peers[&bi]
            .buffer
            .stats
            .delay_ms_avg
            == 0.0));
        assert!(
            start.elapsed().as_millis() >= 900,
            "not at once: a short quiet keeps it"
        );
    }

    /// Paired stays paired while the two lose touch: a program that saves
    /// the pairing a moment later still finds it.
    #[test]
    fn a_pairing_can_be_saved_while_the_two_are_out_of_touch() {
        let (mut a, b) = ready_pair();
        a.peers.get_mut(&b.id()).unwrap().session = None;
        let saved = a.pairings();
        assert_eq!((saved.len(), saved[0].0), (1, b.id()));
    }

    /// A session start from `from`'s lock for `to`, newer than any seen.
    fn session_init(from: &UdpLink, to: &UdpLink, stamp: u64) -> Vec<u8> {
        let (_, msg) = from
            .lock
            .session_start(from.id(), to.id(), &to.lock.public_key(), stamp)
            .unwrap();
        packet(from.id(), Kind::SessionInit, &msg)
    }

    /// A session start from somewhere else can't take over a session that
    /// works (it would move the PC's address and cut the sound off). Once
    /// the old address has gone quiet, a PC that really moved is taken.
    #[test]
    fn a_session_start_from_elsewhere_cant_take_over_a_working_session() {
        let (mut a, mut b) = ready_pair();
        let bi = b.id();
        let b_addr = a.peer_addr(bi).unwrap();
        let elsewhere: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let pkt = session_init(&b, &a, a.peers[&bi].their_stamp + 1_000_000);
        let before = a.totals().refused;
        a.handle(elsewhere, &pkt);
        assert_eq!(a.totals().refused, before + 1);
        assert_eq!(a.peer_addr(bi), Some(b_addr), "the address didn't move");
        assert_eq!(
            send_and_play(&mut b, &mut a, 20).len(),
            20,
            "sound still flows"
        );
        // The old address went quiet: the start from the new one is taken.
        a.peers.get_mut(&bi).unwrap().opened = a.clock() - MOVE_QUIET_US - 1;
        a.handle(elsewhere, &pkt);
        assert_eq!(
            a.peer_addr(bi),
            Some(elsewhere),
            "a PC that moved is followed"
        );
    }

    /// A session that carries nothing for a while is dropped and started
    /// again with the saved key, so a broken session can't leave the two
    /// PCs stuck. The PC stays paired throughout.
    #[test]
    fn a_quiet_session_is_started_again() {
        let (mut a, mut b) = ready_pair();
        let (ai, bi) = (a.id(), b.id());
        a.peers.get_mut(&bi).unwrap().opened = a.clock() - SESSION_QUIET_US;
        a.keep_in_touch();
        assert!(
            a.peers[&bi].session.is_none() && a.peers[&bi].handshake.is_some(),
            "a new start was sent"
        );
        assert_eq!(a.peer(bi).unwrap().state, PeerState::Paired);
        assert!(settle_udp(&mut a, &mut b, |a, _| a.pairings().len() == 1));
        b.peers.get_mut(&ai).unwrap().reset_sound();
        assert_eq!(
            send_and_play(&mut a, &mut b, 20).len(),
            20,
            "sound flows again"
        );
        // A working session isn't dropped: pings keep it fresh.
        contract::pump(&mut a, &mut b, 400);
        let stamp = a.peers[&bi].my_stamp;
        contract::pump(&mut a, &mut b, 400);
        assert_eq!(
            a.peers[&bi].my_stamp, stamp,
            "no new start while the session works"
        );
    }

    /// Junk session starts that claim to be the paired PC (from anywhere)
    /// are refused by the lock and don't hold up the real start after them.
    #[test]
    fn junk_session_starts_dont_hold_up_the_real_one() {
        let (a, mut b) = ready_pair();
        let ai = a.id();
        let a_addr = b.peer_addr(ai).unwrap();
        let p = b.peers.get_mut(&ai).unwrap();
        p.session = None;
        // Long after the last answer.
        p.last_answer = 0;
        let junk = packet(ai, Kind::SessionInit, &[0u8; 8 + KEY_LEN + 8]);
        let elsewhere: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let stamp = b.peers[&ai].their_stamp + 1_000_000;
        for _ in 0..50 {
            let before = b.totals().refused;
            b.handle(elsewhere, &junk);
            assert_eq!(b.totals().refused, before + 1);
        }
        b.handle(a_addr, &session_init(&a, &b, stamp));
        assert!(
            b.peers[&ai].session.is_some(),
            "the real start is answered at once"
        );
        assert_eq!(b.peers[&ai].their_stamp, stamp);
    }

    /// Once the lock turns down a session start from an address, starts
    /// from there aren't read for a moment (no key exchange is spent on
    /// them), so a flood of junk starts can't keep this PC busy. Other
    /// addresses aren't affected, and the address is read again later.
    #[test]
    fn junk_session_starts_hold_back_only_their_own_address() {
        let (a, mut b) = ready_pair();
        let ai = a.id();
        let a_addr = b.peer_addr(ai).unwrap();
        let p = b.peers.get_mut(&ai).unwrap();
        p.session = None;
        p.last_answer = 0;
        let junk = packet(ai, Kind::SessionInit, &[0u8; 8 + KEY_LEN + 8]);
        let elsewhere: SocketAddr = "127.0.0.1:9".parse().unwrap();
        b.handle(elsewhere, &junk);
        assert!(b.held_starts.contains_key(&elsewhere));
        // Even a good start from the held address isn't read yet...
        let stamp = b.peers[&ai].their_stamp + 1_000_000;
        b.handle(elsewhere, &session_init(&a, &b, stamp));
        assert!(
            b.peers[&ai].session.is_none(),
            "the held address isn't read"
        );
        assert_eq!(b.peer_addr(ai), Some(a_addr));
        // ...but is once the moment has passed.
        *b.held_starts.get_mut(&elsewhere).unwrap() = b.clock() - START_HOLD_US - 1;
        b.handle(elsewhere, &session_init(&a, &b, stamp));
        assert!(b.peers[&ai].session.is_some(), "read again after the hold");
        assert_eq!(b.peer_addr(ai), Some(elsewhere));
        // The list of held addresses stays small, whatever comes in.
        let p = b.peers.get_mut(&ai).unwrap();
        p.session = None;
        p.last_answer = 0;
        for port in 1000..1300u16 {
            // (Spread over many seconds, so the per-second budget isn't what stops them.)
            b.start_budget = (0, 0);
            b.handle(SocketAddr::from(([127, 0, 0, 1], port)), &junk);
        }
        assert_eq!(b.held_starts.len(), MAX_HELD_STARTS);
        assert!(
            b.held_starts
                .contains_key(&SocketAddr::from(([127, 0, 0, 1], 1299))),
            "the newest is kept"
        );
    }

    /// Junk session starts from ever-changing addresses cost at most a few
    /// key exchanges a second in all, so they can't freeze the app, and the
    /// real PC's start from its known address is still read at once.
    #[test]
    fn a_flood_of_starts_from_new_addresses_costs_few_key_exchanges() {
        let (a, mut b) = ready_pair();
        let ai = a.id();
        let a_addr = b.peer_addr(ai).unwrap();
        let p = b.peers.get_mut(&ai).unwrap();
        p.session = None;
        p.last_answer = 0;
        let junk = packet(ai, Kind::SessionInit, &[0u8; 8 + KEY_LEN + 8]);
        b.start_budget = (b.clock(), 0);
        for port in 2000..2500u16 {
            b.handle(SocketAddr::from(([127, 0, 0, 1], port)), &junk);
        }
        assert_eq!(
            b.start_budget.1, MAX_STARTS_PER_SEC,
            "only a few starts were checked by the lock"
        );
        assert!(b.held_starts.len() <= MAX_STARTS_PER_SEC as usize);
        let stamp = b.peers[&ai].their_stamp + 1_000_000;
        b.handle(a_addr, &session_init(&a, &b, stamp));
        assert!(
            b.peers[&ai].session.is_some(),
            "the real PC's start from its known address is read at once, flood or not"
        );
    }

    /// A paired PC that restarts with its clock behind (its session starts
    /// carry older stamps than the last one taken) gets back in once the
    /// old session has gone quiet here.
    #[test]
    fn a_pc_restarted_with_its_clock_behind_gets_back_in() {
        let key = [7u8; KEY_LEN];
        let mut a = UdpLink::new("This PC", "127.0.0.1:0").unwrap();
        let mut b = UdpLink::with_lock(
            "Streaming PC",
            "127.0.0.1:0",
            Box::new(PretendLock::with_key(key)),
        )
        .unwrap();
        contract::find_each_other(&mut a, &mut b);
        contract::pair_with_code(&mut a, &mut b);
        let (ai, bi) = (a.id(), b.id());
        assert!(settle_udp(&mut a, &mut b, |a, b| a.pairings().len() == 1
            && b.pairings().len() == 1));
        let saved = b.pairings();
        // Which side's start made the session depends on the ids; make it
        // as if a took a start from b just now.
        let taken = a.clock();
        a.peers.get_mut(&bi).unwrap().their_stamp = taken;
        // The app uses a fixed port, so the restarted PC comes back from
        // the same address.
        let b_addr = b.address();
        drop(b);
        let mut b = UdpLink::with_lock(
            "Streaming PC",
            &b_addr,
            Box::new(PretendLock::with_key(key)),
        )
        .unwrap();
        let b_addr: SocketAddr = b_addr.parse().unwrap();
        assert_eq!(a.peer_addr(bi), Some(b_addr));
        b.clock_skew_us = -60_000_000;
        b.remember(ai, saved[0].1, &saved[0].2, &a.address())
            .unwrap();
        // The old session has gone quiet here: it's dropped and a new one
        // can start from the known address, even with the older stamp.
        a.peers.get_mut(&bi).unwrap().opened = a.clock() - SESSION_QUIET_US;
        a.keep_in_touch();
        assert_eq!(
            a.peers[&bi].their_stamp, taken,
            "the last stamp taken is kept"
        );
        // b's own start, older than the one taken, is taken from b's known
        // address.
        let older = b.clock();
        assert!(older < taken);
        a.peers.get_mut(&bi).unwrap().last_answer = 0;
        // keep_in_touch just sent a's own new start. When a's (random) id
        // is the lower one, a waits for b to answer that start instead,
        // which is also fine and is tested elsewhere; here it's b's start
        // that must be taken, so set a's own start aside.
        a.peers.get_mut(&bi).unwrap().handshake = None;
        a.handle(b_addr, &session_init(&b, &a, older));
        assert!(
            a.peers[&bi].ready(),
            "the start from the known address is taken"
        );
        assert_eq!(
            a.peers[&bi].their_stamp, taken,
            "the last stamp taken is never lowered"
        );
        let mut back = false;
        for _ in 0..800 {
            a.poll();
            b.poll();
            if b.peers[&ai].ready() && a.peers[&bi].ready() && a.peer_addr(bi) == Some(b_addr) {
                back = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(back, "back in touch after the restart");
        a.peers.get_mut(&bi).unwrap().reset_sound();
        assert_eq!(
            send_and_play(&mut b, &mut a, 20).len(),
            20,
            "sound flows again"
        );
    }

    /// An old session start recorded earlier and played back from another
    /// address, after the session has gone quiet, is refused: it doesn't
    /// move the PC's address or mark it ready.
    #[test]
    fn an_old_start_played_back_from_elsewhere_after_a_quiet_spell_is_refused() {
        let key = [7u8; KEY_LEN];
        let mut a = UdpLink::new("This PC", "127.0.0.1:0").unwrap();
        let mut b = UdpLink::with_lock(
            "Streaming PC",
            "127.0.0.1:0",
            Box::new(PretendLock::with_key(key)),
        )
        .unwrap();
        contract::find_each_other(&mut a, &mut b);
        contract::pair_with_code(&mut a, &mut b);
        let bi = b.id();
        assert!(settle_udp(&mut a, &mut b, |a, b| a.pairings().len() == 1
            && b.pairings().len() == 1));
        let known = a.peer_addr(bi).unwrap();
        let taken = a.clock();
        a.peers.get_mut(&bi).unwrap().their_stamp = taken;
        // A start recorded earlier, older than the last one taken.
        let old = session_init(&b, &a, taken - 5_000_000);
        drop(b);
        a.peers.get_mut(&bi).unwrap().opened = a.clock() - SESSION_QUIET_US;
        a.keep_in_touch();
        assert!(a.peers[&bi].session.is_none());
        a.peers.get_mut(&bi).unwrap().last_answer = 0;
        let elsewhere: SocketAddr = "127.0.0.1:9".parse().unwrap();
        a.handle(elsewhere, &old);
        assert_eq!(a.peer_addr(bi), Some(known), "the address didn't move");
        assert!(!a.peers[&bi].ready(), "not marked ready");
        assert_eq!(a.peers[&bi].their_stamp, taken);
    }

    /// One start recorded earlier and played back with the paired PC's own
    /// address while that PC is off is taken once at most, never again
    /// after later quiet spells, and never lowers the last stamp taken.
    #[test]
    fn an_old_start_played_back_from_the_known_address_is_taken_once_at_most() {
        let (mut a, b) = ready_pair();
        let bi = b.id();
        let known = a.peer_addr(bi).unwrap();
        let taken = a.clock();
        a.peers.get_mut(&bi).unwrap().their_stamp = taken;
        let old = session_init(&b, &a, taken - 5_000_000);
        drop(b);
        let mut taken_times = 0;
        for _ in 0..5 {
            a.peers.get_mut(&bi).unwrap().opened = a.clock() - SESSION_QUIET_US;
            a.keep_in_touch();
            assert!(a.peers[&bi].session.is_none());
            a.peers.get_mut(&bi).unwrap().last_answer = 0;
            a.held_starts.clear();
            // Some time passes, so `heard` would move if it were refreshed.
            std::thread::sleep(std::time::Duration::from_millis(2));
            let heard = a.peers[&bi].heard;
            a.handle(known, &old);
            if a.peers[&bi].ready() {
                taken_times += 1;
            } else {
                assert_eq!(
                    a.peers[&bi].heard, heard,
                    "a refused start doesn't count as hearing from the PC"
                );
            }
            assert_eq!(a.peers[&bi].their_stamp, taken);
        }
        assert!(taken_times <= 1, "taken {taken_times} times");
    }

    /// After a start taken that way, real locked traffic from the PC proves
    /// the session, so a later restart with its clock behind is taken again.
    #[test]
    fn locked_traffic_lets_an_older_start_be_taken_again() {
        let (mut a, mut b) = ready_pair();
        let bi = b.id();
        let known = a.peer_addr(bi).unwrap();
        let taken = a.clock();
        a.peers.get_mut(&bi).unwrap().their_stamp = taken;
        a.peers.get_mut(&bi).unwrap().came_back_used = true;
        // Locked traffic from b (pings) clears it.
        assert!(settle_udp(&mut a, &mut b, |a, _| !a.peers[&bi].came_back_used));
        a.peers.get_mut(&bi).unwrap().opened = a.clock() - SESSION_QUIET_US;
        a.keep_in_touch();
        // When a has the lower id it starts its own session here, and the
        // lower id's start wins; drop it so the test doesn't depend on
        // which PC drew the lower id.
        a.peers.get_mut(&bi).unwrap().handshake = None;
        a.peers.get_mut(&bi).unwrap().last_answer = 0;
        a.handle(known, &session_init(&b, &a, taken - 1_000_000));
        assert!(a.peers[&bi].ready(), "taken from the known address");
    }

    /// During a live session, an old start played back with the PC's own
    /// address doesn't hold that address, so the real PC's new start (it
    /// restarted) is taken at once.
    #[test]
    fn an_old_start_played_back_during_a_session_doesnt_hold_up_the_real_one() {
        let (mut a, b) = ready_pair();
        let bi = b.id();
        let known = a.peer_addr(bi).unwrap();
        let taken = a.clock();
        a.peers.get_mut(&bi).unwrap().their_stamp = taken;
        a.peers.get_mut(&bi).unwrap().last_answer = 0;
        a.handle(known, &session_init(&b, &a, taken - 5_000_000));
        assert!(
            !a.held_starts.contains_key(&known),
            "the PC's own address isn't held"
        );
        a.peers.get_mut(&bi).unwrap().last_answer = 0;
        let fresh = session_init(&b, &a, a.clock() + 1);
        let before = a.peers[&bi].their_stamp;
        a.handle(known, &fresh);
        assert!(
            a.peers[&bi].their_stamp > before,
            "the real PC's new start is taken"
        );
        assert!(a.peers[&bi].ready());
    }

    /// Old starts played back with the PC's own address during a session
    /// count as answers, so a flood of them costs a few key exchanges a
    /// second at most, not one each.
    #[test]
    fn old_starts_played_back_during_a_session_are_limited() {
        let (mut a, b) = ready_pair();
        let bi = b.id();
        let known = a.peer_addr(bi).unwrap();
        let taken = a.clock();
        a.peers.get_mut(&bi).unwrap().their_stamp = taken;
        a.peers.get_mut(&bi).unwrap().last_answer = 0;
        a.handle(known, &session_init(&b, &a, taken - 5_000_000));
        let first = a.peers[&bi].last_answer;
        assert!(first > 0, "a replay during a session counts as an answer");
        let refused = a.totals.refused;
        for _ in 0..50 {
            a.handle(known, &session_init(&b, &a, taken - 5_000_000));
        }
        assert_eq!(
            a.totals.refused, refused,
            "the rest wait for the answer gap, before any key exchange"
        );
        assert!(a.peers[&bi].ready(), "the live session is untouched");
    }

    /// A new session (the sending PC restarted, so it counts its blocks
    /// from 0 again) is played at once, not dropped as late.
    #[test]
    fn a_new_session_starts_the_block_count_again() {
        let (mut a, mut b) = ready_pair();
        let ai = a.id();
        assert_eq!(send_and_play(&mut b, &mut a, 300).len(), 300);
        // b starts a new session, as after a restart.
        let p = b.peers.get_mut(&ai).unwrap();
        p.session = None;
        p.hs_sent = 0;
        p.reply_cache = None;
        b.keep_in_touch();
        let stamp = b.peers[&ai].my_stamp;
        assert!(settle_udp(&mut a, &mut b, |_, b| b.peers[&ai].ready()));
        assert_eq!(a.peers[&b.id()].their_stamp, stamp, "a took the new start");
        let got = send_and_play(&mut b, &mut a, 50);
        assert_eq!(got.len(), 50, "late: {}", a.stats(b.id()).late);
    }

    /// An IPv6 address can't be reached from this copy's IPv4 socket: a
    /// plain message says what to type instead. An IPv4 address written
    /// the IPv6 way still works.
    #[test]
    fn an_ipv6_address_gets_a_plain_message() {
        let mut a = UdpLink::new("This PC", "127.0.0.1:0").unwrap();
        let mut b = UdpLink::new("Streaming PC", "127.0.0.1:0").unwrap();
        match a.introduce("[fe80::1]:47800") {
            Err(LinkError::Io(m)) => assert!(m.contains("192.168.1.20"), "{m}"),
            other => panic!("{other:?}"),
        }
        let port = b.address().parse::<SocketAddr>().unwrap().port();
        a.introduce(&format!("[::ffff:127.0.0.1]:{port}")).unwrap();
        let bi = b.id();
        assert!(
            contract::settle(&mut a, &mut b, |a, _| a.peers().iter().any(|p| p.id == bi)),
            "found through the mapped address"
        );
    }

    /// A port already in use is reported with fixed text (callers look for
    /// "in use"), whatever language the system speaks.
    #[test]
    fn a_port_in_use_says_so_in_fixed_text() {
        let taken = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = taken.local_addr().unwrap().to_string();
        match UdpLink::new("This PC", &addr) {
            Err(e) => assert_eq!(e, LinkError::Io("That address is already in use.".into())),
            Ok(_) => panic!("the port was free"),
        }
    }

    /// The system's network errors reach the window as plain sentences,
    /// never as raw "(os error N)" text.
    #[test]
    fn network_errors_from_the_system_are_plain_sentences() {
        use std::io::{Error, ErrorKind};
        let unreachable = "This PC isn't connected to a network that can reach that address.";
        for k in [ErrorKind::NetworkUnreachable, ErrorKind::HostUnreachable] {
            assert_eq!(os_error(Error::from(k)).plain(), unreachable);
        }
        assert!(
            os_error(Error::from(ErrorKind::AddrInUse))
                .plain()
                .contains("in use")
        );
        assert!(
            os_error(Error::from(ErrorKind::PermissionDenied))
                .plain()
                .contains("firewall")
        );
        let other = os_error(Error::other("no buffer space")).plain();
        assert_eq!(other, "Link couldn't use the network (no buffer space).");
    }

    /// The switch for unlocked sound at home: sound only goes unlocked
    /// when both PCs turned it off, and never to the open internet.
    #[test]
    fn unlocked_sound_at_home_needs_both_switches_off() {
        let (mut a, mut b) = pair();
        let bi = b.id();
        assert_eq!(a.sound_locked(bi), Some(true));
        a.set_lock_sound(false);
        contract::pump(&mut a, &mut b, 400);
        assert_eq!(a.sound_locked(bi), Some(true), "b still wants it locked");
        b.set_lock_sound(false);
        contract::pump(&mut a, &mut b, 400);
        assert_eq!(a.sound_locked(bi), Some(false));
        assert_eq!(
            send_and_play(&mut a, &mut b, 20).len(),
            20,
            "unlocked sound plays"
        );
        // Turned back on at b: b refuses unlocked sound at once.
        b.set_lock_sound(true);
        let before = b.totals().refused;
        a.send(bi, &demo_block(500, now_us())).unwrap();
        assert!(contract::settle(&mut b, &mut a, |b, _| b.totals().refused > before));
        contract::pump(&mut a, &mut b, 400);
        assert_eq!(a.sound_locked(bi), Some(true), "a hears b's switch is on");
        // An internet address never goes unlocked.
        let p = a.peers.get_mut(&bi).unwrap();
        p.plain_ok = true;
        p.addr = "93.184.216.34:47800".parse().unwrap();
        b.set_lock_sound(false);
        assert_eq!(a.sound_locked(bi), Some(true));
    }

    /// b's switch is off, a's is on, so a never sends unlocked. An unlocked
    /// packet faked with a's id and address (anyone on the home network can
    /// fake where a packet comes from) is refused, as b's window says the
    /// sound is locked.
    #[test]
    fn unlocked_sound_is_refused_while_the_sender_wants_it_locked() {
        let (mut a, mut b) = ready_pair();
        let (ai, bi) = (a.id(), b.id());
        b.set_lock_sound(false);
        contract::pump(&mut a, &mut b, 400);
        assert_eq!(a.sound_locked(bi), Some(true), "a wants it locked");
        assert_eq!(b.sound_locked(ai), Some(true), "b's window says Locked");
        let a_addr = b.peer_addr(ai).unwrap();
        let refused = b.totals().refused;
        for seq in 0..50u32 {
            let mut fake = demo_block(seq, now_us());
            fake.samples = vec![1234; BLOCK_SAMPLES];
            b.handle(a_addr, &audio_packet(ai, &fake));
        }
        assert_eq!(
            b.totals().refused,
            refused + 50,
            "every faked unlocked block is refused"
        );
        assert_eq!(b.stats(ai).received, 0);
        // Once a turns its switch off too, unlocked sound is taken.
        a.set_lock_sound(false);
        assert!(settle_udp(&mut a, &mut b, |a, b| a.sound_locked(bi)
            == Some(false)
            && b.sound_locked(ai) == Some(false)));
        assert_eq!(
            send_and_play(&mut a, &mut b, 20).len(),
            20,
            "unlocked sound plays once both switches are off"
        );
    }

    /// A copy that says which PCs' sound it plays gets sound only from
    /// those: a PC set to Off or Send only gets nothing, locked or not.
    #[test]
    fn sound_goes_only_to_a_pc_that_wants_it() {
        let (mut a, mut b) = ready_pair();
        let (ai, bi) = (a.id(), b.id());
        b.only_wanted_sound();
        assert_eq!(b.peers[&ai].last_ping, 0, "a hears it at b's next poll");
        assert!(
            settle_udp(&mut a, &mut b, |a, _| !a.peer_wants_sound(bi)),
            "a hears b doesn't want its sound"
        );
        for both_off in [false, true] {
            a.set_lock_sound(!both_off);
            b.set_lock_sound(!both_off);
            contract::pump(&mut a, &mut b, 100);
            assert_eq!(a.sound_locked(bi), Some(!both_off));
            let sent = a.totals().sent;
            for seq in 0..20 {
                a.send(bi, &demo_block(seq, now_us())).unwrap();
            }
            contract::pump(&mut a, &mut b, 50);
            assert_eq!(a.totals().sent, sent, "nothing went out");
            assert_eq!(b.stats(ai).received, 0, "nothing arrived");
        }
        // b plays a's sound now: a hears at once (not at the next ping) and
        // sends.
        b.set_wants_sound(ai, true);
        assert_eq!(b.peers[&ai].last_ping, 0);
        assert!(settle_udp(&mut a, &mut b, |a, _| a.peer_wants_sound(bi)));
        assert_eq!(
            send_and_play(&mut a, &mut b, 20).len(),
            20,
            "sound flows once wanted"
        );
        // And stops again.
        b.set_wants_sound(ai, false);
        assert!(settle_udp(&mut a, &mut b, |a, _| !a.peer_wants_sound(bi)));
        let received = b.stats(ai).received;
        for seq in 100..120 {
            a.send(bi, &demo_block(seq, now_us())).unwrap();
        }
        contract::pump(&mut a, &mut b, 50);
        assert_eq!(b.stats(ai).received, received);
        // a never said which sound it plays, so it takes all, as before.
        assert!(b.peer_wants_sound(ai));
    }

    /// Switched off here, a PC gets and gives nothing, and it stays that way
    /// until it's switched on again; the pairing holds.
    #[test]
    fn a_pc_switched_off_is_let_go_and_comes_back() {
        let (mut a, mut b) = ready_pair();
        let (ai, bi) = (a.id(), b.id());
        a.set_off(bi, true);
        assert!(settle_udp(&mut a, &mut b, |_, b| b.off_there(ai)));
        assert!(!a.peers[&bi].ready() && !b.peers[&ai].ready());
        // b knocks (it's told to right away here): no answer, no session.
        b.peers.get_mut(&ai).unwrap().hs_sent = 0;
        assert!(!settle_udp(&mut a, &mut b, |a, b| a.peers[&bi].ready()
            || b.peers[&ai].ready()));
        assert!(a.peers[&bi].key.is_some() && b.peers[&ai].key.is_some());
        a.set_off(bi, false);
        assert!(settle_udp(&mut a, &mut b, |a, b| a.peers[&bi].ready()
            && b.peers[&ai].ready()));
        assert!(!b.off_there(ai));
    }

    /// A new name reaches the paired PCs while everything goes on.
    #[test]
    fn a_new_name_ends_nothing() {
        let (mut a, mut b) = ready_pair();
        let (ai, bi) = (a.id(), b.id());
        a.set_name("Desk in the attic");
        assert!(settle_udp(&mut a, &mut b, |a, b| {
            assert!(a.peers[&bi].ready() && b.peers[&ai].ready(), "still linked");
            b.peer(ai).unwrap().name == "Desk in the attic"
        }));
    }

    /// Removing a PC that was switched off lifts "Off" too, or pairing with
    /// it again could never finish.
    #[test]
    fn a_removed_pc_isnt_off_any_more() {
        let (mut a, b) = ready_pair();
        let bi = b.id();
        a.set_off(bi, true);
        a.forget(bi).unwrap();
        assert!(!a.off.contains(&bi));
    }

    /// What a PC wants is asked again with every new session (it may have
    /// restarted with other choices), and a new pairing starts with
    /// nothing wanted.
    #[test]
    fn a_new_session_or_pairing_forgets_what_the_other_pc_wanted() {
        let (mut a, mut b) = ready_pair();
        let bi = b.id();
        assert!(settle_udp(&mut a, &mut b, |a, _| a.peer_wants_sound(bi)));
        let p = a.peers.get_mut(&bi).unwrap();
        p.plain_ok = true;
        p.new_session();
        assert!(!p.wants && !p.plain_ok && p.last_ping == 0);
        assert!(!a.peer_wants_sound(bi), "nothing goes until it says again");
        assert!(
            settle_udp(&mut a, &mut b, |a, _| a.peer_wants_sound(bi)),
            "its next ping says it again"
        );
        let p = a.peers.get_mut(&bi).unwrap();
        p.unpair();
        assert!(!p.wants);
    }

    /// Turning the lock switch on or off tells paired PCs at the next poll,
    /// not up to a ping later.
    #[test]
    fn the_lock_switch_is_told_at_once() {
        let (mut a, mut b) = ready_pair();
        let ai = a.id();
        contract::pump(&mut a, &mut b, 50);
        assert_ne!(b.peers[&ai].last_ping, 0);
        b.set_lock_sound(true);
        assert_ne!(b.peers[&ai].last_ping, 0, "no change, no extra ping");
        b.set_lock_sound(false);
        assert_eq!(b.peers[&ai].last_ping, 0);
        b.poll();
        assert_ne!(b.peers[&ai].last_ping, 0, "pinged");
        assert_eq!(b.ping_flags(ai) & PING_PLAIN_OK, PING_PLAIN_OK);
    }

    /// A paired PC's name only changes through its locked pings: a hello
    /// faked with its id and address can't rename it.
    #[test]
    fn a_paired_pcs_name_only_comes_from_its_locked_pings() {
        let (mut a, mut b) = ready_pair();
        let ai = a.id();
        let a_addr = b.peer_addr(ai).unwrap();
        let before = b.peers[&ai].info.name.clone();
        let mut fake = vec![7u8];
        fake.extend_from_slice(b"Spoofed");
        b.handle(a_addr, &packet(ai, Kind::Hello, &fake));
        assert_eq!(
            b.peers[&ai].info.name, before,
            "a faked hello renames nothing"
        );
        a.name = "Desk PC".into();
        assert!(
            settle_udp(&mut a, &mut b, |_, b| b.peers[&ai].info.name == "Desk PC"),
            "the real rename comes through locked"
        );
    }

    /// With home linking off, nothing from PCs at home is read or answered
    /// and nothing is sent to them; the pairing is kept for later.
    #[test]
    fn home_off_answers_nobody_at_home() {
        let (mut a, mut b) = ready_pair();
        let (ai, bi) = (a.id(), b.id());
        b.set_allow_home(false);
        assert!(!b.accepts("127.0.0.1".parse().unwrap()));
        assert!(!b.accepts("192.168.1.20".parse().unwrap()));
        assert!(!b.peers[&ai].ready(), "no live session while off");
        assert!(b.peers.contains_key(&ai), "the saved PC is kept");
        let outside = b.totals().outside;
        contract::pump(&mut a, &mut b, 700);
        assert!(
            b.totals().outside > outside,
            "a's packets are dropped unread"
        );
        assert!(!b.peers[&ai].ready(), "and no session starts");
        let a_heard = a.quiet_us(bi).unwrap();
        assert!(a_heard > 100_000, "b sends a nothing at all");
        assert!(b.send(ai, &demo_block(0, now_us())).is_err() || b.totals().sent == 0);
        let mut hello = vec![1u8, b'x'];
        hello.truncate(2);
        let found = b.peers.len();
        b.handle(
            "192.168.1.30:47801".parse().unwrap(),
            &packet(LinkId([77; 16]), Kind::Hello, &hello),
        );
        assert_eq!(b.peers.len(), found, "a new PC at home isn't even noted");
        b.set_allow_home(true);
        assert!(
            settle_udp(&mut a, &mut b, |a, b| a.peers[&bi].ready()
                && b.peers[&ai].ready()),
            "back on, they meet again"
        );
    }

    fn picture(n: u32, key: bool, size: usize, at: u64) -> Packed {
        Packed {
            codec: crate::video::VP9,
            key,
            captured_us: at,
            data: (0..size).map(|i| (i as u32 * 17 + n) as u8).collect(),
        }
    }

    /// Two paired copies that can both show video, b's clock off by `skew`.
    fn video_pair(skew: i64) -> (UdpLink, UdpLink) {
        let (mut a, mut b) = pair_skewed(skew);
        a.set_video_codecs(crate::video::VP9);
        b.set_video_codecs(crate::video::VP9);
        let bi = b.id();
        assert!(settle_udp(&mut a, &mut b, |a, _| a.peer_video_codecs(bi) != 0));
        (a, b)
    }

    /// Copies in use know these numbers. Watching must never read as "this PC
    /// was switched off", which is what 4 says since Windows 0.1.3.
    #[test]
    fn ping_flags_keep_their_meaning() {
        assert_eq!(
            [
                PING_PLAIN_OK,
                PING_WANTS,
                PING_OFF,
                PING_WANTS_VIDEO,
                PING_FILES
            ],
            [1, 2, 4, 8, 16]
        );
    }

    #[test]
    fn video_goes_only_when_offered_and_asked_for() {
        let (mut a, mut b) = video_pair(0);
        let (ai, bi) = (a.id(), b.id());
        // Not offered, not asked for.
        a.start_video(bi, 5_000_000, 5_000_000);
        assert_eq!(a.send_video(bi, picture(0, true, 5000, 1)), Ok(false));
        // Offered: the other PC hears of it, but nothing goes yet.
        a.offer_video(bi, Some(What::Screen));
        assert!(settle_udp(&mut a, &mut b, |_, b| {
            b.video_offered(ai) == Some(What::Screen)
        }));
        assert!(!a.peer_shows_video(bi));
        assert_eq!(a.send_video(bi, picture(0, true, 5000, 1)), Ok(false));
        // Asked for: now it goes, whole.
        b.set_shows_video(ai, true);
        assert!(settle_udp(&mut a, &mut b, |a, _| a.peer_shows_video(bi)));
        a.start_video(bi, 5_000_000, 5_000_000);
        let f = picture(0, true, 50_000, a.clock());
        assert_eq!(a.send_video(bi, f.clone()), Ok(true));
        let mut got = None;
        for _ in 0..200 {
            a.poll();
            b.poll();
            got = got.or(b.take_video(ai));
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(got.expect("the frame").0, f);
        // Hidden: nothing more goes, though it's still offered.
        b.set_shows_video(ai, false);
        assert!(settle_udp(&mut a, &mut b, |a, _| !a.peer_shows_video(bi)));
        assert_eq!(a.send_video(bi, f.clone()), Ok(false));
        assert!(a.video_out(bi).is_none());
        // Stopped: the other PC hears that too, even if it asks again.
        a.offer_video(bi, None);
        b.set_shows_video(ai, true);
        assert!(settle_udp(&mut a, &mut b, |_, b| b
            .video_offered(ai)
            .is_none()));
        assert!(!a.peer_shows_video(bi));
        assert_eq!(a.send_video(bi, f), Ok(false));
    }

    /// Two paired copies that take files, and a folder with one file of
    /// `size` bytes to send.
    fn files_pair(size: usize) -> (UdpLink, UdpLink, std::path::PathBuf) {
        let (mut a, mut b) = pair();
        a.set_takes_files(true);
        b.set_takes_files(true);
        let (ai, bi) = (a.id(), b.id());
        assert!(settle_udp(&mut a, &mut b, |a, b| {
            a.peer_takes_files(bi) == Some(true) && b.peer_takes_files(ai) == Some(true)
        }));
        let id = u64::from_le_bytes(random_bytes());
        let dir = std::env::temp_dir().join(format!("lantern-files-udp-{id:016x}"));
        std::fs::create_dir_all(&dir).unwrap();
        let data: Vec<u8> = (0..size as u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        std::fs::write(dir.join("big.bin"), data).unwrap();
        (a, b, dir)
    }

    fn offer_and_take(a: &mut UdpLink, b: &mut UdpLink, dir: &std::path::Path) {
        let (ai, bi) = (a.id(), b.id());
        a.send_files(bi, vec![dir.join("big.bin")]).unwrap();
        assert!(settle_udp(a, b, |_, b| b.files(ai).1.is_some()));
        let q = b.files(ai).1.unwrap();
        assert_eq!(q.state, "asking");
        let to = crate::files::SaveTo {
            folder: dir.join("to"),
            make: true,
        };
        assert!(b.answer_files(ai, q.batch, Some(to)));
    }

    fn over(l: &UdpLink, peer: LinkId, out: bool) -> bool {
        let (o, i) = l.files(peer);
        (if out { o } else { i }).is_some_and(|s| s.state == "done")
    }

    #[test]
    fn files_and_sound_go_together() {
        let (mut a, mut b, dir) = files_pair(40_000_000);
        let (ai, bi) = (a.id(), b.id());
        offer_and_take(&mut a, &mut b, &dir);
        let begun = now_us();
        let (mut seq, mut played) = (0, 0u32);
        while !(over(&a, bi, true) && over(&b, ai, false) && seq > 200) {
            assert!(now_us() - begun < 60_000_000, "{:?}", a.files(bi));
            while (seq as u64) * BLOCK_US < now_us() - begun {
                let at = a.clock();
                a.send(bi, &demo_block(seq, at)).unwrap();
                seq += 1;
            }
            a.poll();
            b.poll();
            let now = b.clock();
            while let Some(block) = b.play_due(ai, now) {
                played += 1;
                assert_eq!(block.samples, demo_block(block.seq, 0).samples);
            }
            std::thread::sleep(std::time::Duration::from_micros(500));
        }
        assert!(played > 150);
        assert_eq!(b.stats(ai).lost, 0);
        assert_eq!(
            std::fs::read(dir.join("to/big.bin")).unwrap(),
            std::fs::read(dir.join("big.bin")).unwrap()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn files_go_on_when_link_starts_again() {
        let (mut a, mut b, dir) = files_pair(30_000_000);
        let (ai, bi) = (a.id(), b.id());
        offer_and_take(&mut a, &mut b, &dir);
        assert!(settle_udp(&mut a, &mut b, |a, _| {
            a.files(bi).0.is_some_and(|s| s.part > 0.1)
        }));
        // A new session, and a new copy's empty hands filled again.
        let kept = a.take_files();
        assert!(!a.files_busy());
        a.peers.get_mut(&bi).unwrap().session = None;
        contract::pump(&mut a, &mut b, 50);
        a.keep_files(kept);
        let until = now_us() + 60_000_000;
        while !(over(&a, bi, true) && over(&b, ai, false)) {
            assert!(now_us() < until, "{:?} {:?}", a.files(bi), b.files(ai));
            a.poll();
            b.poll();
            std::thread::sleep(std::time::Duration::from_micros(500));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_pc_switched_off_ends_the_files_on_both() {
        let (mut a, mut b, dir) = files_pair(30_000_000);
        let (ai, bi) = (a.id(), b.id());
        offer_and_take(&mut a, &mut b, &dir);
        assert!(settle_udp(&mut a, &mut b, |a, _| {
            a.files(bi).0.is_some_and(|s| s.part > 0.05)
        }));
        a.set_off(bi, true);
        assert!(settle_udp(&mut a, &mut b, |a, b| {
            a.files(bi).0.is_some_and(|s| s.state == "failed")
                && b.files(ai).1.is_some_and(|s| s.state == "failed")
        }));
        assert!(a.send_files(bi, vec![dir.join("big.bin")]).is_err());
        b.take_files().finish();
        assert_eq!(std::fs::read_dir(dir.join("to")).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_copy_without_files_is_never_offered_any() {
        // b never says it takes files, like an older copy.
        let (mut a, mut b) = pair();
        let (ai, bi) = (a.id(), b.id());
        a.set_takes_files(true);
        contract::pump(&mut a, &mut b, 100);
        assert_eq!(a.peer_takes_files(bi), Some(false));
        assert!(
            a.send_files(bi, vec!["x".into()])
                .is_err_and(|e| e.contains("update Lantern Link there"))
        );
        // Nor does it take what's sent all the same, locked or not.
        let mut body = vec![1u8];
        body.resize(60, 0);
        let p = a.peers.get_mut(&bi).unwrap();
        let pkt = seal(ai, p, Kind::Files, &body).unwrap();
        let from = a.sock.local_addr().unwrap();
        b.handle(from, &pkt);
        assert_eq!(b.files(ai), (None, None));
        b.set_takes_files(true);
        let refused = b.totals().refused;
        b.handle(from, &packet(ai, Kind::Files, &body));
        assert_eq!(b.totals().refused, refused + 1);
        assert_eq!(b.files(ai), (None, None));
    }

    #[test]
    fn a_copy_without_video_gets_and_sends_none() {
        // b never says it can show video, like Lantern Audio or an older copy.
        let (mut a, mut b) = pair();
        let (ai, bi) = (a.id(), b.id());
        a.set_video_codecs(crate::video::VP9);
        a.offer_video(bi, Some(What::Window));
        // Even if it asks.
        b.set_shows_video(ai, true);
        contract::pump(&mut a, &mut b, 400);
        assert_eq!(a.peer_video_codecs(bi), 0);
        assert!(a.peer_is_before_video(bi) && !b.peer_is_before_video(ai));
        assert!(!a.peer_shows_video(bi));
        // A ping from before video (it ends after the name) means none too.
        assert!(a.peer_wants_sound(bi), "sound is as before");
        // Not said about one that's only quiet for now.
        let p = a.peers.get_mut(&bi).unwrap();
        p.new_session();
        assert!(!a.peer_is_before_video(bi));
    }

    #[test]
    fn unlocked_and_unasked_video_is_refused() {
        let (mut a, mut b) = video_pair(0);
        let (ai, bi) = (a.id(), b.id());
        let mut v = VideoOut::new(1, 5_000_000, 5_000_000);
        v.push(1, picture(0, true, 1000, 1));
        let body = v.packets(1).remove(0);
        // Locked, but b doesn't show a's video.
        let p = a.peers.get_mut(&bi).unwrap();
        let pkt = seal(ai, p, Kind::Video, &body).unwrap();
        let from = a.sock.local_addr().unwrap();
        b.handle(from, &pkt);
        assert!(b.take_video(ai).is_none());
        // Shown, but not locked: refused, also with sound unlocked on both.
        b.set_shows_video(ai, true);
        a.set_lock_sound(false);
        b.set_lock_sound(false);
        assert!(settle_udp(&mut a, &mut b, |a, b| {
            a.sound_locked(bi) == Some(false) && b.sound_locked(ai) == Some(false)
        }));
        let refused = b.totals().refused;
        b.handle(from, &packet(ai, Kind::Video, &body));
        b.handle(from, &packet(ai, Kind::VideoReport, &body));
        assert_eq!(b.totals().refused, refused + 2);
        assert!(b.take_video(ai).is_none());
        // Locked and shown: taken.
        let p = a.peers.get_mut(&bi).unwrap();
        let pkt = seal(ai, p, Kind::Video, &body).unwrap();
        b.handle(from, &pkt);
        assert!(b.take_video(ai).is_some());
    }

    /// Two PCs whose clocks differ, sound and video together at real speed:
    /// every frame comes, sound loses nothing, and each picture is due
    /// when the sound recorded with it plays.
    #[test]
    fn sound_and_video_stay_whole_and_in_step() {
        for skew in [0, 3_600_000_000, -86_400_000_000] {
            let (mut a, mut b) = video_pair(skew);
            let (ai, bi) = (a.id(), b.id());
            a.offer_video(bi, Some(What::Screen));
            b.set_shows_video(ai, true);
            assert!(settle_udp(&mut a, &mut b, |a, b| {
                a.peer_shows_video(bi) && a.peer_wants_sound(bi) && b.clock_offset_us(ai).is_some()
            }));
            a.start_video(bi, 20_000_000, 20_000_000);
            let t0 = now_us();
            let (mut seq, mut n, mut frames, mut played, mut worst) =
                (0u32, 0u32, 0u32, 0u32, 0i64);
            while now_us() - t0 < 1_500_000 {
                let t = now_us() - t0;
                while (seq as u64) * BLOCK_US <= t {
                    a.send(bi, &demo_block(seq, a.clock())).unwrap();
                    seq += 1;
                }
                if (n as u64) * 16_667 <= t {
                    let key = a.video_out(bi).unwrap().take_key_request();
                    let at = a.clock();
                    assert_eq!(a.send_video(bi, picture(n, key, 40_000, at)), Ok(true));
                    n += 1;
                }
                a.poll();
                b.poll();
                let now = b.clock();
                while played as u64 * BLOCK_US <= t {
                    if let Some(s) = b.play(ai, now) {
                        assert_eq!(s.samples, demo_block(s.seq, 0).samples);
                    }
                    played += 1;
                }
                while let Some((f, at)) = b.take_video(ai) {
                    frames += 1;
                    if t > 800_000 {
                        let here = f.captured_us as i64 - b.clock_offset_us(ai).unwrap();
                        let sound = b.peers[&ai].buffer.delay_now as i64;
                        worst = worst.max((at as i64 - here - sound).abs());
                    }
                }
                std::thread::sleep(std::time::Duration::from_micros(500));
            }
            let s = b.stats(ai);
            assert!(frames + 5 >= n && n > 80, "{frames} of {n}");
            assert_eq!((s.lost, s.late), (0, 0), "sound was hurt: {s:?}");
            assert!(worst < 60_000, "{worst} µs apart with clocks {skew} apart");
        }
    }

    /// Video that comes later than its sound: the sound waits for it a bit,
    /// and stops waiting once the video is gone.
    #[test]
    fn sound_waits_a_little_for_slow_video() {
        let mut p = Peer::new(
            PeerInfo {
                id: LinkId::random(),
                name: String::new(),
                address: String::new(),
                state: PeerState::Paired,
            },
            "127.0.0.1:1".parse().unwrap(),
        );
        let mut o = VideoOut::new(1, 5_000_000, 5_000_000);
        let base = 10_000_000;
        // Sound takes 5 ms, a picture 70 ms until it's whole.
        for (seq, ms) in (0u32..).zip((0..60_000u64).step_by(5)) {
            let now = base + ms * 1000;
            p.buffer
                .push_at(demo_block(seq, now - 5000), Some((now, 0)));
            p.buffer.play(now, 0);
            if ms % 20 == 0 && ms < 20_000 {
                o.push(now, picture(0, ms == 0, 500, now - 70_000));
                for b in o.packets(now) {
                    p.video_in.packet(now, &b, Some(0));
                }
                p.video_in.take();
            }
            p.keep_in_step(now);
            if ms == 19_000 {
                let d = p.buffer.delay_now;
                assert!((50_000.0..100_000.0).contains(&d), "{d}");
            }
        }
        assert!(p.buffer.delay_now < 25_000.0, "{}", p.buffer.delay_now);
        assert_eq!(p.buffer.stats.lost, 0);
    }

    /// A PC that's busy for a few seconds now and then (packing a larger
    /// picture once more, say) sends pictures late in between: the sound
    /// neither follows each time nor stops for it.
    #[test]
    fn sound_doesnt_follow_every_slow_spell_of_the_video() {
        let mut p = Peer::new(
            PeerInfo {
                id: LinkId::random(),
                name: String::new(),
                address: String::new(),
                state: PeerState::Paired,
            },
            "127.0.0.1:1".parse().unwrap(),
        );
        let mut o = VideoOut::new(1, 5_000_000, 5_000_000);
        let base = 10_000_000;
        let (mut most, mut pauses) = (0f64, 0);
        for (seq, ms) in (0u32..).zip((0..90_000u64).step_by(5)) {
            let now = base + ms * 1000;
            p.buffer
                .push_at(demo_block(seq, now - 5000), Some((now, 0)));
            if p.buffer.play(now, 0).is_none() && ms > 1000 {
                pauses += 1;
            }
            if ms % 20 == 0 {
                // Four slow seconds in every twenty.
                let late = if ms % 20_000 > 16_000 {
                    160_000
                } else {
                    20_000
                };
                o.push(now, picture(0, ms == 0, 500, now - late));
                for b in o.packets(now) {
                    p.video_in.packet(now, &b, Some(0));
                }
                p.video_in.take();
            }
            p.keep_in_step(now);
            if ms > 1000 {
                most = most.max(p.buffer.delay_now);
            }
        }
        assert_eq!(pauses, 0, "the sound paused");
        assert!(most < 40_000.0, "{most}");
    }
}
