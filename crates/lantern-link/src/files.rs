// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Files between two paired PCs: offering them, asking the person there,
//! cutting them into network packets, putting them together again and
//! saving them. Shared by Lantern Link and Lantern Audio.
//!
//! This file never touches the network. [`Files`] takes the messages that
//! came and gives the ones to send; [`crate::link_udp`] seals and moves
//! them, so files are always locked, also when "Lock the sound" is off.
//!
//! - Nothing is saved until the person on the receiving PC says yes, each
//!   time. The names in the question come from the other PC and are cleaned.
//! - Files go into one folder of the receiving PC's choice. A name can't
//!   lead anywhere else, and no file there is ever replaced.
//! - Reading and writing files happens on threads of their own, so a slow
//!   disk never holds up the sound.
//! - Files take what the network has left ([`Pace`]): they slow down as
//!   soon as packets start to queue, long before sound or video suffers.
//!
//! See docs/FILES.md for the design.

use crate::link_api::{LinkId, clean_name, random_bytes};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, channel, sync_channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Bytes of the stream in one packet: a whole locked packet stays under 1200
/// bytes, which every home and internet connection carries in one go.
pub const PIECE: usize = 1120;
/// Files are read this many pieces at a time.
const BLOCK_PIECES: usize = 256;
const BLOCK: usize = PIECE * BLOCK_PIECES;
/// Blocks read ahead of what is sent.
const READ_AHEAD: usize = 8;
/// Most pieces on their way at once (4.6 MB).
const WINDOW: u32 = 4096;
/// Most pieces that came and aren't on the disk yet (9 MB).
const UNSAVED: u32 = 8192;
/// Most files in one go, and most bytes (2 TB).
pub const MAX_FILES: usize = 10_000;
const MAX_STREAM: u64 = 2 << 40;
/// Longest file name taken, in bytes.
const MAX_NAME: usize = 200;
/// Names told with the question, at most this many bytes of them.
const NAMES_ROOM: usize = 900;
/// How often a question or a "stop" is said again until it's answered.
const AGAIN_US: u64 = 500_000;
const STOP_TRIES: u8 = 10;
/// A question nobody asks any more goes away.
const ASK_GONE_US: u64 = 15_000_000;
/// A break in the connection may last this long (10 minutes); files go on by
/// themselves after a shorter one.
const BREAK_US: u64 = 600_000_000;
/// No answer for this long: the window says it's trying to reach the PC.
const QUIET_US: u64 = 2_500_000;
/// While nothing comes, what came is said again this often.
const ASK_AGAIN_US: u64 = 1_000_000;
/// Least time between two messages about what came.
const ACK_US: u64 = 4_000;
/// A piece counts as lost once this many sent after it were passed, at most.
const REORDER: u32 = 8;
/// Longest wait before something is sent again when nothing is heard.
const PROBE_MOST_US: u64 = 1_000_000;
const PROBE_LEAST_US: u64 = 200_000;
/// How long packets may queue on the way because of files: hardly at all
/// while sound or video moves, a little more otherwise.
const QUEUE_LIVE_US: f64 = 12_000.0;
const QUEUE_ALONE_US: f64 = 35_000.0;
/// Room that must stay free on the disk.
const SPARE_ROOM: u64 = 32 << 20;

// The first byte of a message.
const OFFER: u8 = 1;
const ANSWER: u8 = 2;
const PIECES: u8 = 3;
const CAME: u8 = 4;
const STOP: u8 = 5;

/// What the receiving PC answers.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Say {
    /// The person hasn't decided yet.
    Asking = 1,
    No = 2,
    /// The person there stopped it.
    Stopped = 3,
    /// Everything is saved.
    Saved = 4,
    /// It couldn't be saved.
    Failed = 5,
    /// Not enough room on the disk.
    Full = 6,
    /// It doesn't know about these files (its Link was started again).
    Unknown = 7,
}

impl Say {
    fn from(b: u8) -> Option<Say> {
        Some(match b {
            1 => Say::Asking,
            2 => Say::No,
            3 => Say::Stopped,
            4 => Say::Saved,
            5 => Say::Failed,
            6 => Say::Full,
            7 => Say::Unknown,
            _ => return None,
        })
    }
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}

/// A checksum over a file. The lock already proves every packet; this finds
/// a mistake of our own, or of the disk while it was read.
#[derive(Clone, Copy)]
struct Sum(u64);
impl Sum {
    fn new() -> Sum {
        Sum(0xcbf2_9ce4_8422_2325)
    }
    fn add(&mut self, data: &[u8]) {
        for b in data {
            self.0 = (self.0 ^ *b as u64).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

// ---- Words ----------------------------------------------------------------

/// "1.2 GB", as file managers write it.
pub fn size_words(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} byte{}", if bytes == 1 { "" } else { "s" });
    }
    let (mut v, mut u) = (bytes as f64 / 1000.0, 0);
    while v >= 999.5 && u + 1 < UNITS.len() {
        v /= 1000.0;
        u += 1;
    }
    if v < 9.95 && u > 0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.0} {}", UNITS[u])
    }
}

fn time_words(secs: f64) -> String {
    let s = secs.ceil().max(1.0) as u64;
    let many = |n: u64, w: &str| format!("about {n} {w}{} left", if n == 1 { "" } else { "s" });
    match s {
        0..=9 => "a few seconds left".into(),
        10..=59 => many(s.div_ceil(10) * 10, "second"),
        60..=5399 => many((s + 30) / 60, "minute"),
        _ => many((s + 1800) / 3600, "hour"),
    }
}

/// "photo.jpg" in quotes for one file, "3 files" for more.
fn what_words(names: &[(String, u64)], count: usize) -> String {
    match names.first() {
        Some((n, _)) if count == 1 => format!("\"{}\"", short(n)),
        _ => format!("{count} files"),
    }
}

/// A long name with its middle left out, so its ending (what kind of file it
/// is) always shows.
fn short(name: &str) -> String {
    let c: Vec<char> = name.chars().collect();
    if c.len() <= 60 {
        return name.into();
    }
    let (a, b): (String, String) = (c[..36].iter().collect(), c[c.len() - 20..].iter().collect());
    format!("{a}...{b}")
}

/// A name from the other PC as a plain file name that is safe on every
/// system: no folders in it, nothing invisible, no name Windows keeps for
/// itself, not too long.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    // clean_name also shortens, so it's given a character at a time.
    let mut n = String::with_capacity(last.len());
    for c in last.chars() {
        if c == ' ' {
            n.push(' ');
        } else if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
            n.push('_');
        } else if !clean_name(c.encode_utf8(&mut [0; 4])).is_empty() {
            n.push(c);
        }
    }
    let mut n = n.trim().trim_end_matches(['.', ' ']).to_string();
    if n.len() > MAX_NAME {
        let (stem, end) = split_end(&n);
        let mut to = MAX_NAME - end.len();
        while !stem.is_char_boundary(to) {
            to -= 1;
        }
        n = format!("{}{end}", stem[..to].trim_end());
    }
    if n.is_empty() || n.chars().all(|c| c == '.') {
        return "file".into();
    }
    let stem = n.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|d| {
            d.chars().count() == 1 && d.chars().all(|c| "0123456789¹²³".contains(c))
        })
    };
    let kept = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || numbered("COM")
        || numbered("LPT")
        // This one changes how Windows shows the whole folder.
        || n.eq_ignore_ascii_case("desktop.ini");
    if kept { format!("_{n}") } else { n }
}

/// "photo" and ".jpg". A long ending isn't one.
fn split_end(n: &str) -> (&str, &str) {
    match n.rfind('.') {
        Some(i) if i > 0 && n.len() - i <= 16 => n.split_at(i),
        _ => (n, ""),
    }
}

// ---- Reading what is sent ---------------------------------------------------

struct Entry {
    path: PathBuf,
    name: String,
    size: u64,
    modified: u64,
}

/// What goes: one long stream, holding for each file its name's length, the
/// name, its size, when it was changed, its bytes and a checksum.
struct Plan {
    files: Vec<Entry>,
    total: u64,
    stream: u64,
}

