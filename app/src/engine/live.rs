// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! What the other PC really gets, with a real PipeWire and WirePlumber on
//! this side: a device that was picked is unplugged while it's sent. Run by
//! tests/helpers/sound.sh.
use super::tests::*;
use super::*;
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::time::Instant;

/// How loud what was picked plays, and what wasn't.
const RIGHT: i16 = 4_000;
const WRONG: i16 = 16_000;
/// Louder than this is the wrong one (converting may add a little).
const LIMIT: i16 = 6_000;

fn run(cmd: &str, args: &[&str]) -> String {
    let o = Command::new(cmd).args(args).output();
    o.map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// The number PipeWire gave a device or stream, once it's there.
fn number(name: &str) -> String {
    for _ in 0..100 {
        let mut id = String::new();
        for l in run("pw-cli", &["ls", "Node"]).lines().map(str::trim) {
            if let Some(r) = l.strip_prefix("id ") {
                id = r.split(',').next().unwrap_or("").into();
            } else if l == format!("node.name = \"{name}\"") {
                return id;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("{name} never came")
}

fn output(name: &str, order: u32) {
    let props = format!(
        "{{ factory.name=support.null-audio-sink node.name={name} media.class=Audio/Sink priority.session={order} object.linger=true audio.position=[FL FR] }}"
    );
    run("pw-cli", &["create-node", "adapter", &props]);
    number(name);
}

fn unplug(name: &str) {
    run("pw-cli", &["destroy", &number(name)]);
}

/// Another program, which plays a steady note.
struct Plays(Child, Option<std::thread::JoinHandle<()>>);
impl Drop for Plays {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = (self.0.wait(), self.1.take().map(|t| t.join()));
    }
}
fn plays(more: &[&str], peak: i16) -> Plays {
    let raw = "-p --latency 10ms --rate 48000 --channels 2 --format s16";
    let mut c = Command::new("pw-cat")
        .args(raw.split(' ').chain(more.iter().copied()).chain(["-"]))
        .stdin(Stdio::piped())
        .spawn()
        .expect("pw-cat");
    let mut pipe = c.stdin.take().expect("its input");
    let feed = std::thread::spawn(move || {
        let note: Vec<u8> = (0..BLOCK_SAMPLES)
            .map(|i| if (i / 96) % 2 == 0 { peak } else { -peak })
            .flat_map(i16::to_le_bytes)
            .collect();
        while pipe.write_all(&note).is_ok() {}
    });
    Plays(c, Some(feed))
}
fn microphone(name: &str, peak: i16) -> Plays {
    let props = format!("{{ media.class=Audio/Source node.name={name} node.description={name} }}");
    let p = plays(&["-P", &props], peak);
    number(name);
    p
}

/// This PC sends with real sound, and the other one hears it.
struct Sends {
    a: Pc,
    b: Pc,
    id: Value,
}
impl Sends {
    fn new(source: &str) -> Sends {
        let dir = folder("live-a");
        let key = dir.join("link-key");
        let heard = Arc::new(Heard::default());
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
            sound: SoundSystem::pipewire(),
            router: RouterLook::Off,
            router_port: 0,
            plat: "linux",
        });
        e.call("rename", &[json!("Desk PC")]);
        e.call("set", &[json!("firstRun"), json!(false)]);
        let a = Pc { e, heard, dir };
        let b = pc("live-b", "Stream PC");
        let (aa, ba) = (addr(&a), addr(&b));
        a.e.set_find_at(vec![ba]);
        b.e.set_find_at(vec![aa]);
        // Nothing is sent before what's to be sent is picked.
        let id = json!(pair(&a, &b));
        a.e.call("setSource", &[id.clone(), json!(source)]);
        a.e.call("setMode", &[id.clone(), json!("send")]);
        Sends { a, b, id }
    }
    /// The loudest the other PC gets in this time.
    fn hear(&self, ms: u64) -> i16 {
        std::thread::sleep(Duration::from_millis(300));
        *self.b.heard.loudest.lock().unwrap() = 0;
        std::thread::sleep(Duration::from_millis(ms));
        *self.b.heard.loudest.lock().unwrap()
    }
    fn until(&self, what: &str, secs: u64, ok: impl Fn(i16) -> bool) {
        let from = Instant::now();
        while from.elapsed() < Duration::from_secs(secs) {
            if ok(self.hear(200)) {
                return;
            }
        }
        panic!("{what} never came: {}", snap(&self.a)["peers"][0]);
    }
    fn is_right(&self, what: &str) {
        self.until(what, 12, |l| (1_000..LIMIT).contains(&l));
    }
}

#[test]
#[ignore]
fn a_picked_microphone_that_goes_is_never_replaced() {
    let _other = microphone("a.other", WRONG);
    let picked = microphone("b.picked", RIGHT);
    let s = Sends::new("mic");
    let at = |n: &str| {
        let m = snap(&s.a)["mics"].clone();
        m.as_array().and_then(|m| m.iter().position(|m| m == n))
    };
    wait_for("the microphones", 10, || at("b.picked").is_some());
    s.a.e
        .call("setMic", &[s.id.clone(), json!(at("b.picked").unwrap())]);
    s.is_right("the picked microphone");
    drop(picked);
    let gone = s.hear(9_000);
    let _back = microphone("b.picked", RIGHT);
    println!("LIVE the picked microphone unplugged: {gone}");
    assert!(gone < 50, "another microphone was sent");
    s.is_right("the picked microphone, plugged in again");
}

#[test]
#[ignore]
fn a_mix_that_goes_is_never_everything_you_hear() {
    output("speakers", 1_000);
    output("lantern_audio.mix.stream", 10);
    let _music = plays(&["--target", "speakers"], WRONG);
    let _mix = plays(&["--target", "lantern_audio.mix.stream"], RIGHT);
    let s = Sends::new("mic");
    wait_for("Lantern Audio", 10, || {
        snap(&s.a)["lanternAudioRunning"] == true
    });
    s.a.e.call("setSource", &[s.id.clone(), json!("lantern")]);
    s.is_right("the mix");
    drop(_mix);
    unplug("lantern_audio.mix.stream");
    // The last of the mix may still be on its way.
    let (last, gone) = (s.hear(1_000), s.hear(8_000));
    println!("LIVE Lantern Audio quit: {last}, then {gone}");
    assert!(last < LIMIT && gone < 50, "everything was sent");
}

#[test]
#[ignore]
fn the_device_for_apps_never_gets_what_played_on_the_speakers() {
    output("speakers", 1_000);
    let s = Sends::new("apps");
    let own = "lantern_link.to.";
    wait_for("its device", 10, || {
        run("pw-cli", &["ls", "Node"]).contains(own)
    });
    let _music = plays(&[], WRONG);
    let before = s.hear(1_500);
    unplug("speakers");
    let gone = s.hear(4_000);
    println!("LIVE speakers there: {before}, unplugged: {gone}");
    assert!(before < 50 && gone < 50, "every app was sent");
}

#[test]
#[ignore]
fn everything_you_hear_is_never_a_microphone_when_speakers_go() {
    output("speakers", 1_000);
    let _mic = microphone("a.mic", WRONG);
    let s = Sends::new("all");
    let music = plays(&["--target", "speakers"], RIGHT);
    s.is_right("the music");
    unplug("speakers");
    // The last of the music may still be on its way.
    let (last, gone) = (s.hear(1_000), s.hear(3_000));
    drop(music);
    // As sound settings do, by a person or from what they remember.
    output("speakers", 1_000);
    let _music = plays(&["--target", "speakers"], RIGHT);
    s.is_right("the music on the new speakers");
    let (me, mic) = (number("lantern_link.send"), number("a.mic"));
    run("pw-metadata", &[&me, "target.node", &mic]);
    let moved = s.hear(3_000);
    println!("LIVE speakers unplugged: {last}, then {gone}, pointed at a microphone: {moved}");
    assert!(
        last < LIMIT && gone < 50 && moved < LIMIT,
        "the microphone was sent"
    );
    s.is_right("the music again");
}
