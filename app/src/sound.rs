// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Sound in and out for Lantern Link, behind small traits so the engine's
//! tests run with pretend sound. `SoundSystem::pipewire` is the real one
//! (cpp/pw_link_sound.cpp).

#[cfg(not(windows))]
use lantern_link::link_api::BLOCK_SAMPLES;
#[cfg(not(windows))]
use std::ffi::{CStr, CString, c_char, c_void};
#[cfg(not(windows))]
use std::sync::{Arc, Mutex, Weak};
#[cfg(not(windows))]
use std::time::{Duration, Instant};

/// What to read for sending.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum InKind {
    /// Everything you hear: the default output's monitor.
    All,
    /// The same without the sound Lantern Link itself plays there, for when
    /// it does: that would go back to the PC it came from.
    Others,
    /// One microphone or other input, by device name.
    Mic(String),
    /// One of Lantern Audio's mixes, by device name.
    Mix(String),
    /// A sound device of our own, "Lantern Link: to <PC>", for apps to play
    /// into: device name and the name shown.
    Apps(String, String),
    /// Windows: one app's sound, by its program file ("Spotify.exe").
    App(String),
}

/// Why a stream has been silent for a while.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// The system joined it to something nobody picked for it.
    Wrong,
    /// What it's for isn't there.
    Nothing,
    /// Lantern Link's own playing goes into it, which would be an echo.
    Ours,
}

/// Sound read in Link's 5 ms blocks.
pub trait SoundIn: Send {
    fn take_block(&mut self) -> Option<Vec<i16>>;
    fn held(&self) -> Option<Held> {
        None
    }
    /// False once the device went away (it's opened again later).
    fn alive(&self) -> bool {
        true
    }
}

/// Sound played on this PC.
pub trait SoundOut: Send {
    fn push(&mut self, samples: &[i16]);
    /// Called on every turn of the engine, also when nothing arrives.
    fn turn(&mut self) {}
    fn held(&self) -> Option<Held> {
        None
    }
    fn alive(&self) -> bool {
        true
    }
}

/// A sound device, as listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub label: String,
}

/// Windows: whether an app is known well enough to be sent: by its whole
/// path (the first version kept only the file name, which another program
/// may have too), and not Windows' desktop, which starts nearly all others.
pub fn app_known(app: &str) -> bool {
    let app = app_path(app);
    let name = app.rsplit(['\\', '/']).next().unwrap_or(app);
    !name.is_empty() && name.len() < app.len() && !name.eq_ignore_ascii_case("explorer.exe")
}

/// Windows: whether two paths are the same app's. An update moves some to a
/// new folder, named after the version.
pub fn same_app(a: &str, b: &str) -> bool {
    let when = |a: &str| a.split_once('|').map(|a| a.1.to_string());
    app_known(a)
        && app_known(b)
        && when(a) == when(b)
        && without_version(app_path(a)) == without_version(app_path(b))
}

/// Windows: the path in what an app is known by. For programs that run many
/// different apps (Java, say) a "|" and when that one started come after it,
/// since the next one may be something else.
pub fn app_path(app: &str) -> &str {
    app.split('|').next().unwrap_or("")
}

fn without_version(path: &str) -> Vec<String> {
    let path = path.to_lowercase();
    let mut parts: Vec<String> = path.split(['\\', '/']).map(String::from).collect();
    let folders = parts.len() - 1;
    for i in 0..folders {
        let part = &parts[i];
        // "app-1.2.3", "version-1a2b3c", or only "1.2.3", each perhaps with
        // more behind it ("1.2.3-beta1").
        let (start, version) = match part.split_once('-') {
            Some((s @ ("app" | "version"), v)) => (s, v),
            _ => ("", &part[..]),
        };
        let first = version.split(['-', '+', '_']).next().unwrap_or("");
        let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
        let numbers = first.contains('.') && first.split('.').all(number);
        let hash = start == "version"
            && version.len() >= 8
            && version.bytes().all(|b| b.is_ascii_hexdigit());
        if numbers || hash {
            parts[i] = format!("{start}*");
        } else if i > 0 && parts[i - 1] == "windowsapps" {
            // From the Store: name_version_kind__publisher.
            if let (Some((name, _)), Some((_, who))) =
                (parts[i].split_once('_'), parts[i].rsplit_once('_'))
            {
                parts[i] = format!("{name}_*_{who}");
            }
        }
    }
    parts
}

/// The devices on this PC that Link cares about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    pub mics: Vec<Device>,
    /// Lantern Audio's mixes are there (so it's running).
    pub lantern: bool,
    /// PipeWire has sound devices of its own. Where PulseAudio does the
    /// sound (Linux Mint 21, say), PipeWire runs for video only and has none.
    pub handles_sound: bool,
    /// Windows: the outputs received sound can play on.
    pub outputs: Vec<Device>,
    /// Windows: the apps playing sound now (name: program file).
    pub apps: Vec<Device>,
}

type OpenIn = Box<dyn FnMut(&InKind) -> Option<Box<dyn SoundIn>> + Send>;
type OpenOut = Box<dyn FnMut(&str, &str) -> Option<Box<dyn SoundOut>> + Send>;
pub type List = Box<dyn FnMut() -> Option<Devices> + Send>;

/// Opens sound to send and devices to play into.
pub struct SoundSystem {
    pub open_in: OpenIn,
    /// Device name and the name shown in sound settings.
    pub open_out: OpenOut,
    /// Linux: plays on this PC's own speakers, by a name of its own and the
    /// one sound settings show. (On Windows `open_out` does that.)
    pub open_speakers: OpenOut,
    pub list: List,
    /// True when sound can work at all (PipeWire was found).
    pub works: bool,
}

/// Lantern Audio's mixes, by the window's names.
pub fn lantern_mix_node(mix: &str) -> &'static str {
    match mix {
        "personal" => "lantern_audio.mix.you",
        "chat" => "lantern_audio.mix.voicechat",
        _ => "lantern_audio.mix.stream",
    }
}

#[cfg(not(windows))]
unsafe extern "C" {
    fn ll_capture_new(target: *const c_char, capture_sink: i32) -> *mut c_void;
    fn ll_sink_new(
        node_name: *const c_char,
        description: *const c_char,
        stand_in: *const c_char,
    ) -> *mut c_void;
    fn ll_source_new(
        node_name: *const c_char,
        description: *const c_char,
        stand_in: *const c_char,
    ) -> *mut c_void;
    fn ll_held(handle: *mut c_void) -> i32;
    fn ll_needs_stand_in(handle: *mut c_void) -> i32;
    fn ll_take(handle: *mut c_void, out: *mut i16, samples: usize) -> usize;
    fn ll_push(handle: *mut c_void, samples: *const i16, count: usize);
    fn ll_alive(handle: *mut c_void) -> i32;
    fn ll_free(handle: *mut c_void);
    fn ll_list_devices() -> *mut c_char;
    fn ll_free_text(text: *mut c_char);
    fn ll_sound_works() -> i32;
    fn ll_speakers_new(node_name: *const c_char, description: *const c_char) -> *mut c_void;
    fn ll_speakers_push(handle: *mut c_void, samples: *const i16, count: usize);
    fn ll_speakers_alive(handle: *mut c_void) -> i32;
    fn ll_speakers_free(handle: *mut c_void);
    #[cfg(all(test, live_sound))]
    fn ll_speakers_offline() -> *mut c_void;
    #[cfg(all(test, live_sound))]
    fn ll_speakers_render(handle: *mut c_void, out: *mut i16, frames: usize);
}

