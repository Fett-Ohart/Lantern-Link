// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Pictures as video formats want them (brightness and color kept apart,
//! color at half size), and turning screen and camera pictures into that and
//! back, at any size.
//!
//! Colors follow BT.709, the standard for HD video.

/// The biggest picture taken (8K).
pub const MAX_W: usize = 7680;
pub const MAX_H: usize = 4320;

/// A picture as video formats want it: `y` is brightness, `u` and `v` are
/// color at half the width and height. Both sides are even.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl Picture {
    pub fn new(w: usize, h: usize) -> Picture {
        let mut p = Picture::default();
        p.resize(w, h);
        p
    }

    /// Set the size; what's in the picture afterwards is whatever was there.
    pub fn resize(&mut self, w: usize, h: usize) {
        assert!(w.is_multiple_of(2) && h.is_multiple_of(2));
        (self.w, self.h) = (w, h);
        self.y.resize(w * h, 16);
        self.u.resize(w * h / 4, 128);
        self.v.resize(w * h / 4, 128);
    }

    pub fn is_whole(&self) -> bool {
        self.y.len() == self.w * self.h
            && self.u.len() == self.w * self.h / 4
            && self.v.len() == self.u.len()
    }
}

/// How a picture from a screen or camera lies in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Four bytes a pixel: blue, green, red, unused. What screens give.
    Bgrx,
    /// The same with red first.
    Rgbx,
    /// Cameras: two pixels in four bytes (Y U Y V).
    Yuyv,
    /// Cameras: brightness, then color pairs at half size.
    Nv12,
}

/// A picture in memory, not owned.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub format: Format,
    pub w: usize,
    pub h: usize,
    /// Bytes from one row to the next.
    pub stride: usize,
    pub data: &'a [u8],
}

impl Source<'_> {
    /// Whether the data really holds a picture of that size.
    fn fits(&self) -> bool {
        let (w, h) = (self.w, self.h);
        if !(2..=2 * MAX_W).contains(&w) || !(2..=2 * MAX_H).contains(&h) {
            return false;
        }
        let row = match self.format {
            Format::Bgrx | Format::Rgbx => w * 4,
            Format::Yuyv => w.div_ceil(2) * 4,
            Format::Nv12 => w.next_multiple_of(2),
        };
        let rows = match self.format {
            Format::Nv12 => h + h.div_ceil(2),
            _ => h,
        };
        self.stride >= row
            && self
                .stride
                .checked_mul(rows - 1)
                .and_then(|n| n.checked_add(row))
                .is_some_and(|n| self.data.len() >= n)
    }
}

/// The biggest size with even sides that fits in `max` and keeps the shape
/// of `w` by `h`. Never bigger than the picture itself.
pub fn fit(w: usize, h: usize, max: (usize, usize)) -> (usize, usize) {
    let (w, h) = (w.max(2), h.max(2));
    let mut s = (max.0 as f64 / w as f64).min(max.1 as f64 / h as f64);
    if s >= 1.0 {
        s = 1.0;
    }
    let even = |v: usize| ((v as f64 * s).round() as usize & !1).max(16);
    (even(w), even(h))
}

