// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The working Lantern Link behind the window: the Link core
//! (crates/lantern-link) with the real lock, finding PCs at home, pairing
//! with a code, remembering paired PCs, the router for a PC in another
//! home, and moving sound to and from each paired PC.
//!
//! The window talks to it through `call` (one command and its arguments,
//! as JSON) and reads `snapshot` and `levels`; see docs/APP-WINDOW.md for
//! what each one means. Everything runs on one background thread; every
//! call returns at once.
//!
//! Privacy:
//! - This PC is announced by the name the person gave it ("Lantern PC" until
//!   then), never the computer's own name.
//! - Pairing, keys and every message are always locked. Sound is locked too
//!   unless both PCs turned "Lock the sound" off and they're at home.
//! - Turning off "Link with my PCs at home" and "Link with a PC in another
//!   home" closes Link's network port altogether.
//! - The router is asked to let Link in only while "Link with a PC in
//!   another home" is on, and the opening is closed when it goes off.
//! - `report` (Report a problem) holds versions, switches and counts only.

use crate::router::{RouterInfo, RouterLook, RouterRun};
use crate::settings::*;
// The app's own: the core's cleaning plus the default name.
use crate::settings::clean_name;
use crate::sound::{Devices, Held, InKind, SoundIn, SoundOut, SoundSystem, lantern_mix_node};
use crate::video::{Quality, VideoSystem};
use lantern_link::link_api::*;
use lantern_link::link_udp::UdpLink;
use lantern_link::lock::Lock;
use lantern_link::loud::Loud;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// By path, so the Windows app, which shares this file, finds it too.
#[path = "engine/files.rs"]
mod files;
#[path = "engine/video.rs"]
mod video;
pub use video::{Watched, picture};

/// How long it's said that another PC removed this one (10 minutes).
const REMOVED_FOR_US: u64 = 600_000_000;

/// A moved slider is saved this long after its last move (1 s).
const SAVE_SLIDER_US: u64 = 1_000_000;

/// How often PCs at home are looked for.
const FIND_EVERY_US: u64 = 3_000_000;
/// A paired PC not heard from for this long counts as not on (paired PCs
/// ping each other four times a second).
const GONE_US: u64 = 15_000_000;
/// A found PC not heard from for this long leaves the list.
const FOUND_GONE_US: u64 = 10_000_000;
/// A code works for 5 minutes, as in the core.
const PAIR_US: u64 = 300_000_000;
/// How long to try reaching a PC by its address.
const REACH_US: u64 = 20_000_000;
/// How often to say hello while reaching it.
const HELLO_EVERY_US: u64 = 1_000_000;
/// How often the sound devices are listed again.
const LIST_EVERY_US: u64 = 3_000_000;
/// How often a file that couldn't be saved is tried again.
const SAVE_AGAIN_US: u64 = 5_000_000;
/// How long to wait before listing again when the sound system didn't
/// answer several times in a row (not running at all).
const LIST_AGAIN_AFTER_FAIL_US: u64 = 30_000_000;
/// Failed lists in a row that are tried again soon: at login, or while the
/// sound system restarts, it answers a few seconds later.
const LIST_QUICK_TRIES: u32 = 5;
/// Wait before opening a sound device again after it failed.
const RETRY_US: u64 = 3_000_000;
/// After this many questions for a code that ended without pairing, none is
/// taken for ten minutes.
const ASKS_MANY: u32 = 6;
/// Said when that wait starts.
const RESTING: &str = "For the next 10 minutes, this PC won't answer another PC that asks to pair. You can still start pairing here.";
/// How long a sound stream counts as silent after it last was: longer than
/// it takes to be opened again and be silent again.
const SILENT_FOR_US: u64 = 8_000_000;
/// A device that could play for this long does play. Longer than one that
/// was just opened takes to find out that it can't.
const FINE_AFTER_US: u64 = 2_000_000;
/// The most 5 ms blocks read from one device per round (half a second).
const MAX_BLOCKS_PER_TICK: usize = 100;

pub type MakeLock = Box<dyn FnMut() -> Result<Box<dyn Lock>, String> + Send>;

/// How to start the engine.
pub struct Options {
    /// Where Link listens, like "0.0.0.0:47801".
    pub bind: String,
    /// Where to say hello to find PCs at home (the broadcast address).
    pub find_at: Vec<SocketAddr>,
    /// Where settings and paired PCs are kept; None keeps nothing (tests).
    pub dir: Option<PathBuf>,
    /// This install's lock (made or read again whenever Link starts).
    pub make_lock: MakeLock,
    pub sound: SoundSystem,
    pub video: VideoSystem,
    pub router: RouterLook,
    /// The port the router is asked to let in.
    pub router_port: u16,
    /// "linux" or "windows".
    pub plat: &'static str,
}

#[derive(Debug)]
enum Step {
    Idle,
    /// Trying to reach a PC by the address typed.
    Reaching {
        addr: Option<SocketAddr>,
        lookup: Option<Receiver<Result<SocketAddr, String>>>,
        last_hello: u64,
        /// The PCs Link knew before: a new one that answers may be the PC
        /// at that address, answering from its other address (Wi-Fi and
        /// a cable both on).
        before: Vec<LinkId>,
    },
    /// This PC started: it shows the code for the other PC to type.
    Showing(LinkId),
    /// The other PC started: the code it shows is typed here.
    Code(LinkId),
    Done,
    Failed,
}

struct Pairing {
    step: Step,
    away: bool,
    with: String,
    code: String,
    /// A code was typed here. It's good for one try.
    typed: bool,
    error: String,
    started: u64,
    deadline: u64,
}

impl Pairing {
    fn idle() -> Pairing {
        Pairing {
            step: Step::Idle,
            away: false,
            with: String::new(),
            code: String::new(),
            typed: false,
            error: String::new(),
            started: 0,
            deadline: 0,
        }
    }
    fn busy(&self) -> bool {
        matches!(
            self.step,
            Step::Reaching { .. } | Step::Showing(_) | Step::Code(_)
        )
    }
    fn peer(&self) -> Option<LinkId> {
        match self.step {
            Step::Showing(id) | Step::Code(id) => Some(id),
            _ => None,
        }
    }
    fn key(&self) -> &'static str {
        match self.step {
            Step::Idle => "idle",
            Step::Reaching { .. } | Step::Showing(_) => "showing",
            Step::Code(_) => "code",
            Step::Done => "done",
            Step::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Meter {
    l: f32,
    r: f32,
    at: u64,
}

const SETTINGS_LOST: &str = "Your settings were damaged, so they started over: check this PC's name and the rest in Settings. Your paired PCs are still here.";
const LIST_LOST: &str = "The list of your paired PCs was damaged, so a PC may be missing here. Pair it again to get it back.";
const KEY_LOST_FILE: &str = "key-was-lost.json";
const KEY_LOST: &str = "This PC's Link key was missing, so a new one was made, which your other PCs don't know yet. On each of them, remove this PC and add it again.";

struct State {
    bind: String,
    find_at: Vec<SocketAddr>,
    dir: Option<PathBuf>,
    make_lock: MakeLock,
    /// This PC's key file is damaged, so the window offers a new key.
    key_damaged: bool,
    sound: SoundSystem,
    video: video::Video,
    /// Files on their way, while Link itself starts again.
    files_kept: Option<lantern_link::files::Files>,
    /// Where files from other PCs are saved, unless the person picked a
    /// folder.
    files_to: Option<PathBuf>,
    /// The folder picked for just these files: from which PC, which files,
    /// where, and what the setting was before.
    files_other: HashMap<LinkId, (u64, PathBuf, String)>,
    /// Files whose names the person pressed Show for while showing something.
    files_seen: HashSet<(LinkId, u64)>,
    router_look: RouterLook,
    router_port: u16,
    plat: &'static str,

    settings: Settings,
    saved: Vec<SavedPc>,
    /// A PC paired at home that a new pairing looks for over the internet.
    looked: Option<LinkId>,
    link: Option<UdpLink>,
    /// Why Link isn't running, in plain words ("" when it is or is off).
    trouble: String,
    /// A PC that removed this one, and until when that's said.
    removed: Option<(String, u64)>,
    /// Said until a PC is paired: what was found lost when it started ("":
    /// nothing).
    lost: &'static str,
    /// The PCs that only know a key this PC lost, until each is paired again
    /// or removed. Kept over restarts (`KEY_LOST_FILE`).
    old_key: Vec<String>,
    /// The kind of the last problem, for the report (no details).
    last_problem: &'static str,
    link_retry: u64,
    restart_link: bool,
    last_find: u64,
    pair: Pairing,
    /// Asks to type a code are left for later until then, and how many
    /// ended without pairing lately (see `code_question_over`).
    asks_after: u64,
    asks_ended: u32,
    /// Codes typed here, kept while the link starts again: each goes out
    /// once.
    used_codes: Vec<String>,
    router: Option<RouterRun>,
    /// Router runs that were turned off and are still closing the port.
    /// Quitting waits for them, as for the one that's on.
    closing: Vec<RouterRun>,
    ins: HashMap<InKind, Box<dyn SoundIn>>,
    outs: HashMap<LinkId, Box<dyn SoundOut>>,
    /// Linux: this PC's speakers, for each PC whose sound plays there, and
    /// how loud it is right now (it comes up a little at a time).
    speakers: HashMap<LinkId, (Box<dyn SoundOut>, f32)>,
    /// Linux: what plays there goes into Link's own device for another PC
    /// (that device is the PC's main output), so nothing is played until the
    /// person changes something.
    plays_into_link: bool,
    /// When a moved slider is saved (0: nothing to save).
    save_at: u64,
    /// Looks after the ears: stops a PC's sound that runs away.
    loud: HashMap<LinkId, Loud>,
    /// Per paired PC: how many sound packets had come in, and when that
    /// number last went up, to tell whether its sound is coming in now.
    heard: HashMap<LinkId, (u64, u64)>,
    /// A paired PC is online and gets or plays sound right now, so the
    /// engine looks every millisecond (otherwise less often, to save power).
    sound_live: bool,
    retry: HashMap<String, u64>,
    /// When a stream (named as in `retry`) last couldn't get its sound, and
    /// why; `None` when it couldn't be opened.
    silent: HashMap<String, (u64, Option<Held>)>,
    /// Since when each PC's sound could be played here.
    outs_fine: HashMap<LinkId, u64>,
    seq: HashMap<LinkId, u32>,
    meters: HashMap<LinkId, Meter>,
    devices: Devices,
    /// Set once the first device list has come in.
    devices_known: bool,
    last_list: u64,
    /// The sound system answered the last time devices were listed (the
    /// library can be there with no PipeWire running).
    list_answered: bool,
    /// Device lists that failed in a row.
    list_fails: u32,
    /// Asks the device-list thread for a list, and its answers.
    list_ask: Option<std::sync::mpsc::Sender<()>>,
    list_answers: Option<Receiver<Option<Devices>>>,
    list_pending: bool,
    /// Why "Start when I log in" couldn't be set, or "".
    login_trouble: String,
    /// The last save failed (a full or read-only home folder).
    unsaved_settings: bool,
    unsaved_pcs: bool,
    /// Why the last save failed.
    save_error: Option<std::io::ErrorKind>,
    /// Saved files this account may not open (left by running Lantern Link
    /// with sudo once). They're never saved over, so nothing in them is
    /// lost, and they're read again once they can be opened.
    blocked: Blocked,
    last_save_try: u64,
    /// Test helper: pretend time has moved on by this much.
    skew_us: u64,
}

fn plain_lock_error() -> String {
    "Lantern Link couldn't set up its lock (the part that keeps everything private), so it isn't connecting. Nothing was sent.".into()
}

impl State {
    fn now(&self) -> u64 {
        now_us() + self.skew_us
    }

    fn kind_on(&self, away: bool) -> bool {
        if away {
            self.settings.away_on
        } else {
            self.settings.home_on
        }
    }

    fn save_settings(&mut self) {
        if let Some(d) = &self.dir {
            let r = if self.blocked.settings {
                Err(std::io::ErrorKind::PermissionDenied.into())
            } else {
                write_private(&d.join("settings.json"), &self.settings.to_json())
            };
            self.unsaved_settings = r.is_err();
            self.saved_ok(r, "settings couldn't be saved");
        }
    }

    fn save_pcs(&mut self) {
        self.save_at = 0;
        if let Some(d) = &self.dir {
            let r = if self.blocked.pcs {
                Err(std::io::ErrorKind::PermissionDenied.into())
            } else {
                write_private(&d.join("pcs.json"), &pcs_json(&self.saved))
            };
            self.unsaved_pcs = r.is_err();
            self.saved_ok(r, "paired PCs couldn't be saved");
        }
    }

    fn saved_ok(&mut self, r: std::io::Result<()>, problem: &'static str) {
        self.last_save_try = self.now().max(1);
        if let Err(e) = r {
            self.last_problem = problem;
            self.save_error = Some(e.kind());
        }
    }

    /// A file that couldn't be saved is shown on Your PCs and tried again
    /// every few seconds, since the change would be lost when Lantern Link
    /// closes. The warning goes once both files are saved.
    fn save_failed(&self) -> bool {
        self.unsaved_settings || self.unsaved_pcs
    }

    fn save_again(&mut self) {
        if self.save_at != 0 && self.now() >= self.save_at {
            self.save_pcs();
        }
        if !(self.save_failed() || self.blocked.any())
            || self.now().saturating_sub(self.last_save_try) < SAVE_AGAIN_US
        {
            return;
        }
        self.last_save_try = self.now().max(1);
        self.read_unblocked();
        if self.unsaved_settings {
            self.save_settings();
        }
        if self.unsaved_pcs {
            self.save_pcs();
        }
    }

    /// A saved file that couldn't be opened can be now (its owner was fixed
    /// while Lantern Link was open): read it, so what's in it is used, not
    /// written over. Changes made meanwhile to settings are dropped; PCs
    /// paired meanwhile are kept.
    fn read_unblocked(&mut self) {
        let Some(d) = self.dir.clone() else { return };
        let now = Blocked::check(&d);
        if self.blocked.settings && !now.settings {
            let (settings, damaged) = Settings::load(&d.join("settings.json"));
            self.settings = settings;
            if damaged {
                self.lost = SETTINGS_LOST;
            }
            self.unsaved_settings = false;
            self.restart_without_switched_off();
        }
        if self.blocked.pcs && !now.pcs {
            let (mut pcs, damaged) = load_pcs(&d.join("pcs.json"));
            if damaged {
                self.lost = LIST_LOST;
            }
            for p in &self.saved {
                if !pcs.iter().any(|o| o.key == p.key) && pcs.len() < MAX_SAVED {
                    pcs.push(p.clone());
                }
            }
            self.unsaved_pcs = pcs != self.saved;
            self.saved = pcs;
            self.restart_without_switched_off();
        }
        self.blocked = now;
    }

    fn saved_mut(&mut self, id: LinkId) -> Option<&mut SavedPc> {
        self.saved.iter_mut().find(|p| p.id() == id)
    }

    fn paired_here(&self, id: LinkId) -> bool {
        self.link
            .as_ref()
            .and_then(|l| l.peer(id))
            .is_some_and(|p| {
                // A saved PC that asks to pair again stays paired: the core
                // keeps the old pairing until a new code is typed, so a
                // faked ask can't cut the sound off.
                p.state == PeerState::Paired
                    || (p.state != PeerState::Found && self.saved.iter().any(|s| s.id() == id))
            })
    }

    /// The name of a connected PC at the same address as this one, which
    /// isn't connected: most likely the same PC, paired another time.
    fn twin(&self, pc: &SavedPc) -> String {
        let place = |p: &SavedPc| p.address.parse().ok().map(|a: SocketAddr| a.ip());
        let Some(at) = place(pc).filter(|_| !pc.away && !self.online(pc)) else {
            return String::new();
        };
        let same = |o: &&SavedPc| o.key != pc.key && place(o) == Some(at) && self.online(o);
        self.saved
            .iter()
            .find(same)
            .map_or(String::new(), |o| o.name.clone())
    }

    /// Paired, heard from lately, and its kind of linking is on.
    fn online(&self, pc: &SavedPc) -> bool {
        let id = pc.id();
        self.kind_on(pc.away)
            && self.paired_here(id)
            // Switched off here, or it said goodbye.
            && (pc.mode != Mode::Off || self.pairing_with(id))
            && !self.link.as_ref().is_some_and(|l| l.off_there(id))
            && self
                .link
                .as_ref()
                .and_then(|l| l.quiet_us(id))
                .is_some_and(|q| q < GONE_US)
    }

    /// It's there as far as known, but hasn't answered for a few seconds.
    fn quiet(&self, pc: &SavedPc) -> bool {
        self.online(pc) && !self.link.as_ref().is_some_and(|l| l.in_touch(pc.id()))
    }

    // ---- Link itself ----------------------------------------------------

    fn ensure_link(&mut self) {
        // Nothing goes on the network until the welcome page is done.
        let wanted = (self.settings.home_on || self.settings.away_on) && !self.settings.first_run;
        if self.restart_link && !self.pair.busy() {
            self.restart_link = false;
            self.stop_link();
        }
        if !wanted {
            if self.link.is_some() {
                self.stop_link();
            }
            self.trouble.clear();
            self.key_damaged = false;
            return;
        }
        if self.link.is_some() || self.now() < self.link_retry {
            return;
        }
        // Made anew when it isn't there, which paired PCs don't know.
        let gone = !self.saved.is_empty()
            && self
                .key_path()
                .is_some_and(|p| matches!(p.try_exists(), Ok(false)));
        let made = (self.make_lock)();
        if gone && made.is_ok() && self.key_path().is_some_and(|p| p.exists()) {
            self.old_key = self.saved.iter().map(|p| hex(&p.id().0)).collect();
            self.save_old_key();
            self.last_problem = "the Link key was missing";
        }
        self.key_damaged = made.is_err()
            && self
                .key_path()
                .is_some_and(|p| lantern_lock::key_file::is_damaged(&p));
        let lock = match made {
            Ok(l) => l,
            Err(why) => {
                // The backend's own reason when it gave one (a damaged key
                // file, say), else the plain one.
                self.trouble = if why.is_empty() || !why.ends_with('.') {
                    plain_lock_error()
                } else {
                    why
                };
                self.last_problem = "the lock couldn't start";
                self.link_retry = self.now() + 10_000_000;
                return;
            }
        };
        self.key_damaged = false;
        match UdpLink::with_lock(&self.settings.name, &self.bind, lock) {
            Ok(mut link) => {
                link.set_lock_sound(self.settings.lock_on);
                link.set_allow_internet(self.settings.away_on);
                link.set_allow_home(self.settings.home_on);
                // Privacy first: paired PCs send this PC nothing until it
                // says it plays their sound.
                link.only_wanted_sound();
                link.set_video_codecs(lantern_video::live::readable());
                // Only PCs whose switch is on: a PC this copy doesn't know
                // can't start a session, so the other PC sees it isn't there.
                for p in self.saved.iter().filter(|p| self.kind_on(p.away)) {
                    let _ = link.remember(p.id(), p.key, &p.name, &p.address);
                    link.set_wants_sound(p.id(), self.wants_sound(p));
                    link.set_off(p.id(), p.mode == Mode::Off);
                }
                link.set_takes_files(true);
                // This is the one copy of the program now.
                let own = Some(&self.settings.files_folder).filter(|f| !f.is_empty());
                let folders = self.files_to.iter().cloned().chain(own.map(PathBuf::from));
                lantern_link::files::clear_left_over(folders.collect());
                if let Some(f) = self.files_kept.take() {
                    link.keep_files(f);
                }
                link.keep_used_codes(std::mem::take(&mut self.used_codes));
                self.link = Some(link);
                self.trouble.clear();
                self.last_find = 0;
            }
            Err(e) => {
                // The core's error is text in the system's language, so ask
                // the system directly whether the port is taken.
                let taken = std::net::UdpSocket::bind(&self.bind)
                    .err()
                    .is_some_and(|b| b.kind() == std::io::ErrorKind::AddrInUse);
                let _ = e;
                self.trouble = if taken {
                    let audio = if self.plat == "windows" {
                        ""
                    } else {
                        ", or Lantern Audio with Lantern Link turned on in it"
                    };
                    format!(
                        "Another program is already using Lantern Link's network port, so this PC can't link. That's usually another copy of Lantern Link (maybe open for another person signed in on this PC){audio}. Close that one, and Lantern Link connects by itself."
                    )
                } else {
                    "Lantern Link couldn't start its network connection. It will keep trying."
                        .into()
                };
                self.last_problem = "the network port couldn't be opened";
                self.link_retry = self.now() + 5_000_000;
            }
        }
    }

    fn save_old_key(&self) {
        let Some(d) = &self.dir else { return };
        let p = d.join(KEY_LOST_FILE);
        let _ = if self.old_key.is_empty() {
            std::fs::remove_file(p)
        } else {
            write_private(&p, &json!(self.old_key))
        };
    }

    /// Paired (again): what was lost before is no news any more.
    fn found_again(&mut self, id: LinkId) {
        self.lost = "";
        let id = hex(&id.0);
        if self.old_key.contains(&id) {
            self.old_key.retain(|x| *x != id);
            self.save_old_key();
        }
    }

    fn key_path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("link-key"))
    }

