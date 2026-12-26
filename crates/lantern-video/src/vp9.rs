// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! VP9 through our copy of libvpx (see crates/libvpx/UPSTREAM.md and
//! c/vpx_join.c).

use crate::pixels::{MAX_H, MAX_W, Picture};
use crate::{Damaged, Packer, Unpacker};
use std::ffi::c_void;

unsafe extern "C" {
    fn lv_enc_new(
        w: u32,
        h: u32,
        fps: u32,
        bps: u32,
        threads: i32,
        speed: i32,
        text: i32,
    ) -> *mut c_void;
    fn lv_enc_speed(e: *mut c_void, bps: u32, fps: u32) -> i32;
    fn lv_enc_frame(
        e: *mut c_void,
        y: *const u8,
        u: *const u8,
        v: *const u8,
        ticks: u32,
        want_key: i32,
        out: *mut *const u8,
        is_key: *mut i32,
    ) -> usize;
    fn lv_enc_free(e: *mut c_void);
    fn lv_dec_new(threads: i32) -> *mut c_void;
    fn lv_dec_free(d: *mut c_void);
    fn lv_dec_peek(data: *const u8, len: usize, w: *mut u32, h: *mut u32, key: *mut i32) -> i32;
    fn lv_dec_frame(
        d: *mut c_void,
        data: *const u8,
        len: usize,
        planes: *mut *const u8,
        strides: *mut i32,
        w: *mut u32,
        h: *mut u32,
    ) -> i32;
}

/// Packs VP9 live.
pub struct Vp9Packer {
    h: *mut c_void,
    size: (usize, usize),
}

// SAFETY: libvpx's encoder has no ties to the thread that made it; it's only
// used through &mut, so by one thread at a time.
unsafe impl Send for Vp9Packer {}

impl Vp9Packer {
    /// `text` for desktops and documents, off for games, films and cameras.
    pub fn new(
        w: usize,
        h: usize,
        fps: u32,
        bps: u32,
        threads: usize,
        text: bool,
    ) -> Option<Vp9Packer> {
        if !(16..=MAX_W).contains(&w) || !(16..=MAX_H).contains(&h) || w % 2 + h % 2 != 0 {
            return None;
        }
        // The quickest setting; small pictures have time for a better one.
        let speed = if w * h * (fps as usize) < 1280 * 720 * 40 {
            8
        } else {
            9
        };
        // SAFETY: plain numbers, checked above.
        let e = unsafe {
            lv_enc_new(
                w as u32,
                h as u32,
                fps.clamp(1, 240),
                bps,
                threads.clamp(1, 16) as i32,
                speed,
                text as i32,
            )
        };
        (!e.is_null()).then_some(Vp9Packer { h: e, size: (w, h) })
    }
}

impl Drop for Vp9Packer {
    fn drop(&mut self) {
        // SAFETY: a live encoder, freed once.
        unsafe { lv_enc_free(self.h) }
    }
}

impl Packer for Vp9Packer {
    fn codec(&self) -> u8 {
        lantern_link::video::VP9
    }

    fn pack(&mut self, p: &Picture, ticks: u32, want_key: bool) -> Option<(Vec<u8>, bool)> {
        if (p.w, p.h) != self.size || !p.is_whole() {
            return None;
        }
        let (mut out, mut key) = (std::ptr::null(), 0);
        // SAFETY: the planes hold a whole picture of the encoder's size
        // (checked above) and outlive the call.
        let n = unsafe {
            lv_enc_frame(
                self.h,
                p.y.as_ptr(),
                p.u.as_ptr(),
                p.v.as_ptr(),
                ticks,
                want_key as i32,
                &mut out,
                &mut key,
            )
        };
        if n == 0 || out.is_null() {
            return None;
        }
        // SAFETY: `n` bytes at `out`, valid until the next call.
        let bytes = unsafe { std::slice::from_raw_parts(out, n) }.to_vec();
        Some((bytes, key != 0))
    }

