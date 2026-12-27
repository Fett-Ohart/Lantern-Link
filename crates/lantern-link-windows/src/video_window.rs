// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! A paired PC's video in a window of its own, on a thread of its own so it
//! moves smoothly whatever the main window does. Only the picture is in it,
//! so apps like OBS can capture it as it is. Double-click, F or F11 fills
//! the screen, Escape goes back; a right-click has the same and Stop
//! watching. Closing it stops watching.

use crate::engine::{Watched, picture};
use crate::ui::{MSG as Msg, PAINTSTRUCT as Paint};
use crate::video_win::{MonitorInfo, Rect, ready, wide};
use lantern_video::live::Shot;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

type H = *mut c_void;
type Proc = unsafe extern "system" fn(H, u32, usize, isize) -> isize;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}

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

/// Where a window is, and whether it's maximized.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Placement {
    length: u32,
    flags: u32,
    show: u32,
    points: [Point; 2],
    normal: Rect,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetThreadExecutionState(s: u32) -> u32;
    fn GetModuleHandleW(n: *const u16) -> H;
    fn GetProcAddress(m: H, n: *const u8) -> *const c_void;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetWindowPlacement(h: H, p: *mut Placement) -> i32;
    fn SetWindowPlacement(h: H, p: *const Placement) -> i32;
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
    fn DestroyWindow(h: H) -> i32;
    fn ShowWindow(h: H, cmd: i32) -> i32;
    fn SetForegroundWindow(h: H) -> i32;
    fn PeekMessageW(m: *mut Msg, h: H, a: u32, b: u32, remove: u32) -> i32;
    fn TranslateMessage(m: *const Msg) -> i32;
    fn DispatchMessageW(m: *const Msg) -> isize;
    fn MsgWaitForMultipleObjects(n: u32, h: *const H, all: i32, ms: u32, mask: u32) -> u32;
    fn PostMessageW(h: H, m: u32, w: usize, l: isize) -> i32;
    fn SetWindowLongPtrW(h: H, i: i32, v: isize) -> isize;
    fn GetWindowLongPtrW(h: H, i: i32) -> isize;
    fn SetWindowPos(h: H, after: H, x: i32, y: i32, w: i32, hh: i32, flags: u32) -> i32;
    fn GetClientRect(h: H, r: *mut Rect) -> i32;
    fn AdjustWindowRect(r: *mut Rect, style: u32, menu: i32) -> i32;
    fn MonitorFromWindow(h: H, flags: u32) -> H;
    fn GetMonitorInfoW(m: H, i: *mut MonitorInfo) -> i32;
    fn BeginPaint(h: H, p: *mut Paint) -> H;
    fn EndPaint(h: H, p: *const Paint) -> i32;
    fn GetDC(h: H) -> H;
    fn ReleaseDC(h: H, dc: H) -> i32;
    fn FillRect(dc: H, r: *const Rect, brush: H) -> i32;
    fn DrawTextW(dc: H, t: *const u16, n: i32, r: *mut Rect, flags: u32) -> i32;
    fn LoadCursorW(inst: H, id: usize) -> H;
    fn SetCursor(c: H) -> H;
    fn CreatePopupMenu() -> H;
    fn AppendMenuW(m: H, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(m: H, flags: u32, x: i32, y: i32, r: i32, h: H, rc: *const Rect) -> i32;
    fn DestroyMenu(m: H) -> i32;
    fn GetCursorPos(p: *mut Point) -> i32;
    fn IsIconic(h: H) -> i32;
    fn SetTimer(h: H, id: usize, ms: u32, f: *const c_void) -> usize;
    fn KillTimer(h: H, id: usize) -> i32;
    fn SetWindowTextW(h: H, t: *const u16) -> i32;
}