    /// "Make a new key", asked for in the window when the key file is
    /// damaged. The PCs paired before only know the old key, so they're
    /// forgotten here and paired again with a code.
    fn new_key(&mut self) -> bool {
        let Some(path) = self.key_path().filter(|_| self.key_damaged) else {
            return false;
        };
        if let Err(e) = lantern_lock::key_file::replace_damaged(&path) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                self.trouble = "Lantern Link couldn't save a new key in its settings folder, so it isn't connecting. Nothing was sent. Check that your disk isn't full, then try again.".into();
                return false;
            }
            // The file was put right meanwhile: use it, and keep the PCs.
        } else {
            // Nothing of theirs stays, a video waiting for them included.
            for id in self.saved.iter().map(|p| p.id()).collect::<Vec<_>>() {
                self.video_stop(id);
                self.video_watch(id, false);
            }
            self.saved.clear();
            self.outs.clear();
            self.speakers.clear();
            self.meters.clear();
            self.save_pcs();
        }
        self.key_damaged = false;
        self.lost = "";
        self.old_key.clear();
        self.save_old_key();
        self.trouble.clear();
        self.last_problem = "";
        self.link_retry = 0;
        true
    }

    /// A switch went off: start Link again without those PCs, so they stop
    /// hearing from this one. A pairing of the other kind
    /// finishes first; nothing is sent or played to those PCs meanwhile.
    fn restart_without_switched_off(&mut self) {
        if self.pair.busy() {
            self.restart_link = true;
        } else if self.link.is_some() {
            self.stop_link();
        }
    }

    /// Tell the paired PCs that this one goes (they stay paired), so they
    /// don't show it as connected until they notice.
    /// Not `all`: only those whose kind of linking is off, as Link starts
    /// again for the others in a moment (after a new name, say).
    fn say_goodbye(&mut self, all: bool) {
        let gone = |p: &&SavedPc| all || !self.kind_on(p.away);
        let ids: Vec<LinkId> = self.saved.iter().filter(gone).map(|p| p.id()).collect();
        if let Some(l) = self.link.as_mut() {
            for id in ids {
                l.set_off(id, true);
            }
        }
    }

    /// The PC being paired with, when "Off" is lifted for it.
    fn pairing_with(&self, id: LinkId) -> bool {
        self.pair.peer() == Some(id)
    }

    fn stop_link(&mut self) {
        if self.pair.busy() {
            self.fail_pairing("Pairing stopped because Lantern Link's connection was turned off.");
        }
        self.say_goodbye(false);
        if let Some(mut l) = self.link.take() {
            self.used_codes = l.used_codes();
            self.files_kept = Some(l.take_files());
        }
        self.ins.clear();
        self.outs.clear();
        self.speakers.clear();
        self.meters.clear();
    }

    fn ensure_router(&mut self) {
        // Only once Link has its port: a copy that couldn't take it (another
        // person signed in on this PC runs Lantern Link too) mustn't open the
        // router for it, or close the other copy's opening when it quits.
        if self.settings.away_on && !self.settings.first_run && self.link.is_some() {
            if self.router.is_none() {
                self.router = Some(RouterRun::start(self.router_look, self.router_port));
            }
        } else {
            self.drop_router();
        }
    }

    fn drop_router(&mut self) {
        if let Some(r) = self.router.take() {
            r.stop();
            self.closing.push(r);
        }
        self.closing.retain(|r| !r.done());
    }

    fn router_info(&self) -> RouterInfo {
        self.router
            .as_ref()
            .map(|r| r.info())
            .unwrap_or(RouterInfo {
                state: "checking",
                outside: String::new(),
            })
    }

    // ---- Pairing --------------------------------------------------------

    /// Stop the core's side of a pairing that hasn't finished. A PC that was
    /// paired before keeps its old pairing.
    fn stop_core_pairing(&mut self, id: LinkId) {
        let was_paired = self.saved.iter().any(|p| p.id() == id);
        if let Some(l) = self.link.as_mut() {
            if was_paired {
                l.turn_down(id);
            } else {
                let _ = l.forget(id);
            }
        }
    }

    /// A question to type a code ended without pairing. The next one waits a
    /// little, and longer each time, so a PC that keeps asking can't wear
    /// the person down or keep taking over the window. A real PC's ask is
    /// repeated every second, so it's only a moment late.
    fn code_question_over(&mut self) {
        if !matches!(self.pair.step, Step::Code(_)) {
            return;
        }
        let now = self.now();
        if now >= self.asks_after + 2 * PAIR_US {
            self.asks_ended = 0;
        }
        self.asks_ended += 1;
        self.asks_after = now
            + match self.asks_ended {
                n if n >= ASKS_MANY => 2 * PAIR_US,
                n => (5_000_000 << (n - 1)).min(60_000_000),
            };
    }

    /// Whether a question for a code that just ended starts the long wait.
    fn asks_rest(&self) -> bool {
        matches!(self.pair.step, Step::Code(_))
            && self.asks_ended >= ASKS_MANY
            && self.now() < self.asks_after
    }

    fn fail_pairing(&mut self, why: &str) {
        self.code_question_over();
        let resting = self.asks_rest();
        if let Some(id) = self.pair.peer() {
            self.stop_core_pairing(id);
        }
        self.pair.step = Step::Failed;
        self.pair.code.clear();
        self.pair.error = why.into();
        if resting {
            self.pair.error = format!("{why} That was one time too many. {RESTING}");
        }
    }

    fn begin(&mut self, step: Step, away: bool, with: &str) {
        let now = self.now();
        self.pair = Pairing {
            step,
            away,
            with: with.into(),
            code: String::new(),
            typed: false,
            error: String::new(),
            started: now,
            deadline: now + PAIR_US,
        };
    }

    fn start_pair(&mut self, id_text: &str) -> bool {
        if self.pair.busy() || !self.settings.home_on || self.settings.first_run {
            return false;
        }
        let Some(id) = unhex::<16>(id_text).map(LinkId) else {
            return false;
        };
        let found = self.found();
        let Some(name) = found.iter().find(|(f, _)| *f == id).map(|(_, n)| n.clone()) else {
            return false;
        };
        let Some(link) = self.link.as_mut() else {
            return false;
        };
        link.set_off(id, false);
        match link.start_pairing(id) {
            Ok(code) => {
                self.begin(Step::Showing(id), false, &name);
                self.pair.code = code;
                true
            }
            Err(_) => false,
        }
    }

    fn connect_to(&mut self, text: &str, away: bool) -> String {
        let why = check_address(text);
        if !why.is_empty() {
            return why;
        }
        if away && !self.settings.away_on {
            return "Turn on \"Link with a PC in another home\" first.".into();
        }
        if !away && !self.settings.home_on {
            return "Linking with your PCs at home is off.".into();
        }
        if self.settings.first_run {
            return "Finish the welcome page first.".into();
        }
        if self.pair.busy() {
            return "Another pairing is under way. Finish or stop it first.".into();
        }
        if self.link.is_none() {
            return if self.blocked.key {
                self.blocked.text(false)
            } else if self.trouble.is_empty() {
                "Lantern Link is still starting. Try again in a moment.".into()
            } else {
                self.trouble.clone()
            };
        }
        let t = text.trim().to_string();
        // Typed without a port: this app's own port, the one every copy that
        // links at home uses (Lantern Audio too).
        let own_port = self
            .bind
            .rsplit(':')
            .next()
            .and_then(|p| p.parse::<u16>().ok());
        let default_port = (!has_port(&t)).then_some(own_port).flatten();
        let parse = move |t: &str| {
            let mut a = if away {
                lantern_link::net::parse_address_any(t)
            } else {
                lantern_link::net::parse_address(t)
            }?;
            if let Some(p) = default_port {
                a.set_port(p);
            }
            Ok::<_, String>(a)
        };
        // An address made of numbers is checked now; a name is looked up in
        // the background, so a slow lookup never holds up the window.
        let numeric = t
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b':' || b == b'[' || b == b']')
            || t.parse::<IpAddr>().is_ok();
        let (addr, lookup) = if numeric {
            match parse(&t) {
                Ok(a) => (Some(a), None),
                Err(why) => return why,
            }
        } else {
            let (tx, rx) = channel();
            let name = t.clone();
            let ok = std::thread::Builder::new()
                .name("lantern-link-lookup".into())
                .spawn(move || {
                    let _ = tx.send(parse(&name));
                });
            if ok.is_err() {
                return "Lantern Link couldn't look that name up. Try the address in numbers."
                    .into();
            }
            (None, Some(rx))
        };
        if let Some(a) = addr
            && away
            && !lantern_link::net::public_v4(a.ip())
        {
            return "That's an address at home. Use Add a PC for PCs at home.".into();
        }
        let before = self
            .link
            .as_ref()
            .map(|l| l.peers().into_iter().map(|p| p.id).collect())
            .unwrap_or_default();
        self.begin(
            Step::Reaching {
                addr,
                lookup,
                last_hello: 0,
                before,
            },
            away,
            "",
        );
        self.pair.deadline = self.pair.started + REACH_US;
        String::new()
    }

    fn submit_code(&mut self, code: &str) -> bool {
        let Step::Code(id) = self.pair.step else {
            return false;
        };
        let c: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        if c.len() != 6 || !c.bytes().all(|b| b.is_ascii_digit()) {
            self.pair.error = "The code has six digits.".into();
            return false;
        }
        let Some(link) = self.link.as_mut() else {
            return false;
        };
        match link.enter_code(id, &c) {
            Ok(()) => {
                self.pair.typed = true;
                self.pair.error.clear();
                true
            }
            Err(LinkError::WrongCode | LinkError::NotSixDigits) => {
                self.pair.error = "The code has six digits.".into();
                false
            }
            Err(e @ LinkError::CodeUsed) => {
                self.pair.error = e.plain();
                false
            }
            Err(_) => {
                self.fail_pairing("Pairing stopped because something went wrong on the way to the other PC. To try again, start pairing on the other PC.");
                false
            }
        }
    }

    fn cancel_pair(&mut self) {
        self.code_question_over();
        match self.pair.step {
            Step::Showing(id) | Step::Code(id) => self.stop_core_pairing(id),
            _ => {}
        }
        // Not without a word: the other PC would seem to be ignored.
        let resting = self.asks_rest();
        self.pair = Pairing::idle();
        if resting {
            self.pair.step = Step::Failed;
            self.pair.error = format!("Pairing ended several times in a row. {RESTING}");
        }
    }

    /// A PC paired at home was looked for over the internet, and that
    /// pairing ended without a new code typed: back to its home address.
    fn look_home_again(&mut self) {
        if self.pair.busy() {
            return;
        }
        let Some(id) = self.looked.take() else {
            return;
        };
        if let Some(s) = self.saved.iter().find(|s| s.id() == id && !s.away)
            && !self.online(s)
            && let Ok(home) = s.address.parse()
            && let Some(l) = self.link.as_mut()
        {
            l.look_at(id, home);
        }
    }

    /// Keep a pairing moving: reach a PC by its address, and stop at 5
    /// minutes.
    fn tick_pairing(&mut self) {
        let now = self.now();
        self.look_home_again();
        if matches!(self.pair.step, Step::Reaching { .. }) {
            self.tick_reaching(now);
            return;
        }
        if matches!(self.pair.step, Step::Showing(_) | Step::Code(_)) && now >= self.pair.deadline {
            let msg = if matches!(self.pair.step, Step::Showing(_)) {
                "The code ran out after 5 minutes. Start pairing again to get a new code."
            } else {
                "The code ran out after 5 minutes. To try again, start pairing on the other PC."
            };
            self.fail_pairing(msg);
        }
    }

    fn tick_reaching(&mut self, now: u64) {
        const LOOKUP_FAILED: &str =
            "Lantern Link couldn't look that name up. Try the address in numbers.";
        // A name being looked up in the background.
        let looked = match &mut self.pair.step {
            Step::Reaching {
                lookup: Some(rx), ..
            } => Some(rx.try_recv()),
            _ => None,
        };
        match looked {
            Some(Ok(Ok(a))) => {
                if self.pair.away && !lantern_link::net::public_v4(a.ip()) {
                    self.fail_pairing("That's an address at home. Use Add a PC for PCs at home.");
                    return;
                }
                if let Step::Reaching { addr, lookup, .. } = &mut self.pair.step {
                    *addr = Some(a);
                    *lookup = None;
                }
            }
            Some(Ok(Err(why))) => {
                self.fail_pairing(&why);
                return;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.fail_pairing(LOOKUP_FAILED);
                return;
            }
            _ => {}
        }
        let (target, last_hello, before) = match &self.pair.step {
            Step::Reaching {
                addr,
                last_hello,
                before,
                ..
            } => (*addr, *last_hello, before.clone()),
            _ => return,
        };
        let Some(target) = target else {
            if now >= self.pair.deadline {
                self.fail_pairing(LOOKUP_FAILED);
            }
            return;
        };
        if now.saturating_sub(last_hello) >= HELLO_EVERY_US {
            if let Step::Reaching { last_hello, .. } = &mut self.pair.step {
                *last_hello = now;
            }
            if let Some(l) = self.link.as_mut() {
                let _ = l.introduce(&target.to_string());
            }
        }
        // The PC at that address answered? See answer_from.
        let away = self.pair.away;
        let waited = now.saturating_sub(self.pair.started);
        let hit = self.link.as_ref().and_then(|l| {
            let fresh: Vec<_> = l
                .peers()
                .into_iter()
                .filter(|p| l.quiet_us(p.id).is_some_and(|q| q < 3_000_000))
                .filter_map(|p| l.peer_addr(p.id).map(|a| (p, a)))
                .collect();
            let heard: Vec<_> = fresh.iter().map(|(p, a)| (p.id, *a)).collect();
            answer_from(&heard, target, away, waited, &before).map(|i| fresh[i].0.clone())
        });
        // Or a PC paired at home, which its key keeps at its home address:
        // it answered from the address typed.
        let known = |id: LinkId| self.saved.iter().any(|s| s.id() == id);
        let hit = hit.or_else(|| {
            let l = self.link.as_ref()?;
            l.peers()
                .into_iter()
                .find(|p| known(p.id) && l.answered_from(p.id) == Some(target))
        });
        if let Some(p) = hit {
            let at_home = self
                .link
                .as_ref()
                .and_then(|l| l.peer_addr(p.id))
                .is_some_and(|a| lantern_link::net::allowed(a.ip()));
            match self.saved.iter().find(|s| s.id() == p.id) {
                Some(s) if away && !s.away => {
                    if at_home && self.online(s) {
                        self.fail_pairing("That PC is linked with this one at home right now, so it doesn't need the internet. Once one of them is in another home, connect here again.");
                        return;
                    }
                    // That pairing only holds a home address. A new code
                    // makes it one over the internet. Without one it's
                    // looked for at home again (see look_home_again).
                    if let Some(l) = self.link.as_mut() {
                        l.set_off(p.id, false);
                        l.look_at(p.id, target);
                    }
                    self.looked = Some(p.id);
                }
                None if p.state != PeerState::Paired => {}
                _ => {
                    self.fail_pairing(
                        "That PC is already paired with this one. You'll find it under Your PCs.",
                    );
                    return;
                }
            }
            let away = self.pair.away;
            let name = clean_name(&p.name);
            match self.link.as_mut().map(|l| l.start_pairing(p.id)) {
                Some(Ok(code)) => {
                    self.begin(Step::Showing(p.id), away, &name);
                    self.pair.code = code;
                }
                _ => self
                    .fail_pairing("Lantern Link couldn't start pairing with that PC. Try again."),
            }
            return;
        }
        if now >= self.pair.deadline {
            // At home the one PC that showed up meanwhile may be the one
            // typed, answering from its other address (Wi-Fi and a cable
            // both on). It isn't paired with on its own: it's named, and
            // the person picks it from the found list if it's the one.
            let new_one = (!away)
                .then_some(self.link.as_ref())
                .flatten()
                .map(|l| {
                    l.peers()
                        .into_iter()
                        .filter(|p| !before.contains(&p.id) && p.state != PeerState::Paired)
                        .filter(|p| !self.saved.iter().any(|s| s.id() == p.id))
                        .collect::<Vec<_>>()
                })
                .filter(|new| new.len() == 1)
                .map(|new| clean_name(&new[0].name))
                .filter(|n| !n.is_empty());
            let text = if let Some(name) = new_one {
                format!(
                    "No PC answered at that address. {name} showed up on your home network meanwhile, so if that's the one, pair with it from \"PCs found at home\"."
                )
            } else if self.pair.away {
                "Lantern Link couldn't reach that PC. Check the address, and that Lantern Link is open on it. Over the internet, their router also has to let Lantern Link in (with UPnP on, or the port opened by hand), and if it's a Windows PC, Windows Firewall has to allow Lantern Link there.".into()
            } else {
                format!(
                    "Lantern Link couldn't reach that PC. Check the address, and that Lantern Link is open on it.{}",
                    // Windows calls most new networks "Public", where its
                    // firewall keeps both PCs from hearing each other.
                    if self.plat == "windows" {
                        " On a Windows PC, also check that your home network is set to Private (Settings, Network & internet, then your network)."
                    } else {
                        " If that's a Windows PC, also check there that your home network is set to Private (Settings, Network & internet, then your network)."
                    }
                )
            };
            self.fail_pairing(&text);
        }
    }

    fn on_event(&mut self, ev: LinkEvent) {
        match ev {
            LinkEvent::Found(_) => {}
            LinkEvent::PairingAsked(id) => {
                let addr = self.link.as_ref().and_then(|l| l.peer_addr(id));
                let away = addr.is_some_and(|a| !lantern_link::net::allowed(a.ip()));
                let name = clean_name(
                    &self
                        .link
                        .as_ref()
                        .and_then(|l| l.peer(id))
                        .map(|p| p.name)
                        .unwrap_or_default(),
                );
                // The PC this one is already pairing with (both asked at
                // once, or it was reached by its address): the core picked
                // this PC to type the code.
                // Over the internet only a PC new since the reaching started
                // counts at the same IP address, as in answer_from.
                let same = self.pair.peer() == Some(id)
                    || matches!(&self.pair.step, Step::Reaching { addr: Some(t), before, .. }
                        if addr.is_some_and(|a| a == *t
                            || (self.pair.away && a.ip() == t.ip() && !before.contains(&id))));
                if same {
                    let away = self.pair.away;
                    // Asked anew before a code was typed: the question that
                    // was open ended too.
                    self.code_question_over();
                    self.begin(Step::Code(id), away, &asker(&name));
                    return;
                }
                if self.pair.busy() || self.settings.first_run || !self.kind_on(away) {
                    // Turned away for now, and told nothing more.
                    if self.pair.busy() {
                        let who = match asker(&name).replace('"', "'") {
                            n if n.is_empty() => "Another PC".into(),
                            n => format!("Another PC, \"{n}\","),
                        };
                        self.pair.error = format!(
                            "{who} asked to pair at the same time and was turned away. If only one of your PCs is pairing with this one, stop here and start again."
                        );
                    }
                    if let Some(l) = self.link.as_mut() {
                        l.put_off(id);
                    }
                    return;
                }
                if self.now() < self.asks_after {
                    if let Some(l) = self.link.as_mut() {
                        l.put_off(id);
                    }
                    return;
                }
                self.begin(Step::Code(id), away, &asker(&name));
            }
            LinkEvent::PairingFailed(id) => {
                if self.pair.peer() != Some(id) {
                    return;
                }
                // The core's 5 minutes start a moment before ours, so its
                // timeout can arrive just before our deadline.
                let timed_out = self.now() + 1_000_000 >= self.pair.deadline;
                let msg = match (&self.pair.step, timed_out) {
                    (Step::Showing(_), true) => {
                        "The code ran out after 5 minutes. Start pairing again to get a new code."
                    }
                    (Step::Showing(_), false) => {
                        "A code that didn't match was typed, so this one has stopped working. Start pairing again to get a new code. If you typed it right, or didn't type it yet, another PC on your network tried."
                    }
                    (_, true) => {
                        "The code ran out after 5 minutes. To try again, start pairing on the other PC."
                    }
                    _ if self.pair.typed && self.asks_ended >= 2 => {
                        "That code didn't match, or the other PC stopped pairing, so it no longer works. To try again, start pairing on the other PC to get a new code. If you're sure you typed it right, another PC on your network may be getting in the way."
                    }
                    _ if self.pair.typed => {
                        "That code didn't match, or the other PC stopped pairing, so it no longer works. To try again, start pairing on the other PC to get a new code."
                    }
                    _ => {
                        "The other PC stopped pairing. To try again, start pairing on the other PC."
                    }
                };
                let mut msg = msg.to_string();
                if matches!(self.pair.step, Step::Showing(_)) {
                    // Time to read why, before the next question can come.
                    self.asks_after = self.asks_after.max(self.now() + 10_000_000);
                }
                self.code_question_over();
                if self.asks_rest() {
                    msg.push_str(" That was one time too many. ");
                    msg.push_str(RESTING);
                }
                self.pair.step = Step::Failed;
                self.pair.code.clear();
                self.pair.error = msg;
            }
            LinkEvent::Paired(id) => {
                let ours = self.pair.peer() == Some(id);
                if ours {
                    self.asks_ended = 0;
                }
                let Some(link) = self.link.as_ref() else {
                    return;
                };
                let Some((_, key, name)) =
                    link.pairings().into_iter().find(|(pid, _, _)| *pid == id)
                else {
                    return;
                };
                let address = link
                    .peer_addr(id)
                    .map(|a| a.to_string())
                    .unwrap_or_default();
                let away = if ours {
                    self.pair.away
                } else {
                    self.saved
                        .iter()
                        .find(|p| p.id() == id)
                        .is_some_and(|p| p.away)
                };
                // Paired again under a new name: its sound device is opened
                // again under that name (sync_names won't, as the saved name
                // already matches).
                let mut renamed = false;
                if let Some(s) = self.saved_mut(id) {
                    let before = (s.key, s.address.clone(), s.name.clone(), s.away, s.mode);
                    s.key = key;
                    if ours {
                        s.name = clean_name(&name);
                        s.away = away;
                        // Paired again to be used again.
                        if s.mode == Mode::Off {
                            s.mode = SavedPc::new(key, "", "", away).mode;
                        }
                    }
                    if address_fits(s.away, &address) {
                        s.address = address;
                    }
                    // Only write the file when something changed, not on
                    // every reconnect.
                    renamed = before.2 != s.name;
                    if before != (s.key, s.address.clone(), s.name.clone(), s.away, s.mode) {
                        self.save_pcs();
                    }
                } else if ours {
                    if self.saved.len() >= MAX_SAVED {
                        let oldest = self.saved.remove(0).id();
                        if let Some(l) = self.link.as_mut() {
                            let _ = l.forget(oldest);
                        }
                    }
                    self.saved.push(SavedPc::new(key, &name, &address, away));
                    self.save_pcs();
                }
                if ours {
                    self.found_again(id);
                }
                if renamed {
                    self.outs.remove(&id);
                    self.speakers.remove(&id);
                }
                if ours {
                    self.removed = None;
                    self.pair.step = Step::Done;
                    self.pair.with = clean_name(&name);
                    self.pair.code.clear();
                    self.pair.error.clear();
                }
            }
            LinkEvent::Forgotten(id) => {
                // The other PC removed this one: forget it here too.
                if let Some(p) = self.saved.iter().find(|p| p.id() == id) {
                    let name = clean_name(&p.name);
                    self.removed = Some((name, self.now() + REMOVED_FOR_US));
                    self.saved.retain(|p| p.id() != id);
                    self.save_pcs();
                }
                self.outs.remove(&id);
                self.meters.remove(&id);
                if self.pair.peer() == Some(id) && self.pair.busy() {
                    self.fail_pairing(
                        "The other PC stopped pairing. Start pairing again to try once more.",
                    );
                }
            }
        }
    }

    /// Unpaired PCs at home running Lantern Link, heard from lately, and
    /// paired ones that seem to have forgotten this PC.
    fn found(&self) -> Vec<(LinkId, String)> {
        let Some(l) = self.link.as_ref() else {
            return Vec::new();
        };
        if !self.settings.home_on {
            return Vec::new();
        }
        l.peers()
            .into_iter()
            .filter(|p| {
                l.forgot_this_pc(p.id)
                    || (p.state != PeerState::Paired && !self.saved.iter().any(|s| s.id() == p.id))
            })
            .filter(|p| {
                l.peer_addr(p.id)
                    .is_some_and(|a| lantern_link::net::allowed(a.ip()))
            })
            .filter(|p| {
                l.quiet_us(p.id).is_some_and(|q| q < FOUND_GONE_US) || l.forgot_this_pc(p.id)
            })
            .map(|p| (p.id, clean_name(&p.name)))
            .collect()
    }

    // ---- Sound ----------------------------------------------------------

    fn may_try(&mut self, key: &str) -> bool {
        let now = self.now();
        self.retry.get(key).is_none_or(|t| now >= *t)
    }

    /// Whether a sound stream isn't getting (or giving) what it's for, and
    /// why.
    fn silent(&self, key: &str) -> Option<Option<Held>> {
        let (at, why) = self.silent.get(key)?;
        (self.now().saturating_sub(*at) < SILENT_FOR_US).then_some(*why)
    }

    fn silent_now(&mut self, key: String, why: Option<Held>) {
        // One that ends because of a reason keeps it.
        let why = why.or(self.silent(&key).flatten());
        let now = self.now();
        self.silent.insert(key, (now, why));
    }

    fn failed_to_open(&mut self, key: String) {
        self.silent_now(key.clone(), None);
        let at = self.now() + RETRY_US;
        self.retry.insert(key, at);
        self.last_problem = "a sound device couldn't be opened";
    }

    /// What to read for one PC this PC sends to.
    fn in_kind(&self, pc: &SavedPc) -> Option<InKind> {
        match pc.source.as_str() {
            // Windows: one app's sound. Nothing is sent until an app is
            // picked, rather than everything you hear.
            "apps" if self.plat == "windows" => {
                crate::sound::app_known(&pc.app).then(|| InKind::App(pc.app.clone()))
            }
            "apps" => {
                let id = pc.id();
                Some(InKind::Apps(
                    format!("lantern_link.to.{}", hex(&id.0[..4])),
                    format!("Lantern Link: to {}", pc.name),
                ))
            }
            // What was picked or nothing: never another microphone in its
            // place, and never everything you hear for a mix.
            "mic" => (self.devices.mics.iter().any(|m| m.name == pc.mic))
                .then(|| InKind::Mic(pc.mic.clone())),
            "lantern" => (self.devices.lantern && self.plat != "windows")
                .then(|| InKind::Mix(lantern_mix_node(&pc.mix).into())),
            // What it sends plays on the speakers here: that must not go
            // back to it (or to any other PC) as an echo.
            "all" if self.saved.iter().any(|p| self.heard_here(p)) => Some(InKind::Others),
            "all" => Some(InKind::All),
            _ => None,
        }
    }

    /// Linux: whether this PC's sound plays on the speakers here. (Windows
    /// leaves Lantern Link out of everything you hear by itself.)
    fn heard_here(&self, pc: &SavedPc) -> bool {
        self.plat != "windows"
            && pc.hear
            && pc.mode.receives()
            && !pc.paused
            && self.online(pc)
            && !self.plays_into_link
            && !self.mix_goes_out()
    }

    /// Linux: a Lantern Audio mix is sent to some PC. What plays here may be
    /// in that mix too, and can't be told apart in it.
    fn mix_goes_out(&self) -> bool {
        let sends = |p: &SavedPc| p.source == "lantern" && p.mode.sends() && !p.paused;
        self.saved.iter().any(|p| sends(p) && self.online(p))
    }

    /// Whether the app has sound open right now (Windows).
    fn app_there(&self, app: &str) -> bool {
        (self.devices.apps.iter()).any(|a| crate::sound::same_app(&a.name, app))
    }

    /// Whether some app with the same file name has.
    fn app_like(&self, app: &str) -> bool {
        let name = |p: &str| {
            crate::sound::app_path(p)
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or(p)
                .to_lowercase()
        };
        (self.devices.apps.iter()).any(|a| name(&a.name) == name(app))
    }

    /// Why this PC sends no sound to one it's set to send to, when that's
    /// because of what is there on this PC. "" when all is well.
    fn send_note(&self, pc: &SavedPc) -> &'static str {
        if !pc.mode.sends() || !self.devices_known {
            return "";
        }
        let windows = self.plat == "windows";
        match self.in_kind(pc) {
            None => match pc.source.as_str() {
                "mic" if self.devices.mics.is_empty() && pc.mic.is_empty() => "",
                "mic" if pc.mic.is_empty() => "Pick a microphone. Nothing is sent until you do.",
                "mic" => {
                    "The microphone you picked isn't there right now, so no sound is sent. Plug it in, or pick another one."
                }
                "lantern" if !windows => {
                    "Lantern Audio isn't running, so no sound is sent. Start it, or pick something else to send."
                }
                "lantern" => "Pick what to send. Nothing is sent until you do.",
                "apps" if !pc.app.is_empty() => {
                    "Pick the app again, and then it's sent. Lantern Link now makes sure it's the very same program."
                }
                _ => "",
            },
            // Its name plays, but it isn't the program that was picked.
            Some(InKind::App(app)) if self.app_like(&app) && !self.app_there(&app) => {
                "An app with that name is playing, but it isn't the one that was picked, so it isn't sent. If you want it, pick it again."
            }
            Some(k) => match (self.silent(&format!("in:{k:?}")), k) {
                (None, _) => "",
                (Some(Some(Held::Nothing)), InKind::All | InKind::Others) => {
                    "This PC has no speakers or headphones right now, so there's no sound to send."
                }
                (Some(Some(Held::Wrong)), InKind::All | InKind::Others) => {
                    "This PC's sound settings point Lantern Link at something other than your speakers, so no sound is sent. Point \"Lantern Link (sending)\" back at your speakers there."
                }
                (_, InKind::All | InKind::Others) => {
                    "Lantern Link can't get this PC's sound right now, so none is sent. It keeps trying."
                }
                (_, InKind::Mic(_)) if windows => {
                    "Lantern Link can't get that microphone's sound, so none is sent. It keeps trying. Check that Windows lets desktop apps use the microphone: Settings, Privacy, Microphone."
                }
                (_, InKind::Mic(_)) => {
                    "Lantern Link can't get that microphone's sound, so none is sent. It keeps trying. If it stays like this, pick it again."
                }
                (_, InKind::Mix(_)) => {
                    "Lantern Link can't get that mix from Lantern Audio, so no sound is sent. It keeps trying."
                }
                // The card says itself when the app isn't playing.
                (_, InKind::App(app)) if self.app_there(&app) => {
                    "Lantern Link can't get that app's sound by itself, so none is sent. If two copies of it are playing, close one. If it opened Lantern Link, quit Lantern Link and open it from the Start menu. It keeps trying."
                }
                (_, InKind::App(_)) => "",
                (Some(Some(Held::Wrong)), InKind::Apps(..)) => {
                    "An app plays into Lantern Link's device without being pointed at it in this PC's sound settings, so no sound is sent. Pick your speakers as the main output there, and Lantern Link only for the apps you want to send."
                }
                (_, InKind::Apps(..)) => {
                    "Lantern Link's sound device isn't ready, so no sound is sent. It keeps trying."
                }
            },
        }
    }

    fn too_loud(&self, id: LinkId) -> bool {
        self.loud.get(&id).is_some_and(Loud::tripped)
    }

    /// Why this PC doesn't play what one sends. "" when all is well.
    fn play_note(&self, pc: &SavedPc) -> &'static str {
        if !pc.mode.receives() || !self.devices_known {
            return "";
        }
        let gone =
            !pc.output.is_empty() && !self.devices.outputs.iter().any(|o| o.name == pc.output);
        if self.too_loud(pc.id()) {
            return "This PC's sound got dangerously loud, so Lantern Link stopped it to protect your ears. This can happen when a microphone hears its own sound from the other PC's speakers. Turn those speakers down or mute the microphone, then press Play again.";
        }
        match self.silent(&format!("out:{}", hex(&pc.id().0))) {
            _ if self.plat == "windows" && gone => {
                "The speakers you picked aren't there right now, so nothing plays. Plug them in, or pick others."
            }
            Some(Some(Held::Wrong)) => {
                "An app uses this sound as its microphone without being pointed at it, so it's kept silent. Pick your microphone in this PC's sound settings."
            }
            Some(_) if self.plat == "windows" => {
                "Lantern Link can't open these speakers right now, so nothing plays. It keeps trying."
            }
            Some(_) => {
                "Lantern Link's sound device isn't ready, so nothing plays. It keeps trying."
            }
            None if self.plat == "windows" || !pc.hear => "",
            None if self.plays_into_link => {
                "This PC's main output is Lantern Link's own device, so this sound would go back as an echo and isn't played here. Pick your speakers as the main output in this PC's sound settings, then turn this switch off and on."
            }
            None if self.mix_goes_out() => {
                "Not played on this PC while a Lantern Audio mix is sent, because it could go back as an echo. Apps like OBS still get it."
            }
            None if self
                .silent(&format!("speakers:{}", hex(&pc.id().0)))
                .is_some() =>
            {
                "Lantern Link can't open this PC's speakers right now, so nothing plays. It keeps trying."
            }
            None => "",
        }
    }

    /// The one problem Your PCs shows, most important first.
    fn shown_trouble(&self) -> String {
        use std::io::ErrorKind as K;
        if self.blocked.any() {
            // Another reason Link can't run (its port taken, say) comes
            // first, else it would be hidden behind the files.
            let b = self.blocked.text(self.link.is_some());
            if self.blocked.key || self.trouble.is_empty() {
                b
            } else {
                format!("{} {b}", self.trouble)
            }
        } else if self.save_failed() {
            let lost: String = match self.save_error {
                Some(K::PermissionDenied | K::ReadOnlyFilesystem) => format!("Lantern Link isn't allowed to save in its settings folder ({SAVE_FOLDER}), so your changes will be lost when it closes."),
                Some(K::StorageFull | K::QuotaExceeded) => format!("Lantern Link couldn't save your changes because {FULL_PLACE} is full, so they'll be lost when it closes. Free up some space and it will save them."),
                _ => "Lantern Link couldn't save your changes, so they'll be lost when it closes. It will keep trying.".into(),
            };
            // Another problem (the key, say) doesn't hide that changes are lost.
            if self.trouble.is_empty() {
                lost
            } else {
                format!("{} {lost}", self.trouble)
            }
        } else if !self.trouble.is_empty() {
            self.trouble.clone()
        } else if self
            .saved
            .iter()
            .any(|p| self.old_key.contains(&hex(&p.id().0)))
        {
            KEY_LOST.into()
        } else if !self.lost.is_empty() {
            self.lost.into()
        } else if let Some((name, _)) = self.removed.as_ref().filter(|(_, until)| self.now() < *until) {
            let name = if name.is_empty() { "A paired PC" } else { name };
            format!("{name} removed this PC, so it was removed here too. To link them again, press Add a PC.")
        } else {
            self.login_trouble.clone()
        }
    }

    /// Ask for the device list every few seconds, and take in the answer.
    /// The listing runs on its own thread, since it can take a second and
    /// sound has to keep moving meanwhile.
    fn ask_for_devices(&mut self) {
        let answer = self.list_answers.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some(answer) = answer {
            self.list_pending = false;
            self.list_answered = answer.as_ref().is_some_and(|d| d.handles_sound);
            match answer {
                Some(d) => {
                    self.devices = d;
                    self.devices_known = true;
                    self.list_fails = 0;
                }
                // No answer (no PipeWire running, say): after a few quick
                // tries, ask less often, so the log doesn't fill up.
                None => {
                    self.list_fails = self.list_fails.saturating_add(1);
                    if self.list_fails > LIST_QUICK_TRIES {
                        self.last_list =
                            self.now().max(1) + LIST_AGAIN_AFTER_FAIL_US - LIST_EVERY_US
                    }
                }
            }
        }
        let now = self.now();
        if self.list_pending
            || (now.saturating_sub(self.last_list) < LIST_EVERY_US && self.last_list != 0)
        {
            return;
        }
        self.last_list = now.max(1);
        self.list_pending = self.list_ask.as_ref().is_some_and(|tx| tx.send(()).is_ok());
    }

    /// Whether this PC plays the sound `pc` sends: its switch is on, it's
    /// set to Receives from it or Both, and it isn't paused.
    fn wants_sound(&self, pc: &SavedPc) -> bool {
        self.kind_on(pc.away) && pc.mode.receives() && !pc.paused
    }

    fn move_sound(&mut self) {
        self.ask_for_devices();
        let now = self.now();
        self.sound_live = false;
        if self.link.is_none() {
            return;
        }
        // Each paired PC: what it gets from this PC, and whether this PC
        // plays what it sends.
        struct Plan {
            id: LinkId,
            sends: Option<InKind>,
            plays: bool,
            /// Its own devices stay there while it's set up, even when it's
            /// off for a moment, so apps like OBS keep them picked.
            keep_apps: Option<InKind>,
            keep_out: Option<(String, String)>,
        }
        let mut plans = Vec::new();
        for pc in &self.saved {
            let live = self.online(pc) && !pc.paused;
            // Only opened for a PC that says it plays this PC's sound, so a
            // microphone isn't kept open (or its meter moving) for nothing.
            let wanted = self
                .link
                .as_ref()
                .is_some_and(|l| l.peer_wants_sound(pc.id()));
            let kind = if pc.mode.sends() {
                self.in_kind(pc)
            } else {
                None
            };
            let keep_apps = kind
                .clone()
                .filter(|k| matches!(k, InKind::Apps(..)) && self.kind_on(pc.away));
            // Linux: received sound gets a device of its own. Windows: it
            // plays on the output picked ("" is Windows' default).
            // There an open output keeps the PC from going to sleep, so it's
            // only open while the other PC is on.
            let open = live || self.plat != "windows";
            let keep_out = (pc.mode.receives() && self.kind_on(pc.away) && open).then(|| {
                if self.plat == "windows" {
                    (pc.output.clone(), format!("Lantern Link: from {}", pc.name))
                } else {
                    (
                        format!("lantern_link.from.{}", hex(&pc.id().0[..4])),
                        format!("Lantern Link: from {}", pc.name),
                    )
                }
            });
            plans.push(Plan {
                id: pc.id(),
                sends: kind.filter(|_| live && wanted),
                plays: live && pc.mode.receives(),
                keep_apps,
                keep_out,
            });
        }
        // Tell each PC whether this one plays its sound, so a PC set to Off
        // or Sends to it (or paused) gets none sent at all.
        // One set to Off is let go of altogether: "Off" ends the connection
        // to that PC, and both sides show it.
        let wants: Vec<(LinkId, bool, bool)> = self
            .saved
            .iter()
            .map(|p| {
                let off = p.mode == Mode::Off && !self.pairing_with(p.id());
                (p.id(), self.wants_sound(p), off)
            })
            .collect();
        if let Some(l) = self.link.as_mut() {
            for (id, on, off) in wants {
                l.set_wants_sound(id, on);
                l.set_off(id, off);
            }
        }
        self.sound_live = plans.iter().any(|p| p.sends.is_some() || p.plays);
        // Open what's needed, close what isn't.
        let mut wanted: Vec<InKind> = Vec::new();
        for p in &plans {
            for k in [&p.sends, &p.keep_apps].into_iter().flatten() {
                if !wanted.contains(k) {
                    wanted.push(k.clone());
                }
            }
        }
        // A stream that died (PipeWire restarted, a mic was unplugged) waits
        // like a failed open before it's opened again.
        let held: Vec<_> = (self.ins.iter())
            .filter_map(|(k, s)| Some((format!("in:{k:?}"), s.held()?)))
            .chain(
                (self.outs.iter())
                    .filter_map(|(id, o)| Some((format!("out:{}", hex(&id.0)), o.held()?))),
            )
            .collect();
        for (k, why) in held {
            if why == Held::Ours {
                self.plays_into_link = true;
                self.speakers.clear();
            }
            self.silent_now(k, Some(why));
        }
        let outs = &self.outs;
        let fine = |id: &LinkId| outs.get(id).is_some_and(|o| o.held().is_none());
        self.outs_fine.retain(|id, _| fine(id));
        for id in outs.keys().filter(|id| fine(id)) {
            let since = *self.outs_fine.entry(*id).or_insert(now);
            if !self.silent.is_empty() && now.saturating_sub(since) >= FINE_AFTER_US {
                self.silent.remove(&format!("out:{}", hex(&id.0)));
            }
        }
        let dead: Vec<String> = self
            .ins
            .iter()
            .filter(|(_, s)| !s.alive())
            .map(|(k, _)| format!("in:{k:?}"))
            .collect();
        for rk in dead {
            self.failed_to_open(rk);
        }
        self.ins.retain(|k, s| wanted.contains(k) && s.alive());
        for k in &wanted {
            if self.ins.contains_key(k) {
                continue;
            }
            let rk = format!("in:{k:?}");
            if !self.may_try(&rk) {
                continue;
            }
            match (self.sound.open_in)(k) {
                Some(s) => {
                    self.ins.insert(k.clone(), s);
                    self.retry.remove(&rk);
                }
                None => self.failed_to_open(rk),
            }
        }
        let keep_outs: Vec<LinkId> = plans
            .iter()
            .filter(|p| p.keep_out.is_some())
            .map(|p| p.id)
            .collect();
        for o in self.outs.values_mut() {
            o.turn();
        }
        let dead: Vec<String> = self
            .outs
            .iter()
            .filter(|(_, o)| !o.alive())
            .map(|(id, _)| format!("out:{}", hex(&id.0)))
            .collect();
        for rk in dead {
            self.failed_to_open(rk);
        }
        self.outs
            .retain(|id, o| keep_outs.contains(id) && o.alive());
        for p in &plans {
            let Some((node, label)) = &p.keep_out else {
                continue;
            };
            if self.outs.contains_key(&p.id) {
                continue;
            }
            let rk = format!("out:{}", hex(&p.id.0));
            if !self.may_try(&rk) {
                continue;
            }
            match (self.sound.open_out)(node, label) {
                Some(o) => {
                    self.outs.insert(p.id, o);
                    self.retry.remove(&rk);
                }
                None => self.failed_to_open(rk),
            }
        }
        self.speakers
            .retain(|id, s| s.0.alive() && plans.iter().any(|p| p.id == *id && p.plays));
        // Send each block that's ready to every PC that gets it.
        let keys: Vec<InKind> = self.ins.keys().cloned().collect();
        for key in keys {
            // At most half a second's worth at a time (all a device holds),
            // so a device that never runs dry can't hold everything else up.
            for _ in 0..MAX_BLOCKS_PER_TICK {
                let Some(samples) = self.ins.get_mut(&key).and_then(|s| s.take_block()) else {
                    break;
                };
                if samples.len() != BLOCK_SAMPLES {
                    continue;
                }
                if !self.silent.is_empty() {
                    self.silent.remove(&format!("in:{key:?}"));
                }
                let block = Block {
                    seq: 0,
                    sent_us: self.link.as_ref().map(|l| l.clock()).unwrap_or(now),
                    samples,
                };
                let peaks = block.peaks();
                for p in plans.iter().filter(|p| p.sends.as_ref() == Some(&key)) {
                    let seq = self.seq.entry(p.id).or_insert(0);
                    let b = Block {
                        seq: *seq,
                        sent_us: block.sent_us,
                        samples: block.samples.clone(),
                    };
                    *seq = seq.wrapping_add(1);
                    if let Some(l) = self.link.as_mut() {
                        let _ = l.send(p.id, &b);
                    }
                    meter(&mut self.meters, p.id, peaks, now);
                }
            }
        }
        // Play what paired PCs send, when this PC is set to play it.
        let clock = self.link.as_ref().map(|l| l.clock()).unwrap_or(now);
        // (One that was stopped stays stopped, through a dropout or a pause
        // too, until "Play again".)
        let saved = &self.saved;
        self.loud.retain(|id, l| {
            plans.iter().any(|p| p.id == *id && p.plays)
                || (l.tripped() && saved.iter().any(|pc| pc.id() == *id && pc.mode.receives()))
        });
        for p in &plans {
            while let Some(mut b) = self.link.as_mut().and_then(|l| l.play_due(p.id, clock)) {
                if !p.plays {
                    continue;
                }
                self.loud
                    .entry(p.id)
                    .or_insert_with(Loud::new)
                    .through(&mut b.samples);
                meter(&mut self.meters, p.id, b.peaks(), now);
                if let Some(o) = self.outs.get_mut(&p.id) {
                    o.push(&b.samples);
                }
                self.play_here(p.id, &b.samples);
            }
        }
    }

    /// Play a paired PC's sound on the speakers here, if that's wanted.
    fn play_here(&mut self, id: LinkId, samples: &[i16]) {
        let pc = self.saved.iter().find(|p| p.id() == id);
        let Some(pc) = pc.filter(|p| self.heard_here(p)) else {
            self.speakers.remove(&id);
            return;
        };
        let (level, label) = (pc.level, format!("Lantern Link: from {}", pc.name));
        if !self.speakers.contains_key(&id) {
            let rk = format!("speakers:{}", hex(&id.0));
            if !self.may_try(&rk) {
                return;
            }
            let node = format!("lantern_link.play.{}", hex(&id.0[..4]));
            match (self.sound.open_speakers)(&node, &label) {
                Some(o) => {
                    self.speakers.insert(id, (o, 0.0));
                    self.retry.remove(&rk);
                }
                None => {
                    self.failed_to_open(rk);
                    return;
                }
            }
        }
        let Some((out, gain)) = self.speakers.get_mut(&id) else {
            return;
        };
        // The slider's place as loudness. Down at once, up over a second.
        let to = level.clamp(0.0, 1.0).powi(3);
        let from = *gain;
        let end = if to > from {
            (from + 0.005).min(to)
        } else {
            to
        };
        *gain = end;
        let n = samples.len().max(1) as f32;
        let samples: Vec<i16> = samples
            .iter()
            .enumerate()
            .map(|(i, s)| (f32::from(*s) * (from + (end - from) * (i as f32 / n))) as i16)
            .collect();
        out.push(&samples);
    }

    /// A paired PC that renamed itself: keep the new name, and open its
    /// sound devices again so other apps see the name the card shows.
    fn sync_names(&mut self) {
        let Some(l) = self.link.as_ref() else { return };
        let changed: Vec<(LinkId, String)> = self
            .saved
            .iter()
            .filter_map(|p| {
                let info = l.peer(p.id()).filter(|i| i.state == PeerState::Paired)?;
                let name = clean_name(&info.name);
                (!info.name.trim().is_empty() && name != p.name).then(|| (p.id(), name))
            })
            .collect();
        if changed.is_empty() {
            return;
        }
        for (id, name) in changed {
            if let Some(p) = self.saved_mut(id) {
                p.name = name;
            }
            self.outs.remove(&id);
            self.speakers.remove(&id);
        }
        self.save_pcs();
    }

    /// Note which PCs' sound came in since the last look.
    fn note_heard(&mut self) {
        let now = self.now();
        let Some(l) = self.link.as_ref() else {
            self.heard.clear();
            return;
        };
        let ids: Vec<LinkId> = self.saved.iter().map(|p| p.id()).collect();
        self.heard.retain(|id, _| ids.contains(id));
        for id in ids {
            let got = l.stats(id).received;
            let e = self.heard.entry(id).or_insert((got, 0));
            if got != e.0 {
                *e = (got, now.max(1));
            }
        }
    }

    /// Sound from `pc` came in during the last two seconds.
    fn hearing(&self, pc: &SavedPc) -> bool {
        self.heard
            .get(&pc.id())
            .is_some_and(|&(_, at)| at > 0 && self.now().saturating_sub(at) < 2_000_000)
    }

    fn tick(&mut self) {
        self.after_sleep();
        self.after_a_switch();
        self.note_heard();
        self.save_again();
        self.sync_names();
        self.ensure_link();
        self.ensure_router();
        let now = self.now();
        if self.settings.home_on && now.saturating_sub(self.last_find) >= FIND_EVERY_US {
            self.last_find = now.max(1);
            let at = self.find_at.clone();
            if let Some(l) = self.link.as_mut() {
                for to in at {
                    let _ = l.find_on_network(to);
                }
            }
        }
        let events = self.link.as_mut().map(|l| l.poll()).unwrap_or_default();
        for ev in events {
            self.on_event(ev);
        }
        self.tick_pairing();
        // Keep saved PCs' addresses up to date when they move.
        let mut moved = false;
        for i in 0..self.saved.len() {
            let id = self.saved[i].id();
            if self.paired_here(id)
                && let Some(a) = self
                    .link
                    .as_ref()
                    .and_then(|l| l.peer_addr(id))
                    .map(|a| a.to_string())
                && self.saved[i].address != a
                && address_fits(self.saved[i].away, &a)
            {
                self.saved[i].address = a;
                moved = true;
            }
        }
        if moved {
            self.save_pcs();
        }
        self.move_sound();
        self.move_video();
    }

    // ---- What the window reads ------------------------------------------

    fn snapshot(&self) -> Value {
        let now = self.now();
        let router = self.router_info();
        // Windows: 0 is the default output, then each output listed. -1: the
        // one picked isn't there.
        let output_index = |name: &str| {
            if name.is_empty() {
                return 0;
            }
            let at = self.devices.outputs.iter().position(|o| o.name == name);
            at.map_or(-1, |i| i as i64 + 1)
        };
        let mic_index = |name: &str| {
            let at = self.devices.mics.iter().position(|m| m.name == name);
            at.map_or(-1, |i| i as i64)
        };
        let peers: Vec<Value> = self
            .saved
            .iter()
            .map(|p| {
                let id = p.id();
                let online = self.online(p);
                // Whether the other PC plays this PC's sound, and whether
                // any sound moves between them now: the delay is only shown
                // then (the figures behind it are kept from earlier).
                let they_play = self.link.as_ref().is_some_and(|l| l.peer_wants_sound(id));
                let coming_in = self.wants_sound(p) && self.hearing(p);
                let going_out = p.mode.sends() && !p.paused && they_play;
                let flowing = online && (coming_in || going_out);
                let delay = if flowing {
                    let l = self.link.as_ref();
                    let here = l.map(|l| l.stats(id).delay_ms_avg).unwrap_or(0.0);
                    let there = l.and_then(|l| l.remote_stats(id)).map(|s| s.delay_ms_avg).unwrap_or(0.0);
                    (if coming_in && here > 0.0 { here } else if going_out { there } else { here }).round() as i64
                } else {
                    0
                };
                let locked = self.link.as_ref().and_then(|l| l.sound_locked(id)).unwrap_or(true);
                json!({ "id": hex(&id.0), "name": p.name, "online": online, "quiet": self.quiet(p), "locked": locked, "paused": p.paused, "mode": p.mode.key(), "source": p.source,
                        "mic": mic_index(&p.mic), "mix": p.mix, "hear": p.hear, "level": p.level, "twin": self.twin(p), "output": output_index(&p.output), "app": p.app, "appThere": self.app_there(&p.app), "sendNote": self.send_note(p), "playNote": self.play_note(p), "tooLoud": self.too_loud(id),
                        "offThere": self.link.as_ref().is_some_and(|l| l.off_there(id)), "delayMs": delay, "away": p.away,
                        "flowing": flowing, "theyPlay": they_play || self.quiet(p), "video": self.video_snapshot(p), "files": self.files_snapshot(p) })
            })
            .collect();
        let found: Vec<Value> = self
            .found()
            .into_iter()
            .map(|(id, name)| json!({ "id": hex(&id.0), "name": name }))
            .collect();
        let seconds = if matches!(self.pair.step, Step::Showing(_) | Step::Code(_)) {
            self.pair.deadline.saturating_sub(now).div_ceil(1_000_000)
        } else {
            300
        };
        let reaching = matches!(self.pair.step, Step::Reaching { .. });
        json!({
            "name": self.settings.name,
            "homeOn": self.settings.home_on,
            "lockOn": self.settings.lock_on,
            "awayOn": self.settings.away_on,
            "firstRun": self.settings.first_run,
            "style": self.settings.style,
            "startAtLogin": self.settings.start_at_login,
            "settingsBlocked": self.blocked.settings,
            "closeToTray": self.settings.close_to_tray,
            "minimizeToTray": self.settings.minimize_to_tray,
            "ownTitleBar": self.settings.own_title_bar,
            "filesFolder": self.settings.files_folder,
            "filesWhere": self.files_where(),
            "videoCard": self.settings.video_card,
            "videoCardThere": self.video.card.as_ref().is_some_and(|c| c.there()),
            "videoCardNote": self.video.card_note,
            "lanternAudioRunning": self.devices.lantern && self.plat != "windows",
            "peers": peers,
            "found": found,
            "mics": self.devices.mics.iter().map(|m| m.label.clone()).collect::<Vec<_>>(),
            "micIds": self.devices.mics.iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
            "outputs": if self.plat == "windows" {
                std::iter::once("Default speakers".to_string())
                    .chain(self.devices.outputs.iter().map(|o| o.label.clone()))
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            },
            // What the devices are known by, in the same order.
            "outputIds": std::iter::once("").chain(self.devices.outputs.iter().map(|o| &o.name[..])).collect::<Vec<_>>(),
            // False for the first moment: nothing is known to be missing yet.
            "listed": self.devices_known,
            "apps": self.devices.apps.iter().map(|a| a.name.clone()).collect::<Vec<_>>(),
            "pairState": self.pair.key(),
            "shownCode": if reaching { String::new() } else { self.pair.code.clone() },
            "pairWith": if self.pair.with.is_empty() { "the other PC".to_string() } else { self.pair.with.clone() },
            "secondsLeft": seconds,
            "pairError": self.pair.error,
            "routerState": if !self.settings.away_on { "checking" } else if self.link.is_none() && (self.blocked.key || !self.trouble.is_empty()) { "stopped" } else { router.state },
            "publicAddress": if self.settings.away_on && router.state == "open" && !router.outside.is_empty() { format!("{}:{}", router.outside, self.router_port) } else { String::new() },
            "trouble": self.shown_trouble(),
            "loginTrouble": self.login_trouble,
            "keyDamaged": self.key_damaged,
            "version": env!("CARGO_PKG_VERSION"),
            "soundWorks": self.sound.works && self.list_answered,
        })
    }

    fn levels(&self) -> Value {
        let now = self.now();
        let mut out = serde_json::Map::new();
        for p in &self.saved {
            if p.paused || p.mode == Mode::Off || !self.online(p) {
                continue;
            }
            if let Some(m) = self.meters.get(&p.id()) {
                // Falls by half every 150 ms after the last loud moment.
                let fall = 0.5f32.powf(now.saturating_sub(m.at) as f32 / 150_000.0);
                out.insert(
                    hex(&p.id().0),
                    json!([shown_level(m.l * fall), shown_level(m.r * fall)]),
                );
            }
        }
        Value::Object(out)
    }

    fn report(&self) -> String {
        let online = self.saved.iter().filter(|p| self.online(p)).count();
        let t = self.link.as_ref().map(|l| l.totals()).unwrap_or_default();
        let mut s = format!(
            "Lantern Link {} on {}\n",
            env!("CARGO_PKG_VERSION"),
            system_name()
        );
        s += &format!("Lock: {}\n", lantern_lock::ABOUT);
        s += &format!(
            "Link running: {}\n",
            if self.link.is_some() {
                "yes"
            } else if self.settings.first_run {
                "not yet, the welcome page isn't finished"
            } else if self.blocked.settings || self.blocked.folder {
                "no, its settings couldn't be read"
            } else if !self.settings.home_on && !self.settings.away_on {
                "no, both switches are off"
            } else if self.trouble.is_empty() {
                "not yet, it's starting"
            } else {
                "no, it couldn't start"
            }
        );
        if self.blocked.any() || self.blocked.folder {
            let mut what = Vec::new();
            if self.blocked.folder {
                what.push("the settings folder");
            }
            if self.blocked.settings {
                what.push("settings");
            }
            if self.blocked.pcs {
                what.push("paired PCs");
            }
            if self.blocked.key {
                what.push("this PC's key");
            }
            s += &format!("Not allowed to read or save: {}\n", what.join(", "));
        }
        if self.blocked.settings || self.blocked.folder {
            s += "Settings: couldn't be read, so the switches below are what Lantern Link is using now, not what was saved\n";
        }
        let sound = match (self.plat, self.sound.works, self.list_answered) {
            ("windows", false, _) => "Windows sound not reached",
            ("windows", true, false) => "Windows sound found but not answering",
            ("windows", true, true) => "Windows sound found",
            (_, false, _) => "PipeWire not found",
            (_, true, false) => "PipeWire found but not answering or not handling sound",
            (_, true, true) => "PipeWire found",
        };
        s += &format!("Sound: {sound}\n");
        s += &format!("Paired PCs: {}, connected: {online}\n", self.saved.len());
        // One line per PC, numbered rather than named, so the report holds
        // no PC names.
        for (n, p) in self.saved.iter().enumerate() {
            let mode = match p.mode {
                Mode::Send => "sends to it",
                Mode::Receive => "receives from it",
                Mode::Both => "both ways",
                Mode::Off => "off",
            };
            let sends = if p.mode.sends() {
                match p.source.as_str() {
                    "mic" => ", sends a microphone",
                    "apps" => ", sends chosen apps",
                    "lantern" => ", sends a Lantern Audio mix",
                    _ => ", sends everything you hear",
                }
            } else {
                ""
            };
            s += &format!(
                "PC {}: {mode}{sends}{}{}{}\n",
                n + 1,
                if p.away {
                    ", in another home"
                } else {
                    ", at home"
                },
                if p.paused { ", paused" } else { "" },
                if self.online(p) {
                    ", connected"
                } else {
                    ", not connected"
                }
            );
            s += &self.video_report(p);
            s += &self.files_report(p);
        }
        if let Some(c) = self.video.card.as_ref().filter(|c| c.there()) {
            s += &format!(
                "Graphics card for video: {}, {}\n",
                if self.settings.video_card {
                    "on"
                } else {
                    "off"
                },
                c.report()
            );
        }
        s += &format!(
            "Lock the sound: {}\n",
            if self.settings.lock_on { "on" } else { "off" }
        );
        s += &format!(
            "Link with my PCs at home: {}\n",
            if self.settings.home_on { "on" } else { "off" }
        );
        s += &format!(
            "PC in another home: {}\n",
            if self.settings.away_on && self.link.is_none() {
                "on, stopped because Link isn't running".into()
            } else if self.settings.away_on {
                format!("on, router {}", self.router_info().state)
            } else {
                "off".into()
            }
        );
        s += &format!(
            "Start at login: {}\n",
            if self.settings.start_at_login {
                "on"
            } else {
                "off"
            }
        );
        if !self.login_trouble.is_empty() {
            s += "Start at login problem: the login entry couldn't be saved or removed\n";
        }
        s += &format!(
            "Closing the window: {}; minimizing: {}\n",
            if self.settings.close_to_tray {
                "keeps running in the tray"
            } else {
                "quits"
            },
            if self.settings.minimize_to_tray {
                "goes to the tray"
            } else {
                "stays on the taskbar"
            }
        );
        s += &format!("Pairing: {}\n", self.pair.key());
        s += &format!(
            "Packets: {} sent, {} refused, {} from outside allowed networks, {} unreadable, {} hellos from the internet\n",
            t.sent, t.refused, t.outside, t.malformed, t.far_hellos
        );
        // Each paired PC as a number: no names, addresses or ids.
        for (i, p) in self.saved.iter().enumerate() {
            let Some(l) = self.link.as_ref() else { break };
            let (id, on) = (p.id(), self.online(p));
            s += &format!(
                "PC {}: {}, {}{}\n",
                i + 1,
                if on { "connected" } else { "not connected" },
                p.mode.key(),
                if p.paused { ", paused" } else { "" }
            );
            let line = |what: &str, t: &LinkStats| {
                format!(
                    "  {what}: {} received, {} lost, {} late, ran empty {} times, {} skipped, delay {:.0} ms now and {:.0} ms at most, waiting {:.0} ms{}\n",
                    t.received,
                    t.lost,
                    t.late,
                    t.underruns,
                    t.trimmed,
                    t.delay_ms_avg,
                    t.delay_ms_max,
                    t.buffer_ms,
                    // Only known for sound that comes in here.
                    if t.stall_ms_max > 0.0 {
                        format!(
                            ", held up on the way {} times lately, once for {:.0} ms",
                            t.stalls, t.stall_ms_max
                        )
                    } else {
                        String::new()
                    }
                )
            };
            let here = l.stats(id);
            if here.received > 0 {
                s += &line("Its sound here", &here);
            }
            if let Some(there) = l.remote_stats(id).filter(|t| t.received > 0) {
                s += &line("This PC's sound there", &there);
            }
            if self.too_loud(id) {
                s += "  Stopped for being dangerously loud\n";
            }
        }
        if !self.last_problem.is_empty() {
            s += &format!("Last problem: {}\n", self.last_problem);
        }
        s.truncate(s.trim_end().len());
        s
    }
}

