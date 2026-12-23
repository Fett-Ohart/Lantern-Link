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
use crate::video::{CameraOut, Quality, Things, VideoSystem, what_from_key};
use lantern_link::video::{AV1, VP9, What};
use lantern_video::card::{Card, Helper};
use lantern_video::live::{OpenEye, SendState, Sending, Shot, Showing, Trouble, top_speed};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Starting speeds in bits a second: careful over the internet, where the
/// way out of a home is often narrow. Both find their own level in seconds.
const START_HOME: u32 = 14_000_000;
const START_AWAY: u32 = 3_000_000;
/// The most sent to another home, whatever the picture.
const MOST_AWAY: u32 = 25_000_000;
/// A picture that was being watched stays this long after the other PC
/// stopped showing it, in case it's just starting something else.
const LINGER_US: u64 = 2_000_000;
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
    quality: Quality,
}

/// What's watched from one PC.
struct In {
    showing: Arc<Showing>,
    /// When the other PC last offered something.
    offered: u64,
    camera: Option<Box<dyn CameraOut>>,
    camera_n: u64,
    camera_retry: u64,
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
    open: Box<dyn Fn(What, &str) -> OpenEye + Send>,
    #[allow(clippy::type_complexity)]
    open_out:
        Option<Box<dyn FnMut(&str, &str, (usize, usize)) -> Option<Box<dyn CameraOut>> + Send>>,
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
    /// Captures being closed (a desktop or camera may take a moment).
    leaving: Vec<std::thread::JoinHandle<()>>,
}

impl Video {
    pub(super) fn new(system: VideoSystem, dir: Option<&Path>, settings: &mut Settings) -> Video {
        let trying = dir.map(|d| d.join("trying-graphics-card"));
        let mut card_note = String::new();
        if trying.as_ref().is_some_and(|f| f.exists()) {
            settings.video_card = false;
            card_note = "Lantern Link closed by itself while it tried the graphics card last time, so the card is off. Video works without it.".into();
            // Saved before the file goes, so it stays off.
            if let Some(d) = dir {
                let _ = write_private(&d.join("settings.json"), &settings.to_json());
            }
            let _ = trying.as_ref().map(std::fs::remove_file);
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
            open_out: system.open_out,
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

    /// Something is being shown or watched, so the engine looks often.
    pub(super) fn live(&self) -> bool {
        !self.out.is_empty() || !self.into.is_empty()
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
        self.kind_on(pc.away) && !pc.paused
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
        let listed = self.video.things.as_ref().is_some_and(|t| {
            let (list, asks) = t.of(what);
            (asks && thing.is_empty()) || list.iter().any(|x| x.id == thing)
        });
        if !listed {
            return "That isn't there any more. Pick it again.".into();
        }
        self.video.stop_out(id);
        self.video.notes.remove(&id);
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
                quality: pc.video,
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
        if !self.video.into.contains_key(&id) {
            let showing = Arc::new(Showing::start());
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
                    camera: None,
                    camera_n: 0,
                    camera_retry: 0,
                },
            );
        }
        true
    }

    /// What can be shown on this PC. The list is read in the background: the
    /// first answer may say it's still being read.
    pub(super) fn video_things(&mut self) -> Value {
        self.video.list_until = self.now() + LIST_FOR_US;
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

    fn list_things(&mut self, now: u64) {
        let v = &mut self.video;
        if let Ok(t) = v.answers.try_recv() {
            v.asked = false;
            v.things = Some(t);
        }
        if now < v.list_until && !v.asked && now.saturating_sub(v.listed) >= LIST_AGAIN_US {
            v.listed = now;
            v.asked = v.ask.send(()).is_ok();
        }
    }

    fn move_video_out(&mut self, now: u64) {
        let _ = now;
        for id in self.video.out.keys().copied().collect::<Vec<_>>() {
            let pc = self.saved.iter().find(|p| p.id() == id).cloned();
            let Some(pc) = pc.filter(|p| self.video_allowed(p)) else {
                self.video_stop(id);
                continue;
            };
            let o = self.video.out.get_mut(&id).unwrap();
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
            }
            let codecs = l.peer_video_codecs(id);
            o.sending.set_codecs(if self.settings.video_card {
                codecs
            } else {
                codecs & !AV1
            });
            // After the speed is known, so it starts right.
            o.sending.set_wanted(shows);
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
            let online = self.online(&pc);
            let i = self.video.into.get_mut(&id).unwrap();
            let Some(l) = self.link.as_mut() else {
                continue;
            };
            // While the other PC is gone for a moment, the last picture
            // stays; it goes on by itself once it's back.
            if !online || l.peer_video_codecs(id) == 0 || l.video_offered(id).is_some() {
                i.offered = now;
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
            if i.showing.take_broken() {
                l.video_broken(id);
            }
            if let Some(open) = self.video.open_out.as_mut() {
                feed_camera(i, id, &pc.name, open, now);
            }
        }
    }

    /// The video part of a paired PC's card.
    pub(super) fn video_snapshot(&self, pc: &SavedPc) -> Value {
        let id = pc.id();
        let l = self.link.as_ref();
        let online = self.online(pc) && !pc.paused;
        let (mut out, mut what, mut size, mut card) = ("", "", (0, 0, 0, false), false);
        if let Some(o) = self.video.out.get(&id) {
            what = o.what.key();
            out = match o.sending.state() {
                SendState::On if l.is_some_and(|l| l.peer_shows_video(id)) => "on",
                SendState::On => "waiting",
                _ => "opening",
            };
            if out == "on" {
                size = o.sending.now();
                card = o.sending.codec() == AV1;
            }
        }
        let offered = l
            .and_then(|l| l.video_offered(id))
            .filter(|_| online)
            .map_or("", What::key);
        json!({
            "can": online && l.map_or(0, |l| l.peer_video_codecs(id)) & VP9 != 0,
            "out": out, "what": what, "w": size.0, "h": size.1, "fps": size.2, "less": size.3, "card": card,
            "note": self.video.notes.get(&id).cloned().unwrap_or_default(),
            "rows": pc.video.rows, "rate": pc.video.fps, "sharp": pc.video.sharp,
            "offered": offered, "watching": self.video.into.contains_key(&id),
            "camera": self.video.into.get(&id).is_some_and(|i| i.camera.is_some()),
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

/// Keep "Lantern Link: video from ..." showing what comes in, for apps like
/// OBS. The device has the size of the first picture and keeps it.
#[allow(clippy::type_complexity)]
fn feed_camera(
    i: &mut In,
    id: LinkId,
    name: &str,
    open: &mut Box<dyn FnMut(&str, &str, (usize, usize)) -> Option<Box<dyn CameraOut>> + Send>,
    now: u64,
) {
    if i.camera.as_ref().is_some_and(|c| !c.alive()) {
        i.camera = None;
        i.camera_retry = now + RETRY_US;
    }
    if i.camera.is_none() {
        if now < i.camera_retry {
            return;
        }
        let Some(first) = i.showing.picture(now_us()) else {
            return;
        };
        i.camera = open(
            &format!("lantern_link.video.{}", hex(&id.0[..4])),
            &format!("Lantern Link: video from {name}"),
            (first.w, first.h),
        );
        i.camera_retry = now + RETRY_US;
    }
    if let Some(c) = i.camera.as_mut()
        && c.watched()
        && let Some(p) = i.showing.picture(now_us())
        && p.n != i.camera_n
    {
        i.camera_n = p.n;
        c.show(&p);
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