fn seconds(t: std::io::Result<SystemTime>) -> u64 {
    t.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// Look at the files picked.
fn plan(paths: &[PathBuf]) -> Result<Plan, String> {
    let mut files = Vec::with_capacity(paths.len());
    let (mut total, mut stream) = (0u64, 0u64);
    for path in paths {
        let own = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let shown = short(&safe_name(&own));
        let m = std::fs::metadata(path)
            .map_err(|_| format!("\"{shown}\" isn't there any more, so nothing was sent."))?;
        if m.is_dir() {
            return Err(format!(
                "\"{shown}\" is a folder, and Lantern Link can only send files for now. Pack it into a .zip file and send that."
            ));
        }
        if !m.is_file() {
            return Err(format!("\"{shown}\" isn't a file, so nothing was sent."));
        }
        File::open(path)
            .map_err(|_| format!("This PC can't open \"{shown}\", so nothing was sent."))?;
        let name = safe_name(&own);
        stream += (2 + name.len() + 8 + 8 + 8) as u64 + m.len();
        total += m.len();
        files.push(Entry {
            path: path.clone(),
            name,
            size: m.len(),
            modified: seconds(m.modified()),
        });
    }
    if stream > MAX_STREAM {
        return Err("That's too much to send at once.".into());
    }
    Ok(Plan {
        files,
        total,
        stream,
    })
}

/// Cuts the stream into blocks for the sending side.
struct Blocks {
    now: Vec<u8>,
    to: SyncSender<Result<Vec<u8>, String>>,
}

impl Blocks {
    /// False once nobody wants them any more.
    fn add(&mut self, mut data: &[u8]) -> bool {
        while !data.is_empty() {
            let n = data.len().min(BLOCK - self.now.len());
            self.now.extend_from_slice(&data[..n]);
            data = &data[n..];
            if self.now.len() == BLOCK && !self.flush() {
                return false;
            }
        }
        true
    }
    fn flush(&mut self) -> bool {
        let full = std::mem::replace(&mut self.now, Vec::with_capacity(BLOCK));
        full.is_empty() || self.to.send(Ok(full)).is_ok()
    }
}

/// Read every file into blocks. Runs on its own thread.
fn read_all(plan: &Plan, to: SyncSender<Result<Vec<u8>, String>>) {
    let mut out = Blocks {
        now: Vec::with_capacity(BLOCK),
        to,
    };
    let mut buf = vec![0u8; 256 << 10];
    for f in &plan.files {
        let changed = || {
            format!(
                "\"{}\" changed while it was being sent, so it stopped. Send it again.",
                short(&f.name)
            )
        };
        let unreadable = || {
            format!(
                "This PC couldn't read \"{}\" any more, so it stopped.",
                short(&f.name)
            )
        };
        let mut head = (f.name.len() as u16).to_le_bytes().to_vec();
        head.extend_from_slice(f.name.as_bytes());
        head.extend_from_slice(&f.size.to_le_bytes());
        head.extend_from_slice(&f.modified.to_le_bytes());
        if !out.add(&head) {
            return;
        }
        let Ok(mut file) = File::open(&f.path) else {
            let _ = out.to.send(Err(unreadable()));
            return;
        };
        let (mut left, mut sum) = (f.size, Sum::new());
        while left > 0 {
            let want = buf.len().min(left.min(1 << 30) as usize);
            match file.read(&mut buf[..want]) {
                Ok(0) => {
                    let _ = out.to.send(Err(changed()));
                    return;
                }
                Ok(n) => {
                    sum.add(&buf[..n]);
                    left -= n as u64;
                    if !out.add(&buf[..n]) {
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => {
                    let _ = out.to.send(Err(unreadable()));
                    return;
                }
            }
        }
        // Something still writes to it: what went would be half old, half new.
        let same = file
            .metadata()
            .is_ok_and(|m| m.len() == f.size && seconds(m.modified()) == f.modified);
        if !same {
            let _ = out.to.send(Err(changed()));
            return;
        }
        if !out.add(&sum.0.to_le_bytes()) {
            return;
        }
    }
    out.flush();
}

// ---- Saving what comes --------------------------------------------------------

/// Free bytes for this person on the disk that holds `dir`, if the system
/// says.
fn free_room(dir: &Path) -> Option<u64> {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    {
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" {
            fn statvfs(path: *const std::ffi::c_char, out: *mut u64) -> i32;
        }
        let p = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        // The struct is 112 bytes; its first five numbers are the block
        // size, the fragment size, all blocks, the free ones, and the free
        // ones for this person.
        let mut s = [0u64; 32];
        // SAFETY: a C string, and more room than the struct takes.
        (unsafe { statvfs(p.as_ptr(), s.as_mut_ptr()) } == 0).then(|| s[1].saturating_mul(s[4]))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDiskFreeSpaceExW(
                dir: *const u16,
                mine: *mut u64,
                all: *mut u64,
                free: *mut u64,
            ) -> i32;
        }
        let w: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let (mut mine, mut all, mut free) = (0, 0, 0);
        // SAFETY: a zero-ended name and three numbers that outlive the call.
        (unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut mine, &mut all, &mut free) } != 0)
            .then_some(mine)
    }
    #[cfg(not(any(all(target_os = "linux", target_pointer_width = "64"), windows)))]
    {
        let _ = dir;
        None
    }
}

/// Why files couldn't be saved: for this PC's window, and for the other PC.
struct Unsaved(Say, String);

fn cant_write(e: &std::io::Error) -> Unsaved {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::StorageFull | K::QuotaExceeded => {
            Unsaved(Say::Full, "This PC's disk is full, so it stopped.".into())
        }
        K::FileTooLarge => Unsaved(
            Say::Failed,
            "The disk of that folder can't hold a file this big, so it stopped.".into(),
        ),
        K::PermissionDenied | K::ReadOnlyFilesystem => Unsaved(
            Say::Failed,
            "Lantern Link isn't allowed to save files in that folder.".into(),
        ),
        _ => Unsaved(
            Say::Failed,
            "This PC couldn't save the files in that folder.".into(),
        ),
    }
}

