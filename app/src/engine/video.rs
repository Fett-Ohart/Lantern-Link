// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The engine's video part: what this PC shows to each paired PC, and what
//! it watches from them. See docs/VIDEO.md.
//!
//! - Showing starts only when the person picks something and presses Show,
//!   and never by itself: not after a restart, and not because the other PC
//!   asks. Pausing the PC, turning its kind of linking off or removing it
//!   stops it.
//! - The other PC sees nothing until someone there presses Watch.

use super::*;
use crate::video::{CameraOut, Open, OpenOut, Quality, Things, VideoSystem, what_from_key};
use lantern_link::video::{AV1, VP9, What};
use lantern_video::card::{Card, Helper};
use lantern_video::live::{SendState, Sending, Shot, Showing, Trouble, top_speed};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

/// Starting speeds in bits a second: careful over the internet, where the
/// way out of a home is often narrow. Both find their own level in seconds.
const START_HOME: u32 = 14_000_000;
const START_AWAY: u32 = 3_000_000;
/// The most sent to another home, whatever the picture.
const MOST_AWAY: u32 = 25_000_000;
/// The last picture goes this long after the other PC stopped showing it.
/// Shorter than starting something else takes, which needs Watch again.
const LINGER_US: u64 = 200_000;
/// Video goes on by itself only after a break shorter than this. After a
/// longer one (a PC went elsewhere) someone presses again.
const BREAK_US: u64 = 120_000_000;
/// The same after this PC slept, however short: nobody may be looking at it
/// any more. (A second or so is only the two clocks being read apart.)
const SLEPT_US: i64 = 5_000_000;
/// Least time a screen or camera rests once nobody watches it, so a watcher
/// that comes and goes can't make its light flicker.
const REST_US: u64 = 1_500_000;
/// The list of what can be shown is kept fresh this long after the window
/// last asked for it, and read again this often meanwhile.
const LIST_FOR_US: u64 = 5_000_000;
const LIST_AGAIN_US: u64 = 1_500_000;
/// How long closing the app waits for a camera or screen to let go.
const LEAVING: Duration = Duration::from_secs(3);

/// What's shown to one PC.
struct Out {
    sending: Sending,
    what: What,
    /// Its id from the list; empty when the desktop asked.
    thing: String,
    /// What to call it in this PC's own window, and nowhere else.
    words: String,
    quality: Quality,
    /// When the other PC was last there.
    seen: u64,
    /// When nobody watched it last, and whether it's read now.
    unwatched: u64,
    wanted: bool,
}

/// "screen 2 (right)", "the window "Budget"", "your camera": what is shown,
/// so the person sees at once when it's the wrong one. `label` is its name in
/// the list, "" when the desktop asked.
fn words(what: What, label: &str) -> String {
    let short = |s: &str| {
        // The number that tells it apart stays.
        let is_number = |n: &str| n.strip_suffix(')').is_some_and(|n| n.parse::<u8>().is_ok());
        let (name, n) = match s.rfind(" (") {
            Some(i) if is_number(&s[i + 2..]) => s.split_at(i),
            _ => (s, ""),
        };
        if name.chars().count() > 44 {
            let start: String = name.chars().take(42).collect();
            format!("{}...{n}", start.trim_end())
        } else {
            s.to_string()
        }
    };
    match what {
        What::Screen => match label.strip_prefix("Screen ") {
            Some(n) => format!("screen {}", n.rsplit_once(", ").map_or(n, |(n, _)| n)),
            None => "your screen".into(),
        },
        What::Window if label.is_empty() => "a window".into(),
        What::Window => format!("the window \"{}\"", short(label)),
        What::Camera if label.is_empty() => "your camera".into(),
        What::Camera => format!("your camera \"{}\"", short(label)),
    }
}

/// Number the ones with the same name, always the same way round.
fn tell_apart(list: &mut [crate::video::Thing]) {
    for i in 0..list.len() {
        let same: Vec<_> = (0..list.len())
            .filter(|j| list[*j].label == list[i].label)
            .collect();
        if same.len() > 1 {
            let mut by_id = same;
            by_id.sort_by(|a, b| list[*a].id.cmp(&list[*b].id));
            for (n, j) in by_id.into_iter().enumerate() {
                list[j].label += &format!(" ({})", n + 1);
            }
        }
    }
}

/// What's watched from one PC.
struct In {
    showing: Arc<Showing>,
    /// When the other PC last offered something.
    offered: u64,
    /// What it was when Watch was pressed.
    what: Option<What>,
    /// The device other apps can pick, where this system has such a thing.
    camera: Option<Feed>,
    /// When the other PC was last there.
    seen: u64,
}

