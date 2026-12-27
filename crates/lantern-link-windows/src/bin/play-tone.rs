// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! A test helper for developers: plays a quiet 440 Hz tone on the default
//! output for some seconds, so an app is playing sound for the app picker
//! to list. Not part of Lantern Link.

#[cfg(windows)]
fn main() {
    use lantern_link::link_api::{BLOCK_SAMPLES, BLOCK_US, RATE};
    use lantern_link_windows::sound::SoundSystem;
    use std::time::{Duration, Instant};
    let secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(30);
    let mut sys = SoundSystem::windows();
    let mut out = (sys.open_out)("", "").expect("an output");
    let (start, mut n, mut ph) = (Instant::now(), 0u64, 0.0f64);
    while start.elapsed() < Duration::from_secs(secs) {
        if start.elapsed().as_micros() < u128::from(n) * u128::from(BLOCK_US) {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        n += 1;
        let mut v = Vec::with_capacity(BLOCK_SAMPLES);
        for _ in 0..BLOCK_SAMPLES / 2 {
            let s = (ph.sin() * 3000.0) as i16;
            ph += 2.0 * std::f64::consts::PI * 440.0 / f64::from(RATE);
            v.push(s);
            v.push(s);
        }
        out.push(&v);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("play-tone is a Windows test helper.");
}
