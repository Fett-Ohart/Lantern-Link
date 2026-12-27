// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! AV1 packed by this PC's graphics card, through the encoder its driver
//! gives Windows (cpp/av1.cpp). Used only after the check in
//! `lantern_video::card`.

use crate::video_win::ready;
use lantern_video::Packer;
use lantern_video::card::Card;
use lantern_video::pixels::Picture;
use std::ffi::{c_char, c_int, c_void};

unsafe extern "C" {
    fn ll_av1_new(
        w: u32,
        h: u32,
        fps: u32,
        bps: u32,
        text: c_int,
        why: *mut c_char,
        room: usize,
    ) -> *mut c_void;
    fn ll_av1_pack(
        p: *mut c_void,
        y: *const u8,
        u: *const u8,
        v: *const u8,
        ticks: u32,
        want_key: c_int,
        out: *mut *const u8,
        is_key: *mut c_int,
    ) -> usize;
    fn ll_av1_head(p: *mut c_void, out: *mut *const u8) -> usize;
    fn ll_av1_speed(p: *mut c_void, bps: u32, fps: u32) -> c_int;
    fn ll_av1_free(p: *mut c_void);
    fn ll_av1_there() -> c_int;
}

/// Whatever graphics card this PC has.
pub struct WindowsCard;

impl Card for WindowsCard {
    fn there(&self) -> bool {
        ready();
        // SAFETY: no arguments; this thread is ready for COM.
        unsafe { ll_av1_there() != 0 }
    }

    fn packer(
        &self,
        w: usize,
        h: usize,
        fps: u32,
        bps: u32,
        text: bool,
    ) -> Result<Box<dyn Packer>, String> {
        ready();
        let mut why = [0u8; 200];
        // SAFETY: plain numbers, and room for the words, which end in 0.
        let p = unsafe {
            ll_av1_new(
                w as u32,
                h as u32,
                fps,
                bps,
                text as c_int,
                why.as_mut_ptr().cast(),
                why.len(),
            )
        };
        if p.is_null() {
            let n = why.iter().position(|c| *c == 0).unwrap_or(why.len());
            return Err(String::from_utf8_lossy(&why[..n]).into_owned());
        }
        Ok(Box::new(WindowsPacker { p, size: (w, h) }))
    }
}

struct WindowsPacker {
    p: *mut c_void,
    size: (usize, usize),
}

// SAFETY: its COM parts are free-threaded, and it's only used through &mut.
unsafe impl Send for WindowsPacker {}

impl Drop for WindowsPacker {
    fn drop(&mut self) {
        // SAFETY: a live packer, freed once.
        unsafe { ll_av1_free(self.p) }
    }
}

impl Packer for WindowsPacker {
    fn codec(&self) -> u8 {
        lantern_link::video::AV1
    }

    fn pack(&mut self, p: &Picture, ticks: u32, want_key: bool) -> Option<(Vec<u8>, bool)> {
        if (p.w, p.h) != self.size || !p.is_whole() {
            return None;
        }
        let (mut out, mut key) = (std::ptr::null(), 0);
        // SAFETY: the planes hold a whole picture of the packer's size and
        // outlive the call; what comes back is copied before the next one.
        unsafe {
            let n = ll_av1_pack(
                self.p,
                p.y.as_ptr(),
                p.u.as_ptr(),
                p.v.as_ptr(),
                ticks,
                want_key as c_int,
                &mut out,
                &mut key,
            );
            if n == 0 || out.is_null() {
                return None;
            }
            let data = std::slice::from_raw_parts(out, n);
            // Some encoders give the sequence header only beside the video;
            // whoever starts to watch needs it with every key frame.
            let mut all = Vec::new();
            if key != 0 && !lantern_video::av1::has_sequence(data) {
                let mut head = std::ptr::null();
                let n = ll_av1_head(self.p, &mut head);
                if n > 0 {
                    all.extend_from_slice(lantern_video::av1::plain_head(
                        std::slice::from_raw_parts(head, n),
                    ));
                }
            }
            all.extend_from_slice(data);
            Some((all, key != 0))
        }
    }

    fn set_speed(&mut self, bps: u32, fps: u32) -> bool {
        // SAFETY: a live packer.
        unsafe { ll_av1_speed(self.p, bps, fps) != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn ll_av1_over(encoder: *mut c_void, w: u32, h: u32, fps: u32, bps: u32) -> *mut c_void;
        fn ll_pretend_encoder(how: c_int) -> *mut c_void;
        fn ll_pretend_release(p: *mut c_void);
        fn ll_pretend_alive() -> c_int;
    }

    const LATE: c_int = 1;
    const OWN_SAMPLES: c_int = 2;
    const CHANGES: c_int = 4;
    const SILENT: c_int = 8;
    const NO_KEYS: c_int = 16;

    fn over(how: c_int) -> Option<WindowsPacker> {
        // SAFETY: the packer holds the encoder itself.
        unsafe {
            let e = ll_pretend_encoder(how);
            let p = ll_av1_over(e, 128, 64, 60, 3_000_000);
            ll_pretend_release(e);
            (!p.is_null()).then_some(WindowsPacker { p, size: (128, 64) })
        }
    }

    fn plain(y: u8, u: u8, v: u8) -> Picture {
        let mut p = Picture::new(128, 64);
        p.y.fill(y);
        p.u.fill(u);
        p.v.fill(v);
        p
    }

    /// One test, since it also counts that every encoder was let go.
    #[test]
    fn a_pretend_card_packs_each_picture_as_it_comes() {
        ready();
        for how in [0, OWN_SAMPLES, CHANGES] {
            let mut p = over(how).expect("it starts");
            for i in 0..40u8 {
                let ask = i == 20;
                let (d, key) = p.pack(&plain(100 + i, 50, 60), 1, ask).expect("a picture");
                assert_eq!(key, i == 0 || ask, "{how} {i}");
                let d = if key {
                    // The header it keeps apart is put in front.
                    assert_eq!(d[..3], [0x0a, 0x01, 0x77]);
                    &d[3..]
                } else {
                    &d[..]
                };
                // Brightness first, then color pairs, u before v, all there.
                assert_eq!(d[..6], [0x32, 6, 100 + i, 50, 60, key as u8], "{how} {i}");
                assert_eq!(d[7], (128 * 64 * 3 / 2 / 1000) as u8);
                if i == 30 {
                    assert!(p.set_speed(1_000_000, 60));
                }
                assert_eq!(d[6], if i > 30 { 10 } else { 30 });
            }
            assert!(p.pack(&Picture::new(64, 64), 1, false).is_none());
        }
        // One that holds pictures back isn't good for live video.
        assert!(over(LATE).is_none());
        // One that stops answering gives up in time, not never.
        let mut p = over(SILENT).expect("it starts");
        let t = std::time::Instant::now();
        assert!(p.pack(&plain(1, 2, 3), 1, false).is_none());
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
        drop(p);
        // One that won't start afresh says so; the check then turns it down.
        let mut p = over(NO_KEYS).expect("it starts");
        assert_eq!(p.pack(&plain(1, 2, 3), 1, true).map(|p| p.1), Some(false));
        drop(p);
        std::thread::sleep(std::time::Duration::from_millis(200));
        // SAFETY: a plain count.
        assert_eq!(unsafe { ll_pretend_alive() }, 0, "one wasn't let go");
    }

    #[test]
    fn a_pc_without_such_a_card_says_so() {
        if let Err(why) = WindowsCard.packer(1920, 1088, 60, 8_000_000, false) {
            assert!(!why.is_empty());
            println!("{why}");
        }
    }
}
