// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Sending files in the Windows window: the part on a PC's card, Windows'
//! own box for picking files, and files dropped on the window. All the words
//! about a transfer come from the core (crates/lantern-link/src/files.rs),
//! as on Linux.

use super::*;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

/// Files were picked: the answer waits in `PICKED`.
pub(super) const WM_APP_PICKED: u32 = 0x8005;
pub(super) const WM_DROPFILES: u32 = 0x0233;
/// A press this soon after a button changed was meant for the one before.
const FRESH: Duration = Duration::from_millis(400);
/// The same for the whole card, which moves with them.
const SETTLE: Duration = Duration::from_millis(700);
/// Room for the names of several thousand files.
const NAMES_ROOM: usize = 1 << 20;

/// What a folder is picked for.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum For {
    /// Just these files (their batch) from this PC.
    These(String, String),
    /// All files from now on (Settings).
    All,
}

/// What a picker answered.
enum Picked {
    /// For which PC, and the files or why not.
    Files(String, Result<Vec<PathBuf>, String>),
    Folder(For, Result<PathBuf, String>),
}
/// One of Windows' boxes is open: a second one waits for that.
static OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Held while a box is open.
struct Open;

impl Open {
    fn one() -> Option<Open> {
        let was = OPEN.swap(true, std::sync::atomic::Ordering::AcqRel);
        (!was).then_some(Open)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        OPEN.store(false, std::sync::atomic::Ordering::Release);
    }
}

static PICKED: std::sync::Mutex<Option<Picked>> = std::sync::Mutex::new(None);

#[repr(C)]
struct OPENFILENAMEW {
    size: u32,
    owner: HWND,
    inst: H,
    filter: *const u16,
    custom_filter: *mut u16,
    max_custom: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    file_title: *mut u16,
    max_file_title: u32,
    initial_dir: *const u16,
    title: *const u16,
    flags: u32,
    file_offset: u16,
    file_extension: u16,
    def_ext: *const u16,
    cust_data: isize,
    hook: *const c_void,
    template: *const u16,
    reserved: *mut c_void,
    reserved2: u32,
    flags_ex: u32,
}

const OFN_HIDEREADONLY: u32 = 0x4;
const OFN_NOCHANGEDIR: u32 = 0x8;
const OFN_ALLOWMULTISELECT: u32 = 0x200;
const OFN_FILEMUSTEXIST: u32 = 0x1000;
const OFN_EXPLORER: u32 = 0x8_0000;
const FNERR_BUFFERTOOSMALL: u32 = 0x3003;
const COINIT_APARTMENTTHREADED: u32 = 0x2;

#[link(name = "comdlg32")]
unsafe extern "system" {
    fn GetOpenFileNameW(o: *mut OPENFILENAMEW) -> i32;
    fn CommDlgExtendedError() -> u32;
}

// cpp/folder.cpp
unsafe extern "C" {
    fn lantern_pick_folder(owner: HWND, title: *const u16, out: *mut u16, room: u32) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(r: *mut c_void, how: u32) -> i32;
    fn CoUninitialize();
}

#[link(name = "shell32")]
unsafe extern "system" {
    pub(super) fn DragAcceptFiles(h: HWND, on: i32);
    fn DragQueryFileW(drop: H, i: u32, name: *mut u16, n: u32) -> u32;
    fn DragQueryPoint(drop: H, p: *mut POINT) -> i32;
    fn DragFinish(drop: H);
}

fn path(w: &[u16]) -> PathBuf {
    PathBuf::from(std::ffi::OsString::from_wide(w))
}

/// The picker's answer: one whole path, or a folder and then the names in
/// it, each ended by a zero, with an empty one last.
fn names(buf: &[u16]) -> Vec<PathBuf> {
    let mut parts = buf.split(|c| *c == 0).take_while(|p| !p.is_empty());
    let Some(first) = parts.next() else {
        return Vec::new();
    };
    let first = path(first);
    let more: Vec<PathBuf> = parts.map(|n| first.join(path(n))).collect();
    if more.is_empty() { vec![first] } else { more }
}