/// A meter's level, 0..1, on a scale that matches what ears hear: -60 dB
/// and below is empty, full scale is full.
fn shown_level(peak: f32) -> f64 {
    if peak <= 0.001 {
        return 0.0;
    }
    (((20.0 * peak.log10()) + 60.0) / 60.0).clamp(0.0, 1.0) as f64
}

fn meter(meters: &mut HashMap<LinkId, Meter>, id: LinkId, (l, r): (f32, f32), now: u64) {
    let m = meters.entry(id).or_default();
    let fall = 0.5f32.powf(now.saturating_sub(m.at) as f32 / 150_000.0);
    *m = Meter {
        l: l.max(m.l * fall),
        r: r.max(m.r * fall),
        at: now,
    };
}

/// An address that may be saved for a PC: any address for a PC in another
/// home, a home or private one for a PC at home (the only kind kept when
/// the PCs are loaded again).
fn address_fits(away: bool, address: &str) -> bool {
    !address.is_empty()
        && (away
            || address
                .parse::<SocketAddr>()
                .is_ok_and(|a| lantern_link::net::allowed(a.ip())))
}

/// Saved files this account may not open.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Blocked {
    settings: bool,
    pcs: bool,
    key: bool,
    /// The lantern-link folder itself can't be made (the .config folder
    /// belongs to the administrator), so nothing can be saved at all.
    folder: bool,
}