/// Pictures for the window, by PC. Kept apart from the engine's own state,
/// so drawing never waits for it.
pub type Watched = Arc<Mutex<HashMap<LinkId, Arc<Showing>>>>;

/// A graphics card's driver runs inside this app, and a bad one could take
/// it down. A file is there while the card is first tried; when it's still
/// there at the next start, the card is switched off and the person told.
struct Watchful {
    card: Box<dyn Card>,
    trying: Option<PathBuf>,
}

impl Card for Watchful {
    fn packer(
        &self,
        w: usize,
        h: usize,
        fps: u32,
        bps: u32,
        text: bool,
    ) -> Result<Box<dyn lantern_video::Packer>, String> {
        self.card.packer(w, h, fps, bps, text)
    }

    fn there(&self) -> bool {
        self.card.there()
    }

    fn trying(&self, begins: bool) {
        self.card.trying(begins);
        if let Some(f) = &self.trying {
            let _ = if begins {
                std::fs::write(f, "")
            } else {
                std::fs::remove_file(f)
            };
        }
    }
}

pub(super) struct Video {
    /// The graphics card, where there may be one.
    pub(super) card: Option<Arc<Helper>>,
    /// Why it was switched off, until the person sets the switch.
    pub(super) card_note: String,
    open: Open,
    open_out: Option<Arc<Mutex<OpenOut>>>,
    ask: std::sync::mpsc::Sender<()>,
    answers: Receiver<Things>,
    asked: bool,
    listed: u64,
    list_until: u64,
    things: Option<Things>,
    out: HashMap<LinkId, Out>,
    into: HashMap<LinkId, In>,
    /// Why showing to a PC ended, until the next start.
    notes: HashMap<LinkId, String>,
    pub(super) watched: Watched,
    /// How long this PC had slept in all when the engine last looked.
    pub(super) slept: i64,
    /// Whether this PC shows this person's desktop, not another one's
    /// (Switch user), when it was last looked at, and how that's asked.
    in_front: bool,
    looked: u64,
    pub(super) ask_front: fn() -> bool,
    /// Captures being closed (a desktop or camera may take a moment).
    leaving: Vec<std::thread::JoinHandle<()>>,
}

impl Video {
    pub(super) fn new(
        system: VideoSystem,
        dir: Option<&Path>,
        settings: &mut Settings,
        may_save: bool,
    ) -> Video {
        let trying = dir.map(|d| d.join("trying-graphics-card"));
        let mut card_note = String::new();
        if trying.as_ref().is_some_and(|f| f.exists()) {
            settings.video_card = false;
            card_note = "Lantern Link closed by itself while it tried the graphics card last time, so the card is off. Video works without it.".into();
            // Saved before the file goes, so it stays off.
            // Settings that couldn't be read are never written over: then the
            // file stays, and says the same next time.
            if let Some(d) = dir
                && may_save
                && write_private(&d.join("settings.json"), &settings.to_json()).is_ok()
            {
                let _ = trying.as_ref().map(std::fs::remove_file);
            }
        }
        let card = system
            .card
            .map(|card| Helper::new(Box::new(Watchful { card, trying })));
        let (ask, asked) = channel::<()>();
        let (answer, answers) = channel::<Things>();
        let mut list = system.list;
        let _ = std::thread::Builder::new()
            .name("lantern-link-screens".into())
            .spawn(move || {
                while asked.recv().is_ok() {
                    if answer.send(list()).is_err() {
                        break;
                    }
                }
            });
        Video {
            card,
            card_note,
            open: system.open,
            open_out: system.open_out.map(|o| Arc::new(Mutex::new(o))),
            ask,
            answers,
            asked: false,
            listed: 0,
            list_until: 0,
            things: None,
            out: HashMap::new(),
            into: HashMap::new(),
            notes: HashMap::new(),
            watched: Watched::default(),
            slept: slept_us() as i64,
            in_front: true,
            looked: 0,
            ask_front: in_front,
            leaving: Vec::new(),
        }
    }

    /// Close a capture without holding up sound: some take a moment.
    fn retire(&mut self, thing: impl Send + 'static) {
        self.leaving.retain(|t| !t.is_finished());
        if let Ok(t) = std::thread::Builder::new()
            .name("lantern-link-close".into())
            .spawn(move || drop(thing))
        {
            self.leaving.push(t);
        }
    }

