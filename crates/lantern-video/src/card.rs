// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Packing AV1 on a graphics card, when this PC has one that can.
//!
//! Cards and their drivers differ, and some get it wrong. So nothing a card
//! packs goes out before a short check on this very PC, at the size about to
//! be used: it packs a few made-up pictures, Lantern Link unpacks them again
//! and compares. A card that fails, is too slow or gives up later isn't
//! asked again until the app restarts, and VP9 on the processor goes on in
//! its place.

use crate::av1::{Av1Unpacker, grown, packed_size, with_size};
use crate::live::Pretend;
use crate::pixels::{Format, Picture, Source, Turner};
use crate::{Packer, Unpacker, threads};
use lantern_link::link_api::now_us;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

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

#[derive(Default)]
struct Known {
    /// Why the card isn't used at all any more.
    off: Option<String>,
    /// How many us a picture took, for each size and with or without sharp
    /// text (a card packs those in other ways), or why it isn't used.
    sizes: HashMap<(Size, bool), Result<u64, String>>,
    failures: u32,
}

/// A card, and what's known about it.
pub struct Helper {
    card: Box<dyn Card>,
    there: AtomicBool,
    known: Mutex<Known>,
}

/// After this many failures in the middle of video, the card is left alone.
const MOST_FAILURES: u32 = 3;

impl Helper {
    pub fn new(card: Box<dyn Card>) -> Arc<Helper> {
        let h = Arc::new(Helper {
            card,
            there: AtomicBool::new(false),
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

    /// A packer that is known to work at this size, or `None` to use VP9.
    /// The first time for each size takes a moment: see the top. Asked only
    /// once [`Helper::there`] says so, or it may wait for that.
    pub fn packer(&self, size: Size, fps: u32, bps: u32, text: bool) -> Option<Box<dyn Packer>> {
        let mut k = self.known();
        if k.off.is_some() {
            return None;
        }
        let in_time = |us: u64| us <= 1_000_000 / fps.max(1) as u64;
        let known = k.sizes.entry((size, text));
        if let Entry::Occupied(o) = &known
            && !o.get().as_ref().is_ok_and(|us| in_time(*us))
        {
            return None;
        }
        self.card.trying(true);
        let new = || self.make(size, fps, bps, text);
        let known = known.or_insert_with(|| new().and_then(|p| check(p, size)));
        let mut packer = None;
        if known.as_ref().is_ok_and(|us| in_time(*us)) {
            match new() {
                Ok(p) => packer = Some(p),
                Err(e) => *known = Err(e),
            }
        }
        self.card.trying(false);
        packer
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
        // The check holds this for a moment: whoever asks doesn't wait.
        let k = match self.known.try_lock() {
            Ok(k) => k,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return "being checked".into(),
        };
        if let Some(why) = &k.off {
            return format!("not used: {why}");
        }
        if k.sizes.is_empty() {
            return "not tried yet".into();
        }
        let mut sizes: Vec<_> = k.sizes.iter().collect();
        sizes.sort_by_key(|(s, _)| **s);
        sizes
            .iter()
            .map(|(((w, h), text), r)| {
                let sharp = if *text { " sharp" } else { "" };
                match r {
                    Ok(us) if *us > 1_000_000 / 60 => {
                        format!("{w} x {h}{sharp} is slow, {} ms a picture", us / 1000)
                    }
                    Ok(_) => format!("{w} x {h}{sharp} works"),
                    Err(e) => format!("{w} x {h}{sharp} not used: {e}"),
                }
            })
            .collect::<Vec<_>>()
            .join("; ")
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
fn check(mut p: Box<dyn Packer>, size: Size) -> Result<u64, String> {
    let mut reader = Av1Unpacker::new(threads()).ok_or("this PC can't read AV1 itself")?;
    let made = Pretend::new(size.0, size.1, 60);
    let (mut turner, mut bgrx) = (Turner::default(), Vec::new());
    let (mut pic, mut back) = (Picture::default(), Picture::default());
    let mut took = Vec::new();
    for t in 0..CHECKED {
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
    use std::time::Duration;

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
        assert!(good.packer(SIZE, 60, 1_000_000, false).is_some());
        assert_eq!(good.report(), "320 x 180 works");
        // Checked once, then used straight away.
        assert_eq!(n.load(Relaxed), 2);
        assert!(good.packer(SIZE, 60, 1_000_000, false).is_some());
        assert_eq!(n.load(Relaxed), 3);
        // Sharp text is packed another way, so it's checked for itself.
        assert!(good.packer(SIZE, 60, 1_000_000, true).is_some());
        assert_eq!(n.load(Relaxed), 5);
        assert!(good.packer(SIZE, 60, 1_000_000, true).is_some());
        assert_eq!(n.load(Relaxed), 6);
        assert_eq!(good.report(), "320 x 180 works; 320 x 180 sharp works");
        // Too slow for a high speed, but not for a lower one.
        let (slow, n) = helper(Fake {
            slow_ms: 25,
            ..Fake::default()
        });
        assert!(slow.packer(SIZE, 60, 1_000_000, false).is_none());
        assert!(slow.packer(SIZE, 15, 1_000_000, false).is_some());
        assert!(slow.packer(SIZE, 60, 1_000_000, false).is_none());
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
            assert!(h.packer(SIZE, 60, 1_000_000, false).is_none(), "{why}");
            assert!(h.report().contains(why), "{}", h.report());
            // Not tried again.
            assert!(h.packer(SIZE, 60, 1_000_000, false).is_none());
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
        assert_eq!(codecs, [AV1, VP9]);
        assert!(h.report().contains("kept failing"), "{}", h.report());
        assert!(!shown.take_broken());
        assert_eq!(out.state(), SendState::On);
    }
}