/// Windows' own box for picking files. It has a thread of its own, so the
/// window goes on drawing, and answers with `WM_APP_PICKED`.
fn ask(hwnd: HWND, id: String, title: String) {
    let Some(open) = Open::one() else { return };
    let window = hwnd as usize;
    let _ = std::thread::Builder::new()
        .name("lantern-link-pick".into())
        .spawn(move || {
            let _open = open;
            let hwnd = window as HWND;
            let title = wide(&title);
            let filter: Vec<u16> = "All files\0*.*\0\0".encode_utf16().collect();
            let mut buf = vec![0u16; NAMES_ROOM];
            // SAFETY: every text and the buffer outlive the call; the box is
            // this thread's, with COM set up for it.
            let got = unsafe {
                let com = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED);
                let mut o: OPENFILENAMEW = std::mem::zeroed();
                o.size = std::mem::size_of::<OPENFILENAMEW>() as u32;
                o.owner = hwnd;
                o.filter = filter.as_ptr();
                o.filter_index = 1;
                o.file = buf.as_mut_ptr();
                o.max_file = buf.len() as u32 - 1;
                o.title = title.as_ptr();
                o.flags = OFN_EXPLORER
                    | OFN_ALLOWMULTISELECT
                    | OFN_FILEMUSTEXIST
                    | OFN_HIDEREADONLY
                    | OFN_NOCHANGEDIR;
                let ok = GetOpenFileNameW(&mut o) != 0;
                let why = if ok { 0 } else { CommDlgExtendedError() };
                if com >= 0 {
                    CoUninitialize();
                }
                match (ok, why) {
                    (true, _) => Ok(names(&buf)),
                    // Closed without picking.
                    (_, 0) => return,
                    (_, FNERR_BUFFERTOOSMALL) => {
                        Err("That's too many files at once. Pack them into a .zip file and send that.")
                    }
                    _ => Err("Windows couldn't open its box for picking files. Drop them on the PC here instead."),
                }
            };
            tell(hwnd, Picked::Files(id, got.map_err(String::from)));
        });
}

fn tell(hwnd: HWND, what: Picked) {
    *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(what);
    // SAFETY: a plain message to our own window.
    unsafe { PostMessageW(hwnd, WM_APP_PICKED, 0, 0) };
}

/// The same for a folder.
fn ask_folder(hwnd: HWND, what: For, title: &str) {
    let Some(open) = Open::one() else { return };
    let window = hwnd as usize;
    let title = wide(title);
    let _ = std::thread::Builder::new()
        .name("lantern-link-pick".into())
        .spawn(move || {
            let _open = open;
            let hwnd = window as HWND;
            let mut buf = vec![0u16; 32_768];
            // SAFETY: the title and the buffer outlive the call; the box is
            // this thread's, with COM set up for it.
            let r = unsafe {
                let com = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED);
                let r =
                    lantern_pick_folder(hwnd, title.as_ptr(), buf.as_mut_ptr(), buf.len() as u32);
                if com >= 0 {
                    CoUninitialize();
                }
                r
            };
            let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
            let got = match r {
                // Closed without picking.
                0 => return,
                1 if path(&buf[..n]).is_dir() => Ok(path(&buf[..n])),
                1 => Err("That folder isn't there. Pick another one.".into()),
                _ => Err("That folder can't be used. Pick another one.".into()),
            };
            tell(hwnd, Picked::Folder(what, got));
        });
}

