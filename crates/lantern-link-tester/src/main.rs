// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! The Lantern Link test app.
//!
//! Someone with no Beacn gear runs this on another PC (Windows or Linux). It
//! finds Lantern Audio on the other PC by the address they type, shows a
//! pairing code to read out, plays the test sound it receives through the
//! speakers, shows the delay and any lost sound, and saves a short report to
//! send back. It only receives sound; it never records or sends any sound
//! from this PC.
//!
//! `--send` turns it into a stand-in for Lantern Audio's sending side, used
//! by the developers' own tests.

use lantern_link::link_api::*;
use lantern_link::link_udp::UdpLink;
use lantern_link::net;
use lantern_link::report::{TestReport, utc_text};
use lantern_link::test_sound::{Pacer, Sound, identify};
use std::io::{BufRead, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Set when the window is being closed (or Ctrl+C pressed): the app saves
/// its report and tells the other PC. `CLOSED` is false only while a test
/// is running with a report still to save; the window waits for it.
static CLOSING: AtomicBool = AtomicBool::new(false);
static CLOSED: AtomicBool = AtomicBool::new(true);

fn closing() -> bool {
    CLOSING.load(Ordering::SeqCst)
}

/// How many fresh codes the app shows before it asks to be started again,
/// so nobody can keep guessing codes forever.
const MAX_CODES: u32 = 8;

struct Opts {
    connect: Option<String>,
    seconds: Option<u64>,
    no_sound: bool,
    report_dir: Option<PathBuf>,
    code_file: Option<PathBuf>,
    code_from: Option<PathBuf>,
    send: bool,
    port: u16,
    sound: Sound,
    skew_ms: i64,
}

/// Print the options. With a problem (an unknown option, a file dropped on
/// the app), say what, and wait so the window doesn't just vanish.
fn usage(problem: Option<String>) -> ! {
    if let Some(p) = &problem {
        println!("This app didn't understand: {p}\n");
    }
    println!(
        "Lantern Link test app {VERSION}\n\n\
         Just open it and follow what it says. Options for the developers:\n  \
         --connect ADDRESS   address of the PC running Lantern Audio\n  \
         --seconds N         stop after N seconds\n  \
         --no-sound          don't play through the speakers\n  \
         --report-dir DIR    where to save the report\n  \
         --code-file FILE    also write the pairing code to FILE\n  \
         --send              send test sound instead (stands in for Lantern Audio)\n  \
         --port N            with --send: port to listen on (default {})\n  \
         --sound NAME        with --send: tones, music or leftright\n  \
         --code-from FILE    with --send: read the pairing code from FILE",
        net::LINK_PORT
    );
    if problem.is_some() {
        print!("\nPress Enter to close.");
        flush();
        let _ = std::io::stdin().read_line(&mut String::new());
        std::process::exit(2)
    }
    std::process::exit(0)
}

fn number<T: std::str::FromStr>(opt: &str, v: String) -> T {
    v.parse()
        .unwrap_or_else(|_| usage(Some(format!("{opt} {v} (it needs a number)"))))
}

fn parse_opts() -> Opts {
    let mut o = Opts {
        connect: None,
        seconds: None,
        no_sound: false,
        report_dir: None,
        code_file: None,
        code_from: None,
        send: false,
        port: net::LINK_PORT,
        sound: Sound::Music,
        skew_ms: 0,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || {
            args.next()
                .unwrap_or_else(|| usage(Some(format!("{a} (it needs a value after it)"))))
        };
        match a.as_str() {
            "--connect" => o.connect = Some(val()),
            "--seconds" => o.seconds = Some(number("--seconds", val())),
            "--no-sound" => o.no_sound = true,
            "--report-dir" => o.report_dir = Some(val().into()),
            "--code-file" => o.code_file = Some(val().into()),
            "--code-from" => o.code_from = Some(val().into()),
            "--send" => o.send = true,
            "--port" => o.port = number("--port", val()),
            "--sound" => {
                let v = val();
                o.sound = Sound::from_key(&v).unwrap_or_else(|| {
                    usage(Some(format!("--sound {v} (use tones, music or leftright)")))
                })
            }
            // Developers' test: pretend this PC's clock is off.
            "--skew-ms" => o.skew_ms = number("--skew-ms", val()),
            "--version" | "version" => {
                println!("Lantern Link test app {VERSION}");
                std::process::exit(0)
            }
            "--help" | "-h" | "/?" => usage(None),
            _ => usage(Some(a.clone())),
        }
    }
    o
}

/// Lines typed by the person, read on their own thread so the app keeps
/// running while it waits. `None` means nothing more will ever come.
fn typed_lines() -> Receiver<Option<String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut line = Vec::new();
        let mut errors = 0;
        loop {
            line.clear();
            match stdin.lock().read_until(b'\n', &mut line) {
                Ok(0) => {
                    let _ = tx.send(None);
                    return;
                }
                // Odd characters don't stop typing from working.
                Ok(_) => {
                    errors = 0;
                    if tx
                        .send(Some(String::from_utf8_lossy(&line).trim().to_string()))
                        .is_err()
                    {
                        return;
                    }
                }
                Err(_) => {
                    errors += 1;
                    if errors > 50 {
                        let _ = tx.send(None);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    });
    rx
}

/// A typed line if one is waiting, without waiting. Sets `closed` once no
/// more lines can ever come.
fn take_line(rx: &Receiver<Option<String>>, closed: &mut bool) -> Option<String> {
    match rx.try_recv() {
        Ok(Some(l)) => Some(l),
        Ok(None) | Err(TryRecvError::Disconnected) => {
            *closed = true;
            None
        }
        Err(TryRecvError::Empty) => None,
    }
}

/// Wait for the next typed line. `None` if no more will come.
fn next_line(rx: &Receiver<Option<String>>) -> Option<String> {
    rx.recv().ok().flatten()
}

fn flush() {
    let _ = std::io::stdout().flush();
}

fn platform() -> &'static str {
    if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else {
        "other"
    }
}

fn print_addresses() {
    match net::home_address() {
        Some(h) => println!("This PC's home network address: {h}"),
        None => println!("This PC's address: none found (is it connected to a network?)"),
    }
}

/// A typed address that's one slip away from a home address (192.168...),
/// like 192.169.1.5 or 129.168.1.5: the home address it most likely meant.
fn near_miss(ip: std::net::IpAddr) -> Option<std::net::Ipv4Addr> {
    let std::net::IpAddr::V4(v4) = ip else {
        return None;
    };
    let [a, b, c, d] = v4.octets();
    if (a, b) == (192, 168) {
        return None;
    }
    // One of the first two numbers is right and the other is off by a
    // typo: a near digit, or two digits swapped.
    let close = |x: u8, want: u8| {
        let (xs, ws) = (x.to_string(), want.to_string());
        let swapped = xs.len() == 3 && ws.len() == 3 && {
            let (xb, wb) = (xs.as_bytes(), ws.as_bytes());
            (0..2).any(|i| {
                let mut t = xb.to_vec();
                t.swap(i, i + 1);
                t == wb
            })
        };
        let one_digit =
            xs.len() == ws.len() && xs.bytes().zip(ws.bytes()).filter(|(p, q)| p != q).count() == 1;
        let dropped = xs.len() + 1 == ws.len()
            && (0..ws.len()).any(|i| {
                let mut w = ws.clone();
                w.remove(i);
                w == xs
            });
        swapped || one_digit || dropped
    };
    let near = (a == 192 && close(b, 168)) || (b == 168 && close(a, 192));
    near.then(|| std::net::Ipv4Addr::new(192, 168, c, d))
}

/// Ask for the other PC's address.
fn ask_address() {
    println!();
    println!("Type the address the other person sent you (numbers with dots,");
    println!("like 203.0.113.7), then press Enter:");
    flush();
}

fn main() {
    // Ask Windows for 1 ms timer steps, so the app's short waits are short.
    #[cfg(windows)]
    {
        wave::fine_timer();
        // Clicking in the window would otherwise pause the app (Windows
        // "select text" mode) and the sound with it.
        winbits::setup_console();
    }
    #[cfg(unix)]
    open_in_a_terminal();
    let o = parse_opts();
    #[cfg(windows)]
    {
        // A second copy (a double double-click) would confuse the pairing.
        if !o.send && winbits::already_open() {
            println!("The test app is already open in another window. Please use that one.");
            print!("Press Enter to close this one.");
            flush();
            let _ = std::io::stdin().read_line(&mut String::new());
            std::process::exit(2);
        }
        winbits::catch_close();
    }
    #[cfg(unix)]
    unix_close::catch_close();
    let lines = typed_lines();
    let code = if o.send {
        send(&o, &lines)
    } else {
        receive(&o, &lines)
    };
    // Opened by a double-click, the window would vanish before anyone
    // could read why it stopped.
    if code >= 2 && o.seconds.is_none() {
        println!();
        print!("Press Enter to close.");
        flush();
        let _ = next_line(&lines);
    }
    std::process::exit(code)
}

/// Opened by a double-click on Linux (no terminal around it, no options),
/// the app's words would go nowhere. Open it again inside the desktop's
/// terminal window and stop this copy. If no terminal is found, carry on.
#[cfg(unix)]
fn open_in_a_terminal() {
    use std::io::IsTerminal;
    const AGAIN: &str = "LANTERN_TESTER_IN_TERMINAL";
    let desktop =
        std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
    if std::env::args().len() > 1
        || std::io::stdin().is_terminal()
        || std::env::var_os(AGAIN).is_some()
        || !desktop
    {
        return;
    }
    let Ok(me) = std::env::current_exe() else {
        return;
    };
    // The desktop's own terminal first (Linux Mint, Ubuntu, Debian), then
    // the usual ones by name (KDE, GNOME, Xfce, MATE, others).
    let terminals: [(&str, &[&str]); 8] = [
        ("x-terminal-emulator", &["-e"]),
        ("konsole", &["-e"]),
        ("gnome-terminal", &["--"]),
        ("kgx", &["--"]),
        ("xfce4-terminal", &["-x"]),
        ("mate-terminal", &["-x"]),
        ("tilix", &["-e"]),
        ("xterm", &["-e"]),
    ];
    for (cmd, lead) in terminals {
        let started = std::process::Command::new(cmd)
            .args(lead)
            .arg(&me)
            .env(AGAIN, "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if started.is_ok() {
            std::process::exit(0);
        }
    }
}

/// Ctrl+C, closing the terminal window, or being asked to stop: like the
/// window's X on Windows, the app saves its report and tells the other PC.
#[cfg(unix)]
mod unix_close {
    use std::ffi::c_int;
    use std::sync::atomic::Ordering;

    const SIGHUP: c_int = 1;
    const SIGINT: c_int = 2;
    const SIGTERM: c_int = 15;

    unsafe extern "C" {
        fn signal(sig: c_int, handler: extern "C" fn(c_int)) -> usize;
        fn _exit(code: c_int) -> !;
    }

    /// Only does what's safe inside a signal handler: atomics and `_exit`.
    /// With nothing to save (or on a second Ctrl+C) the app ends at once.
    extern "C" fn on_signal(sig: c_int) {
        if super::CLOSING.swap(true, Ordering::SeqCst) || super::CLOSED.load(Ordering::SeqCst) {
            // SAFETY: `_exit` is safe to call from a signal handler.
            unsafe { _exit(128 + sig) }
        }
    }

    pub fn catch_close() {
        for sig in [SIGHUP, SIGINT, SIGTERM] {
            // SAFETY: `on_signal` is a plain function that lives for the
            // whole app and only touches atomics.
            unsafe { signal(sig, on_signal) };
        }
    }
}

// ---------------------------------------------------------------- sending

/// Ask for the pairing code (or read it from --code-from) and type it in,
/// asking again if it can't be used.
fn type_code(o: &Opts, lines: &Receiver<Option<String>>, link: &mut UdpLink, id: LinkId) {
    loop {
        let code = match &o.code_from {
            Some(f) => wait_for_file(f),
            None => {
                print!("Type the code the test app shows, then press Enter: ");
                flush();
                match next_line(lines) {
                    Some(l) => l,
                    None => return,
                }
            }
        };
        match link.enter_code(id, &code) {
            Ok(()) => return,
            Err(e) => {
                println!("Code not accepted: {e}");
                if o.code_from.is_some() {
                    return;
                }
            }
        }
    }
}

fn send(o: &Opts, lines: &Receiver<Option<String>>) -> i32 {
    println!(
        "Lantern Link test app {VERSION}: SENDING test sound ({})",
        o.sound.label()
    );
    print_addresses();
    let mut link = match locked_link("Link test sender", &format!("0.0.0.0:{}", o.port)) {
        Ok(l) => l,
        Err(e) => {
            println!("Couldn't start on port {}: {e}", o.port);
            return 2;
        }
    };
    link.clock_skew_us = o.skew_ms * 1000;
    println!("Waiting on port {} for the test app to connect...", o.port);
    flush();
    let start = Instant::now();
    let mut peer: Option<LinkId> = None;
    let mut pacer: Option<Pacer> = None;
    let mut last_print = Instant::now();
    loop {
        if let Some(s) = o.seconds
            && start.elapsed() >= Duration::from_secs(s)
        {
            break;
        }
        // Enter stops the sender once it is sending. Until then, typed
        // lines are left for the code.
        if pacer.is_some()
            && let Ok(Some(_)) = lines.try_recv()
        {
            break;
        }
        for ev in link.poll() {
            match ev {
                LinkEvent::PairingAsked(id) => type_code(o, lines, &mut link, id),
                LinkEvent::Paired(id) => {
                    println!(
                        "Paired. Sending {} now. Press Enter to stop.",
                        o.sound.label()
                    );
                    peer = Some(id);
                    pacer = Some(Pacer::new(o.sound, link.clock()));
                }
                LinkEvent::WrongCode(id) => {
                    println!("That code was wrong.");
                    // The test app still shows the same code: type it again.
                    type_code(o, lines, &mut link, id);
                }
                LinkEvent::Forgotten(id) if Some(id) == peer => {
                    println!("The test app finished the test.");
                    pacer = None;
                    peer = None;
                    if o.seconds.is_some() {
                        return 0;
                    }
                }
                _ => {}
            }
        }
        if let (Some(p), Some(id)) = (pacer.as_mut(), peer) {
            for b in p.due(link.clock()) {
                let _ = link.send(id, &b);
            }
            if last_print.elapsed() >= Duration::from_secs(5) {
                last_print = Instant::now();
                match link.remote_stats(id) {
                    Some(r) => println!(
                        "Sent {} blocks. The test app reports: {} received, {} lost, delay {:.0} ms (worst {:.0}), round trip {:.0} ms",
                        p.sent(),
                        r.received,
                        r.lost,
                        r.delay_ms_avg,
                        r.delay_ms_max,
                        r.round_trip_ms
                    ),
                    None => println!("Sent {} blocks.", p.sent()),
                }
                flush();
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    if let Some(id) = peer {
        if let Some(r) = link.remote_stats(id) {
            println!(
                "Last report from the test app: {} received, {} lost, {} late, delay {:.1} ms",
                r.received, r.lost, r.late, r.delay_ms_avg
            );
        }
        let _ = link.forget(id);
    }
    0
}

fn wait_for_file(f: &PathBuf) -> String {
    for _ in 0..3000 {
        if let Ok(s) = std::fs::read_to_string(f)
            && !s.trim().is_empty()
        {
            return s.trim().to_string();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    String::new()
}

// -------------------------------------------------------------- receiving

/// True if `found` is one of the addresses typed here. A socket bound for
/// IPv6 sees an IPv4 PC as ::ffff:a.b.c.d, which is the same address.
fn typed_here(found: SocketAddr, targets: &[SocketAddr]) -> bool {
    targets
        .iter()
        .any(|t| t.ip().to_canonical() == found.ip().to_canonical() && t.port() == found.port())
}

fn receive(o: &Opts, lines: &Receiver<Option<String>>) -> i32 {
    println!("==============================================");
    println!(" Lantern Link test app {VERSION}");
    println!("==============================================");
    println!("This app receives test sound from Lantern Audio on another PC and");
    println!("plays it here. It never records or sends sound from this PC.");
    println!();

    // Where to look: the address the person types (or --connect). Another
    // address typed later is tried too.
    let mut targets: Vec<SocketAddr> = Vec::new();
    if let Some(c) = &o.connect {
        match net::parse_address_any(c) {
            Ok(a) => targets.push(a),
            Err(e) => {
                println!("{e}");
                return 2;
            }
        }
    }
    let bind = if targets.first().is_some_and(|a| a.is_ipv6()) {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let mut link = match locked_link("Link test app", bind) {
        Ok(l) => l,
        Err(e) => {
            println!("{e}");
            return 2;
        }
    };
    link.clock_skew_us = o.skew_ms * 1000;
    // The other PC may well be in another home, on the open internet. Only
    // the address typed here is said hello to; this PC isn't reachable from
    // outside (it isn't asked to open anything on its router).
    link.set_allow_internet(true);

    // Get the speakers ready first, so nothing waits on them once sound comes.
    let mut out = Output::open(o.no_sound);

    // Find Lantern Audio and pair.
    match targets.first() {
        None => ask_address(),
        Some(t) => {
            println!("Looking for Lantern Audio at {t}...");
            flush();
        }
    }
    let started_looking = Instant::now();
    let mut last_hello = Instant::now() - Duration::from_secs(5);
    // An address given with --connect counts as typed, so the hints come.
    let mut trying_since: Option<Instant> = (!targets.is_empty()).then(Instant::now);
    let mut last_hint = Instant::now();
    let mut peer: Option<LinkId> = None;
    // When a code is due (now, or after a short wait), and how many shown.
    let mut code_due: Option<Instant> = None;
    let mut code_shown_at: Option<Instant> = None;
    let mut codes = 0u32;
    let mut input_closed = false;
    let paired: LinkId = 'pair: loop {
        if closing() {
            CLOSED.store(true, Ordering::SeqCst);
            return 1;
        }
        if let Some(s) = o.seconds
            && started_looking.elapsed() >= Duration::from_secs(s.max(30))
        {
            println!("Gave up: no answer.");
            return 3;
        }
        // An address typed by hand is tried as well.
        let typed = take_line(lines, &mut input_closed);
        if input_closed && targets.is_empty() && o.seconds.is_none() {
            // No address, and nothing can ever be typed (for example the
            // app was started with no window to type in): waiting would
            // only leave a hidden copy holding its port forever.
            println!();
            println!("Nothing can be typed here, and no address was given, so the test");
            println!("app stops. Please open it in a terminal window, or give the other");
            println!("PC's address with --connect.");
            flush();
            return 2;
        }
        if let Some(l) = typed
            && !l.is_empty()
        {
            let digits: String = l
                .chars()
                .filter(|c| !c.is_whitespace() && *c != '-')
                .collect();
            if digits.len() == 6 && digits.chars().all(|c| c.is_ascii_digit()) {
                println!(
                    "No need to type the code here. Read it out to the other person; they type it."
                );
            } else {
                match net::parse_address_any(&l) {
                    Ok(a) if a.is_ipv6() && !bind.starts_with('[') => {
                        println!(
                            "This app can't use that kind of address (IPv6). Please type the other address, with dots."
                        )
                    }
                    Ok(a) => {
                        if let Some(m) = near_miss(a.ip()) {
                            println!(
                                "Did you mean {m}? Home addresses usually start with 192.168. If so,"
                            );
                            println!("type it again. Trying {a} anyway.");
                        }
                        if targets.is_empty() {
                            println!("Looking for Lantern Audio at {a}...");
                        } else {
                            println!("Trying {a} too...");
                        }
                        if !targets.contains(&a) && targets.len() < 8 {
                            targets.push(a);
                        }
                        // Said hello to straight away.
                        last_hello = Instant::now() - Duration::from_secs(5);
                        trying_since.get_or_insert_with(Instant::now);
                    }
                    Err(e) => println!("{e}"),
                }
            }
            flush();
        }
        // Keep saying hello until paired, so a restarted Lantern Audio (or
        // a lost packet) is found again.
        if last_hello.elapsed() >= Duration::from_secs(1) {
            last_hello = Instant::now();
            for a in &targets {
                let _ = link.introduce(&a.to_string());
            }
        }
        if peer.is_none()
            && trying_since.is_some_and(|t| t.elapsed() >= Duration::from_secs(20))
            && last_hint.elapsed() >= Duration::from_secs(20)
        {
            last_hint = Instant::now();
            if link.totals().other_version > 0 {
                // Lantern Audio answered, but speaks another version of Link.
                println!("The other PC uses a different version of Lantern Link. Please get the");
                println!("newest test app on both PCs.");
            } else {
                println!("No answer from Lantern Audio yet. Please check the address you typed.");
                println!("For a PC at home, it's the big address on Lantern Audio's Lantern Link");
                println!("page. Also check that \"Let the test app connect\" is on there.");
            }
            println!("Still trying. (You can type the address again if it was wrong.)");
            flush();
        }
        for ev in link.poll() {
            match ev {
                LinkEvent::Found(info) => {
                    // Only the PC at an address typed here counts; anything
                    // else that says hello is ignored.
                    let typed = link
                        .peer_addr(info.id)
                        .is_some_and(|a| typed_here(a, &targets));
                    if !typed {
                        let _ = link.forget(info.id);
                        continue;
                    }
                    let same_place = peer
                        .and_then(|p| link.peer_addr(p))
                        .is_some_and(|a| a.to_string() == info.address);
                    if peer.is_none() {
                        println!("Found Lantern Audio on the other PC.");
                        peer = Some(info.id);
                        code_due = Some(Instant::now());
                    } else if same_place && peer != Some(info.id) {
                        // Lantern Audio was restarted (or its switch turned
                        // off and on): it's a new copy at the same place.
                        // The old pairing is dropped, so it stops asking.
                        if let Some(old) = peer {
                            let _ = link.forget(old);
                        }
                        println!("Lantern Audio was restarted on the other PC.");
                        peer = Some(info.id);
                        code_due = Some(Instant::now());
                    }
                }
                LinkEvent::Paired(id) if Some(id) == peer => break 'pair id,
                LinkEvent::PairingFailed(id) if Some(id) == peer => {
                    let ran_out =
                        code_shown_at.is_some_and(|t| t.elapsed() >= Duration::from_secs(280));
                    if ran_out {
                        println!("The code ran out before it was typed.");
                    } else {
                        println!("The code was typed wrong too many times.");
                    }
                    // A short wait before a new code, so codes can't be guessed quickly.
                    code_due = Some(Instant::now() + Duration::from_secs(5));
                    if codes < MAX_CODES {
                        println!("A new code comes in a few seconds...");
                    }
                    flush();
                }
                _ => {}
            }
        }
        if let (Some(id), Some(due)) = (peer, code_due)
            && Instant::now() >= due
        {
            if codes >= MAX_CODES {
                println!();
                println!("That's a lot of codes. Please close this app, and open it again when");
                println!("the other person is ready.");
                flush();
                code_due = None;
            } else if show_code(&mut link, id, o) {
                codes += 1;
                code_due = None;
                code_shown_at = Some(Instant::now());
            } else {
                // Couldn't send it; try again shortly.
                code_due = Some(Instant::now() + Duration::from_secs(2));
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let from_kind = link
        .peer_addr(paired)
        .map(|a| net::kind(a.ip()))
        .unwrap_or(net::NetKind::Outside);
    // This app plays what the paired PC sends: tell it to send.
    link.set_wants_sound(paired, true);

    // Receive and play.
    println!();
    println!("Paired! Sound will start when Lantern Audio sends it.");
    println!("Sound output: {}", out.describe());
    println!("Leave this running as long as you were asked to. Press Enter to stop.");
    println!();
    flush();
    let started_utc = utc_text(wall_us() / 1_000_000);
    let start = Instant::now();
    // Saved now and every half minute, so closing the window early still
    // leaves a report.
    CLOSED.store(false, Ordering::SeqCst);
    let saver = Saver::new(o);
    saver.later(&build_report(
        &link,
        link.stats(paired),
        &started_utc,
        0.0,
        from_kind,
        &[0; 3],
        0,
        out.describe(),
        None,
        true,
        "still running",
    ));
    // An Enter pressed before pairing finished doesn't stop the test.
    while lines.try_recv().is_ok() {}
    let first_output = out.describe();
    let mut output_stopped: Option<f64> = None;
    let mut last_save = Instant::now();
    let mut matches = [0u64; 3];
    let mut wrong = 0u64;
    let mut last_print = Instant::now();
    let mut printed_received = 0u64;
    let mut last_received = 0u64;
    let mut quiet_since = Instant::now();
    let mut warned_quiet = false;
    let mut first_offset: Option<(Instant, i64)> = None;
    let mut last_offset: Option<(Instant, i64)> = None;
    let mut ended: Option<&str> = None;
    let mut saved_first_sound = false;
    let mut last_stats = link.stats(paired);
    loop {
        if let Some(s) = o.seconds
            && start.elapsed() >= Duration::from_secs(s)
        {
            ended = Some("the set time was up");
            break;
        }
        if closing() {
            ended = Some("the test app's window was closed");
            break;
        }
        if let Ok(Some(_)) = lines.try_recv() {
            ended = Some("Enter was pressed on the test app");
            break;
        }
        for ev in link.poll() {
            if let LinkEvent::Forgotten(id) = ev
                && id == paired
            {
                println!("Lantern Audio ended the test.");
                ended = Some("Lantern Audio ended it");
            }
        }
        if ended.is_none() && link.quiet_us(paired).is_some_and(|q| q > 60_000_000) {
            println!("Nothing has come from Lantern Audio for a minute, so the test has ended.");
            ended = Some("nothing came from Lantern Audio for a minute");
        }
        if ended.is_some() {
            break;
        }
        for _ in 0..out.wanted() {
            let blk = link.play(paired, link.clock());
            match &blk {
                Some(b) if b.sent_us != 0 => match identify(b) {
                    Some(s) => matches[Sound::ALL.iter().position(|x| *x == s).unwrap()] += 1,
                    None => wrong += 1,
                },
                _ => {}
            }
            out.play(blk.as_ref().map(|b| &b.samples[..]));
        }
        if output_stopped.is_none() && out.describe() != first_output {
            output_stopped = Some(start.elapsed().as_secs_f64());
        }
        if let Some(off) = link.clock_offset_us(paired) {
            if first_offset.is_none() && start.elapsed() > Duration::from_secs(30) {
                first_offset = Some((Instant::now(), off));
            }
            last_offset = Some((Instant::now(), off));
        }
        let s = link.stats(paired);
        // Kept, because the other PC ending the test clears the live
        // numbers; never replaced by numbers that went back to zero.
        if s.received >= last_stats.received {
            last_stats = s.clone();
        }
        if !saved_first_sound && s.played > 0 {
            saved_first_sound = true;
            last_save = Instant::now() - Duration::from_secs(60);
        }
        if s.received != last_received {
            last_received = s.received;
            quiet_since = Instant::now();
            warned_quiet = false;
        } else if !warned_quiet && quiet_since.elapsed() > Duration::from_secs(10) {
            warned_quiet = true;
            if s.received == 0 {
                println!("No sound yet. The other person starts it with \"Send the test sound\".");
            } else {
                println!("No sound has arrived for 10 seconds. Please tell the other person.");
            }
            flush();
        }
        if last_save.elapsed() >= Duration::from_secs(30) {
            last_save = Instant::now();
            let r = build_report(
                &link,
                last_stats.clone(),
                &started_utc,
                start.elapsed().as_secs_f64(),
                from_kind,
                &matches,
                wrong,
                out.describe(),
                drift(first_offset, last_offset),
                true,
                "still running",
            );
            saver.later(&r);
        }
        if last_print.elapsed() >= Duration::from_secs(5) {
            last_print = Instant::now();
            // Short, so it fits the window; the report has the rest. Says
            // plainly whether sound is coming in right now, so "arrived"
            // never reads as playing while nothing comes (owner's test,
            // Dec 16 2026).
            let t = start.elapsed().as_secs_f64();
            if s.received == printed_received {
                println!("{t:>5.0} s  waiting for sound: nothing came in the last 5 seconds");
            } else {
                let doing = if out.plays() {
                    "playing"
                } else {
                    "checking (no speakers)"
                };
                println!(
                    "{t:>5.0} s  {doing}  arrived: {}  missing: {}  delay: {:.0} ms",
                    s.received,
                    s.lost + s.late,
                    s.delay_ms_avg
                );
            }
            printed_received = s.received;
            flush();
        }
        out.wait();
    }
    let seconds = start.elapsed().as_secs_f64();
    let output_text = match output_stopped {
        Some(t) => format!(
            "{first_output}, until the speakers stopped taking sound after {} (after that the app only checked the sound)",
            seconds_text(t)
        ),
        None => out.describe(),
    };
    let how = ended.unwrap_or("Enter was pressed on the test app");
    let mut report = build_report(
        &link,
        last_stats,
        &started_utc,
        seconds,
        from_kind,
        &matches,
        wrong,
        output_text,
        drift(first_offset, last_offset),
        false,
        how,
    );
    let _ = link.forget(paired);
    let _ = link.poll();
    // Saved before the speakers are closed, in case closing them hangs.
    let saved = saver.now(&report);
    drop(out);
    // The report is saved, so closing the window from here on loses nothing.
    CLOSED.store(true, Ordering::SeqCst);
    if closing() {
        return if saved { 0 } else { 1 };
    }
    // Selecting text works again, for copying the report if needed.
    #[cfg(windows)]
    winbits::allow_select();
    println!();
    println!("The test is over. {}", report.verdict());
    println!();
    // Two quick questions, if someone is there to answer. Extra Enters
    // pressed earlier don't answer them.
    // Not with --seconds: a timed run (a script) stops by itself.
    while lines.try_recv().is_ok() {}
    if o.seconds.is_none() {
        report.smooth = ask(
            lines,
            "Did the sound play smoothly? Type y or n, then Enter (or just Enter to skip): ",
        );
    }
    if report.smooth.is_some() {
        report.obs = ask(
            lines,
            "Only if you had OBS open: did its Desktop Audio meter move with the sound? Type y or n. Then press Enter. If you didn't have OBS open, just press Enter: ",
        );
    }
    let saved = saver.now(&report) || saved;
    println!();
    println!("{}", report.text());
    match saver.path().filter(|_| saved) {
        Some(p) => {
            let place = if desktop_dir().is_some_and(|d| p.parent() == Some(d.as_path())) {
                "on your Desktop"
            } else {
                "here"
            };
            println!(
                "The report is saved {place}:\n  {}\nPlease send that file back to the other person.",
                p.display()
            );
            // Show the file, so it's easy to find and send.
            #[cfg(windows)]
            if o.seconds.is_none() {
                winbits::show_file(&p);
            }
        }
        None => println!("The report couldn't be saved; please copy the text above instead."),
    }
    if o.seconds.is_none() {
        print!("Press Enter to close.");
        flush();
        let _ = next_line(lines);
    }
    if report.verdict().starts_with("WORKED") {
        0
    } else {
        1
    }
}

/// A number of seconds in words: "1 second", "12 seconds".
fn seconds_text(t: f64) -> String {
    let n = t.round() as u64;
    if n == 1 {
        "1 second".into()
    } else {
        format!("{n} seconds")
    }
}

fn drift(first: Option<(Instant, i64)>, last: Option<(Instant, i64)>) -> Option<f64> {
    match (first, last) {
        (Some((t0, o0)), Some((t1, o1))) if t1.duration_since(t0) >= Duration::from_secs(600) => {
            Some((o1 - o0) as f64 / t1.duration_since(t0).as_micros() as f64 * 1e6)
        }
        _ => None,
    }
}

/// A Link copy with the real lock: a fresh key pair for this run (the test
/// app pairs again each time, so nothing is saved). If the lock can't be
/// set up, the app stops here and nothing is sent: Link never falls back
/// to an unlocked connection.
fn locked_link(name: &str, bind: &str) -> Result<UdpLink, String> {
    let lock = lantern_lock::NoiseLock::generate().map_err(|_| {
        format!(
            "Link couldn't set up its lock (the part that keeps the sound private), so it won't connect. Nothing was sent.\n\
             Please tell the developers, with these details: Lantern Link test app {VERSION}, {}, lock {}, step: making the key.",
            platform(),
            lantern_lock::ABOUT
        )
    })?;
    let mut link = UdpLink::with_lock(name, bind, Box::new(lock))
        .map_err(|e| format!("Couldn't start the network part: {}", e.plain()))?;
    // Paired PCs send nothing until this app says it plays their sound
    // (only the receiving side does, once paired).
    link.only_wanted_sound();
    Ok(link)
}

/// How the link is locked, in plain words, for the report. Never holds a
/// key or a code.
fn lock_text(link: &UdpLink) -> String {
    let paired = link
        .peers()
        .into_iter()
        .find(|p| p.state == PeerState::Paired)
        .map(|p| p.id);
    let sound = match paired.and_then(|id| link.sound_locked(id)) {
        Some(true) => "the sound was locked too",
        Some(false) => "the sound was NOT locked (both PCs had the home-network switch off)",
        None => "not paired",
    };
    if link.lock_is_real() {
        format!(
            "pairing and keys locked with {}; {sound}",
            lantern_lock::ABOUT
        )
    } else {
        format!("PRETEND lock (developers' build); {sound}")
    }
}

#[allow(clippy::too_many_arguments)]
fn build_report(
    link: &UdpLink,
    stats: LinkStats,
    started: &str,
    seconds: f64,
    from_kind: net::NetKind,
    matches: &[u64; 3],
    wrong: u64,
    output: String,
    drift_ppm: Option<f64>,
    partial: bool,
    ended: &str,
) -> TestReport {
    let best = (0..3)
        .max_by_key(|i| matches[*i])
        .filter(|i| matches[*i] > 0);
    TestReport {
        app_version: format!("Lantern Link test app {VERSION}"),
        platform: platform().into(),
        started: started.into(),
        seconds,
        from_kind: Some(from_kind),
        stats,
        totals: link.totals(),
        sound: best.map(|i| Sound::ALL[i]),
        exact: matches.iter().sum(),
        wrong,
        output,
        drift_ppm,
        smooth: None,
        obs: None,
        ended: ended.into(),
        partial,
        lock: lock_text(link),
    }
}

/// Show a new pairing code. False if it couldn't be sent (try again soon).
fn show_code(link: &mut UdpLink, id: LinkId, o: &Opts) -> bool {
    match link.start_pairing(id) {
        Ok(code) => {
            let spaced = format!("{} {}", &code[..3], &code[3..]);
            println!();
            println!("   ******************************");
            println!("   *  Pairing code:  {spaced}    *");
            println!("   ******************************");
            println!("Read this code to the person with Lantern Audio. They type it there.");
            println!();
            if let Some(f) = &o.code_file {
                let _ = std::fs::write(f, &code);
            }
            flush();
            true
        }
        Err(_) => false,
    }
}

fn ask(lines: &Receiver<Option<String>>, q: &str) -> Option<bool> {
    print!("{q}");
    flush();
    let a = next_line(lines)?;
    match a.to_ascii_lowercase().chars().next() {
        Some('y') => Some(true),
        Some('n') => Some(false),
        _ => None,
    }
}

/// The report's name, with the time to the second so two tests never share one.
fn report_name() -> String {
    let secs = wall_us() / 1_000_000;
    format!(
        "lantern-link-report-{}-{:02}.txt",
        utc_text(secs).replace([' ', ':'], "-"),
        secs % 60
    )
}

fn report_dirs(o: &Opts) -> Vec<PathBuf> {
    [
        o.report_dir.clone(),
        desktop_dir(),
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.to_path_buf())),
        std::env::current_dir().ok(),
        Some(std::env::temp_dir()),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// This person's Desktop folder, if there is one.
fn desktop_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let d = winbits::desktop();
    // On Linux the Desktop folder has a translated name on some systems.
    #[cfg(not(windows))]
    let d = std::process::Command::new("xdg-user-dir")
        .arg("DESKTOP")
        .output()
        .ok()
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .filter(|p| {
            p.is_absolute()
                && p.is_dir()
                && std::env::var_os("HOME").is_some_and(|h| p.as_os_str() != h)
        })
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Desktop")));
    d.filter(|d| d.is_dir())
}

/// Write the report: to `path` if it has one (trying twice), else to the
/// first folder that takes it. A new folder keeps the same file name, so the
/// Desktop never ends up with two reports. True if saved.
fn write_report(
    path: &mut Option<PathBuf>,
    dirs: &[PathBuf],
    name: &str,
    text: &str,
    patient: bool,
) -> bool {
    // Windows line endings so Notepad shows it properly everywhere.
    let text = if cfg!(windows) {
        text.replace('\n', "\r\n")
    } else {
        text.to_string()
    };
    if let Some(p) = path.as_ref() {
        for i in 0..if patient { 3 } else { 1 } {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(300));
            }
            if std::fs::write(p, &text).is_ok() {
                return true;
            }
        }
    }
    for d in dirs {
        let p = d.join(name);
        if Some(&p) != path.as_ref() && std::fs::write(&p, &text).is_ok() {
            *path = Some(p);
            return true;
        }
    }
    false
}

/// Saves the report on its own thread, so a slow disk (OneDrive, a virus
/// scanner) never makes the sound stutter.
struct Saver {
    tx: std::sync::mpsc::Sender<(String, Option<std::sync::mpsc::Sender<bool>>)>,
    path: std::sync::Arc<std::sync::Mutex<Option<PathBuf>>>,
}

impl Saver {
    fn new(o: &Opts) -> Saver {
        let dirs: Vec<PathBuf> = report_dirs(o);
        let name = report_name();
        let path = std::sync::Arc::new(std::sync::Mutex::new(None::<PathBuf>));
        let (tx, rx) = channel::<(String, Option<std::sync::mpsc::Sender<bool>>)>();
        let shared = path.clone();
        std::thread::spawn(move || {
            let mut mine: Option<PathBuf> = None;
            while let Ok(mut job) = rx.recv() {
                // Only the newest of several waiting saves matters, unless
                // someone waits for an answer.
                while job.1.is_none() {
                    match rx.try_recv() {
                        Ok(next) => job = next,
                        Err(_) => break,
                    }
                }
                let ok = write_report(&mut mine, &dirs, &name, &job.0, job.1.is_some());
                if ok {
                    *shared.lock().unwrap_or_else(|e| e.into_inner()) = mine.clone();
                }
                if let Some(reply) = job.1 {
                    let _ = reply.send(ok);
                }
            }
        });
        Saver { tx, path }
    }

    /// Save in the background; the app doesn't wait.
    fn later(&self, r: &TestReport) {
        let _ = self.tx.send((r.text(), None));
    }

    /// Save and wait (a few seconds at most). True if saved.
    fn now(&self, r: &TestReport) -> bool {
        let (tx, rx) = channel();
        if self.tx.send((r.text(), Some(tx))).is_err() {
            return false;
        }
        rx.recv_timeout(Duration::from_secs(3)).unwrap_or(false)
    }

    fn path(&self) -> Option<PathBuf> {
        self.path.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

// ------------------------------------------------------------ sound output

/// Where received sound goes. It also sets the pace: the speakers ask for
/// sound at their own speed; without speakers a timer stands in.
enum Output {
    #[cfg(windows)]
    Speakers(wave::WaveOut),
    #[cfg(unix)]
    /// A sound player program, and its name (said in the report).
    Player(std::process::Child, Pacing, &'static str),
    Timer(Pacing),
}

/// Asks for one block every 5 ms of real time.
struct Pacing {
    start: Instant,
    taken: u64,
}

impl Pacing {
    fn new() -> Pacing {
        Pacing {
            start: Instant::now(),
            taken: 0,
        }
    }
    fn wanted(&mut self) -> usize {
        let due = self.start.elapsed().as_micros() as u64 / BLOCK_US;
        let n = due.saturating_sub(self.taken).min(40);
        self.taken = self.taken.max(due.saturating_sub(40)) + n;
        n as usize
    }
}

fn samples_bytes(s: Option<&[i16]>) -> Vec<u8> {
    match s {
        Some(s) => s.iter().flat_map(|x| x.to_le_bytes()).collect(),
        None => vec![0; BLOCK_SAMPLES * 2],
    }
}

impl Output {
    fn open(no_sound: bool) -> Output {
        if no_sound {
            return Output::Timer(Pacing::new());
        }
        #[cfg(windows)]
        if let Some(w) = wave::WaveOut::open() {
            return Output::Speakers(w);
        }
        #[cfg(unix)]
        // pacat first: it goes through the desktop's sound server (PipeWire
        // or PulseAudio), so the sound comes out where the desktop's other
        // sound does. aplay can pick a sound card nobody listens to.
        for (cmd, args) in [
            (
                "pacat",
                &["--raw", "--format=s16le", "--rate=48000", "--channels=2"][..],
            ),
            (
                "aplay",
                &[
                    "-q", "-t", "raw", "-f", "S16_LE", "-r", "48000", "-c", "2", "-",
                ][..],
            ),
            (
                "pw-play",
                &["--format", "s16", "--rate", "48000", "--channels", "2", "-"][..],
            ),
        ] {
            let spawned = std::process::Command::new(cmd)
                .args(args)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if let Ok(mut child) = spawned {
                std::thread::sleep(Duration::from_millis(300));
                if let Ok(None) = child.try_wait() {
                    return Output::Player(child, Pacing::new(), cmd);
                }
            }
        }
        Output::Timer(Pacing::new())
    }

    /// Whether the sound is played out loud (not only checked).
    fn plays(&self) -> bool {
        !matches!(self, Output::Timer(_))
    }

    fn describe(&self) -> String {
        match self {
            #[cfg(windows)]
            Output::Speakers(_) => "playing through this PC's speakers (the default Windows sound output)".into(),
            #[cfg(unix)]
            Output::Player(_, _, cmd) => format!("playing through this PC's speakers (with {cmd})"),
            Output::Timer(_) => "No speakers found, or sound is off. The app still checks every bit of sound that arrives.".into(),
        }
    }

    fn wanted(&mut self) -> usize {
        match self {
            #[cfg(windows)]
            Output::Speakers(w) => w.free(),
            #[cfg(unix)]
            Output::Player(_, p, _) => p.wanted(),
            Output::Timer(p) => p.wanted(),
        }
    }

    fn play(&mut self, s: Option<&[i16]>) {
        match self {
            #[cfg(windows)]
            Output::Speakers(w) => {
                if !w.write(&samples_bytes(s)) {
                    println!("The speakers stopped taking sound; carrying on without sound.");
                    *self = Output::Timer(Pacing::new());
                }
            }
            #[cfg(unix)]
            Output::Player(child, _, _) => {
                let ok = child
                    .stdin
                    .as_mut()
                    .map(|i| i.write_all(&samples_bytes(s)).is_ok())
                    .unwrap_or(false);
                if !ok {
                    println!("The sound player stopped; carrying on without sound.");
                    *self = Output::Timer(Pacing::new());
                }
            }
            Output::Timer(_) => {
                let _ = samples_bytes(s);
            }
        }
    }

    fn wait(&self) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(unix)]
impl Drop for Output {
    fn drop(&mut self) {
        if let Output::Player(child, _, _) = self {
            drop(child.stdin.take());
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Windows sound output through the long-standing "waveOut" system calls:
/// a few short buffers handed to the default speakers, refilled as each
/// finishes, so the speakers set the pace.
#[cfg(windows)]
mod wave {
    use super::BLOCK_SAMPLES;
    use std::ffi::c_void;

    #[repr(C)]
    struct WaveFormatEx {
        format_tag: u16,
        channels: u16,
        samples_per_sec: u32,
        avg_bytes_per_sec: u32,
        block_align: u16,
        bits_per_sample: u16,
        size: u16,
    }

    #[repr(C)]
    struct WaveHdr {
        data: *mut u8,
        buffer_length: u32,
        bytes_recorded: u32,
        user: usize,
        flags: u32,
        loops: u32,
        next: *mut WaveHdr,
        reserved: usize,
    }

    type HWaveOut = *mut c_void;
    const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
    const WAVE_FORMAT_PCM: u16 = 1;
    const WHDR_DONE: u32 = 1;
    const BUFFERS: usize = 8;

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn waveOutOpen(
            h: *mut HWaveOut,
            device: u32,
            fmt: *const WaveFormatEx,
            cb: usize,
            inst: usize,
            flags: u32,
        ) -> u32;
        fn waveOutPrepareHeader(h: HWaveOut, hdr: *mut WaveHdr, size: u32) -> u32;
        fn waveOutUnprepareHeader(h: HWaveOut, hdr: *mut WaveHdr, size: u32) -> u32;
        fn waveOutWrite(h: HWaveOut, hdr: *mut WaveHdr, size: u32) -> u32;
        fn waveOutReset(h: HWaveOut) -> u32;
        fn waveOutClose(h: HWaveOut) -> u32;
        fn timeBeginPeriod(ms: u32) -> u32;
    }

    /// 1 ms timer steps for this app (Windows undoes it when the app ends).
    pub fn fine_timer() {
        // SAFETY: a plain request with no pointers.
        unsafe { timeBeginPeriod(1) };
    }

    pub struct WaveOut {
        h: HWaveOut,
        // Boxed so each header keeps its address while Windows holds it.
        #[allow(clippy::vec_box)]
        hdrs: Vec<Box<WaveHdr>>,
        bufs: Vec<Vec<u8>>,
        busy: Vec<bool>,
    }

    impl WaveOut {
        pub fn open() -> Option<WaveOut> {
            let fmt = WaveFormatEx {
                format_tag: WAVE_FORMAT_PCM,
                channels: 2,
                samples_per_sec: 48_000,
                avg_bytes_per_sec: 48_000 * 4,
                block_align: 4,
                bits_per_sample: 16,
                size: 0,
            };
            let mut h: HWaveOut = std::ptr::null_mut();
            // SAFETY: plain Windows call with valid pointers; no callback.
            let r = unsafe { waveOutOpen(&mut h, WAVE_MAPPER, &fmt, 0, 0, 0) };
            if r != 0 || h.is_null() {
                return None;
            }
            // Built up as it goes, so if a step fails, dropping `w` undoes
            // the steps before it.
            let mut w = WaveOut {
                h,
                hdrs: Vec::new(),
                bufs: Vec::new(),
                busy: vec![false; BUFFERS],
            };
            for _ in 0..BUFFERS {
                let mut buf = vec![0u8; BLOCK_SAMPLES * 2];
                let mut hdr = Box::new(WaveHdr {
                    data: buf.as_mut_ptr(),
                    buffer_length: buf.len() as u32,
                    bytes_recorded: 0,
                    user: 0,
                    flags: 0,
                    loops: 0,
                    next: std::ptr::null_mut(),
                    reserved: 0,
                });
                // SAFETY: the header and its buffer live as long as `w`.
                let r = unsafe { waveOutPrepareHeader(h, &mut *hdr, size_of::<WaveHdr>() as u32) };
                if r != 0 {
                    return None;
                }
                w.bufs.push(buf);
                w.hdrs.push(hdr);
            }
            Some(w)
        }

        fn done(&self, i: usize) -> bool {
            // SAFETY: Windows sets this flag from its own thread.
            let f = unsafe { std::ptr::read_volatile(&self.hdrs[i].flags) };
            f & WHDR_DONE != 0
        }

        /// How many buffers are free to fill now.
        pub fn free(&mut self) -> usize {
            for i in 0..BUFFERS {
                if self.busy[i] && self.done(i) {
                    self.busy[i] = false;
                }
            }
            self.busy.iter().filter(|b| !**b).count()
        }

        /// Hand one block to the speakers. False if Windows refused it.
        pub fn write(&mut self, bytes: &[u8]) -> bool {
            let Some(i) = self.busy.iter().position(|b| !*b) else {
                return true;
            };
            let n = bytes.len().min(self.bufs[i].len());
            self.bufs[i][..n].copy_from_slice(&bytes[..n]);
            self.hdrs[i].flags &= !WHDR_DONE;
            self.busy[i] = true;
            // SAFETY: the header was prepared in `open` and stays alive.
            let r =
                unsafe { waveOutWrite(self.h, &mut *self.hdrs[i], size_of::<WaveHdr>() as u32) };
            if r != 0 {
                self.busy[i] = false;
                return false;
            }
            true
        }
    }

    impl Drop for WaveOut {
        fn drop(&mut self) {
            // SAFETY: stops playback, then releases what `open` set up.
            unsafe {
                waveOutReset(self.h);
                for hdr in &mut self.hdrs {
                    waveOutUnprepareHeader(self.h, &mut **hdr, size_of::<WaveHdr>() as u32);
                }
                waveOutClose(self.h);
            }
        }
    }
}

/// Small Windows helpers: the Desktop folder, the console window, and
/// showing a file in File Explorer.
#[cfg(windows)]
mod winbits {
    use std::ffi::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    // FOLDERID_Desktop
    const DESKTOP: Guid = Guid(
        0xB4BF_CC3A,
        0xDB2C,
        0x424C,
        [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41],
    );
    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const ENABLE_QUICK_EDIT_MODE: u32 = 0x0040;
    const ENABLE_EXTENDED_FLAGS: u32 = 0x0080;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(
            id: *const Guid,
            flags: u32,
            token: *mut c_void,
            path: *mut *mut u16,
        ) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(p: *mut c_void);
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn GetConsoleMode(h: *mut c_void, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: *mut c_void, mode: u32) -> i32;
        fn SetConsoleTitleW(title: *const u16) -> i32;
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
        fn CreateMutexW(attrs: *mut c_void, owner: i32, name: *const u16) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    /// True if another copy of the test app is already running for this
    /// user. The mutex stays open until this app ends.
    pub fn already_open() -> bool {
        const ERROR_ALREADY_EXISTS: u32 = 183;
        let name: Vec<u16> = "Local\\LanternLinkTestApp"
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: a named mutex owned by this process; its handle is kept
        // on purpose (Windows closes it when the app ends).
        unsafe {
            let h = CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr());
            !h.is_null() && GetLastError() == ERROR_ALREADY_EXISTS
        }
    }

    /// The console's input mode before `setup_console` changed it.
    static FIRST_MODE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);

    /// The Desktop folder (it may live in OneDrive).
    pub fn desktop() -> Option<PathBuf> {
        let mut p: *mut u16 = std::ptr::null_mut();
        // SAFETY: Windows fills `p` with a string we free with CoTaskMemFree.
        unsafe {
            let ok = SHGetKnownFolderPath(&DESKTOP, 0, std::ptr::null_mut(), &mut p) == 0
                && !p.is_null();
            let out = if ok {
                let mut n = 0;
                while *p.add(n) != 0 && n < 32_768 {
                    n += 1;
                }
                Some(PathBuf::from(std::ffi::OsString::from_wide(
                    std::slice::from_raw_parts(p, n),
                )))
            } else {
                None
            };
            if !p.is_null() {
                CoTaskMemFree(p.cast());
            }
            out
        }
    }

    /// Name the window, and turn off "select text" mode so a stray click
    /// doesn't pause the app.
    pub fn setup_console() {
        let title: Vec<u16> = "Lantern Link test".encode_utf16().chain([0]).collect();
        // SAFETY: plain calls on this process's own console.
        unsafe {
            SetConsoleTitleW(title.as_ptr());
            let h = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0;
            if !h.is_null() && GetConsoleMode(h, &mut mode) != 0 {
                FIRST_MODE.store(mode, std::sync::atomic::Ordering::SeqCst);
                SetConsoleMode(h, (mode & !ENABLE_QUICK_EDIT_MODE) | ENABLE_EXTENDED_FLAGS);
            }
        }
    }

    /// Put "select text" back once the test is over, so the report can be
    /// copied from the window.
    pub fn allow_select() {
        let mode = FIRST_MODE.load(std::sync::atomic::Ordering::SeqCst);
        if mode == u32::MAX {
            return;
        }
        // SAFETY: plain calls on this process's own console.
        unsafe {
            let h = GetStdHandle(STD_INPUT_HANDLE);
            if !h.is_null() {
                SetConsoleMode(h, mode | ENABLE_EXTENDED_FLAGS);
            }
        }
    }

    /// Runs on Windows' own thread when the window's X is clicked, Ctrl+C is
    /// pressed or the PC signs out: asks the app to save its report and tell
    /// the other PC, waits a few seconds for that, then lets Windows end it.
    unsafe extern "system" fn on_close(_event: u32) -> i32 {
        super::CLOSING.store(true, std::sync::atomic::Ordering::SeqCst);
        for _ in 0..80 {
            if super::CLOSED.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        // Not handled here: Windows goes on and ends the app.
        0
    }

    pub fn catch_close() {
        // SAFETY: `on_close` is a plain function that lives for the whole app.
        unsafe { SetConsoleCtrlHandler(Some(on_close), 1) };
    }

    /// Open File Explorer with the file picked out.
    pub fn show_file(p: &Path) {
        use std::os::windows::process::CommandExt;
        let wide: Vec<u16> = p.as_os_str().encode_wide().collect();
        let text = String::from_utf16_lossy(&wide);
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{text}\""))
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn seconds_read_plainly() {
        assert_eq!(seconds_text(1.2), "1 second");
        assert_eq!(seconds_text(0.4), "0 seconds");
        assert_eq!(seconds_text(42.0), "42 seconds");
    }

    use super::{near_miss, seconds_text, take_line, typed_here};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    fn v4(a: u8, b: u8, c: u8, d: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(a, b, c, d))
    }

    #[test]
    fn typos_of_a_home_address_are_caught() {
        let want = Some(Ipv4Addr::new(192, 168, 1, 233));
        for typo in [
            v4(192, 169, 1, 233),
            v4(192, 186, 1, 233),
            v4(192, 16, 1, 233),
            v4(129, 168, 1, 233),
            v4(193, 168, 1, 233),
            v4(19, 168, 1, 233),
        ] {
            assert_eq!(near_miss(typo), want, "{typo}");
        }
    }

    #[test]
    fn real_addresses_are_left_alone() {
        for fine in [
            v4(192, 168, 1, 233),
            v4(10, 0, 0, 5),
            v4(81, 2, 69, 160),
            v4(172, 16, 0, 2),
            v4(8, 8, 8, 8),
            v4(192, 0, 2, 1),
        ] {
            assert_eq!(near_miss(fine), None, "{fine}");
        }
        assert_eq!(near_miss("::1".parse().unwrap()), None);
    }

    /// Typed lines come through; once the input closes, that is noticed
    /// (so the pairing wait can end instead of running hidden forever).
    #[test]
    fn closed_input_is_noticed() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut closed = false;
        assert_eq!(take_line(&rx, &mut closed), None);
        assert!(!closed, "nothing typed yet is not closed");
        tx.send(Some("192.168.1.5".to_string())).unwrap();
        tx.send(None).unwrap();
        assert_eq!(take_line(&rx, &mut closed).as_deref(), Some("192.168.1.5"));
        assert!(!closed);
        assert_eq!(take_line(&rx, &mut closed), None);
        assert!(closed);
        // The reading thread has ended: still closed.
        drop(tx);
        let mut again = false;
        assert_eq!(take_line(&rx, &mut again), None);
        assert!(again);
    }

    /// A PC found through an IPv6 socket (::ffff:a.b.c.d) still matches the
    /// IPv4 address typed for it; another port or address doesn't.
    #[test]
    fn a_mapped_address_matches_the_typed_one() {
        let typed: Vec<SocketAddr> = vec!["192.168.1.20:47800".parse().unwrap()];
        assert!(typed_here("192.168.1.20:47800".parse().unwrap(), &typed));
        assert!(typed_here(
            "[::ffff:192.168.1.20]:47800".parse().unwrap(),
            &typed
        ));
        assert!(!typed_here(
            "[::ffff:192.168.1.20]:47801".parse().unwrap(),
            &typed
        ));
        assert!(!typed_here("192.168.1.21:47800".parse().unwrap(), &typed));
        let typed6: Vec<SocketAddr> = vec!["[::ffff:192.168.1.20]:47800".parse().unwrap()];
        assert!(typed_here("192.168.1.20:47800".parse().unwrap(), &typed6));
    }
}
