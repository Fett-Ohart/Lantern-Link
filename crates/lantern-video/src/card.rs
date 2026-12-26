// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Packing AV1 on a graphics card, when this PC has one that can.
//!
//! Cards and their drivers differ, and some get it wrong. So nothing a card
//! packs goes out before a short check on this very PC, at the size about to
//! be used: it packs a few made-up pictures, Lantern Link unpacks them again
//! and compares, while VP9 on the processor goes on. A card that fails, is too slow or gives up later isn't
//! asked again until the app restarts, and VP9 on the processor goes on in
//! its place.

use crate::av1::{Av1Unpacker, grown, packed_size, with_size};
use crate::live::Pretend;
use crate::pixels::{Format, Picture, Source, Turner};
use crate::{Packer, Unpacker, threads};
use lantern_link::link_api::now_us;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A graphics card that may be able to pack AV1. Each system has its own.
pub trait Card: Send + Sync {
    /// Start packing at a size that is a multiple of
    /// `av1::STEP_W` x `av1::STEP_H`. The packer gives plain AV1: a temporal
    /// unit for each picture, with the sequence header before a key frame.
    /// An error says why not, for Report a problem: no names of people,
    /// files or windows in it.
    fn packer(
        &self,
        w: usize,
        h: usize,
        fps: u32,
        bps: u32,
        text: bool,
    ) -> Result<Box<dyn Packer>, String>;

    /// Whether this PC seems to have such a card, found without starting it.
    /// Asked once, on a thread of its own.
    fn there(&self) -> bool {
        true
    }

    /// Told before the card is started and once that and its check are over,
    /// so an app can notice next time that a driver took it down.
    fn trying(&self, _begins: bool) {}
}

type Size = (usize, usize);

/// What a check is for: the size a card packs, and whether it's sharp text,
/// which cards pack in other ways.
type Kind = (Size, bool);

#[derive(Default)]
struct Known {
    /// Why the card isn't used at all any more.
    off: Option<String>,
    /// How many us a picture took, or why the card isn't used for it.
    kinds: HashMap<Kind, Result<u64, String>>,
    checking: bool,
    /// How many are starting the card or checking it right now.
    trying: u32,
    failures: u32,
}

/// A card, and what's known about it.
pub struct Helper {
    card: Box<dyn Card>,
    there: AtomicBool,
    leaving: AtomicBool,
    known: Mutex<Known>,
}

/// After this many failures in the middle of video, or this many sizes that
/// didn't pass, the card is left alone.
const MOST_FAILURES: u32 = 3;

fn in_time(us: u64, fps: u32) -> bool {
    us <= 1_000_000 / fps.max(1) as u64
}

impl Helper {
    pub fn new(card: Box<dyn Card>) -> Arc<Helper> {
        let h = Arc::new(Helper {
            card,
            there: AtomicBool::new(false),
            leaving: AtomicBool::new(false),
            known: Mutex::default(),
        });
        let look = h.clone();
        let _ = std::thread::Builder::new()
            .name("lantern-video-card".into())
            .spawn(move || look.there.store(look.card.there(), Relaxed));
        h
    }

