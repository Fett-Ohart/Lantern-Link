// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Two working Lantern Links on this PC, talking over the loopback with the
//! real lock and pretend sound: finding, pairing both ways round, wrong
//! codes, running out of time, sound arriving, pausing, removing, home
//! linking off, settings and the report.
use super::*;
use crate::sound::Device;
use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::time::Instant;

/// What one pretend PC has played, and how many blocks it was asked for.
#[derive(Default)]
pub(super) struct Heard {
    played: AtomicUsize,
    pub loudest: Mutex<i16>,
    opened_in: Mutex<Vec<InKind>>,
    opened_out: Mutex<Vec<(String, String)>>,
    /// The microphone howls: as loud as it gets.
    howls: AtomicBool,
    /// This PC's speakers: when they were opened, and the loudest there.
    opened_here: Mutex<Vec<(String, String)>>,
    loudest_here: Mutex<i16>,
}

/// A pretend device: a loud square wave, one 5 ms block every 5 ms.
struct FakeIn {
    t: u64,
    since: Instant,
    heard: Arc<Heard>,
}
impl SoundIn for FakeIn {
    fn take_block(&mut self) -> Option<Vec<i16>> {
        if self.since.elapsed().as_micros() < u128::from(self.t) * u128::from(BLOCK_US) {
            return None;
        }
        self.t += 1;
        let loud = if self.heard.howls.load(Ordering::Relaxed) {
            32_000
        } else {
            8000
        };
        let v = if self.t.is_multiple_of(2) {
            loud
        } else {
            -loud
        };
        Some(vec![v; BLOCK_SAMPLES])
    }
}

struct FakeOut(Arc<Heard>);
impl SoundOut for FakeOut {
    fn push(&mut self, samples: &[i16]) {
        self.0.played.fetch_add(samples.len(), Ordering::Relaxed);
        let peak = samples
            .iter()
            .map(|s| s.saturating_abs())
            .max()
            .unwrap_or(0);
        let mut l = self.0.loudest.lock().unwrap();
        *l = (*l).max(peak);
    }
}

struct FakeHere(Arc<Heard>);
impl SoundOut for FakeHere {
    fn push(&mut self, samples: &[i16]) {
        let peak = samples.iter().map(|s| s.saturating_abs()).max();
        let mut l = self.0.loudest_here.lock().unwrap();
        *l = (*l).max(peak.unwrap_or(0));
    }
}

fn pretend_sound(heard: Arc<Heard>) -> SoundSystem {
    let (h_in, h_here, h_out) = (heard.clone(), heard.clone(), heard);
    SoundSystem {
        open_speakers: Box::new(move |name, label| {
            let h = h_here.clone();
            (h.opened_here.lock().unwrap()).push((name.into(), label.into()));
            Some(Box::new(FakeHere(h)) as Box<dyn SoundOut>)
        }),
        open_in: Box::new(move |k| {
            h_in.opened_in.lock().unwrap().push(k.clone());
            Some(Box::new(FakeIn {
                t: 0,
                since: Instant::now(),
                heard: h_in.clone(),
            }) as Box<dyn SoundIn>)
        }),
        open_out: Box::new(move |name, label| {
            h_out
                .opened_out
                .lock()
                .unwrap()
                .push((name.into(), label.into()));
            Some(Box::new(FakeOut(h_out.clone())) as Box<dyn SoundOut>)
        }),
        list: Box::new(|| {
            Some(Devices {
                mics: vec![
                    Device {
                        name: "usb_mic".into(),
                        label: "USB microphone".into(),
                    },
                    Device {
                        name: "headset".into(),
                        label: "Headset microphone".into(),
                    },
                ],
                lantern: false,
                handles_sound: true,
                ..Default::default()
            })
        }),
        works: true,
    }
}