#[link(name = "winmm")]
unsafe extern "system" {
    fn timeBeginPeriod(ms: u32) -> u32;
    fn timeEndPeriod(ms: u32) -> u32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetStockObject(i: i32) -> H;
    fn CreateFontW(
        h: i32,
        w: i32,
        esc: i32,
        ori: i32,
        weight: i32,
        italic: u32,
        under: u32,
        strike: u32,
        set: u32,
        out: u32,
        clip: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> H;
    fn SelectObject(dc: H, o: H) -> H;
    fn DeleteObject(o: H) -> i32;
    fn SetTextColor(dc: H, c: u32) -> u32;
    fn SetBkMode(dc: H, m: i32) -> i32;
    fn SetStretchBltMode(dc: H, m: i32) -> i32;
    fn StretchDIBits(
        dc: H,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        sx: i32,
        sy: i32,
        sw: i32,
        sh: i32,
        bits: *const u8,
        i: *const BitmapInfo,
        usage: u32,
        rop: u32,
    ) -> i32;
}

unsafe extern "C" {
    fn ll_show_new(h: H) -> H;
    fn ll_show_draw(s: H, pixels: *const u8, w: u32, h: u32) -> i32;
    fn ll_show_free(s: H);
}

const WM_TIMER: u32 = 0x113;
const WM_SIZE: u32 = 0x5;
const WM_PAINT: u32 = 0xF;
const WM_CLOSE: u32 = 0x10;
const WM_ERASEBKGND: u32 = 0x14;
const WM_SETCURSOR: u32 = 0x20;
const WM_KEYDOWN: u32 = 0x100;
const WM_LBUTTONDBLCLK: u32 = 0x203;
const WM_RBUTTONUP: u32 = 0x205;
const WM_MOUSEMOVE: u32 = 0x200;
const STYLE: u32 = 0x00CF_0000;
const FULL: u32 = 0x8000_0000;
const VISIBLE: u32 = 0x1000_0000;
const GWL_STYLE: i32 = -16;
const GWLP_USERDATA: i32 = -21;

/// What the window's messages need.
struct State {
    hwnd: H,
    watched: Watched,
    id: String,
    /// The number of the picture shown.
    n: u64,
    /// The window has the picture's shape.
    shaped: bool,
    /// The mouse was hidden.
    hidden: bool,
    screen: H,
    /// The picture shown now.
    shot: Option<Arc<Shot>>,
    /// Before filling the screen: where it was.
    before: Option<Placement>,
    /// Told that the other PC is out of touch, and what's drawn now.
    away: Arc<AtomicBool>,
    gone: bool,
    /// The other PC's name.
    name: String,
    /// The screen is kept from going dark.
    awake: bool,
    /// The person closed it.
    closed: bool,
    moved: std::time::Instant,
    at: Point,
    redraw: bool,
}

/// An open video window. Dropping it closes the window a moment later (not
/// waited for: a menu open in it would hold the main window up).
pub struct VideoWindow {
    stop: Arc<AtomicBool>,
    away: Arc<AtomicBool>,
}

impl VideoWindow {
    /// Show what comes from the PC `id`. When the person closes the window,
    /// `main` gets the message `told`, with `number` in it.
    pub fn open(
        watched: Watched,
        id: String,
        name: String,
        what: &str,
        main: usize,
        told: u32,
        number: usize,
    ) -> VideoWindow {
        let stop = Arc::new(AtomicBool::new(false));
        let away = Arc::new(AtomicBool::new(false));
        let title = format!("{name}: {what}");
        let (s, a) = (stop.clone(), away.clone());
        let started = std::thread::Builder::new()
            .name("lantern-link-video".into())
            .spawn(move || run(&s, a, watched, id, name, &title, main as H, told, number));
        if started.is_err() {
            // SAFETY: a message to our own window.
            unsafe { PostMessageW(main as H, told, number, 0) };
        }
        VideoWindow { stop, away }
    }

    /// The other PC is out of touch, or back.
    pub fn away(&self, on: bool) {
        self.away.store(on, SeqCst);
    }
}

impl Drop for VideoWindow {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
    }
}

