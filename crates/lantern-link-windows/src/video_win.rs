// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Screens, windows and cameras on Windows, with no driver.
//!
//! - Screens and windows are read with Windows.Graphics.Capture (Windows 10
//!   version 1903 and newer, cpp/video.cpp), which also sees games and
//!   windows drawn by the graphics card. Windows may draw a yellow line
//!   around what's shown, which is welcome: it says so.
//! - Where that isn't there, the older way (GDI) reads them, more slowly.
//! - Cameras come through Media Foundation.

use crate::video::{Thing, Things, VideoSystem};
use lantern_link::link_api::clean_name;
use lantern_link::video::What;
use lantern_video::live::{Eye, Look, OpenEye, Taken, Trouble};
use lantern_video::pixels::Format;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::Once;
use std::time::{Duration, Instant};

type H = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(crate) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
struct DisplayDevice {
    size: u32,
    name: [u16; 32],
    words: [u16; 128],
    state: u32,
    id: [u16; 128],
    key: [u16; 128],
}

#[repr(C)]
pub(crate) struct MonitorInfo {
    pub size: u32,
    pub monitor: Rect,
    pub work: Rect,
    flags: u32,
    device: [u16; 32],
}

#[repr(C)]
struct BitmapInfo {
    size: u32,
    w: i32,
    h: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    rest: [u32; 6],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct CursorInfo {
    size: u32,
    flags: u32,
    cursor: H,
    at: Point,
}

#[repr(C)]
struct IconInfo {
    icon: i32,
    x: u32,
    y: u32,
    mask: H,
    color: H,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumDisplayMonitors(
        dc: H,
        clip: *const Rect,
        f: unsafe extern "system" fn(H, H, *mut Rect, isize) -> i32,
        l: isize,
    ) -> i32;
    fn EnumDisplayDevicesW(name: *const u16, n: u32, d: *mut DisplayDevice, flags: u32) -> i32;
    fn GetMonitorInfoW(m: H, i: *mut MonitorInfo) -> i32;
    fn EnumWindows(f: unsafe extern "system" fn(H, isize) -> i32, l: isize) -> i32;
    fn IsWindowVisible(h: H) -> i32;
    fn IsWindow(h: H) -> i32;
    fn IsIconic(h: H) -> i32;
    fn GetWindow(h: H, cmd: u32) -> H;
    fn GetWindowLongPtrW(h: H, i: i32) -> isize;
    fn GetWindowTextW(h: H, s: *mut u16, n: i32) -> i32;
    fn GetWindowThreadProcessId(h: H, pid: *mut u32) -> u32;
    fn GetWindowRect(h: H, r: *mut Rect) -> i32;
    fn GetDC(h: H) -> H;
    fn GetWindowDC(h: H) -> H;
    fn ReleaseDC(h: H, dc: H) -> i32;
    fn PrintWindow(h: H, dc: H, flags: u32) -> i32;
    fn GetCursorInfo(i: *mut CursorInfo) -> i32;
    fn GetIconInfo(c: H, i: *mut IconInfo) -> i32;
    fn DrawIconEx(
        dc: H,
        x: i32,
        y: i32,
        icon: H,
        w: i32,
        h: i32,
        step: u32,
        brush: H,
        flags: u32,
    ) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: H) -> H;
    fn CreateDIBSection(
        dc: H,
        i: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        sec: H,
        off: u32,
    ) -> H;
    fn SelectObject(dc: H, o: H) -> H;
    fn DeleteObject(o: H) -> i32;
    fn DeleteDC(dc: H) -> i32;
    fn BitBlt(d: H, x: i32, y: i32, w: i32, h: i32, s: H, sx: i32, sy: i32, rop: u32) -> i32;
    fn GdiFlush() -> i32;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(h: H, a: u32, v: *mut c_void, n: u32) -> i32;
}

unsafe extern "C" {
    fn ll_win_setup();
    fn ll_win_thread_start();
    fn ll_wgc_new(window: H, monitor: H) -> H;
    fn ll_wgc_take(h: H, out: *mut u8, room: usize, w: *mut u32, hh: *mut u32) -> i32;
    fn ll_wgc_free(h: H);
    fn ll_cam_list(each: extern "C" fn(H, *const u16, *const u16), ctx: H) -> i32;
    fn ll_cam_open(id: *const u16, why: *mut i32) -> H;
    fn ll_cam_take(h: H, out: *mut u8, room: usize, w: *mut u32, hh: *mut u32) -> i32;
    fn ll_cam_free(h: H);
}

/// Ready this thread for the COM parts in cpp/video.cpp.
pub(crate) fn ready() {
    static ONCE: Once = Once::new();
    // SAFETY: once, before anything else there; then per thread, as often
    // as wanted.
    unsafe {
        ONCE.call_once(|| ll_win_setup());
        ll_win_thread_start();
    }
}

fn text(w: &[u16]) -> String {
    let n = w.iter().position(|c| *c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..n])
}

