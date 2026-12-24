// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The headers in front of a packed AV1 picture. Some graphics cards pack
//! only the picture itself and want these from the app, and fill in a few
//! values at the places they're told. Written from the AV1 specification
//! (sections 5.5 and 5.9), for the plain kind of video Lantern Link makes:
//! one tile, one picture back, every picture shown.

use crate::pixels::{MAX_H, MAX_W};

/// What AV1 calls "none" for `primary`.
pub const NONE: u8 = 7;

/// How the video is packed, the same for every picture.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Video {
    pub w: u32,
    pub h: u32,
    pub level: u8,
    /// Superblocks of 128 x 128, not 64 x 64.
    pub big_blocks: bool,
    pub filter_intra: bool,
    pub intra_edge: bool,
    /// Few-colored blocks, as in text.
    pub palette: bool,
    /// Bytes that say how long a part is: some cards want a certain number.
    pub size_bytes: u8,
}

/// What differs from picture to picture. The levels and strengths are where
/// a card starts from; it writes its own over them.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub key: bool,
    /// Counts up by one per picture and starts anew after 255.
    pub order: u8,
    /// Which of the eight places for earlier pictures this one is kept in.
    pub refresh: u8,
    /// The place each of the seven kinds of earlier picture is in.
    pub refs: [u8; 7],
    /// Which of the seven brings what was learned so far, or [`NONE`].
    pub primary: u8,
    pub quantizer: u8,
    /// Smoothing across blocks: up and down, across, then the two colors.
    pub smooth: [u8; 4],
    pub sharpness: u8,
    /// Smooth differently by kind of block, the usual way.
    pub deltas: bool,
    pub damping: u8,
    /// 0 to 3: there are 1, 2, 4 or 8 strengths of each.
    pub strength_bits: u8,
    pub strengths: [u8; 8],
    pub color_strengths: [u8; 8],
    /// 0 to 2 for one way everywhere, 4 for the card's choice.
    pub filter: u8,
    pub fine_motion: bool,
    /// The card chooses how blocks are divided further, not always largest.
    pub divide: bool,
    pub few_kinds: bool,
}

/// Where in a packed frame header a card finds what it fills in. In bits,
/// but for `size`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Places {
    /// In bytes: how long the header is.
    pub size: u32,
    pub quantizer: u32,
    pub segments: u32,
    pub smoothing: u32,
    pub strengths: u32,
    pub strengths_len: u32,
    /// The whole header.
    pub all: u32,
}

#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    n: usize,
}

impl Bits {
    fn put(&mut self, value: u32, bits: u32) {
        for i in (0..bits).rev() {
            if self.n.is_multiple_of(8) {
                self.out.push(0);
            }
            *self.out.last_mut().unwrap() |= ((value >> i & 1) as u8) << (7 - self.n % 8);
            self.n += 1;
        }
    }

    fn flag(&mut self, on: bool) {
        self.put(on as u32, 1);
    }

    /// A one and then zeros up to a whole byte, the way a part ends.
    fn end(&mut self) {
        self.put(1, 1);
        self.n = self.out.len() * 8;
    }
}

/// A part of the kind given: its first byte, its length in `bytes` bytes,
/// and `body`.
fn part(kind: u32, bytes: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![(kind << 3 | 2) as u8];
    for i in 0..bytes {
        let more = if i + 1 < bytes { 128 } else { 0 };
        out.push((body.len() >> (7 * i) & 127) as u8 | more);
    }
    out.extend_from_slice(body);
    out
}

/// How many bits a number takes, one at least.
fn bits_for(n: u32) -> u32 {
    (32 - n.leading_zeros()).max(1)
}