/// Take a name nothing has yet: "photo.jpg", else "photo (2).jpg" and so on.
/// The empty file made here keeps the name until the real one replaces it.
fn take_name(dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    let (stem, end) = split_end(name);
    for n in 1..100_000 {
        let p = dir.join(match n {
            1 => name.to_string(),
            _ => format!("{stem} ({n}){end}"),
        });
        match File::options().write(true).create_new(true).open(&p) {
            Ok(_) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            // Windows says this when a folder has that name.
            Err(_) if p.exists() => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// A file being saved, under a name of its own until it's whole. Gone again
/// if it never gets whole.
struct Saving {
    file: Option<File>,
    temp: PathBuf,
    name: String,
    left: u64,
    modified: u64,
    sum: Sum,
}

impl Drop for Saving {
    fn drop(&mut self) {
        if let Some(file) = self.file.take()
            && std::fs::remove_file(&self.temp).is_err()
        {
            // Its folder was moved or renamed meanwhile: what's left there
            // takes no space.
            let _ = file.set_len(0);
        }
    }
}

enum Part {
    /// The name's length and the name, then size and time.
    Head,
    Bytes(Saving),
    Sum(Saving),
}

/// Windows then warns before it opens the file, as for any download.
fn mark_as_from_elsewhere(_file: &Path) {
    #[cfg(windows)]
    {
        let mut to = _file.as_os_str().to_owned();
        to.push(":Zone.Identifier");
        // Disks that can't hold it (a USB stick's, often) do without.
        let _ = std::fs::write(to, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}

/// Clean up what a crash or a power cut left in these folders. For when the
/// app starts; on a thread of its own, since a disk may sleep.
pub fn clear_left_over(folders: Vec<PathBuf>) {
    let _ = std::thread::Builder::new()
        .name("lantern-link-clear".into())
        .spawn(move || folders.iter().for_each(|f| clear_old_parts(f)));
}

/// Whether a half file isn't being written by any program: whoever does keeps
/// it locked. `None` when the disk can't lock files.
fn left_over(path: &Path) -> Option<bool> {
    let f = File::options().write(true).open(path).ok()?;
    match f.try_lock() {
        Ok(()) => Some(true),
        Err(std::fs::TryLockError::WouldBlock) => Some(false),
        Err(std::fs::TryLockError::Error(_)) => None,
    }
}

/// Delete half files that nothing writes any more: ones nobody keeps locked,
/// or where that can't be told, ones older than a day. Only ones with exactly
/// the name [`Saver`] gives them.
fn clear_old_parts(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name();
        let ours = name
            .to_str()
            .and_then(|n| n.strip_prefix("lantern-link-")?.strip_suffix(".part"))
            .is_some_and(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()));
        let old = || {
            // (Windows' own list of the folder can be behind.)
            let m = std::fs::metadata(f.path()).ok()?;
            let age = SystemTime::now().duration_since(m.modified().ok()?).ok()?;
            let free = match m.is_file() {
                true => left_over(&f.path()),
                false => Some(false),
            };
            // (A brand new one may be about to be locked.)
            Some(match free {
                Some(free) => free && age > Duration::from_secs(10),
                None => age > Duration::from_secs(24 * 3600),
            })
        };
        if ours && old() == Some(true) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Turns the stream back into files.
struct Saver {
    dir: PathBuf,
    part: Part,
    head: Vec<u8>,
    left_files: usize,
    /// Bytes of files still to come, as promised with the question.
    left_bytes: u64,
    /// Names and sizes told with the question: the files must be those.
    asked: VecDeque<(String, u64)>,
    /// The person pressed Stop, or it ended some other way.
    stopped: Arc<AtomicBool>,
    saved: Vec<PathBuf>,
}

impl Saver {
    fn new(to: &SaveTo, count: usize, total: u64) -> Result<Saver, Unsaved> {
        let dir = to.folder.as_path();
        if to.make {
            std::fs::create_dir_all(dir).map_err(|e| cant_write(&e))?;
        } else if !dir.is_dir() {
            return Err(Unsaved(
                Say::Failed,
                "The folder picked for files isn't there right now, so nothing was saved. Pick another one, then have them sent again.".into(),
            ));
        }
        if let Some(free) = free_room(dir)
            && free < total.saturating_add(SPARE_ROOM)
        {
            return Err(Unsaved(
                Say::Full,
                format!(
                    "There isn't enough room on this PC's disk: these files need {}, {} has to stay free, and {} is free.",
                    size_words(total),
                    size_words(SPARE_ROOM),
                    size_words(free)
                ),
            ));
        }
        clear_old_parts(dir);
        Ok(Saver {
            dir: dir.into(),
            part: Part::Head,
            head: Vec::new(),
            left_files: count,
            left_bytes: total,
            asked: VecDeque::new(),
            stopped: Arc::default(),
            saved: Vec::new(),
        })
    }

    fn broken() -> Unsaved {
        Unsaved(
            Say::Failed,
            "The files arrived damaged, so they weren't kept. Please send them again.".into(),
        )
    }

    /// Move bytes into `head` until it holds `want`.
    fn gather(&mut self, data: &mut &[u8], want: usize) -> bool {
        let n = data.len().min(want.saturating_sub(self.head.len()));
        self.head.extend_from_slice(&data[..n]);
        *data = &data[n..];
        self.head.len() >= want
    }

    fn add(&mut self, mut data: &[u8]) -> Result<(), Unsaved> {
        while !data.is_empty() {
            match std::mem::replace(&mut self.part, Part::Head) {
                Part::Head => {
                    if self.left_files == 0 {
                        return Err(Self::broken());
                    }
                    if !self.gather(&mut data, 2) {
                        continue;
                    }
                    let n = u16::from_le_bytes([self.head[0], self.head[1]]) as usize;
                    if n > 4 * MAX_NAME {
                        return Err(Self::broken());
                    }
                    if !self.gather(&mut data, 2 + n + 16) {
                        continue;
                    }
                    let name = safe_name(&String::from_utf8_lossy(&self.head[2..2 + n]));
                    let (size, modified) =
                        (u64_at(&self.head, 2 + n), u64_at(&self.head, 2 + n + 8));
                    self.head.clear();
                    if size > self.left_bytes {
                        return Err(Self::broken());
                    }
                    if let Some(asked) = self.asked.pop_front()
                        && asked != (name.clone(), size)
                    {
                        return Err(Unsaved(
                            Say::Failed,
                            "Other files came than the ones you said yes to, so they weren't kept."
                                .into(),
                        ));
                    }
                    self.left_bytes -= size;
                    self.left_files -= 1;
                    let id: [u8; 6] = random_bytes();
                    let id: String = id.iter().map(|b| format!("{b:02x}")).collect();
                    let temp = self.dir.join(format!("lantern-link-{id}.part"));
                    let file = File::options()
                        .write(true)
                        .create_new(true)
                        .open(&temp)
                        .map_err(|e| cant_write(&e))?;
                    // Says it's in use (see clear_old_parts). Not every disk
                    // can.
                    let _ = file.try_lock();
                    let s = Saving {
                        file: Some(file),
                        temp,
                        name,
                        left: size,
                        modified,
                        sum: Sum::new(),
                    };
                    self.part = if size == 0 {
                        Part::Sum(s)
                    } else {
                        Part::Bytes(s)
                    };
                }
                Part::Bytes(mut s) => {
                    let n = data.len().min(s.left.min(1 << 30) as usize);
                    s.sum.add(&data[..n]);
                    if let Some(f) = s.file.as_mut() {
                        f.write_all(&data[..n]).map_err(|e| cant_write(&e))?;
                    }
                    data = &data[n..];
                    s.left -= n as u64;
                    self.part = if s.left == 0 {
                        Part::Sum(s)
                    } else {
                        Part::Bytes(s)
                    };
                }
                Part::Sum(mut s) => {
                    if !self.gather(&mut data, 8) {
                        self.part = Part::Sum(s);
                        continue;
                    }
                    let sum = u64_at(&self.head, 0);
                    self.head.clear();
                    if sum != s.sum.0 {
                        return Err(Self::broken());
                    }
                    mark_as_from_elsewhere(&s.temp);
                    if self.stopped.load(Ordering::Acquire) {
                        return Err(Self::broken());
                    }
                    let to = take_name(&self.dir, &s.name).map_err(|e| cant_write(&e))?;
                    // Closed first: Windows doesn't rename an open file.
                    drop(s.file.take());
                    if let Err(e) = std::fs::rename(&s.temp, &to) {
                        let _ = std::fs::remove_file(&to);
                        let _ = std::fs::remove_file(&s.temp);
                        return Err(cant_write(&e));
                    }
                    // Only now, so the half file never looks like an old one.
                    if let Ok(f) = File::options().write(true).open(&to) {
                        let _ = f.set_modified(
                            UNIX_EPOCH + Duration::from_secs(s.modified.min(1 << 40)),
                        );
                    }
                    self.saved.push(to);
                }
            }
        }
        Ok(())
    }

    fn whole(&self) -> bool {
        self.left_files == 0 && matches!(self.part, Part::Head) && self.head.is_empty()
    }
}

type SaveEnd = Result<Vec<PathBuf>, Unsaved>;

/// What was said yes to.
struct Asked {
    /// The first files' names and sizes, as many as the question could hold.
    names: Vec<(String, u64)>,
    count: usize,
    total: u64,
    stream: u64,
}

/// Save the stream. Runs on its own thread, and ends early (leaving nothing
/// half done) when `stopped` is set or the other end of `from` goes.
fn save_all(
    dir: &SaveTo,
    asked: Asked,
    from: &Receiver<Vec<u8>>,
    written: &AtomicU64,
    stopped: Arc<AtomicBool>,
) -> Option<SaveEnd> {
    let mut s = match Saver::new(dir, asked.count, asked.total) {
        Ok(s) => s,
        Err(e) => return Some(Err(e)),
    };
    s.asked = asked.names.into();
    s.stopped = stopped.clone();
    let stream = asked.stream;
    let mut got = 0u64;
    while got < stream {
        let data = from.recv().ok()?;
        // What still waits here isn't wanted any more.
        if stopped.load(Ordering::Acquire) {
            return None;
        }
        if let Err(Unsaved(say, mut why)) = s.add(&data) {
            match s.saved.len() {
                0 => {}
                1 => why += " One file was saved before that.",
                n => why += &format!(" {n} files were saved before that."),
            }
            return Some(Err(Unsaved(say, why)));
        }
        got += data.len() as u64;
        written.store(got, Ordering::Release);
    }
    Some(if s.whole() {
        Ok(std::mem::take(&mut s.saved))
    } else {
        Err(Saver::broken())
    })
}

// ---- How fast ------------------------------------------------------------------

/// How many packets may be on their way at once. It grows while packets
/// arrive without waiting anywhere and shrinks as soon as they start to
/// queue, so there's always room for sound and video. A hiccup of the Wi-Fi,
/// where everything stands still for a moment, costs one step down and is
/// made up for in a fraction of a second.
struct Pace {
    window: f64,
    /// Doubling until packets queue for the first time.
    quick: bool,
    /// The quickest round trip, with nothing queueing. It's measured anew
    /// now and then ([`Drain`]).
    base: u64,
    base_since: u64,
    drain: Option<Drain>,
    /// Sound or video moves too.
    live: bool,
    rtt: f64,
    /// A look is taken once for every windowful: until this packet.
    until: u32,
    least: u64,
    came: u32,
    lost: u32,
    /// The window was used up, so a bigger one would help.
    used_up: bool,
    tokens: f64,
    filled: u64,
}

/// How often the quickest round trip is measured anew.
const BASE_FOR_US: u64 = 8_000_000;

/// For about two round trips fewer packets go out than the way holds, so its
/// queue runs empty and the quickest round trip shows. Without this the queue
/// that files make themselves would count as part of the way after a while,
/// and grow and grow.
struct Drain {
    /// The window before.
    window: f64,
    /// Packets from this one on were sent into an emptying queue.
    from: u32,
    /// Those are coming back: look until this packet.
    until: Option<u32>,
    least: u64,
}

impl Pace {
    fn new() -> Pace {
        Pace {
            window: 10.0,
            quick: true,
            base: u64::MAX,
            base_since: 0,
            drain: None,
            live: false,
            rtt: 20_000.0,
            until: 0,
            least: u64::MAX,
            came: 0,
            lost: 0,
            used_up: false,
            tokens: 2.0,
            filled: 0,
        }
    }

    fn came(
        &mut self,
        now: u64,
        rtt: Option<u64>,
        came: u32,
        lost: u32,
        passed: u32,
        next: u32,
        live: bool,
    ) {
        self.came += came;
        self.lost += lost;
        if let Some(rtt) = rtt {
            if self.base == u64::MAX {
                self.base_since = now;
            }
            self.base = self.base.min(rtt);
            self.least = self.least.min(rtt);
        }
        self.live = live;
        if self.draining(now, rtt, passed, next) {
            return;
        }
        if passed < self.until || self.least == u64::MAX {
            return;
        }
        let base = self.base as f64;
        let least = self.least as f64;
        let queue = (least - base).max(0.0);
        let may = if live { QUEUE_LIVE_US } else { QUEUE_ALONE_US };
        let loss = self.lost as f64 / (self.came + self.lost).max(1) as f64;
        self.rtt += (least - self.rtt) / 4.0;
        if queue > may / 2.0 {
            self.quick = false;
        }
        let by = if self.lost >= 3 && (loss > 0.1 || (loss > 0.02 && queue > may / 2.0)) {
            // Loss with nothing queueing is mostly weak Wi-Fi, where going
            // slower doesn't help; a lot of it, or both, is a full line.
            self.quick = false;
            0.7
        } else {
            let by = (base + may) / (base + queue);
            if self.quick {
                // On a long way that alone would take a minute to get going.
                // On a short one a big step is a hiccup in the sound beside.
                if live && base < 40_000.0 {
                    by.clamp(1.1, 1.25)
                } else {
                    by.clamp(1.25, 2.0)
                }
            } else {
                by.clamp(0.5, 1.25)
            }
        };
        if by < 1.0 || self.used_up {
            self.window = (self.window * by).clamp(self.least_window(), WINDOW as f64);
        }
        (self.least, self.came, self.lost) = (u64::MAX, 0, 0);
        (self.until, self.used_up) = (next, false);
    }

    fn least_window(&self) -> f64 {
        if self.live { 2.0 } else { 4.0 }
    }

    /// Empty the queue when it's time and measure the way. True meanwhile.
    fn draining(&mut self, now: u64, rtt: Option<u64>, passed: u32, next: u32) -> bool {
        let Some(d) = &mut self.drain else {
            if self.base == u64::MAX || now.saturating_sub(self.base_since) < BASE_FOR_US {
                return false;
            }
            // Half of what the way holds by itself.
            let holds = self.window * (self.base as f64 / self.rtt.max(self.base as f64));
            self.drain = Some(Drain {
                window: self.window,
                from: next,
                until: None,
                least: u64::MAX,
            });
            self.window = (holds / 2.0).max(self.least_window()).min(self.window);
            return true;
        };
        if passed <= d.from {
            return true;
        }
        // The first ones may still have waited behind the old queue.
        let until = *d.until.get_or_insert(next);
        d.least = d.least.min(rtt.unwrap_or(u64::MAX));
        if passed < until {
            return true;
        }
        if d.least < u64::MAX {
            self.base = d.least;
        }
        self.window = d.window;
        self.drain = None;
        self.base_since = now;
        (self.least, self.came, self.lost) = (u64::MAX, 0, 0);
        (self.until, self.used_up) = (next, false);
        true
    }

    /// Lost once this many packets sent after it have come. With few on
    /// their way, fewer have to do.
    fn reorder(&self) -> u32 {
        ((self.window / 2.0) as u32).clamp(2, REORDER)
    }

    /// Spread the window over a round trip, a little ahead of it.
    fn fill(&mut self, now: u64) {
        let dt = now.saturating_sub(std::mem::replace(&mut self.filled, now)) as f64;
        let rate = 1.25 * self.window / self.rtt.max(1_000.0);
        self.tokens = (self.tokens + dt.min(1e6) * rate).min((rate * 6_000.0).max(2.0));
    }
}

// ---- Sending -------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Sent {
    /// The number of the packet it last went out in.
    no: u32,
    came: bool,
    /// Waits to go out again.
    again: bool,
}

enum OutStep {
    /// The files are looked at.
    Looking(Receiver<Result<Plan, String>>),
    /// The other PC is asked.
    Asking,
    Going,
    /// Over, and what to say about it.
    Over {
        done: bool,
        no: bool,
        note: String,
    },
}

struct Out {
    id: u64,
    step: OutStep,
    names: Vec<(String, u64)>,
    count: usize,
    total: u64,
    stream: u64,
    pieces: u32,
    plan: Option<Plan>,
    blocks: VecDeque<Vec<u8>>,
    first_block: u32,
    reads: Option<Receiver<Result<Vec<u8>, String>>>,
    /// Everything before this piece has come; `sent` starts here.
    base: u32,
    sent: VecDeque<Sent>,
    /// How many of `sent` are on their way.
    flying: u32,
    again: VecDeque<u32>,
    /// The receiver takes pieces before this one.
    allowed: u32,
    /// The next packet's number, and when the ones on their way went out.
    no: u32,
    log: VecDeque<(u32, u64)>,
    pace: Pace,
    said: u64,
    heard: u64,
    /// When a piece last went out or something about them came, and how
    /// long to wait before one is sent to find out.
    moved: u64,
    patience: u64,
    stop_left: u8,
    speed: Speed,
}

/// Bytes a second, over the last few seconds.
#[derive(Default)]
struct Speed {
    marks: VecDeque<(u64, u64)>,
}

impl Speed {
    fn at(&mut self, now: u64, bytes: u64) {
        if self
            .marks
            .back()
            .is_none_or(|(t, _)| now.saturating_sub(*t) >= 250_000)
        {
            self.marks.push_back((now, bytes));
            while self.marks.len() > 2 && now.saturating_sub(self.marks[1].0) > 4_000_000 {
                self.marks.pop_front();
            }
        }
    }
    fn bytes_a_second(&self) -> Option<f64> {
        let (a, b) = (self.marks.front()?, self.marks.back()?);
        let dt = b.0.saturating_sub(a.0);
        (dt >= 1_000_000).then(|| (b.1.saturating_sub(a.1)) as f64 * 1e6 / dt as f64)
    }
}

fn so_far(done: u64, total: u64, hide: bool) -> String {
    if hide {
        return format!("{:.0}%", (share(done, total) * 100.0).floor());
    }
    format!("{} of {}", size_words(done), size_words(total))
}

/// "310 MB of 1.2 GB · 24 MB a second · about 40 seconds left"
/// With `hide` nothing tells how big the files are.
fn progress(done: u64, total: u64, speed: &Speed, hide: bool) -> String {
    let mut s = so_far(done, total, hide);
    if let Some(v) = speed.bytes_a_second().filter(|v| *v >= 1000.0) {
        if !hide {
            s += &format!(" · {} a second", size_words(v as u64));
        }
        if done < total {
            s += &format!(" · {}", time_words((total - done) as f64 / v));
        }
    }
    s
}

impl Out {
    fn over(&mut self, done: bool, no: bool, note: String) {
        self.step = OutStep::Over { done, no, note };
        // Nothing more is read or kept.
        self.reads = None;
        self.plan = None;
        self.blocks.clear();
        self.sent.clear();
        self.again.clear();
        self.log.clear();
    }

    fn is_over(&self) -> bool {
        matches!(self.step, OutStep::Over { .. })
    }

    /// The other PC still waits for files that won't come.
    fn say_stop_again(&mut self) {
        if !matches!(self.step, OutStep::Over { done: true, .. }) {
            self.stop_left = self.stop_left.max(1);
        }
    }

    fn message(&self, kind: u8) -> Vec<u8> {
        let mut b = vec![kind];
        b.extend_from_slice(&self.id.to_le_bytes());
        b
    }

    fn offer(&self) -> Vec<u8> {
        let mut b = self.message(OFFER);
        b.push(matches!(self.step, OutStep::Going) as u8);
        b.extend_from_slice(&(self.count as u32).to_le_bytes());
        b.extend_from_slice(&self.total.to_le_bytes());
        b.extend_from_slice(&self.stream.to_le_bytes());
        let from = b.len();
        for (n, size) in &self.names {
            if b.len() - from + 10 + n.len() > NAMES_ROOM {
                break;
            }
            b.extend_from_slice(&(n.len() as u16).to_le_bytes());
            b.extend_from_slice(n.as_bytes());
            b.extend_from_slice(&size.to_le_bytes());
        }
        b
    }

    /// What isn't about pieces: looking at files, asking, stopping.
    fn tick(&mut self, now: u64, out: &mut Vec<Vec<u8>>) {
        match &self.step {
            OutStep::Looking(from) => match from.try_recv() {
                Ok(Ok(p)) => {
                    self.names = p
                        .files
                        .iter()
                        .take(100)
                        .map(|f| (f.name.clone(), f.size))
                        .collect();
                    (self.count, self.total, self.stream) = (p.files.len(), p.total, p.stream);
                    self.pieces = p.stream.div_ceil(PIECE as u64) as u32;
                    self.plan = Some(p);
                    self.step = OutStep::Asking;
                    self.heard = now;
                    self.said = 0;
                }
                Ok(Err(why)) => self.over(false, false, why),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.over(false, false, "This PC couldn't look at the files.".into());
                }
            },
            OutStep::Over { .. } => {
                if self.stop_left > 0 && now.saturating_sub(self.said) >= AGAIN_US {
                    self.said = now;
                    self.stop_left -= 1;
                    out.push(self.message(STOP));
                }
                return;
            }
            _ => {}
        }
        if matches!(self.step, OutStep::Asking | OutStep::Going) {
            // Once all pieces are there, this asks whether they're saved.
            let ask = matches!(self.step, OutStep::Asking)
                || self.base >= self.pieces
                || (self.flying == 0 && now.saturating_sub(self.moved) > AGAIN_US);
            if ask && now.saturating_sub(self.said) >= AGAIN_US {
                self.said = now;
                out.push(self.offer());
            }
        }
        self.read_more();
    }

    /// The other PC takes the files: start reading them.
    fn go(&mut self, now: u64) {
        if !matches!(self.step, OutStep::Asking) {
            return;
        }
        let Some(plan) = self.plan.take() else { return };
        let (to, from) = sync_channel(READ_AHEAD);
        let begun = std::thread::Builder::new()
            .name("lantern-link-read".into())
            .spawn(move || read_all(&plan, to));
        if begun.is_err() {
            self.stop_left = STOP_TRIES;
            self.over(
                false,
                false,
                "This PC couldn't start reading the files.".into(),
            );
            return;
        }
        self.reads = Some(from);
        self.step = OutStep::Going;
        self.moved = now;
        self.pace.filled = now;
    }

    fn read_more(&mut self) {
        while self.blocks.len() < WINDOW as usize / BLOCK_PIECES + 2 {
            let Some(from) = &self.reads else { return };
            match from.try_recv() {
                Ok(Ok(b)) => self.blocks.push_back(b),
                Ok(Err(why)) => {
                    self.stop_left = STOP_TRIES;
                    self.said = 0;
                    self.over(false, false, why);
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.reads = None;
                    let have = (self.first_block as usize + self.blocks.len()) * BLOCK_PIECES;
                    if have < self.pieces as usize {
                        self.stop_left = STOP_TRIES;
                        self.said = 0;
                        self.over(false, false, "This PC couldn't read the files.".into());
                    }
                    return;
                }
            }
        }
    }

    fn piece(&self, i: u32) -> Option<&[u8]> {
        let block = (i as usize / BLOCK_PIECES).checked_sub(self.first_block as usize)?;
        let b = self.blocks.get(block)?;
        let from = i as usize % BLOCK_PIECES * PIECE;
        b.get(from..(from + PIECE).min(b.len()))
            .filter(|p| !p.is_empty())
    }

    /// The next packet of pieces, if one may go now.
    fn next(&mut self, now: u64) -> Option<Vec<u8>> {
        if !matches!(self.step, OutStep::Going) {
            return None;
        }
        // Nothing heard for a while: one piece goes out to learn what came.
        let probe = self.flying > 0 && now.saturating_sub(self.moved) > self.patience;
        if probe {
            self.patience = (self.patience * 2).min(PROBE_MOST_US);
            let at = self.sent.iter().position(|s| !s.came && !s.again)?;
            self.sent[at].again = true;
            self.flying -= 1;
            self.again.push_front(self.base + at as u32);
        }
        while let Some(i) = self.again.front() {
            let waits = i
                .checked_sub(self.base)
                .and_then(|n| self.sent.get(n as usize))
                .is_some_and(|s| s.again && !s.came);
            if waits {
                break;
            }
            self.again.pop_front();
        }
        let next = self.base + self.sent.len() as u32;
        let i = match self.again.front() {
            Some(i) => *i,
            None if next < self.pieces.min(self.allowed) && next - self.base < WINDOW => next,
            None => return None,
        };
        if self.piece(i).is_none() {
            self.read_more();
            self.piece(i)?;
        }
        if !probe {
            if self.flying as f64 >= self.pace.window {
                self.pace.used_up = true;
                return None;
            }
            if self.pace.tokens < 1.0 {
                return None;
            }
        }
        self.pace.tokens -= 1.0;
        let mut b = self.message(PIECES);
        b.extend_from_slice(&self.no.to_le_bytes());
        b.extend_from_slice(&i.to_le_bytes());
        b.extend_from_slice(self.piece(i)?);
        let s = Sent {
            no: self.no,
            came: false,
            again: false,
        };
        if i == next {
            self.sent.push_back(s);
        } else {
            self.again.pop_front();
            self.sent[(i - self.base) as usize] = s;
        }
        self.log.push_back((self.no, now));
        self.no += 1;
        self.flying += 1;
        self.moved = now;
        Some(b)
    }

    /// The other PC says what came.
    fn came(&mut self, now: u64, b: &[u8], live: bool) -> bool {
        const FIXED: usize = 16;
        if b.len() < FIXED {
            return false;
        }
        let (base, allowed, passed, held) =
            (u32_at(b, 0), u32_at(b, 4), u32_at(b, 8), u32_at(b, 12));
        self.heard = now;
        if self.is_over() {
            self.say_stop_again();
            return true;
        }
        self.go(now);
        let next = self.base + self.sent.len() as u32;
        // `passed` is one more than the newest packet that came.
        if !matches!(self.step, OutStep::Going) || base > next || passed > self.no {
            return base <= next && passed <= self.no;
        }
        self.allowed = self.allowed.max(allowed.min(self.pieces));
        let mut rtt = None;
        while let Some((no, at)) = self.log.front().copied() {
            if no >= passed {
                break;
            }
            if no + 1 == passed {
                rtt = Some(now.saturating_sub(at).saturating_sub(held as u64).max(100));
            }
            self.log.pop_front();
        }
        let mut news = 0;
        while self.base < base {
            if self.sent.pop_front().is_some_and(|s| !s.came) {
                news += 1;
            }
            self.base += 1;
        }
        for (n, bits) in b[FIXED..].iter().enumerate() {
            for bit in 0..8 {
                if bits >> bit & 1 == 0 {
                    continue;
                }
                let i = base as u64 + 1 + (n * 8 + bit) as u64;
                let s = i
                    .checked_sub(self.base as u64)
                    .and_then(|i| self.sent.get_mut(i as usize));
                if let Some(s) = s
                    && !s.came
                {
                    s.came = true;
                    news += 1;
                }
            }
        }
        let (mut lost, mut flying) = (0, 0);
        let reorder = self.pace.reorder();
        for (n, s) in self.sent.iter_mut().enumerate() {
            if s.came || s.again {
                continue;
            }
            if s.no + reorder < passed {
                s.again = true;
                lost += 1;
                self.again.push_back(self.base + n as u32);
            } else {
                flying += 1;
            }
        }
        self.flying = flying;
        while (self.first_block + 1) as usize * BLOCK_PIECES <= self.base as usize
            && self.blocks.pop_front().is_some()
        {
            self.first_block += 1;
        }
        if news > 0 || rtt.is_some() {
            self.moved = now;
            self.patience = ((self.pace.rtt * 3.0) as u64).clamp(PROBE_LEAST_US, PROBE_MOST_US);
        }
        self.pace.came(now, rtt, news, lost, passed, self.no, live);
        true
    }

    fn answer(&mut self, now: u64, say: Say, them: &str) {
        self.heard = now;
        if self.is_over() {
            if say == Say::Asking {
                self.say_stop_again();
            } else {
                self.stop_left = 0;
            }
            return;
        }
        let what = what_words(&self.names, self.count);
        let (done, no, note) = match say {
            Say::Asking => return,
            // Once it's saved there, the last word on the pieces may be
            // missing here. They must all have gone out, though.
            Say::Saved if self.base + self.sent.len() as u32 >= self.pieces => {
                (true, false, format!("Sent {what} to {them}."))
            }
            Say::No => (false, true, format!("{them} said no to {what}.")),
            Say::Stopped => (false, false, format!("It was stopped on {them}.")),
            Say::Full => (
                false,
                false,
                format!("There isn't enough room on {them}, so it stopped."),
            ),
            Say::Failed | Say::Saved => (
                false,
                false,
                format!("{them} couldn't save the files. Lantern Link there says why."),
            ),
            Say::Unknown if matches!(self.step, OutStep::Asking) => return,
            Say::Unknown => (
                false,
                false,
                format!("Lantern Link was started again on {them}, so it stopped. Send it again."),
            ),
        };
        self.over(done, no, note);
    }

    /// Bytes of the stream that have come, held against the files' size.
    fn done(&self) -> u64 {
        part_of(self.base as u64 * PIECE as u64, self.stream, self.total)
    }

    fn view(&self, now: u64, them: &str) -> Side {
        let what = what_words(&self.names, self.count);
        let quiet = now.saturating_sub(self.heard) > QUIET_US;
        let (state, title, detail) = match &self.step {
            OutStep::Looking(_) => (
                "looking",
                "Looking at the files...".to_string(),
                String::new(),
            ),
            OutStep::Asking if quiet => (
                "asking",
                format!("Trying to reach {them}..."),
                format!("It will be asked about {what}."),
            ),
            OutStep::Asking => (
                "asking",
                format!("Waiting for someone at {them} to accept {what}"),
                size_words(self.total),
            ),
            OutStep::Going if quiet => (
                "going",
                format!("Trying to reach {them}..."),
                format!(
                    "It goes on by itself. {} of {} so far.",
                    size_words(self.done()),
                    size_words(self.total)
                ),
            ),
            OutStep::Going if self.base >= self.pieces => {
                ("going", format!("{them} is saving {what}"), String::new())
            }
            OutStep::Going => (
                "going",
                format!("Sending {what} to {them}"),
                progress(self.done(), self.total, &self.speed, false),
            ),
            OutStep::Over { done, no, note } => (
                if *done {
                    "done"
                } else if *no {
                    "no"
                } else {
                    "failed"
                },
                note.clone(),
                String::new(),
            ),
        };
        Side {
            state,
            title,
            detail,
            part: share(self.base as u64, self.pieces as u64),
            folder: None,
            file: None,
            batch: self.id,
        }
    }
}

fn part_of(stream_done: u64, stream: u64, total: u64) -> u64 {
    (stream_done.min(stream) as u128 * total as u128 / stream.max(1) as u128) as u64
}

fn share(done: u64, all: u64) -> f64 {
    (done as f64 / all.max(1) as f64).min(1.0)
}

// ---- Receiving ------------------------------------------------------------------

/// Ends the saving when it goes, whatever is still waiting to be saved.
struct Stopper(Arc<AtomicBool>);

impl Drop for Stopper {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct Taking {
    _stopper: Stopper,
    to: Sender<Vec<u8>>,
    end: Receiver<SaveEnd>,
    written: Arc<AtomicU64>,
    /// The next piece to hand on, and later ones that came already.
    next: u32,
    held: BTreeMap<u32, Vec<u8>>,
    /// Pieces in order, handed on together.
    ready: Vec<u8>,
    allowed: u32,
    /// One more than the newest packet, and when it came.
    passed: u32,
    passed_at: u64,
    news: bool,
    told: u64,
    folder: PathBuf,
    speed: Speed,
}

enum InStep {
    Asking,
    Taking(Box<Taking>),
    Over { done: bool, note: String },
}

struct In {
    id: u64,
    step: InStep,
    names: Vec<(String, u64)>,
    count: usize,
    total: u64,
    stream: u64,
    pieces: u32,
    heard: u64,
    saved: Vec<PathBuf>,
}

impl In {
    /// `hide`: say it without a name in it.
    fn view(&self, now: u64, them: &str, hide: bool) -> Side {
        let what = match (hide, self.count) {
            (true, 1) => "a file".into(),
            _ => what_words(&self.names, self.count),
        };
        let mut part = 0.0;
        let mut folder = None;
        let (state, title, detail) = match &self.step {
            InStep::Asking if hide => {
                let its = if self.count == 1 {
                    "Its name is"
                } else {
                    "Their names are"
                };
                (
                    "asking",
                    format!("Someone wants to send you {what}"),
                    format!("{its} hidden while you're showing something. Press Show to see more."),
                )
            }
            InStep::Asking => {
                let mut d = size_words(self.total);
                if self.count > 1 {
                    let names: Vec<String> =
                        self.names.iter().take(4).map(|(n, _)| short(n)).collect();
                    d += &format!(": {}", names.join(", "));
                    if self.count > names.len() {
                        d += &format!(" and {} more", self.count - names.len());
                    }
                }
                ("asking", format!("{them} wants to send you {what}"), d)
            }
            InStep::Taking(t) => {
                folder = Some(t.folder.clone());
                part = share(t.next as u64, self.pieces as u64);
                let done = part_of(t.next as u64 * PIECE as u64, self.stream, self.total);
                if t.next >= self.pieces {
                    ("going", format!("Saving {what}"), String::new())
                } else if now.saturating_sub(self.heard) > QUIET_US {
                    (
                        "going",
                        format!("Trying to reach {them}..."),
                        format!(
                            "It goes on by itself. {} so far.",
                            so_far(done, self.total, hide)
                        ),
                    )
                } else {
                    (
                        "going",
                        format!("Getting {what} from {them}"),
                        progress(done, self.total, &t.speed, hide),
                    )
                }
            }
            InStep::Over { done, note } => {
                folder = self
                    .saved
                    .first()
                    .and_then(|p| p.parent())
                    .map(Path::to_path_buf);
                (
                    if *done { "done" } else { "failed" },
                    if *done && hide {
                        format!("Saved {what}.")
                    } else {
                        note.clone()
                    },
                    String::new(),
                )
            }
        };
        Side {
            state,
            title,
            detail,
            part,
            folder,
            file: self.saved.first().cloned(),
            batch: self.id,
        }
    }

    fn piece(&mut self, now: u64, no: u32, i: u32, data: &[u8]) -> bool {
        let last = self.pieces - 1;
        let InStep::Taking(t) = &mut self.step else {
            return true;
        };
        let right = if i == last {
            (self.stream - last as u64 * PIECE as u64) as usize
        } else {
            PIECE
        };
        if i > last || data.len() != right {
            return false;
        }
        self.heard = now;
        t.news = true;
        if no >= t.passed {
            (t.passed, t.passed_at) = (no.saturating_add(1), now);
        }
        // Come before, or more than there's room for.
        if i < t.next || i >= t.allowed {
            return true;
        }
        if i > t.next {
            t.held.entry(i).or_insert_with(|| data.to_vec());
            return true;
        }
        t.ready.extend_from_slice(data);
        t.next += 1;
        while let Some(d) = t.held.remove(&t.next) {
            t.ready.extend_from_slice(&d);
            t.next += 1;
        }
        if t.ready.len() >= 64 << 10 || t.next >= self.pieces {
            t.hand_on();
        }
        true
    }

    /// Tell the sender what came.
    fn came(&mut self, now: u64) -> Option<Vec<u8>> {
        let (id, pieces) = (self.id, self.pieces);
        let InStep::Taking(t) = &mut self.step else {
            return None;
        };
        let on_disk = (t.written.load(Ordering::Acquire) / PIECE as u64) as u32;
        let allowed = (t.next.saturating_add(WINDOW))
            .min(on_disk.saturating_add(UNSAVED))
            .min(pieces)
            .max(t.allowed);
        t.news |= allowed - t.allowed.min(allowed) > WINDOW / 4
            || (allowed > t.allowed && t.allowed <= t.next);
        // Nothing comes: say it again now and then, in case the other PC has
        // stopped and that got lost.
        let quiet = now.saturating_sub(self.heard.max(t.told)) >= ASK_AGAIN_US;
        if !(t.news || quiet) || now.saturating_sub(t.told) < ACK_US {
            return None;
        }
        t.allowed = allowed;
        (t.news, t.told) = (false, now);
        let mut b = vec![CAME];
        b.extend_from_slice(&id.to_le_bytes());
        for n in [
            t.next,
            t.allowed,
            t.passed,
            now.saturating_sub(t.passed_at).min(u32::MAX as u64) as u32,
        ] {
            b.extend_from_slice(&n.to_le_bytes());
        }
        let from = b.len();
        for i in t.held.keys() {
            let bit = (i - t.next - 1) as usize;
            if b.len() <= from + bit / 8 {
                b.resize(from + bit / 8 + 1, 0);
            }
            b[from + bit / 8] |= 1 << (bit % 8);
        }
        Some(b)
    }
}

impl Taking {
    fn hand_on(&mut self) {
        if !self.ready.is_empty() {
            // When the saving ended early, `end` says why.
            let _ = self.to.send(std::mem::take(&mut self.ready));
        }
    }
}

// ---- Both, per PC ------------------------------------------------------------------

/// Where to save files.
#[derive(Debug, Clone, PartialEq)]
pub struct SaveTo {
    pub folder: PathBuf,
    /// Make the folder when it isn't there. Not for one the person picked: a
    /// missing one is on a disk that was unplugged, most likely.
    pub make: bool,
}

/// One direction, as the window shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Side {
    /// `looking`, `asking`, `going`, `done`, `no` or `failed`.
    pub state: &'static str,
    pub title: String,
    pub detail: String,
    /// How much of it is done, 0 to 1.
    pub part: f64,
    /// Where they're saved, and the first of them.
    pub folder: Option<PathBuf>,
    pub file: Option<PathBuf>,
    /// Which files these are, so a click is never taken for others.
    pub batch: u64,
}

#[derive(Default)]
struct WithPc {
    out: Option<Out>,
    into: Option<In>,
    /// How the last few batches from there ended, for when it asks again.
    ended: VecDeque<(u64, Say)>,
    answers: VecDeque<Vec<u8>>,
}

impl WithPc {
    fn say(&mut self, id: u64, say: Say) {
        // More than a few at once is no honest PC.
        if self.answers.len() < 8 {
            let mut b = vec![ANSWER];
            b.extend_from_slice(&id.to_le_bytes());
            b.push(say as u8);
            self.answers.push_back(b);
        }
    }

    /// The other PC waits for files this one knows nothing about.
    fn stop_unknown(&mut self, id: u64) {
        if self.answers.is_empty() {
            let mut b = vec![STOP];
            b.extend_from_slice(&id.to_le_bytes());
            self.answers.push_back(b);
        }
    }

    fn end_in(&mut self, say: Say, done: bool, note: String) {
        if let Some(i) = &mut self.into {
            i.step = InStep::Over { done, note };
            let id = i.id;
            self.ended.push_back((id, say));
            if self.ended.len() > 16 {
                self.ended.pop_front();
            }
            self.say(id, say);
        }
    }

    fn in_runs(&self) -> bool {
        self.into
            .as_ref()
            .is_some_and(|i| !matches!(i.step, InStep::Over { .. }))
    }

    fn out_runs(&self) -> bool {
        self.out.as_ref().is_some_and(|o| !o.is_over())
    }
}

/// All files on their way, to and from every paired PC. It outlives a
/// session, and Link itself being started again.
#[derive(Default)]
pub struct Files {
    pcs: HashMap<LinkId, WithPc>,
    /// Held by every thread that saves files.
    savers: Arc<()>,
}

impl Files {
    /// Offer files to a paired PC. An error is a sentence for the window.
    pub fn send(&mut self, to: LinkId, now: u64, paths: Vec<PathBuf>) -> Result<(), String> {
        let pc = self.pcs.entry(to).or_default();
        if pc.out_runs() {
            return Err("Files are already on their way there. Wait until they've arrived, or stop them first.".into());
        }
        if paths.is_empty() {
            return Err("Pick at least one file.".into());
        }
        if paths.len() > MAX_FILES {
            return Err(format!(
                "That's more than {MAX_FILES} files. Pack them into a .zip file and send that."
            ));
        }
        let (tell, look) = channel();
        let count = paths.len();
        std::thread::Builder::new()
            .name("lantern-link-look".into())
            .spawn(move || {
                let _ = tell.send(plan(&paths));
            })
            .map_err(|_| "This PC couldn't look at the files.".to_string())?;
        pc.out = Some(Out {
            id: u64::from_le_bytes(random_bytes()),
            step: OutStep::Looking(look),
            names: Vec::new(),
            count,
            total: 0,
            stream: 0,
            pieces: 0,
            plan: None,
            blocks: VecDeque::new(),
            first_block: 0,
            reads: None,
            base: 0,
            sent: VecDeque::new(),
            flying: 0,
            again: VecDeque::new(),
            allowed: 0,
            no: 0,
            log: VecDeque::new(),
            pace: Pace::new(),
            said: 0,
            heard: now,
            moved: now,
            patience: PROBE_LEAST_US,
            stop_left: 0,
            speed: Speed::default(),
        });
        Ok(())
    }

    /// The person's answer to the question about `batch`: a folder to save
    /// the files in, or no. False when that question isn't there any more.
    pub fn answer(&mut self, from: LinkId, now: u64, batch: u64, to: Option<SaveTo>) -> bool {
        let Some(pc) = self.pcs.get_mut(&from) else {
            return false;
        };
        let Some(i) = pc.into.as_mut().filter(|i| i.id == batch) else {
            return false;
        };
        if !matches!(i.step, InStep::Asking) {
            return false;
        }
        let Some(save_to) = to else {
            pc.end_in(Say::No, false, String::new());
            pc.into = None;
            return true;
        };
        let (to, data) = channel::<Vec<u8>>();
        let (tell, end) = channel();
        let written = Arc::new(AtomicU64::new(0));
        let stopper = Stopper(Arc::default());
        let stopped = stopper.0.clone();
        let (w, dir) = (written.clone(), save_to.clone());
        let asked = Asked {
            names: i.names.clone(),
            count: i.count,
            total: i.total,
            stream: i.stream,
        };
        let saver = self.savers.clone();
        let begun = std::thread::Builder::new()
            .name("lantern-link-save".into())
            .spawn(move || {
                if let Some(r) = save_all(&dir, asked, &data, &w, stopped) {
                    let _ = tell.send(r);
                }
                drop(saver);
            });
        if begun.is_err() {
            pc.end_in(
                Say::Failed,
                false,
                "This PC couldn't start saving the files.".into(),
            );
            return true;
        }
        i.heard = now;
        i.step = InStep::Taking(Box::new(Taking {
            _stopper: stopper,
            to,
            end,
            written,
            next: 0,
            held: BTreeMap::new(),
            ready: Vec::new(),
            allowed: 0,
            passed: 0,
            passed_at: now,
            news: true,
            told: 0,
            folder: save_to.folder,
            speed: Speed::default(),
        }));
        true
    }

    /// Stop sending to this PC. Once it's over, this puts the last word about
    /// it away.
    pub fn stop_out(&mut self, to: LinkId) {
        let Some(pc) = self.pcs.get_mut(&to) else {
            return;
        };
        if let Some(o) = &mut pc.out {
            if o.is_over() {
                if o.stop_left == 0 {
                    pc.out = None;
                } else {
                    // Still being told to the other PC.
                    o.over(false, false, String::new());
                }
                return;
            }
            let asked = !matches!(o.step, OutStep::Looking(_));
            o.over(false, false, "You stopped it.".into());
            (o.stop_left, o.said) = (if asked { STOP_TRIES } else { 0 }, 0);
        }
    }

    /// The same for files coming from this PC. What was whole already stays.
    pub fn stop_in(&mut self, from: LinkId) {
        let Some(pc) = self.pcs.get_mut(&from) else {
            return;
        };
        if pc.in_runs() {
            pc.end_in(Say::Stopped, false, "You stopped it.".into());
        } else {
            pc.into = None;
        }
    }

    /// This PC said goodbye, or was switched off or removed: nothing goes on.
    pub fn gone(&mut self, pc: LinkId, why: &str) {
        if let Some(p) = self.pcs.get_mut(&pc) {
            if let Some(o) = p.out.as_mut().filter(|o| !o.is_over()) {
                o.over(false, false, why.into());
                o.stop_left = 0;
            }
            if let Some(i) = &p.into {
                match i.step {
                    InStep::Asking => p.into = None,
                    InStep::Taking(_) => p.end_in(Say::Stopped, false, why.into()),
                    InStep::Over { .. } => {}
                }
            }
            p.answers.clear();
        }
    }

    /// Forget everything about this PC.
    pub fn forget(&mut self, pc: LinkId) {
        self.pcs.remove(&pc);
    }

    /// The app closes: end everything, and wait a moment until no half saved
    /// file is left behind.
    pub fn finish(&mut self) {
        self.pcs.clear();
        for _ in 0..200 {
            if Arc::strong_count(&self.savers) == 1 {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Files are moving, so the network is looked at often.
    pub fn busy(&self) -> bool {
        self.pcs.values().any(|p| {
            p.out
                .as_ref()
                .is_some_and(|o| matches!(o.step, OutStep::Going))
                || p.into
                    .as_ref()
                    .is_some_and(|i| matches!(i.step, InStep::Taking(_)))
        })
    }

    /// Sending to and receiving from this PC, for the window. `them` is its
    /// name.
    pub fn view(
        &self,
        pc: LinkId,
        now: u64,
        them: &str,
        hide: bool,
    ) -> (Option<Side>, Option<Side>) {
        self.pcs.get(&pc).map_or((None, None), |p| {
            (
                p.out
                    .as_ref()
                    .map(|o| o.view(now, them))
                    // Put away, and only still told to the other PC.
                    .filter(|v| !v.title.is_empty()),
                p.into.as_ref().map(|i| i.view(now, them, hide)),
            )
        })
    }

    /// A message from a paired PC, after its lock was checked. False when it
    /// makes no sense.
    pub(crate) fn message(
        &mut self,
        from: LinkId,
        now: u64,
        b: &[u8],
        live: bool,
        them: &str,
    ) -> bool {
        if b.len() < 9 {
            return false;
        }
        let (kind, id, b) = (b[0], u64_at(b, 1), &b[9..]);
        let pc = self.pcs.entry(from).or_default();
        let ours = pc.out.as_mut().filter(|o| o.id == id);
        match kind {
            ANSWER => {
                let Some(say) = b.first().and_then(|b| Say::from(*b)) else {
                    return false;
                };
                if let Some(o) = ours {
                    o.answer(now, say, them);
                }
                true
            }
            CAME => match ours {
                Some(o) => o.came(now, b, live),
                // Files from before this Link was started again.
                None => {
                    pc.stop_unknown(id);
                    true
                }
            },
            OFFER => pc.offered(now, id, b),
            STOP => {
                if pc.into.as_ref().is_some_and(|i| i.id == id) && pc.in_runs() {
                    if matches!(pc.into.as_ref().map(|i| &i.step), Some(InStep::Asking)) {
                        // The question just goes.
                        pc.end_in(Say::Stopped, false, String::new());
                        pc.into = None;
                    } else {
                        pc.end_in(Say::Stopped, false, format!("{them} stopped sending."));
                    }
                } else {
                    pc.say(id, Say::Stopped);
                }
                true
            }
            PIECES => {
                if b.len() <= 8 {
                    return false;
                }
                let (no, i) = (u32_at(b, 0), u32_at(b, 4));
                if let Some(t) = pc
                    .into
                    .as_mut()
                    .filter(|x| x.id == id && matches!(x.step, InStep::Taking(_)))
                {
                    return t.piece(now, no, i, &b[8..]);
                }
                // Once for each burst of them is enough.
                if pc.answers.is_empty() {
                    let say = pc.how_it_ended(id).unwrap_or(Say::Unknown);
                    pc.say(id, say);
                }
                true
            }
            _ => false,
        }
    }

    /// Whatever isn't about pieces, for one PC that can be reached: messages
    /// to send now.
    pub(crate) fn tick(&mut self, id: LinkId, now: u64) -> Vec<Vec<u8>> {
        let Some(pc) = self.pcs.get_mut(&id) else {
            return Vec::new();
        };
        let mut out: Vec<Vec<u8>> = pc.answers.drain(..).collect();
        if let Some(o) = &mut pc.out {
            o.tick(now, &mut out);
        }
        if let Some(i) = &mut pc.into
            && let Some(b) = i.came(now)
        {
            out.push(b);
        }
        out
    }

    /// What time does to files, whether or not their PC can be reached.
    pub(crate) fn pass_time(&mut self, now: u64, name: impl Fn(LinkId) -> String) {
        for (id, pc) in &mut self.pcs {
            if let Some(o) = &mut pc.out {
                let at = o.done();
                o.speed.at(now, at);
                if matches!(o.step, OutStep::Asking | OutStep::Going)
                    && now.saturating_sub(o.heard) > BREAK_US
                {
                    // For when it comes back.
                    o.stop_left = STOP_TRIES;
                    o.over(
                        false,
                        false,
                        format!(
                            "{} couldn't be reached for 10 minutes, so it stopped.",
                            name(*id)
                        ),
                    );
                }
            }
            let Some(i) = &mut pc.into else { continue };
            match &mut i.step {
                InStep::Asking if now.saturating_sub(i.heard) > ASK_GONE_US => pc.into = None,
                InStep::Taking(t) => {
                    let done = part_of(t.next as u64 * PIECE as u64, i.stream, i.total);
                    t.speed.at(now, done);
                    match t.end.try_recv() {
                        Ok(Ok(saved)) => {
                            let what = what_words(&i.names, i.count);
                            // The name it really got, "photo (2).jpg" perhaps.
                            let what = match &saved[..] {
                                [one] => one.file_name().map_or(what, |n| {
                                    format!("\"{}\"", short(&n.to_string_lossy()))
                                }),
                                _ => what,
                            };
                            i.saved = saved;
                            pc.end_in(
                                Say::Saved,
                                true,
                                format!("Saved {what} from {}.", name(*id)),
                            );
                        }
                        Ok(Err(Unsaved(say, note))) => pc.end_in(say, false, note),
                        Err(TryRecvError::Disconnected) => pc.end_in(
                            Say::Failed,
                            false,
                            "This PC couldn't save the files.".into(),
                        ),
                        Err(TryRecvError::Empty) if now.saturating_sub(i.heard) > BREAK_US => pc
                            .end_in(
                                Say::Stopped,
                                false,
                                format!(
                                    "{} couldn't be reached for 10 minutes, so it stopped.",
                                    name(*id)
                                ),
                            ),
                        Err(TryRecvError::Empty) => {}
                    }
                }
                _ => {}
            }
        }
    }

    /// The next packet of pieces for this PC, if one may go now.
    pub(crate) fn next(&mut self, id: LinkId, now: u64) -> Option<Vec<u8>> {
        self.pcs.get_mut(&id)?.out.as_mut()?.next(now)
    }

    pub(crate) fn fill(&mut self, id: LinkId, now: u64) {
        if let Some(o) = self.pcs.get_mut(&id).and_then(|p| p.out.as_mut()) {
            o.pace.fill(now);
        }
    }

    pub(crate) fn pcs(&self) -> Vec<LinkId> {
        self.pcs.keys().copied().collect()
    }
}

impl WithPc {
    fn how_it_ended(&self, id: u64) -> Option<Say> {
        self.ended.iter().find(|(i, _)| *i == id).map(|(_, s)| *s)
    }

    fn offered(&mut self, now: u64, id: u64, b: &[u8]) -> bool {
        if let Some(i) = self.into.as_mut().filter(|i| i.id == id) {
            match &mut i.step {
                InStep::Asking => {
                    i.heard = now;
                    self.say(id, Say::Asking);
                    return true;
                }
                InStep::Taking(t) => {
                    i.heard = now;
                    t.news = true;
                    return true;
                }
                InStep::Over { .. } => {}
            }
        }
        if let Some(say) = self.how_it_ended(id) {
            self.say(id, say);
            return true;
        }
        const FIXED: usize = 1 + 4 + 8 + 8;
        if b.len() < FIXED {
            return false;
        }
        if b[0] != 0 {
            // Half way there, and not known here: this Link was started again.
            self.say(id, Say::Unknown);
            return true;
        }
        let (count, total, stream) = (u32_at(b, 1) as usize, u64_at(b, 5), u64_at(b, 13));
        // Each file takes at least its header and checksum.
        let sane = (1..=MAX_FILES).contains(&count)
            && stream <= MAX_STREAM
            && total
                .checked_add(count as u64 * 26)
                .is_some_and(|least| least <= stream);
        if !sane {
            return false;
        }
        let (mut names, mut at) = (Vec::new(), FIXED);
        while names.len() < count && at + 2 <= b.len() {
            let n = u16::from_le_bytes([b[at], b[at + 1]]) as usize;
            if at + 2 + n + 8 > b.len() {
                break;
            }
            let name = safe_name(&String::from_utf8_lossy(&b[at + 2..at + 2 + n]));
            names.push((name, u64_at(b, at + 2 + n)));
            at += 2 + n + 8;
        }
        if names.is_empty() {
            return false;
        }
        if self.in_runs() {
            // It only sends one batch at a time, so it lost the last one.
            self.end_in(Say::Stopped, false, String::new());
        }
        self.into = Some(In {
            id,
            step: InStep::Asking,
            names,
            count,
            total,
            stream,
            pieces: stream.div_ceil(PIECE as u64) as u32,
            heard: now,
            saved: Vec::new(),
        });
        self.say(id, Say::Asking);
        true
    }
}

// ---- Where files go on this PC ---------------------------------------------------

/// Where files from other PCs are saved: "Lantern Link" in this person's
/// Downloads folder, wherever that is. It's made when it's first needed.
pub fn save_folder() -> Option<PathBuf> {
    downloads().map(|d| d.join("Lantern Link"))
}

#[cfg(not(windows))]
fn downloads() -> Option<PathBuf> {
    let set = |k: &str| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let home = set("HOME")?;
    let dirs = set("XDG_CONFIG_HOME")
        .unwrap_or_else(|| home.join(".config"))
        .join("user-dirs.dirs");
    let picked = std::fs::read_to_string(dirs)
        .ok()
        .and_then(|t| downloads_in(&t, &home));
    Some(picked.unwrap_or_else(|| home.join("Downloads")))
}

/// The Downloads folder in the desktop's own list of folders, which has it in
/// the person's language: `XDG_DOWNLOAD_DIR="$HOME/Hentet"`.
#[cfg(not(windows))]
fn downloads_in(list: &str, home: &Path) -> Option<PathBuf> {
    let v = list
        .lines()
        .filter_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))
        .next_back()?
        .trim()
        .trim_matches('"');
    let p = match v.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(v),
    };
    p.is_absolute().then_some(p)
}

#[cfg(windows)]
fn downloads() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(
            id: *const Guid,
            flags: u32,
            token: *mut std::ffi::c_void,
            out: *mut *mut u16,
        ) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(p: *mut std::ffi::c_void);
    }
    // FOLDERID_Downloads
    const DOWNLOADS: Guid = Guid(
        0x374d_e290,
        0x123f,
        0x4565,
        [0x91, 0x64, 0x39, 0xc4, 0x92, 0x5e, 0x46, 0x7b],
    );
    let mut out = std::ptr::null_mut::<u16>();
    // SAFETY: a folder's id, and a place for the text's address.
    let r = unsafe { SHGetKnownFolderPath(&DOWNLOADS, 0, std::ptr::null_mut(), &mut out) };
    let mut found = None;
    if r == 0 && !out.is_null() {
        // SAFETY: Windows gave a text that ends with a zero.
        let text = unsafe {
            let len = (0..).take_while(|i| *out.add(*i) != 0).count();
            std::slice::from_raw_parts(out, len)
        };
        found = Some(PathBuf::from(std::ffi::OsString::from_wide(text)));
    }
    // SAFETY: it's ours to give back, and nothing (null) is fine too.
    unsafe { CoTaskMemFree(out.cast()) };
    found
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads")))
}

/// Open the folder files were saved in, with the file picked out where that's
/// possible. False when nothing could be opened.
pub fn show_saved(side: &Side) -> bool {
    let Some(folder) = side.folder.as_deref().filter(|f| f.is_dir()) else {
        return false;
    };
    #[cfg(windows)]
    let mut c = {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("explorer.exe");
        match side.file.as_deref().filter(|f| f.exists()) {
            // A name on Windows never holds a quote mark.
            Some(f) => c.raw_arg(format!("/select,\"{}\"", f.display())),
            None => c.arg(folder),
        };
        c
    };
    #[cfg(not(windows))]
    let mut c = {
        let mut c = std::process::Command::new("xdg-open");
        // An AppImage's own libraries aren't for the file manager.
        c.arg(folder).env_remove("LD_LIBRARY_PATH");
        c
    };
    use std::process::Stdio;
    let run = (c.stdin(Stdio::null()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    // Waited for elsewhere, so nothing is left behind and nothing waits.
    run.is_ok_and(|mut child| {
        std::thread::Builder::new()
            .name("lantern-link-show".into())
            .spawn(move || child.wait())
            .is_ok()
    })
}

/// A file as the desktop hands it over ("file:///home/me/a%20b.txt"), as a
/// path. `None` for anything that isn't a file on this PC.
pub fn path_from_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let b = rest.as_bytes();
    let hex = |i: usize| (*b.get(i)? as char).to_digit(16);
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        if b[i] == b'%' {
            out.push((hex(i + 1)? * 16 + hex(i + 2)?) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    if out.contains(&0) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
    }
    #[cfg(not(unix))]
    {
        // "/C:/Users/me" there.
        let t = String::from_utf8(out).ok()?;
        Some(PathBuf::from(t.trim_start_matches('/')))
    }
}

#[cfg(test)]
#[path = "files/tests.rs"]
mod tests;
