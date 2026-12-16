// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! Test sounds for trying Link between two PCs without any Beacn gear.
//!
//! Every sound is worked out from the block number alone, with plain adding
//! and multiplying, so Linux and Windows make the very same numbers. The
//! receiving PC works out what should have arrived and checks every block
//! sample for sample. The tune is our own, made up for this.

use crate::link_api::{BLOCK_FRAMES, BLOCK_SAMPLES, BLOCK_US, Block, RATE, demo_block, sine};

/// Which test sound to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    /// Two steady tones, a different one in each ear.
    Tones,
    /// A short looping tune with a bass line.
    Music,
    /// A beep in the left ear, then one in the right, every two seconds.
    LeftRight,
}

impl Sound {
    pub const ALL: [Sound; 3] = [Sound::Tones, Sound::Music, Sound::LeftRight];

    pub fn key(self) -> &'static str {
        match self {
            Sound::Tones => "tones",
            Sound::Music => "music",
            Sound::LeftRight => "leftright",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Sound::Tones => "Test tones",
            Sound::Music => "Music",
            Sound::LeftRight => "Left, then right",
        }
    }

    pub fn from_key(k: &str) -> Option<Sound> {
        Sound::ALL
            .into_iter()
            .find(|s| s.key() == k.trim().to_ascii_lowercase())
    }
}

/// Frames in one step of the tune (a quarter of a second).
const STEP: u64 = RATE as u64 / 4;
/// The tune: 32 steps (8 seconds), then it starts again. 0 is a rest.
/// Note frequencies in Hz, written out so both PCs use the same numbers.
const MELODY: [f64; 32] = [
    523.2511, 0.0, 659.2551, 783.9909, 659.2551, 0.0, 587.3295, 523.2511, //
    440.0000, 0.0, 523.2511, 587.3295, 659.2551, 0.0, 0.0, 0.0, //
    587.3295, 0.0, 698.4565, 880.0000, 783.9909, 0.0, 659.2551, 587.3295, //
    523.2511, 0.0, 493.8833, 523.2511, 587.3295, 0.0, 523.2511, 0.0,
];
/// Bass, one note per two steps.
const BASS: [f64; 16] = [
    130.8128, 130.8128, 110.0000, 110.0000, 146.8324, 146.8324, 97.9989, 97.9989, //
    146.8324, 146.8324, 174.6141, 174.6141, 130.8128, 97.9989, 130.8128, 130.8128,
];

/// How loud a note is `t` seconds after it starts, `len` seconds long: a
/// quick rise (no click), then fading out by the end.
fn envelope(t: f64, len: f64) -> f64 {
    let attack = 0.008;
    if t < attack {
        return t / attack;
    }
    let f = 1.0 - (t - attack) / (len - attack);
    let f = f.clamp(0.0, 1.0);
    f * f
}

fn tune(n: u64) -> (f64, f64) {
    let n = n % (STEP * MELODY.len() as u64);
    let step = (n / STEP) as usize;
    let t = (n % STEP) as f64 / RATE as f64;
    let mut m = 0.0;
    let f = MELODY[step];
    if f > 0.0 {
        let e = envelope(t, 0.25);
        m = (sine((t * f).fract()) + 0.3 * sine((t * f * 2.0).fract())) * e;
    }
    let bstep = step / 2;
    let bt = (n % (STEP * 2)) as f64 / RATE as f64;
    let bf = BASS[bstep];
    let b = (sine((bt * bf).fract()) + 0.2 * sine((bt * bf * 3.0).fract())) * envelope(bt, 0.5);
    (m * 0.22 + b * 0.12, m * 0.16 + b * 0.16)
}

fn left_right(n: u64) -> (f64, f64) {
    let cycle = 2 * RATE as u64;
    let n = n % cycle;
    let beep = (0.4 * RATE as f64) as u64;
    let shape = |k: u64| -> f64 {
        let t = k as f64 / RATE as f64;
        let ramp = 0.01;
        let rise = (t / ramp).min(1.0);
        let fall = ((0.4 - t) / ramp).clamp(0.0, 1.0);
        rise.min(fall)
    };
    if n < beep {
        let t = n as f64 / RATE as f64;
        (sine((t * 880.0).fract()) * 0.3 * shape(n), 0.0)
    } else if (RATE as u64..RATE as u64 + beep).contains(&n) {
        let k = n - RATE as u64;
        let t = k as f64 / RATE as f64;
        (0.0, sine((t * 660.0).fract()) * 0.3 * shape(k))
    } else {
        (0.0, 0.0)
    }
}

/// Block `seq` of `sound`, stamped with `sent_us`.
pub fn block(sound: Sound, seq: u32, sent_us: u64) -> Block {
    if sound == Sound::Tones {
        return demo_block(seq, sent_us);
    }
    let mut samples = Vec::with_capacity(BLOCK_SAMPLES);
    let start = seq as u64 * BLOCK_FRAMES as u64;
    for i in 0..BLOCK_FRAMES as u64 {
        let (l, r) = match sound {
            Sound::Music => tune(start + i),
            _ => left_right(start + i),
        };
        samples.push((l.clamp(-1.0, 1.0) * 32767.0) as i16);
        samples.push((r.clamp(-1.0, 1.0) * 32767.0) as i16);
    }
    Block {
        seq,
        sent_us,
        samples,
    }
}

