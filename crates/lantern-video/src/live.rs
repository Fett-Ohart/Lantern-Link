// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Live video on one PC: a thread that takes pictures from a screen, window
//! or camera and packs them ([`Sending`]), and one that unpacks what came
//! and keeps it ready to show at the right moment ([`Showing`]).
//!
//! Neither touches the network: the app's engine moves packed pictures
//! between these and `UdpLink` on its own thread, so sound is never held up
//! by a big picture.

use crate::av1::Av1Unpacker;
use crate::card::Helper;
use crate::pixels::{Format, MAX_H, MAX_W, Picture, Source, Turner, fit, to_screen};
use crate::plan::{Planner, Wish, most_bps};
use crate::vp9::{Vp9Packer, Vp9Unpacker};
use crate::{Packer, Unpacker, threads};
use lantern_link::link_api::now_us;
use lantern_link::video::{AV1, Packed, VP9};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// One picture just taken, in memory of its own.
#[derive(Default)]
pub struct Taken {
    pub format: Option<Format>,
    pub w: usize,
    pub h: usize,
    pub stride: usize,
    pub data: Vec<u8>,
    /// When it was taken (`now_us`), or 0 for "just now".
    pub at_us: u64,
}

/// What looking for a new picture gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// A new picture is in `Taken`.
    New,
    /// Nothing changed.
    Same,
    /// The screen, window or camera went away, or the person stopped it in
    /// the desktop's own controls.
    Gone,
}

/// Something pictures can be taken from.
pub trait Eye: Send {
    /// Wait up to `wait` for a new picture.
    fn look(&mut self, out: &mut Taken, wait: Duration) -> Look;

    /// Nobody watches: take no pictures at all (stop the camera, pause the
    /// screen) until the next `look`, wait about `wait`, and say whether
    /// it's still there.
    fn rest(&mut self, wait: Duration) -> bool;

    /// After `Look::Gone`: why, in plain words, when more is known than that
    /// it went away.
    fn why(&self) -> Option<String> {
        None
    }

    /// It's a window that is minimized, so it has no new pictures.
    fn hidden(&self) -> bool {
        false
    }
}

/// What to call each screen in a list, from where it is (left, top, width,
/// height) and whether it's the main one: "Screen 2 (right), 1920 x 1080".
pub fn screen_names(all: &[([i32; 4], bool)]) -> Vec<String> {
    let side = |a: &[i32; 4], b: &[i32; 4]| {
        let past = |i: usize| a[i] >= b[i].saturating_add(b[i + 2]);
        let before = |i: usize| b[i] >= a[i].saturating_add(a[i + 2]);
        match () {
            () if before(0) => "left",
            () if past(0) => "right",
            () if before(1) => "above",
            () if past(1) => "below",
            () => "",
        }
    };
    let name = |(n, (at, main)): (usize, &([i32; 4], bool))| {
        let (w, h) = (at[2], at[3]);
        if all.len() == 1 {
            return format!("Your screen, {w} x {h}");
        }
        let where_ = if all.len() == 2 {
            side(at, &all[1 - n].0)
        } else {
            ""
        };
        let words = [if *main { "main" } else { "" }, where_];
        let words: Vec<_> = words.into_iter().filter(|w| !w.is_empty()).collect();
        if words.is_empty() {
            format!("Screen {}, {w} x {h}", n + 1)
        } else {
            format!("Screen {} ({}), {w} x {h}", n + 1, words.join(", "))
        }
    };
    all.iter().enumerate().map(name).collect()
}

/// Opens an [`Eye`]. Runs on the sending thread, so it may wait for the
/// person to pick a screen. `stop` says the person gave up meanwhile.
pub type OpenEye = Box<dyn FnOnce(&AtomicBool) -> Result<Box<dyn Eye>, Trouble> + Send>;