pub(super) fn folder(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lantern-link-engine-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn engine_in(dir: &Path, heard: Arc<Heard>) -> Engine {
    engine_with(dir, heard, RouterLook::Off, 0)
}

fn engine_with(dir: &Path, heard: Arc<Heard>, router: RouterLook, router_port: u16) -> Engine {
    engine_at(dir, heard, router, router_port, "127.0.0.1:0")
}

fn engine_at(
    dir: &Path,
    heard: Arc<Heard>,
    router: RouterLook,
    router_port: u16,
    bind: &str,
) -> Engine {
    engine_full(
        dir,
        pretend_sound(heard),
        router,
        router_port,
        "linux",
        bind,
    )
}

fn engine_on(
    dir: &Path,
    sound: SoundSystem,
    router: RouterLook,
    router_port: u16,
    plat: &'static str,
) -> Engine {
    engine_full(dir, sound, router, router_port, plat, "127.0.0.1:0")
}

fn engine_full(
    dir: &Path,
    sound: SoundSystem,
    router: RouterLook,
    router_port: u16,
    plat: &'static str,
    bind: &str,
) -> Engine {
    let key = dir.join("link-key");
    Engine::start(Options {
        bind: bind.into(),
        find_at: Vec::new(),
        dir: Some(dir.to_path_buf()),
        make_lock: Box::new(move || {
            lantern_lock::key_file::load_or_make(&key)
                .map(|l| Box::new(l) as Box<dyn Lock>)
                .map_err(|e| e.to_string())
        }),
        sound,
        video: crate::video::pretend(),
        router,
        router_port,
        plat,
    })
}

/// A pretend PC, named, with the welcome page done.
pub(super) struct Pc {
    pub e: Engine,
    pub heard: Arc<Heard>,
    pub dir: PathBuf,
}

pub(super) fn pc(tag: &str, name: &str) -> Pc {
    let dir = folder(tag);
    let heard = Arc::new(Heard::default());
    let e = engine_in(&dir, heard.clone());
    assert_eq!(e.call("rename", &[json!(name)]), json!(name));
    assert_eq!(
        e.call("set", &[json!("firstRun"), json!(false)]),
        json!(true)
    );
    Pc { e, heard, dir }
}

pub(super) fn wait_for(what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

pub(super) fn addr(p: &Pc) -> SocketAddr {
    let mut a = None;
    wait_for("Link to start", 5, || {
        a = p.e.my_addr();
        a.is_some()
    });
    a.unwrap()
}

/// Two PCs that can find each other at home.
pub(super) fn two(tag: &str) -> (Pc, Pc) {
    let a = pc(&format!("{tag}-a"), "Desk PC");
    let b = pc(&format!("{tag}-b"), "Stream PC");
    let (aa, ba) = (addr(&a), addr(&b));
    a.e.set_find_at(vec![ba]);
    b.e.set_find_at(vec![aa]);
    (a, b)
}

pub(super) fn snap(p: &Pc) -> Value {
    p.e.snapshot()
}

fn found_id(p: &Pc, name: &str) -> String {
    let mut id = String::new();
    wait_for(&format!("{name} to be found"), 10, || {
        let s = snap(p);
        if let Some(f) = s["found"]
            .as_array()
            .and_then(|f| f.iter().find(|f| f["name"] == name))
        {
            id = f["id"].as_str().unwrap().to_string();
            true
        } else {
            false
        }
    });
    id
}

fn state(p: &Pc) -> String {
    snap(p)["pairState"].as_str().unwrap().to_string()
}

/// Pair a with b: a presses Pair and shows the code, b types it.
pub(super) fn pair(a: &Pc, b: &Pc) -> String {
    let id = found_id(a, "Stream PC");
    assert_eq!(a.e.call("startPair", &[json!(id)]), json!(true));
    let s = snap(a);
    assert_eq!(s["pairState"], "showing");
    assert_eq!(s["pairWith"], "Stream PC");
    let code = s["shownCode"].as_str().unwrap().to_string();
    assert!(
        code.len() == 6 && code.bytes().all(|c| c.is_ascii_digit()),
        "a six-digit code: {code}"
    );
    wait_for("the other PC to ask for the code", 10, || {
        state(b) == "code"
    });
    assert_eq!(
        snap(b)["pairWith"],
        "Desk PC",
        "the typing PC is told who asked"
    );
    assert_eq!(
        snap(b)["shownCode"],
        "",
        "the typing PC never sees the code"
    );
    assert_eq!(b.e.call("submitCode", &[json!(code)]), json!(true));
    wait_for("both PCs to be paired", 10, || {
        state(a) == "done" && state(b) == "done"
    });
    id
}

/// Received sound plays on the speakers here by itself, as loud as the slider
/// says, and is then left out of what's sent.
#[test]
fn received_sound_plays_on_the_speakers_and_isnt_sent_back() {
    let (a, b) = two("speakers");
    let to_b = json!(pair(&a, &b));
    let loudest = |ms| {
        *a.heard.loudest_here.lock().unwrap() = 0;
        std::thread::sleep(Duration::from_millis(ms));
        *a.heard.loudest_here.lock().unwrap()
    };
    wait_for("the sound on the speakers", 15, || loudest(100) == 8000);
    let (name, label) = a.heard.opened_here.lock().unwrap()[0].clone();
    assert!(name.starts_with("lantern_link.play."), "{name}");
    assert_eq!(label, "Lantern Link: from Stream PC");
    let last = || a.heard.opened_in.lock().unwrap().last().cloned();
    assert_eq!(last(), Some(InKind::Others), "its sound would go back");
    // Quieter, at once; the device for apps still has all of it.
    let set = |on: bool, level: f64| {
        assert_eq!(
            a.e.call("setHear", &[to_b.clone(), json!(on), json!(level)]),
            json!(true)
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    set(true, 0.5);
    assert_eq!(loudest(300), 1000);
    *a.heard.loudest.lock().unwrap() = 0;
    wait_for("the whole sound for apps", 5, || {
        *a.heard.loudest.lock().unwrap() == 8000
    });
    // Off here: silent, and everything you hear is taken as before.
    set(false, 0.5);
    assert_eq!(loudest(300), 0);
    wait_for("everything you hear", 5, || last() == Some(InKind::All));
    assert_eq!(
        a.e.call("setHear", &[to_b, json!(true), json!(7)]),
        json!(false)
    );
    // Kept for the next start, once the slider rests.
    std::thread::sleep(Duration::from_millis(1500));
    let text = std::fs::read_to_string(a.dir.join("pcs.json")).unwrap();
    let saved: Value = serde_json::from_str(&text).unwrap();
    assert!(saved.to_string().contains("\"hear\":false,"), "{saved}");
    assert!(saved.to_string().contains("\"level\":0.5"), "{saved}");
}

#[test]
fn pairing_with_a_pc_at_home_and_sound_both_ways() {
    let (a, b) = two("pair");
    pair(&a, &b);
    let (sa, sb) = (snap(&a), snap(&b));
    assert_eq!(sa["peers"].as_array().unwrap().len(), 1);
    assert_eq!(sa["peers"][0]["name"], "Stream PC");
    assert_eq!(sb["peers"][0]["name"], "Desk PC");
    assert_eq!(sa["peers"][0]["mode"], "both", "new PCs send and receive");
    assert_eq!(
        sa["found"].as_array().unwrap().len(),
        0,
        "a paired PC isn't listed as found"
    );
    wait_for("both to be online", 10, || {
        snap(&a)["peers"][0]["online"] == true && snap(&b)["peers"][0]["online"] == true
    });
    // Sound arrives on both PCs, and their meters move.
    wait_for("sound both ways", 15, || {
        a.heard.played.load(Ordering::Relaxed) > 48_000
            && b.heard.played.load(Ordering::Relaxed) > 48_000
    });
    assert!(
        *a.heard.loudest.lock().unwrap() >= 7000,
        "the sound arrives as it was sent"
    );
    let id = sa["peers"][0]["id"].as_str().unwrap().to_string();
    wait_for("a meter to move", 5, || {
        a.e.levels()[&id][0].as_f64().unwrap_or(0.0) > 0.5
    });
    // Received sound has its own device, named after the PC it comes from.
    assert!(
        a.heard
            .opened_out
            .lock()
            .unwrap()
            .iter()
            .any(|(n, l)| n.starts_with("lantern_link.") && l == "Lantern Link: from Stream PC")
    );
    assert!(
        (a.heard.opened_in.lock().unwrap().iter())
            .any(|k| matches!(k, InKind::All | InKind::Others)),
        "everything you hear is sent by default"
    );
    // Both remember the pairing.
    assert!(
        std::fs::read_to_string(a.dir.join("pcs.json"))
            .unwrap()
            .contains("Stream PC")
    );
    assert!(
        std::fs::read_to_string(b.dir.join("pcs.json"))
            .unwrap()
            .contains("Desk PC")
    );
}

#[test]
fn a_wrong_code_stops_the_pairing_on_both_pcs() {
    let (a, b) = two("wrong");
    let id = found_id(&a, "Stream PC");
    assert_eq!(a.e.call("startPair", &[json!(id)]), json!(true));
    let code = snap(&a)["shownCode"].as_str().unwrap().to_string();
    let wrong = if code == "111111" { "222222" } else { "111111" };
    wait_for("the code page", 10, || state(&b) == "code");
    assert_eq!(b.e.call("submitCode", &[json!("12")]), json!(false));
    assert_eq!(snap(&b)["pairError"], "The code has six digits.");
    b.e.call("submitCode", &[json!(wrong)]);
    wait_for("the pairing to stop", 10, || {
        state(&b) == "failed" && state(&a) == "failed"
    });
    for (p, says) in [
        (&a, "A code that didn't match was typed"),
        (
            &b,
            "That code didn't match, or the other PC stopped pairing, so it no longer works.",
        ),
    ] {
        let why = snap(p)["pairError"].as_str().unwrap().to_string();
        assert!(why.starts_with(says), "{why}");
    }
    assert_eq!(
        snap(&a)["shownCode"],
        "",
        "a stopped code isn't shown any more"
    );
    assert_eq!(snap(&a)["peers"].as_array().unwrap().len(), 0);
    // A fresh code works, and the wrong one isn't sent again.
    assert_eq!(a.e.call("cancelPair", &[]), json!(true));
    b.e.call("cancelPair", &[]);
    // Not even after a rename, which starts the link again.
    b.e.call("rename", &[json!("Renamed PC")]);
    let id = found_id(&a, "Renamed PC");
    a.e.call("startPair", &[json!(id)]);
    wait_for("the next code page", 15, || state(&b) == "code");
    assert_eq!(b.e.call("submitCode", &[json!(wrong)]), json!(false));
    assert_eq!(
        snap(&b)["pairError"],
        "That code was tried already. Start pairing again on the other PC to get a new one."
    );
    let next = snap(&a)["shownCode"].clone();
    assert_eq!(b.e.call("submitCode", &[next]), json!(true));
    wait_for("both to be paired", 10, || {
        state(&a) == "done" && state(&b) == "done"
    });
}

/// A PC's name is never a way to hand the person a code.
#[test]
fn a_name_that_looks_like_a_code_isnt_shown() {
    for bad in ["Stream PC (code 482 917)", "٤٨٢٩١٧", "4-8-2-9-1-7"] {
        assert_eq!(asker(bad), "", "{bad}");
    }
    for good in ["Stream PC", "DESKTOP-4F7A219", "PC 2024"] {
        assert_eq!(asker(good), good);
    }
}

/// While one PC's question is open, another PC's is turned away and that's
/// said; and questions that ended without pairing come back slower and
/// slower.
#[test]
fn another_pcs_ask_is_turned_away_and_asking_over_and_over_slows_down() {
    let (a, b) = two("crowd");
    let c = pc("crowd-c", "Stream PC");
    c.e.set_find_at(vec![addr(&a)]);
    let (at_b, at_c) = (found_id(&b, "Desk PC"), found_id(&c, "Desk PC"));
    b.e.call("startPair", &[json!(at_b)]);
    wait_for("the code page", 10, || state(&a) == "code");
    c.e.call("startPair", &[json!(at_c)]);
    wait_for("the second ask to be told", 10, || {
        snap(&a)["pairError"].as_str().unwrap().starts_with(
            "Another PC, \"Stream PC\", asked to pair at the same time and was turned away.",
        )
    });
    assert_eq!(state(&a), "code");
    // "Not now": the first one is over for good, and the second only comes
    // after a quiet moment.
    let t = Instant::now();
    a.e.call("cancelPair", &[]);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(state(&a), "idle");
    wait_for("the other question", 15, || state(&a) == "code");
    assert!(t.elapsed() >= Duration::from_millis(4500));
    let code = snap(&c)["shownCode"].clone();
    a.e.call("submitCode", &[code]);
    wait_for("the right PC to be paired", 10, || {
        state(&a) == "done" && state(&c) == "done"
    });
    // A made-up PC asking again and again: the waits grow to a minute.
    let waits: Vec<u64> = a.e.with(|s| {
        (0..7)
            .map(|_| {
                s.begin(Step::Code(LinkId([1; 16])), false, "x");
                s.cancel_pair();
                (s.asks_after - s.now()).div_ceil(1_000_000)
            })
            .collect()
    });
    assert_eq!(waits, [5, 10, 20, 40, 60, 600, 600]);
    let v = snap(&a);
    assert_eq!(state(&a), "failed", "the long wait is said, not silent");
    assert!(v["pairError"].as_str().unwrap().contains("10 minutes"));
    let why = a.e.with(|s| {
        s.begin(Step::Code(LinkId([1; 16])), false, "x");
        s.fail_pairing("Stopped.");
        s.pair.error.clone()
    });
    assert!(why.starts_with("Stopped. That was one time too many. For the next 10 minutes"));
}

#[test]
fn a_code_runs_out_after_five_minutes() {
    let (a, b) = two("timeout");
    let id = found_id(&a, "Stream PC");
    a.e.call("startPair", &[json!(id)]);
    wait_for("the code page", 10, || state(&b) == "code");
    assert!(snap(&a)["secondsLeft"].as_u64().unwrap() > 290);
    a.e.skip(301_000_000);
    b.e.skip(301_000_000);
    wait_for("time to run out", 5, || {
        state(&a) == "failed" && state(&b) == "failed"
    });
    assert!(
        snap(&a)["pairError"]
            .as_str()
            .unwrap()
            .starts_with("The code ran out after 5 minutes.")
    );
}

#[test]
fn only_one_pairing_at_a_time_and_cancel_tells_nobody_a_code() {
    let (a, b) = two("busy");
    let id = found_id(&a, "Stream PC");
    assert_eq!(a.e.call("startPair", &[json!(id)]), json!(true));
    assert_eq!(
        a.e.call("startPair", &[json!(id)]),
        json!(false),
        "already pairing"
    );
    assert_eq!(
        a.e.call("connectTo", &[json!("192.168.0.42"), json!(false)]),
        json!("Another pairing is under way. Finish or stop it first.")
    );
    wait_for("the code page", 10, || state(&b) == "code");
    b.e.call("cancelPair", &[]);
    assert_eq!(state(&b), "idle");
    a.e.call("cancelPair", &[]);
    assert_eq!(state(&a), "idle");
    assert_eq!(snap(&a)["shownCode"], "");
}

#[test]
fn pairing_by_typed_address() {
    let (a, b) = two("address");
    // No finding: only the address.
    a.e.set_find_at(vec![]);
    b.e.set_find_at(vec![]);
    let to = addr(&b).to_string();
    assert_eq!(a.e.call("connectTo", &[json!(to), json!(false)]), json!(""));
    assert_eq!(state(&a), "showing");
    assert_eq!(
        snap(&a)["shownCode"],
        "",
        "no code until the other PC answers"
    );
    wait_for("the other PC to answer", 10, || {
        !snap(&a)["shownCode"].as_str().unwrap().is_empty()
    });
    let code = snap(&a)["shownCode"].as_str().unwrap().to_string();
    assert_eq!(snap(&a)["pairWith"], "Stream PC");
    wait_for("the code page", 10, || state(&b) == "code");
    b.e.call("submitCode", &[json!(code)]);
    wait_for("paired", 10, || state(&a) == "done" && state(&b) == "done");
    // Pairing again with the same PC is refused plainly.
    a.e.call("cancelPair", &[]);
    assert_eq!(a.e.call("connectTo", &[json!(to), json!(false)]), json!(""));
    wait_for("the refusal", 10, || state(&a) == "failed");
    assert!(
        snap(&a)["pairError"]
            .as_str()
            .unwrap()
            .contains("already paired")
    );
}

#[test]
fn nobody_at_the_address_gives_up_after_twenty_seconds() {
    let a = pc("nobody", "Desk PC");
    addr(&a);
    // A port nobody listens on.
    let free = std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    assert_eq!(
        a.e.call("connectTo", &[json!(free.to_string()), json!(false)]),
        json!("")
    );
    a.e.skip(21_000_000);
    wait_for("giving up", 5, || state(&a) == "failed");
    assert!(
        snap(&a)["pairError"]
            .as_str()
            .unwrap()
            .starts_with("Lantern Link couldn't reach that PC.")
    );
}

#[test]
fn typed_addresses_are_checked() {
    let a = pc("typed", "Desk PC");
    addr(&a);
    assert_eq!(check_address(""), "Type the other PC's address first.");
    assert_eq!(
        check_address("192.168.0.300"),
        "That address has a number bigger than 255. Check it for a typo."
    );
    assert_eq!(
        check_address("192.168.0"),
        "That address needs four numbers with dots between them."
    );
    assert_eq!(
        check_address("not an address!"),
        "That doesn't look like an address. Check it for a typo."
    );
    assert_eq!(check_address(" 192.168.0.42 "), "");
    assert_eq!(check_address("media-pc.local"), "");
    assert_eq!(
        check_address("192.168.000.042"),
        "Leave out zeros at the front of a number. For example, type 0 instead of 000."
    );
    assert_eq!(check_address("203.0.113.24:47800"), "");
    assert_eq!(
        check_address("203.0.113.24:0"),
        "The number after the colon has to be between 1 and 65535."
    );
    assert_eq!(
        check_address("203.0.113.24:99999"),
        "The number after the colon has to be between 1 and 65535."
    );
    assert_eq!(
        check_address(":47800"),
        "That doesn't look like an address. Check it for a typo."
    );
    // A PC in another home needs that switch on, and an internet address.
    assert_eq!(
        a.e.call("connectTo", &[json!("203.0.113.24"), json!(true)]),
        json!("Turn on \"Link with a PC in another home\" first.")
    );
    a.e.call("setAway", &[json!(true)]);
    assert_eq!(
        a.e.call("connectTo", &[json!("192.168.0.42"), json!(true)]),
        json!("That's an address at home. Use Add a PC for PCs at home.")
    );
    a.e.call("setHome", &[json!(false)]);
    assert_eq!(
        a.e.call("connectTo", &[json!("192.168.0.42"), json!(false)]),
        json!("Linking with your PCs at home is off.")
    );
}

#[test]
fn settings_paused_mode_and_source_are_kept() {
    let (a, b) = two("settings");
    pair(&a, &b);
    let id = snap(&a)["peers"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        a.e.call("setMode", &[json!(id), json!("send")]),
        json!(true)
    );
    assert_eq!(
        a.e.call("setMode", &[json!(id), json!("loud")]),
        json!(false)
    );
    assert_eq!(
        a.e.call("setSource", &[json!(id), json!("mic")]),
        json!(true)
    );
    assert_eq!(a.e.call("setMic", &[json!(id), json!(1)]), json!(true));
    assert_eq!(a.e.call("setMic", &[json!(id), json!(9)]), json!(false));
    assert_eq!(
        a.e.call("setSource", &[json!(id), json!("lantern")]),
        json!(false),
        "no Lantern Audio running"
    );
    assert_eq!(a.e.call("setMix", &[json!(id), json!("chat")]), json!(true));
    assert_eq!(
        a.e.call("setOutput", &[json!(id), json!(0)]),
        json!(false),
        "Linux has no outputs to pick"
    );
    assert_eq!(
        a.e.call("setPaused", &[json!(id), json!(true)]),
        json!(true)
    );
    assert_eq!(
        a.e.call("setMode", &[json!("00"), json!("send")]),
        json!(false),
        "unknown PC"
    );
    let p = &snap(&a)["peers"][0];
    assert_eq!(
        (
            p["mode"].as_str(),
            p["source"].as_str(),
            p["mic"].as_u64(),
            p["mix"].as_str(),
            p["paused"].as_bool()
        ),
        (Some("send"), Some("mic"), Some(1), Some("chat"), Some(true))
    );
    // The microphone picked is the one opened, once unpaused.
    a.e.call("setPaused", &[json!(id), json!(false)]);
    wait_for("the microphone to open", 10, || {
        a.heard
            .opened_in
            .lock()
            .unwrap()
            .contains(&InKind::Mic("headset".into()))
    });
    // Window settings.
    for (k, v) in [
        ("style", json!("ember")),
        ("startAtLogin", json!(false)),
        ("closeToTray", json!(false)),
        ("minimizeToTray", json!(false)),
        ("ownTitleBar", json!(false)),
        ("videoCard", json!(true)),
    ] {
        assert_eq!(a.e.call("set", &[json!(k), v.clone()]), json!(true), "{k}");
        assert_eq!(snap(&a)[k], v, "{k}");
    }
    assert_eq!(
        a.e.call("set", &[json!("style"), json!("neon")]),
        json!(false)
    );
    assert_eq!(
        a.e.call("set", &[json!("firstRun"), json!(true)]),
        json!(true)
    );
    assert_eq!(
        snap(&a)["firstRun"],
        false,
        "the welcome page only ever finishes"
    );
    // All of it comes back after a restart.
    let dir = a.dir.clone();
    drop(a);
    let again = engine_in(&dir, Arc::new(Heard::default()));
    let s = again.snapshot();
    assert_eq!(s["style"], "ember");
    assert_eq!(s["name"], "Desk PC");
    assert_eq!(s["firstRun"], false);
    assert_eq!(s["peers"][0]["mode"], "send");
    assert_eq!(s["peers"][0]["mix"], "chat");
    assert_eq!(s["peers"][0]["name"], "Stream PC");
}

#[test]
fn a_restarted_pc_links_again_without_pairing() {
    let (a, b) = two("again");
    pair(&a, &b);
    let dir = a.dir.clone();
    drop(a);
    let heard = Arc::new(Heard::default());
    let a2 = Pc {
        e: engine_in(&dir, heard.clone()),
        heard,
        dir,
    };
    a2.e.set_find_at(vec![addr(&b)]);
    b.e.set_find_at(vec![addr(&a2)]);
    wait_for("linked again", 15, || {
        snap(&a2)["peers"][0]["online"] == true && snap(&b)["peers"][0]["online"] == true
    });
    wait_for("sound again", 15, || {
        a2.heard.played.load(Ordering::Relaxed) > 24_000
    });
}

/// A PC that lost its list of pairings: here it's still saved, and it can be
/// paired again under Add a PC without removing it first.
#[test]
fn a_pc_that_forgot_this_one_can_be_paired_again() {
    let (a, b) = two("forgot");
    pair(&a, &b);
    for p in [&a, &b] {
        p.e.call("cancelPair", &[]);
    }
    let Pc { e, heard, dir } = b;
    drop(e);
    std::fs::remove_file(dir.join("pcs.json")).unwrap();
    let e = engine_in(&dir, heard.clone());
    let b = Pc { e, heard, dir };
    b.e.set_find_at(vec![addr(&a)]);
    a.e.set_find_at(vec![addr(&b)]);
    // Not at once: a PC that just started links by itself in a moment.
    found_id(&b, "Desk PC");
    assert!(snap(&a)["found"].as_array().unwrap().is_empty());
    wait_for("it to be offered again", 20, || {
        snap(&a)["found"][0]["name"] == "Stream PC"
    });
    pair(&a, &b);
    wait_for("both to be linked", 10, || {
        snap(&a)["peers"][0]["online"] == true && snap(&b)["peers"][0]["online"] == true
    });
    assert_eq!(
        snap(&a)["peers"].as_array().unwrap().len(),
        1,
        "once in the list"
    );
    assert!(snap(&a)["found"].as_array().unwrap().is_empty());
}

#[test]
fn removing_a_pc_tells_the_other_one() {
    let (a, b) = two("remove");
    pair(&a, &b);
    let id = snap(&a)["peers"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(a.e.call("remove", &[json!(id)]), json!(true));
    assert_eq!(snap(&a)["peers"].as_array().unwrap().len(), 0);
    wait_for("the other PC to forget too", 10, || {
        snap(&b)["peers"].as_array().unwrap().is_empty()
    });
    assert!(
        !std::fs::read_to_string(b.dir.join("pcs.json"))
            .unwrap_or_default()
            .contains("Desk PC")
    );
    // And it says why the PC is gone from its list.
    let said = snap(&b)["trouble"].as_str().unwrap().to_string();
    assert!(said.starts_with("Desk PC removed this PC"), "{said}");
}

#[test]
fn home_linking_off_closes_the_port_and_refuses_pairing() {
    let (a, b) = two("homeoff");
    found_id(&b, "Desk PC");
    let other = found_id(&a, "Stream PC");
    a.e.call("setHome", &[json!(false)]);
    wait_for("Link to stop", 5, || a.e.my_addr().is_none());
    let s = snap(&a);
    assert_eq!(s["homeOn"], false);
    assert_eq!(s["found"].as_array().unwrap().len(), 0);
    // A PC that was found a moment ago can't be paired with now.
    assert_eq!(a.e.call("startPair", &[json!(other)]), json!(false));
    a.e.call("setHome", &[json!(true)]);
    addr(&a);
}

#[test]
fn nothing_goes_on_the_network_during_the_welcome_page() {
    let dir = folder("welcome");
    let e = engine_in(&dir, Arc::new(Heard::default()));
    std::thread::sleep(Duration::from_millis(200));
    assert!(e.my_addr().is_none());
    // A real-looking PC id, so the welcome page check is what refuses it.
    assert_eq!(e.call("startPair", &[json!("7".repeat(32))]), json!(false));
    assert_eq!(
        e.call("connectTo", &[json!("192.168.0.42"), json!(false)]),
        json!("Finish the welcome page first.")
    );
    e.call("set", &[json!("firstRun"), json!(false)]);
    wait_for("Link to start", 5, || e.my_addr().is_some());
}

#[test]
fn names_are_cleaned_and_a_rename_is_announced() {
    let (a, b) = two("rename");
    found_id(&b, "Desk PC");
    assert_eq!(
        a.e.call("rename", &[json!("  Office\u{202e}PC\n ")]),
        json!("OfficePC")
    );
    assert_eq!(a.e.call("rename", &[json!("")]), json!("Lantern PC"));
    assert_eq!(
        a.e.call("rename", &[json!("Office PC")]),
        json!("Office PC")
    );
    let aa = addr(&a);
    b.e.set_find_at(vec![aa]);
    a.e.set_find_at(vec![addr(&b)]);
    found_id(&b, "Office PC");
}

#[test]
fn the_report_holds_no_names_addresses_or_codes() {
    let (a, b) = two("report");
    // Taken while a pairing code shows: the code isn't in it.
    let other = found_id(&a, "Stream PC");
    assert_eq!(a.e.call("startPair", &[json!(other)]), json!(true));
    let code = snap(&a)["shownCode"].as_str().unwrap().to_string();
    assert_eq!(code.len(), 6);
    let r = a.e.call("reportText", &[]);
    assert!(
        !r.as_str().unwrap().contains(&code),
        "report shows the code: {r}"
    );
    wait_for("the other PC to ask for the code", 10, || {
        state(&b) == "code"
    });
    assert_eq!(b.e.call("submitCode", &[json!(code)]), json!(true));
    wait_for("both PCs to be paired", 10, || {
        state(&a) == "done" && state(&b) == "done"
    });
    let id = snap(&a)["peers"][0]["id"].as_str().unwrap().to_string();
    let r = a.e.call("reportText", &[]);
    let r = r.as_str().unwrap();
    assert!(r.starts_with("Lantern Link "), "{r}");
    for secret in [
        "Desk PC",
        "Stream PC",
        "127.0.0.1",
        &id[..8],
        &addr(&a).port().to_string(),
    ] {
        assert!(!r.contains(secret), "report shows {secret}: {r}");
    }
    assert!(r.contains("Paired PCs: 1"), "{r}");
}

// Windows keeps %APPDATA% private to the user by itself.
#[cfg(unix)]
#[test]
fn files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let (a, b) = two("private");
    pair(&a, &b);
    for f in ["settings.json", "pcs.json", "link-key"] {
        let mode = std::fs::metadata(a.dir.join(f))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "{f}");
    }
}

#[test]
fn bad_commands_are_refused() {
    let a = pc("bad", "Desk PC");
    assert_eq!(a.e.call("explode", &[]), json!(false));
    assert_eq!(a.e.call("setMode", &[]), json!(false));
    assert_eq!(a.e.call("setMic", &[json!("x"), json!(-1)]), json!(false));
    assert_eq!(
        a.e.call("submitCode", &[json!("123456")]),
        json!(false),
        "no pairing under way"
    );
    assert_eq!(
        a.e.call("set", &[json!("closeToTray"), json!("yes")]),
        json!(false)
    );
}

#[test]
fn a_damaged_key_waits_for_a_yes_then_a_new_one_starts_afresh() {
    // Two PCs paired, then this one's key file goes bad.
    let (a, b) = two("new-key");
    pair(&a, &b);
    let (dir, heard) = (a.dir.clone(), a.heard.clone());
    let key = dir.join("link-key");
    let good = std::fs::read(&key).unwrap();
    drop(a);
    std::fs::write(&key, b"half a k").unwrap();
    let a = engine_in(&dir, heard);
    wait_for("the damaged key to be noticed", 5, || {
        a.snapshot()["keyDamaged"] == json!(true)
    });
    assert!(!snap_trouble(&a).is_empty());
    assert_eq!(
        a.snapshot()["peers"].as_array().unwrap().len(),
        1,
        "nothing is forgotten without a yes"
    );
    assert_eq!(
        std::fs::read(&key).unwrap(),
        b"half a k",
        "and the file is left alone"
    );

    assert_eq!(a.call("newKey", &[]), json!(true));
    wait_for("Link to start with the new key", 5, || {
        a.with(|s| s.link.is_some())
    });
    let snap = a.snapshot();
    assert_eq!(snap["keyDamaged"], json!(false));
    assert_eq!(snap_trouble(&a), "");
    assert!(snap["peers"].as_array().unwrap().is_empty());
    let new = std::fs::read(&key).unwrap();
    assert!(new.len() == good.len() && new != good);
    assert_eq!(
        a.call("newKey", &[]),
        json!(false),
        "a key that works is never replaced"
    );
    assert_eq!(std::fs::read(&key).unwrap(), new);
    // The other PC doesn't take the new key for the old one.
    assert_eq!(b.e.snapshot()["peers"].as_array().unwrap().len(), 1);
    drop(a);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn damaged_settings_are_said_and_kept() {
    let (a, b) = two("lostsettings");
    pair(&a, &b);
    let (dir, heard) = (a.dir.clone(), a.heard.clone());
    drop(a);
    std::fs::write(dir.join("settings.json"), "{ half").unwrap();
    let a = engine_in(&dir, heard);
    assert!(snap_trouble(&a).contains("Your settings were damaged"));
    assert_eq!(a.with(|s| s.saved.len()), 1, "the PCs are still paired");
    assert!(dir.join("settings.json.damaged").exists());
}

#[test]
fn a_lost_list_or_key_is_said() {
    let (a, b) = two("lost");
    pair(&a, &b);
    let (dir, heard) = (a.dir.clone(), a.heard.clone());
    drop(a);
    let pcs = std::fs::read(dir.join("pcs.json")).unwrap();
    std::fs::write(dir.join("pcs.json"), &pcs[..pcs.len() / 2]).unwrap();
    let a = engine_in(&dir, heard.clone());
    wait_for("Link to start", 5, || a.with(|s| s.link.is_some()));
    assert!(snap_trouble(&a).contains("list of your paired PCs was damaged"));
    let r = a.call("reportText", &[]);
    assert!(
        r.as_str()
            .unwrap()
            .contains("list of paired PCs was damaged")
    );
    drop(a);
    // The list is fine again, but the key is gone.
    std::fs::write(dir.join("pcs.json"), &pcs).unwrap();
    std::fs::remove_file(dir.join("link-key")).unwrap();
    let a = engine_in(&dir, heard.clone());
    wait_for("Link to start", 5, || a.with(|s| s.link.is_some()));
    assert!(snap_trouble(&a).contains("key was missing"));
    drop(a);
    // Also after a restart, until there's nothing left to pair again.
    let a = engine_in(&dir, heard.clone());
    wait_for("Link to start", 5, || a.with(|s| s.link.is_some()));
    assert!(snap_trouble(&a).contains("key was missing"));
    drop(a);
    // Added again on the other PC, though it's still in the list here.
    let a = Pc {
        e: engine_in(&dir, heard.clone()),
        dir: dir.clone(),
        heard,
    };
    a.e.set_find_at(vec![addr(&b)]);
    b.e.set_find_at(vec![addr(&a)]);
    let old = snap(&b)["peers"][0]["id"].clone();
    b.e.call("remove", std::slice::from_ref(&old));
    // (The old one may still be listed for a few seconds.)
    let mut id = Value::Null;
    wait_for("the PC with its new key", 10, || {
        let there = snap(&b)["found"].clone();
        let new = |f: &&Value| f["name"] == "Desk PC" && f["id"] != old;
        let new = there.as_array().and_then(|f| f.iter().find(new));
        new.map(|f| id = f["id"].clone()).is_some()
    });
    assert_eq!(b.e.call("startPair", &[id]), json!(true));
    let code = snap(&b)["shownCode"].clone();
    wait_for("the code to be asked for", 10, || state(&a) == "code");
    assert_eq!(a.e.call("submitCode", &[code]), json!(true));
    wait_for("both to be paired", 10, || {
        state(&a) == "done" && state(&b) == "done"
    });
    assert_eq!(snap(&a)["peers"].as_array().unwrap().len(), 1);
    assert_eq!(snap_trouble(&a.e), "");
    assert!(!dir.join("key-was-lost.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_taken_port_is_explained() {
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let router = lantern_link::upnp::fake::start(Default::default());
    let dir = folder("taken");
    let key = dir.join("link-key");
    let e = Engine::start(Options {
        video: crate::video::pretend(),
        bind: taken.local_addr().unwrap().to_string(),
        find_at: Vec::new(),
        dir: Some(dir.clone()),
        make_lock: Box::new(move || {
            lantern_lock::key_file::load_or_make(&key)
                .map(|l| Box::new(l) as Box<dyn Lock>)
                .map_err(|e| e.to_string())
        }),
        sound: pretend_sound(Arc::new(Heard::default())),
        router: RouterLook::At(router.ssdp),
        router_port: 47979,
        plat: "linux",
    });
    e.call("set", &[json!("firstRun"), json!(false)]);
    e.call("setAway", &[json!(true)]);
    wait_for("the trouble to be shown", 5, || {
        snap_trouble(&e).contains("already using")
    });
    // The router isn't asked to open anything for a copy without its port.
    std::thread::sleep(Duration::from_millis(1500));
    assert!(router.state.lock().unwrap().mappings.is_empty());
    assert!(router.state.lock().unwrap().questions.is_empty());
}

fn snap_trouble(e: &Engine) -> String {
    e.snapshot()["trouble"].as_str().unwrap_or("").to_string()
}

fn away_with(
    tag: &str,
    setup: lantern_link::upnp::fake::Setup,
    port: u16,
) -> (Engine, lantern_link::upnp::fake::FakeRouter) {
    let router = lantern_link::upnp::fake::start(setup);
    let e = engine_with(
        &folder(tag),
        Arc::new(Heard::default()),
        RouterLook::At(router.ssdp),
        port,
    );
    e.call("set", &[json!("firstRun"), json!(false)]);
    (e, router)
}

#[test]
fn the_router_is_asked_only_while_another_home_is_on() {
    let (e, router) = away_with("router", Default::default(), 47911);
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        router.state.lock().unwrap().questions.is_empty(),
        "nothing asked while it's off"
    );
    assert_eq!(e.snapshot()["publicAddress"], "");
    e.call("setAway", &[json!(true)]);
    wait_for("the router to open the way in", 10, || {
        e.snapshot()["routerState"] == "open"
    });
    // With the port, so whoever types it in reaches this app's port.
    assert_eq!(
        e.snapshot()["publicAddress"]
            .as_str()
            .unwrap()
            .rsplit_once(':')
            .unwrap()
            .0,
        "203.0.113.7"
    );
    assert!(
        router
            .state
            .lock()
            .unwrap()
            .mappings
            .iter()
            .any(|m| m.0 == 47911)
    );
    e.call("setAway", &[json!(false)]);
    wait_for("the way in to close", 10, || {
        router.state.lock().unwrap().mappings.is_empty()
    });
    assert_eq!(
        e.snapshot()["publicAddress"],
        "",
        "the address is only shown while it's open"
    );
}

#[test]
fn a_router_that_says_no_or_a_shared_address_is_explained() {
    let no = lantern_link::upnp::fake::Setup {
        refuse: Some(718),
        ..Default::default()
    };
    let (e, _r) = away_with("router-no", no, 47912);
    e.call("setAway", &[json!(true)]);
    wait_for("taken", 10, || e.snapshot()["routerState"] == "taken");
    assert_eq!(e.snapshot()["publicAddress"], "");
    let no = lantern_link::upnp::fake::Setup {
        refuse: Some(606),
        ..Default::default()
    };
    let (e, _r) = away_with("router-no2", no, 47915);
    e.call("setAway", &[json!(true)]);
    wait_for("refused", 10, || e.snapshot()["routerState"] == "refused");
    assert_eq!(e.snapshot()["publicAddress"], "");
    let shared = lantern_link::upnp::fake::Setup {
        external_ip: "100.64.3.9".into(),
        ..Default::default()
    };
    let (e, _r) = away_with("router-shared", shared, 47913);
    e.call("setAway", &[json!(true)]);
    wait_for("shared", 10, || e.snapshot()["routerState"] == "shared");
    assert_eq!(e.snapshot()["publicAddress"], "");
}

/// A device that stopped working (PipeWire restarted, a mic unplugged).
struct DeadIn;
impl SoundIn for DeadIn {
    fn take_block(&mut self) -> Option<Vec<i16>> {
        None
    }
    fn alive(&self) -> bool {
        false
    }
}

/// A PC set up with one paired PC that gets "Apps you choose", on a sound
/// system made for the test.
fn engine_with_sound(tag: &str, sound: SoundSystem) -> (Engine, PathBuf) {
    let d = folder(tag);
    let s = Settings {
        first_run: false,
        ..Default::default()
    };
    write_private(&d.join("settings.json"), &s.to_json()).unwrap();
    let mut other = SavedPc::new([5; 32], "Other", "10.0.0.50:47800", false);
    other.source = "apps".into();
    write_private(&d.join("pcs.json"), &pcs_json(&[other])).unwrap();
    let key = d.join("link-key");
    let e = Engine::start(Options {
        video: crate::video::pretend(),
        bind: "127.0.0.1:0".into(),
        find_at: Vec::new(),
        dir: Some(d.clone()),
        make_lock: Box::new(move || {
            lantern_lock::key_file::load_or_make(&key)
                .map(|l| Box::new(l) as Box<dyn Lock>)
                .map_err(|e| e.to_string())
        }),
        sound,
        router: RouterLook::Off,
        router_port: 0,
        plat: "linux",
    });
    (e, d)
}

#[test]
fn a_device_that_stopped_working_is_opened_again_slowly() {
    let opens = Arc::new(AtomicUsize::new(0));
    let o = opens.clone();
    let sound = SoundSystem {
        open_in: Box::new(move |_| {
            o.fetch_add(1, Ordering::Relaxed);
            Some(Box::new(DeadIn) as Box<dyn SoundIn>)
        }),
        open_out: Box::new(|_, _| None),
        open_speakers: Box::new(|_, _| None),
        list: Box::new(|| Some(Devices::default())),
        works: true,
    };
    let (e, _d) = engine_with_sound("deadin", sound);
    std::thread::sleep(Duration::from_millis(1500));
    let n = opens.load(Ordering::Relaxed);
    drop(e);
    assert!((1..=2).contains(&n), "opened {n} times in 1.5 seconds");
}

#[test]
fn no_answer_from_the_sound_system_shows_and_is_asked_less() {
    let lists = Arc::new(AtomicUsize::new(0));
    let l = lists.clone();
    let sound = SoundSystem {
        open_in: Box::new(|_| None),
        open_out: Box::new(|_, _| None),
        open_speakers: Box::new(|_, _| None),
        list: Box::new(move || {
            l.fetch_add(1, Ordering::Relaxed);
            None
        }),
        works: true,
    };
    let (e, _d) = engine_with_sound("noanswer", sound);
    wait_for("sound shown as not working", 5, || {
        e.snapshot()["soundWorks"] == json!(false)
    });
    assert!(
        e.call("reportText", &[])
            .as_str()
            .unwrap()
            .contains("PipeWire found but not answering or not handling sound")
    );
    // A few quick tries first (the sound system may be starting), then
    // less often.
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(100));
        let n = lists.load(Ordering::Relaxed);
        e.skip(3_000_000);
        wait_for("asked again soon", 5, || lists.load(Ordering::Relaxed) > n);
    }
    std::thread::sleep(Duration::from_millis(200));
    let first = lists.load(Ordering::Relaxed);
    e.skip(4_000_000);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        lists.load(Ordering::Relaxed),
        first,
        "not asked again after 4 seconds"
    );
    e.skip(30_000_000);
    wait_for("asked again after 30 seconds", 5, || {
        lists.load(Ordering::Relaxed) > first
    });
}

#[test]
fn login_trouble_shows_until_it_works() {
    let p = pc("logintrouble", "Desk PC");
    p.e.set_login_trouble("Lantern Link couldn't add itself to your login programs.");
    assert_eq!(
        p.e.snapshot()["trouble"],
        json!("Lantern Link couldn't add itself to your login programs.")
    );
    p.e.set_login_trouble("");
    assert_eq!(p.e.snapshot()["trouble"], json!(""));
}

#[test]
fn quitting_closes_the_way_in_at_the_router() {
    let (e, router) = away_with("router-quit", Default::default(), 47914);
    e.call("setAway", &[json!(true)]);
    wait_for("the router to open the way in", 10, || {
        e.snapshot()["routerState"] == "open"
    });
    drop(e);
    assert!(
        router.state.lock().unwrap().mappings.is_empty(),
        "closed before quitting finished"
    );
}

#[test]
fn turning_home_off_with_away_on_leaves_pcs_at_home() {
    let (a, b) = two("homeoff-away");
    pair(&a, &b);
    wait_for("online", 10, || {
        snap(&a)["peers"][0]["online"] == true && snap(&b)["peers"][0]["online"] == true
    });
    a.e.call("setAway", &[json!(true)]);
    a.e.call("setHome", &[json!(false)]);
    // Told at once, not found out after 15 seconds of silence.
    wait_for("B hears of it", 5, || {
        snap(&b)["peers"][0]["online"] == false
    });
    std::thread::sleep(Duration::from_secs(18));
    let before = b.heard.played.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        b.heard.played.load(Ordering::Relaxed),
        before,
        "no sound from A"
    );
    assert_eq!(
        snap(&b)["peers"][0]["online"],
        false,
        "B should see A as not on"
    );
}

#[test]
fn quick_away_flips_leave_the_router_closed() {
    let (e, router) = away_with("router-flip", Default::default(), 47931);
    e.call("setAway", &[json!(true)]);
    wait_for("open", 10, || e.snapshot()["routerState"] == "open");
    e.call("setAway", &[json!(false)]);
    e.call("setAway", &[json!(true)]);
    std::thread::sleep(Duration::from_millis(15));
    e.call("setAway", &[json!(false)]);
    std::thread::sleep(Duration::from_secs(4));
    assert!(router.state.lock().unwrap().mappings.is_empty());
}

#[test]
fn many_quick_away_flips_leave_the_router_closed() {
    let (e, router) = away_with("router-flip2", Default::default(), 47932);
    for d in [3u64, 5, 6, 7, 8, 9, 10, 12] {
        e.call("setAway", &[json!(true)]);
        wait_for("open", 10, || e.snapshot()["routerState"] == "open");
        e.call("setAway", &[json!(false)]);
        e.call("setAway", &[json!(true)]);
        std::thread::sleep(Duration::from_millis(d));
        e.call("setAway", &[json!(false)]);
        std::thread::sleep(Duration::from_secs(1));
        let m = router.state.lock().unwrap().mappings.clone();
        if !m.is_empty() {
            panic!("left open at delay {d}");
        }
    }
}

/// A PC set to get only a Lantern Audio mix never gets everything you
/// hear while the first device list is still on its way.
#[test]
fn a_mix_only_pc_gets_nothing_before_the_device_list() {
    let lantern_sound = |heard: Arc<Heard>, delay_ms: u64| {
        let mut s = pretend_sound(heard);
        s.list = Box::new(move || {
            std::thread::sleep(Duration::from_millis(delay_ms));
            Some(Devices {
                mics: vec![],
                lantern: true,
                handles_sound: true,
                ..Default::default()
            })
        });
        s
    };
    let a = {
        let dir = folder("mixfirst-a");
        let heard = Arc::new(Heard::default());
        let key = dir.join("link-key");
        let e = Engine::start(Options {
            video: crate::video::pretend(),
            bind: "127.0.0.1:0".into(),
            find_at: vec![],
            dir: Some(dir.clone()),
            make_lock: Box::new(move || {
                lantern_lock::key_file::load_or_make(&key)
                    .map(|l| Box::new(l) as Box<dyn Lock>)
                    .map_err(|e| e.to_string())
            }),
            sound: lantern_sound(heard.clone(), 0),
            router: RouterLook::Off,
            router_port: 0,
            plat: "linux",
        });
        e.call("rename", &[json!("Desk PC")]);
        e.call("set", &[json!("firstRun"), json!(false)]);
        Pc { e, heard, dir }
    };
    let b = pc("mixfirst-b", "Stream PC");
    let (aa, ba) = (addr(&a), addr(&b));
    a.e.set_find_at(vec![ba]);
    b.e.set_find_at(vec![aa]);
    pair(&a, &b);
    let id = snap(&a)["peers"][0]["id"].as_str().unwrap().to_string();
    wait_for("lantern seen", 5, || {
        snap(&a)["lanternAudioRunning"] == true
    });
    assert_eq!(
        a.e.call("setSource", &[json!(id), json!("lantern")]),
        json!(true)
    );
    assert_eq!(
        a.e.call("setMode", &[json!(id), json!("send")]),
        json!(true)
    );
    let dir = a.dir.clone();
    drop(a);
    // Start again; this time the device list takes 3 seconds to answer.
    let heard = Arc::new(Heard::default());
    let key = dir.join("link-key");
    let e = Engine::start(Options {
        video: crate::video::pretend(),
        bind: "127.0.0.1:0".into(),
        find_at: vec![ba],
        dir: Some(dir.clone()),
        make_lock: Box::new(move || {
            lantern_lock::key_file::load_or_make(&key)
                .map(|l| Box::new(l) as Box<dyn Lock>)
                .map_err(|e| e.to_string())
        }),
        sound: lantern_sound(heard.clone(), 3000),
        router: RouterLook::Off,
        router_port: 0,
        plat: "linux",
    });
    let a2 = Pc { e, heard, dir };
    b.e.set_find_at(vec![addr(&a2)]);
    wait_for("online again", 10, || {
        snap(&a2)["peers"][0]["online"] == true
    });
    std::thread::sleep(Duration::from_millis(3500));
    let opened = a2.heard.opened_in.lock().unwrap().clone();
    assert!(
        !(opened.iter()).any(|k| matches!(k, InKind::All | InKind::Others)),
        "sent everything you hear: {opened:?}"
    );
    assert!(
        opened.contains(&InKind::Mix(lantern_mix_node("stream").into())),
        "{opened:?}"
    );
}

#[test]
fn the_engine_rests_when_no_paired_pc_is_online() {
    let (a, b) = two("rest");
    pair(&a, &b);
    wait_for("both to be online", 10, || {
        snap(&a)["peers"][0]["online"] == true
    });
    wait_for("sound to move", 10, || a.e.with(|s| s.sound_live));
    // Only Desk PC is left. Its device for apps stays open (apps like OBS
    // keep it picked), but nobody is online, so it looks less often.
    drop(b);
    wait_for("the other PC to go offline", 30, || {
        snap(&a)["peers"][0]["online"] == false
    });
    wait_for("the engine to rest", 5, || !a.e.with(|s| s.sound_live));
}

#[test]
fn a_typed_address_reaches_that_copy_not_another_on_the_same_pc() {
    // Two copies of Link on one PC (same IP, different ports) and a third
    // that types one of their addresses: it pairs with the one typed.
    let a = pc("port-a", "Desk PC");
    let b = pc("port-b", "Stream PC");
    let c = pc("port-c", "Laptop");
    let (aa, ca) = (addr(&a), addr(&c));
    // Desk PC is found by Laptop first, so an IP-only match would pick it.
    a.e.set_find_at(vec![ca]);
    wait_for("Laptop to know Desk PC", 10, || {
        snap(&c)["found"]
            .as_array()
            .is_some_and(|f| f.iter().any(|f| f["name"] == "Desk PC"))
    });
    let _ = aa;
    let typed = addr(&b).to_string();
    assert_eq!(
        c.e.call("connectTo", &[json!(typed), json!(false)]),
        json!("")
    );
    wait_for("Laptop to show a code", 10, || {
        !snap(&c)["shownCode"].as_str().unwrap().is_empty()
    });
    assert_eq!(snap(&c)["pairWith"], "Stream PC");
    wait_for("Stream PC to be asked for it", 10, || state(&b) == "code");
    assert_eq!(state(&a), "idle", "Desk PC was never asked");
}

#[test]
fn a_pc_at_home_only_keeps_a_home_address() {
    assert!(address_fits(false, "192.168.0.42:47800"));
    assert!(
        !address_fits(false, "203.0.113.24:47800"),
        "dropped when loaded again, so never saved"
    );
    assert!(address_fits(true, "203.0.113.24:47800"));
    assert!(!address_fits(true, ""));
}

#[test]
fn the_report_during_the_welcome_page_says_link_waits_for_it() {
    let dir = folder("report-welcome");
    let e = engine_in(&dir, Arc::new(Heard::default()));
    let r = e.call("reportText", &[]);
    assert!(
        r.as_str()
            .unwrap()
            .contains("Link running: not yet, the welcome page isn't finished"),
        "{r}"
    );
}

#[test]
fn a_pairing_ask_from_another_copy_on_the_same_pc_doesnt_take_over_a_typed_address() {
    // Laptop reaches a typed address at home where nobody answers yet;
    // Desk PC (the same IP, another port) presses Pair on Laptop meanwhile.
    let a = pc("ask-same-ip-a", "Desk PC");
    let c = pc("ask-same-ip-c", "Laptop");
    let ca = addr(&c);
    a.e.set_find_at(vec![ca]);
    let id = found_id(&a, "Laptop");
    let free = std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    assert_eq!(
        c.e.call("connectTo", &[json!(free.to_string()), json!(false)]),
        json!("")
    );
    assert_eq!(state(&c), "showing");
    assert_eq!(a.e.call("startPair", &[json!(id)]), json!(true));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        state(&c),
        "showing",
        "Laptop still reaches the address it was given"
    );
}