/// "so a", "so a and b", "so a, b and c".
fn join_parts(parts: &[&str]) -> String {
    match parts {
        [] => "so some of it won't work".to_string(),
        [one] => format!("so {one}"),
        [rest @ .., last] => format!("so {} and {last}", rest.join(", ")),
    }
}

impl Blocked {
    fn check(dir: &std::path::Path) -> Blocked {
        // Any reason but "it isn't there": a backup or virus scanner can
        // hold a file for a moment.
        let denied =
            |r: std::io::Result<()>| r.is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound);
        // A missing folder is made now (it would be at the first save): if
        // that isn't allowed, nothing can be saved.
        let folder = !dir.exists()
            && std::fs::create_dir_all(dir).is_err_and(|e| {
                matches!(
                    e.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
                )
            });
        let all = folder || denied(std::fs::read_dir(dir).map(|_| ()));
        let file = |f: &str| all || denied(std::fs::File::open(dir.join(f)).map(|_| ()));
        Blocked {
            settings: file("settings.json"),
            pcs: file("pcs.json"),
            key: file("link-key"),
            folder,
        }
    }

    fn any(self) -> bool {
        self.settings || self.pcs || self.key
    }

    /// `linking`: Link is running anyway (turned on by hand after the
    /// settings couldn't be read), so the text doesn't say it isn't.
    fn text(self, linking: bool) -> String {
        let mut parts = Vec::new();
        if (self.key || self.settings) && !linking {
            parts.push("it isn't linking");
        }
        if self.folder {
            parts.push("it can't save anything");
            let what = join_parts(&parts);
            return format!(
                "Lantern Link isn't allowed to make its settings folder ({SAVE_FOLDER}), {what} until that's fixed. This usually happens after an app was run as administrator{SUDO}, because the folder it goes in then belongs to the administrator."
            );
        }
        if self.pcs {
            parts.push("your paired PCs don't show");
        }
        if self.settings || self.pcs {
            parts.push("it won't save changes");
        }
        let what = join_parts(&parts);
        format!(
            "Lantern Link isn't allowed to open some of its saved files (in {SAVE_FOLDER_IN}), {what} until that's fixed. This usually happens after Lantern Link was run as administrator{SUDO}, because the files then belong to the administrator. The files haven't been changed."
        )
    }
}