/// The screens now: handle, details.
fn monitors() -> Vec<(usize, MonitorInfo)> {
    unsafe extern "system" fn each(m: H, _: H, _: *mut Rect, l: isize) -> i32 {
        // SAFETY: `l` is the list below, alive for the whole call.
        unsafe {
            let mut i: MonitorInfo = std::mem::zeroed();
            i.size = std::mem::size_of::<MonitorInfo>() as u32;
            if GetMonitorInfoW(m, &mut i) != 0 {
                (*(l as *mut Vec<(usize, MonitorInfo)>)).push((m as usize, i));
            }
        }
        1
    }
    let mut v: Vec<(usize, MonitorInfo)> = Vec::new();
    // SAFETY: the list outlives the call.
    unsafe { EnumDisplayMonitors(null_mut(), null(), each, &mut v as *mut _ as isize) };
    v
}

fn screens() -> Vec<Thing> {
    let all = monitors();
    let at = |i: &MonitorInfo| {
        let m = &i.monitor;
        [m.left, m.top, m.right - m.left, m.bottom - m.top]
    };
    let list: Vec<_> = all.iter().map(|(_, i)| (at(i), i.flags & 1 != 0)).collect();
    let names = lantern_video::live::screen_names(&list);
    // With the monitor's own id: Windows may give its name to another one
    // before Start is pressed.
    let ids: Vec<_> = (all.iter())
        .map(|(_, i)| (text(&i.device), monitor_id(i)))
        .collect();
    // Changed while it was read: the list comes again in a moment.
    let mut sorted = ids.clone();
    sorted.sort();
    if sorted != layout(&now()) {
        return Vec::new();
    }
    (ids.iter().zip(names))
        .map(|((name, id), label)| Thing {
            id: format!("m:{name}|{id}"),
            label,
        })
        .collect()
}

fn pid_of(h: H) -> u32 {
    let mut pid = 0;
    // SAFETY: plain question; 0 for a window that's gone.
    unsafe { GetWindowThreadProcessId(h, &mut pid) };
    pid
}