    fn set_speed(&mut self, bps: u32, fps: u32) -> bool {
        // SAFETY: a live encoder.
        unsafe { lv_enc_speed(self.h, bps, fps.clamp(1, 240)) != 0 }
    }
}

/// Unpacks VP9.
pub struct Vp9Unpacker {
    h: *mut c_void,
    /// Nothing can be shown before a key frame.
    started: bool,
}

// SAFETY: as for Vp9Packer.
unsafe impl Send for Vp9Unpacker {}

impl Vp9Unpacker {
    pub fn new(threads: usize) -> Option<Vp9Unpacker> {
        // SAFETY: a plain number.
        let d = unsafe { lv_dec_new(threads.clamp(1, 16) as i32) };
        (!d.is_null()).then_some(Vp9Unpacker {
            h: d,
            started: false,
        })
    }
}

impl Drop for Vp9Unpacker {
    fn drop(&mut self) {
        // SAFETY: a live decoder, freed once.
        unsafe { lv_dec_free(self.h) }
    }
}

impl Unpacker for Vp9Unpacker {
    fn unpack(&mut self, data: &[u8], out: &mut Picture) -> Result<bool, Damaged> {
        if data.is_empty() || data.len() > 16 << 20 {
            return Err(Damaged);
        }
        let (mut w, mut h, mut key) = (0, 0, 0);
        // SAFETY: `data` is valid for its length; the rest are our own.
        let ok = unsafe { lv_dec_peek(data.as_ptr(), data.len(), &mut w, &mut h, &mut key) };
        if ok != 0 && key != 0 {
            if w as usize > MAX_W || h as usize > MAX_H {
                return Err(Damaged);
            }
            self.started = true;
        }
        if !self.started {
            return Err(Damaged);
        }
        let mut planes = [std::ptr::null::<u8>(); 3];
        let mut strides = [0i32; 3];
        // SAFETY: `data` is valid for its length; the arrays hold three each.
        let r = unsafe {
            lv_dec_frame(
                self.h,
                data.as_ptr(),
                data.len(),
                planes.as_mut_ptr(),
                strides.as_mut_ptr(),
                &mut w,
                &mut h,
            )
        };
        if r < 0 {
            self.started = false;
            return Err(Damaged);
        }
        if r == 0 {
            return Ok(false);
        }
        let (w, h) = (w as usize, h as usize);
        // Lantern Link only makes pictures with even sides.
        let (w, h) = (w & !1, h & !1);
        if w == 0 || h == 0 || w > MAX_W || h > MAX_H || planes.iter().any(|p| p.is_null()) {
            return Err(Damaged);
        }
        out.resize(w, h);
        for (i, (dst, dw, dh)) in [
            (&mut out.y, w, h),
            (&mut out.u, w / 2, h / 2),
            (&mut out.v, w / 2, h / 2),
        ]
        .into_iter()
        .enumerate()
        {
            let stride = strides[i];
            if (stride as usize) < dw || stride < 0 {
                return Err(Damaged);
            }
            for (row, line) in dst.chunks_exact_mut(dw).take(dh).enumerate() {
                // SAFETY: libvpx's plane `i` has `dh` rows of `stride`
                // bytes, at least `dw` of them the picture's.
                let src =
                    unsafe { std::slice::from_raw_parts(planes[i].add(row * stride as usize), dw) };
                line.copy_from_slice(src);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::{Format, Source, Turner, to_screen};

    /// A made-up moving picture: a gradient with a bright square crossing it.
    pub fn scene(w: usize, h: usize, t: usize) -> Vec<u8> {
        let mut d = vec![0u8; w * h * 4];
        let (sx, sy) = ((t * 7) % (w - w / 5), (t * 3) % (h - h / 5));
        for (y, row) in d.chunks_exact_mut(w * 4).enumerate() {
            for (x, p) in row.chunks_exact_mut(4).enumerate() {
                let square = (sx..sx + w / 5).contains(&x) && (sy..sy + h / 5).contains(&y);
                p.copy_from_slice(&if square {
                    [40, 200, 250, 0]
                } else {
                    [(x * 255 / w) as u8, (y * 255 / h) as u8, 90, 0]
                });
            }
        }
        d
    }

    /// How unlike two pictures are, as the mean difference per byte.
    fn apart(a: &[u8], b: &[u8]) -> f64 {
        assert_eq!(a.len(), b.len());
        a.iter()
            .zip(b)
            .map(|(a, b)| a.abs_diff(*b) as f64)
            .sum::<f64>()
            / a.len() as f64
    }

    fn picture(w: usize, h: usize, t: usize) -> Picture {
        let d = scene(w, h, t);
        let mut p = Picture::default();
        assert!(Turner::default().turn(
            Source {
                format: Format::Bgrx,
                w,
                h,
                stride: w * 4,
                data: &d
            },
            (w, h),
            &mut p
        ));
        p
    }

    #[test]
    fn pictures_come_back_looking_the_same() {
        for text in [false, true] {
            let mut e = Vp9Packer::new(640, 360, 30, 3_000_000, 2, text).unwrap();
            let mut d = Vp9Unpacker::new(2).unwrap();
            let (mut out, mut bytes) = (Picture::default(), 0);
            for t in 0..60 {
                let p = picture(640, 360, t);
                let (data, key) = e.pack(&p, 1, t == 40).unwrap();
                assert_eq!(key, t == 0 || t == 40, "{t}");
                bytes += data.len();
                assert_eq!(d.unpack(&data, &mut out), Ok(true));
                let (mut a, mut b) = (Vec::new(), Vec::new());
                to_screen(&p, &mut a);
                to_screen(&out, &mut b);
                assert!(apart(&a, &b) < 4.0, "{t}: {}", apart(&a, &b));
            }
            // Two seconds at 3 Mbit/s.
            assert!(bytes < 900_000, "{bytes}");
        }
    }

    /// Many small pictures in one packet could keep this PC busy for
    /// minutes.
    #[test]
    fn a_packet_holds_one_picture() {
        let mut e = Vp9Packer::new(640, 360, 30, 3_000_000, 2, false).unwrap();
        let (a, _) = e.pack(&picture(640, 360, 0), 1, true).unwrap();
        let (b, _) = e.pack(&picture(640, 360, 1), 1, false).unwrap();
        let mut out = Picture::default();
        let mut d = Vp9Unpacker::new(2).unwrap();
        assert_eq!(d.unpack(&a, &mut out), Ok(true));
        assert_eq!(d.unpack(&b, &mut out), Ok(true));
        let mut joined = a.clone();
        joined.extend_from_slice(&b);
        let mut d = Vp9Unpacker::new(2).unwrap();
        assert!(d.unpack(&joined, &mut out).is_err());
        // The same with the list of sizes VP9 has for that.
        let mark = 0b1100_0000 | 3 << 3 | 1;
        joined.push(mark);
        for n in [a.len(), b.len()] {
            joined.extend((n as u32).to_le_bytes());
        }
        joined.push(mark);
        let mut d = Vp9Unpacker::new(2).unwrap();
        assert!(d.unpack(&joined, &mut out).is_err());
    }

    #[test]
    fn it_keeps_to_the_speed_asked_for() {
        let mut e = Vp9Packer::new(1280, 720, 60, 6_000_000, 4, false).unwrap();
        let mut noise = 1u32;
        let mut sizes = [0usize; 2];
        for (half, size) in sizes.iter_mut().enumerate() {
            if half == 1 {
                assert!(e.set_speed(2_000_000, 60));
            }
            for t in 0..90 {
                let mut p = picture(1280, 720, t);
                for y in p.y.iter_mut() {
                    noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *y = y.wrapping_add((noise >> 29) as u8);
                }
                let (d, _) = e.pack(&p, 1, false).unwrap();
                // The change takes a moment to settle.
                *size += if t >= 30 { d.len() } else { 0 };
            }
        }
        let bps = |n: usize| n * 8;
        assert!(bps(sizes[0]) < 8_000_000, "{}", bps(sizes[0]));
        assert!(bps(sizes[1]) < 3_200_000, "{}", bps(sizes[1]));
    }

    #[test]
    fn wrong_sizes_are_refused() {
        assert!(Vp9Packer::new(0, 0, 30, 1, 1, false).is_none());
        assert!(Vp9Packer::new(641, 360, 30, 1_000_000, 1, false).is_none());
        assert!(Vp9Packer::new(MAX_W + 2, 360, 30, 1_000_000, 1, false).is_none());
        let mut e = Vp9Packer::new(64, 64, 30, 1_000_000, 1, false).unwrap();
        assert!(e.pack(&Picture::new(64, 62), 1, false).is_none());
        let mut half = Picture::new(64, 64);
        half.u.pop();
        assert!(e.pack(&half, 1, false).is_none());
    }

    #[test]
    fn damaged_and_made_up_data_does_no_harm() {
        let mut e = Vp9Packer::new(320, 180, 30, 1_000_000, 1, false).unwrap();
        let good: Vec<Vec<u8>> = (0..30)
            .map(|t| e.pack(&picture(320, 180, t), 1, t % 10 == 0).unwrap().0)
            .collect();
        let mut x = 99u64;
        let mut rnd = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as usize
        };
        let mut out = Picture::default();
        let mut d = Vp9Unpacker::new(2).unwrap();
        assert_eq!(d.unpack(&[], &mut out), Err(Damaged));
        assert_eq!(
            d.unpack(&good[1], &mut out),
            Err(Damaged),
            "no key frame yet"
        );
        for i in 0..3000 {
            let mut b = good[i % good.len()].clone();
            match i % 4 {
                0 => {}
                1 => b.truncate(rnd() % b.len()),
                2 => {
                    for _ in 0..1 + rnd() % 8 {
                        let n = b.len();
                        b[rnd() % n] = rnd() as u8;
                    }
                }
                _ => b = (0..rnd() % 400).map(|_| rnd() as u8).collect(),
            }
            let _ = d.unpack(&b, &mut out);
            assert!(out.w <= MAX_W && out.h <= MAX_H && out.is_whole());
        }
        // And it still works after all that.
        assert_eq!(d.unpack(&good[0], &mut out), Ok(true));
        assert_eq!((out.w, out.h), (320, 180));
    }

    /// Not a check, a measurement: `cargo test --release -p lantern-video
    /// how_fast -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn how_fast() {
        for (w, h) in [(1280, 720), (1920, 1080), (2560, 1440)] {
            let raw: Vec<_> = (0..30).map(|t| scene(w, h, t)).collect();
            let mut e = Vp9Packer::new(w, h, 60, 15_000_000, crate::threads(), false).unwrap();
            let mut d = Vp9Unpacker::new(crate::threads()).unwrap();
            let (mut turner, mut p, mut out, mut px) = (
                Turner::default(),
                Picture::default(),
                Picture::default(),
                Vec::new(),
            );
            let mut took = [0f64; 4];
            for r in raw.iter().chain(&raw) {
                let mut at = std::time::Instant::now();
                let mut lap = |i: usize| {
                    took[i] += at.elapsed().as_secs_f64() * 1000.0 / 60.0;
                    at = std::time::Instant::now();
                };
                turner.turn(
                    Source {
                        format: Format::Bgrx,
                        w,
                        h,
                        stride: w * 4,
                        data: r,
                    },
                    (w, h),
                    &mut p,
                );
                lap(0);
                let (data, _) = e.pack(&p, 1, false).unwrap();
                lap(1);
                d.unpack(&data, &mut out).unwrap();
                lap(2);
                to_screen(&out, &mut px);
                lap(3);
            }
            println!(
                "{w}x{h}: colors {:.1} ms, pack {:.1} ms, unpack {:.1} ms, back {:.1} ms",
                took[0], took[1], took[2], took[3]
            );
        }
    }
}