// Where the saved files are, in the words each system's people know.
#[cfg(not(windows))]
const SAVE_FOLDER: &str = "lantern-link, inside the .config folder in your home folder";
#[cfg(windows)]
const SAVE_FOLDER: &str = "Lantern Link, inside AppData\\Roaming in your user folder";
#[cfg(not(windows))]
const SAVE_FOLDER_IN: &str =
    "the lantern-link folder, inside the .config folder in your home folder";
#[cfg(windows)]
const SAVE_FOLDER_IN: &str = "the Lantern Link folder, inside AppData\\Roaming in your user folder";
#[cfg(not(windows))]
const FULL_PLACE: &str = "your home folder";
#[cfg(windows)]
const FULL_PLACE: &str = "your drive";
#[cfg(not(windows))]
const SUDO: &str = " (with sudo)";
#[cfg(windows)]
const SUDO: &str = "";

/// With no answer from the exact address this long after starting, a PC
/// answering from the same internet address on another port will do.
const NEAR_AFTER_US: u64 = 2_000_000;

/// Which of the PCs heard from lately (their ids and addresses) is the one
/// at the typed address. The exact address comes first: at home two copies
/// of Link can share an IP address on different ports. Over the internet a
/// router may change the port on the way, so after a moment the same IP
/// address will do when nothing matches exactly, but only a PC that showed
/// up since the reaching started. Another PC in that home (they all share
/// one internet address) that was already talking to this one is never
/// taken for the one typed.
fn answer_from(
    heard: &[(LinkId, SocketAddr)],
    target: SocketAddr,
    away: bool,
    waited_us: u64,
    before: &[LinkId],
) -> Option<usize> {
    heard.iter().position(|(_, a)| *a == target).or_else(|| {
        (away && waited_us >= NEAR_AFTER_US)
            .then(|| {
                heard
                    .iter()
                    .position(|(id, a)| a.ip() == target.ip() && !before.contains(id))
            })
            .flatten()
    })
}