/// The windows a person would call open: on this desktop, with a title, not
/// a small tool window, not Lantern Link's own.
fn windows() -> Vec<Thing> {
    unsafe extern "system" fn each(h: H, l: isize) -> i32 {
        // SAFETY: plain questions about a window; `l` is the list below.
        unsafe {
            const OWNER: u32 = 4;
            const EXSTYLE: i32 = -20;
            const TOOL: isize = 0x80;
            const APP: isize = 0x40000;
            const CLOAKED: u32 = 14;
            let ex = GetWindowLongPtrW(h, EXSTYLE);
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(h, CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
            let pid = pid_of(h);
            if IsWindowVisible(h) == 0
                // A minimized window has no picture to show.
                || IsIconic(h) != 0
                || cloaked != 0
                || (ex & APP == 0 && (ex & TOOL != 0 || !GetWindow(h, OWNER).is_null()))
                || pid == std::process::id()
            {
                return 1;
            }
            let mut t = [0u16; 256];
            GetWindowTextW(h, t.as_mut_ptr(), 256);
            let label = clean_name(&text(&t));
            // Windows' own desktop.
            if label.is_empty() || label == "Program Manager" {
                return 1;
            }
            (*(l as *mut Vec<Thing>)).push(Thing {
                id: format!("w:{:x}:{pid:x}", h as usize),
                label,
            });
        }
        1
    }
    let mut v: Vec<Thing> = Vec::new();
    // SAFETY: the list outlives the call.
    unsafe { EnumWindows(each, &mut v as *mut _ as isize) };
    v
}

/// A text of Windows' own, ended by a zero.
///
/// # Safety
/// `p` is null or such a text.
unsafe fn from_wide(p: *const u16) -> Vec<u16> {
    if p.is_null() {
        return Vec::new();
    }
    // SAFETY: the caller's promise.
    unsafe {
        let n = (0..).take_while(|i| *p.add(*i) != 0).count();
        std::slice::from_raw_parts(p, n).to_vec()
    }
}

fn cameras() -> Vec<Thing> {
    extern "C" fn each(ctx: H, id: *const u16, name: *const u16) {
        // SAFETY: the list below, and two texts from Windows.
        let (v, id, name) = unsafe {
            (
                &mut *(ctx as *mut Vec<Thing>),
                from_wide(id),
                from_wide(name),
            )
        };
        let label = clean_name(&String::from_utf16_lossy(&name));
        v.push(Thing {
            id: format!("c:{}", String::from_utf16_lossy(&id)),
            label: if label.is_empty() {
                "Camera".into()
            } else {
                label
            },
        });
    }
    ready();
    let mut v: Vec<Thing> = Vec::new();
    // SAFETY: the list outlives the call.
    unsafe { ll_cam_list(each, &mut v as *mut _ as H) };
    v
}

/// What's being read.
#[derive(Clone)]
enum Target {
    /// A screen, by Windows' name for it and the monitor's own id.
    Screen(String, String),
    Window {
        h: usize,
        pid: u32,
    },
}

impl Target {
    fn from_id(id: &str) -> Option<Target> {
        if let Some(screen) = id.strip_prefix("m:") {
            let (name, id) = screen.split_once('|')?;
            return Some(Target::Screen(name.into(), id.into()));
        }
        let (h, pid) = id.strip_prefix("w:")?.split_once(':')?;
        Some(Target::Window {
            h: usize::from_str_radix(h, 16).ok()?,
            pid: u32::from_str_radix(pid, 16).ok()?,
        })
    }

    /// Where a window is on the desktop now, or `None` when it has gone.
    /// Windows can give a closed window's number to a new one, so the program
    /// it belongs to is checked every time.
    fn window(&self) -> Option<Rect> {
        let Target::Window { h, pid } = self else {
            return None;
        };
        let mut r = Rect::default();
        // SAFETY: plain questions; a closed window answers no.
        let ok = unsafe {
            IsWindow(*h as H) != 0 && pid_of(*h as H) == *pid && GetWindowRect(*h as H, &mut r) != 0
        };
        ok.then_some(r)
    }
}

/// Whether two ids are the same monitor's. One without an id of its own has
/// its place there, which changes with its size.
fn same_monitor(a: &str, b: &str) -> bool {
    a == b || (a.starts_with(PLACE) && b.starts_with(PLACE))
}
const PLACE: &str = "at ";

/// Which monitor a screen is, whatever Windows calls it now.
fn monitor_id(i: &MonitorInfo) -> String {
    let mut d = DisplayDevice {
        size: size_of::<DisplayDevice>() as u32,
        name: [0; 32],
        words: [0; 128],
        state: 0,
        id: [0; 128],
        key: [0; 128],
    };
    let mut found = String::new();
    for n in 0..16 {
        // SAFETY: a name ended by a zero, and room for the answer.
        // 1: the monitor's own path, which stays the same.
        if unsafe { EnumDisplayDevicesW(i.device.as_ptr(), n, &mut d, 1) } == 0 {
            break;
        }
        // 1: this one is in use, not one that was there before.
        if d.state & 1 != 0 || found.is_empty() {
            found = text(&d.id);
        }
        if d.state & 1 != 0 {
            break;
        }
    }
    if found.is_empty() {
        // Without one, its place has to do.
        return format!("{PLACE}{:?}", i.monitor);
    }
    found
}

/// A screen as it is now: Windows' name for it and which monitor it is, then
/// Windows' number for it and its place.
type Now = ((String, String), H, Rect);

/// The screens there are, all looked up at once.
fn now() -> Vec<Now> {
    let mut all: Vec<Now> = (monitors().iter())
        .map(|(m, i)| ((text(&i.device), monitor_id(i)), *m as H, i.monitor))
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

/// Their names and monitors alone.
fn layout(now: &[Now]) -> Vec<(String, String)> {
    now.iter().map(|n| n.0.clone()).collect()
}

/// Whether a screen picked under one layout may still be read under
/// another. With several screens Windows may give them other names when one
/// comes or goes, so then nothing is guessed. Another size, as games ask
/// for, changes nothing here.
fn same_screen(before: &[(String, String)], now: &[(String, String)]) -> bool {
    // Two without an id can't be told apart by their place.
    let one = before.iter().filter(|s| s.1.starts_with(PLACE)).count() < 2;
    before == now
        || (one && before.len() == now.len())
            && (before.iter().zip(now)).all(|(a, b)| a.0 == b.0 && same_monitor(&a.1, &b.1))
}

/// The same for one screen, picked as `(name, id)`: with an id of its own it
/// alone has to be the same, whatever others do.
fn still(name: &str, id: &str, before: &[(String, String)], now: &[(String, String)]) -> bool {
    if id.starts_with(PLACE) {
        return same_screen(before, now);
    }
    let mut mine = now.iter().filter(|s| s.1 == id);
    mine.next().is_some_and(|s| s.0 == name) && mine.next().is_none()
}

/// Is `t` still there? Asked a few times a second, not for every picture.
struct Watch {
    t: Target,
    at: Instant,
    /// The screens when it was picked, and whether they changed since.
    layout: Vec<(String, String)>,
    changed: bool,
    /// Since when it isn't there.
    missing: Option<Instant>,
    /// Windows' number for the screen, when it was last looked up.
    monitor: H,
}

impl Watch {
    /// What was picked from the list, if it's still there. A screen without an
    /// id of its own has to be in the same place, too.
    fn new(t: Target) -> Option<Watch> {
        let now = now();
        let there = match &t {
            Target::Screen(name, id) => now.iter().any(|n| n.0.0 == *name && n.0.1 == *id),
            _ => t.window().is_some(),
        };
        there.then(|| Watch {
            t,
            at: Instant::now(),
            layout: layout(&now),
            changed: false,
            missing: None,
            monitor: null_mut(),
        })
    }

    /// Where it is now, unless the screens were changed around.
    fn place(&mut self) -> Option<Rect> {
        let Target::Screen(name, id) = &self.t else {
            return self.t.window();
        };
        let now = now();
        self.changed = !still(name, id, &self.layout, &layout(&now));
        if self.changed {
            return None;
        }
        let (_, monitor, place) = now.into_iter().find(|n| n.0.0 == *name)?;
        (self.monitor, self.missing) = (monitor, None);
        Some(place)
    }

    /// It has no place right now. Screens may look changed for a moment (a
    /// game starts, one wakes up): nothing is shown then, and only after a
    /// while it's over.
    fn away(&mut self) -> Look {
        let since = *self.missing.get_or_insert_with(Instant::now);
        if matches!(self.t, Target::Screen(..)) && since.elapsed() < AWAY {
            std::thread::sleep(Duration::from_millis(50));
            return Look::Same;
        }
        Look::Gone
    }

    fn why(&self) -> Option<String> {
        self.changed.then(|| {
            "Your screens were changed around, so the video stopped. Press Show a screen to go on."
                .into()
        })
    }

    fn due(&self) -> bool {
        self.at.elapsed() >= Duration::from_millis(250)
    }

    /// Still there, or perhaps soon again.
    fn stays(&mut self) -> bool {
        self.place().is_some() || matches!(self.away(), Look::Same)
    }
}

/// Windows.Graphics.Capture.
struct Modern {
    /// Null while nobody watches: then Windows isn't reading anything.
    h: H,
    /// The screen it reads: Windows makes a new one when screens change.
    monitor: H,
    watch: Watch,
    /// Since when it can't be opened again.
    failing: Option<Instant>,
    /// Opened, and not looked at yet whether it's what was picked.
    unchecked: bool,
    /// Since when it's open.
    opened: Instant,
    /// A picture that isn't known yet to be of what was picked. The one the
    /// video keeps showing is only replaced once it is.
    spare: Taken,
}

/// How long opening something again may keep failing before it's given up:
/// Windows needs a moment while screens change, or for a camera.
const PATIENCE: Duration = Duration::from_secs(6);
/// How long the screens may look changed around.
const AWAY: Duration = Duration::from_secs(10);

// SAFETY: made, used and freed on the video's own thread; the box is only
// handed from its opener to its loop there.
unsafe impl Send for Modern {}

impl Drop for Modern {
    fn drop(&mut self) {
        self.close();
    }
}

impl Modern {
    fn close(&mut self) {
        let h = std::mem::replace(&mut self.h, null_mut());
        if !h.is_null() {
            // SAFETY: a live handle, freed once.
            unsafe { ll_wgc_free(h) }
        }
    }

    /// Is what it reads still what was picked?
    fn right(&mut self) -> bool {
        self.watch.place().is_some() && self.watch.monitor == self.monitor
    }

    /// Not there: how long opening it failed is counted anew after that.
    fn gone_for_now(&mut self) -> Look {
        self.failing = None;
        self.watch.away()
    }

    /// It isn't: read the right one next time, if that's there.
    fn lost(&mut self) -> Look {
        self.close();
        match self.watch.place() {
            Some(_) => Look::Same,
            None => self.gone_for_now(),
        }
    }

    /// Start reading what was just found there.
    fn begin(watch: &Watch) -> H {
        let (window, monitor) = match &watch.t {
            Target::Window { h, .. } => (*h as H, null_mut()),
            Target::Screen(..) if watch.monitor.is_null() => return null_mut(),
            Target::Screen(..) => (null_mut(), watch.monitor),
        };
        // SAFETY: a window or a screen of Windows' own; a bad one is refused.
        unsafe { ll_wgc_new(window, monitor) }
    }

    fn open(mut watch: Watch) -> Result<Modern, Watch> {
        if watch.place().is_none() {
            return Err(watch);
        }
        let h = Modern::begin(&watch);
        if h.is_null() {
            return Err(watch);
        }
        Ok(Modern {
            h,
            monitor: watch.monitor,
            failing: None,
            unchecked: true,
            opened: Instant::now(),
            spare: Taken::default(),
            watch,
        })
    }
}

/// Take a picture with one of the `ll_*_take` functions, giving it the room
/// it asks for.
fn take(out: &mut Taken, f: &dyn Fn(*mut u8, usize, &mut u32, &mut u32) -> i32) -> i32 {
    let (mut w, mut h) = (0, 0);
    let mut got = f(out.data.as_mut_ptr(), out.data.len(), &mut w, &mut h);
    if got == 2 {
        out.data.resize(w as usize * h as usize * 4, 0);
        got = f(out.data.as_mut_ptr(), out.data.len(), &mut w, &mut h);
    }
    if got == 1 {
        out.data.truncate(w as usize * h as usize * 4);
        (out.w, out.h, out.stride) = (w as usize, h as usize, w as usize * 4);
        (out.format, out.at_us) = (Some(Format::Bgrx), 0);
    }
    got
}

fn minimized(t: &Target) -> bool {
    // SAFETY: plain question.
    matches!(t, Target::Window { h, .. } if unsafe { IsIconic(*h as H) } != 0)
}

impl Eye for Modern {
    fn hidden(&self) -> bool {
        minimized(&self.watch.t)
    }

    fn rest(&mut self, wait: Duration) -> bool {
        self.close();
        (self.failing, self.spare) = (None, Taken::default());
        std::thread::sleep(wait);
        self.watch.stays()
    }

    fn look(&mut self, out: &mut Taken, wait: Duration) -> Look {
        let until = Instant::now() + wait;
        if self.h.is_null() {
            // Not a screen that got its name meanwhile.
            if self.watch.place().is_none() {
                return self.gone_for_now();
            }
            // Starts with a whole picture, also of something that's still.
            self.h = Modern::begin(&self.watch);
            if self.h.is_null() {
                // A minimized window may have no picture until it's back.
                if minimized(&self.watch.t) {
                    self.failing = None;
                }
                let since = *self.failing.get_or_insert_with(Instant::now);
                if since.elapsed() > PATIENCE {
                    return Look::Gone;
                }
                std::thread::sleep(wait.max(Duration::from_millis(100)));
                return Look::Same;
            }
            // Checked before its first picture counts.
            self.monitor = self.watch.monitor;
            (self.unchecked, self.opened) = (true, Instant::now());
        }
        loop {
            // Before each picture that's taken: is it still what was picked?
            if self.watch.due() || std::mem::take(&mut self.unchecked) {
                self.watch.at = Instant::now();
                if !self.right() {
                    return self.lost();
                }
            }
            // SAFETY: a live handle, and room for what's asked.
            match take(&mut self.spare, &|p, n, w, h| unsafe {
                ll_wgc_take(self.h, p, n, w, h)
            }) {
                1 => {
                    // Another screen may have got its name just now: then
                    // this picture is dropped.
                    if matches!(self.watch.t, Target::Screen(..)) && !self.right() {
                        return self.lost();
                    }
                    std::mem::swap(out, &mut self.spare);
                    self.failing = None;
                    return Look::New;
                }
                // It ended, as when the graphics card's driver starts anew:
                // opened again, unless that keeps failing.
                -1 => {
                    self.close();
                    if self.opened.elapsed() > PATIENCE {
                        // It worked for a good while.
                        self.failing = None;
                    }
                    let since = *self.failing.get_or_insert_with(Instant::now);
                    if since.elapsed() > PATIENCE {
                        return Look::Gone;
                    }
                    std::thread::sleep(wait.max(Duration::from_millis(100)));
                    return Look::Same;
                }
                _ => {}
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Look::Same;
            }
            std::thread::sleep(left.min(Duration::from_millis(2)));
        }
    }

    fn why(&self) -> Option<String> {
        self.watch.why()
    }
}

/// The older way, for every Windows: ask for a copy each time.
struct Older {
    watch: Watch,
    dc: H,
    bitmap: H,
    before: H,
    bits: *mut u8,
    size: (i32, i32),
}

// SAFETY: as Modern's; GDI's own pictures may be used from any one thread.
unsafe impl Send for Older {}

impl Drop for Older {
    fn drop(&mut self) {
        self.clear();
        // SAFETY: our own memory picture.
        unsafe { DeleteDC(self.dc) };
    }
}

impl Older {
    fn open(watch: Watch) -> Option<Older> {
        // SAFETY: a memory picture of our own, freed in Drop.
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        (!dc.is_null()).then(|| Older {
            watch,
            dc,
            bitmap: null_mut(),
            before: null_mut(),
            bits: null_mut(),
            size: (0, 0),
        })
    }

    fn clear(&mut self) {
        if !self.bitmap.is_null() {
            // SAFETY: our own bitmap, taken out of our own picture first.
            unsafe {
                SelectObject(self.dc, self.before);
                DeleteObject(self.bitmap);
            }
            self.bitmap = null_mut();
        }
    }

    /// Room for a picture of this size.
    fn room(&mut self, w: i32, h: i32) -> bool {
        if !self.bitmap.is_null() && self.size == (w, h) {
            return true;
        }
        self.clear();
        // SAFETY: a plain struct; all zeros is its empty value.
        let mut i: BitmapInfo = unsafe { std::mem::zeroed() };
        // Below zero: the top row comes first.
        (i.size, i.w, i.h, i.planes, i.bits) = (40, w, -h, 1, 32);
        let mut bits = null_mut();
        // SAFETY: a bitmap of our own; Windows gives its memory in `bits`.
        unsafe {
            self.bitmap = CreateDIBSection(self.dc, &i, 0, &mut bits, null_mut(), 0);
            if self.bitmap.is_null() || bits.is_null() {
                self.bitmap = null_mut();
                return false;
            }
            self.before = SelectObject(self.dc, self.bitmap);
        }
        (self.bits, self.size) = (bits.cast(), (w, h));
        true
    }

    /// Draw the mouse pointer in, as it looks on the screen.
    fn pointer(&self, r: Rect) {
        // SAFETY: plain questions; the two bitmaps handed to us are freed.
        unsafe {
            let mut c: CursorInfo = std::mem::zeroed();
            c.size = std::mem::size_of::<CursorInfo>() as u32;
            if GetCursorInfo(&mut c) == 0 || c.flags & 1 == 0 || c.cursor.is_null() {
                return;
            }
            if c.at.x < r.left || c.at.x >= r.right || c.at.y < r.top || c.at.y >= r.bottom {
                return;
            }
            let mut i: IconInfo = std::mem::zeroed();
            if GetIconInfo(c.cursor, &mut i) == 0 {
                return;
            }
            DrawIconEx(
                self.dc,
                c.at.x - r.left - i.x as i32,
                c.at.y - r.top - i.y as i32,
                c.cursor,
                0,
                0,
                0,
                null_mut(),
                3,
            );
            DeleteObject(i.mask);
            DeleteObject(i.color);
        }
    }
}

impl Eye for Older {
    fn hidden(&self) -> bool {
        minimized(&self.watch.t)
    }

    fn rest(&mut self, wait: Duration) -> bool {
        std::thread::sleep(wait);
        self.watch.stays()
    }

    fn look(&mut self, out: &mut Taken, wait: Duration) -> Look {
        std::thread::sleep(wait);
        let Some(r) = self.watch.place() else {
            return self.watch.away();
        };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if let Target::Window { h, .. } = &self.watch.t {
            // A minimized window has no picture: the last one stays.
            // SAFETY: plain question.
            if unsafe { IsIconic(*h as H) } != 0 {
                return Look::Same;
            }
        }
        if w <= 0 || h <= 0 || w > 16384 || h > 16384 || !self.room(w, h) {
            return Look::Same;
        }
        // SAFETY: our own picture, big enough; every DC is given back.
        let ok = unsafe {
            match &self.watch.t {
                Target::Screen(..) => {
                    let s = GetDC(null_mut());
                    // With layered windows (menus, see-through ones) too.
                    let ok = BitBlt(self.dc, 0, 0, w, h, s, r.left, r.top, 0x40CC_0020);
                    ReleaseDC(null_mut(), s);
                    ok != 0
                }
                Target::Window { h: win, .. } => {
                    let win = *win as H;
                    // 2: also what the graphics card draws.
                    let mut ok = PrintWindow(win, self.dc, 2) != 0;
                    if !ok {
                        let s = GetWindowDC(win);
                        ok = BitBlt(self.dc, 0, 0, w, h, s, 0, 0, 0x00CC_0020) != 0;
                        ReleaseDC(win, s);
                    }
                    ok
                }
            }
        };
        if minimized(&self.watch.t) {
            // Just now, so this may be blank: the last one stays.
            return Look::Same;
        }
        // Still the same screen in the same place? Else what was just read
        // may be another one's, and is dropped.
        match self.watch.place() {
            None => return self.watch.away(),
            Some(now) if matches!(self.watch.t, Target::Screen(..)) && now != r => {
                return Look::Same;
            }
            Some(_) => {}
        }
        if !ok {
            return Look::Same;
        }
        self.pointer(r);
        let size = w as usize * h as usize * 4;
        // SAFETY: GDI is done writing after GdiFlush; the bitmap holds
        // `size` bytes.
        let now = unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.bits, size)
        };
        let shape = (w as usize, h as usize, w as usize * 4);
        if (out.w, out.h, out.stride) == shape && out.data == now {
            return Look::Same;
        }
        out.data.clear();
        out.data.extend_from_slice(now);
        (out.w, out.h, out.stride) = shape;
        (out.format, out.at_us) = (Some(Format::Bgrx), 0);
        Look::New
    }

    fn why(&self) -> Option<String> {
        self.watch.why()
    }
}

