// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! AV1: packed by a graphics card (see card.rs) and unpacked by dav1d, a
//! well-known AV1 reader (BSD licence, VideoLAN).
//!
//! A graphics card packs only sizes it likes (often multiples of 64 x 16),
//! so each packed picture starts with the size to show, four bytes, and the
//! rest at the right and bottom is cut off after unpacking.

use crate::pixels::{MAX_H, MAX_W, Picture};
use crate::{Damaged, Unpacker};
use std::ffi::{c_int, c_uint, c_void};

/// The sizes every AV1 graphics card takes are multiples of these.
pub const STEP_W: usize = 64;
pub const STEP_H: usize = 16;

/// The size a card packs for a picture that size.
pub fn packed_size(w: usize, h: usize) -> (usize, usize) {
    (w.next_multiple_of(STEP_W), h.next_multiple_of(STEP_H))
}

/// What goes to the other PC for one packed picture.
pub fn with_size(w: usize, h: usize, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(data.len() + 4);
    v.extend_from_slice(&(w as u16).to_le_bytes());
    v.extend_from_slice(&(h as u16).to_le_bytes());
    v.extend_from_slice(data);
    v
}

/// `p` with its right and bottom edges repeated up to the size a card packs.
pub fn grown(p: &Picture, out: &mut Picture) {
    let (w, h) = packed_size(p.w, p.h);
    out.resize(w, h);
    let grow = |src: &[u8], sw: usize, dst: &mut [u8], dw: usize| {
        let sh = src.len() / sw;
        for (y, line) in dst.chunks_exact_mut(dw).enumerate() {
            let from = &src[y.min(sh - 1) * sw..][..sw];
            line[..sw].copy_from_slice(from);
            line[sw..].fill(from[sw - 1]);
        }
    };
    grow(&p.y, p.w, &mut out.y, w);
    grow(&p.u, p.w / 2, &mut out.u, w / 2);
    grow(&p.v, p.w / 2, &mut out.v, w / 2);
}

/// The parts of a packed picture: what kind each is, and where it ends.
fn parts(data: &[u8]) -> impl Iterator<Item = u8> + '_ {
    let mut rest = data;
    std::iter::from_fn(move || {
        let (&head, mut r) = rest.split_first()?;
        if head & 4 != 0 {
            r = r.get(1..)?;
        }
        let mut len = r.len();
        if head & 2 != 0 {
            // Seven bits a byte, the lowest first.
            len = 0;
            for i in 0..8 {
                let (&b, more) = r.split_first()?;
                r = more;
                len |= ((b & 127) as usize) << (7 * i);
                if b & 128 == 0 {
                    break;
                }
            }
        }
        rest = r.get(len..)?;
        Some(head >> 3 & 15)
    })
}

/// Whether it holds one picture at most. A paired PC that means harm could
/// put thousands in one packet, most never shown, to keep this one busy.
fn one_picture(data: &[u8]) -> bool {
    parts(data)
        .filter(|k| matches!(k, 3 | 6 | 7))
        .nth(1)
        .is_none()
}

/// Whether a packed picture brings the sequence header, which tells a reader
/// what kind of video follows.
pub fn has_sequence(data: &[u8]) -> bool {
    parts(data).any(|k| k == 1)
}

/// A sequence header an encoder keeps apart, without the four bytes some put
/// before it (the way MP4 files keep it).
pub fn plain_head(head: &[u8]) -> &[u8] {
    match head {
        [0x81, _, _, _, rest @ ..] => rest,
        _ => head,
    }
}

// ---- dav1d ----------------------------------------------------------------
//
// Our own copy (crates/dav1d), called through c/dav1d_join.c.

unsafe extern "C" {
    fn ld_new(threads: c_int, max_pixels: c_uint) -> *mut c_void;
    fn ld_free(h: *mut c_void);
    fn ld_forget(h: *mut c_void);
    fn ld_give(h: *mut c_void, data: *const u8, len: usize) -> c_int;
    fn ld_picture(
        h: *mut c_void,
        w: c_int,
        height: c_int,
        y: *mut u8,
        u: *mut u8,
        v: *mut u8,
    ) -> c_int;
}