/// One direction of files with a PC. Returns its height, 0 with nothing to
/// say.
fn way(
    c: &mut Ctx,
    id: &str,
    side: &Value,
    // For files from there: where they'll go.
    into: Option<&str>,
    x: f32,
    y: f32,
    w: f32,
) -> f32 {
    let incoming = into.is_some();
    if !side.is_object() {
        return 0.0;
    }
    let state = sv(side, "state");
    let asks = incoming && state == "asking";
    let runs = matches!(state, "looking" | "asking" | "going");
    let (lx, lw) = (x + LABEL_W + 8.0, (w - LABEL_W - 8.0).min(600.0));
    c.line(
        "Files",
        x,
        y,
        LABEL_W,
        20.0,
        13.0,
        Weight::Regular,
        DIM,
        Align::Left,
    );
    let ink = match state {
        "done" => OK,
        "failed" | "no" => WARN,
        _ => TEXT,
    };
    let weight = if asks { Weight::Bold } else { Weight::Regular };
    let mut cy = y + c.text(sv(side, "title"), lx, y, lw, 13.0, weight, ink) + 4.0;
    let detail = sv(side, "detail");
    if !detail.is_empty() {
        cy += c.text(detail, lx, cy, lw, 12.0, Weight::Regular, DIM) + 4.0;
    }
    if asks && c.draw {
        c.asks_at.get_or_insert(y);
    }
    if asks {
        let t = format!(
            "Only save files you expect. They go into {}.",
            into.unwrap_or_default()
        );
        cy += c.text(&t, lx, cy, lw, 12.0, Weight::Regular, DIM) + 4.0;
    }
    if state == "going" {
        if c.draw {
            let (bw, part) = (lw.min(420.0), side["part"].as_f64().unwrap_or(0.0) as f32);
            c.c.round(RectF::new(lx, cy + 2.0, bw, 8.0), 4.0, WELL, 0, 0.0);
            let done = (bw * part).max(8.0);
            c.c.round(RectF::new(lx, cy + 2.0, done, 8.0), 4.0, ACCENT, 0, 0.0);
        }
        cy += 14.0;
    }
    cy += 4.0;
    let shown = now(side);
    let mut bx = lx;
    // Just picked: it can be the place for all that come later too.
    if b(side, "picked") {
        let on = b(side, "always");
        let a = Act::Files(id.into(), Do::Always(!on), shown.clone());
        c.toggle("Always put them there", on, lx, cy, a, None);
        cy += 24.0 + 10.0;
    }
    if asks {
        let a = Act::Files(id.into(), Do::Save, shown.clone());
        bx += c.pill("Save", "", true, bx, cy, 36.0, a) + 8.0;
        let a = Act::Files(id.into(), Do::Elsewhere, shown.clone());
        bx += c.pill("Save somewhere else...", "", false, bx, cy, 36.0, a) + 8.0;
    } else if b(side, "saved") {
        let a = Act::Files(id.into(), Do::Show, shown.clone());
        bx += c.pill("Show in folder", "", false, bx, cy, 36.0, a) + 8.0;
    }
    let (t, a) = match (asks, runs, incoming) {
        (true, ..) => ("No thanks", Do::No),
        (_, true, true) => ("Stop", Do::StopIn),
        (_, true, false) => ("Stop", Do::StopOut),
        (_, _, true) => ("OK", Do::StopIn),
        _ => ("OK", Do::StopOut),
    };
    let act = Act::Files(id.into(), a, shown.clone());
    bx += c.pill(t, "", false, bx, cy, 36.0, act) + 8.0;
    if b(side, "hidden") {
        // Last, so nothing moves when it goes.
        let t = if asks { "Show" } else { "Show name" };
        if bx + c.width(t, 14.0, Weight::Regular) + 40.0 > x + w {
            (bx, cy) = (lx, cy + 44.0);
        }
        let a = Act::Files(id.into(), Do::Reveal, shown);
        c.pill(t, "", false, bx, cy, 36.0, a);
    }
    cy + 36.0 + 14.0 - y
}

/// What a button about files does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Do {
    Save,
    Elsewhere,
    Always(bool),
    /// Say the names, though this PC is showing something.
    Reveal,
    No,
    Show,
    StopIn,
    StopOut,
}