/// The camera, and its id to open it again: null while nobody watches, so
/// its light is off.
struct Camera {
    h: H,
    id: Vec<u16>,
    failing: Option<Instant>,
    /// Why it didn't open, as `ll_cam_open` says it.
    why: i32,
}

fn camera_trouble(why: i32) -> String {
    match why {
        1 => "Windows doesn't let apps use the camera right now. Turn it on in Windows' Settings, Privacy, Camera (also for desktop apps), then try again.",
        2 => "Another app is using that camera. Close it there, then try again.",
        _ => "That camera didn't start. Unplug it, plug it back in and try again.",
    }
    .into()
}

// SAFETY: as Modern's.
unsafe impl Send for Camera {}

impl Drop for Camera {
    fn drop(&mut self) {
        self.close();
    }
}

impl Camera {
    fn close(&mut self) {
        let h = std::mem::replace(&mut self.h, null_mut());
        if !h.is_null() {
            // SAFETY: a live handle, freed once.
            unsafe { ll_cam_free(h) }
        }
    }
}

impl Eye for Camera {
    fn rest(&mut self, wait: Duration) -> bool {
        self.close();
        std::thread::sleep(wait);
        true
    }

    fn look(&mut self, out: &mut Taken, _: Duration) -> Look {
        if self.h.is_null() {
            // SAFETY: a text ended by a zero.
            self.h = unsafe { ll_cam_open(self.id.as_ptr(), &mut self.why) };
            if self.h.is_null() {
                let since = *self.failing.get_or_insert_with(Instant::now);
                if since.elapsed() > PATIENCE {
                    return Look::Gone;
                }
                std::thread::sleep(Duration::from_millis(300));
                return Look::Same;
            }
            (self.failing, self.why) = (None, 0);
        }
        // SAFETY: a live handle, and room for what's asked.
        match take(out, &|p, n, w, h| unsafe {
            ll_cam_take(self.h, p, n, w, h)
        }) {
            1 => Look::New,
            -1 => Look::Gone,
            _ => Look::Same,
        }
    }