/// Why video can't be taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// The person closed the picker: nothing to say.
    Cancelled,
    /// In plain words.
    Why(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendState {
    /// Waiting for the picker or the camera.
    Opening,
    On,
    /// It ended, by itself or because it couldn't start.
    Ended(Trouble),
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct SendShared {
    stop: AtomicBool,
    /// The other PC shows it.
    wanted: AtomicBool,
    key: AtomicBool,
    bps: AtomicU32,
    backlog_ms: AtomicU32,
    /// The other PC can't unpack this much.
    slow: AtomicBool,
    hidden: AtomicBool,
    /// The formats the other PC can show.
    codecs: AtomicU8,
    /// The format going out now.
    codec: AtomicU8,
    wish: Mutex<Wish>,
    state: Mutex<SendState>,
    out: Mutex<VecDeque<Packed>>,
    /// Size and pictures a second going out now, and whether that's less
    /// than what was asked for.
    now: Mutex<(usize, usize, u32, bool)>,
    /// The size of what's shown itself.
    whole: Mutex<(usize, usize)>,
}

/// Packed pictures waiting for the engine: more means it's stuck.
const MAX_OUT: usize = 8;
/// While more than this waits to go out, pictures are skipped.
const FULL_MS: u32 = 120;
/// A still picture is sent again this often, so the other PC knows it's
/// still there.
const STILL_US: u64 = 400_000;
/// After the last change, this many more go out to sharpen the picture.
const SHARPEN: u32 = 12;

/// Video being taken and packed, for one PC. Dropping it stops it.
pub struct Sending {
    s: Arc<SendShared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Sending {
    /// `card` packs AV1 when it can and the other PC reads it.
    pub fn start(open: OpenEye, wish: Wish, card: Option<Arc<Helper>>) -> Sending {
        let s = Arc::new(SendShared {
            stop: AtomicBool::new(false),
            wanted: AtomicBool::new(false),
            key: AtomicBool::new(true),
            bps: AtomicU32::new(0),
            backlog_ms: AtomicU32::new(0),
            slow: AtomicBool::new(false),
            hidden: AtomicBool::new(false),
            codecs: AtomicU8::new(VP9),
            codec: AtomicU8::new(VP9),
            wish: Mutex::new(wish),
            state: Mutex::new(SendState::Opening),
            out: Mutex::new(VecDeque::new()),
            now: Mutex::new((0, 0, 0, false)),
            whole: Mutex::new((0, 0)),
        });
        let t = s.clone();
        let thread = std::thread::Builder::new()
            .name("lantern-video-out".into())
            .spawn(move || {
                lantern_link::turns::take(lantern_link::turns::Turn::Video);
                let end = match open(&t.stop) {
                    Ok(eye) => {
                        *lock(&t.state) = SendState::On;
                        send_loop(&t, eye, card)
                    }
                    Err(e) => e,
                };
                *lock(&t.state) = SendState::Ended(end);
            })
            .ok();
        if thread.is_none() {
            *lock(&s.state) = SendState::Ended(Trouble::Why(
                "This PC couldn't start sending video. Try again in a moment.".into(),
            ));
        }
        Sending { s, thread }
    }

    pub fn state(&self) -> SendState {
        lock(&self.s.state).clone()
    }

    /// Someone watches a window that is minimized now.
    pub fn hidden(&self) -> bool {
        self.s.hidden.load(Relaxed)
    }

    /// Another quality, from the next picture on.
    pub fn set_wish(&self, w: Wish) {
        *lock(&self.s.wish) = w;
    }

    /// Whether the other PC shows it: only then are pictures packed.
    pub fn set_wanted(&self, on: bool) {
        if on && !self.s.wanted.swap(on, Relaxed) {
            self.s.key.store(true, Relaxed);
        }
        if !on && self.s.wanted.swap(on, Relaxed) {
            lock(&self.s.out).clear();
        }
    }

    /// Whether it's being read and packed now.
    pub fn wanted(&self) -> bool {
        self.s.wanted.load(Relaxed)
    }

    /// The next picture starts afresh.
    pub fn want_key(&self) {
        self.s.key.store(true, Relaxed);
    }

    /// How the connection does (from `VideoOut`).
    pub fn set_room(&self, bps: u32, backlog_ms: u32) {
        self.s.bps.store(bps, Relaxed);
        self.s.backlog_ms.store(backlog_ms, Relaxed);
    }

    /// Whether the other PC falls behind unpacking.
    pub fn set_slow(&self, slow: bool) {
        self.s.slow.store(slow, Relaxed);
    }

    /// The formats the other PC can show, from the next picture on.
    pub fn set_codecs(&self, codecs: u8) {
        self.s.codecs.store(codecs, Relaxed);
    }

    /// The format going out.
    pub fn codec(&self) -> u8 {
        self.s.codec.load(Relaxed)
    }

    /// The next packed picture, if one is ready.
    pub fn take(&self) -> Option<Packed> {
        lock(&self.s.out).pop_front()
    }

    /// Width, height and pictures a second going out, and whether that's
    /// less than asked for because of the connection or this PC.
    pub fn now(&self) -> (usize, usize, u32, bool) {
        *lock(&self.s.now)
    }

    /// Width and height of the screen, window or camera itself: the picture
    /// never gets larger. 0 until it's known.
    pub fn whole(&self) -> (usize, usize) {
        *lock(&self.s.whole)
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.s.stop.store(true, Relaxed);
        // The picker may take a moment to close: not waited for.
        if self.state() != SendState::Opening
            && let Some(t) = self.thread.take()
        {
            let _ = t.join();
        }
    }
}

/// The packer in use and what it was made for.
struct Using {
    packer: Box<dyn Packer>,
    size: (usize, usize),
    fps: u32,
    text: bool,
    /// AV1 was allowed when it was chosen.
    av1: bool,
}

fn send_loop(s: &SendShared, mut eye: Box<dyn Eye>, card: Option<Arc<Helper>>) -> Trouble {
    let gone = |eye: &dyn Eye| {
        Trouble::Why(eye.why().unwrap_or_else(|| {
            "What you were showing was closed or stopped, so the video stopped.".into()
        }))
    };
    let (mut taken, mut turner, mut pic) =
        (Taken::default(), Turner::default(), Picture::default());
    let mut packer: Option<Using> = None;
    let mut wish = *lock(&s.wish);
    let mut planner = Planner::new(wish, s.bps.load(Relaxed).max(1));
    let (mut have, mut fresh) = (false, false);
    let mut extra = 0u32;
    let (mut next, mut last_sent, mut set_bps) = (now_us(), 0u64, 0u32);
    let mut failures = 0u32;
    while !s.stop.load(Relaxed) {
        if !s.wanted.load(Relaxed) {
            // Nobody watches: nothing is read, and what was is let go.
            if !eye.rest(Duration::from_millis(50)) {
                return gone(eye.as_ref());
            }
            s.hidden.store(false, Relaxed);
            (taken, have, fresh) = (Taken::default(), false, false);
            planner = Planner::new(wish, s.bps.load(Relaxed).max(1));
            continue;
        }
        let asked = *lock(&s.wish);
        if asked != wish {
            wish = asked;
            planner = Planner::new(wish, s.bps.load(Relaxed).max(1));
        }
        let plan = planner.plan();
        let frame_us = 1_000_000 / plan.fps.max(1) as u64;
        // Take whatever is new until it's time for the next picture, so the
        // one sent is the newest.
        let now = now_us();
        let wait = next.saturating_sub(now);
        match eye.look(&mut taken, Duration::from_micros(wait.max(1000))) {
            Look::Gone => return gone(eye.as_ref()),
            Look::New => {
                (have, fresh) = (true, true);
                extra = SHARPEN;
            }
            Look::Same => {}
        }
        s.hidden.store(eye.hidden(), Relaxed);
        let now = now_us();
        if now + 500 < next {
            // It answered early: don't spin.
            std::thread::sleep(Duration::from_micros((next - now).min(2000)));
            continue;
        }
        // Keep the beat, but never try to catch up on missed ones.
        next = if now > next + 2 * frame_us {
            now + frame_us
        } else {
            next + frame_us
        };
        let key = s.key.load(Relaxed);
        let still = now.saturating_sub(last_sent) >= STILL_US;
        if !have
            || !(fresh || key || extra > 0 || still)
            || s.backlog_ms.load(Relaxed) > FULL_MS
            || lock(&s.out).len() >= MAX_OUT
        {
            continue;
        }
        let at = if fresh && taken.at_us != 0 && taken.at_us <= now {
            taken.at_us.max(now.saturating_sub(100_000))
        } else {
            now
        };
        if !fresh && extra > 0 {
            extra -= 1;
        }
        // A screen on its side or a tall window gets as much, turned.
        let within = |max: (usize, usize)| {
            let turned = taken.h > taken.w;
            fit(taken.w, taken.h, if turned { (max.1, max.0) } else { max })
        };
        let size = within(plan.max);
        // (A smaller limit changes nothing for a screen that's small itself.)
        let less = size != within(wish.max) || plan.fps < wish.fps;
        let bps = s.bps.load(Relaxed).max(100_000);
        let mut begun = now_us();
        let text = wish.sharp;
        // VP9 goes on while the card is still looked for or checked.
        let av1 = s.codecs.load(Relaxed) & AV1 != 0
            && card
                .as_ref()
                .is_some_and(|c| c.ready(size, plan.fps, bps, text));
        if packer
            .as_ref()
            .is_none_or(|u| u.size != size || u.text != text || u.av1 != av1)
        {
            packer = card
                .as_ref()
                .filter(|_| av1)
                .and_then(|c| c.packer(size, plan.fps, bps, text))
                .or_else(|| {
                    Vp9Packer::new(size.0, size.1, plan.fps, bps, threads(), text)
                        .map(|p| Box::new(p) as Box<dyn Packer>)
                })
                .map(|packer| Using {
                    av1: packer.codec() == AV1,
                    packer,
                    size,
                    fps: plan.fps,
                    text,
                });
            set_bps = bps;
            begun = now_us();
        }
        let turned = taken.format.is_some_and(|format| {
            turner.turn(
                Source {
                    format,
                    w: taken.w,
                    h: taken.h,
                    stride: taken.stride,
                    data: &taken.data,
                },
                size,
                &mut pic,
            )
        });
        let packed = match packer.as_mut() {
            Some(u) if turned => {
                if u.fps != plan.fps || set_bps.abs_diff(bps) > set_bps / 20 {
                    u.packer.set_speed(bps, plan.fps);
                    (u.fps, set_bps) = (plan.fps, bps);
                }
                let ticks = if last_sent == 0 {
                    1
                } else {
                    ((now - last_sent + frame_us / 2) / frame_us).clamp(1, 1000) as u32
                };
                let codec = u.packer.codec();
                u.packer.pack(&pic, ticks, key).map(|p| (codec, p))
            }
            _ => None,
        };
        let Some((codec, (data, is_key))) = packed else {
            // A picture that couldn't be packed: start afresh, and stop when
            // it keeps failing.
            if turned
                && packer.is_some_and(|u| u.packer.codec() == AV1)
                && let Some(c) = &card
            {
                c.failed();
            }
            packer = None;
            failures += 1;
            if failures > 30 {
                return Trouble::Why(
                    "This PC couldn't turn that picture into video, so it stopped.".into(),
                );
            }
            continue;
        };
        failures = 0;
        fresh = false;
        last_sent = now;
        if is_key {
            s.key.store(false, Relaxed);
        }
        s.codec.store(codec, Relaxed);
        lock(&s.out).push_back(Packed {
            codec,
            key: is_key,
            captured_us: at,
            data,
        });
        let took = now_us() - begun;
        if !(s.slow.load(Relaxed) && planner.watcher_slow(now)) {
            planner.look(now, bps, took);
        }
        *lock(&s.now) = (size.0, size.1, plan.fps, less);
        *lock(&s.whole) = (taken.w, taken.h);
    }
    Trouble::Cancelled
}

/// The video formats this PC can show, to tell the others.
pub fn readable() -> u8 {
    VP9 | AV1
}

/// The top speed to allow for a wish.
pub fn top_speed(w: Wish) -> u32 {
    most_bps(w)
}

/// A picture ready to show: four-byte pixels, blue first.
#[derive(Debug, Default, PartialEq)]
pub struct Shot {
    /// Goes up by one per picture.
    pub n: u64,
    pub w: usize,
    pub h: usize,
    pub pixels: Vec<u8>,
}

#[derive(Default)]
struct ShowQueue {
    /// Packed pictures and when to show them.
    waiting: VecDeque<(Packed, u64)>,
    ready: VecDeque<(u64, Arc<Shot>)>,
    current: Option<Arc<Shot>>,
    /// Pictures shown before, their memory used again.
    spare: Vec<Arc<Shot>>,
    /// Since when too many wait to be unpacked (0: they don't).
    behind: u64,
    /// It gave up on pictures for that, until this time a reason to say so.
    slow_until: u64,
    /// What comes is no use before a key frame.
    need_key: bool,
    stop: bool,
}

impl ShowQueue {
    /// Whether another picture may be unpacked.
    fn room(&self) -> bool {
        let bytes: usize = self.ready.iter().map(|(_, s)| s.pixels.len()).sum();
        self.ready.len() < 2 || (self.ready.len() < MAX_AHEAD && bytes < MAX_READY_BYTES)
    }

    /// Go on to the next picture if it's due by `now`.
    fn pass(&mut self, now: u64) -> bool {
        if self.ready.front().is_none_or(|(due, _)| *due > now) {
            return false;
        }
        let shot = self.ready.pop_front().map(|(_, s)| s);
        if let Some(old) = std::mem::replace(&mut self.current, shot)
            && self.spare.len() < 3
            && old.pixels.capacity() <= MAX_SPARE_BYTES
        {
            self.spare.push(old);
        }
        true
    }
}

struct ShowShared {
    q: Mutex<ShowQueue>,
    more: Condvar,
    broken: AtomicBool,
    n: std::sync::atomic::AtomicU64,
}

/// Unpacked pictures kept ready ahead of time: this many, and no more than
/// two once they take this much memory together (an 8K picture is 133 MB).
const MAX_AHEAD: usize = 12;
const MAX_READY_BYTES: usize = 200 << 20;
/// This many waiting to be unpacked for this long means that it falls
/// behind; this late, it starts over.
const BEHIND: usize = 8;
const BEHIND_US: u64 = 400_000;
const TOO_LATE_US: u64 = 400_000;
const TOO_LATE: usize = 15;
/// Memory kept to use again, for each picture: 4K and smaller.
const MAX_SPARE_BYTES: usize = 40 << 20;

/// Video that comes from one PC, unpacked and ready to show. Dropping it
/// stops it.
pub struct Showing {
    s: Arc<ShowShared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Default for Showing {
    fn default() -> Self {
        Self::start()
    }
}

impl Showing {
    pub fn start() -> Showing {
        let s = Arc::new(ShowShared {
            q: Mutex::new(ShowQueue::default()),
            more: Condvar::new(),
            broken: AtomicBool::new(false),
            n: std::sync::atomic::AtomicU64::new(0),
        });
        let t = s.clone();
        let thread = std::thread::Builder::new()
            .name("lantern-video-in".into())
            .spawn(move || {
                lantern_link::turns::take(lantern_link::turns::Turn::Video);
                show_loop(&t)
            })
            .ok();
        Showing { s, thread }
    }

    /// A packed picture that came, to be shown at `due` (`now_us`).
    pub fn push(&self, p: Packed, due: u64) {
        let now = now_us();
        let mut q = lock(&self.s.q);
        // Many at once after a break in the network are soon unpacked; it's
        // different when there have been too many for a while.
        let behind = q.behind != 0 && now.saturating_sub(q.behind) > 250_000;
        let late = q
            .waiting
            .front()
            .is_some_and(|(_, due)| *due + TOO_LATE_US < now);
        if q.waiting.len() > 60 || (behind && late && q.waiting.len() > TOO_LATE) {
            if behind {
                q.slow_until = now + 1_000_000;
            }
            // Can't keep up at all: start over from a key frame.
            q.waiting.clear();
            q.need_key = true;
            self.s.broken.store(true, Relaxed);
        }
        if q.need_key && !p.key {
            return;
        }
        q.need_key = false;
        q.waiting.push_back((p, due));
        drop(q);
        self.s.more.notify_one();
    }

    /// True (once) when a fresh start is needed.
    pub fn take_broken(&self) -> bool {
        self.s.broken.swap(false, Relaxed)
    }

    /// Whether this PC falls behind: pictures come faster than it unpacks
    /// them, for a while already.
    pub fn slow(&self) -> bool {
        let q = lock(&self.s.q);
        let now = now_us();
        now < q.slow_until || (q.behind != 0 && now.saturating_sub(q.behind) > BEHIND_US)
    }

    /// The picture to show at `now` (`now_us`); `None` before the first.
    pub fn picture(&self, now: u64) -> Option<Arc<Shot>> {
        let mut q = lock(&self.s.q);
        while q.pass(now) {}
        q.current.clone()
    }

    /// Pictures unpacked so far.
    pub fn count(&self) -> u64 {
        self.s.n.load(Relaxed)
    }
}

impl Drop for Showing {
    fn drop(&mut self) {
        let mut q = lock(&self.s.q);
        q.stop = true;
        q.waiting.clear();
        drop(q);
        self.s.more.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn show_loop(s: &ShowShared) {
    let mut unpacker: Option<(u8, Box<dyn Unpacker>)> = None;
    let mut pic = Picture::default();
    let mut last_shown = 0;
    loop {
        let (packed, due, spare, hurry) = {
            let mut q = lock(&s.q);
            loop {
                if q.stop {
                    return;
                }
                // Full is a matter of showing them, not of unpacking.
                if q.waiting.len() <= BEHIND || !q.room() {
                    q.behind = 0;
                } else if q.behind == 0 {
                    q.behind = now_us();
                }
                if q.room()
                    && let Some((p, due)) = q.waiting.pop_front()
                {
                    // One nobody holds any more.
                    let free = q
                        .spare
                        .iter()
                        .position(|a| Arc::strong_count(a) == 1)
                        .map(|i| q.spare.swap_remove(i));
                    break (p, due, free, !q.waiting.is_empty());
                }
                // With nobody looking (the window is hidden), pictures go by
                // all the same once they're late.
                let late = now_us().saturating_sub(1_000_000);
                if q.pass(late) {
                    continue;
                }
                q = s
                    .more
                    .wait_timeout(q, Duration::from_millis(20))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        };
        // The other PC may change to another format, always with a key frame.
        if unpacker.as_ref().is_none_or(|(c, _)| *c != packed.codec) {
            unpacker = match packed.codec {
                VP9 => Vp9Unpacker::new(threads()).map(|u| Box::new(u) as Box<dyn Unpacker>),
                AV1 => Av1Unpacker::new(threads()).map(|u| Box::new(u) as Box<dyn Unpacker>),
                _ => None,
            }
            .map(|u| (packed.codec, u));
        }
        let good = unpacker
            .as_mut()
            .is_some_and(|(_, u)| match u.unpack(&packed.data, &mut pic) {
                Ok(shown) => {
                    // Too late to be seen, with newer ones waiting: only
                    // some of those are worth the work.
                    let now = now_us();
                    let skip = hurry && due + 50_000 < now && now - last_shown < 100_000;
                    if shown && !skip && pic.w <= MAX_W && pic.h <= MAX_H {
                        last_shown = now;
                        let mut shot = spare
                            .and_then(|a| Arc::try_unwrap(a).ok())
                            .unwrap_or_default();
                        to_screen(&pic, &mut shot.pixels);
                        (shot.w, shot.h) = (pic.w, pic.h);
                        shot.n = s.n.fetch_add(1, Relaxed) + 1;
                        lock(&s.q).ready.push_back((due, Arc::new(shot)));
                    }
                    true
                }
                Err(_) => false,
            });
        if !good {
            // What follows builds on this one: no use without a key frame.
            let mut q = lock(&s.q);
            while q.waiting.front().is_some_and(|(p, _)| !p.key) {
                q.waiting.pop_front();
            }
            if q.waiting.is_empty() {
                s.broken.store(true, Relaxed);
            }
            drop(q);
            unpacker = None;
        }
    }
}

/// A made-up moving picture, for tests and for trying the app without
/// showing anything real.
pub struct Pretend {
    pub w: usize,
    pub h: usize,
    pub fps: u32,
    t: u64,
    begun: u64,
}

impl Pretend {
    pub fn new(w: usize, h: usize, fps: u32) -> Pretend {
        Pretend {
            w,
            h,
            fps,
            t: 0,
            begun: now_us(),
        }
    }

    /// Picture number `t`: a gradient with a bright square crossing it.
    pub fn draw(&self, t: u64, out: &mut Vec<u8>) {
        let (w, h) = (self.w, self.h);
        out.resize(w * h * 4, 0);
        let (sx, sy) = Self::square(w, h, t);
        for (y, row) in out.chunks_exact_mut(w * 4).enumerate() {
            let inside = (sy..sy + h / 5).contains(&y);
            for (x, p) in row.chunks_exact_mut(4).enumerate() {
                p.copy_from_slice(&if inside && (sx..sx + w / 5).contains(&x) {
                    [40, 200, 250, 0]
                } else {
                    [(x * 255 / w) as u8, (y * 255 / h) as u8, 90, 0]
                });
            }
        }
    }

    /// Where the square is in picture `t`.
    pub fn square(w: usize, h: usize, t: u64) -> (usize, usize) {
        let t = t as usize;
        ((t * 7) % (w - w / 5), (t * 3) % (h - h / 5))
    }
}

impl Eye for Pretend {
    fn rest(&mut self, wait: Duration) -> bool {
        std::thread::sleep(wait);
        true
    }

    fn look(&mut self, out: &mut Taken, wait: Duration) -> Look {
        let due = self.begun + self.t * 1_000_000 / self.fps as u64;
        let now = now_us();
        if due > now + wait.as_micros() as u64 {
            std::thread::sleep(wait);
            return Look::Same;
        }
        if due > now {
            std::thread::sleep(Duration::from_micros(due - now));
        }
        // Pictures missed meanwhile are skipped, like a real screen's.
        self.t = (now_us() - self.begun) * self.fps as u64 / 1_000_000;
        let mut data = std::mem::take(&mut out.data);
        self.draw(self.t, &mut data);
        *out = Taken {
            format: Some(Format::Bgrx),
            w: self.w,
            h: self.h,
            stride: self.w * 4,
            data,
            at_us: now_us(),
        };
        self.t += 1;
        Look::New
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lantern_link::link_api::*;
    use lantern_link::link_udp::UdpLink;
    use lantern_link::video::What;

    const HD: Wish = Wish {
        max: (1280, 720),
        fps: 60,
        sharp: false,
    };

    fn pretend(w: usize, h: usize) -> OpenEye {
        Box::new(move |_| Ok(Box::new(Pretend::new(w, h, 60)) as Box<dyn Eye>))
    }

    fn paired() -> (UdpLink, UdpLink) {
        let mut a = UdpLink::new("Desk PC", "127.0.0.1:0").unwrap();
        let mut b = UdpLink::new("Stream PC", "127.0.0.1:0").unwrap();
        a.set_video_codecs(VP9);
        b.set_video_codecs(VP9);
        let settle = |a: &mut UdpLink, b: &mut UdpLink, f: &dyn Fn(&UdpLink, &UdpLink) -> bool| {
            for _ in 0..500 {
                a.poll();
                b.poll();
                if f(a, b) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            panic!("the two copies didn't get there");
        };
        let (ai, bi) = (a.id(), b.id());
        a.introduce(&b.address()).unwrap();
        settle(&mut a, &mut b, &|a, b| {
            a.peer(bi).is_some() && b.peer(ai).is_some()
        });
        let code = a.start_pairing(bi).unwrap();
        settle(&mut a, &mut b, &|_, b| {
            b.peer(ai).unwrap().state == PeerState::WaitingForCode
        });
        b.enter_code(ai, &code).unwrap();
        settle(&mut a, &mut b, &|a, b| {
            a.peer_wants_sound(bi) && b.peer_wants_sound(ai)
        });
        (a, b)
    }

    /// The whole way: taken, packed, sent over the network with sound beside
    /// it, unpacked and shown, looking right and moving.
    #[test]
    fn screens_are_told_apart_by_where_they_are() {
        let at = |x, y| [x, y, 1920, 1080];
        assert_eq!(
            screen_names(&[(at(0, 0), true)]),
            ["Your screen, 1920 x 1080"]
        );
        assert_eq!(
            screen_names(&[(at(1920, 200), true), (at(0, 0), false)]),
            [
                "Screen 1 (main, right), 1920 x 1080",
                "Screen 2 (left), 1920 x 1080"
            ]
        );
        assert_eq!(
            screen_names(&[(at(0, 0), false), (at(0, 1080), false)]),
            [
                "Screen 1 (above), 1920 x 1080",
                "Screen 2 (below), 1920 x 1080"
            ]
        );
        // The same picture on both, and three.
        assert_eq!(
            screen_names(&[(at(0, 0), false); 2])[1],
            "Screen 2, 1920 x 1080"
        );
        let three = [
            (at(0, 0), true),
            (at(1920, 0), false),
            (at(i32::MAX, 0), false),
        ];
        assert_eq!(screen_names(&three)[2], "Screen 3, 1920 x 1080");
    }

    #[test]
    fn a_moving_picture_gets_from_one_pc_to_the_other() {
        let (mut a, mut b) = paired();
        let (ai, bi) = (a.id(), b.id());
        let out = Sending::start(pretend(1280, 720), HD, None);
        let shown = Showing::start();
        a.offer_video(bi, Some(What::Screen));
        b.set_shows_video(ai, true);
        a.start_video(bi, 8_000_000, top_speed(HD));
        let t0 = now_us();
        let (mut seq, mut played) = (0u32, 0u64);
        let (mut seen, mut last) = (Vec::new(), 0);
        while now_us() - t0 < 4_000_000 {
            let t = now_us() - t0;
            while seq as u64 * BLOCK_US <= t {
                a.send(bi, &demo_block(seq, a.clock())).unwrap();
                seq += 1;
            }
            a.poll();
            let shows = a.peer_shows_video(bi);
            out.set_wanted(shows);
            if shows && a.video_out(bi).is_none() {
                a.start_video(bi, 8_000_000, top_speed(HD));
            }
            if let Some(v) = a.video_out(bi) {
                if v.take_key_request() {
                    out.want_key();
                }
                out.set_room(v.bps(), v.backlog_ms());
            }
            while let Some(p) = out.take() {
                a.send_video(bi, p).unwrap();
            }
            b.poll();
            while played * BLOCK_US <= t {
                b.play(ai, b.clock());
                played += 1;
            }
            while let Some((p, due)) = b.take_video(ai) {
                shown.push(p, due);
            }
            if shown.take_broken() {
                b.video_broken(ai);
            }
            if let Some(s) = shown.picture(now_us())
                && s.n != last
            {
                last = s.n;
                // The middle of the bright square, found by its colors.
                let mut at = (0usize, 0usize, 0usize);
                for (i, p) in s.pixels.chunks_exact(4).enumerate().step_by(7) {
                    if p[1] > 170 && p[2] > 200 && p[0] < 90 {
                        at = (at.0 + i % s.w, at.1 + i / s.w, at.2 + 1);
                    }
                }
                assert!(at.2 > 300, "no square in picture {last}");
                seen.push((s.w, s.h, at.0 / at.2, at.1 / at.2));
            }
            std::thread::sleep(Duration::from_micros(700));
        }
        // Slow test machines manage fewer; a real run is about 220.
        assert!(seen.len() > 30, "{} pictures", seen.len());
        let moved = seen.windows(2).filter(|p| p[0] != p[1]).count();
        assert!(
            moved * 10 > seen.len() * 9,
            "{moved} of {} moved",
            seen.len()
        );
        let s = b.stats(ai);
        assert_eq!(s.lost, 0, "sound was hurt: {s:?}");
        assert_eq!(out.state(), SendState::On);
        // Nobody watches any more: nothing more is packed.
        out.set_wanted(false);
        std::thread::sleep(Duration::from_millis(300));
        while out.take().is_some() {}
        std::thread::sleep(Duration::from_millis(300));
        assert!(out.take().is_none());
    }

    struct Still(u32);
    impl Eye for Still {
        fn rest(&mut self, wait: Duration) -> bool {
            std::thread::sleep(wait);
            self.0 = 0;
            true
        }
        fn look(&mut self, out: &mut Taken, wait: Duration) -> Look {
            std::thread::sleep(wait);
            self.0 += 1;
            if self.0 > 1 {
                return Look::Same;
            }
            Pretend::new(640, 360, 60).draw(0, &mut out.data);
            (out.format, out.w, out.h, out.stride) = (Some(Format::Bgrx), 640, 360, 2560);
            Look::New
        }
    }

    #[test]
    fn a_still_screen_costs_next_to_nothing() {
        let out = Sending::start(Box::new(|_| Ok(Box::new(Still(0)))), HD, None);
        out.set_room(8_000_000, 0);
        out.set_wanted(true);
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(10));
            while out.take().is_some() {}
        }
        let mut n = 0;
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(10));
            while let Some(p) = out.take() {
                assert!(!p.key);
                n += 1;
            }
        }
        assert!(
            (3..=7).contains(&n),
            "{n} pictures in two seconds, {:?}",
            out.now()
        );
        // A PC that starts to watch gets a whole picture at once.
        out.want_key();
        std::thread::sleep(Duration::from_millis(150));
        assert!(std::iter::from_fn(|| out.take()).any(|p| p.key));
    }

    #[test]
    fn it_stops_by_itself_when_the_source_goes_or_the_person_cancels() {
        struct Closes;
        impl Eye for Closes {
            fn rest(&mut self, _: Duration) -> bool {
                false
            }
            fn look(&mut self, _: &mut Taken, _: Duration) -> Look {
                Look::Gone
            }
        }
        let wait = |s: &Sending| {
            for _ in 0..200 {
                if let SendState::Ended(why) = s.state() {
                    return why;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("it never ended");
        };
        let gone = Sending::start(Box::new(|_| Ok(Box::new(Closes))), HD, None);
        assert!(matches!(wait(&gone), Trouble::Why(w) if w.contains("closed")));
        let no = Sending::start(Box::new(|_| Err(Trouble::Cancelled)), HD, None);
        assert_eq!(wait(&no), Trouble::Cancelled);
        // A picker left open doesn't hold up closing the app.
        let t = std::time::Instant::now();
        drop(Sending::start(
            Box::new(|stop| {
                while !stop.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(Trouble::Cancelled)
            }),
            HD,
            None,
        ));
        assert!(t.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn broken_video_asks_for_a_fresh_start_and_goes_on() {
        let out = Sending::start(pretend(320, 180), HD, None);
        out.set_room(3_000_000, 0);
        out.set_wanted(true);
        let shown = Showing::start();
        let next = |key: bool| {
            if key {
                out.want_key();
            }
            loop {
                if let Some(p) = out.take() {
                    if !key || p.key {
                        return p;
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        };
        shown.push(next(true), 0);
        shown.push(next(false), 0);
        std::thread::sleep(Duration::from_millis(300));
        assert!(shown.picture(now_us()).is_some());
        assert!(!shown.take_broken());
        let before = shown.count();
        let bad = Packed {
            codec: VP9,
            key: false,
            captured_us: 0,
            data: vec![0x55; 300],
        };
        shown.push(bad, 0);
        std::thread::sleep(Duration::from_millis(100));
        assert!(shown.take_broken());
        shown.push(next(true), 0);
        std::thread::sleep(Duration::from_millis(300));
        assert!(shown.count() > before);
        assert_eq!(shown.picture(now_us()).unwrap().w, 320);
    }

    #[test]
    fn huge_pictures_dont_fill_the_memory() {
        let mut q = ShowQueue::default();
        let shot = |w: usize, h: usize| {
            Arc::new(Shot {
                n: 1,
                w,
                h,
                pixels: vec![0; w * h * 4],
            })
        };
        while q.room() {
            q.ready.push_back((5, shot(1920, 1080)));
        }
        assert_eq!(q.ready.len(), 12, "plenty for a usual picture");
        q.ready.clear();
        while q.room() {
            q.ready.push_back((5, shot(7680, 4320)));
        }
        assert_eq!(q.ready.len(), 2);
        while q.pass(9) {}
        assert!(q.spare.is_empty(), "big ones aren't kept to use again");
    }

    #[test]
    fn nothing_is_read_while_nobody_watches() {
        struct Counts(Arc<AtomicU32>, Pretend);
        impl Eye for Counts {
            fn look(&mut self, out: &mut Taken, wait: Duration) -> Look {
                self.0.fetch_add(1, Relaxed);
                self.1.look(out, wait)
            }
            fn rest(&mut self, wait: Duration) -> bool {
                self.1.rest(wait)
            }
        }
        let n = Arc::new(AtomicU32::new(0));
        let c = n.clone();
        let out = Sending::start(
            Box::new(move |_| Ok(Box::new(Counts(c, Pretend::new(320, 180, 60))))),
            HD,
            None,
        );
        out.set_room(3_000_000, 0);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!((out.state(), n.load(Relaxed)), (SendState::On, 0));
        out.set_wanted(true);
        std::thread::sleep(Duration::from_millis(400));
        assert!(n.load(Relaxed) > 3);
        out.set_wanted(false);
        std::thread::sleep(Duration::from_millis(150));
        let was = n.load(Relaxed);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(n.load(Relaxed), was);
        out.set_wanted(true);
        std::thread::sleep(Duration::from_millis(400));
        while out.take().is_some_and(|p| !p.key) {}
        assert!(n.load(Relaxed) > was);
    }

    #[test]
    fn pictures_wait_for_their_moment() {
        let out = Sending::start(pretend(320, 180), HD, None);
        out.set_room(3_000_000, 0);
        out.set_wanted(true);
        let shown = Showing::start();
        let t = now_us();
        let mut n = 0;
        while n < 4 {
            match out.take() {
                Some(p) => {
                    shown.push(p, t + 1_000_000 + n * 100_000);
                    n += 1;
                }
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        std::thread::sleep(Duration::from_millis(400));
        assert!(shown.picture(t + 999_999).is_none());
        assert_eq!(shown.picture(t + 1_000_000).unwrap().n, 1);
        assert_eq!(shown.picture(t + 1_150_000).unwrap().n, 2);
        // Late to look: the newest one due, not each in turn.
        assert_eq!(shown.picture(t + 1_350_000).unwrap().n, 4);
    }

    /// Packed pictures from a pretend screen of this size.
    fn packed(w: usize, h: usize, wish: Wish, n: usize) -> Vec<Packed> {
        let out = Sending::start(pretend(w, h), wish, None);
        out.set_room(20_000_000, 0);
        out.set_wanted(true);
        let mut got = Vec::new();
        let t = now_us();
        while got.len() < n && now_us() - t < 20_000_000 {
            got.extend(out.take());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(out.state(), SendState::On);
        got
    }

    #[test]
    fn a_screen_on_its_side_keeps_its_size() {
        let wish = Wish {
            max: (1280, 540),
            ..HD
        };
        let p = packed(540, 960, wish, 1);
        let (mut u, mut pic) = (Vp9Unpacker::new(1).unwrap(), Picture::default());
        u.unpack(&p[0].data, &mut pic).unwrap();
        assert_eq!((pic.w, pic.h), (540, 960));
    }

    /// A PC that unpacks slower than pictures come says so, and shows new
    /// ones again soon instead of falling further behind.
    #[test]
    fn too_many_pictures_start_over_soon() {
        let all = packed(320, 180, HD, 40);
        let key = all[0].clone();
        assert!(key.key);
        let s = Showing::start();
        // All late already, and far more at once than any PC unpacks.
        let due = now_us() - 2_000_000;
        s.push(key.clone(), due);
        for _ in 0..30 {
            for p in &all[1..] {
                s.push(p.clone(), due);
            }
        }
        assert!(s.take_broken());
        // Nothing until a key frame comes.
        s.push(all[1].clone(), due);
        assert!(lock(&s.s.q).waiting.is_empty() || lock(&s.s.q).waiting[0].0.key);
        let n = s.count();
        s.push(key, now_us());
        let t = now_us();
        while s.count() == n && now_us() - t < 5_000_000 {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(s.count() > n);
    }
}