/// The smallest level that allows such video (table A.3 in the
/// specification), as its number there.
pub fn level(w: u32, h: u32, fps: u32, bps: u32) -> u8 {
    let (size, speed) = (w as u64 * h as u64, w as u64 * h as u64 * fps as u64);
    // Number, most dots, longest sides, most dots a second, most bits a
    // second (in millions).
    const LEVELS: [(u8, u64, u32, u32, u64, u32); 14] = [
        (0, 147_456, 2048, 1152, 4_423_680, 1),
        (1, 278_784, 2816, 1584, 8_363_520, 3),
        (4, 665_856, 4352, 2448, 19_975_680, 6),
        (5, 1_065_024, 5504, 3096, 31_950_720, 10),
        (8, 2_359_296, 6144, 3456, 70_778_880, 12),
        (9, 2_359_296, 6144, 3456, 141_557_760, 20),
        (12, 8_912_896, 8192, 4352, 267_386_880, 30),
        (13, 8_912_896, 8192, 4352, 534_773_760, 40),
        (14, 8_912_896, 8192, 4352, 1_069_547_520, 60),
        (15, 8_912_896, 8192, 4352, 1_069_547_520, 60),
        (16, 35_651_584, 16384, 8704, 1_069_547_520, 60),
        (17, 35_651_584, 16384, 8704, 2_139_095_040, 100),
        (18, 35_651_584, 16384, 8704, 4_278_190_080, 160),
        (19, 35_651_584, 16384, 8704, 4_278_190_080, 160),
    ];
    LEVELS
        .iter()
        .find(|l| size <= l.1 && w <= l.2 && h <= l.3 && speed <= l.4 && bps <= l.5 * 1_000_000)
        .map_or(19, |l| l.0)
}

/// Superblocks across and down.
fn blocks(v: &Video) -> (u32, u32) {
    let side = if v.big_blocks { 128 } else { 64 };
    (v.w.div_ceil(side), v.h.div_ceil(side))
}

/// Whether one tile holds a whole picture: no wider than 4096, and no bigger
/// than 4096 x 2304. Lantern Link makes no others.
pub fn fits(v: &Video) -> bool {
    let (across, down) = blocks(v);
    let side = if v.big_blocks { 128 } else { 64 };
    (16..=MAX_W as u32).contains(&v.w)
        && (16..=MAX_H as u32).contains(&v.h)
        && across * side <= 4096
        && across * down * side * side <= 4096 * 2304
}

/// The sequence header, which goes before every key frame.
pub fn sequence(v: &Video) -> Vec<u8> {
    let mut b = Bits::default();
    b.put(0, 3); // 8 bits, colors at half size
    b.put(0, 2); // not a still, nor its short header
    b.put(0, 2); // no timing, no display delay
    b.put(0, 5); // one way to watch it
    b.put(0, 12);
    b.put(v.level as u32, 5);
    if v.level > 7 {
        b.put(0, 1); // the main tier
    }
    let (wide, high) = (bits_for(v.w - 1), bits_for(v.h - 1));
    b.put(wide - 1, 4);
    b.put(high - 1, 4);
    b.put(v.w - 1, wide);
    b.put(v.h - 1, high);
    b.put(0, 1); // no frame numbers
    b.flag(v.big_blocks);
    b.flag(v.filter_intra);
    b.flag(v.intra_edge);
    // Two pictures mixed, blended edges, warping, two filters: none.
    b.put(0, 4);
    b.put(1, 1); // pictures have an order,
    b.put(0, 2); // without distances and earlier motion,
    // Each picture says itself whether it has few-colored blocks, or none
    // may. The first asks one more bit: motion in whole dots, said there too.
    b.flag(v.palette);
    if v.palette {
        b.put(1, 1);
    } else {
        b.put(0, 1);
    }
    b.put(7, 3); // and count in 8 bits.
    b.put(0, 1); // never wider than packed
    b.put(1, 1); // strengths against ringing
    b.put(0, 1); // nothing restored
    // 8 bits, in color, of no special kind, video range, place unknown.
    b.put(0, 4);
    b.put(0, 2);
    b.put(0, 1); // both colors are packed alike
    b.put(0, 1); // no grain
    b.end();
    part(1, 1, &b.out)
}

