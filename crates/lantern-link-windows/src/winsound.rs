// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Windows' sound for the shared engine (app/src/engine.rs), in place of
//! PipeWire. Each recording and each output runs on its own thread, so the
//! engine never waits on Windows:
//! - Everything you hear: all this PC plays except Lantern Link itself, so
//!   sound it plays isn't sent back (Windows 10 May 2020 update and newer;
//!   older Windows records the whole output instead).
//! - One app: that program and the ones it started.
//! - A microphone: only the one picked.
//! - Received sound plays on the output picked, or Windows' default.

use crate::convert::{self, Converter, Spreader};
use crate::sound::{Device, Devices, InKind, SoundIn, SoundOut, SoundSystem};
use crate::wasapi::{self, Source};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The most 5 ms blocks kept for the engine (half a second).
const MAX_BLOCKS: usize = 100;
/// How far ahead received sound is handed to Windows: 30 ms.
const PLAY_AHEAD_MS: u64 = 30;
/// The most received sound kept waiting before the oldest is dropped
/// (150 ms), so playing can't drift further and further behind.
const MAX_WAITING_FRAMES: usize = 7_200;

#[derive(Default)]
struct Shared {
    blocks: Mutex<VecDeque<Vec<i16>>>,
    /// Received sound waiting to be played (left, right, ...).
    pending: Mutex<Vec<i16>>,
    dead: AtomicBool,
    stop: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct WinIn(Arc<Shared>);

impl SoundIn for WinIn {
    fn take_block(&mut self) -> Option<Vec<i16>> {
        lock(&self.0.blocks).pop_front()
    }
    fn alive(&self) -> bool {
        !self.0.dead.load(Ordering::Relaxed)
    }
}

impl Drop for WinIn {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

struct WinOut(Arc<Shared>);

impl SoundOut for WinOut {
    fn push(&mut self, samples: &[i16]) {
        let mut p = lock(&self.0.pending);
        p.extend_from_slice(samples);
        let max = MAX_WAITING_FRAMES * 2;
        if p.len() > max {
            let cut = p.len() - max;
            p.drain(..cut);
        }
    }
    fn alive(&self) -> bool {
        !self.0.dead.load(Ordering::Relaxed)
    }
}

impl Drop for WinOut {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

/// What to record: a source, or an app by its path.
enum What {
    Source(Source),
    App(String),
}

/// Record on a thread of its own until told to stop. A device that can't
/// be opened, or goes away, marks the stream dead; the engine opens it
/// again a few seconds later.
fn record(what: What, shared: Arc<Shared>) {
    std::thread::spawn(move || {
        lantern_link::turns::take(lantern_link::turns::Turn::Sound);
        wasapi::com_init();
        // (Looked for here: that can take a moment.)
        let app = match &what {
            What::App(key) => wasapi::Running::find(key).map(|r| (r, key.clone())),
            What::Source(_) => None,
        };
        let source = match what {
            What::Source(s) => Some(s),
            What::App(_) => app.as_ref().map(|(a, _)| Source::App(a.pid)),
        };
        let follows = matches!(&source, Some(Source::Output(id)) if id.is_empty());
        let cap = source.and_then(|s| {
            wasapi::Capture::start(&s)
                .map_err(|e| eprintln!("Lantern Link: {e}"))
                .ok()
        });
        let Some(mut cap) = cap else {
            shared.dead.store(true, Ordering::Relaxed);
            return;
        };
        let mut conv = Converter::new(cap.format);
        let rate = u64::from(cap.format.rate);
        let start = Instant::now();
        let mut got: u64 = 0;
        let mut last_packet = Instant::now();
        let mut looked = Instant::now();
        while !shared.stop.load(Ordering::Relaxed) {
            let r = cap.read(|bytes, frames, silent| {
                if silent {
                    conv.push_silence(frames);
                } else {
                    conv.push(bytes, frames);
                }
                got = convert::line_up(start.elapsed(), rate, got + frames as u64);
                last_packet = Instant::now();
            });
            if let Err(e) = r {
                eprintln!("Lantern Link: {e}");
                shared.dead.store(true, Ordering::Relaxed);
                return;
            }
            // The app closed, or another copy of it plays now: looked for
            // again.
            let look = looked.elapsed() > Duration::from_secs(4);
            if look {
                looked = Instant::now();
            }
            // Everything, on a Windows that records one output: another one
            // is the default now.
            if look && follows && cap.moved() {
                shared.dead.store(true, Ordering::Relaxed);
                return;
            }
            if (app.as_ref()).is_some_and(|(a, key)| !a.runs() || (look && a.replaced(key))) {
                shared.dead.store(true, Ordering::Relaxed);
                return;
            }
            // Windows sends nothing while nothing plays: fill the gap with
            // silence so the other PC's sound stays steady.
            let fill = convert::gap_fill(start.elapsed(), last_packet.elapsed(), rate, got);
            if convert::gap_too_long(fill, rate) {
                shared.dead.store(true, Ordering::Relaxed);
                return;
            }
            if fill > 0 {
                conv.push_silence(fill as usize);
                got += fill;
            }
            {
                let mut q = lock(&shared.blocks);
                while let Some(b) = conv.take_block() {
                    q.push_back(b);
                }
                while q.len() > MAX_BLOCKS {
                    q.pop_front();
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    });
}

fn play(output: String, shared: Arc<Shared>) {
    std::thread::spawn(move || {
        lantern_link::turns::take(lantern_link::turns::Turn::Sound);
        wasapi::com_init();
        let mut out = match wasapi::Render::open(&output) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("Lantern Link: {e}");
                shared.dead.store(true, Ordering::Relaxed);
                return;
            }
        };
        let mut sp = Spreader::new(out.format);
        let mut settle = convert::Settle::default();
        let start = Instant::now();
        let ahead_of = |out: &wasapi::Render| {
            let ahead = (u64::from(out.format.rate) * PLAY_AHEAD_MS / 1000) as u32;
            ahead.min(out.buffer_frames)
        };
        let mut ahead = ahead_of(&out);
        let mut looked = Instant::now();
        while !shared.stop.load(Ordering::Relaxed) {
            // The default one follows Windows' choice, as other apps do.
            if output.is_empty() && looked.elapsed() > Duration::from_secs(1) {
                looked = Instant::now();
                if out.moved()
                    && let Ok(o) = wasapi::Render::open("")
                {
                    out = o;
                    sp = Spreader::new(out.format);
                    ahead = ahead_of(&out);
                }
            }
            let new: Vec<i16> = std::mem::take(&mut *lock(&shared.pending));
            sp.push(&new);
            sp.keep_newest(MAX_WAITING_FRAMES);
            let queued = match out.queued() {
                Ok(q) => q,
                Err(e) => {
                    eprintln!("Lantern Link: {e}");
                    shared.dead.store(true, Ordering::Relaxed);
                    return;
                }
            };
            let room = ahead.saturating_sub(queued);
            if room > 0 && sp.waiting() > 1 {
                let (bytes, frames) = sp.take(room as usize);
                if let Err(e) = out.write(&bytes, frames as u32) {
                    eprintln!("Lantern Link: {e}");
                    shared.dead.store(true, Ordering::Relaxed);
                    return;
                }
            }
            sp.settle(&mut settle, start.elapsed());
            std::thread::sleep(Duration::from_millis(3));
        }
    });
}

fn listed(list: Result<Vec<(String, String)>, String>) -> Option<Vec<Device>> {
    let mut v: Vec<Device> = list
        .ok()?
        .into_iter()
        .map(|(label, name)| Device { name, label })
        .collect();
    v.sort_by_key(|d| (d.label.to_lowercase(), d.name.clone()));
    // Two with the same name: tell them apart, always the same way round.
    for i in (1..v.len()).rev() {
        let same = |j: &usize| v[*j].label == v[i].label;
        let before = (0..i).filter(same).count();
        if before > 0 {
            v[i].label += &format!(" ({})", before + 1);
        }
    }
    Some(v)
}

#[cfg(test)]
#[test]
fn devices_with_the_same_name_are_told_apart() {
    let d = |label: &str, id: &str| (label.to_string(), id.to_string());
    let v = listed(Ok(vec![
        d("Mic", "{c}"),
        d("Line", "{x}"),
        d("Mic", "{a}"),
        d("Mic", "{b}"),
    ]))
    .unwrap();
    let v: Vec<_> = v.iter().map(|d| (&d.label[..], &d.name[..])).collect();
    assert_eq!(
        v,
        [
            ("Line", "{x}"),
            ("Mic", "{a}"),
            ("Mic (2)", "{b}"),
            ("Mic (3)", "{c}")
        ]
    );
    assert_eq!(listed(Err("no answer".into())), None);
}

fn list_devices() -> Option<Devices> {
    wasapi::com_init();
    let outputs = listed(wasapi::outputs())?;
    // (No answer isn't the same as no microphones: then the last list counts.)
    let mics = listed(wasapi::mics())?;
    let apps = wasapi::sound_apps()
        .into_iter()
        .map(|key| Device {
            label: wasapi::file_name(&key).to_string(),
            name: key,
        })
        .collect();
    Some(Devices {
        handles_sound: true,
        outputs,
        mics,
        apps,
        lantern: false,
    })
}

impl SoundSystem {
    /// The real one on Windows: WASAPI.
    pub fn windows() -> SoundSystem {
        SoundSystem {
            open_in: Box::new(|kind| {
                let what = match kind {
                    // Everything but Lantern Link itself; older Windows
                    // records the whole default output.
                    InKind::All | InKind::Others if wasapi::leaves_apps_out() => {
                        What::Source(Source::AllBut(std::process::id()))
                    }
                    InKind::All | InKind::Others => What::Source(Source::Output(String::new())),
                    InKind::Mic(id) => What::Source(Source::Mic(id.clone())),
                    InKind::App(key) => What::App(key.clone()),
                    // Lantern Audio's mixes and Link's own devices are Linux only.
                    InKind::Mix(_) | InKind::Apps(..) => return None,
                };
                let shared = Arc::new(Shared::default());
                record(what, shared.clone());
                Some(Box::new(WinIn(shared)) as Box<dyn SoundIn>)
            }),
            open_out: Box::new(|output, _label| {
                let shared = Arc::new(Shared::default());
                play(output.to_string(), shared.clone());
                Some(Box::new(WinOut(shared)) as Box<dyn SoundOut>)
            }),
            // `open_out` plays on the speakers here.
            open_speakers: Box::new(|_, _| None),
            list: Box::new(list_devices),
            works: true,
        }
    }
}