    fn stop_out(&mut self, id: LinkId) {
        if let Some(o) = self.out.remove(&id) {
            self.retire(o.sending);
        }
    }

    fn stop_in(&mut self, id: LinkId) {
        if let Some(i) = self.into.remove(&id) {
            self.watched
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            self.retire((i.showing, i.camera));
        }
    }

    /// Everything stops, and is waited for, but not forever: a camera that
    /// hangs must not keep the app from closing.
    pub(super) fn finish(&mut self) {
        if let Some(c) = &self.card {
            c.leave();
        }
        for id in self.out.keys().copied().collect::<Vec<_>>() {
            self.stop_out(id);
        }
        for id in self.into.keys().copied().collect::<Vec<_>>() {
            self.stop_in(id);
        }
        let until = Instant::now() + LEAVING;
        for t in self.leaving.drain(..) {
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
        if let Some(c) = &self.card {
            c.left(until);
        }
    }

    /// The next thing opened fails, with this reason.
    #[cfg(test)]
    pub(super) fn fail_next(&mut self, why: &str) {
        let why = why.to_string();
        self.open = Box::new(move |_, _| {
            let why = why.clone();
            Box::new(move |_| Err(Trouble::Why(why)))
        });
    }

    /// Test helper: as if every PC was last there this much earlier.
    #[cfg(test)]
    pub(super) fn look_back(&mut self, us: u64) {
        for o in self.out.values_mut() {
            o.seen = o.seen.saturating_sub(us);
        }
    }

    /// Test helper: whether anything is being read to show.
    #[cfg(test)]
    pub(super) fn reads(&self) -> bool {
        self.out.values().any(|o| o.sending.wanted())
    }

    /// This PC shows something to someone, or waits for a Watch there.
    pub(super) fn shows(&self) -> bool {
        !self.out.is_empty()
    }

    /// Something is being shown or watched, so the engine looks often.
    pub(super) fn live(&self) -> bool {
        !self.out.is_empty() || !self.into.is_empty()
    }
}

/// How long this PC has slept since it was started (µs), told by two of the
/// system's clocks: one stands still during sleep, the other doesn't.
#[cfg(unix)]
fn slept_us() -> u64 {
    unsafe extern "C" {
        fn clock_gettime(clock: i32, t: *mut [i64; 2]) -> i32;
    }
    let read = |clock| {
        let mut t = [0i64; 2];
        // SAFETY: a timespec is two 64-bit numbers on every PC this runs on.
        unsafe { clock_gettime(clock, &mut t) };
        t[0] as u64 * 1_000_000 + t[1] as u64 / 1000
    };
    // CLOCK_BOOTTIME and CLOCK_MONOTONIC.
    let all = read(7);
    all.saturating_sub(read(1))
}

#[cfg(windows)]
fn slept_us() -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount64() -> u64;
        fn QueryUnbiasedInterruptTime(t: *mut u64) -> i32;
    }
    let mut awake = 0;
    // SAFETY: plain questions; milliseconds with sleep, and 100 ns steps
    // without.
    unsafe {
        let all = GetTickCount64() * 1000;
        if QueryUnbiasedInterruptTime(&mut awake) == 0 {
            return 0;
        }
        all.saturating_sub(awake / 10)
    }
}

/// Whether this person's desktop is the one on the screen. True when that
/// can't be told.
#[cfg(unix)]
fn in_front() -> bool {
    use std::ffi::{c_char, c_int, c_void};
    use std::sync::OnceLock;
    type Sessions = unsafe extern "C" fn(u32, c_int, *mut *mut *mut c_char) -> c_int;
    type Seat = unsafe extern "C" fn(*const c_char, *mut *mut c_char) -> c_int;
    type Active = unsafe extern "C" fn(*const c_char) -> c_int;
    unsafe extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
        fn getuid() -> u32;
        fn free(p: *mut c_void);
    }
    static ASK: OnceLock<Option<(Sessions, Seat, Active)>> = OnceLock::new();
    // SAFETY: systemd's own library, and functions of it with these shapes
    // (sd-login's manual pages). They never go away.
    let ask = ASK.get_or_init(|| unsafe {
        let lib = dlopen(c"libsystemd.so.0".as_ptr(), 2);
        if lib.is_null() {
            return None;
        }
        let get = |name: &std::ffi::CStr| {
            let f = dlsym(lib, name.as_ptr());
            (!f.is_null()).then_some(f)
        };
        Some((
            std::mem::transmute::<*mut c_void, Sessions>(get(c"sd_uid_get_sessions")?),
            std::mem::transmute::<*mut c_void, Seat>(get(c"sd_session_get_seat")?),
            std::mem::transmute::<*mut c_void, Active>(get(c"sd_session_is_active")?),
        ))
    });
    let Some((sessions, seat, active)) = ask else {
        return true;
    };
    let mut list = std::ptr::null_mut();
    let (mut at_a_screen, mut front) = (false, false);
    // SAFETY: this person's sessions, as a list of `n` texts that are given
    // back. Only the ones at a screen count: others, for programs in the
    // background or over the network, are always called active.
    unsafe {
        let n = sessions(getuid(), 0, &mut list);
        for i in 0..n.max(0) as usize {
            let s = *list.add(i);
            let mut name = std::ptr::null_mut();
            let seated = seat(s, &mut name) >= 0 && !name.is_null();
            free(name.cast());
            if seated {
                at_a_screen = true;
                front |= active(s) != 0;
            }
            free(s.cast());
        }
        if n >= 0 {
            free(list.cast());
        }
    }
    front || !at_a_screen
}