#[cfg(not(windows))]
/// This PC's speakers (cpp/pw_speakers.cpp), closed when dropped.
struct Speakers(*mut c_void);

#[cfg(not(windows))]
// SAFETY: the C++ side guards what it shares with its own loop thread with a
// mutex; the handle is only freed once, by Drop.
unsafe impl Send for Speakers {}

#[cfg(not(windows))]
impl Drop for Speakers {
    fn drop(&mut self) {
        // SAFETY: a live handle, freed exactly once.
        unsafe { ll_speakers_free(self.0) }
    }
}

#[cfg(not(windows))]
impl SoundOut for Speakers {
    fn push(&mut self, samples: &[i16]) {
        // SAFETY: a live handle; the slice is valid for its length.
        unsafe { ll_speakers_push(self.0, samples.as_ptr(), samples.len()) }
    }
    fn alive(&self) -> bool {
        // SAFETY: a live handle.
        unsafe { ll_speakers_alive(self.0) != 0 }
    }
}

#[cfg(not(windows))]
/// One PipeWire stream, closed when dropped.
struct Pw(*mut c_void);

#[cfg(not(windows))]
// SAFETY: the C++ side guards each stream's store with a mutex and runs
// PipeWire on the stream's own loop thread; the handle is only freed once,
// by Drop.
unsafe impl Send for Pw {}

#[cfg(not(windows))]
impl Drop for Pw {
    fn drop(&mut self) {
        // SAFETY: a live handle from ll_*_new, freed exactly once.
        unsafe { ll_free(self.0) }
    }
}

#[cfg(not(windows))]
impl Pw {
    fn alive(&self) -> bool {
        // SAFETY: a live handle.
        unsafe { ll_alive(self.0) != 0 }
    }
    fn held(&self) -> Option<Held> {
        // SAFETY: a live handle.
        match unsafe { ll_held(self.0) } {
            0 => None,
            1 => Some(Held::Wrong),
            3 => Some(Held::Ours),
            _ => Some(Held::Nothing),
        }
    }
    fn needs_stand_in(&self) -> bool {
        // SAFETY: a live handle.
        unsafe { ll_needs_stand_in(self.0) != 0 }
    }
}

#[cfg(not(windows))]
/// The silent devices that stand in while one of Lantern Link's own would
/// otherwise be the PC's default for want of any other: the name, and what
/// sound settings show. (Only on a PC with just one other, or none: see
/// `wants_stand_in` in cpp/pw_watch.h.)
const NO_SPEAKERS: (&str, &str) = ("lantern_link.none.out", "Silent (used by Lantern Link)");
#[cfg(not(windows))]
const NO_MIC: (&str, &str) = ("lantern_link.none.in", "Silent (used by Lantern Link)");

#[cfg(not(windows))]
/// How long a stand-in stays after it was last needed.
const STAND_IN_FOR: Duration = Duration::from_secs(2);

#[cfg(not(windows))]
/// One of Lantern Link's own devices. Without other speakers (they were
/// unplugged, say) the system plays everything into "Lantern Link: to <PC>"
/// though nobody picked it; the same goes for "from <PC>" on a PC without a
/// microphone. The stream itself goes quiet then (cpp/pw_link_sound.cpp),
/// and a silent device takes those apps in, so only the ones pointed at
/// Lantern Link's are left on it.
struct Own {
    pw: Pw,
    make: fn() -> Option<Pw>,
    /// Shared: one is enough for all PCs.
    all: &'static Mutex<Weak<Pw>>,
    stand_in: Option<(Arc<Pw>, Instant)>,
    looked: Option<Instant>,
}

#[cfg(not(windows))]
// SAFETY: as for `Pw`; what is shared is only looked at (its loop's lock is
// taken for that) until its last owner drops it.
unsafe impl Sync for Pw {}

#[cfg(not(windows))]
static OUT: Mutex<Weak<Pw>> = Mutex::new(Weak::new());
#[cfg(not(windows))]
static IN: Mutex<Weak<Pw>> = Mutex::new(Weak::new());

#[cfg(not(windows))]
impl Own {
    /// Called on every turn of the engine.
    fn turn(&mut self) {
        let now = Instant::now();
        if self
            .looked
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(20))
        {
            return;
        }
        self.looked = Some(now);
        if self.stand_in.as_ref().is_some_and(|(s, _)| !s.alive()) {
            self.stand_in = None;
        }
        if self.pw.needs_stand_in() {
            let s = match self.stand_in.take() {
                Some((s, _)) => Some(s),
                None => {
                    let mut all = self.all.lock().unwrap_or_else(|e| e.into_inner());
                    all.upgrade().filter(|s| s.alive()).or_else(|| {
                        let s = Arc::new((self.make)()?);
                        *all = Arc::downgrade(&s);
                        Some(s)
                    })
                }
            };
            self.stand_in = s.map(|s| (s, now));
        } else if self
            .stand_in
            .as_ref()
            .is_some_and(|(_, t)| now.duration_since(*t) > STAND_IN_FOR)
        {
            self.stand_in = None;
        }
    }
}

#[cfg(not(windows))]
fn take_block(pw: &Pw) -> Option<Vec<i16>> {
    let mut out = vec![0i16; BLOCK_SAMPLES];
    // SAFETY: a live handle; `out` holds BLOCK_SAMPLES samples.
    let n = unsafe { ll_take(pw.0, out.as_mut_ptr(), BLOCK_SAMPLES) };
    (n == BLOCK_SAMPLES).then_some(out)
}

#[cfg(not(windows))]
impl SoundIn for Pw {
    fn take_block(&mut self) -> Option<Vec<i16>> {
        take_block(self)
    }
    fn held(&self) -> Option<Held> {
        Pw::held(self)
    }
    fn alive(&self) -> bool {
        Pw::alive(self)
    }
}

#[cfg(not(windows))]
impl SoundIn for Own {
    fn take_block(&mut self) -> Option<Vec<i16>> {
        self.turn();
        take_block(&self.pw)
    }
    fn held(&self) -> Option<Held> {
        self.pw.held()
    }
    fn alive(&self) -> bool {
        self.pw.alive()
    }
}

#[cfg(not(windows))]
impl SoundOut for Own {
    fn push(&mut self, samples: &[i16]) {
        // SAFETY: a live handle; the slice is valid for its length.
        unsafe { ll_push(self.pw.0, samples.as_ptr(), samples.len()) }
    }
    fn turn(&mut self) {
        Own::turn(self);
    }
    fn held(&self) -> Option<Held> {
        self.pw.held()
    }
    fn alive(&self) -> bool {
        self.pw.alive()
    }
}

#[cfg(not(windows))]
fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

#[cfg(not(windows))]
fn wrap(h: *mut c_void) -> Option<Pw> {
    (!h.is_null()).then_some(Pw(h))
}

#[cfg(not(windows))]
fn sink(name: &str, label: &str, stand_in: &str) -> Option<Pw> {
    let (name, label, stand_in) = (c(name), c(label), c(stand_in));
    // SAFETY: the strings live until the call returns.
    wrap(unsafe { ll_sink_new(name.as_ptr(), label.as_ptr(), stand_in.as_ptr()) })
}

#[cfg(not(windows))]
fn source(name: &str, label: &str, stand_in: &str) -> Option<Pw> {
    let (name, label, stand_in) = (c(name), c(label), c(stand_in));
    // SAFETY: the strings live until the call returns.
    wrap(unsafe { ll_source_new(name.as_ptr(), label.as_ptr(), stand_in.as_ptr()) })
}