#[allow(clippy::too_many_arguments)]
fn run(
    stop: &AtomicBool,
    away: Arc<AtomicBool>,
    watched: Watched,
    id: String,
    name: String,
    title: &str,
    main: H,
    told: u32,
    number: usize,
) {
    ready();
    let class = wide("LanternLinkVideo");
    let title = wide(title);
    // SAFETY: a window of our own, made, used and destroyed on this thread.
    // The state outlives it: its messages stop once it's destroyed.
    unsafe {
        RegisterClassW(&WndClass {
            style: 8, // double-clicks
            proc_: wnd_proc,
            extra: [0; 2],
            instance: null_mut(),
            icon: icon_of(main),
            cursor: null_mut(),
            brush: null_mut(),
            menu: null(),
            name: class.as_ptr(),
        });
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            STYLE,
            i32::MIN, // wherever Windows likes
            0,
            960,
            580,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        if hwnd.is_null() {
            PostMessageW(main, told, number, 0);
            return;
        }
        SetWindowTextW(hwnd, title.as_ptr());
        let mut st = Box::new(State {
            hwnd,
            watched,
            id,
            n: 0,
            shaped: false,
            hidden: false,
            screen: ll_show_new(hwnd),
            shot: None,
            before: None,
            away,
            gone: false,
            name,
            awake: false,
            closed: false,
            moved: std::time::Instant::now(),
            at: Point::default(),
            redraw: true,
        });
        let p: *mut State = &mut *st;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as isize);
        ShowWindow(hwnd, 5);
        SetForegroundWindow(hwnd);
        let mut said = false;
        // Else Windows rounds the short waits below up to 16 ms.
        timeBeginPeriod(1);
        while !stop.load(SeqCst) {
            // Pictures come up to 60 times a second; look a little more
            // often, so each goes up close to its time.
            MsgWaitForMultipleObjects(0, null(), 0, 3, 0x04FF);
            let mut m: Msg = std::mem::zeroed();
            while PeekMessageW(&mut m, null_mut(), 0, 0, 1) != 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            // Its messages use the state too, one after the other.
            let st = &mut *p;
            if st.closed && !said {
                // The main window ends the watching, then drops us.
                said = true;
                ShowWindow(hwnd, 0);
                PostMessageW(main, told, number, 0);
            }
            step(p);
        }
        timeEndPeriod(1);
        SetThreadExecutionState(0x8000_0000);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        ll_show_free((*p).screen);
        DestroyWindow(hwnd);
        drop(st);
    }
}

/// Put up the picture that's due, if there's a new one.
unsafe fn step(p: *mut State) {
    // SAFETY: the window's own state, on its thread.
    unsafe {
        let st = &mut *p;
        let gone = st.away.load(SeqCst);
        if gone != st.gone {
            st.gone = gone;
            st.redraw = true;
        }
        // Full screen, as for a film: the screen doesn't go dark meanwhile.
        let awake = st.before.is_some() && !gone && !st.closed && IsIconic(st.hwnd) == 0;
        if awake != st.awake {
            st.awake = awake;
            SetThreadExecutionState(0x8000_0000 | if awake { 0x3 } else { 0 });
        }
        if IsIconic(st.hwnd) != 0 || st.closed {
            return;
        }
        // The mouse hides over a full screen after a moment.
        let hide = st.before.is_some() && st.moved.elapsed().as_millis() > 2500;
        if hide != st.hidden {
            st.hidden = hide;
            if hide {
                SetCursor(null_mut());
            }
        }
        if let Some(s) = picture(&st.watched, &st.id, st.n) {
            st.n = s.n;
            if !st.shaped && st.before.is_none() {
                st.shaped = true;
                // Runs the window's messages, so not while `st` is in use.
                shape((*p).hwnd, s.w as i32, s.h as i32);
            }
            let st = &mut *p;
            draw(st, Some(&s));
            st.shot = Some(s);
            st.redraw = false;
        } else if st.redraw {
            st.redraw = false;
            draw(st, None);
        }
    }
}

/// The main window's own icon.
unsafe fn icon_of(main: H) -> H {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetClassLongPtrW(h: H, i: i32) -> usize;
    }
    // SAFETY: plain question about our own window.
    unsafe { GetClassLongPtrW(main, -14) as H }
}

/// The window takes the first picture's shape, as large as suits the screen.
unsafe fn shape(hwnd: H, w: i32, h: i32) {
    if w <= 0 || h <= 0 {
        return;
    }
    // SAFETY: our own window.
    unsafe {
        let mut i: MonitorInfo = std::mem::zeroed();
        i.size = std::mem::size_of::<MonitorInfo>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(hwnd, 2), &mut i) == 0 {
            return;
        }
        let (mw, mh) = (i.work.right - i.work.left, i.work.bottom - i.work.top);
        let k = (mw as f64 * 0.8 / w as f64)
            .min(mh as f64 * 0.8 / h as f64)
            .min(1.0);
        let mut r = Rect {
            right: ((w as f64 * k) as i32).max(240),
            bottom: ((h as f64 * k) as i32).max(135),
            ..Rect::default()
        };
        with_frame(&mut r, dpi(hwnd));
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            r.right - r.left,
            r.bottom - r.top,
            0x2 | 0x4 | 0x10,
        );
    }
}