/// Which files these are and how far, so a press is never taken for others.
fn now(side: &Value) -> String {
    let hidden = if b(side, "hidden") { ":hidden" } else { "" };
    format!("{}:{}{hidden}", sv(side, "batch"), sv(side, "state"))
}

/// Files can be sent to this PC now.
pub(super) fn ready(p: &Value) -> bool {
    let f = &p["files"];
    b(f, "can") && !matches!(sv(&f["out"], "state"), "looking" | "asking" | "going")
}

/// Files coming from a PC, at the top of its card: a question has to be
/// seen.
pub(super) fn from_it(c: &mut Ctx, v: &View, p: &Value, x: f32, y: f32, w: f32) -> f32 {
    let into = Some(sv(v.s, "filesWhere"));
    way(c, sv(p, "id"), &p["files"]["into"], into, x, y, w)
}

/// Files going to a PC.
pub(super) fn to_it(c: &mut Ctx, v: &View, p: &Value, name: &str, x: f32, y: f32, w: f32) -> f32 {
    let (id, f) = (sv(p, "id"), &p["files"]);
    let (lx, lw) = (x + LABEL_W + 8.0, w - LABEL_W - 8.0);
    let mut cy = y + way(c, id, &f["out"], None, x, y, w);
    if ready(p) {
        if !f["out"].is_object() {
            c.line(
                "Files",
                x,
                cy,
                LABEL_W,
                36.0,
                13.0,
                Weight::Regular,
                DIM,
                Align::Left,
            );
        }
        let bw = c.pill(
            "Send files...",
            "",
            false,
            lx,
            cy,
            36.0,
            Act::PickFiles(id.into()),
        );
        let t = "or drop them on this card";
        let tw = c.width(t, 12.0, Weight::Regular) + 4.0;
        c.line(
            t,
            lx + bw + 8.0,
            cy,
            tw,
            36.0,
            12.0,
            Weight::Regular,
            DIM,
            Align::Left,
        );
        c.info(&format!("files:{id}"), &format!("Sends files of any size straight to {name}, always locked. The names and sizes go first, for the question there. The files themselves are only sent once someone there presses Save. Sound and video go first, so a big file waits a little for them. To send a folder, pack it into a .zip file."), lx + bw + 8.0 + tw + 8.0, cy + 9.0);
        cy += 36.0 + 14.0;
    }
    if b(p, "online") && b(f, "old") {
        let t = format!("To send files to {name}, update Lantern Link or Lantern Audio there.");
        cy += c.note(&t, "", Tone::Plain, lx, cy, lw.min(600.0), 12.0) + 14.0;
    }
    if v.files_problem.0 == id {
        let why = &v.files_problem.1;
        cy += c.note(why, "warn", Tone::Warn, lx, cy, lw.min(600.0), 13.0) + 14.0;
    }
    cy - y
}

impl App {
    pub(super) fn pick_files(&mut self, id: String) {
        self.files_problem = Default::default();
        let name = pc_name(&self.peer(&id)["name"]);
        ask(self.hwnd, id, format!("Send files to {name}"));
    }

    pub(super) fn picked(&mut self) {
        let answer = PICKED.lock().unwrap_or_else(|e| e.into_inner()).take();
        let gone = "That question isn't there any more.";
        match answer {
            None => return,
            Some(Picked::Files(id, Ok(files))) => self.send_files(id, &files),
            Some(Picked::Files(id, Err(why)))
            | Some(Picked::Folder(For::These(id, _), Err(why))) => {
                self.files_problem = (id, why);
            }
            Some(Picked::Folder(For::These(id, batch), Ok(folder))) => {
                let to = folder.to_string_lossy();
                if self.call("filesAnswer", json!([id, batch, true, to])) != json!(true) {
                    self.files_problem = (id, gone.into());
                }
            }
            Some(Picked::Folder(For::All, Ok(folder))) => {
                self.call("filesFolder", json!([folder.to_string_lossy()]));
            }
            Some(Picked::Folder(For::All, Err(why))) => {
                self.tell("Lantern Link", &why, true);
            }
        }
        self.after_files();
    }