#[cfg(not(windows))]
/// Read PipeWire's device list (one "class, name, label" line each).
fn pipewire_devices() -> Option<Devices> {
    // SAFETY: returns a C string we own, or null.
    let p = unsafe { ll_list_devices() };
    if p.is_null() {
        return None;
    }
    // SAFETY: a valid C string from ll_list_devices.
    let text = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    // SAFETY: freed once, with the matching function.
    unsafe { ll_free_text(p) };
    Some(parse_devices(&text))
}

/// Turn the device list into microphones and whether Lantern Audio's mixes
/// are there. Lantern Link's own devices are never offered as microphones.
pub fn parse_devices(text: &str) -> Devices {
    let mut d = Devices::default();
    for line in text.lines() {
        let mut f = line.split('\t');
        let (Some(class), Some(name), Some(label)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        if name.starts_with("lantern_audio.mix.") {
            d.lantern = true;
        }
        if (class.starts_with("Audio/Sink") || class.starts_with("Audio/Source"))
            && !name.starts_with("lantern_link.")
        {
            d.handles_sound = true;
        }
        if class.starts_with("Audio/Source")
            && !name.starts_with("lantern_link.")
            && !name.starts_with("lantern_audio.link")
            && !d.mics.iter().any(|m| m.name == name)
        {
            let label = if label.trim().is_empty() {
                name
            } else {
                label.trim()
            };
            d.mics.push(Device {
                name: name.into(),
                label: label.into(),
            });
        }
    }
    d.mics
        .sort_by_key(|a| (a.label.to_lowercase(), a.name.clone()));
    d
}

#[cfg(not(windows))]
impl SoundSystem {
    /// The real one: PipeWire.
    pub fn pipewire() -> SoundSystem {
        SoundSystem {
            open_in: Box::new(|kind| {
                // SAFETY: the strings live until the call returns.
                let h = unsafe {
                    match kind {
                        InKind::All => ll_capture_new(c("").as_ptr(), 1),
                        InKind::Others => ll_capture_new(c("").as_ptr(), 2),
                        InKind::Mic(name) => ll_capture_new(c(name).as_ptr(), 0),
                        InKind::Mix(name) => ll_capture_new(c(name).as_ptr(), 1),
                        InKind::Apps(name, label) => {
                            return Some(Box::new(Own {
                                pw: sink(name, label, NO_SPEAKERS.0)?,
                                make: || sink(NO_SPEAKERS.0, NO_SPEAKERS.1, ""),
                                all: &OUT,
                                stand_in: None,
                                looked: None,
                            }));
                        }
                        // Only on Windows.
                        InKind::App(_) => std::ptr::null_mut(),
                    }
                };
                wrap(h).map(|s| Box::new(s) as Box<dyn SoundIn>)
            }),
            open_out: Box::new(|name, label| {
                Some(Box::new(Own {
                    pw: source(name, label, NO_MIC.0)?,
                    make: || source(NO_MIC.0, NO_MIC.1, ""),
                    all: &IN,
                    stand_in: None,
                    looked: None,
                }))
            }),
            open_speakers: Box::new(|name, label| {
                let (name, label) = (c(name), c(label));
                // SAFETY: the strings live until the call returns.
                let h = unsafe { ll_speakers_new(name.as_ptr(), label.as_ptr()) };
                (!h.is_null()).then(|| Box::new(Speakers(h)) as Box<dyn SoundOut>)
            }),
            list: Box::new(pipewire_devices),
            // SAFETY: no arguments; only reports whether PipeWire was opened.
            works: unsafe { ll_sound_works() != 0 },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sound comes in 5 ms steps from a PC whose clock isn't quite this
    /// one's, and is taken in steps four times as big: it plays without a
    /// gap, and never waits long.
    #[cfg(live_sound)]
    #[test]
    fn the_speakers_play_evenly_at_any_clock() {
        for off in [-400i64, 0, 400] {
            // SAFETY: a player of its own, freed below by `Speakers`.
            let h = unsafe { ll_speakers_offline() };
            if h.is_null() {
                return; // Built without PipeWire's files.
            }
            let mut s = Speakers(h);
            let (mut given, mut gaps, mut started) = (0u64, 0, false);
            let mut out = vec![0i16; 2048];
            for turn in 0..3_000u64 {
                // A turn is 1024 frames of this PC's clock.
                let frames = (turn + 1) * 1024 * (1_000_000 + off) as u64 / 1_000_000;
                while given + 240 <= frames {
                    s.push(&vec![1_000i16; BLOCK_SAMPLES]);
                    given += 240;
                }
                // SAFETY: room for 1024 frames.
                unsafe { ll_speakers_render(s.0, out.as_mut_ptr(), 1024) };
                let whole = out.iter().filter(|x| **x == 1_000).count();
                started |= whole == out.len();
                gaps += usize::from(started && whole != out.len());
            }
            assert!(started && gaps == 0, "{gaps} gaps, clock off by {off}");
        }
    }

    #[test]
    fn an_app_stays_the_same_one_after_an_update_and_no_other_is_taken_for_it() {
        let same = [
            (
                r"C:\Users\a\AppData\Local\Discord\app-1.0.9001\Discord.exe",
                r"c:\users\a\appdata\local\discord\app-1.0.9002\discord.exe",
            ),
            (
                r"C:\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_1.2.3.0_x64__zpdnekdrzrea0\Spotify.exe",
                r"C:\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_1.3.0.0_x64__zpdnekdrzrea0\Spotify.exe",
            ),
            (r"D:\Music\2.1\player.exe", r"D:\Music\2.2\player.exe"),
            (r"D:\Music\player.exe", r"D:\Music\player.exe"),
            (
                r"C:\R\Versions\version-0a1b2c3d4e5f6071\p.exe",
                r"C:\R\Versions\version-9f8e7d6c5b4a3021\p.exe",
            ),
            (r"C:\R\app-1.0.0-beta1\p.exe", r"C:\R\app-1.0.0-beta2\p.exe"),
        ];
        for (a, b) in same {
            assert!(same_app(a, b), "{a} {b}");
        }
        let other = [
            (r"C:\Games\one\launcher.exe", r"C:\Games\two\launcher.exe"),
            (r"C:\Games\1942\game.exe", r"C:\Games\2077\game.exe"),
            (r"D:\Music\2.1\player.exe", r"D:\Other\2.1\player.exe"),
            (r"D:\Music\2.1\player.exe", r"D:\Music\2.1\other.exe"),
            (
                r"C:\Program Files\WindowsApps\A.Music_1.2.3.0_x64__one\m.exe",
                r"C:\Program Files\WindowsApps\A.Music_1.2.3.0_x64__two\m.exe",
            ),
            (r"C:\R\app-one\p.exe", r"C:\R\app-two\p.exe"),
            // Only a name says nothing, and Windows' desktop isn't an app.
            ("Spotify.exe", "Spotify.exe"),
            (r"C:\Windows\explorer.exe", r"C:\Windows\explorer.exe"),
        ];
        for (a, b) in other {
            assert!(!same_app(a, b), "{a} {b}");
        }
        // Java runs any app: only the very one that was picked counts.
        let java = r"C:\Java\javaw.exe";
        assert!(same_app(&format!("{java}|12"), &format!("{java}|12")));
        assert!(!same_app(&format!("{java}|12"), &format!("{java}|13")));
        assert!(!same_app(&format!("{java}|12"), java));
        assert!(
            !app_known("") && !app_known("a.exe") && !app_known(r"C:\a\") && app_known(r"C:\a.exe")
        );
    }

    #[test]
    fn the_device_list_offers_inputs_but_never_our_own() {
        let d = parse_devices(
            "Audio/Sink\talsa_output.pci\tSpeakers\n\
             Audio/Source\talsa_input.usb\tUSB microphone\n\
             Audio/Source\tlantern_link.from.0a0b0c0d\tLantern Link: from Desk PC\n\
             Audio/Source/Virtual\tcapture.card\t\n\
             Audio/Sink\tlantern_audio.mix.stream\tLantern Stream mix\n\
             junk line\n",
        );
        assert!(d.lantern);
        assert_eq!(
            d.mics,
            vec![
                Device {
                    name: "capture.card".into(),
                    label: "capture.card".into()
                },
                Device {
                    name: "alsa_input.usb".into(),
                    label: "USB microphone".into()
                }
            ]
        );
        assert!(!parse_devices("Audio/Sink\tx\ty\n").lantern);
        assert!(d.handles_sound);
        // PipeWire with only Lantern Link's own devices isn't doing the sound.
        assert!(
            !parse_devices(
                "Audio/Source\tlantern_link.from.0a0b0c0d\tLantern Link: from Desk PC\n"
            )
            .handles_sound
        );
        assert!(!parse_devices("").handles_sound);
    }
}

/// On a real PipeWire and WirePlumber: run by tests/helpers/sound.sh.
#[cfg(all(test, live_sound))]
mod live {
    use super::*;
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};

    /// How loud the device that was picked plays, and one that wasn't.
    const RIGHT: i16 = 4_000;
    const WRONG: i16 = 16_000;
    /// Louder than this is the wrong device (converting may add a little).
    const LIMIT: i32 = 6_000;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn run(cmd: &str, args: &[&str]) -> String {
        let o = Command::new(cmd).args(args).output();
        o.map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    }

    /// A pretend microphone that plays a steady note as loud as `peak`.
    struct Mic(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);
    impl Drop for Mic {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
            let _ = self.1.take().map(|t| t.join());
        }
    }
    fn mic(name: &str, peak: i16) -> Mic {
        let mut out = (SoundSystem::pipewire().open_out)(name, name).expect("a pretend mic");
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let t = std::thread::spawn(move || {
            let note: Vec<i16> = (0..BLOCK_SAMPLES)
                .map(|i| if (i / 96) % 2 == 0 { peak } else { -peak })
                .collect();
            while !s.load(Ordering::Relaxed) {
                out.turn();
                out.push(&note);
                std::thread::sleep(ms(4));
            }
        });
        Mic(stop, Some(t))
    }

    /// The number PipeWire gave a device or stream, once it's there.
    fn number(name: &str) -> String {
        for _ in 0..100 {
            let list = run("pw-cli", &["ls", "Node"]);
            let mut id = String::new();
            for l in list.lines() {
                let l = l.trim();
                if let Some(r) = l.strip_prefix("id ") {
                    id = r.split(',').next().unwrap_or("").into();
                } else if l == format!("node.name = \"{name}\"") {
                    return id;
                }
            }
            std::thread::sleep(ms(50));
        }
        panic!("{name} never came")
    }

    /// Listen as the engine does, opening it again when it ends: blocks and
    /// the loudest sample.
    struct Ear {
        kind: InKind,
        s: Option<Box<dyn SoundIn>>,
        opened: usize,
    }
    impl Ear {
        fn new(kind: InKind) -> Ear {
            let mut e = Ear {
                kind,
                s: None,
                opened: 0,
            };
            e.open();
            e
        }
        fn open(&mut self) {
            self.s = None;
            self.s = (SoundSystem::pipewire().open_in)(&self.kind);
            self.opened += 1;
        }
        fn hear(&mut self, time: u64) -> (usize, i32) {
            let from = Instant::now();
            let (mut n, mut most) = (0, 0);
            while from.elapsed() < ms(time) {
                if !self.s.as_ref().is_some_and(|s| s.alive()) {
                    self.open();
                }
                while let Some(b) = self.s.as_mut().and_then(|s| s.take_block()) {
                    n += 1;
                    most = most.max(b.iter().map(|x| i32::from(*x).abs()).max().unwrap_or(0));
                }
                std::thread::sleep(ms(5));
            }
            (n, most)
        }
        /// The same until something loud comes: when, and how loud.
        fn until_loud(&mut self, time: u64) -> Option<(Duration, i32)> {
            let from = Instant::now();
            while from.elapsed() < ms(time) {
                let (_, most) = self.hear(20);
                if most > 1_000 {
                    return Some((from.elapsed(), most));
                }
            }
            None
        }
    }

    #[test]
    #[ignore]
    fn a_picked_mic_that_isnt_there_is_never_another_one() {
        // (A plain one, that gives its sound to whatever is joined to it.)
        let _other = plain_mic("test.other", WRONG);
        assert!(record(None, 2_000) > LIMIT, "the other mic says nothing");
        // (WirePlumber 0.4 never joins this one to it; 0.5 may.)
        let mut ear = Ear::new(InKind::Mic("test.picked".into()));
        let (n, most) = ear.hear(5_000);
        println!(
            "LIVE not there: {n} blocks, loudest {most}, opened {}",
            ear.opened
        );
        assert!(most < 50, "heard another mic: {most}");
        // It comes and goes, right while it's being opened.
        for i in 0..12 {
            let mut ear = Ear::new(InKind::Mic("test.picked".into()));
            let (_, early) = ear.hear(i * 15);
            let picked = mic("test.picked", RIGHT);
            let loud = ear.until_loud(9_000);
            let (_, most) = ear.hear(300);
            drop(picked);
            let (_, after) = ear.hear(700);
            println!(
                "LIVE came after {} ms: heard {loud:?}, then {most}, gone {after}",
                i * 15
            );
            assert!(early.max(most).max(after) < LIMIT && loud.is_some_and(|l| l.1 < LIMIT));
        }
    }

    #[test]
    #[ignore]
    fn a_capture_moved_to_another_device_keeps_none_of_it() {
        let _other = mic("test.other", WRONG);
        let _picked = mic("test.picked", RIGHT);
        let other = number("test.other");
        let mut ear = Ear::new(InKind::Mic("test.picked".into()));
        assert!(ear.until_loud(5_000).is_some_and(|l| l.1 < LIMIT));
        // As sound settings and WirePlumber move one.
        run(
            "pw-metadata",
            &[&number("lantern_link.send"), "target.node", &other],
        );
        let (_, moved) = ear.hear(2_500);
        // And joined to it beside the right one.
        ear.s = None;
        let mut ear = Ear::new(InKind::Mic("test.picked".into()));
        assert!(ear.until_loud(5_000).is_some());
        join("test.other", "lantern_link.send", true);
        let (_, both) = ear.hear(1_000);
        // Taken away again, it goes on.
        join("test.other", "lantern_link.send", false);
        let (n, again) = ear.hear(1_000);
        let once = ear.opened == 1;
        // Left so, it ends and is opened again, on the right one alone.
        join("test.other", "lantern_link.send", true);
        let (_, long) = ear.hear(4_500);
        println!(
            "LIVE moved {moved}, both {both}, again {again}, long {long}, opened {}",
            ear.opened
        );
        assert!(
            moved.max(both).max(again).max(long) < LIMIT,
            "heard the other"
        );
        assert!(both < 50 && once && n > 100 && again > 1_000 && long > 1_000 && ear.opened > 1);
    }

    /// Join (or part) the outputs of one and the inputs of another.
    fn join(from: &str, to: &str, on: bool) {
        let of = |arg: &str, name: &str| -> Vec<String> {
            let all = run("pw-link", &[arg]);
            let mine = all.lines().map(str::trim);
            mine.filter(|l| l.starts_with(&format!("{name}:")))
                .map(String::from)
                .collect()
        };
        // On a busy PC a program just started has its ports a moment later.
        let mut ends = (of("-o", from), of("-i", to));
        for _ in 0..50 {
            if ends.0.len() == 2 && ends.1.len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            ends = (of("-o", from), of("-i", to));
        }
        let (outs, ins) = ends;
        assert!(
            outs.len() == 2 && ins.len() == 2,
            "{from} {outs:?}, {to} {ins:?}"
        );
        for (o, i) in outs.iter().zip(&ins) {
            let mut args = vec![o.as_str(), i.as_str()];
            if !on {
                args.insert(0, "-d");
            }
            let ok = Command::new("pw-link").args(&args).status();
            assert!(ok.is_ok_and(|s| s.success()), "{args:?}");
        }
    }

    /// An app that plays, into the device named or wherever the PC plays.
    struct Player(std::process::Child, Option<std::thread::JoinHandle<()>>);
    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = (self.0.wait(), self.1.take().map(|t| t.join()));
        }
    }
    const RAW: [&str; 6] = ["--rate", "48000", "--channels", "2", "--format", "s16"];
    fn play(into: Option<&str>, peak: i16) -> Player {
        let args = into.map_or(vec![], |t| vec!["--target", t]);
        player(&args, peak)
    }
    /// A microphone of another program's.
    fn plain_mic(name: &str, peak: i16) -> Player {
        let props = format!("{{ media.class=Audio/Source node.name={name} }}");
        let p = player(&["-P", &props], peak);
        number(name);
        p
    }
    fn player(more: &[&str], peak: i16) -> Player {
        let mut c = Command::new("pw-cat");
        c.args(["-p", "--latency", "10ms"]).args(RAW).args(more);
        let mut c = c.arg("-").stdin(Stdio::piped()).spawn().expect("pw-cat");
        let mut pipe = c.stdin.take().expect("its input");
        let feed = std::thread::spawn(move || {
            let note: Vec<u8> = (0..BLOCK_SAMPLES)
                .map(|i| if (i / 96) % 2 == 0 { peak } else { -peak })
                .flat_map(i16::to_le_bytes)
                .collect();
            while pipe.write_all(&note).is_ok() {}
        });
        Player(c, Some(feed))
    }

    /// The loudest these speakers play in this time.
    fn record_monitor(speakers: &str, time: u64) -> i32 {
        let mut c = Command::new("pw-cat");
        c.arg("-r").args(RAW).args(["--target", speakers]);
        c.args(["-P", "{ stream.capture.sink=true }"]);
        loudest(&recorded_by(c, time))
    }

    /// The loudest an app hears in this time, from the device named or
    /// wherever the PC listens.
    fn record(from: Option<&str>, time: u64) -> i32 {
        loudest(&recorded(from, time))
    }
    fn loudest(all: &[i16]) -> i32 {
        all.iter().map(|x| i32::from(*x).abs()).max().unwrap_or(0)
    }
    fn recorded(from: Option<&str>, time: u64) -> Vec<i16> {
        let mut c = Command::new("pw-cat");
        c.arg("-r").args(RAW);
        if let Some(t) = from {
            c.args(["--target", t]);
        }
        recorded_by(c, time)
    }
    fn recorded_by(mut c: Command, time: u64) -> Vec<i16> {
        let mut c = c.arg("-").stdout(Stdio::piped()).spawn().expect("pw-cat");
        let mut pipe = c.stdout.take().expect("its output");
        let read = std::thread::spawn(move || {
            let mut all = Vec::new();
            let _ = pipe.read_to_end(&mut all);
            all
        });
        std::thread::sleep(ms(time));
        let _ = (c.kill(), c.wait());
        let all = read.join().unwrap_or_default();
        all.chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect()
    }

    fn sink(name: &str) {
        run(
            "pw-cli",
            &[
                "create-node",
                "adapter",
                &format!(
                    "{{ factory.name=support.null-audio-sink node.name={name} media.class=Audio/Sink node.group=test priority.session=1000 object.linger=true audio.position=[FL FR] }}"
                ),
            ],
        );
        number(name);
    }

    /// What another PC sends plays on the speakers here, and never goes back
    /// to it; what the apps here play still does, whichever comes and goes.
    #[test]
    #[ignore]
    fn sound_played_here_is_never_sent_back() {
        sink("test.speakers");
        let _mic = mic("test.mic", WRONG);
        let mut theirs =
            (SoundSystem::pipewire().open_speakers)("lantern_link.play.test", "Lantern Link: test")
                .expect("speakers");
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let feed = std::thread::spawn(move || {
            let note: Vec<i16> = (0..BLOCK_SAMPLES)
                .map(|i| if (i / 96) % 2 == 0 { WRONG } else { -WRONG })
                .collect();
            let from = Instant::now();
            let mut n = 0;
            while !s.load(Ordering::Relaxed) {
                while from.elapsed().as_millis() as u64 / 5 > n {
                    theirs.push(&note);
                    n += 1;
                }
                std::thread::sleep(ms(1));
            }
            theirs.alive()
        });
        std::thread::sleep(ms(1_000));
        let mut ear = Ear::new(InKind::Others);
        let (_, alone) = ear.hear(2_000);
        let heard = record_monitor("test.speakers", 1_000);
        let music = play(None, RIGHT);
        let (n, first) = ear.hear(3_000);
        let more = play(None, RIGHT / 2);
        let (_, both) = ear.hear(1_500);
        drop(more);
        // (What it had already given is played to its end.)
        let (over, _) = ear.hear(300);
        let (kept, one) = ear.hear(1_500);
        // Other speakers take over, and the apps move to them.
        sink("test.headset");
        run("wpctl", &["set-default", &number("test.headset")]);
        let _ = ear.hear(3_000);
        let (moved, there) = ear.hear(1_500);
        drop(music);
        let _ = ear.hear(300);
        let (_, after) = ear.hear(1_000);
        stop.store(true, Ordering::Relaxed);
        assert!(feed.join().unwrap(), "the speakers ended");
        println!(
            "LIVE alone {alone}, on the speakers {heard}, music {n} blocks {first}, two apps {both}, one again {kept} blocks {one}, moved {moved} blocks {there}, after {after}, opened {}",
            ear.opened
        );
        assert!(heard > LIMIT, "theirs doesn't play here: {heard}");
        assert!(alone < 50 && after < 50, "sent back: {alone} {after}");
        let right = i32::from(RIGHT);
        for (what, l) in [("first", first), ("one", one), ("there", there)] {
            assert!(
                (right * 9 / 10..right * 12 / 10).contains(&l),
                "{what}: {l}"
            );
        }
        assert!((right * 13 / 10..right * 17 / 10).contains(&both), "{both}");
        assert!(
            n > 450 && over + kept > 340 && moved > 270,
            "gaps: {n} {over} {kept} {moved}"
        );
    }

    /// The same with a program in between that takes in all that plays, as
    /// EasyEffects does: what an app plays into it is still sent, theirs isn't.
    #[test]
    #[ignore]
    fn sound_played_here_isnt_sent_back_through_effects() {
        sink("test.speakers");
        let mut fx = Command::new("pw-loopback")
            .args([
                "--capture-props",
                "{ media.class=Audio/Sink node.name=test.effects audio.position=[FL FR] }",
            ])
            .args([
                "--playback-props",
                "{ node.name=test.effects.out audio.position=[FL FR] target.object=test.speakers }",
            ])
            .spawn()
            .expect("pw-loopback");
        number("test.effects");
        let mut theirs =
            (SoundSystem::pipewire().open_speakers)("lantern_link.play.test", "Lantern Link: test")
                .expect("speakers");
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let feed = std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                theirs.push(&[WRONG; BLOCK_SAMPLES]);
                std::thread::sleep(ms(5));
            }
        });
        let own = number("lantern_link.play.test");
        run("wpctl", &["set-default", &number("test.speakers")]);
        run("pw-metadata", &[&own, "target.object", "test.effects"]);
        std::thread::sleep(ms(1_000));
        let mut ear = Ear::new(InKind::Others);
        let (_, alone) = ear.hear(2_000);
        let heard = record_monitor("test.speakers", 1_000);
        let music = play(Some("test.effects"), RIGHT);
        let _ = ear.hear(1_500);
        let (n, with) = ear.hear(1_500);
        let links = run("pw-link", &["-l"]);
        drop(music);
        stop.store(true, Ordering::Relaxed);
        let _ = (feed.join(), fx.kill(), fx.wait());
        println!("LIVE effects: alone {alone}, on the speakers {heard}, music {n} blocks {with}");
        assert!(heard > LIMIT, "not through the effects: {heard}\n{links}");
        assert!(alone < 50, "sent back: {alone}\n{links}");
        let right = i32::from(RIGHT);
        assert!(
            n > 270 && (right * 9 / 10..right * 12 / 10).contains(&with),
            "{n} {with}\n{links}"
        );
    }

    /// Link's own device for another PC as the PC's main output: theirs would
    /// play into it. Nothing passes then, and the engine is told.
    #[test]
    #[ignore]
    fn sound_played_here_never_goes_into_links_own_device() {
        sink("test.speakers");
        sink("test.others");
        let mut ear = Ear::new(InKind::Apps("lantern_link.to.test".into(), "to".into()));
        let _ = ear.hear(500);
        run("wpctl", &["set-default", &number("lantern_link.to.test")]);
        let mut theirs =
            (SoundSystem::pipewire().open_speakers)("lantern_link.play.test", "Lantern Link: test")
                .expect("speakers");
        let (mut held, mut most) = (None, 0);
        for _ in 0..400 {
            theirs.push(&[WRONG; BLOCK_SAMPLES]);
            most = most.max(ear.hear(5).1);
            held = held.or(ear
                .s
                .as_ref()
                .and_then(|s| s.held())
                .filter(|h| *h == Held::Ours));
        }
        println!("LIVE own device: {most}, {held:?}");
        assert!(
            most < 50 && held == Some(Held::Ours),
            "{}",
            run("pw-link", &["-l"])
        );
    }

    #[test]
    #[ignore]
    fn everything_you_hear_is_never_a_microphone() {
        let _mic = mic("test.mic", WRONG);
        sink("test.speakers");
        let mut ear = Ear::new(InKind::All);
        let (n, quiet) = ear.hear(1_500);
        run(
            "pw-metadata",
            &[
                &number("lantern_link.send"),
                "target.node",
                &number("test.mic"),
            ],
        );
        let (_, moved) = ear.hear(2_500);
        println!("LIVE {n} blocks, loudest {quiet}; pointed at a mic: {moved}");
        assert!(
            n > 100 && quiet < 50 && moved < 50,
            "heard the mic: {quiet} {moved}"
        );
    }

    /// Sound that plays on the speakers doesn't go to the other PC because
    /// they were unplugged. What was pointed at Lantern Link still does.
    #[test]
    #[ignore]
    fn the_device_for_apps_never_gets_everything_by_itself() {
        sink("test.speakers");
        let own = "lantern_link.to.test";
        let mut ear = Ear::new(InKind::Apps(own.into(), "Lantern Link: to test".into()));
        number(own);
        let music = play(None, WRONG);
        let (_, before) = ear.hear(1_500);
        run("pw-cli", &["destroy", &number("test.speakers")]);
        let (_, after) = ear.hear(2_000);
        let how = run("pw-metadata", &["0"]) + &run("pw-link", &["-l"]);
        let chosen = play(Some(own), RIGHT);
        let (_, picked) = ear.hear(2_000);
        // Speakers again, and gone again while that app plays: nothing
        // changes for it.
        sink("test.speakers");
        ear.hear(500);
        let (_, back) = ear.hear(1_500);
        run("pw-cli", &["destroy", &number("test.speakers")]);
        ear.hear(500);
        let (_, stays) = ear.hear(2_000);
        // The silent one goes only once there are two others.
        sink("test.speakers");
        let (_, again) = ear.hear(500);
        sink("test.headset");
        let (_, more) = ear.hear(3_500);
        let left = run("pw-cli", &["ls", "Node"]).contains(NO_SPEAKERS.0);
        assert!(before.max(after) < 50, "heard what nobody pointed at it");
        for (what, n) in [
            ("picked", picked),
            ("back", back),
            ("stays", stays),
            ("again", again),
            ("more", more),
        ] {
            assert!((1_000..LIMIT).contains(&n), "{what}: {n}");
        }
        drop(chosen);
        // Picked as the PC's output, it gets everything, as asked for.
        run(
            "pw-metadata",
            &[
                "0",
                "default.configured.audio.sink",
                &format!("{{\"name\":\"{own}\"}}"),
                "Spa:String:JSON",
            ],
        );
        let (_, all) = ear.hear(2_000);
        drop(music);
        println!(
            "LIVE speakers there {before}, unplugged {after}, one app pointed at it {picked}, speakers back {back}, gone {stays}, back {again}, two {more}, picked for all {all}, still silent one {left}, opened {}\n{how}",
            ear.opened
        );
        assert!(!left && all > LIMIT && ear.opened == 1);
    }

    /// The same for what the other PC sends: on a PC without a microphone it
    /// isn't the microphone of every app.
    #[test]
    #[ignore]
    fn what_comes_in_is_never_the_microphone_by_itself() {
        let own = "lantern_link.from.test";
        let _from = mic(own, RIGHT);
        number(own);
        std::thread::sleep(ms(700));
        let (stray, picked) = std::thread::scope(|s| {
            let stray = s.spawn(|| record(None, 2_500));
            let picked = record(Some(own), 2_500);
            (stray.join().unwrap(), picked)
        });
        let how = run("pw-metadata", &["0"]) + &run("pw-link", &["-l"]);
        println!(
            "LIVE an app with no choice made hears {stray}, one pointed at it {picked}\n{how}"
        );
        assert!(stray < 50 && (1_000..LIMIT).contains(&picked));
        // Another microphone goes while an app records Lantern Link's.
        let other = plain_mic("test.mic", 0);
        std::thread::sleep(ms(300));
        let long = std::thread::spawn(|| recorded(Some("lantern_link.from.test"), 4_000));
        std::thread::sleep(ms(1_500));
        drop(other);
        let all = long.join().unwrap();
        let end = loudest(&all[all.len() - all.len() / 4..]);
        println!("LIVE another mic went, the app hears {end}");
        assert!((1_000..LIMIT).contains(&end));
    }

    /// The PC's sound settings stay readable for every program, however
    /// often sound opens and closes, and devices come and go.
    #[test]
    #[ignore]
    fn sound_settings_never_freeze() {
        sink("test.speakers");
        let _mic = plain_mic("test.mic", 0);
        let from = Instant::now();
        let mut rounds = 0;
        while from.elapsed() < ms(12_000) {
            let _virtual = through(
                "media.class=Audio/Sink node.name=test.virtual",
                "node.name=test.virtual.out",
                "test.virtual",
            );
            let _filter = through(
                "node.name=test.filter.in",
                "media.class=Audio/Source node.name=test.filter",
                "test.filter",
            );
            main_device("sink", "test.virtual");
            main_device("source", "test.filter");
            let _from = mic("lantern_link.from.test", 0);
            let ears: Vec<_> = (0..4)
                .map(|i| {
                    std::thread::spawn(move || {
                        let kind = match i {
                            0 => InKind::Apps("lantern_link.to.test".into(), "to".into()),
                            1 => InKind::Mic("test.mic".into()),
                            _ => InKind::All,
                        };
                        std::thread::sleep(ms(rounds * 13 % 50 + i * 7));
                        Ear::new(kind).hear(700);
                    })
                })
                .collect();
            for e in ears {
                e.join().unwrap();
            }
            let mut ask = Command::new("timeout");
            ask.args(["4", "pw-metadata", "0"]).stdout(Stdio::null());
            let ok = ask.status().is_ok_and(|s| s.success());
            assert!(ok, "the settings are frozen after {rounds} rounds");
            rounds += 1;
        }
        println!("LIVE {rounds} rounds");
    }

    /// Sound that's still on its way when a stream closes isn't handed to
    /// what's gone by then. (With MALLOC_PERTURB_ set, that ends the program
    /// for sure, not only now and then.)
    #[test]
    #[ignore]
    fn closing_while_sound_comes_is_safe() {
        sink("test.speakers");
        let _mic = mic("test.mic", RIGHT);
        let at_once: Vec<_> = (0..4)
            .map(|i| {
                std::thread::spawn(move || {
                    let from = Instant::now();
                    let mut n = 0u64;
                    while from.elapsed() < ms(12_000) {
                        let name = format!("lantern_link.to.test{i}");
                        let kind = match i {
                            0 => InKind::Apps(name, "to".into()),
                            1 => InKind::All,
                            _ => InKind::Mic("test.mic".into()),
                        };
                        Ear::new(kind).hear(60 + (n * 7 + i * 3) % 40);
                        n += 1;
                    }
                    n
                })
            })
            .collect();
        let n: u64 = at_once.into_iter().map(|t| t.join().unwrap()).sum();
        println!("LIVE {n} times");
    }

    /// A capture that can't see any more what it's joined to ends, and the
    /// next one is right again.
    #[test]
    #[ignore]
    fn a_capture_that_cant_check_ends_at_once() {
        let _picked = plain_mic("test.picked", RIGHT);
        let _other = plain_mic("test.other", WRONG);
        let mut ear = Ear::new(InKind::Mic("test.picked".into()));
        assert!(ear.until_loud(5_000).is_some());
        // Its other connection is cut off.
        let node = run("pw-cli", &["info", &number("lantern_link.send")]);
        let owner = node.lines().find_map(|l| l.split("client.id = \"").nth(1));
        let owner = owner
            .expect("its program")
            .trim_end_matches('"')
            .to_string();
        let me = format!("pipewire.sec.pid = \"{}\"", std::process::id());
        let mut id = String::new();
        let mut cut = 0;
        for l in run("pw-cli", &["ls", "Client"]).lines().map(str::trim) {
            if let Some(r) = l.strip_prefix("id ") {
                id = r.split(',').next().unwrap_or("").into();
            } else if l == me && id != owner {
                run("pw-cli", &["destroy", &id]);
                cut += 1;
            }
        }
        join_any("test.other", "lantern_link.send");
        let (_, most) = ear.hear(1_500);
        let (_, back) = ear.hear(1_500);
        println!(
            "LIVE cut {cut}, then {most}, opened {}, again {back}",
            ear.opened
        );
        assert!(cut > 0 && most < LIMIT && ear.opened > 1);
        assert!((1_000..LIMIT).contains(&back));
    }
    /// The same as `join`, where it may have gone already.
    fn join_any(from: &str, to: &str) {
        for ch in ["FL", "FR"] {
            let (o, i) = (format!("{from}:capture_{ch}"), format!("{to}:input_{ch}"));
            run("pw-link", &[&o, &i]);
        }
    }

    /// Without speakers nobody hears anything here, so there's nothing to
    /// send as "Everything you hear", also while a silent device stands in.
    #[test]
    #[ignore]
    fn everything_you_hear_is_nothing_without_speakers() {
        let mut apps = Ear::new(InKind::Apps("lantern_link.to.test".into(), "to".into()));
        number("lantern_link.to.test");
        apps.hear(500);
        number(NO_SPEAKERS.0);
        let _music = play(None, WRONG);
        apps.hear(500);
        let mut all = Ear::new(InKind::All);
        let (mut most, from) = (0, Instant::now());
        while from.elapsed() < ms(4_000) {
            apps.hear(10);
            most = most.max(all.hear(10).1);
        }
        let held = all.s.as_ref().and_then(|s| s.held());
        println!("LIVE no speakers: {most}, {held:?}, opened {}", all.opened);
        assert!(most < 50 && held == Some(Held::Nothing));
    }

    /// A device that plays on all outputs at once takes in new ones by
    /// itself: nobody picked Lantern Link's for that.
    #[test]
    #[ignore]
    fn a_combined_output_doesnt_pick_it() {
        sink("test.speakers");
        let conf = "{ combine.mode=sink node.name=test.all node.description=all combine.props={ audio.position=[FL FR] } stream.rules=[ { matches=[ { media.class=\"Audio/Sink\" } ] actions={ create-stream={ } } } ] }";
        let mut c = Command::new("pw-cli")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .expect("pw-cli");
        let mut say = c.stdin.take().unwrap();
        let _ = writeln!(say, "load-module libpipewire-module-combine-stream {conf}");
        number("test.all");
        let _music = play(Some("test.all"), WRONG);
        std::thread::sleep(ms(500));
        let own = "lantern_link.to.test";
        let mut ear = Ear::new(InKind::Apps(own.into(), "to test".into()));
        number(own);
        let (_, most) = ear.hear(3_000);
        let links = run("pw-link", &["-l"]);
        let joined = links.split("lantern_link.to.test:").count() > 1 && links.contains("test.all");
        let held = ear.s.as_ref().and_then(|s| s.held());
        drop(say);
        let _ = (c.kill(), c.wait());
        println!("LIVE a combined output: {most}, joined {joined}, {held:?}");
        assert!(joined && most < 50 && held == Some(Held::Wrong));
    }

    /// An app that joins itself to whatever is the main output, as some sound
    /// effects do, isn't a person's choice.
    #[test]
    #[ignore]
    fn an_app_that_joins_itself_isnt_picked() {
        sink("test.speakers");
        let own = "lantern_link.to.test";
        let mut ear = Ear::new(InKind::Apps(own.into(), "to test".into()));
        let to = number(own);
        let _app = plain_mic("test.app", WRONG);
        ear.hear(500);
        let mut c = Command::new("pw-cli")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .expect("pw-cli");
        let mut say = c.stdin.take().unwrap();
        let _ = writeln!(say, "create-link {} 0 {to} 0", number("test.app"));
        let (_, most) = ear.hear(2_000);
        let joined = run("pw-link", &["-l"]).contains("test.app:");
        drop(say);
        let _ = (c.kill(), c.wait());
        println!("LIVE an app that joins itself: {most}, joined {joined}");
        assert!(joined && most < 50);
    }

    /// As the PC's sound settings do when the person picks a main device.
    fn main_device(kind: &str, name: &str) {
        let key = format!("default.configured.audio.{kind}");
        let v = format!("{{\"name\":\"{name}\"}}");
        run("pw-metadata", &["0", &key, &v, "Spa:String:JSON"]);
    }

    /// A virtual device, as noise removal and equalizers make.
    struct Virtual(std::process::Child);
    impl Drop for Virtual {
        fn drop(&mut self) {
            let _ = (self.0.kill(), self.0.wait());
        }
    }
    fn through(ins: &str, outs: &str, name: &str) -> Virtual {
        let c = Command::new("pw-loopback")
            .args(["--capture-props", ins, "--playback-props", outs])
            .spawn()
            .expect("pw-loopback");
        number(name);
        Virtual(c)
    }

    /// A virtual device stays the main one when the real one behind it goes:
    /// what it gives isn't sent, nor is what comes in every app's microphone.
    #[test]
    #[ignore]
    fn a_virtual_main_device_passes_nothing_on() {
        sink("test.speakers");
        let headset = mic("test.headset", 0);
        let _out = through(
            "media.class=Audio/Sink node.name=test.virtual",
            "node.name=test.virtual.out",
            "test.virtual",
        );
        let _in = through(
            "node.name=test.filter.in",
            "media.class=Audio/Source node.name=test.filter",
            "test.filter",
        );
        main_device("sink", "test.virtual");
        main_device("source", "test.filter");
        let (to, from) = ("lantern_link.to.test", "lantern_link.from.test");
        let mut ear = Ear::new(InKind::Apps(to.into(), "to test".into()));
        let _from = mic(from, WRONG);
        let (_, _) = (number(to), number(from));
        let _music = play(None, WRONG);
        let (_, before) = ear.hear(1_500);
        run("pw-cli", &["destroy", &number("test.speakers")]);
        drop(headset);
        let heard = std::thread::spawn(|| record(None, 4_000));
        let (_, after) = ear.hear(4_000);
        let heard = heard.join().unwrap();
        // One app pointed at it is still sent.
        let chosen = play(Some(to), RIGHT);
        let (_, picked) = ear.hear(2_500);
        drop(chosen);
        println!(
            "LIVE there {before}, unplugged {after}, an app's microphone {heard}, one app pointed at it {picked}"
        );
        assert!(before < 50 && after < 50 && heard < 50);
        assert!((1_000..LIMIT).contains(&picked));
    }

    /// Lantern Link was the main output once, and the system goes back to it
    /// though there are speakers: only the app pointed at it is ever sent.
    #[test]
    #[ignore]
    fn an_earlier_main_output_isnt_picked_again_by_itself() {
        sink("test.speakers");
        sink("test.headset");
        let own = "lantern_link.to.test";
        let mut ear = Ear::new(InKind::Apps(own.into(), "to test".into()));
        number(own);
        ear.hear(500);
        main_device("sink", own);
        ear.hear(1_000);
        main_device("sink", "test.headset");
        ear.hear(1_000);
        let _chosen = play(Some(own), RIGHT);
        let (_, before) = ear.hear(1_500);
        run("pw-cli", &["destroy", &number("test.headset")]);
        ear.hear(1_000);
        let (_, after) = ear.hear(2_000);
        let music = play(None, WRONG);
        let (_, both) = ear.hear(3_000);
        drop(music);
        println!("LIVE one app {before}, the headset gone {after}, music too {both}");
        assert!((1_000..LIMIT).contains(&before) && (1_000..LIMIT).contains(&after));
        assert!(both < LIMIT, "everything was sent");
    }

    /// What sound settings remember of another capture, or an app that moves
    /// this one, doesn't change what "Everything you hear" is.
    #[test]
    #[ignore]
    fn everything_you_hear_is_the_main_output_and_no_other() {
        sink("test.speakers");
        sink("test.mix");
        sink("test.private");
        main_device("sink", "test.speakers");
        let _mic = mic("test.mic", WRONG);
        // (Steadier than an app here: pw-cat stalls when outputs that shared
        // a clock are parted.)
        let _tones = [
            ("test.tone", RIGHT, "test.speakers"),
            ("test.noise", WRONG, "test.private"),
        ]
        .map(|(name, peak, to)| {
            let m = mic(name, peak);
            number(name);
            join(name, to, true);
            m
        });
        // Another capture was moved to the private one, and that's kept.
        let mut mix = Ear::new(InKind::Mix("test.mix".into()));
        mix.hear(1_000);
        let private = number("test.private");
        run(
            "pw-metadata",
            &[&number("lantern_link.send"), "target.node", &private],
        );
        let (_, moved) = mix.hear(1_000);
        drop(mix);
        std::thread::sleep(ms(1_300));
        let mut all = Ear::new(InKind::All);
        assert!(all.until_loud(4_000).is_some());
        let (_, first) = all.hear(1_000);
        // Moved itself, to another output and to a microphone: it goes back.
        let mut worst = 0;
        for to in ["test.private", "test.mic"] {
            run(
                "pw-metadata",
                &[&number("lantern_link.send"), "target.node", &number(to)],
            );
            worst = worst.max(all.hear(1_500).1);
            let (n, back) = all.hear(1_500);
            assert!(
                n > 200 && back > 1_000,
                "{to}: it doesn't come back: {n} {back}"
            );
            worst = worst.max(back);
        }
        // The main output changes: it follows.
        main_device("sink", "test.private");
        let follows = all.until_loud(4_000);
        let (_, other) = all.hear(1_500);
        // No output at all, and one again.
        for n in ["test.private", "test.mix", "test.speakers"] {
            run("pw-cli", &["destroy", &number(n)]);
        }
        let (_, none) = all.hear(3_000);
        println!(
            "LIVE mix {moved}, everything {first}, moved {worst}, another main output {follows:?} {other}, none {none} {:?}",
            all.s.as_ref().and_then(|s| s.held())
        );
        assert!(moved < 50 && first < LIMIT && worst < LIMIT && other > LIMIT);
    }

    /// A picked microphone may come through noise removal, as long as that
    /// hears nothing else. And what a person joins with a patch bay goes.
    #[test]
    #[ignore]
    fn a_filter_on_the_picked_mic_passes_until_it_hears_another() {
        let _picked = mic("test.picked", RIGHT);
        let _other = mic("test.other", WRONG);
        main_device("source", "test.picked");
        let _filter = through(
            "node.name=test.clean.in target.object=test.picked",
            "media.class=Audio/Source node.name=test.clean",
            "test.clean",
        );
        let mut ear = Ear::new(InKind::Mic("test.picked".into()));
        assert!(ear.until_loud(5_000).is_some());
        join("test.clean", "lantern_link.send", true);
        join("test.picked", "lantern_link.send", false);
        ear.hear(300);
        let (n, clean) = ear.hear(1_500);
        assert_eq!(ear.opened, 1);
        join("test.other", "test.clean.in", true);
        ear.hear(20);
        let (_, dirty) = ear.hear(1_500);
        let mut to = Ear::new(InKind::Apps(
            "lantern_link.to.test".into(),
            "to test".into(),
        ));
        number("lantern_link.to.test");
        to.hear(300);
        join("test.picked", "lantern_link.to.test", true);
        let hand = to.until_loud(3_000);
        println!(
            "LIVE through the filter {clean}, hearing another too {dirty}, joined by hand {hand:?}"
        );
        assert!(n > 200 && (1_000..LIMIT).contains(&clean) && dirty < 50 && hand.is_some());
    }
}