/// The system's name and version, like "Linux Mint 22.1" or "SteamOS".
/// Windows' own version, from its build number (Windows 11 still calls
/// itself "Windows 10" in the product name, so that isn't used).
#[cfg(windows)]
fn system_name() -> String {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            key: isize,
            sub: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut std::ffi::c_void,
            size: *mut u32,
        ) -> i32;
    }
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002_u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x2;
    let w = |t: &str| t.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (sub, val) = (
        w("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
        w("CurrentBuild"),
    );
    let mut buf = [0u16; 32];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: a plain read of one short registry value into our buffer.
    let ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            sub.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    } == 0;
    let build: Option<u32> = ok
        .then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).min(buf.len())]))
        .and_then(|t| t.trim_end_matches('\0').trim().parse().ok());
    match build {
        Some(b) if b >= 22000 => format!("Windows 11 (build {b})"),
        Some(b) => format!("Windows 10 (build {b})"),
        None => "Windows".into(),
    }
}

#[cfg(not(windows))]
fn system_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| {
                l.strip_prefix("PRETTY_NAME=")
                    .map(|v| v.trim_matches(|c| c == '"' || c == '\'').to_string())
            })
        })
        .filter(|v| {
            !v.is_empty() && v.len() < 80 && v.chars().all(|c| c.is_ascii_graphic() || c == ' ')
        })
        .unwrap_or_else(|| std::env::consts::OS.into())
}