/// Runs `$f` with the processor's wide instructions where it has them.
macro_rules! wide {
    ($(#[$m:meta])* fn $name:ident($($a:ident: $t:ty),* $(,)?) $body:block) => {
        $(#[$m])*
        fn $name($($a: $t),*) {
            #[inline(always)]
            fn plain($($a: $t),*) $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                fn quick($($a: $t),*) { plain($($a),*) }
                if std::arch::is_x86_feature_detected!("avx2") {
                    // SAFETY: the processor has them, asked just above.
                    return unsafe { quick($($a),*) };
                }
            }
            plain($($a),*)
        }
    };
}

wide! {
    /// One row of brightness from four-byte pixels with red at `R`.
    fn row_y(src: &[u8], out: &mut [u8], red_first: bool) {
        let (cr, cb) = if red_first { (16u16, 47u16) } else { (47, 16) };
        for (p, o) in src.chunks_exact(4).zip(out) {
            // Byte 0 and 2 are blue and red (or red and blue).
            let v = cb * p[0] as u16 + 157 * p[1] as u16 + cr * p[2] as u16 + 128;
            *o = 16 + (v >> 8) as u8;
        }
    }
}

wide! {
    /// One row of color from two rows of four-byte pixels.
    fn row_uv(a: &[u8], b: &[u8], u: &mut [u8], v: &mut [u8], red_first: bool) {
        for (((p, q), u), v) in a.chunks_exact(8).zip(b.chunks_exact(8)).zip(u).zip(v) {
            let mean = |i: usize| (p[i] as i32 + p[i + 4] as i32 + q[i] as i32 + q[i + 4] as i32 + 2) >> 2;
            let (x, g, z) = (mean(0), mean(1), mean(2));
            let (r, b) = if red_first { (x, z) } else { (z, x) };
            *u = (((-26 * r - 86 * g + 112 * b + 128) >> 8) + 128) as u8;
            *v = (((112 * r - 102 * g - 10 * b + 128) >> 8) + 128) as u8;
        }
    }
}

wide! {
    /// One row of screen pixels (blue first) from a picture's rows.
    fn row_bgrx(y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
        for (((o, y), u), v) in out.chunks_exact_mut(8).zip(y.chunks_exact(2)).zip(u).zip(v) {
            let (u, v) = (*u as i32 - 128, *v as i32 - 128);
            let (r, g, b) = (459 * v + 128, -55 * u - 136 * v + 128, 541 * u + 128);
            for i in 0..2 {
                let c = 298 * (y[i] as i32 - 16);
                o[i * 4] = ((c + b) >> 8).clamp(0, 255) as u8;
                o[i * 4 + 1] = ((c + g) >> 8).clamp(0, 255) as u8;
                o[i * 4 + 2] = ((c + r) >> 8).clamp(0, 255) as u8;
                o[i * 4 + 3] = 255;
            }
        }
    }
}

wide! {
    /// Cameras give colors by the older rules (BT.601); bring them to
    /// BT.709: two pixels of brightness and the color they share.
    fn row_709(y: &mut [u8], y2: &mut [u8], u: &mut [u8], v: &mut [u8]) {
        for (((a, b), u), v) in y.chunks_exact_mut(2).zip(y2.chunks_exact_mut(2)).zip(u).zip(v) {
            let (cb, cr) = (*u as i32 - 128, *v as i32 - 128);
            let less = (-30 * cb - 53 * cr + 128) >> 8;
            for p in a.iter_mut().chain(b) {
                *p = (*p as i32 + less).clamp(0, 255) as u8;
            }
            *u = (128 + ((261 * cb + 29 * cr + 128) >> 8)).clamp(0, 255) as u8;
            *v = (128 + ((19 * cb + 262 * cr + 128) >> 8)).clamp(0, 255) as u8;
        }
    }
}

wide! {
    /// Mix two rows of bytes: `f` of 256 parts of `b`, the rest `a`.
    fn mix_rows(a: &[u8], b: &[u8], f: u16, out: &mut [u8]) {
        for ((a, b), o) in a.iter().zip(b).zip(out) {
            *o = ((*a as u16 * (256 - f) + *b as u16 * f + 128) >> 8) as u8;
        }
    }
}

wide! {
    /// Halve two rows of four-byte pixels into one.
    fn halve_4(a: &[u8], b: &[u8], out: &mut [u8]) {
        for ((p, q), o) in a.chunks_exact(8).zip(b.chunks_exact(8)).zip(out.chunks_exact_mut(4)) {
            for i in 0..4 {
                o[i] = ((p[i] as u16 + p[i + 4] as u16 + q[i] as u16 + q[i + 4] as u16 + 2) >> 2) as u8;
            }
        }
    }
}

wide! {
    /// Halve two rows of single bytes into one.
    fn halve_1(a: &[u8], b: &[u8], out: &mut [u8]) {
        for ((p, q), o) in a.chunks_exact(2).zip(b.chunks_exact(2)).zip(out) {
            *o = ((p[0] as u16 + p[1] as u16 + q[0] as u16 + q[1] as u16 + 2) >> 2) as u8;
        }
    }
}

/// Split work over rows between a few threads.
fn split<'a, T: Send + 'a>(parts: Vec<T>, work: impl Fn(T) + Sync) {
    std::thread::scope(|s| {
        let mut parts = parts.into_iter();
        let mine = parts.next();
        for p in parts {
            let work = &work;
            s.spawn(move || work(p));
        }
        if let Some(p) = mine {
            work(p);
        }
    });
}

/// Turns pictures from a screen or camera into [`Picture`]s, at another size
/// if wanted. Keeps its working memory between pictures.
#[derive(Default)]
pub struct Turner {
    half: Vec<u8>,
    sized: Vec<u8>,
    planes: [Vec<u8>; 3],
}

impl Turner {
    /// Turn `src` into `out` at `size` (even sides). False if `src` doesn't
    /// hold the picture it says.
    pub fn turn(&mut self, src: Source, size: (usize, usize), out: &mut Picture) -> bool {
        let (tw, th) = size;
        if !src.fits() || tw < 2 || th < 2 || tw > MAX_W || th > MAX_H || (tw | th) & 1 != 0 {
            return false;
        }
        out.resize(tw, th);
        match src.format {
            Format::Bgrx | Format::Rgbx => {
                let red_first = src.format == Format::Rgbx;
                let sized = shrink(
                    src.data,
                    src.stride,
                    (src.w, src.h),
                    (tw, th),
                    4,
                    &mut self.half,
                    &mut self.sized,
                );
                let (data, stride) = sized.unwrap_or((src.data, src.stride));
                pack(data, stride, out, red_first);
            }
            Format::Yuyv => {
                let (w, h) = (src.w & !1, src.h & !1);
                self.apart(w, h);
                let [y, u, v] = &mut self.planes;
                for r in 0..h {
                    let row = &src.data[r * src.stride..][..w * 2];
                    for (o, p) in y[r * w..][..w].iter_mut().zip(row.chunks_exact(2)) {
                        *o = p[0];
                    }
                    if r % 2 == 0 {
                        let c = r / 2 * (w / 2);
                        for (i, p) in row.chunks_exact(4).enumerate() {
                            u[c + i] = p[1];
                            v[c + i] = p[3];
                        }
                    }
                }
                self.size_planes(w, h, out);
            }
            Format::Nv12 => {
                let (w, h) = (src.w & !1, src.h & !1);
                self.apart(w, h);
                let [y, u, v] = &mut self.planes;
                for r in 0..h {
                    y[r * w..][..w].copy_from_slice(&src.data[r * src.stride..][..w]);
                }
                for r in 0..h / 2 {
                    let row = &src.data[(src.h + r) * src.stride..][..w];
                    for (i, p) in row.chunks_exact(2).enumerate() {
                        u[r * (w / 2) + i] = p[0];
                        v[r * (w / 2) + i] = p[1];
                    }
                }
                self.size_planes(w, h, out);
            }
        }
        true
    }

    fn apart(&mut self, w: usize, h: usize) {
        let [y, u, v] = &mut self.planes;
        y.resize(w * h, 0);
        u.resize(w * h / 4, 0);
        v.resize(w * h / 4, 0);
    }

    fn size_planes(&mut self, w: usize, h: usize, out: &mut Picture) {
        let (tw, th) = (out.w, out.h);
        let outs = [
            (&mut out.y, (w, h), (tw, th)),
            (&mut out.u, (w / 2, h / 2), (tw / 2, th / 2)),
            (&mut out.v, (w / 2, h / 2), (tw / 2, th / 2)),
        ];
        for ((dst, from, to), src) in outs.into_iter().zip(&self.planes) {
            match shrink(src, from.0, from, to, 1, &mut self.half, &mut self.sized) {
                Some((d, _)) => dst.copy_from_slice(&d[..to.0 * to.1]),
                None => dst.copy_from_slice(&src[..to.0 * to.1]),
            }
        }
        let colors = out
            .u
            .chunks_exact_mut(tw / 2)
            .zip(out.v.chunks_exact_mut(tw / 2));
        for (rows, (u, v)) in out.y.chunks_exact_mut(2 * tw).zip(colors) {
            let (a, b) = rows.split_at_mut(tw);
            row_709(a, b, u, v);
        }
    }
}

/// Bring a picture of `n` bytes a pixel to another size. `None` when it has
/// that size already. Halves it first as often as that helps, so a big
/// screen made small stays smooth, then mixes neighbors.
fn shrink<'a>(
    src: &'a [u8],
    stride: usize,
    from: (usize, usize),
    to: (usize, usize),
    n: usize,
    half: &'a mut Vec<u8>,
    sized: &'a mut Vec<u8>,
) -> Option<(&'a [u8], usize)> {
    if from == to {
        return None;
    }
    let (mut w, mut h) = from;
    let mut halved = false;
    while w >= 2 * to.0 && h >= 2 * to.1 {
        let (hw, hh) = (w / 2, h / 2);
        let row = hw * n;
        let mut next = std::mem::take(sized);
        next.resize(hw * hh * n, 0);
        {
            let (d, s): (&[u8], usize) = if halved { (half, w * n) } else { (src, stride) };
            let bands = hh.div_ceil(crate::threads().min(3));
            split(
                next.chunks_mut(bands * row).enumerate().collect(),
                |(b, part)| {
                    for (i, o) in part.chunks_exact_mut(row).enumerate() {
                        let r = (b * bands + i) * 2;
                        let (p, q) = (&d[r * s..][..row * 2], &d[(r + 1) * s..][..row * 2]);
                        if n == 4 {
                            halve_4(p, q, o)
                        } else {
                            halve_1(p, q, o)
                        }
                    }
                },
            );
        }
        *sized = std::mem::replace(half, next);
        halved = true;
        (w, h) = (hw, hh);
    }
    if (w, h) == to {
        return Some((&half[..], w * n));
    }
    let (tw, th) = to;
    // Where each new pixel's middle falls between the old ones.
    let place = |i: usize, new: usize, old: usize| {
        let at = ((2 * i + 1) * old * 128 / new) as isize - 128;
        let at = at.clamp(0, ((old - 1) * 256) as isize) as usize;
        (at / 256, (at % 256) as u16)
    };
    let across: Vec<(usize, u16)> = (0..tw).map(|x| place(x, tw, w)).collect();
    sized.resize(tw * th * n, 0);
    let (d, s): (&[u8], usize) = if halved { (half, w * n) } else { (src, stride) };
    let bands = th.div_ceil(crate::threads().min(3));
    split(
        sized.chunks_mut(bands * tw * n).enumerate().collect(),
        |(b, part)| {
            let mut line = vec![0u8; w * n];
            for (i, o) in part.chunks_exact_mut(tw * n).enumerate() {
                let (r, f) = place(b * bands + i, th, h);
                let below = (r + 1).min(h - 1);
                mix_rows(&d[r * s..][..w * n], &d[below * s..][..w * n], f, &mut line);
                if w == tw {
                    o.copy_from_slice(&line);
                    continue;
                }
                for (o, &(x, f)) in o.chunks_exact_mut(n).zip(&across) {
                    let (a, b) = (&line[x * n..][..n], &line[(x + 1).min(w - 1) * n..][..n]);
                    for c in 0..n {
                        o[c] = ((a[c] as u16 * (256 - f) + b[c] as u16 * f + 128) >> 8) as u8;
                    }
                }
            }
        },
    );
    Some((&sized[..], tw * n))
}