    /// This PC has a card that may help, so a switch for it makes sense.
    pub fn there(&self) -> bool {
        self.there.load(Relaxed)
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the card can be used for this. When that isn't known yet it's
    /// checked, on a thread of its own: the answer is no until that's over,
    /// so video goes on as VP9 meanwhile. Quick, to be asked every picture.
    pub fn ready(self: &Arc<Self>, size: Size, fps: u32, bps: u32, text: bool) -> bool {
        // Cards have a smallest size too, and VP9 does small ones with ease.
        let tiny = size.0 < 320 || size.1 < 180;
        if tiny || !self.there() || self.leaving.load(Relaxed) {
            return false;
        }
        let kind = (packed_size(size.0, size.1), text);
        let mut k = self.known();
        if k.off.is_some() {
            return false;
        }
        if let Some(r) = k.kinds.get(&kind) {
            return r.as_ref().is_ok_and(|us| in_time(*us, fps));
        }
        if !k.checking {
            let h = self.clone();
            k.checking = std::thread::Builder::new()
                .name("lantern-video-check".into())
                .spawn(move || h.check_kind(kind, size, fps, bps))
                .is_ok();
        }
        false
    }

    fn check_kind(&self, kind: Kind, size: Size, fps: u32, bps: u32) {
        if !self.try_it(true) {
            self.known().checking = false;
            return;
        }
        let r = self
            .make(size, fps, bps, kind.1)
            .and_then(|p| check(p, size, &self.leaving));
        self.try_it(false);
        let mut k = self.known();
        k.checking = false;
        if self.leaving.load(Relaxed) {
            return;
        }
        k.kinds.insert(kind, r);
        let bad = || k.kinds.values().filter_map(|r| r.as_ref().err());
        if bad().count() >= MOST_FAILURES as usize && k.kinds.values().all(|r| r.is_err()) {
            k.off = bad().next().cloned();
        }
    }

    /// The card is told when the first one begins and the last one ends.
    /// None begin once the app closes: then it says no.
    fn try_it(&self, begins: bool) -> bool {
        let mut k = self.known();
        if begins {
            if self.leaving.load(Relaxed) {
                return false;
            }
            k.trying += 1;
            if k.trying == 1 {
                self.card.trying(true);
            }
        } else {
            k.trying -= 1;
            if k.trying == 0 {
                self.card.trying(false);
            }
        }
        true
    }

    /// A packer, once [`Helper::ready`] said yes. `None`: use VP9.
    pub fn packer(&self, size: Size, fps: u32, bps: u32, text: bool) -> Option<Box<dyn Packer>> {
        if !self.try_it(true) {
            return None;
        }
        let r = self.make(size, fps, bps, text);
        self.try_it(false);
        let kind = (packed_size(size.0, size.1), text);
        r.map_err(|e| self.known().kinds.insert(kind, Err(e))).ok()
    }

    fn make(
        &self,
        (w, h): Size,
        fps: u32,
        bps: u32,
        text: bool,
    ) -> Result<Box<dyn Packer>, String> {
        let (pw, ph) = packed_size(w, h);
        let card = self.card.packer(pw, ph, fps, bps, text)?;
        Ok(Box::new(CardPacker {
            card,
            size: (w, h),
            grown: Picture::default(),
        }))
    }

    /// The app closes: nothing more is tried, and a check that's going on
    /// ends soon.
    pub fn leave(&self) {
        // Under the lock, so nothing begins that didn't see it.
        let _k = self.known();
        self.leaving.store(true, Relaxed);
    }

    /// Wait for that until then. One that hangs is no crash, so nothing is
    /// left to say it was.
    pub fn left(&self, until: Instant) {
        while self.known().trying > 0 {
            if Instant::now() >= until {
                self.card.trying(false);
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A packer once everything about it is known, or `None`.
    #[cfg(test)]
    pub(crate) fn settled(
        self: &Arc<Self>,
        size: Size,
        fps: u32,
        text: bool,
    ) -> Option<Box<dyn Packer>> {
        let kind = (packed_size(size.0, size.1), text);
        loop {
            if self.ready(size, fps, 1_000_000, text) {
                return self.packer(size, fps, 1_000_000, text);
            }
            let k = self.known();
            if k.off.is_some() || k.kinds.contains_key(&kind) && !k.checking {
                let r = k.kinds.get(&kind);
                if !r.is_some_and(|r| r.as_ref().is_ok_and(|us| in_time(*us, fps))) {
                    return None;
                }
            }
            drop(k);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// It gave up in the middle of video.
    pub fn failed(&self) {
        let mut k = self.known();
        k.failures += 1;
        if k.failures >= MOST_FAILURES {
            k.off = Some("it kept failing in the middle of video".into());
        }
    }

    /// For Report a problem.
    pub fn report(&self) -> String {
        let k = self.known();
        if let Some(why) = &k.off {
            return format!("not used: {why}");
        }
        let mut kinds: Vec<_> = k.kinds.iter().collect();
        kinds.sort_by_key(|(kind, _)| **kind);
        let mut said: Vec<_> = kinds
            .iter()
            .map(|(((w, h), text), r)| {
                let sharp = if *text { " sharp" } else { "" };
                match r {
                    Ok(us) if !in_time(*us, 60) => {
                        format!("{w} x {h}{sharp} is slow, {} ms a picture", us / 1000)
                    }
                    Ok(_) => format!("{w} x {h}{sharp} works"),
                    Err(e) => format!("{w} x {h}{sharp} not used: {e}"),
                }
            })
            .collect();
        if k.checking {
            said.push("being checked".into());
        }
        if said.is_empty() {
            return "not tried yet".into();
        }
        said.join("; ")
    }
}

/// Gives a card sizes it likes, and the other PC the size to show.
struct CardPacker {
    card: Box<dyn Packer>,
    size: Size,
    grown: Picture,
}

impl Packer for CardPacker {
    fn codec(&self) -> u8 {
        lantern_link::video::AV1
    }

    fn pack(&mut self, p: &Picture, ticks: u32, want_key: bool) -> Option<(Vec<u8>, bool)> {
        if (p.w, p.h) != self.size || !p.is_whole() {
            return None;
        }
        let fits = packed_size(p.w, p.h) == self.size;
        if !fits {
            grown(p, &mut self.grown);
        }
        let (data, key) = self
            .card
            .pack(if fits { p } else { &self.grown }, ticks, want_key)?;
        Some((with_size(p.w, p.h, &data), key))
    }

    fn set_speed(&mut self, bps: u32, fps: u32) -> bool {
        self.card.set_speed(bps, fps)
    }
}

/// How unlike the pictures may be, as the mean difference per byte. Even a
/// quick card is around 1 to 3; a wrong picture is 20 and more.
const ALIKE: f64 = 6.0;
const CHECKED: u64 = 12;

/// Pack a few pictures and see whether they come back right. Gives the us
/// it usually took for one.
fn check(mut p: Box<dyn Packer>, size: Size, stop: &AtomicBool) -> Result<u64, String> {
    let mut reader = Av1Unpacker::new(threads()).ok_or("this PC can't read AV1 itself")?;
    let made = Pretend::new(size.0, size.1, 60);
    let (mut turner, mut bgrx) = (Turner::default(), Vec::new());
    let (mut pic, mut back) = (Picture::default(), Picture::default());
    let mut took = Vec::new();
    for t in 0..CHECKED {
        if stop.load(Relaxed) {
            return Err("the app closed".into());
        }
        made.draw(t * 3, &mut bgrx);
        let src = Source {
            format: Format::Bgrx,
            w: size.0,
            h: size.1,
            stride: size.0 * 4,
            data: &bgrx,
        };
        if !turner.turn(src, size, &mut pic) {
            return Err("the check couldn't be made".into());
        }
        // A key frame when asked is what makes a lost picture harmless.
        let ask = t == 7;
        let at = now_us();
        let (data, key) = p
            .pack(&pic, 1, ask)
            .ok_or_else(|| format!("picture {t} of the check couldn't be packed"))?;
        took.push(now_us() - at);
        if (t == 0 || ask) && !key {
            return Err("it didn't start afresh when asked".into());
        }
        if ask {
            // As somebody would who saw nothing of what came before.
            reader = Av1Unpacker::new(threads()).ok_or("this PC can't read AV1 itself")?;
        }
        if reader.unpack(&data, &mut back) != Ok(true) {
            return Err(format!("picture {t} of the check couldn't be read"));
        }
        let off = unlike(&pic, &back);
        if off > ALIKE {
            return Err(format!(
                "picture {t} of the check came back wrong ({off:.0})"
            ));
        }
    }
    took.sort_unstable();
    Ok(took[took.len() / 2])
}

pub(crate) fn unlike(a: &Picture, b: &Picture) -> f64 {
    if (a.w, a.h) != (b.w, b.h) {
        return f64::MAX;
    }
    let far = |a: &[u8], b: &[u8]| {
        a.iter()
            .zip(b)
            .map(|(a, b)| a.abs_diff(*b) as u64)
            .sum::<u64>() as f64
            / a.len().max(1) as f64
    };
    // Each on its own: wrong colors on a right shape count too.
    far(&a.y, &b.y).max(far(&a.u, &b.u)).max(far(&a.v, &b.v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::av1::tests::clip;
    use crate::live::{Eye, SendState, Sending, Showing};
    use crate::plan::Wish;
    use lantern_link::video::{AV1, VP9};
    use std::sync::atomic::AtomicU32;

    /// A made-up card: it "packs" the clip whatever it's given, and can be
    /// told to get things wrong.
    #[derive(Clone, Copy, Default)]
    struct Fake {
        order: [usize; 2],
        no_keys: bool,
        slow_ms: u64,
        /// Stops working after so many pictures.
        lasts: Option<usize>,
        none: bool,
    }

    struct FakeCard(Fake, Arc<AtomicU32>);
    struct FakePacker(Fake, usize);

    impl Card for FakeCard {
        fn packer(
            &self,
            w: usize,
            h: usize,
            _: u32,
            _: u32,
            _: bool,
        ) -> Result<Box<dyn Packer>, String> {
            self.1.fetch_add(1, Relaxed);
            assert_eq!((w % 64, h % 16), (0, 0));
            if self.0.none {
                return Err("no such card".into());
            }
            Ok(Box::new(FakePacker(self.0, 0)))
        }
    }

    impl Packer for FakePacker {
        fn codec(&self) -> u8 {
            AV1
        }
        fn pack(&mut self, p: &Picture, _: u32, _: bool) -> Option<(Vec<u8>, bool)> {
            assert_eq!((p.w, p.h), (320, 192));
            std::thread::sleep(Duration::from_millis(self.0.slow_ms));
            if self.0.lasts.is_some_and(|n| self.1 >= n) {
                return None;
            }
            let mut i = self.1 % 12;
            if i == self.0.order[0] {
                i = self.0.order[1];
            }
            self.1 += 1;
            Some((
                clip()[i][4..].to_vec(),
                !self.0.no_keys && (i == 0 || i == 7),
            ))
        }
        fn set_speed(&mut self, _: u32, _: u32) -> bool {
            true
        }
    }

    fn helper(f: Fake) -> (Arc<Helper>, Arc<AtomicU32>) {
        let n = Arc::new(AtomicU32::new(0));
        let h = Helper::new(Box::new(FakeCard(f, n.clone())));
        while !h.there() {
            std::thread::sleep(Duration::from_millis(1));
        }
        (h, n)
    }

    const SIZE: Size = (320, 180);

    #[test]
    fn only_a_card_that_gets_it_right_is_used() {
        let (good, n) = helper(Fake::default());
        assert_eq!(good.report(), "not tried yet");
        assert!(good.settled(SIZE, 60, false).is_some());
        assert_eq!(good.report(), "320 x 192 works");
        // Checked once, then used straight away.
        assert_eq!(n.load(Relaxed), 2);
        assert!(good.settled(SIZE, 60, false).is_some());
        assert_eq!(n.load(Relaxed), 3);
        // Sharp text is packed another way, so it's checked for itself.
        assert!(good.settled(SIZE, 60, true).is_some());
        assert_eq!(n.load(Relaxed), 5);
        assert!(good.settled(SIZE, 60, true).is_some());
        assert_eq!(n.load(Relaxed), 6);
        assert_eq!(good.report(), "320 x 192 works; 320 x 192 sharp works");
        // Too slow for a high speed, but not for a lower one.
        let (slow, n) = helper(Fake {
            slow_ms: 25,
            ..Fake::default()
        });
        assert!(slow.settled(SIZE, 60, false).is_none());
        assert!(slow.settled(SIZE, 15, false).is_some());
        assert!(slow.settled(SIZE, 60, false).is_none());
        assert_eq!(n.load(Relaxed), 2);

        let bad = [
            (
                Fake {
                    order: [0, 0],
                    none: true,
                    ..Fake::default()
                },
                "no such card",
            ),
            (
                // The second key frame's picture where the third should be.
                Fake {
                    order: [2, 7],
                    ..Fake::default()
                },
                "came back wrong",
            ),
            (
                Fake {
                    no_keys: true,
                    ..Fake::default()
                },
                "start afresh",
            ),
            (
                Fake {
                    slow_ms: 25,
                    ..Fake::default()
                },
                "is slow, ",
            ),
            (
                Fake {
                    lasts: Some(5),
                    ..Fake::default()
                },
                "couldn't be packed",
            ),
        ];
        for (f, why) in bad {
            let (h, n) = helper(f);
            assert!(h.settled(SIZE, 60, false).is_none(), "{why}");
            assert!(h.report().contains(why), "{}", h.report());
            // Not tried again.
            assert!(h.settled(SIZE, 60, false).is_none());
            assert_eq!(n.load(Relaxed), 1);
        }
    }

    const WISH: Wish = Wish {
        max: SIZE,
        fps: 60,
        sharp: false,
    };

    fn sending(card: Arc<Helper>) -> Sending {
        let out = Sending::start(
            Box::new(|_| Ok(Box::new(Pretend::new(SIZE.0, SIZE.1, 60)) as Box<dyn Eye>)),
            WISH,
            Some(card),
        );
        out.set_room(3_000_000, 0);
        out
    }

    /// Everything that goes out in `ms`, shown as it comes. Gives the
    /// formats in the order they came.
    fn run(out: &Sending, shown: &Showing, ms: u64) -> Vec<u8> {
        let mut codecs = Vec::new();
        let end = now_us() + ms * 1000;
        while now_us() < end {
            while let Some(p) = out.take() {
                if codecs.last() != Some(&p.codec) {
                    assert!(p.key || codecs.is_empty(), "a new format starts afresh");
                    codecs.push(p.codec);
                }
                shown.push(p, 0);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        codecs
    }

    #[test]
    fn video_goes_out_as_av1_only_to_a_pc_that_reads_it() {
        let (h, n) = helper(Fake::default());
        let (out, shown) = (sending(h), Showing::start());
        out.set_wanted(true);
        assert_eq!(run(&out, &shown, 500), [VP9]);
        assert_eq!(n.load(Relaxed), 0, "the card isn't touched for VP9");
        out.set_codecs(VP9 | AV1);
        // One or two VP9 pictures may still have been waiting.
        assert_eq!(run(&out, &shown, 900).last(), Some(&AV1));
        assert_eq!(out.codec(), AV1);
        let before = shown.count();
        assert_eq!(run(&out, &shown, 500), [AV1]);
        assert!(shown.count() > before + 5);
        assert!(!shown.take_broken());
        // Turned off again in the middle.
        out.set_codecs(VP9);
        assert_eq!(run(&out, &shown, 500).last(), Some(&VP9));
        assert!(!shown.take_broken());
        assert_eq!(out.state(), SendState::On);
    }

    #[test]
    fn a_card_that_gives_up_hands_over_to_vp9() {
        let (h, _) = helper(Fake {
            lasts: Some(20),
            ..Fake::default()
        });
        let (out, shown) = (sending(h.clone()), Showing::start());
        out.set_codecs(VP9 | AV1);
        out.set_wanted(true);
        let codecs = run(&out, &shown, 3000);
        // VP9 while the card is checked, and once it gave up for good.
        assert_eq!(codecs, [VP9, AV1, VP9]);
        assert!(h.report().contains("kept failing"), "{}", h.report());
        assert!(!shown.take_broken());
        assert_eq!(out.state(), SendState::On);
    }

    #[test]
    fn a_card_that_never_passes_is_left_alone_and_closing_ends_a_check() {
        let (h, n) = helper(Fake {
            none: true,
            ..Fake::default()
        });
        for w in [320, 640, 960, 1280] {
            assert!(h.settled((w, 180), 60, false).is_none());
        }
        assert_eq!(n.load(Relaxed), 3);
        assert_eq!(h.report(), "not used: no such card");

        /// Counts how often it's being tried.
        struct Told(FakeCard, Arc<std::sync::atomic::AtomicI32>);
        impl Card for Told {
            fn packer(
                &self,
                w: usize,
                h: usize,
                fps: u32,
                bps: u32,
                text: bool,
            ) -> Result<Box<dyn Packer>, String> {
                self.0.packer(w, h, fps, bps, text)
            }
            fn trying(&self, begins: bool) {
                self.1.fetch_add(if begins { 1 } else { -1 }, Relaxed);
            }
        }
        let told = Arc::new(std::sync::atomic::AtomicI32::new(0));
        let slow = Fake {
            slow_ms: 200,
            ..Fake::default()
        };
        let h = Helper::new(Box::new(Told(FakeCard(slow, Arc::default()), told.clone())));
        while told.load(Relaxed) == 0 {
            assert!(!h.ready(SIZE, 60, 1_000_000, false));
            std::thread::sleep(Duration::from_millis(1));
        }
        let from = Instant::now();
        h.leave();
        h.left(from + Duration::from_secs(3));
        assert!(from.elapsed() < Duration::from_secs(1));
        assert_eq!(told.load(Relaxed), 0);
        assert!(!h.ready(SIZE, 60, 1_000_000, false));
    }
}