/// Draw the newest picture (`new`) or the last one again.
unsafe fn draw(st: &State, new: Option<&Arc<Shot>>) {
    // SAFETY: our own window; the pixels outlive the call and there are
    // w * h * 4 of them.
    unsafe {
        let shot = new.or(st.shot.as_ref()).filter(|_| !st.gone);
        let Some(s) = shot else {
            return wait_text(st);
        };
        let (w, h) = (s.w as u32, s.h as u32);
        if !st.screen.is_null() {
            let px = if new.is_some() {
                s.pixels.as_ptr()
            } else {
                null()
            };
            if ll_show_draw(st.screen, px, w, h) != 0
                // The graphics card was reset: once more, with the pixels.
                || ll_show_draw(st.screen, s.pixels.as_ptr(), w, h) != 0
            {
                return;
            }
        }
        // Without the graphics card.
        let mut r = Rect::default();
        GetClientRect(st.hwnd, &mut r);
        let k = (r.right as f64 / s.w as f64).min(r.bottom as f64 / s.h as f64);
        let (tw, th) = ((s.w as f64 * k) as i32, (s.h as f64 * k) as i32);
        let (x, y) = ((r.right - tw) / 2, (r.bottom - th) / 2);
        let dc = GetDC(st.hwnd);
        let black = GetStockObject(4);
        for b in [
            Rect { bottom: y, ..r },
            Rect { top: y + th, ..r },
            Rect { right: x, ..r },
            Rect { left: x + tw, ..r },
        ] {
            if b.right > b.left && b.bottom > b.top {
                FillRect(dc, &b, black);
            }
        }
        let mut i: BitmapInfo = std::mem::zeroed();
        (i.size, i.w, i.h, i.planes, i.bits) = (40, s.w as i32, -(s.h as i32), 1, 32);
        SetStretchBltMode(dc, 3);
        StretchDIBits(
            dc,
            x,
            y,
            tw,
            th,
            0,
            0,
            s.w as i32,
            s.h as i32,
            s.pixels.as_ptr(),
            &i,
            0,
            0x00CC_0020,
        );
        ReleaseDC(st.hwnd, dc);
    }
}

/// Dots an inch on the window's screen (96 is 100%).
fn dpi(hwnd: H) -> u32 {
    // SAFETY: a function of Windows' own (Windows 10 1607 and newer), called
    // as Microsoft describes it.
    unsafe {
        let f = GetProcAddress(
            GetModuleHandleW(wide("user32.dll").as_ptr()),
            c"GetDpiForWindow".as_ptr().cast(),
        );
        if f.is_null() {
            return 96;
        }
        let f: unsafe extern "system" fn(H) -> u32 = std::mem::transmute(f);
        f(hwnd).clamp(96, 960)
    }
}

/// Make `r` the whole window around a picture that size.
unsafe fn with_frame(r: &mut Rect, dpi: u32) {
    // SAFETY: as in `dpi`.
    unsafe {
        let f = GetProcAddress(
            GetModuleHandleW(wide("user32.dll").as_ptr()),
            c"AdjustWindowRectExForDpi".as_ptr().cast(),
        );
        if f.is_null() {
            AdjustWindowRect(r, STYLE, 0);
        } else {
            type Adjust = unsafe extern "system" fn(*mut Rect, u32, i32, u32, u32) -> i32;
            let f: Adjust = std::mem::transmute(f);
            f(r, STYLE, 0, 0, dpi);
        }
    }
}