    fn why(&self) -> Option<String> {
        (self.h.is_null() && self.why != 0).then(|| camera_trouble(self.why))
    }
}

fn open_camera(id: &str) -> Result<Box<dyn Eye>, Trouble> {
    let id: Vec<u16> = id
        .strip_prefix("c:")
        .unwrap_or("")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut why = 0;
    // SAFETY: a text ended by a zero.
    let h = unsafe { ll_cam_open(id.as_ptr(), &mut why) };
    if !h.is_null() {
        return Ok(Box::new(Camera {
            h,
            id,
            failing: None,
            why: 0,
        }));
    }
    Err(Trouble::Why(camera_trouble(why)))
}

fn open(what: What, id: &str) -> OpenEye {
    let id = id.to_string();
    Box::new(move |_| {
        ready();
        if what == What::Camera {
            return open_camera(&id);
        }
        let gone = || Trouble::Why("That isn't there any more. Pick it again.".into());
        let watch = Target::from_id(&id).and_then(Watch::new).ok_or_else(gone)?;
        let watch = match Modern::open(watch) {
            Ok(m) => return Ok(Box::new(m) as Box<dyn Eye>),
            Err(watch) => watch,
        };
        Older::open(watch)
            .map(|o| Box::new(o) as Box<dyn Eye>)
            .ok_or_else(|| Trouble::Why("Windows didn't let Lantern Link read that.".into()))
    })
}