#[test]
fn a_paired_pc_asked_to_pair_again_keeps_its_sound() {
    let (a, b) = two("repair-ask");
    pair(&a, &b);
    a.e.call("cancelPair", &[]);
    b.e.call("cancelPair", &[]);
    wait_for("online", 10, || snap(&a)["peers"][0]["online"] == true);
    let aid = a.e.with(|s| s.link.as_ref().unwrap().id());
    // Stream PC's core asks Desk PC to pair again, from its real address.
    assert!(b.e.with(|s| s.link.as_mut().unwrap().start_pairing(aid).is_ok()));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        snap(&a)["peers"][0]["online"],
        true,
        "still online while asked"
    );
    let before = a.heard.played.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(1000));
    assert!(
        a.heard.played.load(Ordering::Relaxed) > before,
        "sound keeps playing while asked"
    );
    a.e.call("cancelPair", &[]);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        snap(&a)["peers"][0]["online"],
        true,
        "Not now leaves it online"
    );
    let before = a.heard.played.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(1000));
    assert!(
        a.heard.played.load(Ordering::Relaxed) > before,
        "sound keeps playing after Not now"
    );
}

#[test]
fn a_pc_that_answers_from_its_other_address_is_named_not_paired_on_its_own() {
    // Media PC listens on every address (like the real app) and is typed by
    // one of its addresses; it answers from the address the system picks
    // for the way back (a docked PC with Wi-Fi and a cable). It may not be
    // the PC typed, so it isn't paired with by itself: it's named, and the
    // person can pick it from the found list.
    let a = pc("multi-a", "Desk PC");
    let dir = folder("multi-b");
    let key = dir.join("link-key");
    let free = std::net::UdpSocket::bind("0.0.0.0:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let b = Engine::start(Options {
        video: crate::video::pretend(),
        bind: format!("0.0.0.0:{free}"),
        find_at: Vec::new(),
        dir: Some(dir.clone()),
        make_lock: Box::new(move || {
            lantern_lock::key_file::load_or_make(&key)
                .map(|l| Box::new(l) as Box<dyn Lock>)
                .map_err(|e| e.to_string())
        }),
        sound: pretend_sound(Arc::new(Heard::default())),
        router: RouterLook::Off,
        router_port: 0,
        plat: "linux",
    });
    b.call("rename", &[json!("Media PC")]);
    b.call("set", &[json!("firstRun"), json!(false)]);
    std::thread::sleep(Duration::from_millis(300));
    addr(&a);
    assert_eq!(
        a.e.call(
            "connectTo",
            &[json!(format!("127.0.0.2:{free}")), json!(false)]
        ),
        json!("")
    );
    wait_for("Media PC to show up", 10, || {
        snap(&a)["found"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "Media PC")
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        snap(&a)["shownCode"],
        "",
        "no pairing starts with another PC by itself"
    );
    a.e.skip(REACH_US + 1);
    wait_for("it to give up", 5, || state(&a) == "failed");
    let s = snap(&a);
    assert_eq!(s["shownCode"], "");
    let why = s["pairError"].as_str().unwrap_or_default().to_string();
    assert!(
        why.contains("No PC answered") && why.contains("Media PC"),
        "{why}"
    );
}