/// Which test sound this block is, if it matches one sample for sample.
pub fn identify(b: &Block) -> Option<Sound> {
    Sound::ALL
        .into_iter()
        .find(|s| block(*s, b.seq, 0).samples == b.samples)
}

/// Sends a test sound at its real speed: call `due` often, and send the
/// blocks it returns.
pub struct Pacer {
    pub sound: Sound,
    start_us: u64,
    next: u32,
}

impl Pacer {
    pub fn new(sound: Sound, now_us: u64) -> Pacer {
        Pacer {
            sound,
            start_us: now_us,
            next: 0,
        }
    }

    /// Blocks due by `now_us` (at most 20, so a stalled PC catches up
    /// without a flood).
    pub fn due(&mut self, now_us: u64) -> Vec<Block> {
        let due = (now_us.saturating_sub(self.start_us) / BLOCK_US) as u32 + 1;
        if due > self.next + 20 {
            // Fell far behind (the PC was busy): skip ahead instead.
            self.next = due - 20;
        }
        let mut v = Vec::new();
        while self.next < due {
            v.push(block(self.sound, self.next, now_us));
            self.next += 1;
        }
        v
    }

    /// A pacer that carries on from block number `first`, so switching the
    /// sound or pausing doesn't start the numbers again (the other PC would
    /// take the new blocks for old ones).
    pub fn continuing(sound: Sound, now_us: u64, first: u32) -> Pacer {
        Pacer {
            sound,
            start_us: now_us.saturating_sub(first as u64 * BLOCK_US),
            next: first,
        }
    }

    pub fn sent(&self) -> u32 {
        self.next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_continuing_pacer_carries_on_numbering() {
        let mut p = Pacer::continuing(Sound::Music, 10_000_000, 500);
        let v = p.due(10_000_000);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].seq, 500);
        let v = p.due(10_000_000 + 3 * BLOCK_US);
        assert_eq!(
            v.iter().map(|b| b.seq).collect::<Vec<_>>(),
            vec![501, 502, 503]
        );
    }

    #[test]
    fn sounds_are_told_apart_and_not_silent() {
        for s in Sound::ALL {
            let mut loud = 0;
            for seq in [0u32, 7, 199, 400, 1234, 5000] {
                let b = block(s, seq, 99);
                assert_eq!(b.samples.len(), BLOCK_SAMPLES);
                let (l, r) = b.peaks();
                if l + r > 0.01 {
                    assert_eq!(identify(&b), Some(s), "{s:?} block {seq}");
                    loud += 1;
                }
            }
            assert!(loud >= 2, "{s:?} is mostly silent");
            assert_eq!(Sound::from_key(s.key()), Some(s));
        }
        assert_eq!(
            identify(&Block {
                seq: 3,
                sent_us: 0,
                samples: vec![1; BLOCK_SAMPLES]
            }),
            None
        );
    }

    #[test]
    fn left_right_goes_left_then_right() {
        let left = block(Sound::LeftRight, 20, 0).peaks();
        let right = block(Sound::LeftRight, 220, 0).peaks();
        assert!(left.0 > 0.1 && left.1 == 0.0, "{left:?}");
        assert!(right.1 > 0.1 && right.0 == 0.0, "{right:?}");
    }

    #[test]
    fn tune_loops_every_eight_seconds() {
        assert_eq!(
            block(Sound::Music, 5, 0).samples,
            block(Sound::Music, 5 + 1600, 0).samples
        );
        // Same numbers every time (nothing depends on the PC).
        let sum: i64 = (0..1600)
            .map(|s| {
                block(Sound::Music, s, 0)
                    .samples
                    .iter()
                    .map(|&x| x as i64)
                    .sum::<i64>()
            })
            .sum();
        let again: i64 = (0..1600)
            .map(|s| {
                block(Sound::Music, s, 0)
                    .samples
                    .iter()
                    .map(|&x| x as i64)
                    .sum::<i64>()
            })
            .sum();
        assert_eq!(sum, again);
    }

    #[test]
    fn pacer_keeps_real_speed() {
        let mut p = Pacer::new(Sound::Tones, 1_000_000);
        assert_eq!(p.due(1_000_000).len(), 1);
        assert_eq!(p.due(1_000_000 + 4_999).len(), 0);
        assert_eq!(p.due(1_000_000 + 5_000).len(), 1);
        assert_eq!(p.due(1_000_000 + 50_000).len(), 9);
        // A long stall skips ahead instead of flooding.
        assert_eq!(p.due(1_000_000 + 10_000_000).len(), 20);
        assert_eq!(p.sent(), 2001);
    }
}
