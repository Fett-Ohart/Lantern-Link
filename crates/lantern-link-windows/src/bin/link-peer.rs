// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! A test helper for developers, Linux only: the Linux Link app's own
//! engine with pretend sound (a 1 kHz tone out, a counter in), so the
//! Windows window can be paired with and tested under Wine. It never
//! prints keys, only the six-digit code it shows, and only to a file.

#[cfg(windows)]
fn main() {
    eprintln!("link-peer is a Linux test helper.");
}

#[cfg(not(windows))]
fn main() {
    peer::run();
}

#[cfg(not(windows))]
mod peer {
    use lantern_link::link_api::{BLOCK_SAMPLES, BLOCK_US, RATE};
    use lantern_link::lock::Lock;
    use lantern_link_windows::engine::{Engine, Options};
    use lantern_link_windows::router::RouterLook;
    use lantern_link_windows::sound::{Devices, InKind, SoundIn, SoundOut, SoundSystem};
    use serde_json::{Value, json};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct Heard {
        samples: AtomicU64,
        peak: AtomicU64,
        crossings: AtomicU64,
        last: Mutex<i16>,
    }

    struct Tone {
        t: u64,
        phase: f64,
        since: Instant,
    }
    impl SoundIn for Tone {
        fn take_block(&mut self) -> Option<Vec<i16>> {
            if self.since.elapsed().as_micros() < u128::from(self.t) * u128::from(BLOCK_US) {
                return None;
            }
            self.t += 1;
            let mut v = Vec::with_capacity(BLOCK_SAMPLES);
            for _ in 0..BLOCK_SAMPLES / 2 {
                let s = (self.phase.sin() * 8000.0) as i16;
                self.phase += 2.0 * std::f64::consts::PI * 1000.0 / f64::from(RATE);
                v.push(s);
                v.push(s);
            }
            Some(v)
        }
    }

    struct Count(Arc<Heard>);
    impl SoundOut for Count {
        fn push(&mut self, samples: &[i16]) {
            let h = &self.0;
            h.samples.fetch_add(samples.len() as u64, Ordering::Relaxed);
            let mut last = h.last.lock().unwrap();
            let mut ups = 0;
            for s in samples.iter().step_by(2) {
                if *last < 0 && *s >= 0 {
                    ups += 1;
                }
                *last = *s;
                h.peak
                    .fetch_max(u64::from(s.unsigned_abs()), Ordering::Relaxed);
            }
            h.crossings.fetch_add(ups, Ordering::Relaxed);
        }
    }

    fn arg(name: &str) -> Option<String> {
        let a: Vec<String> = std::env::args().collect();
        a.iter()
            .position(|x| x == name)
            .and_then(|i| a.get(i + 1).cloned())
    }

    pub fn run() {
        let port = arg("--port").unwrap_or_else(|| "47900".into());
        let dir = PathBuf::from(arg("--dir").unwrap_or_else(|| "/tmp/link-peer".into()));
        let seconds: u64 = arg("--seconds").and_then(|s| s.parse().ok()).unwrap_or(60);
        let mode = arg("--mode").unwrap_or_else(|| "both".into());
        let code_file = arg("--code-file");
        let connect = arg("--connect");
        // A file to send to the first PC it's paired with, once.
        let mut send_file = arg("--send-file");
        let _ = std::fs::create_dir_all(&dir);
        let heard = Arc::new(Heard::default());
        let (h_out, key) = (heard.clone(), dir.join("link-key"));
        let e = Engine::start(Options {
            video: lantern_link_windows::video::pretend(),
            bind: format!("0.0.0.0:{port}"),
            find_at: Vec::new(),
            dir: Some(dir.clone()),
            make_lock: Box::new(move || {
                lantern_lock::key_file::load_or_make(&key)
                    .map(|l| Box::new(l) as Box<dyn Lock>)
                    .map_err(|e| e.to_string())
            }),
            sound: SoundSystem {
                open_in: Box::new(|_k: &InKind| {
                    Some(Box::new(Tone {
                        t: 0,
                        phase: 0.0,
                        since: Instant::now(),
                    }) as Box<dyn SoundIn>)
                }),
                open_out: Box::new(move |_n, _l| {
                    Some(Box::new(Count(h_out.clone())) as Box<dyn SoundOut>)
                }),
                open_speakers: Box::new(|_, _| None),
                list: Box::new(|| {
                    Some(Devices {
                        handles_sound: true,
                        ..Default::default()
                    })
                }),
                works: true,
            },
            router: RouterLook::Off,
            router_port: 0,
            plat: "linux",
        });
        e.call("rename", &[json!("Linux PC")]);
        e.call("set", &[json!("firstRun"), json!(false)]);
        let start = Instant::now();
        let mut asked = connect.is_none();
        let mut wrote = false;
        let mut moded = std::collections::HashSet::new();
        let mut last_print = 0;
        let mut last_samples = 0;
        while start.elapsed() < Duration::from_secs(seconds) {
            std::thread::sleep(Duration::from_millis(200));
            let s: Value = e.snapshot();
            if !asked && start.elapsed() > Duration::from_secs(2) {
                let r = e.call(
                    "connectTo",
                    &[json!(connect.clone().unwrap()), json!(false)],
                );
                println!("connectTo -> {r}");
                asked = true;
            }
            if let (Some(f), false) = (&code_file, wrote) {
                let c = s["shownCode"].as_str().unwrap_or("");
                if c.len() == 6 {
                    let _ = std::fs::write(f, c);
                    println!("code shown (written to the code file)");
                    wrote = true;
                }
            }
            for p in s["peers"].as_array().cloned().unwrap_or_default() {
                let id = p["id"].as_str().unwrap_or("").to_string();
                if !id.is_empty() && moded.insert(id.clone()) {
                    println!(
                        "set mode {mode} -> {}",
                        e.call("setMode", &[json!(id), json!(mode)])
                    );
                }
            }
            if let Some(f) = &send_file
                && let Some(p) = s["peers"].as_array().and_then(|p| p.first())
                && p["files"]["can"] == true
            {
                println!(
                    "send -> {}",
                    e.call("filesSend", &[p["id"].clone(), json!([f])])
                );
                send_file = None;
            }
            let secs = start.elapsed().as_secs();
            if secs != last_print {
                last_print = secs;
                let n = heard.samples.load(Ordering::Relaxed);
                let peers: Vec<String> = s["peers"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|p| {
                        format!(
                            "{} online={} mode={} delay={}",
                            p["name"], p["online"], p["mode"], p["delayMs"]
                        )
                    })
                    .collect();
                let frames = n / 2;
                let hz = if frames > 0 {
                    heard.crossings.load(Ordering::Relaxed) as f64 * f64::from(RATE) / frames as f64
                } else {
                    0.0
                };
                println!(
                    "t={secs} pair={} err={:?} peers={peers:?} got={} (+{}) peak={} ~{hz:.0}Hz",
                    s["pairState"],
                    s["pairError"],
                    n,
                    n - last_samples,
                    heard.peak.load(Ordering::Relaxed)
                );
                last_samples = n;
            }
        }
    }
}