    /// A folder for all files from now on (Settings).
    pub(super) fn pick_folder(&mut self) {
        ask_folder(self.hwnd, For::All, "Pick a folder for files from your PCs");
    }

    fn send_files(&mut self, id: String, files: &[PathBuf]) {
        let list: Vec<_> = files.iter().map(|f| f.to_string_lossy()).collect();
        let why = self.call("filesSend", json!([id, list]));
        let why = why.as_str().unwrap_or("That didn't work. Try again.");
        self.files_problem = (id, why.to_string());
        if why.is_empty() {
            self.files_problem = Default::default();
        }
    }

    fn after_files(&mut self) {
        self.refresh();
        self.follow_files();
        self.follow_waiting();
        self.invalidate();
    }

    /// Files dropped on the window: for the PC whose card they land on, or
    /// for the only one there is.
    pub(super) fn dropped(&mut self, drop: H) {
        let mut files = Vec::new();
        let mut at = POINT::default();
        // SAFETY: Windows' own list, read once and given back.
        unsafe {
            DragQueryPoint(drop, &mut at);
            for i in 0..DragQueryFileW(drop, u32::MAX, null_mut(), 0) {
                let n = DragQueryFileW(drop, i, null_mut(), 0) as usize;
                let mut buf = vec![0u16; n + 1];
                let got = DragQueryFileW(drop, i, buf.as_mut_ptr(), n as u32 + 1) as usize;
                files.push(path(&buf[..got.min(n)]));
            }
            DragFinish(drop);
        }
        let (x, y) = (at.x as f32 / self.k, at.y as f32 / self.k);
        let all: Vec<String> = (self.snap["peers"].as_array().into_iter().flatten())
            .map(|p| sv(p, "id").to_string())
            .collect();
        let on = (self.drops.iter())
            .find(|(r, _)| self.page == Page::Pcs && r.contains(x, y))
            .map(|(_, id)| id.clone())
            .filter(|id| all.contains(id));
        // Beside the cards it's only clear with one PC.
        let to = on.or_else(|| match &all[..] {
            [one] => Some(one.clone()),
            _ => None,
        });
        if let Some(id) = to {
            if self.page != Page::Pcs {
                self.go(Page::Pcs);
            }
            let p = self.peer(&id);
            if ready(&p) {
                self.send_files(id, &files);
            } else {
                let name = pc_name(&p["name"]);
                let why = if !b(&p, "online") {
                    format!("{name} isn't on right now, so nothing was sent.")
                } else if b(&p["files"], "old") {
                    format!("To send files to {name}, update Lantern Link or Lantern Audio there.")
                } else if sv(&p["files"]["out"], "state").is_empty()
                    || matches!(sv(&p["files"]["out"], "state"), "done" | "no" | "failed")
                {
                    format!(
                        "{name} can't be reached right now, so nothing was sent. Try again in a moment."
                    )
                } else {
                    "Files are already on their way there. Wait until they've arrived, or stop them first.".into()
                };
                self.files_problem = (id, why);
            }
            self.after_files();
        }
    }

    pub(super) fn files_act(&mut self, id: String, what: Do, shown: String) {
        let incoming = what != Do::StopOut;
        let side = &self.peer(&id)["files"][if incoming { "into" } else { "out" }];
        let since = self.files_said.get(&(id.clone(), incoming));
        if now(side) != shown || since.is_some_and(|(_, at)| at.elapsed() < FRESH) {
            return;
        }
        let batch = sv(side, "batch").to_string();
        self.files_problem = Default::default();
        match what {
            Do::Save | Do::No => {
                self.call("filesAnswer", json!([id, batch, what == Do::Save]));
            }
            Do::Elsewhere => {
                let what = For::These(id, batch);
                ask_folder(self.hwnd, what, "Pick a folder for these files");
            }
            Do::Always(on) => {
                if self.call("filesAlways", json!([id, on])) != json!(true) {
                    let t = "That folder can't be kept. Pick another one in Settings.";
                    self.files_problem = (id, t.into());
                }
            }
            Do::Reveal => {
                self.call("filesReveal", json!([id, batch]));
            }
            Do::Show => {
                let place = sv(side, "where").to_string();
                if self.call("filesShow", json!([id])) != json!(true) {
                    let t = format!("The folder couldn't be opened. Look in {place}.");
                    self.files_problem = (id, t.into());
                }
            }
            Do::StopIn | Do::StopOut => {
                let way = if incoming { "in" } else { "out" };
                self.call("filesStop", json!([id, way]));
            }
        }
    }