/// The name of a PC that wants a code typed, for the question. A name can
/// say anything, so one with a code's worth of digits in it isn't shown: it
/// must never look like the code to type.
fn asker(name: &str) -> String {
    if name.chars().filter(|c| c.is_numeric()).count() >= 6 {
        return String::new();
    }
    name.to_string()
}

/// Whether typed address text names a port ("192.168.0.42:47801",
/// "[::1]:47801"), as opposed to a bare address ("192.168.0.42", "::1").
fn has_port(t: &str) -> bool {
    let t = t.trim();
    if let Some(rest) = t.strip_prefix('[') {
        return rest.contains("]:");
    }
    t.rsplit_once(':')
        .is_some_and(|(host, _)| !host.contains(':'))
}

/// "" when the text looks like an address (four numbers 0-255, or a plain
/// host name, either one perhaps with ":" and a port), else a plain reason.
/// Nothing is looked up.
pub fn check_address(text: &str) -> String {
    let mut a = text.trim();
    if a.is_empty() {
        return "Type the other PC's address first.".into();
    }
    if let Some((host, port)) = a.rsplit_once(':')
        && !host.contains(':')
        && !host.is_empty()
    {
        if port.parse::<u16>().map_or(true, |p| p == 0) {
            return "The number after the colon has to be between 1 and 65535.".into();
        }
        a = host;
    }
    let parts: Vec<&str> = a.split('.').collect();
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if parts.len() == 4 && parts.iter().all(|p| all_digits(p) && p.len() <= 3) {
        if parts.iter().any(|p| p.parse::<u32>().unwrap_or(999) > 255) {
            return "That address has a number bigger than 255. Check it for a typo.".into();
        }
        if parts.iter().any(|p| p.len() > 1 && p.starts_with('0')) {
            return "Leave out zeros at the front of a number. For example, type 0 instead of 000."
                .into();
        }
        return String::new();
    }
    if parts.iter().all(|p| all_digits(p)) {
        return "That address needs four numbers with dots between them.".into();
    }
    let label_ok = |p: &str| {
        let b = p.as_bytes();
        !b.is_empty()
            && b.len() <= 63
            && b[0].is_ascii_alphanumeric()
            && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
    };
    if a.len() <= 253 && parts.iter().all(|p| label_ok(p)) {
        return String::new();
    }
    "That doesn't look like an address. Check it for a typo.".into()
}