/// Four-byte pixels of the picture's own size into the picture.
fn pack(data: &[u8], stride: usize, out: &mut Picture, red_first: bool) {
    let (w, h) = (out.w, out.h);
    let bands = (h / 2).div_ceil(crate::threads().min(3));
    let parts: Vec<_> = out
        .y
        .chunks_mut(bands * 2 * w)
        .zip(out.u.chunks_mut(bands * w / 2))
        .zip(out.v.chunks_mut(bands * w / 2))
        .enumerate()
        .collect();
    split(parts, |(b, ((y, u), v))| {
        let rows = y
            .chunks_exact_mut(2 * w)
            .zip(u.chunks_exact_mut(w / 2))
            .zip(v.chunks_exact_mut(w / 2));
        for (i, ((y, u), v)) in rows.enumerate() {
            let r = (b * bands + i) * 2;
            let (p, q) = (
                &data[r * stride..][..w * 4],
                &data[(r + 1) * stride..][..w * 4],
            );
            let (y0, y1) = y.split_at_mut(w);
            row_y(p, y0, red_first);
            row_y(q, y1, red_first);
            row_uv(p, q, u, v, red_first);
        }
    });
}

/// Turn a picture into screen pixels (blue, green, red, 255), `out` made to
/// hold exactly that.
pub fn to_screen(p: &Picture, out: &mut Vec<u8>) {
    let w = p.w;
    out.resize(w * p.h * 4, 0);
    if !p.is_whole() || w == 0 {
        return;
    }
    let bands = (p.h / 2).div_ceil(crate::threads().min(3)) * 2;
    split(
        out.chunks_mut(bands * w * 4).enumerate().collect(),
        |(b, part)| {
            for (i, o) in part.chunks_exact_mut(w * 4).enumerate() {
                let r = b * bands + i;
                let c = r / 2 * (w / 2);
                row_bgrx(
                    &p.y[r * w..][..w],
                    &p.u[c..][..w / 2],
                    &p.v[c..][..w / 2],
                    o,
                );
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(w: usize, h: usize, stride: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        let mut d = vec![7u8; stride * h];
        for y in 0..h {
            for x in 0..w {
                let [r, g, b] = f(x, y);
                d[y * stride + x * 4..][..4].copy_from_slice(&[b, g, r, 0]);
            }
        }
        d
    }

    fn there_and_back(
        w: usize,
        h: usize,
        stride: usize,
        data: &[u8],
        format: Format,
        size: (usize, usize),
    ) -> Vec<u8> {
        let (mut p, mut out) = (Picture::default(), Vec::new());
        let src = Source {
            format,
            w,
            h,
            stride,
            data,
        };
        assert!(Turner::default().turn(src, size, &mut p));
        assert_eq!((p.w, p.h), size);
        to_screen(&p, &mut out);
        out
    }

    #[test]
    fn colors_come_back_as_they_were() {
        for c in [
            [255, 255, 255],
            [0, 0, 0],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [18, 180, 90],
            [128, 128, 128],
        ] {
            let d = screen(64, 34, 64 * 4 + 12, |_, _| c);
            for size in [(64, 34), (32, 16), (50, 26), (20, 18)] {
                let out = there_and_back(64, 34, 64 * 4 + 12, &d, Format::Bgrx, size);
                for p in out.chunks_exact(4) {
                    let [r, g, b] = c;
                    for (got, want) in p.iter().zip([b, g, r]) {
                        assert!(
                            (*got as i32 - want as i32).abs() <= 4,
                            "{c:?} {p:?} {size:?}"
                        );
                    }
                    assert_eq!(p[3], 255);
                }
            }
            // The same with red first.
            let mut d = d.clone();
            d.chunks_exact_mut(64 * 4 + 12)
                .for_each(|r| r[..256].chunks_exact_mut(4).for_each(|p| p.swap(0, 2)));
            let out = there_and_back(64, 34, 64 * 4 + 12, &d, Format::Rgbx, (64, 34));
            assert!((out[2] as i32 - c[0] as i32).abs() <= 4);
        }
    }

    #[test]
    fn shapes_stay_where_they_are_at_any_size() {
        // Left half white, right half black, with a white bottom quarter.
        let d = screen(640, 360, 2560, |x, y| {
            if x < 320 || y >= 270 {
                [255; 3]
            } else {
                [0; 3]
            }
        });
        for size in [(640, 360), (320, 180), (480, 270), (214, 120), (100, 56)] {
            let out = there_and_back(640, 360, 2560, &d, Format::Bgrx, size);
            let at = |fx: f64, fy: f64| {
                out[((fy * size.1 as f64) as usize * size.0 + (fx * size.0 as f64) as usize) * 4]
            };
            assert!(
                at(0.1, 0.1) > 250 && at(0.45, 0.5) > 250 && at(0.9, 0.9) > 250,
                "{size:?}"
            );
            assert!(at(0.55, 0.1) < 5 && at(0.95, 0.7) < 5, "{size:?}");
        }
    }

    #[test]
    fn camera_pictures_are_read() {
        // The same grey ramp as YUYV and NV12.
        let (w, h) = (64, 32);
        let mut yuyv = Vec::new();
        let mut nv12 = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                yuyv.extend_from_slice(&[(16 + x * 3) as u8, if x % 2 == 0 { 100 } else { 200 }]);
                nv12.push((16 + x * 3) as u8);
            }
        }
        for _ in 0..h / 2 {
            for _ in 0..w / 2 {
                nv12.extend_from_slice(&[100, 200]);
            }
        }
        let mut t = Turner::default();
        let (mut a, mut b) = (Picture::default(), Picture::default());
        assert!(t.turn(
            Source {
                format: Format::Yuyv,
                w,
                h,
                stride: w * 2,
                data: &yuyv
            },
            (w, h),
            &mut a
        ));
        assert!(t.turn(
            Source {
                format: Format::Nv12,
                w,
                h,
                stride: w,
                data: &nv12
            },
            (w, h),
            &mut b
        ));
        assert_eq!(a, b);
        // Brought from the cameras' color rules to HD's.
        assert_eq!((a.y[0], a.y[10], a.u[5], a.v[5]), (4, 34, 108, 200));
        assert!(t.turn(
            Source {
                format: Format::Nv12,
                w,
                h,
                stride: w,
                data: &nv12
            },
            (32, 16),
            &mut b
        ));
        assert!(b.u.iter().all(|u| *u == 108) && b.v.iter().all(|v| *v == 200));
    }

    #[test]
    fn a_picture_smaller_than_it_says_is_refused() {
        let d = vec![0u8; 100 * 100 * 4];
        let mut p = Picture::default();
        let mut t = Turner::default();
        let ok = Source {
            format: Format::Bgrx,
            w: 100,
            h: 100,
            stride: 400,
            data: &d,
        };
        assert!(t.turn(ok, (100, 100), &mut p));
        for bad in [
            Source { h: 101, ..ok },
            Source { w: 101, ..ok },
            Source { stride: 401, ..ok },
            Source {
                stride: usize::MAX,
                ..ok
            },
            Source { w: 0, ..ok },
            Source { h: 1, ..ok },
            Source {
                format: Format::Nv12,
                w: 100,
                stride: 100,
                h: 100,
                data: &d[..14_999],
            },
        ] {
            assert!(!t.turn(bad, (100, 100), &mut p));
        }
        assert!(!t.turn(ok, (101, 100), &mut p));
        // Odd sizes from a window are fine.
        let d = vec![9u8; 33 * 17 * 4];
        assert!(t.turn(
            Source {
                format: Format::Bgrx,
                w: 33,
                h: 17,
                stride: 132,
                data: &d
            },
            (32, 16),
            &mut p
        ));
        assert!(t.turn(
            Source {
                format: Format::Yuyv,
                w: 33,
                h: 17,
                stride: 68,
                data: &d
            },
            (32, 16),
            &mut p
        ));
    }

    #[test]
    fn sizes_keep_the_shape_and_are_even() {
        assert_eq!(fit(3840, 2160, (1920, 1080)), (1920, 1080));
        assert_eq!(fit(1280, 800, (1920, 1080)), (1280, 800));
        assert_eq!(fit(2560, 1080, (1920, 1080)), (1920, 810));
        assert_eq!(fit(1081, 1921, (1920, 1080)), (608, 1080));
        assert_eq!(fit(1, 1, (1920, 1080)), (16, 16));
    }

    /// A camera's plain red and green come out red and green: cameras use
    /// the older color rules.
    #[test]
    fn camera_colors_are_right() {
        // Red and green the BT.601 way.
        for ((y, cb, cr), want) in [((81, 90, 240), [255, 0, 0]), ((145, 54, 34), [0, 255, 0])] {
            let yuyv: Vec<u8> = [y, cb, y, cr].repeat(32 * 16);
            let mut nv12 = vec![y; 64 * 16];
            nv12.extend([cb, cr].repeat(64 * 16 / 4));
            for (format, stride, data) in [(Format::Yuyv, 128, &yuyv), (Format::Nv12, 64, &nv12)] {
                let mut p = Picture::default();
                let src = Source {
                    format,
                    w: 64,
                    h: 16,
                    stride,
                    data,
                };
                assert!(Turner::default().turn(src, (64, 16), &mut p));
                let mut out = Vec::new();
                to_screen(&p, &mut out);
                for (got, want) in [out[2], out[1], out[0]].into_iter().zip(want) {
                    assert!((got as i32 - want).abs() <= 6, "{format:?} {got} {want}");
                }
            }
        }
    }
}