    /// Say it by the clock when files wait for a yes, and how they ended.
    pub(super) fn follow_files(&mut self) {
        let peers = self.snap["peers"].as_array().cloned().unwrap_or_default();
        let mut said = HashMap::new();
        for p in &peers {
            for incoming in [true, false] {
                let side = &p["files"][if incoming { "into" } else { "out" }];
                if !side.is_object() {
                    continue;
                }
                let (id, state) = (sv(p, "id").to_string(), sv(side, "state"));
                let key = (id.clone(), incoming);
                let is = format!("{}:{state}", sv(side, "batch"));
                let was = self.files_said.get(&key);
                let held = incoming && self.files_later.get(&id) == Some(&is);
                let known = was.is_some();
                match was.filter(|w| w.0 == is) {
                    Some(was) => {
                        said.insert(key, was.clone());
                        if !held {
                            continue;
                        }
                    }
                    None => {
                        said.insert(key, (is.clone(), Instant::now()));
                        if incoming {
                            self.files_later.remove(&id);
                        }
                    }
                }
                let title = sv(side, "title");
                match state {
                    "asking" if incoming => {
                        let always = self.page != Page::Pcs;
                        let t = "Open Lantern Link to say yes or no.";
                        if self.tell_once(format!("{id}:files"), title, t, always) {
                            self.files_later.remove(&id);
                            self.flash();
                        } else {
                            self.files_later.insert(id, is);
                        }
                    }
                    "done" if incoming => {
                        let t = format!("In {}.", sv(side, "where"));
                        self.tell(title, &t, false);
                    }
                    "done" | "no" => {
                        self.tell("Lantern Link", title, false);
                    }
                    "failed" if known => {
                        self.tell("Lantern Link", title, false);
                    }
                    _ => {}
                }
            }
        }
        // Cards move when files come, go or end.
        let same = said.len() == self.files_said.len()
            && (said.iter()).all(|(k, v)| self.files_said.get(k).is_some_and(|w| w.0 == v.0));
        if !same {
            self.files_moved = Some(Instant::now());
        }
        self.files_said = said;
    }

    /// A second press meant for a button that just went would hit another
    /// one that took its place, so for a moment none on the cards count.
    pub(super) fn settling(&self, x: f32, y: f32) -> bool {
        self.page == Page::Pcs
            && self.files_moved.is_some_and(|at| at.elapsed() < SETTLE)
            && self.drops.iter().any(|(r, _)| r.contains(x, y))
    }
}

#[cfg(test)]
#[test]
fn the_pickers_answer_is_read() {
    let list = |t: &str| {
        let w: Vec<u16> = t.encode_utf16().collect();
        names(&w)
    };
    assert_eq!(
        list("C:\\a b\\c.txt\0\0\0"),
        [PathBuf::from("C:\\a b\\c.txt")]
    );
    assert_eq!(
        list("C:\\a\0b.txt\0ü c.txt\0\0x"),
        [
            PathBuf::from("C:\\a\\b.txt"),
            PathBuf::from("C:\\a\\ü c.txt")
        ]
    );
    // From a whole disk, the folder ends with its own mark.
    assert_eq!(
        list("C:\\\0b\0c\0\0"),
        [PathBuf::from("C:\\b"), PathBuf::from("C:\\c")]
    );
    assert!(list("\0\0").is_empty());
}