#[cfg(windows)]
fn in_front() -> bool {
    use std::ffi::c_void;
    #[link(name = "wtsapi32")]
    unsafe extern "system" {
        fn WTSQuerySessionInformationW(
            server: *mut c_void,
            session: u32,
            what: i32,
            out: *mut *mut i32,
            bytes: *mut u32,
        ) -> i32;
        fn WTSFreeMemory(p: *mut c_void);
    }
    let (mut p, mut n) = (std::ptr::null_mut(), 0);
    // SAFETY: this session's state (8), a number Windows makes room for and
    // that is given back. 4 is "nobody sees it".
    unsafe {
        if WTSQuerySessionInformationW(std::ptr::null_mut(), u32::MAX, 8, &mut p, &mut n) == 0
            || p.is_null()
        {
            return true;
        }
        let state = if n >= 4 { p.read_unaligned() } else { 0 };
        WTSFreeMemory(p.cast());
        state != 4
    }
}

fn no_video(name: &str) -> String {
    format!(
        "{name} can't show video yet. Update Lantern Link there, and use the Lantern Link app on it, not the one inside Lantern Audio."
    )
}

impl State {
    /// Whether video may go to or come from this PC at all right now.
    fn video_allowed(&self, pc: &SavedPc) -> bool {
        self.kind_on(pc.away) && !pc.paused && pc.mode != Mode::Off
    }

    /// Show something to a paired PC. "" when it started, else why not.
    pub(super) fn video_start(&mut self, id: LinkId, what: &str, thing: &str) -> String {
        let Some(pc) = self.saved.iter().find(|p| p.id() == id).cloned() else {
            return "That PC isn't paired any more.".into();
        };
        let Some(what) = what_from_key(what) else {
            return "Pick a screen, a window or a camera first.".into();
        };
        if !self.online(&pc) {
            return format!("{} isn't on right now.", pc.name);
        }
        if pc.paused {
            return format!("{} is paused. Resume it first.", pc.name);
        }
        if self.link.as_ref().map_or(0, |l| l.peer_video_codecs(id)) & VP9 == 0 {
            return no_video(&pc.name);
        }
        // Only something from the list, or the desktop's own dialog.
        let listed = self.video.things.as_ref().and_then(|t| {
            let (list, asks) = t.of(what);
            let one = list.iter().find(|x| x.id == thing);
            one.map(|x| x.label.clone())
                .or((asks && thing.is_empty()).then(String::new))
        });
        let Some(label) = listed else {
            return "That isn't there any more. Pick it again.".into();
        };
        // A camera gives its pictures to one at a time.
        let same = |o: &Out| what == What::Camera && o.what == what && o.thing == thing;
        if let Some(other) = self
            .video
            .out
            .iter()
            .find(|(i, o)| **i != id && same(o))
            .and_then(|(i, _)| self.saved.iter().find(|p| p.id() == *i))
        {
            return format!(
                "You're already showing that camera to {}. Stop that first.",
                other.name
            );
        }
        self.video.stop_out(id);
        self.video.notes.remove(&id);
        // Names of files are hidden again.
        self.files_seen.clear();
        let seen = self.now();
        let sending = Sending::start(
            (self.video.open)(what, thing),
            pc.video.wish(),
            self.video.card.clone(),
        );
        self.video.out.insert(
            id,
            Out {
                sending,
                what,
                thing: thing.into(),
                words: words(what, &label),
                quality: pc.video,
                seen,
                unwatched: 0,
                wanted: false,
            },
        );
        String::new()
    }