/// The working Lantern Link, running in the background.
pub struct Engine {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn arg_str(args: &[Value], i: usize) -> String {
    match args.get(i) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn arg_bool(args: &[Value], i: usize) -> bool {
    args.get(i).and_then(|v| v.as_bool()).unwrap_or(false)
}

fn arg_index(args: &[Value], i: usize) -> Option<usize> {
    args.get(i)
        .and_then(|v| v.as_f64())
        .filter(|n| *n >= 0.0 && n.fract() == 0.0)
        .map(|n| n as usize)
}

impl Engine {
    pub fn start(opts: Options) -> Engine {
        let (mut settings, settings_lost) = opts
            .dir
            .as_ref()
            .map(|d| Settings::load(&d.join("settings.json")))
            .unwrap_or_default();
        // A settings folder this account may not open (made by running
        // Lantern Link with sudo once): say so, and don't show the welcome
        // page as if everything had been reset.
        let blocked = opts
            .dir
            .as_ref()
            .map(|d| Blocked::check(d))
            .unwrap_or_default();
        if blocked.any() {
            settings.first_run = false;
        }
        // Its saved choices can't be read: share less, never more. Linking
        // stays off until the file can be read (or it's turned on by hand).
        if blocked.settings {
            settings.home_on = false;
            settings.away_on = false;
        }
        let saved = opts
            .dir
            .as_ref()
            .map(|d| load_pcs(&d.join("pcs.json")))
            .unwrap_or_default();
        let (saved, damaged) = saved;
        let damaged = damaged && !blocked.pcs;
        let old_key = opts
            .dir
            .as_ref()
            .and_then(|d| std::fs::read(d.join(KEY_LOST_FILE)).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        // The device list has its own thread (see ask_for_devices). It ends
        // when the engine does, as its question channel closes.
        let mut opts = opts;
        let mut list = std::mem::replace(&mut opts.sound.list, Box::new(|| None));
        let (ask_tx, ask_rx) = channel::<()>();
        let (answer_tx, answer_rx) = channel::<Option<Devices>>();
        let _ = std::thread::Builder::new()
            .name("lantern-link-devices".into())
            .spawn(move || {
                while ask_rx.recv().is_ok() {
                    if answer_tx.send(list()).is_err() {
                        break;
                    }
                }
            });
        let video = video::Video::new(
            opts.video,
            opts.dir.as_deref(),
            &mut settings,
            !blocked.settings,
        );
        let state = Arc::new(Mutex::new(State {
            bind: opts.bind,
            find_at: opts.find_at,
            dir: opts.dir,
            make_lock: opts.make_lock,
            key_damaged: false,
            sound: opts.sound,
            video,
            files_kept: None,
            files_to: lantern_link::files::save_folder(),
            files_other: HashMap::new(),
            files_seen: HashSet::new(),
            router_look: opts.router,
            router_port: opts.router_port,
            plat: opts.plat,
            settings,
            saved,
            looked: None,
            link: None,
            trouble: String::new(),
            removed: None,
            lost: match (damaged, settings_lost && !blocked.settings) {
                (true, _) => LIST_LOST,
                (_, true) => SETTINGS_LOST,
                _ => "",
            },
            old_key,
            last_problem: if damaged {
                "the list of paired PCs was damaged"
            } else {
                ""
            },
            link_retry: 0,
            restart_link: false,
            last_find: 0,
            pair: Pairing::idle(),
            asks_after: 0,
            asks_ended: 0,
            used_codes: Vec::new(),
            router: None,
            closing: Vec::new(),
            ins: HashMap::new(),
            outs: HashMap::new(),
            speakers: HashMap::new(),
            plays_into_link: false,
            save_at: 0,
            loud: HashMap::new(),
            heard: HashMap::new(),
            sound_live: false,
            retry: HashMap::new(),
            silent: HashMap::new(),
            outs_fine: HashMap::new(),
            seq: HashMap::new(),
            meters: HashMap::new(),
            devices: Devices::default(),
            devices_known: false,
            last_list: 0,
            list_answered: true,
            list_fails: 0,
            list_ask: Some(ask_tx),
            list_answers: Some(answer_rx),
            list_pending: false,
            login_trouble: String::new(),
            unsaved_settings: false,
            blocked,
            save_error: None,
            unsaved_pcs: false,
            last_save_try: 0,
            skew_us: 0,
        }));
        if let Ok(mut s) = state.lock() {
            s.tick();
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sp) = (state.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("lantern-link".into())
            .spawn(move || {
                lantern_link::turns::take(lantern_link::turns::Turn::Link);
                while !sp.load(Ordering::Relaxed) {
                    // Every millisecond while a PC is online to send to or
                    // play from, less often when only Link is listening (even
                    // with devices kept open for apps), and rarely when it's off, so a
                    // laptop's battery isn't used up waiting.
                    let rest = st.lock().map_or(50, |mut s| {
                        s.tick();
                        if s.sound_live || s.video.live() || s.files_busy() {
                            1
                        } else if s.link.is_some() || s.pair.busy() {
                            5
                        } else {
                            50
                        }
                    });
                    std::thread::sleep(Duration::from_millis(rest));
                }
            })
            .ok();
        Engine {
            state,
            stop,
            thread,
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut s)
    }

    /// Why "Start when I log in" couldn't be set ("" when it could).
    pub fn set_login_trouble(&self, why: &str) {
        self.with(|s| s.login_trouble = why.to_string())
    }

    pub fn snapshot(&self) -> Value {
        self.with(|s| s.snapshot())
    }

    pub fn levels(&self) -> Value {
        self.with(|s| s.levels())
    }

    /// Where the pictures being watched are, for `picture`.
    pub fn watched(&self) -> Watched {
        self.with(|s| s.video.watched.clone())
    }

    /// Run one of the window's commands (see docs/APP-WINDOW.md). Unknown
    /// commands and bad arguments give `false`.
    pub fn call(&self, cmd: &str, args: &[Value]) -> Value {
        if cmd == "filesShow" {
            let id = unhex::<16>(&arg_str(args, 0)).map(LinkId);
            let side = id.and_then(|id| self.with(|s| s.files_to_show(id)));
            return json!(side.is_some_and(|s| lantern_link::files::show_saved(&s)));
        }
        self.with(|s| {
            let id_of = |s: &State, i: usize| -> Option<LinkId> {
                let id = LinkId(unhex::<16>(&arg_str(args, i))?);
                s.saved.iter().any(|p| p.id() == id).then_some(id)
            };
            let change = |s: &mut State, f: &dyn Fn(&mut SavedPc, &Devices) -> bool| -> Value {
                let Some(id) = id_of(s, 0) else { return json!(false) };
                let devices = s.devices.clone();
                let ok = s.saved_mut(id).is_some_and(|p| f(p, &devices));
                if ok {
                    s.save_pcs();
                }
                json!(ok)
            };
            match cmd {
                "setMode" => {
                    let Some(m) = Mode::from_key(&arg_str(args, 1)) else { return json!(false) };
                    change(s, &|p, _| {
                        p.mode = m;
                        true
                    })
                }
                "setSource" => {
                    let src = arg_str(args, 1);
                    let windows = s.plat == "windows";
                    if !SOURCES.contains(&src.as_str()) || (src == "lantern" && (!s.devices.lantern || windows)) {
                        return json!(false);
                    }
                    change(s, &|p, d| {
                        p.source = src.clone();
                        // With only one there's nothing to pick; else the
                        // person does, before anything is sent.
                        if src == "mic"
                            && p.mic.is_empty()
                            && let [m] = &d.mics[..]
                        {
                            p.mic = m.name.clone();
                        }
                        true
                    })
                }
                "setMix" => {
                    let mix = arg_str(args, 1);
                    if !MIXES.contains(&mix.as_str()) {
                        return json!(false);
                    }
                    change(s, &|p, _| {
                        p.mix = mix.clone();
                        true
                    })
                }
                "setMic" => {
                    let Some(i) = arg_index(args, 1) else { return json!(false) };
                    // Which device the window showed there: the list may have
                    // changed since, and then nothing is picked.
                    let shown = arg_str(args, 2);
                    change(s, &|p, d| match d.mics.get(i) {
                        Some(m) if shown.is_empty() || shown == m.name => {
                            p.mic = m.name.clone();
                            true
                        }
                        _ => false,
                    })
                }
                // Linux: whether its sound plays on the speakers here, and
                // how loud (0 to 1).
                "setHear" if s.plat == "windows" => json!(false),
                "setHear" => {
                    let on = arg_bool(args, 1);
                    let level = args.get(2).and_then(|v| v.as_f64()).unwrap_or(1.0);
                    if !(0.0..=1.0).contains(&level) {
                        return json!(false);
                    }
                    let Some(id) = id_of(s, 0) else { return json!(false) };
                    let later = s.now() + SAVE_SLIDER_US;
                    let Some(p) = s.saved_mut(id) else { return json!(false) };
                    let switched = p.hear != on;
                    (p.hear, p.level) = (on, level as f32);
                    if switched {
                        s.plays_into_link = false;
                    }
                    // Saving waits for the disk, and a slider moves often.
                    s.save_at = later;
                    json!(true)
                }
                // No outputs to pick on Linux: sound settings do that.
                "setOutput" if s.plat != "windows" => json!(false),
                "setOutput" => {
                    let Some(i) = arg_index(args, 1) else { return json!(false) };
                    // As for setMic.
                    let shown = arg_str(args, 2);
                    let r = change(s, &|p, d| {
                        p.output = match i {
                            0 => String::new(),
                            _ => match d.outputs.get(i - 1) {
                                Some(o) if shown.is_empty() || shown == o.name => o.name.clone(),
                                _ => return false,
                            },
                        };
                        true
                    });
                    // Open it again on the new output.
                    if r == json!(true)
                        && let Some(id) = id_of(s, 0)
                    {
                        s.outs.remove(&id);
                        // What was wrong with the last one says nothing here.
                        let key = format!("out:{}", hex(&id.0));
                        s.silent.remove(&key);
                        s.retry.remove(&key);
                    }
                    r
                }
                // Windows: the one app to send, by its program file.
                "setApp" if s.plat != "windows" => json!(false),
                "setApp" => {
                    let app = arg_str(args, 1);
                    let app: String = app.chars().filter(|c| !c.is_control()).take(1000).collect();
                    if !crate::sound::app_known(&app) {
                        return json!(false);
                    }
                    change(s, &|p, _| {
                        p.app = app.clone();
                        true
                    })
                }
                "setPaused" => {
                    let on = arg_bool(args, 1);
                    change(s, &|p, _| {
                        p.paused = on;
                        true
                    })
                }
                "playAgain" => {
                    let Some(l) = id_of(s, 0).and_then(|id| s.loud.get_mut(&id)) else { return json!(false) };
                    l.again();
                    json!(true)
                }
                "filesSend" => {
                    let Some(id) = id_of(s, 0) else { return json!("That PC isn't paired any more.") };
                    json!(s.files_send(id, args.get(1)))
                }
                "filesAnswer" => {
                    let Some(id) = id_of(s, 0) else { return json!(false) };
                    json!(s.files_answer(id, &arg_str(args, 1), arg_bool(args, 2), args.get(3)))
                }
                "filesAlways" => {
                    let Some(id) = id_of(s, 0) else { return json!(false) };
                    json!(s.files_always(id, arg_bool(args, 1)))
                }
                "filesReveal" => {
                    let Some(id) = id_of(s, 0) else { return json!(false) };
                    json!(s.files_reveal(id, &arg_str(args, 1)))
                }
                "filesFolder" => json!(s.files_folder(&arg_str(args, 0))),
                "filesStop" => {
                    let (Some(id), Some(l)) = (id_of(s, 0), s.link.as_mut()) else { return json!(false) };
                    l.stop_files(id, arg_str(args, 1) == "out");
                    json!(true)
                }
                "videoStart" => {
                    let Some(id) = id_of(s, 0) else { return json!("That PC isn't paired any more.") };
                    json!(s.video_start(id, &arg_str(args, 1), &arg_str(args, 2)))
                }
                "videoStop" => {
                    let Some(id) = id_of(s, 0) else { return json!(false) };
                    s.video_stop(id);
                    json!(true)
                }
                "videoWatch" => {
                    let Some(id) = id_of(s, 0) else { return json!(false) };
                    json!(s.video_watch(id, arg_bool(args, 1)))
                }
                "videoQuality" => {
                    let (rows, fps) = (arg_index(args, 1).unwrap_or(0), arg_index(args, 2).unwrap_or(0));
                    let q = Quality { rows, fps: fps as u32, sharp: arg_bool(args, 3) };
                    if q.sane() != q {
                        return json!(false);
                    }
                    change(s, &|p, _| {
                        p.video = q;
                        true
                    })
                }
                "videoThings" => s.video_things(),
                "remove" => {
                    let Some(id) = id_of(s, 0) else { return json!(false) };
                    s.video_stop(id);
                    s.video_watch(id, false);
                    if let Some(l) = s.link.as_mut() {
                        let _ = l.forget(id);
                    }
                    if let Some(f) = s.files_kept.as_mut() {
                        f.forget(id);
                    }
                    s.files_other.remove(&id);
                    s.saved.retain(|p| p.id() != id);
                    s.outs.remove(&id);
                    s.meters.remove(&id);
                    s.save_pcs();
                    json!(true)
                }
                "rename" => {
                    let n = clean_name(&arg_str(args, 0));
                    if n != s.settings.name {
                        s.settings.name = n.clone();
                        s.save_settings();
                        // The new name goes out with a fresh start of Link.
                        s.restart_link = true;
                    }
                    json!(n)
                }
                "startPair" => json!(s.start_pair(&arg_str(args, 0))),
                "checkAddress" => json!(check_address(&arg_str(args, 0))),
                "connectTo" => json!(s.connect_to(&arg_str(args, 0), arg_bool(args, 1))),
                "submitCode" => json!(s.submit_code(&arg_str(args, 0))),
                "cancelPair" => {
                    s.cancel_pair();
                    json!(true)
                }
                "setLock" => {
                    s.settings.lock_on = arg_bool(args, 0);
                    let on = s.settings.lock_on;
                    if let Some(l) = s.link.as_mut() {
                        l.set_lock_sound(on);
                    }
                    s.save_settings();
                    json!(true)
                }
                "setHome" => {
                    let on = arg_bool(args, 0);
                    if on != s.settings.home_on {
                        s.settings.home_on = on;
                        if !on && s.pair.busy() && !s.pair.away {
                            s.fail_pairing("Pairing stopped because \"Link with my PCs at home\" was turned off.");
                        }
                        if !on {
                            s.video_goodbye(false);
                        }
                        if let Some(l) = s.link.as_mut() {
                            // They're told now: afterwards nothing goes to
                            // them any more.
                            for p in s.saved.iter().filter(|p| !on && !p.away) {
                                l.set_off(p.id(), true);
                            }
                            l.set_allow_home(on);
                        }
                        if on {
                            if let Some(l) = s.link.as_mut() {
                                for p in s.saved.iter().filter(|p| !p.away) {
                                    let _ = l.remember(p.id(), p.key, &p.name, &p.address);
                                }
                            }
                        } else {
                            s.restart_without_switched_off();
                        }
                        s.last_find = 0;
                        s.save_settings();
                    }
                    json!(true)
                }
                "setAway" => {
                    let on = arg_bool(args, 0);
                    if on != s.settings.away_on {
                        s.settings.away_on = on;
                        if !on && s.pair.busy() && s.pair.away {
                            s.fail_pairing("Pairing stopped because \"Link with a PC in another home\" was turned off.");
                        }
                        if on {
                            if let Some(l) = s.link.as_mut() {
                                l.set_allow_internet(true);
                                for p in s.saved.iter().filter(|p| p.away) {
                                    let _ = l.remember(p.id(), p.key, &p.name, &p.address);
                                }
                            }
                        } else {
                            s.video_goodbye(false);
                            // At once, also while a PC at home is being
                            // paired: nothing outside is heard any more.
                            if let Some(l) = s.link.as_mut() {
                                for p in s.saved.iter().filter(|p| p.away) {
                                    l.set_off(p.id(), true);
                                }
                                l.set_allow_internet(false);
                            }
                            s.restart_without_switched_off();
                        }
                        // The old run stops: turned off, its opening closes
                        // (quitting waits for that); turned on, a new run
                        // starts on the next tick and takes the opening over.
                        s.drop_router();
                        s.save_settings();
                    }
                    json!(true)
                }
                "set" => {
                    let key = arg_str(args, 0);
                    let v = args.get(1).cloned().unwrap_or(Value::Null);
                    let st = &mut s.settings;
                    let ok = match (key.as_str(), &v) {
                        ("style", Value::String(x)) if STYLES.contains(&x.as_str()) => {
                            st.style = x.clone();
                            true
                        }
                        ("firstRun", Value::Bool(b)) => {
                            // The welcome page only ever finishes.
                            st.first_run = st.first_run && *b;
                            true
                        }
                        ("startAtLogin", Value::Bool(b)) => {
                            st.start_at_login = *b;
                            true
                        }
                        ("closeToTray", Value::Bool(b)) => {
                            st.close_to_tray = *b;
                            true
                        }
                        ("minimizeToTray", Value::Bool(b)) => {
                            st.minimize_to_tray = *b;
                            true
                        }
                        ("ownTitleBar", Value::Bool(b)) => {
                            st.own_title_bar = *b;
                            true
                        }
                        ("videoCard", Value::Bool(b)) => {
                            st.video_card = *b;
                            s.video.card_note.clear();
                            true
                        }
                        _ => false,
                    };
                    if ok {
                        s.save_settings();
                    }
                    json!(ok)
                }
                "newKey" => json!(s.new_key()),
                "reportText" => json!(s.report()),
                _ => json!(false),
            }
        })
    }

    /// Test helper: move this engine's clock on (and the core's with it).
    #[cfg(test)]
    fn skip(&self, us: u64) {
        self.with(|s| {
            s.skew_us += us;
            if let Some(l) = s.link.as_mut() {
                l.clock_skew_us += us as i64;
            }
        })
    }

    #[cfg(test)]
    fn set_find_at(&self, at: Vec<SocketAddr>) {
        self.with(|s| {
            s.find_at = at;
            s.last_find = 0;
        })
    }

    /// Test helper: sound blocks that arrived from a paired PC (by id).
    #[cfg(test)]
    fn received_from(&self, id: &str) -> u64 {
        let id = unhex::<16>(id).map(LinkId);
        self.with(|s| match (s.link.as_ref(), id) {
            (Some(l), Some(id)) => l.stats(id).received,
            _ => 0,
        })
    }

    #[cfg(test)]
    fn my_addr(&self) -> Option<SocketAddr> {
        self.with(|s| s.link.as_ref().and_then(|l| l.address().parse().ok()))
    }
}

impl Engine {
    /// Stop: say goodbye to the other PCs and close the router's opening,
    /// waiting for it, and Link's port. Nothing works after this.
    pub fn close(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // Close the router's opening (if any), waiting for it since the app
        // is about to end, and Link's port.
        let (router, closing) = self.with(|s| {
            if s.save_at != 0 {
                s.save_pcs();
            }
            s.video_goodbye(true);
            s.video.finish();
            s.say_goodbye(true);
            let on_the_way = s.link.take().map(|mut l| l.take_files());
            for mut f in on_the_way.into_iter().chain(s.files_kept.take()) {
                f.finish();
            }
            (s.router.take(), std::mem::take(&mut s.closing))
        });
        for r in router.into_iter().chain(closing) {
            r.finish();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(all(test, live_sound))]
#[path = "engine/live.rs"]
mod live;
// Named by path so Windows, which shares this file, finds it too.
#[cfg(test)]
#[path = "engine/tests.rs"]
mod tests;
