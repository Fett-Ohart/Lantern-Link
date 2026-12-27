// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! Looks after people's ears: when the sound from another PC runs away
//! (a mic that hears its own sound from the other PC's speakers howls
//! louder and louder), it's stopped before it hurts.
//!
//! Music, even music made very loud, doesn't stay this close to the top for
//! a whole second; a howl does.
//!
//! A sudden blast is softened too: sound much louder than what played before
//! comes up over a second or so instead of all at once.

use crate::link_api::BLOCK_SAMPLES;

/// Blocks of 5 ms looked at together.
const WINDOW: usize = 20;
/// As loud as this (a share of the most there is, averaged over the window)
/// counts as too loud: -4 dB. A plain full-scale tone is at -3 dB.
const TOO_LOUD: f64 = 0.63;
/// For this many windows on end: 0.8 seconds.
const LASTS: u32 = 8;
/// Above this the sound is held down at once: the peaks stay under -1 dB.
const CEILING: f32 = 29_204.0;

/// Up to this loud (over one block) nothing is held back: -12 dB, as loud
/// as music usually is on average.
const EASY: f32 = 0.25;
/// Louder than that comes up this much each block: 6 dB in a second.
const UP: f32 = 1.003_472;
/// And what was reached is forgotten this slowly: 1 dB in a second, so the
/// beat of loud music isn't held back again and again.
const FORGET: f32 = 0.999_424;

/// One PC's sound, watched.
#[derive(Default)]
pub struct Loud {
    sum: f64,
    blocks: usize,
    over: u32,
    tripped: bool,
    gain: f32,
    /// As loud as a block may be right now.
    reach: f32,
}

impl Loud {
    pub fn new() -> Self {
        Loud {
            gain: 1.0,
            reach: EASY,
            ..Default::default()
        }
    }

    /// Look at a block and hold its peaks down. Once the sound ran away,
    /// every block comes out silent until `again`.
    pub fn through(&mut self, samples: &mut [i16]) -> bool {
        if self.tripped {
            samples.fill(0);
            return true;
        }
        let n = samples.len().max(1) as f64;
        let power = samples
            .iter()
            .map(|s| (f64::from(*s) / 32768.0).powi(2))
            .sum::<f64>()
            / n;
        self.sum += power;
        self.blocks += 1;
        if self.blocks == WINDOW {
            let level = (self.sum / WINDOW as f64).sqrt();
            self.over = if level > TOO_LOUD { self.over + 1 } else { 0 };
            self.sum = 0.0;
            self.blocks = 0;
            if self.over >= LASTS {
                self.tripped = true;
                samples.fill(0);
                return true;
            }
        }
        let peak = samples
            .iter()
            .map(|s| f32::from(s.unsigned_abs()))
            .fold(0.0, f32::max);
        let block = power.sqrt() as f32;
        let soft = if block > self.reach {
            self.reach / block
        } else {
            1.0
        };
        self.reach = (if block > self.reach {
            self.reach * UP
        } else {
            self.reach * FORGET
        })
        .max(EASY);
        let fits = if peak * soft > CEILING {
            CEILING / peak
        } else {
            soft
        };
        // Down at once, up again over about half a second.
        self.gain = if fits < self.gain {
            fits
        } else {
            (self.gain + 0.01).min(fits)
        };
        if self.gain < 1.0 {
            for s in samples.iter_mut() {
                *s = (f32::from(*s) * self.gain) as i16;
            }
        }
        false
    }

    pub fn tripped(&self) -> bool {
        self.tripped
    }

    /// Let the sound through again.
    pub fn again(&mut self) {
        *self = Loud::new();
    }
}

/// How long one block lasts, for tests elsewhere.
pub const BLOCK_MS: usize = BLOCK_SAMPLES / 2 / 48;

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(level: f64, n: usize) -> Vec<i16> {
        (0..BLOCK_SAMPLES / 2)
            .flat_map(|i| {
                let t = (n * BLOCK_SAMPLES / 2 + i) as f64 / 48_000.0;
                let v = (level * (t * 440.0 * std::f64::consts::TAU).sin() * 32767.0)
                    .clamp(-32768.0, 32767.0) as i16;
                [v, v]
            })
            .collect()
    }

    #[test]
    fn a_howl_is_stopped_within_a_second_and_a_half() {
        let mut l = Loud::new();
        // Growing louder and louder, then pinned to the top.
        let at =
            (0..1000).find(|n| l.through(&mut tone(0.05 * 1.05f64.powi(*n as i32).min(60.0), *n)));
        let ms = at.expect("a howl has to be stopped") * BLOCK_MS;
        assert!(ms < 1_800, "{ms} ms");
        let mut b = tone(1.0, 0);
        l.through(&mut b);
        assert!(b.iter().all(|s| *s == 0), "and stays silent");
        l.again();
        assert!(!l.through(&mut tone(0.2, 0)));
    }

    #[test]
    fn loud_music_plays_on() {
        let mut l = Loud::new();
        for n in 0..4000 {
            // -6 dB on average, with full peaks: as loud as music gets.
            let mut b = tone(0.7, n);
            assert!(!l.through(&mut b), "block {n}");
        }
        // Short shouts at the very top are fine too.
        for n in 0..4000 {
            let mut b = tone(if n % 200 < 100 { 1.4 } else { 0.1 }, n);
            assert!(!l.through(&mut b), "block {n}");
        }
    }

    #[test]
    fn ordinary_sound_isnt_touched() {
        let mut l = Loud::new();
        let (a, mut b) = (tone(0.3, 3), tone(0.3, 3));
        l.through(&mut b);
        assert_eq!(a, b);
    }

    #[test]
    fn a_sudden_blast_comes_up_slowly() {
        let peak = |b: &[i16]| b.iter().map(|s| s.unsigned_abs()).max().unwrap();
        let mut l = Loud::new();
        for n in 0..400 {
            l.through(&mut tone(0.05, n));
        }
        let mut b = tone(1.0, 0);
        l.through(&mut b);
        assert!(peak(&b) < 12_000, "held down at once: {}", peak(&b));
        // Loud music that goes on is let through within two seconds, and
        // stays so.
        let mut l = Loud::new();
        for n in 0..400 {
            l.through(&mut tone(0.7, n));
        }
        let (a, mut b) = (tone(0.7, 9), tone(0.7, 9));
        l.through(&mut b);
        assert!(
            peak(&a).abs_diff(peak(&b)) < 200,
            "{} {}",
            peak(&a),
            peak(&b)
        );
    }
}