    pub(super) fn video_stop(&mut self, id: LinkId) {
        self.video.stop_out(id);
        self.video.notes.remove(&id);
        if let Some(l) = self.link.as_mut() {
            l.offer_video(id, None);
        }
    }

    /// The app closes (`all`), or linking with some PCs was just switched
    /// off: while they can still be reached, the ones that watch hear that
    /// nothing more comes, so they don't wait for it.
    pub(super) fn video_goodbye(&mut self, all: bool) {
        let gone = |p: &&SavedPc| all || !self.video_allowed(p);
        let ids: Vec<_> = self.saved.iter().filter(gone).map(|p| p.id()).collect();
        if let Some(l) = self.link.as_mut() {
            for id in ids {
                l.withdraw_video(id);
            }
        }
    }

    /// Watch what a paired PC shows, or stop.
    pub(super) fn video_watch(&mut self, id: LinkId, on: bool) -> bool {
        if !on {
            self.video.stop_in(id);
            if let Some(l) = self.link.as_mut() {
                l.set_shows_video(id, false);
            }
            return true;
        }
        let offered = self.link.as_ref().and_then(|l| l.video_offered(id));
        let ok = self
            .saved
            .iter()
            .any(|p| p.id() == id && self.video_allowed(p));
        if offered.is_none() || !ok {
            return false;
        }
        let now = self.now();
        if !self.video.out.contains_key(&id) {
            // What stopped before is old news.
            self.video.notes.remove(&id);
        }
        if !self.video.into.contains_key(&id) {
            let showing = Arc::new(Showing::start());
            let name = self.saved.iter().find(|p| p.id() == id);
            let name = name.map_or("", |p| p.name.as_str());
            let camera = self
                .video
                .open_out
                .as_ref()
                .map(|o| Feed::start(o.clone(), showing.clone(), id, name));
            self.video
                .watched
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, showing.clone());
            self.video.into.insert(
                id,
                In {
                    showing,
                    offered: now,
                    what: offered,
                    camera,
                    seen: now,
                },
            );
        }
        true
    }

    /// What can be shown on this PC. The list is read in the background: the
    /// first answer may say it's still being read.
    pub(super) fn video_things(&mut self) -> Value {
        let now = self.now();
        if now > self.video.list_until {
            // From when it was last open: something else may be there now.
            self.video.things = None;
        }
        self.video.list_until = now + LIST_FOR_US;
        let Some(t) = &self.video.things else {
            return json!({ "ready": false, "asksScreen": false, "asksWindow": false, "screens": [], "windows": [], "cameras": [] });
        };
        let list = |v: &[crate::video::Thing]| -> Vec<Value> {
            v.iter()
                .map(|t| json!({ "id": t.id, "label": t.label }))
                .collect()
        };
        json!({ "ready": true, "asksScreen": t.asks_screen, "asksWindow": t.asks_window,
                "screens": list(&t.screens), "windows": list(&t.windows), "cameras": list(&t.cameras) })
    }

    pub(super) fn move_video(&mut self) {
        let now = self.now();
        self.list_things(now);
        self.move_video_out(now);
        self.move_video_in(now);
    }

    /// This PC slept: what was shown or watched before stays off until
    /// someone presses again. Looked at before anything else each time, so
    /// nothing goes out in between.
    pub(super) fn after_sleep(&mut self) {
        let slept = slept_us() as i64;
        let was = std::mem::replace(&mut self.video.slept, slept);
        if slept.saturating_sub(was) < SLEPT_US {
            return;
        }
        let why = "This PC slept, so the video stopped.";
        for id in self.video.out.keys().copied().collect::<Vec<_>>() {
            self.video_stop(id);
            self.video.notes.insert(id, why.into());
        }
        for id in self.video.into.keys().copied().collect::<Vec<_>>() {
            self.video_watch(id, false);
            self.video.notes.insert(id, why.into());
        }
    }

    /// Someone else uses this PC now, on a desktop of their own. They can't
    /// see that this one shows something, a camera above all, so it stops.
    pub(super) fn after_a_switch(&mut self) {
        let now = self.now();
        if self.video.out.is_empty() || now.saturating_sub(self.video.looked) < 500_000 {
            return;
        }
        self.video.looked = now;
        let was = std::mem::replace(&mut self.video.in_front, (self.video.ask_front)());
        if self.video.in_front || !was {
            return;
        }
        for id in self.video.out.keys().copied().collect::<Vec<_>>() {
            self.video_stop(id);
            let why = "This PC was switched to another person, so the video stopped.";
            self.video.notes.insert(id, why.into());
        }
    }

    fn list_things(&mut self, now: u64) {
        let v = &mut self.video;
        if let Ok(mut t) = v.answers.try_recv() {
            tell_apart(&mut t.windows);
            v.asked = false;
            v.things = Some(t);
        }
        if now < v.list_until && !v.asked && now.saturating_sub(v.listed) >= LIST_AGAIN_US {
            v.listed = now;
            v.asked = v.ask.send(()).is_ok();
        }
    }

    fn move_video_out(&mut self, now: u64) {
        for id in self.video.out.keys().copied().collect::<Vec<_>>() {
            let pc = self.saved.iter().find(|p| p.id() == id).cloned();
            let Some(pc) = pc.filter(|p| self.video_allowed(p)) else {
                self.video_stop(id);
                continue;
            };
            // Closed or switched off there: that isn't a break in the network.
            if self.link.as_ref().is_some_and(|l| l.off_there(id)) {
                self.video_stop(id);
                let why = format!(
                    "Lantern Link was closed or switched off on {}, so the video stopped.",
                    pc.name
                );
                self.video.notes.insert(id, why);
                continue;
            }
            let online = self.online(&pc);
            let o = self.video.out.get_mut(&id).unwrap();
            if online {
                o.seen = now;
            } else if now.saturating_sub(o.seen) > BREAK_US {
                self.video_stop(id);
                let why = format!("{} was away for a while, so the video stopped.", pc.name);
                self.video.notes.insert(id, why);
                continue;
            }
            let state = o.sending.state();
            if let SendState::Ended(why) = state {
                self.video_stop(id);
                if let Trouble::Why(w) = why {
                    self.last_problem = "showing video stopped by itself";
                    self.video.notes.insert(id, w);
                }
                continue;
            }
            if o.quality != pc.video {
                o.quality = pc.video;
                o.sending.set_wish(pc.video.wish());
            }
            let Some(l) = self.link.as_mut() else {
                // Link is down: nobody can watch, so nothing is read.
                o.sending.set_wanted(false);
                o.wanted = false;
                continue;
            };
            l.offer_video(id, (state == SendState::On).then_some(o.what));
            let shows = l.peer_shows_video(id);
            let most = top_speed(o.quality.wish());
            let most = if pc.away { most.min(MOST_AWAY) } else { most };
            if shows && l.video_out(id).is_none() {
                l.start_video(id, if pc.away { START_AWAY } else { START_HOME }, most);
            }
            if let Some(v) = l.video_out(id) {
                v.set_max(most);
                if v.take_key_request() {
                    o.sending.want_key();
                }
                o.sending.set_room(v.bps(), v.backlog_ms());
                o.sending.set_slow(v.watcher_slow());
            }
            let codecs = l.peer_video_codecs(id);
            o.sending.set_codecs(if self.settings.video_card {
                codecs
            } else {
                codecs & !AV1
            });
            // After the speed is known, so it starts right.
            if !shows && o.wanted {
                o.unwatched = now;
            }
            let rested = o.unwatched == 0 || now.saturating_sub(o.unwatched) >= REST_US;
            o.sending.set_wanted(shows && (rested || o.wanted));
            o.wanted = shows && (rested || o.wanted);
            while let Some(mut p) = o.sending.take() {
                p.captured_us = p.captured_us.saturating_add_signed(l.clock_skew_us);
                let _ = l.send_video(id, p);
            }
        }
    }

    fn move_video_in(&mut self, now: u64) {
        for id in self.video.into.keys().copied().collect::<Vec<_>>() {
            let pc = self.saved.iter().find(|p| p.id() == id).cloned();
            let Some(pc) = pc.filter(|p| self.video_allowed(p)) else {
                self.video_watch(id, false);
                continue;
            };
            // It said it was closed or switched off there: that isn't a break
            // in the network, so the window doesn't wait for it.
            if self.link.as_ref().is_some_and(|l| l.off_there(id)) {
                self.video_watch(id, false);
                continue;
            }
            let online = self.online(&pc);
            let i = self.video.into.get_mut(&id).unwrap();
            if online {
                i.seen = now;
            } else if now.saturating_sub(i.seen) > BREAK_US {
                self.video_watch(id, false);
                let why = format!("{} was away for a while, so the video stopped.", pc.name);
                self.video.notes.insert(id, why);
                continue;
            }
            let Some(l) = self.link.as_mut() else {
                continue;
            };
            // While the other PC is gone for a moment, the last picture
            // stays; it goes on by itself once it's back.
            let offered = l.video_offered(id);
            if !online || l.peer_video_codecs(id) == 0 || offered.is_some() {
                i.offered = now;
            }
            if offered.is_some() && offered != i.what {
                // Something else than what Watch was pressed for.
                self.video_watch(id, false);
                continue;
            }
            if now.saturating_sub(i.offered) > LINGER_US {
                self.video_watch(id, false);
                continue;
            }
            l.set_shows_video(id, true);
            let skew = l.clock_skew_us;
            while let Some((p, due)) = l.take_video(id) {
                i.showing.push(p, due.saturating_add_signed(-skew));
            }
            l.set_video_slow(id, i.showing.slow());
            if i.showing.take_broken() {
                l.video_broken(id);
            }
        }
    }

    /// The video part of a paired PC's card.
    pub(super) fn video_snapshot(&self, pc: &SavedPc) -> Value {
        let id = pc.id();
        let l = self.link.as_ref();
        let online = self.online(pc) && !pc.paused;
        let quiet = self.quiet(pc);
        let (mut out, mut what, mut size, mut card) = ("", "", (0, 0, 0, false), false);
        let (mut words, mut hidden, mut whole) = ("", false, (0, 0));
        if let Some(o) = self.video.out.get(&id) {
            what = o.what.key();
            words = &o.words;
            hidden = o.sending.hidden();
            out = match o.sending.state() {
                SendState::On if l.is_some_and(|l| l.peer_shows_video(id)) => "on",
                SendState::On => "waiting",
                _ => "opening",
            };
            if out == "on" {
                size = o.sending.now();
                whole = o.sending.whole();
                card = o.sending.codec() == AV1;
            }
        }
        let offered = l
            .and_then(|l| l.video_offered(id))
            // Still what's watched while that PC is quiet for a moment.
            .or_else(|| self.video.into.get(&id).filter(|_| quiet)?.what)
            .filter(|_| online)
            .map_or("", What::key);
        // A size smaller than the one picked holds all of it already.
        let (long, short) = (whole.0.max(whole.1), whole.0.min(whole.1));
        let enough = short > 0
            && ([720, 1080, 1440].iter())
                .any(|r| *r < pc.video.rows as usize && short <= *r && long <= r * 16 / 9);
        json!({
            "old": online && l.is_some_and(|l| l.peer_is_before_video(id)),
            "can": online && l.map_or(0, |l| l.peer_video_codecs(id)) & VP9 != 0,
            "out": out, "what": what, "words": words, "hidden": hidden, "w": size.0, "h": size.1, "fps": size.2, "less": size.3, "wholeW": whole.0, "wholeH": whole.1, "enough": enough, "card": card,
            "note": self.video.notes.get(&id).cloned().unwrap_or_default(),
            "rows": pc.video.rows, "rate": pc.video.fps, "sharp": pc.video.sharp,
            "offered": offered, "watching": self.video.into.contains_key(&id),
            "camera": self.video.into.get(&id).is_some_and(|i| i.camera.as_ref().is_some_and(Feed::there)),
        })
    }

    /// For Report a problem: kinds, sizes and counts only, never what was
    /// shown or its name.
    pub(super) fn video_report(&self, pc: &SavedPc) -> String {
        let id = pc.id();
        let mut s = String::new();
        let (sent, came) = self
            .link
            .as_ref()
            .map(|l| l.video_stats(id))
            .unwrap_or_default();
        if let Some(o) = self.video.out.get(&id) {
            let (w, h, fps, less) = o.sending.now();
            s += &format!(
                "  Shows it a {}: {w} x {h}, {fps} a second{}{}, {} frames, {} pieces sent again\n",
                o.what.key(),
                if less { " (made smaller)" } else { "" },
                if o.sending.codec() == AV1 {
                    ", AV1 by the graphics card"
                } else {
                    ", VP9"
                },
                sent.frames,
                sent.resent
            );
        }
        if let Some(i) = self.video.into.get(&id) {
            s += &format!(
                "  Watches its video: {} frames came, {} shown ready, {} lost, {} fresh starts\n",
                came.frames,
                i.showing.count(),
                came.lost,
                came.key_asks
            );
        }
        s
    }
}