/// Unpacks AV1.
pub struct Av1Unpacker {
    h: *mut c_void,
    started: bool,
}

// SAFETY: a dav1d context may be used from any one thread at a time, and
// it's only used through &mut.
unsafe impl Send for Av1Unpacker {}

impl Av1Unpacker {
    pub fn new(threads: usize) -> Option<Av1Unpacker> {
        let most = MAX_W.next_multiple_of(STEP_W) * MAX_H.next_multiple_of(STEP_H);
        // SAFETY: plain numbers.
        let h = unsafe { ld_new(threads.clamp(1, 16) as c_int, most as c_uint) };
        (!h.is_null()).then_some(Av1Unpacker { h, started: false })
    }
}

impl Drop for Av1Unpacker {
    fn drop(&mut self) {
        // SAFETY: a live context, closed once.
        unsafe { ld_free(self.h) }
    }
}

impl Unpacker for Av1Unpacker {
    fn unpack(&mut self, data: &[u8], out: &mut Picture) -> Result<bool, Damaged> {
        let r = self.unpack_one(data, out);
        if r.is_err() {
            // SAFETY: a live context.
            unsafe { ld_forget(self.h) };
            self.started = false;
        }
        r
    }
}

impl Av1Unpacker {
    fn unpack_one(&mut self, data: &[u8], out: &mut Picture) -> Result<bool, Damaged> {
        let Some((size, data)) = data.split_first_chunk::<4>() else {
            return Err(Damaged);
        };
        let w = u16::from_le_bytes([size[0], size[1]]) as usize;
        let h = u16::from_le_bytes([size[2], size[3]]) as usize;
        let sane = (16..=MAX_W).contains(&w) && (16..=MAX_H).contains(&h) && w % 2 + h % 2 == 0;
        if !sane || data.is_empty() || data.len() > 16 << 20 || !one_picture(data) {
            return Err(Damaged);
        }
        // SAFETY: a live context, and as many bytes as said.
        if unsafe { ld_give(self.h, data.as_ptr(), data.len()) } != 0 {
            return Err(Damaged);
        }
        out.resize(w, h);
        let mut shown = false;
        // More than one would be somebody else's idea of a picture: only the
        // last counts.
        for _ in 0..8 {
            let (y, u, v) = (&mut out.y, &mut out.u, &mut out.v);
            // SAFETY: a live context, and room for a w x h picture with
            // colors at half that: `resize` made it.
            match unsafe {
                ld_picture(
                    self.h,
                    w as c_int,
                    h as c_int,
                    y.as_mut_ptr(),
                    u.as_mut_ptr(),
                    v.as_mut_ptr(),
                )
            } {
                0 => break,
                1 => shown = true,
                _ => return Err(Damaged),
            }
        }
        if !shown && !self.started {
            return Err(Damaged);
        }
        self.started |= shown;
        Ok(shown)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::live::Pretend;
    use crate::pixels::{Format, Source, Turner};

    /// Twelve packed pictures of [`Pretend`], every third one, made with
    /// libaom (`-g 7`) at 320 x 192 for showing at 320 x 180.
    pub fn clip() -> Vec<Vec<u8>> {
        let mut d: &[u8] = include_bytes!("../tests/data/square-320x180.av1s");
        let mut out = Vec::new();
        while let Some((n, rest)) = d.split_first_chunk::<4>() {
            let (one, rest) = rest.split_at(u32::from_le_bytes(*n) as usize);
            out.push(with_size(320, 180, one));
            d = rest;
        }
        out
    }

    pub fn picture(t: u64) -> Picture {
        let (mut bgrx, mut p) = (Vec::new(), Picture::default());
        Pretend::new(320, 180, 60).draw(t * 3, &mut bgrx);
        let src = Source {
            format: Format::Bgrx,
            w: 320,
            h: 180,
            stride: 1280,
            data: &bgrx,
        };
        assert!(Turner::default().turn(src, (320, 180), &mut p));
        p
    }

    #[test]
    fn pictures_come_back_at_the_size_to_show() {
        let mut u = Av1Unpacker::new(2).unwrap();
        let mut out = Picture::default();
        for (t, d) in clip().iter().enumerate() {
            assert_eq!(u.unpack(d, &mut out), Ok(true), "{t}");
            assert_eq!((out.w, out.h), (320, 180));
            let off = crate::card::unlike(&picture(t as u64), &out);
            assert!(off < 3.0, "{t}: {off}");
        }
    }

    #[test]
    fn damaged_and_made_up_data_is_refused_and_a_key_frame_goes_on() {
        let mut u = Av1Unpacker::new(1).unwrap();
        let clip = clip();
        let mut out = Picture::default();
        // Nothing to build on yet.
        assert_eq!(u.unpack(&clip[1], &mut out), Err(Damaged));
        for bad in [&[][..], &[1, 2, 3], &[64, 1, 180, 0], &[255; 40]] {
            assert_eq!(u.unpack(bad, &mut out), Err(Damaged));
        }
        // A size to show bigger than the picture packed.
        let mut lies = clip[0].clone();
        lies[..4].copy_from_slice(&[0, 4, 0, 4]);
        let mut u = Av1Unpacker::new(1).unwrap();
        // With more behind it, which mustn't be in the way of what comes next.
        for more in &clip[1..3] {
            lies.extend_from_slice(&more[4..]);
        }
        for _ in 0..3 {
            assert_eq!(u.unpack(&lies, &mut out), Err(Damaged));
            assert_eq!(u.unpack(&clip[0], &mut out), Ok(true));
        }
        // Every kind of damage, none of which may do more than fail.
        let mut x = 7u32;
        for round in 0..400 {
            let mut u = Av1Unpacker::new(1 + round % 3).unwrap();
            for d in &clip[..3] {
                let mut d = d.clone();
                for _ in 0..round % 5 {
                    x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                    let i = x as usize % d.len();
                    d[i] ^= (x >> 24) as u8;
                }
                if round % 7 == 0 {
                    d.truncate(x as usize % d.len());
                }
                let _ = u.unpack(&d, &mut out);
            }
        }
        let mut u = Av1Unpacker::new(1).unwrap();
        assert_eq!(u.unpack(&clip[0], &mut out), Ok(true));
    }

    #[test]
    fn the_sequence_header_is_found() {
        for (t, d) in clip().iter().enumerate() {
            assert_eq!(has_sequence(&d[4..]), t == 0 || t == 7, "{t}");
        }
        assert!(!has_sequence(&[]));
        assert!(!has_sequence(&[0x0a]));
        assert!(!has_sequence(&[0x0a, 0xff, 0xff]));
        assert_eq!(plain_head(&[0x81, 0, 0, 0, 0x0a, 1, 2]), [0x0a, 1, 2]);
        assert_eq!(plain_head(&[0x0a, 1, 2]), [0x0a, 1, 2]);
    }

    #[test]
    fn grown_pictures_repeat_their_edges() {
        let p = picture(0);
        let mut g = Picture::default();
        grown(&p, &mut g);
        assert_eq!((g.w, g.h), (320, 192));
        assert!(g.is_whole());
        assert_eq!(g.y[191 * 320 + 17], p.y[179 * 320 + 17]);
        assert_eq!(g.y[5 * 320 + 17], p.y[5 * 320 + 17]);
        assert_eq!(g.v[95 * 160 + 9], p.v[89 * 160 + 9]);
        assert_eq!(packed_size(1920, 1080), (1920, 1088));
        assert_eq!(packed_size(1282, 720), (1344, 720));
    }
}
