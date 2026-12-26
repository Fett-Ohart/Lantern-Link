// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Turns sound in whatever shape Windows hands it over (any rate, any number
//! of channels, float or whole numbers) into Link's blocks: 48,000 samples a
//! second, left and right, 16-bit, 240 frames each.
//!
//! Rough test build: a plain straight-line resampler, good enough to hear
//! and measure, not studio quality.

use lantern_link::link_api::{BLOCK_SAMPLES, RATE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleKind {
    F32,
    I16,
    I24,
    I32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
    pub kind: SampleKind,
}

impl Format {
    pub fn bytes_per_sample(&self) -> usize {
        match self.kind {
            SampleKind::F32 | SampleKind::I32 => 4,
            SampleKind::I16 => 2,
            SampleKind::I24 => 3,
        }
    }

    pub fn bytes_per_frame(&self) -> usize {
        self.bytes_per_sample() * self.channels as usize
    }

    pub fn describe(&self) -> String {
        let k = match self.kind {
            SampleKind::F32 => "32-bit float",
            SampleKind::I16 => "16-bit",
            SampleKind::I24 => "24-bit",
            SampleKind::I32 => "32-bit",
        };
        format!("{} Hz, {} channels, {k}", self.rate, self.channels)
    }
}

pub struct Converter {
    fmt: Format,
    /// Input frames per output frame.
    step: f64,
    /// Where the next output frame falls among `held`, counted in input frames.
    pos: f64,
    held: Vec<(f32, f32)>,
    out: Vec<i16>,
}

impl Converter {
    pub fn new(fmt: Format) -> Converter {
        Converter {
            fmt,
            step: fmt.rate as f64 / RATE as f64,
            pos: 0.0,
            held: Vec::new(),
            out: Vec::new(),
        }
    }

    fn sample(&self, b: &[u8]) -> f32 {
        match self.fmt.kind {
            SampleKind::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            SampleKind::I16 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
            SampleKind::I24 => {
                (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0
            }
            SampleKind::I32 => {
                i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0
            }
        }
    }

    /// One frame of any channel count down to left and right. The usual
    /// Windows order is assumed: front left, front right, centre, low
    /// (left out), then the side or back pairs.
    fn stereo(&self, frame: &[u8]) -> (f32, f32) {
        let n = self.fmt.channels as usize;
        let w = self.fmt.bytes_per_sample();
        let ch = |i: usize| self.sample(&frame[i * w..i * w + w]);
        match n {
            0 => (0.0, 0.0),
            1 => {
                let m = ch(0);
                (m, m)
            }
            2 | 3 => (ch(0), ch(1)),
            4 => (ch(0) + 0.707 * ch(2), ch(1) + 0.707 * ch(3)),
            _ => {
                let c = 0.707 * ch(2);
                let mut l = ch(0) + c;
                let mut r = ch(1) + c;
                let mut i = 4;
                while i + 1 < n {
                    l += 0.707 * ch(i);
                    r += 0.707 * ch(i + 1);
                    i += 2;
                }
                (l, r)
            }
        }
    }

    /// Add `frames` frames of raw sound.
    pub fn push(&mut self, bytes: &[u8], frames: usize) {
        let fb = self.fmt.bytes_per_frame();
        let frames = frames.min(bytes.len() / fb.max(1));
        for f in 0..frames {
            let s = self.stereo(&bytes[f * fb..(f + 1) * fb]);
            self.held.push(s);
        }
        self.resample();
    }

    /// Add `frames` frames of silence (Windows sends none while nothing
    /// plays, so the gap is filled to keep the other PC's sound steady).
    pub fn push_silence(&mut self, frames: usize) {
        self.held.extend(std::iter::repeat_n((0.0, 0.0), frames));
        self.resample();
    }

    fn resample(&mut self) {
        let to_i16 = |x: f32| (x.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        while (self.pos as usize) + 1 < self.held.len() {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            let (a, b) = (self.held[i], self.held[i + 1]);
            self.out.push(to_i16(a.0 + (b.0 - a.0) * t));
            self.out.push(to_i16(a.1 + (b.1 - a.1) * t));
            self.pos += self.step;
        }
        let used = (self.pos as usize).min(self.held.len());
        self.held.drain(..used);
        self.pos -= used as f64;
    }

    /// The next whole block, if one is ready.
    pub fn take_block(&mut self) -> Option<Vec<i16>> {
        if self.out.len() < BLOCK_SAMPLES {
            return None;
        }
        Some(self.out.drain(..BLOCK_SAMPLES).collect())
    }
}

/// Frames of silence to add when Windows has sent nothing for a while
/// (it sends no packets at all while nothing plays). `since_start` is how
/// long the recording has run, `since_packet` how long since the last
/// packet, `rate` the output's rate and `got` the frames had so far. Fills
/// up to 10 ms behind the clock, once 30 ms have passed with nothing and
/// more than 20 ms are missing.
pub fn gap_fill(
    since_start: std::time::Duration,
    since_packet: std::time::Duration,
    rate: u64,
    got: u64,
) -> u64 {
    let expected = since_start.as_micros() as u64 * rate / 1_000_000;
    if since_packet > std::time::Duration::from_millis(30) && expected > got + rate / 50 {
        expected - got - rate / 100
    } else {
        0
    }
}

/// The frames had so far, lined up with the PC's clock whenever Windows sends
/// some. A sound device's own clock runs a little slower or faster than the
/// PC's, which adds up over hours and would look like a gap, or hide one.
/// `got` counts what came, silence filled in included; a little ahead (sound
/// that came late, after its gap was filled) stays counted. It moves only a
/// little with each packet: when several are read at once, after a hold-up,
/// the later ones bring what the first seems to lack.
pub fn line_up(since_start: std::time::Duration, rate: u64, got: u64) -> u64 {
    let expected = since_start.as_micros() as u64 * rate / 1_000_000;
    if got < expected {
        (got + rate / 10_000 + 1).min(expected)
    } else {
        got.min(expected + rate / 5)
    }
}

/// The six digits of a pairing code pasted from a chat ("123 456"). None if
/// the text isn't one.
pub fn pasted_code(text: &str) -> Option<String> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    (digits.len() == 6).then_some(digits)
}

/// A gap longer than this isn't quiet music: the PC slept, or was stuck.
/// The recording is opened afresh then, rather than sending hours of
/// silence at once.
pub fn gap_too_long(fill: u64, rate: u64) -> bool {
    fill > 2 * rate
}

/// Write 48 kHz stereo 16-bit sound as a WAV file (developers' check only).
pub fn wav_bytes(samples: &[i16]) -> Vec<u8> {
    let data = samples.len() as u32 * 2;
    let mut v = Vec::with_capacity(44 + data as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&RATE.to_le_bytes());
    v.extend_from_slice(&(RATE * 4).to_le_bytes());
    v.extend_from_slice(&4u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        v.extend_from_slice(&s.to_le_bytes());
    }
    v
}

/// Link's sound (48,000 a second, left and right, 16-bit) made ready for
/// an output that wants another rate, channel count or sample kind. The
/// other direction from `Converter`.
/// The least sound that was waiting since the last look back (see
/// [`Spreader::settle`]).
pub struct Settle {
    since: std::time::Duration,
    low: usize,
}

impl Default for Settle {
    fn default() -> Settle {
        Settle {
            since: std::time::Duration::ZERO,
            low: usize::MAX,
        }
    }
}

pub struct Spreader {
    fmt: Format,
    /// Link frames per output frame.
    step: f64,
    pos: f64,
    held: std::collections::VecDeque<(f32, f32)>,
}

impl Spreader {
    pub fn new(fmt: Format) -> Spreader {
        Spreader {
            fmt,
            step: RATE as f64 / fmt.rate.max(1) as f64,
            pos: 0.0,
            held: Default::default(),
        }
    }

    /// Add Link sound (left, right, left, right ...).
    pub fn push(&mut self, samples: &[i16]) {
        for f in samples.chunks_exact(2) {
            self.held
                .push_back((f[0] as f32 / 32768.0, f[1] as f32 / 32768.0));
        }
    }

    /// How much Link sound is waiting, in Link frames.
    pub fn waiting(&self) -> usize {
        self.held.len()
    }

    /// Keep at most `frames` Link frames waiting, dropping the oldest, so a
    /// player that fell behind catches up instead of lagging more and more.
    pub fn keep_newest(&mut self, frames: usize) {
        while self.held.len() > frames.max(2) {
            self.held.pop_front();
        }
    }

    /// Work off sound that has been waiting for nothing: call with every
    /// look, after taking what there was room for. If more than 10 ms were
    /// never needed for a whole second (the output took a moment to open, or
    /// the PC was busy), all but 5 ms of that is left out, so it isn't heard
    /// late from then on.
    pub fn settle(&mut self, s: &mut Settle, now: std::time::Duration) {
        s.low = s.low.min(self.held.len());
        if now.saturating_sub(s.since) >= std::time::Duration::from_secs(1) {
            if s.low > RATE as usize / 100 {
                self.keep_newest(self.held.len() - s.low + RATE as usize / 200);
            }
            *s = Settle {
                since: now,
                low: usize::MAX,
            };
        }
    }

    fn put(&self, out: &mut Vec<u8>, x: f32) {
        let x = x.clamp(-1.0, 1.0);
        match self.fmt.kind {
            SampleKind::F32 => out.extend_from_slice(&x.to_le_bytes()),
            SampleKind::I16 => out.extend_from_slice(&((x * 32767.0).round() as i16).to_le_bytes()),
            SampleKind::I24 => {
                out.extend_from_slice(&(((x * 8_388_607.0).round() as i32).to_le_bytes())[..3])
            }
            SampleKind::I32 => out
                .extend_from_slice(&(((x as f64) * 2_147_483_647.0).round() as i32).to_le_bytes()),
        }
    }

    /// Up to `frames` frames in the output's own shape, and how many there
    /// are. Left and right go to the first two channels (both halves to a
    /// single channel); any other channels stay silent.
    pub fn take(&mut self, frames: usize) -> (Vec<u8>, usize) {
        let n = self.fmt.channels as usize;
        let mut out = Vec::with_capacity(frames * self.fmt.bytes_per_frame());
        let mut made = 0;
        while made < frames && (self.pos as usize) + 1 < self.held.len() {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            let (a, b) = (self.held[i], self.held[i + 1]);
            let (l, r) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            for c in 0..n {
                let x = match (n, c) {
                    (1, _) => (l + r) * 0.5,
                    (_, 0) => l,
                    (_, 1) => r,
                    _ => 0.0,
                };
                self.put(&mut out, x);
            }
            made += 1;
            self.pos += self.step;
        }
        let used = (self.pos as usize).min(self.held.len());
        self.held.drain(..used);
        self.pos -= used as f64;
        (out, made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_stereo(frames: &[(f32, f32)]) -> Vec<u8> {
        frames
            .iter()
            .flat_map(|(l, r)| l.to_le_bytes().into_iter().chain(r.to_le_bytes()))
            .collect()
    }

    #[test]
    fn sound_that_piled_up_while_the_output_opened_is_worked_off() {
        // 120 ms came before the output was there; from then on 5 ms come
        // and go at a time.
        let run = |piled: usize| {
            let mut sp = Spreader::new(Format {
                rate: 48_000,
                channels: 2,
                kind: SampleKind::F32,
            });
            let mut settle = Settle::default();
            sp.push(&vec![0; piled * 2]);
            for i in 0..800u64 {
                sp.push(&[0; 480]);
                sp.take(240);
                sp.settle(&mut settle, std::time::Duration::from_millis(i * 5));
            }
            sp.waiting()
        };
        assert!(run(48 * 120) <= 48 * 11, "{}", run(48 * 120));
        // A small cushion stays as it is.
        assert_eq!(run(48 * 8), 48 * 8);
    }

    #[test]
    fn same_rate_float_passes_through() {
        let mut c = Converter::new(Format {
            rate: 48_000,
            channels: 2,
            kind: SampleKind::F32,
        });
        let frames: Vec<(f32, f32)> = (0..481)
            .map(|i| (i as f32 / 1000.0, -(i as f32) / 1000.0))
            .collect();
        c.push(&f32_stereo(&frames), frames.len());
        let b = c.take_block().unwrap();
        assert_eq!(b.len(), BLOCK_SAMPLES);
        assert_eq!(b[2], (0.001f32 * 32767.0).round() as i16);
        assert_eq!(b[3], -(0.001f32 * 32767.0).round() as i16);
        assert!(c.take_block().is_some());
        assert!(c.take_block().is_none());
    }

    #[test]
    fn rate_44100_gives_the_right_count_and_pitch() {
        let mut c = Converter::new(Format {
            rate: 44_100,
            channels: 2,
            kind: SampleKind::I16,
        });
        // One second of 1 kHz.
        let mut bytes = Vec::new();
        for i in 0..44_100 {
            let s = ((i as f64 / 44_100.0 * 1000.0 * std::f64::consts::TAU).sin() * 16000.0) as i16;
            bytes.extend_from_slice(&s.to_le_bytes());
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        c.push(&bytes, 44_100);
        let mut out = Vec::new();
        while let Some(b) = c.take_block() {
            out.extend(b);
        }
        let frames = out.len() / 2;
        assert!((47_700..=48_000).contains(&frames), "{frames}");
        // Count upward zero crossings on the left: about 1000 in a second.
        let left: Vec<i16> = out.iter().step_by(2).copied().collect();
        let ups = left.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        assert!((990..=1000).contains(&ups), "{ups}");
    }

    #[test]
    fn surround_and_mono_fold_down() {
        let mut c = Converter::new(Format {
            rate: 48_000,
            channels: 6,
            kind: SampleKind::F32,
        });
        let one: Vec<f32> = vec![0.1, 0.2, 0.0, 0.9, 0.0, 0.0];
        let bytes: Vec<u8> = (0..241)
            .flat_map(|_| one.iter().flat_map(|x| x.to_le_bytes()))
            .collect();
        c.push(&bytes, 241);
        let b = c.take_block().unwrap();
        assert_eq!(
            (b[0], b[1]),
            (
                (0.1f32 * 32767.0).round() as i16,
                (0.2f32 * 32767.0).round() as i16
            )
        );

        let mut m = Converter::new(Format {
            rate: 48_000,
            channels: 1,
            kind: SampleKind::I24,
        });
        let bytes: Vec<u8> = (0..241).flat_map(|_| [0x00u8, 0x00, 0x40]).collect();
        m.push(&bytes, 241);
        let b = m.take_block().unwrap();
        assert_eq!(b[0], b[1]);
        assert_eq!(b[0], (0.5f32 * 32767.0).round() as i16);
    }

    #[test]
    fn gaps_are_filled_only_when_windows_goes_quiet() {
        use std::time::Duration as D;
        // Sound flowing: nothing added, even when a little behind.
        assert_eq!(
            gap_fill(D::from_secs(1), D::from_millis(5), 48_000, 40_000),
            0
        );
        // Quiet for 0.5 s after 1 s of sound: catch up to 10 ms behind.
        assert_eq!(
            gap_fill(D::from_millis(1500), D::from_millis(500), 48_000, 48_000),
            72_000 - 48_000 - 480
        );
        // Just after a fill, nothing more until 20 ms are missing again.
        assert_eq!(
            gap_fill(
                D::from_millis(1500),
                D::from_millis(500),
                48_000,
                72_000 - 480
            ),
            0
        );
        // A whole minute of quiet, step by step: never ahead of the clock.
        let mut got = 0u64;
        for ms in (0..60_000u64).step_by(4) {
            got += gap_fill(D::from_millis(ms), D::from_millis(ms + 31), 44_100, got);
            assert!(got <= ms * 44_100 / 1000);
        }
        assert!(got >= 59_900 * 44_100 / 1000, "{got}");
    }

    /// A microphone that runs for a day on a slightly slow or fast clock,
    /// then sends nothing for 40 ms: only that is filled.
    #[test]
    fn a_days_drift_is_no_gap() {
        use std::time::Duration as D;
        for rate in [47_995u64, 48_005] {
            let mut got = 0u64;
            for ms in (10..86_400_000u64).step_by(10) {
                got = line_up(
                    D::from_millis(ms),
                    48_000,
                    got + rate / 100 + u64::from(ms / 10 % 100 < rate % 100),
                );
            }
            let fill = gap_fill(D::from_millis(86_400_030), D::from_millis(40), 48_000, got);
            assert!(fill <= 48 * 40, "{fill}");
            // And a real pause is still filled, soon after it began.
            assert!(
                gap_fill(D::from_millis(86_400_500), D::from_millis(510), 48_000, got) > 48 * 250
            );
        }
        // A packet that came late, after its gap was filled, isn't filled
        // for twice.
        assert_eq!(line_up(D::from_millis(1000), 48_000, 48_960), 48_960);
        // Held up for 150 ms, then all its packets read at once: hardly ahead.
        let mut got = 48_000;
        for _ in 0..15 {
            got = line_up(D::from_millis(1150), 48_000, got + 480);
        }
        assert!(got < 48 * 1152, "{got}");
    }

    #[test]
    fn a_code_pasted_from_a_chat() {
        assert_eq!(pasted_code("123 456").as_deref(), Some("123456"));
        assert_eq!(pasted_code(" 123-456\r\n").as_deref(), Some("123456"));
        assert_eq!(pasted_code("the code: 123456").as_deref(), Some("123456"));
        assert_eq!(pasted_code("12345"), None);
        assert_eq!(pasted_code("1234567"), None);
    }

    #[test]
    fn a_night_asleep_is_not_filled() {
        use std::time::Duration as D;
        let night = D::from_secs(8 * 3600);
        let fill = gap_fill(night, night, 48_000, 48_000);
        assert!(gap_too_long(fill, 48_000));
        let quiet = gap_fill(D::from_millis(1500), D::from_millis(500), 48_000, 48_000);
        assert!(quiet > 0 && !gap_too_long(quiet, 48_000));
    }

    #[test]
    fn silence_fills() {
        let mut c = Converter::new(Format {
            rate: 44_100,
            channels: 2,
            kind: SampleKind::F32,
        });
        c.push_silence(4410);
        let mut n = 0;
        while let Some(b) = c.take_block() {
            assert!(b.iter().all(|s| *s == 0));
            n += 1;
        }
        assert_eq!(n, 19); // 100 ms is 20 blocks; one frame is held back.
    }

    #[test]
    fn link_sound_is_spread_to_the_output_shape() {
        // 48 kHz stereo to 44.1 kHz, six channels, float: count, pitch,
        // and the extra channels silent.
        let fmt = Format {
            rate: 44_100,
            channels: 6,
            kind: SampleKind::F32,
        };
        let mut sp = Spreader::new(fmt);
        let mut link = Vec::new();
        for i in 0..48_000 {
            let x = (i as f64 * 2.0 * std::f64::consts::PI * 1000.0 / 48_000.0).sin();
            link.push((x * 16000.0) as i16);
            link.push(0);
        }
        sp.push(&link);
        let (bytes, frames) = sp.take(100_000);
        assert!((44_090..=44_100).contains(&frames), "{frames}");
        assert_eq!(bytes.len(), frames * 24);
        let ch = |f: usize, c: usize| {
            let o = f * 24 + c * 4;
            f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]])
        };
        let crossings = (1..frames)
            .filter(|&f| ch(f - 1, 0) < 0.0 && ch(f, 0) >= 0.0)
            .count();
        assert!((995..=1001).contains(&crossings), "{crossings}");
        assert!((0..frames).all(|f| ch(f, 1) == 0.0 && ch(f, 2) == 0.0 && ch(f, 5) == 0.0));
        // Mono gets both halves; 16-bit stays exact at the same rate.
        let mut m = Spreader::new(Format {
            rate: 48_000,
            channels: 1,
            kind: SampleKind::I16,
        });
        m.push(&[1000, 3000, 1000, 3000, 1000, 3000]);
        let (b, n) = m.take(10);
        assert_eq!(n, 2);
        assert_eq!(i16::from_le_bytes([b[0], b[1]]), 2000);
        // Falling behind drops the oldest.
        m.push(&[0; 2000]);
        m.keep_newest(100);
        assert_eq!(m.waiting(), 100);
    }
}