#[test]
fn a_sound_system_that_answers_a_moment_late_is_found_soon() {
    // At login PipeWire may not be up for the first list.
    let dir = folder("late-list");
    let mut sound = pretend_sound(Arc::new(Heard::default()));
    let calls = Arc::new(AtomicUsize::new(0));
    let c2 = calls.clone();
    let mut real = std::mem::replace(&mut sound.list, Box::new(|| None));
    sound.list = Box::new(move || {
        if c2.fetch_add(1, Ordering::SeqCst) == 0 {
            None
        } else {
            real()
        }
    });
    let key = dir.join("link-key");
    let e = Engine::start(Options {
        video: crate::video::pretend(),
        bind: "127.0.0.1:0".into(),
        find_at: Vec::new(),
        dir: Some(dir.clone()),
        make_lock: Box::new(move || {
            lantern_lock::key_file::load_or_make(&key)
                .map(|l| Box::new(l) as Box<dyn Lock>)
                .map_err(|e| e.to_string())
        }),
        sound,
        router: RouterLook::Off,
        router_port: 0,
        plat: "linux",
    });
    e.call("set", &[json!("firstRun"), json!(false)]);
    // Asked again within seconds, not half a minute later.
    wait_for("a second list", 10, || calls.load(Ordering::SeqCst) >= 2);
    wait_for("the sound system", 3, || e.snapshot()["soundWorks"] == true);
}

#[test]
fn a_pc_that_doesnt_play_the_sound_is_sent_none() {
    let (a, b) = two("wants");
    pair(&a, &b);
    wait_for("sound both ways", 15, || {
        a.heard.played.load(Ordering::Relaxed) > 48_000
            && b.heard.played.load(Ordering::Relaxed) > 48_000
    });
    let id_a = snap(&b)["peers"][0]["id"].as_str().unwrap().to_string();
    // Stream PC only sends to Desk PC now: Desk PC stops sending to it.
    assert_eq!(
        b.e.call("setMode", &[json!(id_a), json!("send")]),
        json!(true)
    );
    let quiet = |p: &Pc| {
        let mut last = p.heard.played.load(Ordering::Relaxed);
        let mut still = Instant::now();
        wait_for("the sound to stop arriving", 10, || {
            let now = p.heard.played.load(Ordering::Relaxed);
            if now != last {
                last = now;
                still = Instant::now();
            }
            still.elapsed() > Duration::from_millis(500)
        });
    };
    quiet(&b);
    let got = b.e.received_from(&id_a);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(b.e.received_from(&id_a), got, "nothing is sent to it");
    // Desk PC still hears Stream PC.
    let before = a.heard.played.load(Ordering::Relaxed);
    wait_for("sound the other way", 5, || {
        a.heard.played.load(Ordering::Relaxed) > before + 4800
    });
    // Back to Both: sound comes again. Paused: it stops again.
    b.e.call("setMode", &[json!(id_a), json!("both")]);
    let before = b.heard.played.load(Ordering::Relaxed);
    wait_for("sound again", 10, || {
        b.heard.played.load(Ordering::Relaxed) > before + 4800
    });
    b.e.call("setPaused", &[json!(id_a), json!(true)]);
    quiet(&b);
    let got = b.e.received_from(&id_a);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        b.e.received_from(&id_a),
        got,
        "nothing is sent while paused"
    );
}

#[test]
#[cfg_attr(
    windows,
    ignore = "uses loopback addresses 127.0.0.2 and 127.0.0.3, which Wine can't bind"
)]
fn an_address_typed_without_a_port_gets_the_apps_own_port() {
    assert!(has_port("192.168.0.42:47801"));
    assert!(has_port("[::1]:47801"));
    assert!(has_port("desk.local:47801"));
    assert!(!has_port("192.168.0.42"));
    assert!(!has_port("::1"));
    assert!(!has_port("[::1]"));
    assert!(!has_port("desk.local"));
    // Two copies on one port, each on its own loopback address, like two
    // PCs at home: typing the other's address alone reaches it.
    let port = std::net::UdpSocket::bind("127.0.0.2:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let make = |tag: &str, ip: &str, name: &str| {
        let dir = folder(tag);
        let heard = Arc::new(Heard::default());
        let e = engine_at(
            &dir,
            heard.clone(),
            RouterLook::Off,
            0,
            &format!("{ip}:{port}"),
        );
        e.call("rename", &[json!(name)]);
        e.call("set", &[json!("firstRun"), json!(false)]);
        Pc { e, heard, dir }
    };
    let a = make("noport-a", "127.0.0.2", "Desk PC");
    let b = make("noport-b", "127.0.0.3", "Stream PC");
    addr(&a);
    addr(&b);
    assert_eq!(
        a.e.call("connectTo", &[json!("127.0.0.3"), json!(false)]),
        json!("")
    );
    wait_for("the other PC to answer", 10, || {
        !snap(&a)["shownCode"].as_str().unwrap().is_empty()
    });
    assert_eq!(snap(&a)["pairWith"], "Stream PC");
}

