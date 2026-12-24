// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! AV1 packed by a Linux PC's graphics card, through VA-API (c/va_card.c).
//! AMD's and Intel's drivers offer it for cards that can; NVIDIA's doesn't.
//! Used only after the check in [`crate::card`].

use crate::Packer;
use crate::av1_head::{Frame, NONE, Places, Video, fits, frame, level, sequence};
use crate::card::Card;
use crate::pixels::Picture;
use std::ffi::{c_char, c_int, c_void};

#[repr(C)]
#[derive(Clone, Copy)]
struct Can {
    video: Video,
    filter: u8,
    divide: bool,
}

unsafe extern "C" {
    fn lv_va_there() -> c_int;
    fn lv_va_new(
        w: u32,
        h: u32,
        fps: u32,
        bps: u32,
        text: bool,
        can: *mut Can,
        why: *mut c_char,
        why_room: usize,
    ) -> *mut c_void;
    fn lv_va_video(c: *mut c_void, v: *const Video);
    fn lv_va_speed(c: *mut c_void, bps: u32, fps: u32);
    fn lv_va_pack(
        c: *mut c_void,
        y: *const u8,
        u: *const u8,
        v: *const u8,
        f: *const Frame,
        seq: *const u8,
        seq_len: usize,
        head: *const u8,
        head_len: usize,
        at: *const Places,
        out: *mut *const u8,
    ) -> usize;
    fn lv_va_free(c: *mut c_void);
}

/// Whatever graphics card this PC has.
pub struct LinuxCard;

impl Card for LinuxCard {
    fn there(&self) -> bool {
        // SAFETY: no arguments.
        unsafe { lv_va_there() != 0 }
    }

    fn packer(
        &self,
        w: usize,
        h: usize,
        fps: u32,
        bps: u32,
        text: bool,
    ) -> Result<Box<dyn Packer>, String> {
        let mut can = Can {
            video: Video {
                w: w as u32,
                h: h as u32,
                level: 0,
                big_blocks: false,
                filter_intra: false,
                intra_edge: false,
                palette: false,
                size_bytes: 4,
            },
            filter: 0,
            divide: true,
        };
        if !fits(&can.video) {
            return Err("the picture is too big for one piece".into());
        }
        let mut why = [0u8; 200];
        // SAFETY: plain numbers, and room for the answer and the words, which
        // end in 0. Every value it writes is a valid one for its field.
        let c = unsafe {
            lv_va_new(
                w as u32,
                h as u32,
                fps,
                bps,
                text,
                &mut can,
                why.as_mut_ptr().cast(),
                why.len(),
            )
        };
        if c.is_null() {
            let n = why.iter().position(|c| *c == 0).unwrap_or(why.len());
            return Err(String::from_utf8_lossy(&why[..n]).into_owned());
        }
        let mut p = VaPacker {
            c,
            can,
            sequence: Vec::new(),
            order: 0,
            fresh: true,
        };
        // With room for a higher speed later: it only tells the other side
        // what to be ready for.
        p.can.video.level = level(w as u32, h as u32, fps.max(60), bps.max(20_000_000));
        p.sequence = sequence(&p.can.video);
        // SAFETY: a live card and a whole Video.
        unsafe { lv_va_video(p.c, &p.can.video) };
        if !fits(&p.can.video) {
            return Err("the picture is too big for one piece".into());
        }
        Ok(Box::new(p))
    }
}

struct VaPacker {
    c: *mut c_void,
    can: Can,
    sequence: Vec<u8>,
    order: u8,
    /// Nothing packed yet that the next one could build on.
    fresh: bool,
}

// SAFETY: VA-API may be used from any one thread at a time, and it's only
// used through &mut.
unsafe impl Send for VaPacker {}

impl Drop for VaPacker {
    fn drop(&mut self) {
        // SAFETY: a live card, freed once.
        unsafe { lv_va_free(self.c) }
    }
}

impl Packer for VaPacker {
    fn codec(&self) -> u8 {
        lantern_link::video::AV1
    }

    fn pack(&mut self, p: &Picture, _: u32, want_key: bool) -> Option<(Vec<u8>, bool)> {
        let v = &self.can.video;
        if (p.w, p.h) != (v.w as usize, v.h as usize) || !p.is_whole() {
            return None;
        }
        let key = want_key || self.fresh;
        let f = Frame {
            key,
            order: if key { 0 } else { self.order.wrapping_add(1) },
            // Every place holds the picture before.
            refresh: 0xff,
            refs: [0; 7],
            primary: if key { NONE } else { 0 },
            // Where the card starts from; it finds its own.
            quantizer: 128,
            smooth: [16; 4],
            sharpness: 0,
            deltas: true,
            damping: 5,
            strength_bits: 0,
            strengths: [0; 8],
            color_strengths: [0; 8],
            filter: self.can.filter,
            fine_motion: false,
            divide: self.can.divide,
            few_kinds: false,
        };
        let (head, at) = frame(v, &f);
        let mut out = std::ptr::null();
        // SAFETY: a live card; the planes hold a whole picture of its size,
        // and what comes back is copied before the next call.
        let data = unsafe {
            let n = lv_va_pack(
                self.c,
                p.y.as_ptr(),
                p.u.as_ptr(),
                p.v.as_ptr(),
                &f,
                self.sequence.as_ptr(),
                self.sequence.len(),
                head.as_ptr(),
                head.len(),
                &at,
                &mut out,
            );
            if n == 0 {
                // What it holds now isn't known: the next one starts afresh.
                self.fresh = true;
                return None;
            }
            std::slice::from_raw_parts(out, n)
        };
        (self.fresh, self.order) = (false, f.order);
        let mut all = Vec::with_capacity(data.len() + self.sequence.len());
        // Whoever starts to watch needs it with every key frame.
        if key && !crate::av1::has_sequence(data) {
            all.extend_from_slice(&self.sequence);
        }
        all.extend_from_slice(data);
        Some((all, key))
    }

