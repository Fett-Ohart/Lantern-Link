// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Lantern Link for Windows: the first rough test, as a window of text.
//! The app itself is src/main.rs; this stays for checks.
//!
//! Sends what this PC is playing (a copy of one speaker or headset output,
//! through Windows' own loopback recording, so no driver) to a Linux PC
//! running Lantern Link, over the same locked Link as the Linux app:
//! pairing with a six-digit code (SPAKE2), then Noise keys, with the sound
//! locked too. It never opens a microphone and never plays sound that
//! arrives; it tells every PC to send it nothing.
//!
//! A plain window of text for now. `--tone` sends a test tone instead of
//! recording, for checks without sound playing.

use lantern_link_windows::convert;
#[cfg(windows)]
use lantern_link_windows::wasapi;

use lantern_link::link_api::*;
use lantern_link::link_udp::UdpLink;
use lantern_link::net;
use lantern_link::test_sound::{Pacer, Sound};
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How often this copy says hello on the home network, like the Linux app.
const FIND_EVERY: Duration = Duration::from_secs(2);
/// The longest test-check recording kept (`--save-wav`), in seconds.
const WAV_SECONDS: usize = 10;

struct Opts {
    connect: Option<String>,
    port: u16,
    seconds: Option<u64>,
    tone: bool,
    device: String,
    list: bool,
    code_from: Option<PathBuf>,
    save_wav: Option<PathBuf>,
    no_find: bool,
}

fn usage(problem: &str) -> ! {
    if !problem.is_empty() {
        println!("Not understood: {problem}\n");
    }
    println!(
        "Lantern Link for Windows {VERSION} (rough test build)\n\n\
         Sends what this PC plays to your Linux PC running Lantern Link.\n\n  \
         --list            show this PC's sound outputs\n  \
         --output NAME     send what this output plays (part of its name; default: the main output)\n  \
         --connect ADDR    the Linux PC's address, if it isn't found by itself\n  \
         --tone            send a test tone instead of recording\n  \
         --seconds N       stop after N seconds\n  \
         --port N          network port (default {})\n  \
         --code-from FILE  read the pairing code from FILE (developers' tests)\n  \
         --save-wav FILE   also save the first {WAV_SECONDS} s sent, on this PC only (developers' check)\n  \
         --no-find         don't say hello on the home network",
        net::LINK_PORT
    );
    std::process::exit(if problem.is_empty() { 0 } else { 2 })
}

fn parse_opts() -> Opts {
    let mut o = Opts {
        connect: None,
        port: net::LINK_PORT,
        seconds: None,
        tone: false,
        device: String::new(),
        list: false,
        code_from: None,
        save_wav: None,
        no_find: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = |name: &str| {
            args.next()
                .unwrap_or_else(|| usage(&format!("{name} needs a value")))
        };
        match a.as_str() {
            "--list" => o.list = true,
            "--output" => o.device = val("--output"),
            "--connect" => o.connect = Some(val("--connect")),
            "--tone" => o.tone = true,
            "--seconds" => {
                o.seconds = Some(
                    val("--seconds")
                        .parse()
                        .unwrap_or_else(|_| usage("--seconds needs a number")),
                )
            }
            "--port" => {
                o.port = val("--port")
                    .parse()
                    .unwrap_or_else(|_| usage("--port needs a number"))
            }
            "--code-from" => o.code_from = Some(val("--code-from").into()),
            "--save-wav" => o.save_wav = Some(val("--save-wav").into()),
            "--no-find" => o.no_find = true,
            "-h" | "--help" => usage(""),
            other => usage(other),
        }
    }
    o
}

fn flush() {
    let _ = std::io::stdout().flush();
}

/// Lines typed in the window, read on their own thread so the sound keeps
/// going while nobody types.
fn typed_lines() -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(l) = line else { break };
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    rx
}

/// What the sound side hands the network side (sound comes only on
/// Windows).
#[cfg_attr(not(windows), allow(dead_code))]
enum Msg {
    Started { name: String, format: String },
    Block(Vec<i16>),
    Problem(String),
}