/// Files left by running Lantern Link with sudo can't be opened. They're
/// never written over, and read once they can be opened again. (Only checked
/// as an ordinary user: an administrator may open any file.)
#[test]
#[cfg(unix)]
fn files_it_may_not_open_are_never_written_over() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("blocked");
    let a = [7u8; lantern_link::lock::KEY_LEN];
    let saved = vec![SavedPc::new(a, "Stream PC", "192.168.0.42:47801", false)];
    let s = Settings {
        name: "Media PC".into(),
        first_run: false,
        style: "ember".into(),
        ..Default::default()
    };
    write_private(&dir.join("settings.json"), &s.to_json()).unwrap();
    write_private(&dir.join("pcs.json"), &pcs_json(&saved)).unwrap();
    lantern_lock::key_file::load_or_make(&dir.join("link-key")).unwrap();
    let lock = |f: &str, mode| {
        std::fs::set_permissions(dir.join(f), std::fs::Permissions::from_mode(mode)).unwrap()
    };
    lock("settings.json", 0o000);
    lock("pcs.json", 0o000);
    if std::fs::File::open(dir.join("pcs.json")).is_ok() {
        eprintln!("run as an ordinary user to check this");
        return;
    }
    let e = engine_in(&dir, Arc::new(Heard::default()));
    let t = snap_trouble(&e);
    assert!(
        t.contains("isn't linking, your paired PCs don't show and it won't save changes"),
        "{t}"
    );
    // Its saved choices can't be read: linking stays off (share less).
    assert_eq!(e.snapshot()["homeOn"], json!(false));
    assert_eq!(e.snapshot()["awayOn"], json!(false));
    // The welcome page isn't shown as if everything were new.
    assert_eq!(e.snapshot()["firstRun"], json!(false));
    e.call("set", &[json!("style"), json!("console")]);
    e.skip(SAVE_AGAIN_US + 1);
    std::thread::sleep(Duration::from_millis(300));
    lock("settings.json", 0o600);
    lock("pcs.json", 0o600);
    assert_eq!(Settings::load(&dir.join("settings.json")).0.style, "ember");
    assert_eq!(load_pcs(&dir.join("pcs.json")).0, saved);
    // Fixed while open: what's in the files is read, not written over.
    e.skip(SAVE_AGAIN_US + 1);
    wait_for("the files to be read", 5, || snap_trouble(&e).is_empty());
    assert_eq!(e.snapshot()["style"], json!("ember"));
    assert_eq!(e.snapshot()["name"], json!("Media PC"));
    assert_eq!(load_pcs(&dir.join("pcs.json")).0, saved);
    assert_eq!(e.snapshot()["homeOn"], json!(true));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Windows: something else (a backup, a virus scanner) holds the list of
/// paired PCs while Lantern Link starts. It's read a moment later, and never
/// written over.
#[cfg(windows)]
#[test]
fn a_list_another_program_holds_is_read_later() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = folder("held");
    let a = [7u8; lantern_link::lock::KEY_LEN];
    let saved = vec![SavedPc::new(a, "Stream PC", "192.168.0.42:47801", false)];
    let s = Settings {
        first_run: false,
        ..Default::default()
    };
    write_private(&dir.join("settings.json"), &s.to_json()).unwrap();
    write_private(&dir.join("pcs.json"), &pcs_json(&saved)).unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.join("pcs.json"))
        .unwrap();
    let e = engine_in(&dir, Arc::new(Heard::default()));
    assert!(snap_trouble(&e).contains("your paired PCs don't show"));
    drop(held);
    e.skip(SAVE_AGAIN_US + 1);
    wait_for("the list to be read", 5, || snap_trouble(&e).is_empty());
    assert_eq!(e.snapshot()["peers"][0]["name"], "Stream PC");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Windows: an open output keeps the PC awake, so there's none while the
/// other PC is off.
#[test]
fn on_windows_no_output_is_open_while_the_other_pc_is_off() {
    for (plat, stays) in [("windows", false), ("linux", true)] {
        let b = pc(&format!("awake-{plat}-b"), "Stream PC");
        let dir = folder(&format!("awake-{plat}-a"));
        let heard = Arc::new(Heard::default());
        let e = engine_on(&dir, pretend_sound(heard.clone()), RouterLook::Off, 0, plat);
        e.call("rename", &[json!("Desk PC")]);
        e.call("set", &[json!("firstRun"), json!(false)]);
        let a = Pc { e, heard, dir };
        let (at_a, at_b) = (addr(&a), addr(&b));
        a.e.set_find_at(vec![at_b]);
        b.e.set_find_at(vec![at_a]);
        pair(&a, &b);
        wait_for("the output", 10, || a.e.with(|s| !s.outs.is_empty()));
        drop(b.e);
        wait_for("the other PC to be gone", 30, || {
            a.e.snapshot()["peers"][0]["online"] == json!(false)
        });
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(a.e.with(|s| !s.outs.is_empty()), stays, "{plat}");
    }
}