    fn set_speed(&mut self, bps: u32, fps: u32) -> bool {
        // SAFETY: a live card.
        unsafe { lv_va_speed(self.c, bps, fps) };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::Helper;

    unsafe extern "C" {
        fn lv_pretend_va(clip: *const u8, len: usize, how: c_int);
        fn lv_pretend_alive() -> c_int;
        fn lv_pretend_said() -> *const c_char;
        fn lv_pretend_speed() -> u32;
    }

    const NO_CARD: c_int = 1;
    const FIXED_ONLY: c_int = 2;
    const SMALL: c_int = 4;
    const REFUSES: c_int = 8;
    const HANGS: c_int = 16;
    const DAMAGED: c_int = 32;
    const VARIES: c_int = 64;
    const LOW_POWER: c_int = 128;
    const OWN_HEADERS: c_int = 256;
    const STRANGE: c_int = 512;

    /// Use the pretend library. It checks everything it's given against the
    /// headers and against VA-API's rules, and "packs" pictures that libaom
    /// packed, behind our headers with its own values written over ours.
    fn pretend(how: c_int) {
        static CLIP: &[u8] = include_bytes!("../tests/data/tiles-text-320x192.bin");
        // SAFETY: the clip is there for good.
        unsafe { lv_pretend_va(CLIP.as_ptr(), CLIP.len(), how) }
    }

    fn said() -> String {
        // SAFETY: always a text ended by a zero.
        unsafe { std::ffi::CStr::from_ptr(lv_pretend_said()) }
            .to_string_lossy()
            .into_owned()
    }

    /// The card without the look for it, so every kind is tried.
    struct Unseen;

    impl Card for Unseen {
        fn packer(
            &self,
            w: usize,
            h: usize,
            fps: u32,
            bps: u32,
            text: bool,
        ) -> Result<Box<dyn Packer>, String> {
            LinuxCard.packer(w, h, fps, bps, text)
        }
    }

    /// One test: the pretend library is one for the whole program.
    #[test]
    fn a_pretend_card_is_asked_the_right_way() {
        const SIZE: (usize, usize) = (320, 180);
        for how in [0, VARIES, LOW_POWER] {
            pretend(how);
            assert!(LinuxCard.there());
            let h = Helper::new(Box::new(Unseen));
            let p = h.settled(SIZE, 60, true);
            assert_eq!(said(), "", "{how}");
            assert_eq!(h.report(), "320 x 192 sharp works", "{how}");
            let mut p = p.unwrap();
            let pic = Picture::new(320, 180);
            assert!(p.pack(&pic, 1, false).unwrap().1, "it starts afresh");
            assert!(!p.pack(&pic, 1, false).unwrap().1);
            // SAFETY: a plain number.
            assert_eq!(unsafe { lv_pretend_speed() }, 1_000_000);
            assert!(p.set_speed(700_000, 30));
            assert!(!p.pack(&pic, 1, false).unwrap().1);
            assert_eq!(unsafe { lv_pretend_speed() }, 700_000);
            assert!(p.pack(&pic, 1, true).unwrap().1);
            assert_eq!(said(), "", "{how}");
            drop(p);
        }
        // Cards that can't, and why.
        for (how, why) in [
            (NO_CARD, "no graphics card here packs AV1"),
            (FIXED_ONLY, "the graphics card can't keep to a speed"),
            (SMALL, "the picture is too big for the graphics card"),
            (REFUSES, "the graphics card's encoder didn't start"),
            (STRANGE, "a kind of AV1 that Lantern Link doesn't make"),
            (HANGS, "picture 0 of the check couldn't be packed"),
            (DAMAGED, "picture 0 of the check couldn't be packed"),
            // It writes headers of its own that don't fit what it packed.
            (OWN_HEADERS, "picture 0 of the check couldn't be read"),
        ] {
            pretend(how);
            assert_eq!(LinuxCard.there(), how != NO_CARD);
            let h = Helper::new(Box::new(Unseen));
            assert!(h.settled(SIZE, 60, true).is_none(), "{how}");
            assert!(h.report().contains(why), "{how}: {}", h.report());
            assert_eq!(said(), "", "{how}");
        }
        // SAFETY: a plain number.
        assert_eq!(unsafe { lv_pretend_alive() }, 0, "something wasn't let go");
        assert!(LinuxCard.packer(7680, 4320, 60, 1, false).is_err());
        // The PC's own again: whatever it has, asking is safe.
        // SAFETY: goes back to the real library.
        unsafe { lv_pretend_va(std::ptr::null(), 0, 0) };
        println!("this PC: {}", LinuxCard.there());
        if let Err(why) = LinuxCard.packer(1920, 1088, 60, 8_000_000, false) {
            assert!(!why.is_empty());
        }
    }
}