/// Record what an output plays, on its own thread, as Link blocks.
#[cfg(windows)]
fn start_capture(device: String) -> Receiver<Msg> {
    use convert::Converter;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        wasapi::com_init();
        loop {
            let mut lb = match wasapi::Loopback::open(&device) {
                Ok(lb) => lb,
                Err(e) => {
                    if tx.send(Msg::Problem(e)).is_err() {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
            };
            if tx
                .send(Msg::Started {
                    name: lb.name.clone(),
                    format: lb.format.describe(),
                })
                .is_err()
            {
                return;
            }
            let mut conv = Converter::new(lb.format);
            let rate = lb.format.rate as u64;
            let start = Instant::now();
            let mut got: u64 = 0;
            let mut last_packet = Instant::now();
            loop {
                let r = lb.read(|bytes, frames, silent| {
                    if silent {
                        conv.push_silence(frames);
                    } else {
                        conv.push(bytes, frames);
                    }
                    got += frames as u64;
                    last_packet = Instant::now();
                });
                if let Err(e) = r {
                    // The output went away or changed (unplugged, another
                    // default picked): open it again.
                    if tx.send(Msg::Problem(e)).is_err() {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                    break;
                }
                // Windows sends nothing while nothing plays: fill the gap
                // with silence so the other PC's sound stays steady.
                let fill = convert::gap_fill(start.elapsed(), last_packet.elapsed(), rate, got);
                if fill > 0 {
                    conv.push_silence(fill as usize);
                    got += fill;
                }
                while let Some(b) = conv.take_block() {
                    if tx.send(Msg::Block(b)).is_err() {
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        }
    });
    rx
}

#[cfg(not(windows))]
fn start_capture(_device: String) -> Receiver<Msg> {
    let (tx, rx) = channel();
    let _ = tx.send(Msg::Problem(
        "Recording what the PC plays only works on Windows. Use --tone here.".into(),
    ));
    rx
}

fn pc_name() -> String {
    let n = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    let n = clean_name(&n);
    if n.is_empty() { "Windows PC".into() } else { n }
}

#[cfg(windows)]
mod winbits {
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(ms: u32) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleTitleW(title: *const u16) -> i32;
    }
    pub fn setup() {
        let title: Vec<u16> = "Lantern Link for Windows (test)"
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: plain calls for this process: 1 ms timer steps so the
        // short waits are short, and the window's title.
        unsafe {
            timeBeginPeriod(1);
            SetConsoleTitleW(title.as_ptr());
        }
    }
}

fn main() {
    #[cfg(windows)]
    winbits::setup();
    let o = parse_opts();

    if o.list {
        #[cfg(windows)]
        {
            wasapi::com_init();
            match wasapi::outputs() {
                Ok(list) if list.is_empty() => println!("No sound outputs are on."),
                Ok(list) => {
                    println!("Sound outputs on this PC:");
                    for (name, _) in list {
                        println!("  {name}");
                    }
                }
                Err(e) => println!("{e}"),
            }
        }
        #[cfg(not(windows))]
        println!("Listing outputs only works on Windows.");
        return;
    }
    std::process::exit(run(&o));
}

fn run(o: &Opts) -> i32 {
    println!("Lantern Link for Windows {VERSION} (rough test build)");
    println!("Sends what this PC plays to your Linux PC. It never uses a microphone.");
    println!();

    let lock = match lantern_lock::NoiseLock::generate() {
        Ok(l) => l,
        Err(_) => {
            println!("Link couldn't set up its lock, so it won't connect. Nothing was sent.");
            return 2;
        }
    };
    let bind = format!("0.0.0.0:{}", o.port);
    let mut link = match UdpLink::with_lock(&pc_name(), &bind, Box::new(lock)) {
        Ok(l) => l,
        Err(e) => {
            println!("Couldn't open network port {}: {}", o.port, e.plain());
            println!("Is another copy of Lantern Link already open on this PC?");
            return 2;
        }
    };
    // This copy only sends: every PC is told to send it nothing. The sound
    // is locked, like the Linux app's default.
    link.only_wanted_sound();
    link.set_lock_sound(true);

    let target: Option<SocketAddr> = match &o.connect {
        Some(a) => match net::parse_address(a) {
            Ok(t) => Some(t),
            Err(e) => {
                println!("That address didn't work: {e}");
                return 2;
            }
        },
        None => None,
    };
    let broadcast = SocketAddr::from(([255, 255, 255, 255], net::LINK_PORT));

    println!(
        "This PC is \"{}\". Its addresses on the home network:",
        link.pc_name()
    );
    match net::home_address() {
        Some(a) => println!("  {a}"),
        None => println!("  (none found)"),
    }
    println!();
    println!("On your Linux PC, open Lantern Link and add this PC. When it shows a");
    println!("six-digit code, type it here and press Enter.");
    println!();
    flush();

    let lines = typed_lines();
    let mut source: Option<Receiver<Msg>> = if o.tone {
        None
    } else {
        Some(start_capture(o.device.clone()))
    };
    let mut pacer: Option<Pacer> = None;
    let started = Instant::now();
    let mut last_find: Option<Instant> = None;
    let mut seen: HashSet<LinkId> = HashSet::new();
    let mut awaiting: Option<LinkId> = None;
    let mut peer: Option<LinkId> = None;
    let mut seq: u32 = 0;
    let mut last_print = Instant::now();
    let mut peak = (0f32, 0f32);
    let mut wav: Vec<i16> = Vec::new();
    let mut wav_saved = false;
    let mut code_file_used = false;

    loop {
        if o.seconds
            .is_some_and(|s| started.elapsed() >= Duration::from_secs(s))
        {
            break;
        }
        // Say hello on the home network, and to the typed address.
        if last_find.is_none_or(|t| t.elapsed() >= FIND_EVERY) && peer.is_none() {
            last_find = Some(Instant::now());
            if !o.no_find {
                let _ = link.find_on_network(broadcast);
            }
            if let Some(t) = target {
                let _ = link.introduce(&t.to_string());
            }
        }

        for ev in link.poll() {
            match ev {
                LinkEvent::Found(p) => {
                    if seen.insert(p.id) {
                        println!("Found \"{}\" at {}.", clean_name(&p.name), p.address);
                        flush();
                    }
                }
                LinkEvent::PairingAsked(id) => {
                    let name = link
                        .peer(id)
                        .map(|p| clean_name(&p.name))
                        .unwrap_or_default();
                    println!("\"{name}\" wants to pair. Type the code it shows, then press Enter:");
                    flush();
                    awaiting = Some(id);
                }
                LinkEvent::WrongCode(_) => {
                    println!("That code didn't match. Type it again:");
                    flush();
                }
                LinkEvent::PairingFailed(_) => {
                    println!("Pairing stopped. Start pairing again on the Linux PC.");
                    flush();
                    awaiting = None;
                }
                LinkEvent::Paired(id) => {
                    awaiting = None;
                    peer = Some(id);
                    let locked = link.sound_locked(id).unwrap_or(true);
                    println!(
                        "Paired with \"{}\". The sound is {}. Sending once that PC is set to receive it.",
                        link.peer(id)
                            .map(|p| clean_name(&p.name))
                            .unwrap_or_default(),
                        if locked {
                            "locked (encrypted)"
                        } else {
                            "NOT locked (both PCs turned locking off)"
                        }
                    );
                    println!("Press Enter to stop.");
                    flush();
                    seq = 0;
                    if o.tone {
                        pacer = Some(Pacer::new(Sound::Tones, link.clock()));
                    }
                    // Drop sound recorded before pairing.
                    if let Some(rx) = &source {
                        while let Ok(Msg::Block(_)) = rx.try_recv() {}
                    }
                }
                LinkEvent::Forgotten(id) if Some(id) == peer => {
                    println!("The Linux PC unpaired this PC. Sending stopped.");
                    flush();
                    peer = None;
                    pacer = None;
                }
                _ => {}
            }
        }

        // The code, typed or (developers' tests) from a file.
        if let Some(id) = awaiting {
            let typed = match (&o.code_from, code_file_used) {
                (Some(f), false) => std::fs::read_to_string(f)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                _ => lines.try_recv().ok(),
            };
            if let Some(code) = typed {
                if o.code_from.is_some() {
                    code_file_used = true;
                }
                let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
                if let Err(e) = link.enter_code(id, &code) {
                    println!("{}", e.plain());
                    flush();
                }
            }
        } else if peer.is_some() && lines.try_recv().is_ok() {
            break;
        }

        // Sound: from the recording, or the test tone.
        let mut blocks: Vec<Vec<i16>> = Vec::new();
        if let Some(rx) = &source {
            loop {
                match rx.try_recv() {
                    Ok(Msg::Block(b)) => blocks.push(b),
                    Ok(Msg::Started { name, format }) => {
                        println!("Recording what \"{name}\" plays ({format}).");
                        flush();
                    }
                    Ok(Msg::Problem(p)) => {
                        println!("Sound problem: {p}");
                        flush();
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        source = None;
                        break;
                    }
                }
            }
        }
        if let Some(p) = pacer.as_mut() {
            blocks.extend(p.due(link.clock()).into_iter().map(|b| b.samples));
        }
        if let Some(id) = peer {
            for samples in blocks {
                let b = Block {
                    seq,
                    sent_us: link.clock(),
                    samples,
                };
                seq = seq.wrapping_add(1);
                let (l, r) = b.peaks();
                peak = (peak.0.max(l), peak.1.max(r));
                if o.save_wav.is_some() && !wav_saved && link.peer_wants_sound(id) {
                    wav.extend_from_slice(&b.samples);
                }
                let _ = link.send(id, &b);
            }
            if let Some(f) = &o.save_wav
                && !wav_saved
                && wav.len() >= WAV_SECONDS * RATE as usize * CHANNELS
            {
                wav_saved = std::fs::write(f, convert::wav_bytes(&wav)).is_ok();
            }
            if last_print.elapsed() >= Duration::from_secs(5) {
                last_print = Instant::now();
                let wants = link.peer_wants_sound(id);
                let lvl = |x: f32| {
                    if x <= 0.0 {
                        "-inf".to_string()
                    } else {
                        format!("{:.0}", 20.0 * x.log10())
                    }
                };
                match link.remote_stats(id) {
                    Some(r) if wants => println!(
                        "Sending (level L {} dB, R {} dB). The Linux PC got {} blocks, {} lost, delay {:.0} ms (worst {:.0}), round trip {:.0} ms.",
                        lvl(peak.0),
                        lvl(peak.1),
                        r.received,
                        r.lost,
                        r.delay_ms_avg,
                        r.delay_ms_max,
                        r.round_trip_ms
                    ),
                    _ if wants => println!(
                        "Sending (level L {} dB, R {} dB).",
                        lvl(peak.0),
                        lvl(peak.1)
                    ),
                    _ => println!(
                        "Paired, waiting: the Linux PC isn't set to receive from this PC yet."
                    ),
                }
                flush();
                peak = (0.0, 0.0);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }

    if let Some(f) = &o.save_wav
        && !wav_saved
        && !wav.is_empty()
    {
        let _ = std::fs::write(f, convert::wav_bytes(&wav));
    }
    if let Some(id) = peer {
        if let Some(r) = link.remote_stats(id) {
            println!(
                "Last report from the Linux PC: {} received, {} lost, {} late, delay {:.1} ms (worst {:.1}).",
                r.received, r.lost, r.late, r.delay_ms_avg, r.delay_ms_max
            );
        }
        // Pairings aren't kept yet in this test build, so say goodbye.
        let _ = link.forget(id);
        let _ = link.poll();
    }
    println!("Stopped.");
    0
}