#[test]
fn a_failed_save_says_why() {
    let dir = folder("savewhy");
    // A folder where the settings file should be: it can't be saved.
    let e = engine_in(&dir, Arc::new(Heard::default()));
    std::fs::create_dir_all(dir.join("settings.json").join("x")).unwrap();
    e.call("set", &[json!("style"), json!("console")]);
    let t = snap_trouble(&e);
    // Windows calls writing over a folder "access denied".
    let why = if cfg!(windows) {
        "isn't allowed to save"
    } else {
        "couldn't save your changes"
    };
    assert!(t.contains(why), "{t}");
    assert!(!t.contains("free space") && !t.contains("full"), "{t}");
    // Windows people are pointed to their own folder, not Linux's.
    if cfg!(windows) {
        assert!(!t.contains(".config") && t.contains("AppData"), "{t}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_pc_that_plays_nothing_doesnt_get_this_pcs_microphone_opened() {
    let (a, b) = two("micnotplayed");
    pair(&a, &b);
    a.e.call("cancelPair", &[]);
    b.e.call("cancelPair", &[]);
    let id_a = snap(&b)["peers"][0]["id"].as_str().unwrap().to_string();
    let id_b = snap(&a)["peers"][0]["id"].as_str().unwrap().to_string();
    a.e.call("setSource", &[json!(id_b), json!("mic")]);
    a.e.call("setMic", &[json!(id_b), json!(0)]);
    wait_for("the microphone to open", 10, || {
        a.e.with(|s| !s.ins.is_empty())
    });
    // Stream PC turns Desk PC off: Desk PC's microphone closes.
    b.e.call("setMode", &[json!(id_a), json!("off")]);
    wait_for("the microphone to close", 10, || {
        a.e.with(|s| s.ins.is_empty())
    });
    b.e.call("setMode", &[json!(id_a), json!("both")]);
    wait_for("the microphone to open again", 10, || {
        a.e.with(|s| !s.ins.is_empty())
    });
}

#[test]
fn a_renewal_that_finds_another_pc_holding_the_way_in_leaves_it_alone() {
    let (e, router) = away_with("renewtaken", Default::default(), 47916);
    e.call("setAway", &[json!(true)]);
    wait_for("open", 10, || e.snapshot()["routerState"] == "open");
    // The router restarted and another PC in this home got the port first.
    {
        let mut s = router.state.lock().unwrap();
        s.mappings.clear();
        s.mappings.push((47916, "192.168.0.42".into(), 3600));
    }
    wait_for("taken", 10, || e.snapshot()["routerState"] == "taken");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(
        router.state.lock().unwrap().mappings,
        vec![(47916, "192.168.0.42".to_string(), 3600)]
    );
}

#[test]
fn turning_another_home_off_and_quitting_at_once_still_closes_the_way_in() {
    let (e, router) = away_with("awayoffquit", Default::default(), 47917);
    e.call("setAway", &[json!(true)]);
    wait_for("open", 10, || e.snapshot()["routerState"] == "open");
    e.call("setAway", &[json!(false)]);
    drop(e);
    assert!(router.state.lock().unwrap().mappings.is_empty());
}

#[test]
fn another_home_says_why_when_link_cant_start() {
    let router = lantern_link::upnp::fake::start(Default::default());
    let hold = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let bind = hold.local_addr().unwrap().to_string();
    let e = engine_at(
        &folder("awaynolink"),
        Arc::new(Heard::default()),
        RouterLook::At(router.ssdp),
        47918,
        &bind,
    );
    e.call("set", &[json!("firstRun"), json!(false)]);
    e.call("setAway", &[json!(true)]);
    wait_for("stopped", 10, || e.snapshot()["routerState"] == "stopped");
    assert!(snap_trouble(&e).contains("already using"));
}

/// With settings.json unreadable linking starts off, but once it's turned on
/// by hand the text doesn't say it isn't linking.
#[test]
#[cfg(unix)]
fn blocked_settings_text_after_linking_is_turned_on_by_hand() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("blocked-on");
    let s = Settings {
        name: "Media PC".into(),
        first_run: false,
        ..Default::default()
    };
    write_private(&dir.join("settings.json"), &s.to_json()).unwrap();
    std::fs::set_permissions(
        dir.join("settings.json"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    if std::fs::File::open(dir.join("settings.json")).is_ok() {
        eprintln!("run as an ordinary user to check this");
        return;
    }
    let e = engine_in(&dir, Arc::new(Heard::default()));
    assert!(snap_trouble(&e).contains("isn't linking"));
    e.call("setHome", &[json!(true)]);
    wait_for("Link to start", 5, || e.my_addr().is_some());
    let t = snap_trouble(&e);
    assert!(
        !t.contains("isn't linking") && t.contains("won't save changes"),
        "{t}"
    );
}

/// Only pcs.json is unreadable and Link can't start because its port is
/// taken: the port is named, not hidden behind the files.
#[test]
#[cfg(unix)]
fn blocked_pcs_doesnt_hide_why_link_cant_start() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("blocked-pcs");
    let s = Settings {
        name: "Media PC".into(),
        first_run: false,
        away_on: true,
        ..Default::default()
    };
    write_private(&dir.join("settings.json"), &s.to_json()).unwrap();
    write_private(&dir.join("pcs.json"), &pcs_json(&[])).unwrap();
    std::fs::set_permissions(dir.join("pcs.json"), std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(dir.join("pcs.json")).is_ok() {
        eprintln!("run as an ordinary user to check this");
        return;
    }
    let hold = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let bind = hold.local_addr().unwrap().to_string();
    let router = lantern_link::upnp::fake::start(Default::default());
    let e = engine_at(
        &dir,
        Arc::new(Heard::default()),
        RouterLook::At(router.ssdp),
        47920,
        &bind,
    );
    wait_for("stopped", 10, || e.snapshot()["routerState"] == "stopped");
    let t = snap_trouble(&e);
    assert!(
        t.contains("already using") && t.contains("paired PCs don't show"),
        "{t}"
    );
    let c = e.call("connectTo", &[json!("198.51.100.7"), json!(true)]);
    assert!(c.as_str().unwrap().contains("already using"), "{c}");
}

/// An administrator can open any file, so the tests above can't block
/// anything when run as one: run them again as an ordinary user.
#[test]
#[cfg(unix)]
fn blocked_file_tests_also_run_as_an_ordinary_user() {
    let uid = std::process::Command::new("id").arg("-u").output();
    let root = uid.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "0");
    let setpriv = std::path::Path::new("/usr/bin/setpriv");
    if !root || !setpriv.exists() {
        return;
    }
    let dir = std::path::PathBuf::from(format!("/tmp/lantern-link-as-user-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    let exe = dir.join("t");
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = std::process::Command::new(setpriv)
        .args([
            "--reuid=nobody",
            "--regid=nogroup",
            "--clear-groups",
            "env",
            "-i",
        ])
        .arg(format!("HOME={}", dir.display()))
        .arg(format!("TMPDIR={}", dir.display()))
        .arg("PATH=/usr/bin:/bin")
        .arg(&exe)
        .args([
            "may_not_open",
            "blocked_settings",
            "blocked_pcs",
            "blocked_folder",
        ])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("4 passed"), "{text}");
    assert!(!text.contains("ordinary user to check"), "{text}");
}

/// A quick off/on of "another home", then another PC in this home takes the
/// way in: turning the switch off later leaves the other PC's way in alone.
#[test]
fn a_way_in_another_pc_took_survives_a_quick_flip_and_off() {
    let (e, router) = away_with("flip-taken", Default::default(), 47921);
    e.call("setAway", &[json!(true)]);
    wait_for("open", 10, || e.snapshot()["routerState"] == "open");
    e.call("setAway", &[json!(false)]);
    e.call("setAway", &[json!(true)]);
    wait_for("open again", 10, || e.snapshot()["routerState"] == "open");
    std::thread::sleep(Duration::from_millis(500));
    {
        let mut s = router.state.lock().unwrap();
        s.mappings.clear();
        s.mappings.push((47921, "192.168.0.42".into(), 3600));
    }
    wait_for("taken", 10, || e.snapshot()["routerState"] == "taken");
    e.call("setAway", &[json!(false)]);
    drop(e);
    let m = router.state.lock().unwrap().mappings.clone();
    assert_eq!(m, vec![(47921, "192.168.0.42".to_string(), 3600)]);
}

/// Windows' pretend devices: one output besides the default, one app
/// playing sound.
fn windows_sound(heard: Arc<Heard>) -> SoundSystem {
    let mut s = pretend_sound(heard);
    s.list = Box::new(|| {
        Some(Devices {
            handles_sound: true,
            outputs: vec![Device {
                name: "{out-1}".into(),
                label: "Headphones".into(),
            }],
            apps: vec![Device {
                name: APP.into(),
                label: "Spotify".into(),
            }],
            ..Default::default()
        })
    });
    s
}

#[test]
fn on_windows_sound_plays_on_the_output_picked_and_one_app_can_be_sent() {
    let a = {
        let dir = folder("win-a");
        let heard = Arc::new(Heard::default());
        let e = engine_on(
            &dir,
            windows_sound(heard.clone()),
            RouterLook::Off,
            0,
            "windows",
        );
        assert_eq!(e.call("rename", &[json!("Desk PC")]), json!("Desk PC"));
        assert_eq!(
            e.call("set", &[json!("firstRun"), json!(false)]),
            json!(true)
        );
        Pc { e, heard, dir }
    };
    let b = pc("win-b", "Stream PC");
    let (aa, ba) = (addr(&a), addr(&b));
    a.e.set_find_at(vec![ba]);
    b.e.set_find_at(vec![aa]);
    pair(&a, &b);
    let id = snap(&a)["peers"][0]["id"].as_str().unwrap().to_string();
    // Received sound plays on Windows' default output at first.
    wait_for("sound to play on Windows", 15, || {
        a.heard.played.load(Ordering::Relaxed) > 48_000
    });
    let opened = |name: &str| {
        a.heard
            .opened_out
            .lock()
            .unwrap()
            .iter()
            .any(|(n, l)| n == name && l == "Lantern Link: from Stream PC")
    };
    assert!(opened(""), "the default output first");
    wait_for("the device list", 10, || {
        snap(&a)["outputs"].as_array().unwrap().len() == 2
    });
    let s = snap(&a);
    assert_eq!(s["outputs"], json!(["Default speakers", "Headphones"]));
    assert_eq!(s["apps"], json!([APP]));
    assert_eq!(s["peers"][0]["output"], 0);
    // Picking an output opens it there.
    assert_eq!(a.e.call("setOutput", &[json!(id), json!(1)]), json!(true));
    assert_eq!(snap(&a)["peers"][0]["output"], 1);
    wait_for("the picked output to open", 10, || opened("{out-1}"));
    // What isn't there, or isn't what the window showed, changes nothing:
    // what plays goes on.
    let times = || a.heard.opened_out.lock().unwrap().len();
    let before = times();
    let shown = |i: usize, name: &str| a.e.call("setOutput", &[json!(id), json!(i), json!(name)]);
    assert_eq!(a.e.call("setOutput", &[json!(id), json!(5)]), json!(false));
    assert_eq!(shown(1, "Headphones"), json!(false));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(times(), before);
    assert_eq!(shown(1, "{out-1}"), json!(true));
    wait_for("it to open again", 10, || times() > before);
    // One app: nothing is sent until an app is picked.
    assert_eq!(
        a.e.call("setSource", &[json!(id), json!("apps")]),
        json!(true)
    );
    std::thread::sleep(Duration::from_millis(600));
    let app_opened = || {
        a.heard
            .opened_in
            .lock()
            .unwrap()
            .iter()
            .any(|k| matches!(k, InKind::App(_)))
    };
    assert!(!app_opened(), "no app is opened before one is picked");
    assert_eq!(a.e.call("setApp", &[json!(id), json!(APP)]), json!(true));
    wait_for("the app to open", 10, || {
        a.heard
            .opened_in
            .lock()
            .unwrap()
            .contains(&InKind::App(APP.into()))
    });
    assert_eq!(snap(&a)["peers"][0]["app"], APP);
    assert_eq!(snap(&a)["peers"][0]["appThere"], true);
    // Only a file name, as the first version kept it: not sent, and said.
    assert_eq!(
        a.e.call("setApp", &[json!(id), json!("Spotify.exe")]),
        json!(false)
    );
    a.e.with(|s| s.saved[0].app = "Spotify.exe".into());
    wait_for("the app to close", 10, || {
        a.e.with(|s| !s.ins.keys().any(|k| matches!(k, InKind::App(_))))
    });
    let note = snap(&a)["peers"][0]["sendNote"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(note.starts_with("Pick the app again"), "{note}");
    // Known by its path, while another with its name plays.
    let other = r"D:\Other\Spotify.exe";
    assert_eq!(a.e.call("setApp", &[json!(id), json!(other)]), json!(true));
    assert_eq!(snap(&a)["peers"][0]["appThere"], false);
    let note = snap(&a)["peers"][0]["sendNote"].to_string();
    assert!(note.contains("isn't the one that was picked"), "{note}");
    a.e.call("setApp", &[json!(id), json!(APP)]);
    assert_eq!(
        a.e.call("setSource", &[json!(id), json!("lantern")]),
        json!(false)
    );
    assert_eq!(a.e.call("setApp", &[json!(id), json!("")]), json!(false));
    // Both are kept.
    let saved = std::fs::read_to_string(a.dir.join("pcs.json")).unwrap();
    assert!(saved.contains("Spotify.exe") && saved.contains("{out-1}"));
    // Linux has neither.
    let bid = snap(&b)["peers"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        b.e.call("setApp", &[json!(bid), json!("x.exe")]),
        json!(false)
    );
    assert_eq!(b.e.call("setOutput", &[json!(bid), json!(0)]), json!(false));
}

/// The app the Windows tests pick.
const APP: &str = r"C:\Users\someone\AppData\Roaming\Spotify\Spotify.exe";

/// The .config folder belongs to the administrator, so the lantern-link
/// folder can't be made: that's said plainly, and the report lists it.
#[cfg(unix)]
#[test]
fn blocked_folder_is_explained() {
    use std::os::unix::fs::PermissionsExt;
    let parent = folder("blockedfolder");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o555)).unwrap();
    let dir = parent.join("lantern-link");
    if std::fs::create_dir(&dir).is_ok() {
        eprintln!("run as an ordinary user to check this");
        let _ = std::fs::remove_dir_all(&parent);
        return;
    }
    let e = engine_in(&dir, Arc::new(Heard::default()));
    let t = snap_trouble(&e);
    assert!(
        t.contains("isn't allowed to make its settings folder"),
        "{t}"
    );
    assert!(t.contains("with sudo"), "{t}");
    let r = e.call("reportText", &[]);
    let r = r.as_str().unwrap();
    assert!(
        r.contains("Not allowed to read or save: the settings folder"),
        "{r}"
    );
    assert!(r.contains("Settings: couldn't be read"), "{r}");
    drop(e);
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _ = std::fs::remove_dir_all(&parent);
}

/// Link can't start and the changes can't be saved: both are said.
#[test]
fn a_failed_save_shows_beside_another_problem() {
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let dir = folder("save-and-trouble");
    let key = dir.join("link-key");
    let e = Engine::start(Options {
        video: crate::video::pretend(),
        bind: taken.local_addr().unwrap().to_string(),
        find_at: Vec::new(),
        dir: Some(dir.clone()),
        make_lock: Box::new(move || {
            lantern_lock::key_file::load_or_make(&key)
                .map(|l| Box::new(l) as Box<dyn Lock>)
                .map_err(|e| e.to_string())
        }),
        sound: pretend_sound(Arc::new(Heard::default())),
        router: RouterLook::Off,
        router_port: 0,
        plat: "linux",
    });
    e.call("set", &[json!("firstRun"), json!(false)]);
    wait_for("the trouble to be shown", 5, || {
        snap_trouble(&e).contains("already using")
    });
    std::fs::remove_file(dir.join("settings.json")).ok();
    std::fs::create_dir_all(dir.join("settings.json").join("x")).unwrap();
    e.call("set", &[json!("style"), json!("console")]);
    let t = snap_trouble(&e);
    assert!(t.contains("already using"), "{t}");
    // (Windows calls it not allowed rather than failed.)
    assert!(t.contains("lost when it closes"), "{t}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Paired again under a new name: received sound gets a device with the
/// new name.
#[test]
fn a_pc_paired_again_under_a_new_name_gets_its_device_renamed() {
    let (a, b) = two("repair-rename");
    pair(&a, &b);
    wait_for("sound", 15, || {
        a.heard.played.load(Ordering::Relaxed) > 48_000
    });
    let opened = |p: &Pc| {
        p.heard
            .opened_out
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, l)| l == "Lantern Link: from Stream PC")
            .count()
    };
    let before = opened(&a);
    assert!(before >= 1);
    // As if Stream PC had been saved here as Media PC and was now paired
    // again (from this side) under its real name.
    a.e.with(|s| {
        let id = s.saved[0].id();
        s.saved[0].name = "Media PC".into();
        s.pair.step = Step::Showing(id);
        s.on_event(LinkEvent::Paired(id));
    });
    assert_eq!(snap(&a)["peers"][0]["name"], "Stream PC");
    wait_for("the device to be opened again", 10, || opened(&a) > before);
}

/// The delay shows only while sound moves, "theyPlay" says whether the
/// other PC plays this PC's sound, and the report lists each PC without
/// its name.
#[test]
fn the_delay_shows_only_while_sound_moves() {
    let (a, b) = two("flowing");
    pair(&a, &b);
    wait_for("sound both ways", 15, || {
        a.heard.played.load(Ordering::Relaxed) > 48_000
            && b.heard.played.load(Ordering::Relaxed) > 48_000
    });
    wait_for("flowing with a delay", 10, || {
        let p = &snap(&a)["peers"][0];
        p["flowing"] == true && p["theyPlay"] == true && p["delayMs"].as_i64().unwrap_or(0) > 0
    });
    let r = a.e.call("reportText", &[]);
    assert!(
        r.as_str()
            .unwrap()
            .contains("PC 1: both ways, sends everything you hear, at home, connected"),
        "{r}"
    );
    let id_a = snap(&b)["peers"][0]["id"].as_str().unwrap().to_string();
    // Stream PC only sends now: Desk PC is told it isn't played there, and
    // sound still comes in.
    b.e.call("setMode", &[json!(id_a), json!("send")]);
    wait_for("not played there", 10, || {
        snap(&a)["peers"][0]["theyPlay"] == false
    });
    assert_eq!(snap(&a)["peers"][0]["flowing"], true);
    // Stream PC pauses Desk PC: nothing moves, so no delay is shown.
    b.e.call("setPaused", &[json!(id_a), json!(true)]);
    wait_for("nothing moving", 10, || {
        let p = &snap(&a)["peers"][0];
        p["flowing"] == false && p["delayMs"] == 0
    });
    assert_eq!(snap(&a)["peers"][0]["online"], true);
    let r = b.e.call("reportText", &[]);
    assert!(
        r.as_str()
            .unwrap()
            .contains("PC 1: sends to it, sends everything you hear, at home, paused, connected"),
        "{r}"
    );
}

#[test]
fn a_typed_internet_address_doesnt_pair_with_another_pc_in_that_home() {
    // Two PCs in one home share an internet address. Stream PC was already
    // talking to this one; the address typed is Desk PC's.
    let id = |n: u8| LinkId([n; 16]);
    let typed: SocketAddr = "203.0.113.24:47801".parse().unwrap();
    let stream_pc: SocketAddr = "203.0.113.24:47802".parse().unwrap();
    let before = [id(2)];
    let heard = [(id(2), stream_pc)];
    for waited in [0, 5_000_000, 19_000_000] {
        assert_eq!(
            answer_from(&heard, typed, true, waited, &before),
            None,
            "a PC known before is never taken for the one typed"
        );
    }
    // Desk PC answers from the address typed: it's the one.
    let both = [(id(2), stream_pc), (id(1), typed)];
    assert_eq!(answer_from(&both, typed, true, 0, &before), Some(1));
    // Desk PC's router changed the port: after a moment that will do, as
    // it showed up only since the reaching started.
    let moved: SocketAddr = "203.0.113.24:50123".parse().unwrap();
    let late = [(id(2), stream_pc), (id(1), moved)];
    assert_eq!(
        answer_from(&late, typed, true, 0, &before),
        None,
        "not at once"
    );
    assert_eq!(answer_from(&late, typed, true, 2_000_000, &before), Some(1));
    // At home the port must match: two copies can share one PC.
    assert_eq!(answer_from(&late, typed, false, 5_000_000, &before), None);
    // Another internet address never counts.
    let other = [(id(3), "198.51.100.7:47801".parse().unwrap())];
    assert_eq!(answer_from(&other, typed, true, 5_000_000, &[]), None);
}

// ---- Video ---------------------------------------------------------------

/// Two paired PCs, both on, with what can be shown already listed on `a`.
/// Gives what each calls the other.
pub(super) fn two_with_video(tag: &str) -> (Pc, Pc, String, String) {
    let (a, b) = two(tag);
    pair(&a, &b);
    wait_for("both to be online and able to show video", 10, || {
        snap(&a)["peers"][0]["video"]["can"] == true && snap(&b)["peers"][0]["video"]["can"] == true
    });
    let id = |p: &Pc| snap(p)["peers"][0]["id"].as_str().unwrap().to_string();
    let (to_b, to_a) = (id(&a), id(&b));
    wait_for("the list of screens", 5, || {
        a.e.call("videoThings", &[])["ready"] == true
    });
    (a, b, to_b, to_a)
}

fn report(p: &Pc) -> String {
    p.e.call("reportText", &[]).as_str().unwrap().to_string()
}

fn video(p: &Pc) -> Value {
    snap(p)["peers"][0]["video"].clone()
}

pub(super) fn start(p: &Pc, id: &str, what: &str, thing: &str) -> Value {
    p.e.call("videoStart", &[json!(id), json!(what), json!(thing)])
}

/// Wait until `p` gets new pictures from `id`; gives the size.
fn pictures(p: &Pc, id: &str, many: u64) -> (usize, usize) {
    let (w, mut n, mut size, mut got) = (p.e.watched(), 0, (0, 0), 0);
    wait_for("pictures to arrive", 20, || {
        if let Some(s) = picture(&w, id, n) {
            (n, size) = (s.n, (s.w, s.h));
            assert_eq!(s.pixels.len(), s.w * s.h * 4);
            got += 1;
        }
        got >= many
    });
    size
}

#[test]
fn video_is_shown_only_when_both_people_choose_it() {
    let (a, b, to_b, to_a) = two_with_video("video");
    // Nothing is offered or sent until someone presses Show.
    assert_eq!(video(&a)["out"], "");
    assert_eq!(video(&b)["offered"], "");
    assert_eq!(
        b.e.call("videoWatch", &[json!(to_a), json!(true)]),
        json!(false),
        "there's nothing to watch yet"
    );
    a.e.call(
        "videoQuality",
        &[json!(to_b), json!(720), json!(30), json!(false)],
    );
    assert_eq!(start(&a, &to_b, "camera", "c1"), "");
    wait_for("the offer", 5, || video(&b)["offered"] == "camera");
    assert_eq!(video(&a)["what"], "camera");
    // Shown there, but nobody pressed Watch: no picture leaves this PC.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(video(&a)["out"], "waiting");
    let id = |s: &str| LinkId(unhex::<16>(s).unwrap());
    let sent = |p: &Pc, to: &str| {
        p.e.with(|s| s.link.as_ref().unwrap().video_stats(id(to)).0.frames)
    };
    assert_eq!(sent(&a, &to_b), 0, "nothing is sent before Watch");
    assert_eq!(
        b.e.call("videoWatch", &[json!(to_a), json!(true)]),
        json!(true)
    );
    assert_eq!(pictures(&b, &to_a, 20), (640, 480));
    wait_for("the sender to see it's watched", 5, || {
        video(&a)["out"] == "on" && video(&a)["w"] == 640
    });
    // The report tells the kind and counts, never what the thing is called.
    let r = report(&a);
    assert!(r.contains("Shows it a camera: 640 x 480"), "{r}");
    assert!(!r.contains("Pretend"), "{r}");
    assert!(report(&b).contains("Watches its video"));
    // Not watched any more: sending stops, the offer stays.
    b.e.call("videoWatch", &[json!(to_a), json!(false)]);
    wait_for("waiting again", 5, || video(&a)["out"] == "waiting");
    assert!(picture(&b.e.watched(), &to_a, 0).is_none());
    let n = sent(&a, &to_b);
    std::thread::sleep(Duration::from_millis(300));
    assert!(sent(&a, &to_b) <= n + 1, "nothing more is sent");
    // Watched again, then the sender stops: the watching ends by itself,
    // and starting again later doesn't bring it back unasked.
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    pictures(&b, &to_a, 5);
    assert_eq!(a.e.call("videoStop", &[json!(to_b)]), json!(true));
    assert_eq!(video(&a)["out"], "");
    wait_for("watching to end", 6, || {
        video(&b)["offered"] == "" && video(&b)["watching"] == false
    });
    assert_eq!(start(&a, &to_b, "screen", "s1"), "");
    wait_for("the new offer", 5, || video(&b)["offered"] == "screen");
    assert_eq!(video(&b)["watching"], false);
}

/// A graphics card that can't do what it's asked, or that takes the app
/// down while it's tried (which leaves the file behind).
struct BadCard;

impl lantern_video::card::Card for BadCard {
    fn packer(
        &self,
        _: usize,
        _: usize,
        _: u32,
        _: u32,
        _: bool,
    ) -> Result<Box<dyn lantern_video::Packer>, String> {
        Err("this card can't pack AV1".into())
    }
}

#[test]
fn a_graphics_card_that_cannot_help_leaves_video_working() {
    let (a, b, to_b, to_a) = two_with_video("videocard");
    assert_eq!(snap(&a)["videoCardThere"], false);
    let restart = |a: Pc| {
        let Pc { e, heard, dir } = a;
        drop(e);
        let key = dir.join("link-key");
        let e = Engine::start(Options {
            bind: "127.0.0.1:0".into(),
            find_at: Vec::new(),
            dir: Some(dir.clone()),
            make_lock: Box::new(move || {
                lantern_lock::key_file::load_or_make(&key)
                    .map(|l| Box::new(l) as Box<dyn Lock>)
                    .map_err(|e| e.to_string())
            }),
            sound: pretend_sound(heard.clone()),
            video: VideoSystem {
                card: Some(Box::new(BadCard)),
                ..crate::video::pretend()
            },
            router: RouterLook::Off,
            router_port: 0,
            plat: "linux",
        });
        Pc { e, heard, dir }
    };
    let a = restart(a);
    wait_for("the card to be seen", 5, || {
        snap(&a)["videoCardThere"] == true
    });
    // (Off until someone turns it on.)
    assert_eq!(snap(&a)["videoCard"], false);
    assert_eq!(a.e.call("set", &[json!("videoCard"), json!(true)]), json!(true));
    assert_eq!(snap(&a)["videoCard"], true);
    assert_eq!(snap(&a)["videoCardNote"], "");
    wait_for("both to be online again", 15, || {
        video(&a)["can"] == true && video(&b)["can"] == true
    });
    wait_for("the list of screens", 5, || {
        a.e.call("videoThings", &[])["ready"] == true
    });
    assert_eq!(start(&a, &to_b, "camera", "c1"), "");
    wait_for("the offer", 5, || video(&b)["offered"] == "camera");
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    pictures(&b, &to_a, 10);
    assert_eq!(video(&a)["card"], false);
    let r = report(&a);
    assert!(r.contains("Graphics card for video: on"), "{r}");
    assert!(r.contains("this card can't pack AV1"), "{r}");
    let file = a.dir.join("trying-graphics-card");
    assert!(!file.exists(), "nothing is left behind");
    // The app went down in the middle of trying it.
    std::fs::write(&file, "").unwrap();
    let a = restart(a);
    assert_eq!(snap(&a)["videoCard"], false);
    let note = snap(&a)["videoCardNote"].to_string();
    assert!(note.contains("closed by itself"), "{note}");
    // It stays off after that, and the person can turn it on again.
    let a = restart(a);
    assert_eq!(snap(&a)["videoCard"], false);
    assert_eq!(
        a.e.call("set", &[json!("videoCard"), json!(true)]),
        json!(true)
    );
    assert_eq!(snap(&a)["videoCard"], true);
    assert_eq!(snap(&a)["videoCardNote"], "");
}

#[test]
fn only_what_watch_was_pressed_for_is_watched_and_nothing_is_read_without_link() {
    let (a, b, to_b, to_a) = two_with_video("videoother");
    assert_eq!(start(&a, &to_b, "screen", "s1"), "");
    wait_for("the offer", 8, || video(&b)["offered"] == "screen");
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    pictures(&b, &to_a, 3);
    // Another thing: it's offered, but not watched until someone presses.
    assert_eq!(start(&a, &to_b, "camera", "c1"), "");
    wait_for("the other offer", 8, || video(&b)["offered"] == "camera");
    wait_for("watching to stop", 5, || video(&b)["watching"] == false);
    wait_for("nobody to watch", 5, || video(&a)["out"] == "waiting");
    let read = || a.e.with(|s| s.video.reads());
    assert!(!read());
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    pictures(&b, &to_a, 3);
    assert!(read());
    // Link itself stops and can't come back for a while.
    a.e.with(|s| {
        s.stop_link();
        s.link_retry = u64::MAX;
    });
    wait_for("nothing to be read", 2, || !read());
    assert_ne!(video(&a)["out"], "", "still offered for when it's back");
}

#[test]
fn video_stays_off_after_a_long_break() {
    let (a, b, to_b, to_a) = two_with_video("videobreak");
    let begin = || {
        assert_eq!(start(&a, &to_b, "camera", "c1"), "");
        wait_for("the offer", 8, || video(&b)["offered"] == "camera");
        b.e.call("videoWatch", &[json!(to_a), json!(true)]);
        pictures(&b, &to_a, 3);
    };
    let note = |p: &Pc| video(p)["note"].as_str().unwrap().to_string();
    // The PC that shows slept: both sides stop until someone presses again.
    begin();
    a.e.with(|s| s.video.slept -= 30_000_000);
    wait_for("showing to stop", 5, || video(&a)["out"] == "");
    assert!(note(&a).contains("slept"), "{}", note(&a));
    wait_for("watching to stop", 8, || video(&b)["watching"] == false);
    // The PC that watches slept.
    begin();
    b.e.with(|s| s.video.slept -= 3_600_000_000);
    wait_for("watching to stop", 5, || video(&b)["watching"] == false);
    assert!(note(&b).contains("slept"), "{}", note(&b));
    wait_for("nothing to go out", 5, || video(&a)["out"] == "waiting");
    // Watching again takes the note away.
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    assert_eq!(note(&b), "");
    b.e.call("videoWatch", &[json!(to_a), json!(false)]);
    // The other PC goes away. A short break changes nothing, a long one
    // ends it.
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    pictures(&b, &to_a, 3);
    // (Gone without a word, as in a break of the network.)
    b.e.with(|s| {
        s.stop_link();
        s.link_retry = u64::MAX;
    });
    wait_for("it to be gone", 30, || {
        snap(&a)["peers"][0]["online"] == false
    });
    assert_ne!(video(&a)["out"], "");
    a.e.with(|s| s.video.look_back(130_000_000));
    wait_for("showing to stop", 5, || video(&a)["out"] == "");
    assert!(note(&a).contains("was away"), "{}", note(&a));
}

#[test]
fn video_both_ways_beside_the_sound() {
    let (a, b, to_b, to_a) = two_with_video("videoboth");
    wait_for("the other list", 5, || {
        b.e.call("videoThings", &[])["ready"] == true
    });
    for (p, id) in [(&a, &to_b), (&b, &to_a)] {
        p.e.call(
            "videoQuality",
            &[json!(id), json!(720), json!(30), json!(false)],
        );
        assert_eq!(start(p, id, "window", "w1"), "");
    }
    for (p, id) in [(&a, &to_b), (&b, &to_a)] {
        wait_for("the offer", 5, || video(p)["offered"] == "window");
        assert_eq!(
            p.e.call("videoWatch", &[json!(id), json!(true)]),
            json!(true)
        );
    }
    // On a busy test machine the picture may already have been made smaller,
    // but never another shape.
    for (p, id) in [(&a, &to_b), (&b, &to_a)] {
        let (w, h) = pictures(p, id, 15);
        assert!(
            w <= 1000 && h <= 700 && (w * 7).abs_diff(h * 10) <= 40,
            "{w} x {h}"
        );
    }
    // The sound carries on beside it.
    let before = b.heard.played.load(Ordering::Relaxed);
    wait_for("sound to keep coming", 5, || {
        b.heard.played.load(Ordering::Relaxed) > before + 48_000
    });
}

#[test]
fn pausing_removing_and_switching_off_stop_video_and_nothing_brings_it_back() {
    let (a, b, to_b, to_a) = two_with_video("videostop");
    a.e.call(
        "videoQuality",
        &[json!(to_b), json!(720), json!(30), json!(true)],
    );
    let show = || {
        assert_eq!(start(&a, &to_b, "camera", "c1"), "");
        wait_for("the offer", 8, || video(&b)["offered"] == "camera");
        b.e.call("videoWatch", &[json!(to_a), json!(true)]);
        pictures(&b, &to_a, 3);
    };
    show();
    // Paused by the sender: stopped for good, not only while paused.
    a.e.call("setPaused", &[json!(to_b), json!(true)]);
    wait_for("the stop", 5, || video(&a)["out"] == "");
    wait_for("the other PC to notice", 6, || video(&b)["offered"] == "");
    assert!(
        start(&a, &to_b, "camera", "c1")
            .as_str()
            .unwrap()
            .contains("is paused")
    );
    a.e.call("setPaused", &[json!(to_b), json!(false)]);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(video(&a)["out"], "", "Resume doesn't start it again");
    show();
    // Paused by the watcher: it stops watching, so nothing is sent.
    b.e.call("setPaused", &[json!(to_a), json!(true)]);
    wait_for("watching to stop", 5, || video(&b)["watching"] == false);
    wait_for("sending to stop", 6, || video(&a)["out"] != "on");
    b.e.call("setPaused", &[json!(to_a), json!(false)]);
    a.e.call("videoStop", &[json!(to_b)]);
    show();
    // Linking at home switched off.
    a.e.call("setHome", &[json!(false)]);
    wait_for("the stop", 5, || video(&a)["out"] == "");
    a.e.call("setHome", &[json!(true)]);
    wait_for("both to be back", 15, || video(&a)["can"] == true);
    assert_eq!(video(&a)["out"], "");
    wait_for("the other PC to notice", 6, || video(&b)["offered"] == "");
    show();
    // Removed: gone at once, on both.
    a.e.call("remove", &[json!(to_b)]);
    a.e.with(|s| assert!(!s.video.live()));
    wait_for("the other PC to stop watching", 6, || {
        b.e.with(|s| !s.video.live())
    });
    assert_ne!(start(&a, &to_b, "camera", "c1"), "");
}

#[test]
fn a_restart_shows_nothing_but_keeps_the_quality() {
    let (a, _b, to_b, _) = two_with_video("videorestart");
    a.e.call(
        "videoQuality",
        &[json!(to_b), json!(1440), json!(60), json!(true)],
    );
    // Only choices the window offers are taken.
    assert_eq!(
        a.e.call(
            "videoQuality",
            &[json!(to_b), json!(99999), json!(60), json!(true)]
        ),
        json!(false)
    );
    assert_eq!(start(&a, &to_b, "screen", "s1"), "");
    let Pc { e, heard, dir } = a;
    drop(e);
    let e = engine_in(&dir, heard);
    let v = e.snapshot()["peers"][0]["video"].clone();
    assert_eq!(
        (
            v["out"].as_str(),
            v["rows"].as_u64(),
            v["rate"].as_u64(),
            v["sharp"].as_bool()
        ),
        (Some(""), Some(1440), Some(60), Some(true))
    );
    let saved = std::fs::read_to_string(dir.join("pcs.json")).unwrap();
    assert!(!saved.contains("Pretend"), "what was shown isn't saved");
}

#[test]
fn a_screen_that_goes_away_says_why_and_asks_for_a_new_pick() {
    let (a, b, to_b, _) = two_with_video("videogone");
    assert!(
        start(&a, &to_b, "screen", "unplugged")
            .as_str()
            .unwrap()
            .contains("isn't there any more")
    );
    assert!(
        start(&a, &to_b, "microfilm", "s1")
            .as_str()
            .unwrap()
            .contains("Pick a screen")
    );
    // One that opens badly.
    a.e.with(|s| {
        s.video
            .fail_next("That camera is being used by another app.")
    });
    assert_eq!(start(&a, &to_b, "camera", "c1"), "");
    wait_for("the reason", 5, || {
        video(&a)["note"] == "That camera is being used by another app."
    });
    assert_eq!(video(&a)["out"], "");
    assert_eq!(video(&b)["offered"], "");
    // The reason goes when something is started again or it's put away.
    a.e.call("videoStop", &[json!(to_b)]);
    assert_eq!(video(&a)["note"], "");
}

#[test]
fn a_watched_pc_that_drops_out_comes_back_by_itself() {
    let (a, b, to_b, to_a) = two_with_video("videodrop");
    a.e.call(
        "videoQuality",
        &[json!(to_b), json!(720), json!(30), json!(false)],
    );
    start(&a, &to_b, "camera", "c1");
    wait_for("the offer", 5, || video(&b)["offered"] == "camera");
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    pictures(&b, &to_a, 3);
    // The watching PC stands still for a while (asleep, or its network
    // hangs): the other one notices, and both carry on after.
    b.e.with(|_| {
        wait_for("the PC to be missed", 20, || {
            snap(&a)["peers"][0]["online"] == false
        })
    });
    let n = picture(&b.e.watched(), &to_a, 0).map_or(0, |p| p.n);
    wait_for("both to be back", 30, || {
        snap(&a)["peers"][0]["online"] == true
    });
    let w = b.e.watched();
    wait_for("new pictures", 20, || {
        picture(&w, &to_a, 0).is_some_and(|p| p.n > n + 5)
    });
}

#[test]
fn switching_to_another_person_stops_what_is_shown() {
    let (a, b, to_b, to_a) = two_with_video("videoswitch");
    start(&a, &to_b, "camera", "c1");
    wait_for("the offer", 10, || video(&b)["offered"] == "camera");
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    pictures(&b, &to_a, 2);
    a.e.with(|s| s.video.ask_front = || false);
    wait_for("it to stop", 5, || video(&a)["out"] == "");
    assert!(
        video(&a)["note"]
            .as_str()
            .unwrap()
            .contains("another person")
    );
    wait_for("the offer to go", 5, || video(&b)["offered"] == "");
}

/// Quitting, or switching linking off, ends the watching at once: no frozen
/// picture that never comes back.
#[test]
fn a_pc_that_quits_or_is_switched_off_says_so() {
    let (a, b, to_b, to_a) = two_with_video("videobye");
    let watch = |a: &Pc| {
        start(a, &to_b, "camera", "c1");
        wait_for("the offer", 10, || video(&b)["offered"] == "camera");
        b.e.call("videoWatch", &[json!(to_a), json!(true)]);
        pictures(&b, &to_a, 2);
    };
    let ends = || {
        wait_for("the watching to end", 3, || {
            b.e.watched().lock().unwrap().is_empty()
        });
        // It wasn't noticed by silence: that takes far longer.
        assert_eq!(snap(&b)["peers"][0]["offThere"], true);
    };
    watch(&a);
    a.e.call("setHome", &[json!(false)]);
    ends();
    a.e.call("setHome", &[json!(true)]);
    wait_for("both to be back", 20, || {
        video(&a)["can"] == true && video(&b)["can"] == true
    });
    watch(&a);
    drop(a);
    ends();
}

/// "Off" for a PC ends the video with it both ways, at once, and nothing
/// starts again when the PC is switched back on.
#[test]
fn off_ends_the_video_too() {
    let (a, b, to_b, to_a) = two_with_video("videooff");
    start(&a, &to_b, "camera", "c1");
    wait_for("the offer", 10, || video(&b)["offered"] == "camera");
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    pictures(&b, &to_a, 2);
    let mode = snap(&a)["peers"][0]["mode"].clone();
    assert_eq!(a.e.call("setMode", &[json!(to_b), json!("off")]), true);
    wait_for("the showing to end", 3, || video(&a)["out"] == "");
    wait_for("the watching to end", 3, || video(&b)["watching"] == false);
    assert_eq!(a.e.call("setMode", &[json!(to_b), mode]), true);
    wait_for("both to be back", 20, || {
        video(&a)["can"] == true && video(&b)["can"] == true
    });
    assert_eq!(video(&a)["out"], "");
    assert_eq!(video(&b)["watching"], false);
}

/// The PC that watches is switched off or closed: the showing ends too, and
/// the camera isn't offered again when it's back.
#[test]
fn off_where_its_watched_ends_the_showing() {
    let (a, b, to_b, to_a) = two_with_video("videooffthere");
    start(&a, &to_b, "camera", "c1");
    wait_for("the offer", 10, || video(&b)["offered"] == "camera");
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    pictures(&b, &to_a, 2);
    let mode = snap(&b)["peers"][0]["mode"].clone();
    assert_eq!(b.e.call("setMode", &[json!(to_a), json!("off")]), true);
    wait_for("the showing to end", 3, || video(&a)["out"] == "");
    assert_ne!(video(&a)["note"], "");
    assert_eq!(b.e.call("setMode", &[json!(to_a), mode]), true);
    wait_for("both to be back", 20, || {
        video(&a)["can"] == true && video(&b)["can"] == true
    });
    assert_eq!(video(&b)["offered"], "");
}

/// A new name starts Link again, which isn't a goodbye: the video goes on,
/// whichever PC was renamed.
#[test]
fn a_new_name_doesnt_end_the_video() {
    let (a, b, to_b, to_a) = two_with_video("videorename");
    start(&a, &to_b, "camera", "c1");
    wait_for("the offer", 10, || video(&b)["offered"] == "camera");
    b.e.call("videoWatch", &[json!(to_a), json!(true)]);
    pictures(&b, &to_a, 2);
    for (pc, other, name) in [(&a, &b, "Attic PC"), (&b, &a, "Cellar PC")] {
        assert_eq!(pc.e.call("rename", &[json!(name)]), name);
        wait_for("the new name to arrive", 20, || {
            snap(other)["peers"][0]["name"] == name
        });
        wait_for("both to be back", 20, || {
            video(&a)["out"] == "on" && video(&b)["watching"] == true
        });
        pictures(&b, &to_a, 2);
    }
}

/// Not a test: two paired settings folders, for trying two whole copies of
/// the app against each other by hand (LANTERN_TWO=<an empty folder>).
#[test]
#[ignore]
fn make_two_paired_folders() {
    let to = PathBuf::from(std::env::var_os("LANTERN_TWO").expect("LANTERN_TWO"));
    let (a, b) = two("folders");
    pair(&a, &b);
    let dirs = [(a.dir.clone(), "a"), (b.dir.clone(), "b")];
    drop((a, b));
    for (from, name) in dirs {
        let to = to.join(name).join("lantern-link");
        std::fs::create_dir_all(&to).unwrap();
        for f in std::fs::read_dir(from).unwrap().flatten() {
            std::fs::copy(f.path(), to.join(f.file_name())).unwrap();
        }
    }
}

/// Both people press Pair at the same moment: one PC shows its code and the
/// other asks for it, never both or neither, and the code works.
#[test]
fn both_pressing_pair_at_once_shows_one_code() {
    for round in 0..6 {
        let (a, b) = two(&format!("bothpress{round}"));
        let (on_a, on_b) = (found_id(&a, "Stream PC"), found_id(&b, "Desk PC"));
        std::thread::scope(|s| {
            s.spawn(|| a.e.call("startPair", &[json!(on_a)]));
            std::thread::sleep(Duration::from_micros(round * 1_300));
            b.e.call("startPair", &[json!(on_b)]);
        });
        let mut last = String::new();
        let right = || {
            let (x, y) = (state(&a), state(&b));
            (x == "showing" && y == "code") || (x == "code" && y == "showing")
        };
        wait_for("one code", 5, right);
        for _ in 0..25 {
            std::thread::sleep(Duration::from_millis(20));
            last = format!("{} {}", state(&a), state(&b));
            assert!(right(), "round {round}: {last}");
        }
        let (shows, types) = if last.starts_with("showing") {
            (&a, &b)
        } else {
            (&b, &a)
        };
        assert_eq!(snap(types)["shownCode"], "");
        types
            .e
            .call("submitCode", &[snap(shows)["shownCode"].clone()]);
        wait_for("both PCs to be paired", 10, || {
            state(&a) == "done" && state(&b) == "done"
        });
    }
}

/// What was picked, or nothing: an unplugged microphone never becomes
/// another one, a stopped Lantern Audio never becomes everything you hear,
/// and the window says why nothing is sent.
#[test]
#[allow(clippy::needless_update)] // Windows' list has more in it.
fn what_was_picked_is_sent_or_nothing_is() {
    let one = |n: &str, l: &str| Device {
        name: n.into(),
        label: l.into(),
    };
    let there = Arc::new(Mutex::new(Devices {
        mics: vec![one("a_mic", "A mic"), one("b_mic", "B mic")],
        lantern: true,
        handles_sound: true,
        ..Devices::default()
    }));
    let held = Arc::new(AtomicBool::new(false));
    // What becomes of the sound that's played: 0, all is well; 1, it's held
    // back; 2, the device can't be opened.
    let play = Arc::new(AtomicUsize::new(0));
    struct Out(Arc<AtomicUsize>);
    impl SoundOut for Out {
        fn push(&mut self, _: &[i16]) {}
        fn held(&self) -> Option<Held> {
            (self.0.load(Ordering::Relaxed) == 1).then_some(Held::Wrong)
        }
        fn alive(&self) -> bool {
            self.0.load(Ordering::Relaxed) != 2
        }
    }
    struct Quiet(FakeIn, Arc<AtomicBool>);
    impl SoundIn for Quiet {
        fn take_block(&mut self) -> Option<Vec<i16>> {
            let b = self.0.take_block();
            b.filter(|_| self.held().is_none())
        }
        fn held(&self) -> Option<Held> {
            self.1.load(Ordering::Relaxed).then_some(Held::Wrong)
        }
    }
    let a = {
        let dir = folder("picked-a");
        let heard = Arc::new(Heard::default());
        let mut sound = pretend_sound(heard.clone());
        let t = there.clone();
        sound.list = Box::new(move || Some(t.lock().unwrap().clone()));
        let (h, quiet) = (heard.clone(), held.clone());
        sound.open_in = Box::new(move |k| {
            h.opened_in.lock().unwrap().push(k.clone());
            let (t, since) = (0, Instant::now());
            Some(Box::new(Quiet(
                FakeIn {
                    t,
                    since,
                    heard: Arc::default(),
                },
                quiet.clone(),
            )))
        });
        let p = play.clone();
        sound.open_out = Box::new(move |_, _| {
            let o = Out(p.clone());
            o.alive().then(|| Box::new(o) as Box<dyn SoundOut>)
        });
        let key = dir.join("link-key");
        let e = Engine::start(Options {
            video: crate::video::pretend(),
            bind: "127.0.0.1:0".into(),
            find_at: vec![],
            dir: Some(dir.clone()),
            make_lock: Box::new(move || {
                lantern_lock::key_file::load_or_make(&key)
                    .map(|l| Box::new(l) as Box<dyn Lock>)
                    .map_err(|e| e.to_string())
            }),
            sound,
            router: RouterLook::Off,
            router_port: 0,
            plat: "linux",
        });
        e.call("rename", &[json!("Desk PC")]);
        e.call("set", &[json!("firstRun"), json!(false)]);
        Pc { e, heard, dir }
    };
    let b = pc("picked-b", "Stream PC");
    a.e.set_find_at(vec![addr(&b)]);
    b.e.set_find_at(vec![addr(&a)]);
    pair(&a, &b);
    let id = snap(&a)["peers"][0]["id"].as_str().unwrap().to_string();
    let peer = || snap(&a)["peers"][0].clone();
    let note = || peer()["sendNote"].as_str().unwrap().to_string();
    let open = || a.e.with(|s| s.ins.keys().cloned().collect::<Vec<_>>());
    let mic = |n: &str| vec![InKind::Mic(n.into())];
    wait_for("the list", 5, || snap(&a)["mics"][1] == "B mic");

    // Nobody picked one of the two yet, so neither is opened.
    a.e.call("setSource", &[json!(id), json!("mic")]);
    assert_eq!(peer()["mic"].as_i64(), Some(-1));
    assert!(note().starts_with("Pick a microphone."));
    std::thread::sleep(Duration::from_secs(1));
    assert!(!(a.heard.opened_in.lock().unwrap().iter()).any(|k| matches!(k, InKind::Mic(_))));
    // The one picked stays picked, not whichever has its place later.
    let pick = |i: usize, l: &str| a.e.call("setMic", &[json!(id), json!(i), json!(l)]);
    assert_eq!(pick(0, "a_mic"), json!(true));
    wait_for("the microphone", 10, || open() == mic("a_mic"));
    assert_eq!((peer()["mic"].as_i64(), note().as_str()), (Some(0), ""));
    there.lock().unwrap().mics.insert(0, one("0_mic", "0 mic"));
    wait_for("the new list", 10, || snap(&a)["mics"][0] == "0 mic");
    assert_eq!((peer()["mic"].as_i64(), open()), (Some(1), mic("a_mic")));
    // A click on a list that has changed since picks nothing.
    assert_eq!(pick(1, "b_mic"), json!(false));
    assert_eq!(pick(2, "b_mic"), json!(true));
    wait_for("the other microphone", 10, || open() == mic("b_mic"));

    // Unplugged: nothing is opened in its place.
    a.heard.opened_in.lock().unwrap().clear();
    there.lock().unwrap().mics.pop();
    wait_for("the note", 10, || note().contains("isn't there right now"));
    assert_eq!(peer()["mic"].as_i64(), Some(-1));
    std::thread::sleep(Duration::from_secs(1));
    assert!(open().is_empty() && a.heard.opened_in.lock().unwrap().is_empty());
    there.lock().unwrap().mics.push(one("b_mic", "B mic"));
    wait_for("it to go on", 10, || {
        open() == mic("b_mic") && note().is_empty()
    });

    // The system joins it to something else: said too, until it's right.
    held.store(true, Ordering::Relaxed);
    wait_for("that it's silent", 5, || {
        note().contains("can't get that mic")
    });
    held.store(false, Ordering::Relaxed);
    wait_for("it to be heard", 5, || note().is_empty());

    // Lantern Audio stops: its mix isn't everything you hear.
    a.e.call("setSource", &[json!(id), json!("lantern")]);
    let mix = vec![InKind::Mix(lantern_mix_node("stream").into())];
    wait_for("the mix", 10, || open() == mix);
    a.heard.opened_in.lock().unwrap().clear();
    there.lock().unwrap().lantern = false;
    wait_for("the note", 10, || note().contains("isn't running"));
    std::thread::sleep(Duration::from_secs(1));
    assert!(open().is_empty() && a.heard.opened_in.lock().unwrap().is_empty());
    assert_eq!(peer()["source"], "lantern");
    there.lock().unwrap().lantern = true;
    wait_for("the mix again", 10, || open() == mix && note().is_empty());

    // What it receives can't be heard for a while: said, and no longer than
    // that's so.
    let played = || peer()["playNote"].as_str().unwrap().to_string();
    // A mix that is sent may hold what plays here, so nothing plays here.
    assert!(played().contains("while a Lantern Audio mix is sent"));
    a.e.call("setSource", &[json!(id), json!("all")]);
    assert_eq!(played(), "");
    for (what, why) in [(1, "kept silent"), (2, "isn't ready")] {
        play.store(what, Ordering::Relaxed);
        wait_for(why, 5, || played().contains(why));
        play.store(0, Ordering::Relaxed);
        // (One that couldn't be opened is tried again after three seconds.)
        wait_for("it to play", 7, || played().is_empty());
    }
}

#[test]
fn off_ends_the_connection_on_both_pcs_until_its_switched_on_again() {
    let (a, b) = two("off");
    let id = pair(&a, &b);
    let online = |p: &Pc| snap(p)["peers"][0]["online"] == true;
    wait_for("both to be online", 10, || online(&a) && online(&b));
    a.e.call("setMode", &[json!(id), json!("off")]);
    wait_for("both to show it", 3, || !online(&a) && !online(&b));
    wait_for("why", 3, || snap(&b)["peers"][0]["offThere"] == true);
    std::thread::sleep(Duration::from_secs(4));
    assert!(!online(&a) && !online(&b), "it doesn't come back by itself");
    assert_eq!(
        snap(&b)["peers"].as_array().unwrap().len(),
        1,
        "still paired"
    );
    a.e.call("setMode", &[json!(id), json!("both")]);
    wait_for("it to come back", 10, || online(&a) && online(&b));
    assert_eq!(snap(&b)["peers"][0]["offThere"], false);
    // Sound flows again, so both ends have finished connecting.
    let before = b.heard.played.load(Ordering::Relaxed);
    wait_for("sound again", 10, || {
        b.heard.played.load(Ordering::Relaxed) > before + 4800
    });
    // Closing Lantern Link says so too.
    drop(a);
    wait_for("the other to know at once", 3, || !online(&b));
}

#[test]
fn a_howl_is_stopped_until_play_again() {
    let (a, b) = two("howl");
    pair(&a, &b);
    wait_for("sound", 10, || {
        b.heard.played.load(Ordering::Relaxed) > 48_000
    });
    let peer = |k: &str| snap(&b)["peers"][0][k].clone();
    assert_eq!(peer("tooLoud"), false);
    a.heard.howls.store(true, Ordering::Relaxed);
    wait_for("the howl to be stopped", 5, || peer("tooLoud") == true);
    assert!(peer("playNote").as_str().unwrap().contains("Play again"));
    std::thread::sleep(Duration::from_millis(300));
    *b.heard.loudest.lock().unwrap() = 0;
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(*b.heard.loudest.lock().unwrap(), 0, "silence");
    a.heard.howls.store(false, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(b.e.call("playAgain", &[json!(peer("id"))]), json!(true));
    wait_for("the sound again", 5, || {
        *b.heard.loudest.lock().unwrap() >= 7000
    });
    assert_eq!(peer("tooLoud"), false);
}

/// Paired at home, then one of the PCs goes to another home: what happens
/// when it's reached over the internet, whichever PC still knows the other
/// and whether home linking is on. Needs two internet addresses, in a
/// network of its own:
/// `unshare -rn sh -c 'ip link set lo up; ip addr add 81.2.69.160/32 dev lo;
/// ip addr add 81.2.69.161/32 dev lo; <the tests> --ignored from_afar'`
#[test]
#[ignore]
fn pcs_paired_at_home_link_from_afar() {
    let mut wrong = Vec::new();
    for (i, (home_a, home_b, b_knows)) in [
        (true, true, true),
        (true, true, false),
        (false, false, true),
        (false, false, false),
        (true, false, true),
        (false, true, true),
        (true, false, false),
        (false, true, false),
    ]
    .into_iter()
    .enumerate()
    {
        let (a, b) = two(&format!("afar{i}"));
        pair(&a, &b);
        let (da, db) = (a.dir.clone(), b.dir.clone());
        drop((a, b));
        if !b_knows {
            std::fs::remove_file(db.join("pcs.json")).unwrap();
        }
        let start = |dir: &Path, bind: &str, home: bool| {
            let heard = Arc::new(Heard::default());
            let e = engine_at(dir, heard.clone(), RouterLook::Off, 0, bind);
            let p = Pc {
                e,
                heard,
                dir: dir.to_path_buf(),
            };
            addr(&p);
            p.e.call("setHome", &[json!(home)]);
            p.e.call("setAway", &[json!(true)]);
            p
        };
        let a = start(&da, "81.2.69.160:47801", home_a);
        let b = start(&db, "81.2.69.161:47801", home_b);
        std::thread::sleep(Duration::from_millis(500));
        let reach = || {
            b.e.call("connectTo", &[json!("81.2.69.160:47801"), json!(true)]);
            let until = Instant::now() + Duration::from_secs(25);
            while Instant::now() < until && state(&b) == "showing" && snap(&b)["shownCode"] == "" {
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        // Cancelled, then a wrong code: each time it can be tried again.
        for how in ["cancel", "wrong code"] {
            reach();
            if snap(&b)["shownCode"] == "" {
                wrong.push(format!(
                    "{home_a} {home_b} {b_knows}: no code, before {how}"
                ));
                continue;
            }
            // Asked again soon after: it takes a rest first.
            wait_for("the question", 40, || state(&a) == "code");
            if how == "wrong code" {
                let right = snap(&b)["shownCode"].as_str().unwrap().to_string();
                let other = if right == "111111" {
                    "222222"
                } else {
                    "111111"
                };
                a.e.call("submitCode", &[json!(other)]);
                wait_for("no", 5, || state(&b) == "failed");
            }
            b.e.call("cancelPair", &[]);
            a.e.call("cancelPair", &[]);
            std::thread::sleep(Duration::from_millis(1200));
        }
        reach();
        let until = Instant::now() + Duration::from_secs(40);
        while Instant::now() < until && state(&a) != "code" && state(&b) == "showing" {
            std::thread::sleep(Duration::from_millis(50));
        }
        let line = format!(
            "home here {home_a}, there {home_b}, it knows this one {b_knows}: there {} ({}), here {}, {}",
            state(&b),
            snap(&b)["pairError"],
            state(&a),
            report(&a)
                .lines()
                .find(|l| l.starts_with("Packets"))
                .unwrap()
        );
        println!("{line}");
        if state(&a) != "code" {
            wrong.push(line);
            continue;
        }
        let code = snap(&b)["shownCode"].clone();
        assert_eq!(a.e.call("submitCode", &[code]), json!(true));
        let until = Instant::now() + Duration::from_secs(6);
        let linked = |p: &Pc| {
            let s = snap(p);
            state(p) == "done"
                && s["peers"].as_array().unwrap().len() == 1
                && s["peers"][0]["online"] == true
                && s["peers"][0]["away"] == true
        };
        while Instant::now() < until && !(linked(&a) && linked(&b)) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if !(linked(&a) && linked(&b)) {
            wrong.push(format!("{line}, and never linked"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