/// Keeps "Lantern Link: video from ..." showing what comes in, for apps like
/// OBS. The device has the size of the first picture and keeps it. On a
/// thread of its own: copying big pictures must not hold up sound.
struct Feed {
    stop: Arc<AtomicBool>,
    there: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Feed {
    fn start(open: Arc<Mutex<OpenOut>>, showing: Arc<Showing>, id: LinkId, name: &str) -> Feed {
        let (stop, there) = (Arc::<AtomicBool>::default(), Arc::<AtomicBool>::default());
        let (s, t) = (stop.clone(), there.clone());
        let node = format!("lantern_link.video.{}", hex(&id.0[..4]));
        let label = format!("Lantern Link: video from {name}");
        let thread = std::thread::Builder::new()
            .name("lantern-link-camera".into())
            .spawn(move || {
                let mut camera: Option<Box<dyn CameraOut>> = None;
                let (mut n, mut retry) = (0, 0);
                while !s.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(4));
                    let now = now_us();
                    if camera.as_ref().is_some_and(|c| !c.alive()) {
                        camera = None;
                        retry = now + RETRY_US;
                    }
                    if camera.is_none() && now >= retry {
                        let Some(first) = showing.picture(now) else {
                            continue;
                        };
                        let mut open = open.lock().unwrap_or_else(|e| e.into_inner());
                        camera = open(&node, &label, (first.w, first.h));
                        retry = now + RETRY_US;
                    }
                    t.store(camera.is_some(), Ordering::Relaxed);
                    if let Some(c) = camera.as_mut()
                        && c.watched()
                        && let Some(p) = showing.picture(now)
                        && p.n != n
                    {
                        n = p.n;
                        c.show(&p);
                    }
                }
            })
            .ok();
        Feed {
            stop,
            there,
            thread,
        }
    }

    fn there(&self) -> bool {
        self.there.load(Ordering::Relaxed)
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The picture due now from a paired PC, for the window: `None` when it has
/// it already (`n`), or there is none.
pub fn picture(watched: &Watched, id: &str, n: u64) -> Option<Arc<Shot>> {
    let id = LinkId(unhex::<16>(id)?);
    let showing = watched
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()?;
    showing.picture(now_us()).filter(|p| p.n != n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::Thing;

    #[test]
    fn what_is_shown_has_its_name() {
        let w = |what, l: &str| words(what, l);
        assert_eq!(w(What::Screen, "Your screen, 1920 x 1080"), "your screen");
        assert_eq!(
            w(What::Screen, "Screen 2 (main, right), 1920 x 1080"),
            "screen 2 (main, right)"
        );
        assert_eq!(w(What::Screen, "Screen 3, 1920 x 1080"), "screen 3");
        assert_eq!(w(What::Screen, ""), "your screen");
        assert_eq!(w(What::Window, ""), "a window");
        assert_eq!(w(What::Window, "Budget"), "the window \"Budget\"");
        let long = w(What::Window, &"é".repeat(80));
        assert_eq!(long, format!("the window \"{}...\"", "é".repeat(42)));
        let long = w(What::Window, &("é".repeat(60) + " (2)"));
        assert_eq!(long, format!("the window \"{}... (2)\"", "é".repeat(42)));
        assert_eq!(w(What::Camera, "HD Webcam"), "your camera \"HD Webcam\"");
    }

    /// `tests/helpers/sessions.sh` makes up the sessions and says what's
    /// right.
    #[cfg(unix)]
    #[test]
    #[ignore]
    fn the_desktop_in_front_is_known() {
        let right = std::env::var("LANTERN_IN_FRONT").unwrap() == "yes";
        for _ in 0..1000 {
            assert_eq!(in_front(), right);
        }
    }

    #[test]
    fn windows_with_the_same_name_are_numbered() {
        let thing = |id: &str, label: &str| Thing {
            id: id.into(),
            label: label.into(),
        };
        let labels = |l: &[Thing]| l.iter().map(|t| t.label.clone()).collect::<Vec<_>>();
        let mut a = [
            thing("b", "New Tab"),
            thing("c", "Notes"),
            thing("a", "New Tab"),
        ];
        tell_apart(&mut a);
        assert_eq!(labels(&a), ["New Tab (2)", "Notes", "New Tab (1)"]);
        // In another order, each keeps its number.
        let mut b = [thing("a", "New Tab"), thing("b", "New Tab")];
        tell_apart(&mut b);
        assert_eq!(labels(&b), ["New Tab (1)", "New Tab (2)"]);
    }
}