/// The real one for this PC.
pub fn system() -> VideoSystem {
    if std::env::var_os("LANTERN_LINK_PRETEND_VIDEO").is_some() {
        return crate::video::pretend();
    }
    VideoSystem {
        list: Box::new(|| Things {
            screens: screens(),
            windows: windows(),
            cameras: cameras(),
            ..Things::default()
        }),
        open: Box::new(open),
        // Windows lets only signed parts installed for the whole PC add a
        // camera, so apps like OBS capture the video's own window instead.
        open_out: None,
        card: Some(Box::new(crate::av1_win::WindowsCard)),
    }
}

/// A name for Windows' text calls.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::MSG as Msg;
    use std::sync::atomic::AtomicBool;

    type Proc = unsafe extern "system" fn(H, u32, usize, isize) -> isize;

    #[repr(C)]
    struct WndClass {
        style: u32,
        proc_: Proc,
        extra: [i32; 2],
        instance: H,
        icon: H,
        cursor: H,
        brush: H,
        menu: *const u16,
        name: *const u16,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(c: *const WndClass) -> u16;
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: H,
            menu: H,
            inst: H,
            p: H,
        ) -> H;
        fn DefWindowProcW(h: H, m: u32, w: usize, l: isize) -> isize;
        fn PeekMessageW(m: *mut Msg, h: H, a: u32, b: u32, remove: u32) -> i32;
        fn DispatchMessageW(m: *const Msg) -> isize;
        fn DestroyWindow(h: H) -> i32;
        fn UpdateWindow(h: H) -> i32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateSolidBrush(c: u32) -> H;
    }

    fn turn() {
        // SAFETY: this thread's own messages.
        unsafe {
            let mut m: Msg = std::mem::zeroed();
            while PeekMessageW(&mut m, null_mut(), 0, 0, 1) != 0 {
                DispatchMessageW(&m);
            }
        }
    }

    fn dot(t: &Taken, x: usize, y: usize) -> [u8; 3] {
        t.data[y * t.stride + x * 4..][..3].try_into().unwrap()
    }

    /// Wine (where these tests also run) can lock up when two threads touch
    /// windows for the very first time at once, so these take turns. The app
    /// does that on one thread.
    fn turn_taken() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Two plain windows of our own, the red one half under the green one:
    /// the red one's picture is red all over, the screen's isn't.
    #[test]
    fn a_window_and_a_screen_are_read() {
        let _one = turn_taken();
        // SAFETY: plain windows of our own on this thread.
        let make = |name: &str, color: u32, at: (i32, i32)| unsafe {
            let name = wide(name);
            RegisterClassW(&WndClass {
                style: 0,
                proc_: DefWindowProcW,
                extra: [0; 2],
                instance: null_mut(),
                icon: null_mut(),
                cursor: null_mut(),
                brush: CreateSolidBrush(color),
                menu: null(),
                name: name.as_ptr(),
            });
            let h = CreateWindowExW(
                8,
                name.as_ptr(),
                name.as_ptr(),
                0x9000_0000,
                at.0,
                at.1,
                200,
                150,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            assert!(!h.is_null());
            UpdateWindow(h);
            h
        };
        let red = make("lantern-red", 0x0000ff, (60, 60));
        let green = make("lantern-green", 0x00ff00, (160, 60));
        turn();
        std::thread::sleep(Duration::from_millis(200));
        turn();
        let list = screens();
        assert!(!list.is_empty() && list[0].id.starts_with("m:"));
        assert!(
            windows().iter().all(|w| !w.label.starts_with("lantern-")),
            "Lantern Link's own windows aren't offered"
        );
        let no = AtomicBool::new(false);
        ready();
        // The older way, which works everywhere (Wine has no other).
        let id = |h: H| format!("w:{:x}:{:x}", h as usize, std::process::id());
        let mut eye = Older::open(Watch::new(Target::from_id(&id(red)).unwrap()).unwrap()).unwrap();
        let mut t = Taken::default();
        assert_eq!(eye.look(&mut t, Duration::ZERO), Look::New);
        assert_eq!((t.w, t.h, t.stride), (200, 150, 800));
        assert_eq!(
            (dot(&t, 5, 5), dot(&t, 150, 75)),
            ([0, 0, 255], [0, 0, 255])
        );
        assert_eq!(eye.look(&mut t, Duration::ZERO), Look::Same);
        let mut eye =
            Older::open(Watch::new(Target::from_id(&list[0].id).unwrap()).unwrap()).unwrap();
        let mut s = Taken::default();
        assert_eq!(eye.look(&mut s, Duration::ZERO), Look::New);
        assert_eq!(
            (dot(&s, 70, 70), dot(&s, 200, 100)),
            ([0, 0, 255], [0, 255, 0])
        );
        // The same window's number, but another program's.
        let theirs = format!("w:{:x}:{:x}", red as usize, std::process::id() + 4);
        assert!(Watch::new(Target::from_id(&id(red)).unwrap()).is_some());
        assert!(Watch::new(Target::from_id(&theirs).unwrap()).is_none());
        assert!(open(What::Window, &theirs)(&no).is_err());
        // Through the front door, whichever way this Windows can.
        let mut eye = open(What::Window, &id(red))(&no).ok().unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let mut t = Taken::default();
        while eye.look(&mut t, Duration::from_millis(20)) != Look::New {
            turn();
            assert!(Instant::now() < until);
        }
        assert_eq!(dot(&t, 100, 75), [0, 0, 255]);
        // Closed: said once, not another window's picture.
        // SAFETY: our own windows.
        unsafe {
            DestroyWindow(red);
            DestroyWindow(green);
        }
        turn();
        while eye.look(&mut t, Duration::from_millis(20)) != Look::Gone {
            assert!(Instant::now() < until, "the end is noticed");
        }
        assert!(open(What::Window, &id(red))(&no).is_err());
        assert!(open(What::Window, "w:zz")(&no).is_err());
        assert!(open(What::Screen, r"m:\\.\NOSUCH")(&no).is_err());
        assert!(open(What::Screen, r"m:\\.\NOSUCH|an id")(&no).is_err());
    }

    #[test]
    fn cameras_are_listed_and_a_missing_one_is_explained() {
        let _one = turn_taken();
        let _ = cameras();
        ready();
        let Err(Trouble::Why(w)) = open_camera("c:nosuch") else {
            panic!("a camera that isn't there opened");
        };
        assert!(w.contains("camera"), "{w}");
    }

    #[test]
    fn a_changed_desktop_never_shows_another_screen() {
        let s = |n: &str, id: &str| (n.to_string(), id.to_string());
        let two = [s("1", "left"), s("2", "right")];
        assert!(same_screen(&two, &two.clone()));
        // One goes, and the other keeps or takes its name; they swap; one
        // comes.
        for now in [
            vec![s("1", "left")],
            vec![s("1", "right")],
            vec![s("1", "right"), s("2", "left")],
            vec![s("1", "left"), s("2", "right"), s("3", "tv")],
            vec![],
        ] {
            assert!(!same_screen(&two, &now), "{now:?}");
        }
        let one = [s("1", "left")];
        assert!(!same_screen(&one, &two));
        assert!(!same_screen(&one, &[s("2", "left")]));
        // One of two has no id and gets smaller; both, and it isn't known.
        let some = |a: &str, b: &str| [s("1", a), s("2", b)];
        assert!(same_screen(&some("left", "at 1"), &some("left", "at 2")));
        assert!(!same_screen(&some("at 1", "at 2"), &some("at 1", "at 3")));
        assert!(!same_screen(&some("left", "at 1"), &some("tv", "at 1")));
        // A picked one with an id stays, whatever others do, and is gone
        // with its name or id, or when two have it.
        let me = |now: &[(String, String)]| still("1", "left", &two, now);
        assert!(me(&two) && me(&one) && me(&[s("1", "left"), s("3", "tv")]));
        assert!(!me(&[s("2", "left"), s("1", "right")]) && !me(&[s("1", "right")]));
        assert!(!me(&[s("1", "left"), s("2", "left")]) && !me(&[]));
        assert!(!still(
            "1",
            "at 1",
            &[s("1", "at 1")],
            &[s("1", "at 1"), s("2", "tv")]
        ));
        // Another monitor under the same name; the same one, only smaller.
        assert!(!same_screen(&one, &[s("1", "tv")]));
        assert!(same_screen(
            &[s("1", "at 0,0,9,9")],
            &[s("1", "at 0,0,5,5")]
        ));
        // On this PC: every screen is told apart, the same way each time.
        let here = layout(&now());
        assert!(!here.is_empty() && here.iter().all(|(n, id)| !n.is_empty() && !id.is_empty()));
        assert_eq!(here, layout(&now()));
        // What was picked is shown only while that monitor has the name.
        let id = &screens()[0].id;
        let t = Target::from_id(id).unwrap();
        assert!(Watch::new(t.clone()).is_some());
        let Target::Screen(name, _) = &t else {
            panic!("{id}")
        };
        let other = Target::from_id(&format!("m:{name}|another monitor")).unwrap();
        assert!(Watch::new(other).is_none());
        // One without an id, too, has to be in the place it was picked in.
        let moved = Target::from_id(&format!("m:{name}|{PLACE}elsewhere")).unwrap();
        assert!(Watch::new(moved).is_none());
        assert!(Target::from_id(&format!("m:{name}")).is_none());
        // Changed around for a moment: nothing is shown, and it goes on. For
        // longer: it's over, and said why.
        let mut w = Watch::new(t).unwrap();
        let other = || Target::from_id("m:x|another monitor").unwrap();
        let right = std::mem::replace(&mut w.t, other());
        assert!(w.place().is_none() && w.why().is_some());
        assert!(matches!(w.away(), Look::Same));
        w.t = right;
        assert!(w.place().is_some() && w.why().is_none() && w.missing.is_none());
        w.t = other();
        assert!(w.place().is_none());
        w.missing = Some(Instant::now() - AWAY);
        assert!(matches!(w.away(), Look::Gone) && w.why().is_some());
        w.t = Target::Window { h: 1, pid: 1 };
        w.missing = None;
        assert!(w.place().is_none() && matches!(w.away(), Look::Gone));
    }
}