/// In place of a picture: why there's none.
unsafe fn wait_text(st: &State) {
    let hwnd = st.hwnd;
    // SAFETY: our own window; the font is let go again.
    unsafe {
        let mut r = Rect::default();
        GetClientRect(hwnd, &mut r);
        let dc = GetDC(hwnd);
        FillRect(dc, &r, GetStockObject(4));
        SetTextColor(dc, 0x00ff_f0ee);
        SetBkMode(dc, 1);
        let name = &st.name;
        let t = wide(&if st.gone {
            format!(
                "Lost touch with {name}. If only the network dropped out, the picture comes back by itself. If that PC slept or was turned off, someone has to show it again there."
            )
        } else {
            format!("Waiting for the picture from {name}...")
        });
        let face = wide("Segoe UI");
        let size = -(16 * dpi(hwnd) as i32 / 96);
        let font = CreateFontW(size, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
        let was = SelectObject(dc, font);
        // In the middle, on as many lines as it takes, a name's "&" as it is.
        const HOW: u32 = 0x1 | 0x10 | 0x800;
        let (w, h) = (r.right, r.bottom);
        r.right = (w - 40).max(40);
        DrawTextW(dc, t.as_ptr(), -1, &mut r, HOW | 0x400);
        let (tw, th) = (r.right, r.bottom);
        r = Rect {
            left: (w - tw) / 2,
            top: (h - th) / 2,
            right: (w + tw) / 2 + 1,
            bottom: (h + th) / 2 + 1,
        };
        DrawTextW(dc, t.as_ptr(), -1, &mut r, HOW);
        SelectObject(dc, was);
        DeleteObject(font);
        ReleaseDC(hwnd, dc);
    }
}

/// Fill the screen, or go back.
unsafe fn flip(st: &mut State) {
    // SAFETY: our own window.
    unsafe {
        match st.before.take() {
            Some(was) => {
                SetWindowLongPtrW(st.hwnd, GWL_STYLE, (STYLE | VISIBLE) as isize);
                SetWindowPlacement(st.hwnd, &was);
                SetWindowPos(st.hwnd, null_mut(), 0, 0, 0, 0, 0x1 | 0x2 | 0x4 | 0x20);
            }
            None => {
                let mut was = Placement {
                    length: std::mem::size_of::<Placement>() as u32,
                    ..Placement::default()
                };
                let mut i: MonitorInfo = std::mem::zeroed();
                i.size = std::mem::size_of::<MonitorInfo>() as u32;
                if GetWindowPlacement(st.hwnd, &mut was) == 0
                    || GetMonitorInfoW(MonitorFromWindow(st.hwnd, 2), &mut i) == 0
                {
                    return;
                }
                st.before = Some(was);
                SetWindowLongPtrW(st.hwnd, GWL_STYLE, (FULL | VISIBLE) as isize);
                let m = i.monitor;
                SetWindowPos(
                    st.hwnd,
                    null_mut(),
                    m.left,
                    m.top,
                    m.right - m.left,
                    m.bottom - m.top,
                    0x20,
                );
            }
        }
        st.redraw = true;
    }
}

unsafe extern "system" fn wnd_proc(hwnd: H, m: u32, w: usize, l: isize) -> isize {
    // SAFETY: the state lives in the window's user data from its making to
    // its end, on this one thread. It's taken anew after every call that can
    // run other messages meanwhile.
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
        if p.is_null() {
            return DefWindowProcW(hwnd, m, w, l);
        }
        match m {
            WM_PAINT => {
                let mut ps: Paint = std::mem::zeroed();
                BeginPaint(hwnd, &mut ps);
                EndPaint(hwnd, &ps);
                (*p).redraw = true;
                if !(*p).closed {
                    draw(&*p, None);
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_SIZE => {
                (*p).redraw = true;
                0
            }
            WM_KEYDOWN => {
                match w {
                    0x46 | 0x7A => flip(&mut *p),
                    0x1B if (*p).before.is_some() => flip(&mut *p),
                    _ => {}
                }
                0
            }
            WM_LBUTTONDBLCLK => {
                flip(&mut *p);
                0
            }
            WM_RBUTTONUP => {
                let menu = CreatePopupMenu();
                let full = if (*p).before.is_some() {
                    "Leave full screen"
                } else {
                    "Full screen"
                };
                AppendMenuW(menu, 0, 1, wide(full).as_ptr());
                AppendMenuW(menu, 0, 2, wide("Stop watching").as_ptr());
                let mut at = Point::default();
                GetCursorPos(&mut at);
                let got = TrackPopupMenu(menu, 0x100 | 0x80, at.x, at.y, 0, hwnd, null());
                DestroyMenu(menu);
                match got {
                    1 => flip(&mut *p),
                    2 => (*p).closed = true,
                    _ => {}
                }
                0
            }
            WM_MOUSEMOVE => {
                let mut at = Point::default();
                GetCursorPos(&mut at);
                let st = &mut *p;
                if (at.x, at.y) != (st.at.x, st.at.y) {
                    st.at = at;
                    st.moved = std::time::Instant::now();
                }
                0
            }
            WM_SETCURSOR if (l & 0xffff) == 1 => {
                SetCursor(if (*p).hidden {
                    null_mut()
                } else {
                    LoadCursorW(null_mut(), 32512)
                });
                1
            }
            WM_CLOSE => {
                (*p).closed = true;
                0
            }
            // While it's moved, resized or its menu is open, Windows runs a
            // loop of its own: a timer keeps the pictures coming.
            0x231 | 0x211 => {
                SetTimer(hwnd, 1, 10, null());
                0
            }
            0x232 | 0x212 => {
                KillTimer(hwnd, 1);
                0
            }
            WM_TIMER => {
                step(p);
                0
            }
            _ => DefWindowProcW(hwnd, m, w, l),
        }
    }
}