/// One picture's header, as a part of its own.
pub fn frame(v: &Video, f: &Frame) -> (Vec<u8>, Places) {
    let front = 1 + v.size_bytes as u32;
    let mut b = Bits::default();
    let at = |b: &Bits| front * 8 + b.n as u32;
    let mut p = Places {
        size: 1,
        ..Places::default()
    };
    b.put(0, 1); // not one from before
    b.put(if f.key { 0 } else { 1 }, 2);
    b.put(1, 1); // shown
    if !f.key {
        b.put(0, 1); // it needs what came before
    }
    b.put(0, 1); // learns as it goes
    if v.palette {
        b.put(1, 1);
        b.put(0, 1); // motion isn't in whole dots only
    }
    b.put(0, 1); // as big as the video
    b.put(f.order as u32, 8);
    if !f.key {
        b.put(f.primary as u32, 3);
        b.put(f.refresh as u32, 8);
    }
    if !f.key {
        b.put(0, 1); // every place said:
        for r in f.refs {
            b.put(r as u32, 3);
        }
    }
    b.put(0, 1); // shown as big as it is
    if f.key && v.palette {
        b.put(0, 1); // nothing copied within the picture
    }
    if !f.key {
        b.flag(f.fine_motion);
        if f.filter > 3 {
            b.put(1, 1);
        } else {
            b.put(0, 1);
            b.put(f.filter as u32, 2);
        }
        b.put(0, 1); // plain motion only
    }
    b.put(0, 1); // what was learned is kept
    // One tile. Bigger ones aren't made (see `fits`), so what's asked is
    // whether there should be more.
    let (across, down) = blocks(v);
    b.put(1, 1);
    if across > 1 {
        b.put(0, 1);
    }
    if down > 1 {
        b.put(0, 1);
    }
    p.quantizer = at(&b);
    b.put(f.quantizer as u32, 8);
    b.put(0, 3); // the same for brightness, colors, slow and quick changes
    b.put(0, 1); // no tables
    p.segments = at(&b);
    b.put(0, 1);
    if f.quantizer > 0 {
        b.put(0, 1); // the same for every block
    }
    // (With 0 it would be lossless, which has none of what follows. No card
    // is started that way.)
    p.smoothing = at(&b);
    b.put(f.smooth[0] as u32, 6);
    b.put(f.smooth[1] as u32, 6);
    if f.smooth[0] > 0 || f.smooth[1] > 0 {
        b.put(f.smooth[2] as u32, 6);
        b.put(f.smooth[3] as u32, 6);
    }
    b.put(f.sharpness as u32, 3);
    b.flag(f.deltas);
    if f.deltas {
        b.put(0, 1); // the usual ones
    }
    p.strengths = at(&b);
    b.put(f.damping as u32 - 3, 2);
    b.put(f.strength_bits as u32, 2);
    for i in 0..1 << f.strength_bits {
        b.put(f.strengths[i] as u32, 6);
        b.put(f.color_strengths[i] as u32, 6);
    }
    p.strengths_len = at(&b) - p.strengths;
    b.flag(f.divide);
    if !f.key {
        b.put(0, 1); // from one earlier picture at a time
    }
    b.flag(f.few_kinds);
    if !f.key {
        b.put(0, 7); // nothing moves as a whole
    }
    b.put(1, 1);
    p.all = at(&b);
    b.n = b.out.len() * 8;
    (part(3, v.size_bytes, &b.out), p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Unpacker;
    use crate::av1::{Av1Unpacker, tests::picture, with_size};
    use crate::pixels::Picture;

    fn video(palette: bool) -> Video {
        Video {
            w: 320,
            h: 192,
            level: level(320, 192, 60, 1_000_000),
            big_blocks: false,
            filter_intra: false,
            intra_edge: false,
            palette,
            size_bytes: 4,
        }
    }

    /// The pictures of `av1::tests::clip`, taken out of a stream that libaom
    /// made with only the tools Lantern Link says it uses, and what the
    /// headers there said. Its headers aren't kept: ours go before them.
    fn taken_apart(d: &[u8]) -> (bool, Vec<(Frame, &[u8])>) {
        let (palette, mut d) = (d[0] != 0, &d[1..]);
        let mut all = Vec::new();
        while !d.is_empty() {
            let (h, rest) = d.split_at(40);
            let (n, rest) = rest.split_at(4);
            let (tile, rest) = rest.split_at(u32::from_le_bytes(n.try_into().unwrap()) as usize);
            let f = Frame {
                key: h[0] != 0,
                order: h[1],
                refresh: h[2],
                refs: h[3..10].try_into().unwrap(),
                primary: h[10],
                quantizer: h[11],
                smooth: h[12..16].try_into().unwrap(),
                sharpness: h[16],
                deltas: h[17] != 0,
                damping: h[18],
                strength_bits: h[19],
                strengths: h[20..28].try_into().unwrap(),
                color_strengths: h[28..36].try_into().unwrap(),
                filter: h[36],
                fine_motion: h[37] != 0,
                divide: h[38] != 0,
                few_kinds: h[39] != 0,
            };
            all.push((f, tile));
            d = rest;
        }
        (palette, all)
    }

    #[test]
    fn pictures_with_our_headers_come_out_right() {
        for d in [
            &include_bytes!("../tests/data/tiles-320x192.bin")[..],
            &include_bytes!("../tests/data/tiles-text-320x192.bin")[..],
        ] {
            let (palette, all) = taken_apart(d);
            let v = video(palette);
            assert_eq!(all.len(), 12);
            let mut u = Av1Unpacker::new(2).unwrap();
            let mut out = Picture::default();
            for size_bytes in [4, 2] {
                let v = Video { size_bytes, ..v };
                for (t, (f, tile)) in all.iter().enumerate() {
                    let mut data = if f.key { sequence(&v) } else { Vec::new() };
                    data.extend(frame(&v, f).0);
                    data.extend(part(4, size_bytes, tile));
                    assert_eq!(u.unpack(&with_size(320, 180, &data), &mut out), Ok(true));
                    let off = crate::card::unlike(&picture(t as u64), &out);
                    assert!(off < 3.0, "{palette} {t}: {off}");
                }
            }
        }
    }

    #[test]
    fn a_card_is_told_the_right_places() {
        let (palette, all) = taken_apart(include_bytes!("../tests/data/tiles-text-320x192.bin"));
        let v = video(palette);
        for (mut f, _) in all {
            f.smooth = [21, 22, 23, 24];
            let (d, p) = frame(&v, &f);
            let read = |at: u32, n: u32| {
                (at..at + n).fold(0, |v, i| {
                    v << 1 | (d[i as usize / 8] >> (7 - i % 8) & 1) as u32
                })
            };
            assert_eq!(read(p.quantizer, 8), f.quantizer as u32);
            assert_eq!(p.segments, p.quantizer + 12);
            assert_eq!(
                [0, 6, 12, 18].map(|i| read(p.smoothing + i, 6)),
                [21, 22, 23, 24]
            );
            assert_eq!(read(p.strengths, 2), f.damping as u32 - 3);
            assert_eq!(p.strengths_len, 4 + (12 << f.strength_bits));
            // The last bit is a one, and only zeros follow.
            assert_eq!(p.all.div_ceil(8) as usize, d.len());
            assert_eq!(
                read(p.all - 1, d.len() as u32 * 8 - p.all + 1).count_ones(),
                1
            );
            // Its length, in the four bytes after the first.
            let long = (0..4).fold(0, |v, i| {
                v | (d[p.size as usize + i] as usize & 127) << (7 * i)
            });
            assert_eq!(long, d.len() - 5);
        }
    }

    #[test]
    fn levels_and_sizes() {
        for (w, h, fps, mbit, is) in [
            (320, 192, 30, 1, 0),
            (1280, 720, 30, 5, 5),
            (1920, 1088, 30, 10, 8),
            (1920, 1088, 60, 20, 9),
            (1920, 1088, 60, 25, 12),
            (3840, 2160, 60, 40, 13),
            (3840, 2160, 120, 60, 14),
        ] {
            assert_eq!(level(w, h, fps, mbit * 1_000_000), is, "{w} x {h}");
        }
        let one = |w, h| {
            fits(&Video {
                w,
                h,
                ..video(false)
            })
        };
        assert!(one(1920, 1088) && one(3840, 2160) && one(4096, 2304) && one(1088, 1920));
        assert!(!one(4160, 2160) && !one(4096, 2320) && !one(7680, 4320));
    }
}
