// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The Windows window: the same pages and words as the Linux window
//! (app/qml/LanternLink), in the Midnight look, drawn with GDI+. Each
//! frame is laid out from the engine's snapshot; clicks run the same
//! engine commands the Linux window runs (docs/APP-WINDOW.md). Text boxes
//! are Windows' own, so typing, pasting and screen readers work as usual.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use crate::engine::{Engine, Options};
use crate::gdip::{self, Align, Canvas, Fonts, Picture, RectF, Weight};
use crate::icons::{self, Icon};
use crate::router::RouterLook;
use crate::settings::config_dir;
use crate::sound::SoundSystem;
use crate::video_window::VideoWindow;
use lantern_link::net::HOME_PORT;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ffi::c_void;
use std::net::SocketAddr;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[path = "files_part.rs"]
mod files_part;
use files_part::{WM_APP_PICKED, WM_DROPFILES};

type HWND = *mut c_void;
type H = *mut c_void;
type WNDPROC = unsafe extern "system" fn(HWND, u32, usize, isize) -> isize;

#[repr(C)]
struct WNDCLASSEXW {
    size: u32,
    style: u32,
    proc_: WNDPROC,
    cls_extra: i32,
    wnd_extra: i32,
    instance: H,
    icon: H,
    cursor: H,
    background: H,
    menu_name: *const u16,
    class_name: *const u16,
    icon_sm: H,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
pub(crate) struct MSG {
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: POINT,
    private: u32,
}

#[repr(C)]
pub(crate) struct PAINTSTRUCT {
    hdc: H,
    erase: i32,
    rc: RECT,
    restore: i32,
    inc_update: i32,
    reserved: [u8; 32],
}

#[repr(C)]
struct MINMAXINFO {
    reserved: POINT,
    max_size: POINT,
    max_position: POINT,
    min_track: POINT,
    max_track: POINT,
}

#[repr(C)]
struct TRACKMOUSEEVENT {
    size: u32,
    flags: u32,
    hwnd: HWND,
    hover_time: u32,
}

#[repr(C)]
#[derive(Default)]
struct MONITORINFO {
    size: u32,
    monitor: RECT,
    /// Without the taskbar.
    work: RECT,
    flags: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(c: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: H,
        inst: H,
        param: *mut c_void,
    ) -> HWND;
    fn DefWindowProcW(h: HWND, m: u32, w: usize, l: isize) -> isize;
    fn CallWindowProcW(p: WNDPROC, h: HWND, m: u32, w: usize, l: isize) -> isize;
    fn GetMessageW(m: *mut MSG, h: HWND, a: u32, b: u32) -> i32;
    fn TranslateMessage(m: *const MSG) -> i32;
    fn DispatchMessageW(m: *const MSG) -> isize;
    fn PostQuitMessage(code: i32);
    fn ShowWindow(h: HWND, cmd: i32) -> i32;
    fn IsWindowVisible(h: HWND) -> i32;
    fn IsIconic(h: HWND) -> i32;
    fn BeginPaint(h: HWND, p: *mut PAINTSTRUCT) -> H;
    fn EndPaint(h: HWND, p: *const PAINTSTRUCT) -> i32;
    fn GetClientRect(h: HWND, r: *mut RECT) -> i32;
    fn InvalidateRect(h: HWND, r: *const RECT, erase: i32) -> i32;
    fn SetTimer(h: HWND, id: usize, ms: u32, f: *const c_void) -> usize;
    fn LoadCursorW(inst: H, id: usize) -> H;
    fn SetCursor(c: H) -> H;
    fn GetWindowLongPtrW(h: HWND, i: i32) -> isize;
    fn SetWindowLongPtrW(h: HWND, i: i32, v: isize) -> isize;
    fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, w: i32, hh: i32, flags: u32) -> i32;
    fn SendMessageW(h: HWND, m: u32, w: usize, l: isize) -> isize;
    fn PostMessageW(h: HWND, m: u32, w: usize, l: isize) -> i32;
    fn GetWindowTextW(h: HWND, s: *mut u16, n: i32) -> i32;
    fn GetWindowTextLengthW(h: HWND) -> i32;
    fn SetWindowTextW(h: HWND, s: *const u16) -> i32;
    fn SetFocus(h: HWND) -> HWND;
    fn GetFocus() -> HWND;
    fn GetParent(h: HWND) -> HWND;
    fn GetDlgCtrlID(h: HWND) -> i32;
    fn CreatePopupMenu() -> H;
    fn AppendMenuW(m: H, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(m: H, flags: u32, x: i32, y: i32, r: i32, h: HWND, rc: *const RECT) -> i32;
    fn DestroyMenu(m: H) -> i32;
    fn ClientToScreen(h: HWND, p: *mut POINT) -> i32;
    fn OpenClipboard(h: HWND) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(fmt: u32, mem: H) -> H;
    fn GetClipboardData(fmt: u32) -> H;
    fn CloseClipboard() -> i32;
    fn FlashWindow(h: HWND, invert: i32) -> i32;
    fn FlashWindowEx(how: *const FLASHWINFO) -> i32;
    fn SetForegroundWindow(h: HWND) -> i32;
    fn GetForegroundWindow() -> HWND;
    fn FindWindowW(class: *const u16, name: *const u16) -> HWND;
    fn DestroyWindow(h: HWND) -> i32;
    fn GetDC(h: HWND) -> H;
    fn ReleaseDC(h: HWND, dc: H) -> i32;
    fn SendMessageTimeoutW(
        h: HWND,
        m: u32,
        w: usize,
        l: isize,
        f: u32,
        t: u32,
        r: *mut usize,
    ) -> isize;
    fn TrackMouseEvent(t: *mut TRACKMOUSEEVENT) -> i32;
    fn GetWindowRect(h: HWND, r: *mut RECT) -> i32;
    fn MonitorFromWindow(h: HWND, flags: u32) -> H;
    fn GetMonitorInfoW(m: H, i: *mut crate::video_win::MonitorInfo) -> i32;
    fn MessageBoxW(h: HWND, text: *const u16, cap: *const u16, t: u32) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: H) -> H;
    fn CreateCompatibleBitmap(dc: H, w: i32, h: i32) -> H;
    fn SelectObject(dc: H, o: H) -> H;
    fn BitBlt(d: H, x: i32, y: i32, w: i32, h: i32, s: H, sx: i32, sy: i32, rop: u32) -> i32;
    fn DeleteDC(dc: H) -> i32;
    fn DeleteObject(o: H) -> i32;
    fn CreateSolidBrush(c: u32) -> H;
    fn SetTextColor(dc: H, c: u32) -> u32;
    fn SetBkColor(dc: H, c: u32) -> u32;
    fn CreateFontW(
        h: i32,
        w: i32,
        esc: i32,
        or: i32,
        weight: i32,
        it: u32,
        ul: u32,
        so: u32,
        cs: u32,
        op: u32,
        cp: u32,
        q: u32,
        pf: u32,
        face: *const u16,
    ) -> H;
    fn AddFontMemResourceEx(data: *const c_void, len: u32, res: *mut c_void, n: *mut u32) -> H;
    fn GetDeviceCaps(dc: H, i: i32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(n: *const u16) -> H;
    fn CreateMutexW(a: *const c_void, own: i32, name: *const u16) -> H;
    fn CloseHandle(h: H) -> i32;
    fn GetLastError() -> u32;
    fn GlobalAlloc(f: u32, n: usize) -> H;
    fn GlobalLock(h: H) -> *mut c_void;
    fn GlobalUnlock(h: H) -> i32;
    fn GlobalSize(h: H) -> usize;
    fn GlobalFree(h: H) -> H;
    fn LoadLibraryW(n: *const u16) -> H;
    fn GetProcAddress(m: H, n: *const u8) -> *const c_void;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(h: HWND, a: u32, v: *const c_void, n: u32) -> i32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegSetKeyValueW(
        k: isize,
        sub: *const u16,
        name: *const u16,
        ty: u32,
        data: *const c_void,
        n: u32,
    ) -> i32;
    fn RegDeleteKeyValueW(k: isize, sub: *const u16, name: *const u16) -> i32;
    fn RegGetValueW(
        k: isize,
        sub: *const u16,
        name: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
}

const WM_DESTROY: u32 = 0x2;
const WM_SIZE: u32 = 0x5;
const WM_ACTIVATE: u32 = 0x6;
const WM_SETFOCUS: u32 = 0x7;
const WM_PAINT: u32 = 0xF;
const WM_CLOSE: u32 = 0x10;
const WM_ERASEBKGND: u32 = 0x14;
const WM_ENDSESSION: u32 = 0x16;
const WM_SETCURSOR: u32 = 0x20;
const WM_GETMINMAXINFO: u32 = 0x24;
const WM_SETFONT: u32 = 0x30;
const WM_KEYDOWN: u32 = 0x100;
const WM_CHAR: u32 = 0x102;
const WM_PASTE: u32 = 0x302;
const WM_COMMAND: u32 = 0x111;
const WM_TIMER: u32 = 0x113;
const WM_CTLCOLOREDIT: u32 = 0x133;
const WM_MOUSEMOVE: u32 = 0x200;
const WM_LBUTTONDOWN: u32 = 0x201;
const WM_LBUTTONUP: u32 = 0x202;
const WM_MOUSEWHEEL: u32 = 0x20A;
const WM_MOUSELEAVE: u32 = 0x2A3;
const WM_DPICHANGED: u32 = 0x2E0;
const WM_APP_ENTER: u32 = 0x8001;
/// The tray icon's clicks.
const WM_APP_TRAY: u32 = 0x8002;
const NIN_BALLOONUSERCLICK: u32 = 0x405;
/// A second copy asks this one to show its window.
const WM_APP_SHOW: u32 = 0x8003;
/// The person closed a video window; the number says which.
const WM_APP_UNWATCH: u32 = 0x8004;
const WM_LBUTTONUP_: u32 = 0x202;
const WM_LBUTTONDBLCLK: u32 = 0x203;
const WM_RBUTTONUP: u32 = 0x205;
const WM_CONTEXTMENU: u32 = 0x7b;
const SIZE_MINIMIZED: usize = 1;
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIF_MESSAGE: u32 = 1;
const NIF_ICON: u32 = 2;
const NIF_TIP: u32 = 4;
const NIF_INFO: u32 = 0x10;
const NIIF_INFO: u32 = 1;
const MF_SEPARATOR: u32 = 0x800;
const TPM_RIGHTBUTTON: u32 = 2;
const EM_SETSEL: u32 = 0xB1;
const EM_REPLACESEL: u32 = 0xC2;
const EM_SETLIMITTEXT: u32 = 0xC5;
/// Set while a pairing question takes the page from a half-typed name.
static HOLD_NAME: AtomicBool = AtomicBool::new(false);
const EM_SETCUEBANNER: u32 = 0x1501;
const EN_SETFOCUS: u16 = 0x100;
const EN_KILLFOCUS: u16 = 0x200;
const EN_CHANGE: u16 = 0x300;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const ES_CENTER: u32 = 0x1;
const ES_AUTOHSCROLL: u32 = 0x80;
const ES_NUMBER: u32 = 0x2000;
const CW_USEDEFAULT: i32 = 0x8000_0000u32 as i32;
const GWLP_USERDATA: i32 = -21;
const GWLP_WNDPROC: i32 = -4;
const SW_HIDE: i32 = 0;
const SW_SHOWMINNOACTIVE: i32 = 7;
const SW_SHOWNA: i32 = 8;
const SW_RESTORE: i32 = 9;
const SW_SHOWNORMAL: i32 = 1;
const SW_SHOW: i32 = 5;
const IDC_ARROW: usize = 32512;
const IDC_HAND: usize = 32649;
const MF_STRING: u32 = 0;
const MF_GRAYED: u32 = 1;
const MF_CHECKED: u32 = 8;
const TPM_RETURNCMD: u32 = 0x100;
const TPM_NONOTIFY: u32 = 0x80;
const SRCCOPY: u32 = 0x00CC_0020;
const SWP_NOZORDER: u32 = 0x4;
const SWP_NOACTIVATE: u32 = 0x10;
const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
const RRF_RT_REG_BINARY: u32 = 8;
const REG_SZ: u32 = 1;
const VK_RETURN: usize = 0x0D;

/// The window's class name, also how a second copy finds the first.
const CLASS: &str = "LanternLinkWindow";
const TICK_MS: u32 = 50;

// Midnight (app/qml/LanternLink/style/Theme.qml), as ARGB.
const BG: u32 = 0xff0b1024;
const BG2: u32 = 0xff1a0f3d;
const RAIL: u32 = 0xff0a0d1e;
const PANEL: u32 = 0x12ffffff;
const WELL: u32 = 0x08ffffff;
const BORDER: u32 = 0x22ffffff;
const TEXT: u32 = 0xffeef0ff;
const DIM: u32 = 0xffa6acd6;
const ACCENT: u32 = 0xff3fe0ff;
const ON_ACCENT: u32 = 0xff0b1024;
const TRACK: u32 = 0x55000000;
const METER_LO: u32 = 0xff3fe0ff;
const METER_HI: u32 = 0xffff5fd2;
const CAP: u32 = 0xffffffff;
const OK: u32 = 0xff4dffb5;
const WARN: u32 = 0xffffb547;
const DANGER: u32 = 0xffff4f7b;
/// Text boxes are Windows' own and need a solid color behind them.
const FIELD: u32 = 0xff151a38;
const RADIUS: f32 = 16.0;
const RAIL_W: f32 = 76.0;
const LABEL_W: f32 = 84.0;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// ARGB to a Windows COLORREF (0x00BBGGRR).
fn colorref(argb: u32) -> u32 {
    ((argb & 0xff) << 16) | (argb & 0xff00) | ((argb >> 16) & 0xff)
}

fn lo(v: usize) -> u16 {
    (v & 0xffff) as u16
}

fn hi(v: usize) -> u16 {
    ((v >> 16) & 0xffff) as u16
}

fn mouse_xy(l: isize) -> (f32, f32) {
    (
        (l & 0xffff) as i16 as f32,
        ((l >> 16) & 0xffff) as i16 as f32,
    )
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Pcs,
    Add,
    Away,
    Settings,
}

/// The text boxes, in a fixed order (their control ids are 100 + this).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    WelcomeName = 0,
    SettingsName = 1,
    Address = 2,
    Theirs = 3,
    Code = 4,
}

/// The text boxes' numbers in the window: this and their place in FIELDS.
const EDIT_IDS: usize = 100;

const FIELDS: [Field; 5] = [
    Field::WelcomeName,
    Field::SettingsName,
    Field::Address,
    Field::Theirs,
    Field::Code,
];

#[derive(Clone, Debug)]
enum Act {
    Nav(Page),
    /// To the files that wait for an answer.
    Waiting,
    Home(bool),
    Lock(bool),
    Away(bool),
    Login(bool),
    CloseTray(bool),
    VideoCard(bool),
    MinTray(bool),
    Rename,
    AddPc,
    Mode(String, String),
    Source(String, String),
    Mic(String),
    Output(String),
    App(String),
    Pause(String, bool),
    PlayAgain(String),
    /// Pick what to show ("" puts it away again).
    ShowKind(String, String),
    ShowThing(String),
    ShowStart(String),
    ShowStop(String),
    ShowStopAll,
    ShowQuality(String, u64, u64, bool),
    Watch(String, bool),
    PickFiles(String),
    /// A button about files, and what it was shown for.
    Files(String, files_part::Do, String),
    PickFolder,
    UseDownloads,
    /// "Make a new key" for a damaged one: ask, go ahead, or leave it.
    NewKey,
    NewKeyYes,
    NewKeyNo,
    Remove(String),
    RemoveYes(String),
    Keep,
    Info(String),
    Pair(String),
    Connect,
    Cancel,
    Submit,
    Next(bool),
    ToggleAddress,
    CopyAddress,
    CopyReport,
    ConnectTheirs,
    GetStarted,
    Report,
    /// "Check for updates", then "Open the download page".
    News,
    Focus(Field),
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Plain,
    Ok,
    Warn,
}

/// What `confirm` holds while a new key is asked about (never a PC's id).

/// A PC's name as shown; a missing one reads "the other PC".
fn pc_name(v: &Value) -> String {
    match v.as_str() {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "the other PC".into(),
    }
}

/// Minutes and seconds left, as 4:05.
fn clock(secs: i64) -> String {
    let s = secs.max(0);
    format!("{}:{:02}", s / 60, s % 60)
}

/// How a text shows in a menu or on a button, where one & marks a letter.
fn menu_text(t: &str) -> String {
    t.replace('&', "&&")
}

/// The apps by the names people know them by; with the folder where two are
/// called the same, and when they started where that's the same, too (two
/// apps that Java runs, say).
fn app_labels(keys: &[String]) -> Vec<String> {
    let labels = labels_by_folder(keys);
    let same = |l: &String| labels.iter().filter(|o| o.eq_ignore_ascii_case(l)).count() > 1;
    (labels.iter().zip(keys))
        .map(|(l, k)| match crate::wasapi::started_at(k) {
            Some(at) if same(l) => match l.strip_suffix(')') {
                Some(l) => format!("{l}, started {at})"),
                None => format!("{l} (started {at})"),
            },
            _ => l.clone(),
        })
        .collect()
}

fn labels_by_folder(keys: &[String]) -> Vec<String> {
    let names: Vec<_> = keys.iter().map(|k| app_label(k)).collect();
    (keys.iter().zip(&names))
        .map(|(k, n)| {
            let same = names.iter().filter(|o| o.eq_ignore_ascii_case(n)).count();
            let k = &crate::sound::app_path(k).to_string();
            let folder = |k: &'_ str| {
                crate::sound::app_path(k)
                    .rsplit(['\\', '/'])
                    .nth(1)
                    .unwrap_or("")
                    .to_lowercase()
            };
            let twins = keys
                .iter()
                .zip(&names)
                .filter(|(_, o)| o.eq_ignore_ascii_case(n));
            let twice = twins.filter(|(o, _)| folder(o) == folder(k)).count() > 1;
            match k.rfind(['\\', '/']) {
                Some(end) if same > 1 && twice => format!("{n} (in {})", &k[..end]),
                Some(_) if same > 1 => {
                    format!("{n} (in {})", k.rsplit(['\\', '/']).nth(1).unwrap_or(""))
                }
                _ => n.clone(),
            }
        })
        .collect()
}

/// "C:\\...\\Spotify.exe" shows as "Spotify".
fn app_label(key: &str) -> String {
    let exe = crate::wasapi::file_name(key);
    let end = exe.len().saturating_sub(4);
    match (exe.get(..end), exe.get(end..)) {
        (Some(name), Some(e)) if end > 0 && e.eq_ignore_ascii_case(".exe") => name.to_string(),
        _ => exe.to_string(),
    }
}

/// The same port as every other copy, or they never find each other.
#[cfg(test)]
#[test]
fn it_uses_the_port_other_copies_do() {
    let o = options();
    assert_eq!(HOME_PORT, 47801);
    assert!(o.bind.ends_with(":47801") && o.router_port == 47801);
    assert!(o.find_at.iter().all(|a| a.port() == 47801));
    assert!(REFUSED.contains("port 47801 (UDP)") && SILENT.contains("port 47801 (UDP)"));
}

#[cfg(test)]
#[test]
fn the_first_window_fits_the_screen() {
    let r = |left, top, right, bottom| RECT {
        left,
        top,
        right,
        bottom,
    };
    // 1920 x 1080 at 150%, with the taskbar.
    let a = r(0, 0, 1920, 1032);
    assert_eq!(fit(200, 200, (1500, 1080), Some(&a)), (200, 0, 1500, 1032));
    assert_eq!(fit(700, 100, (1500, 900), Some(&a)), (420, 100, 1500, 900));
    // A second screen on the left.
    let b = r(-1280, 0, 0, 720);
    assert_eq!(fit(-1300, 9, (1500, 600), Some(&b)), (-1280, 9, 1280, 600));
    assert_eq!(fit(5, 6, (7, 8), None), (5, 6, 7, 8));
}

#[cfg(test)]
#[test]
fn a_program_opened_inside_a_zip_is_noticed() {
    let dir = std::env::temp_dir().join(format!("lantern-link-zip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("Lantern Link.exe");
    std::fs::write(&exe, b"x").unwrap();
    assert!(in_temp(&exe));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!in_temp(std::path::Path::new(r"C:\Apps\Lantern Link.exe")));
}

#[cfg(test)]
#[test]
fn apps_are_called_by_their_names() {
    let l = |k: &[&str]| app_labels(&k.iter().map(|k| k.to_string()).collect::<Vec<_>>());
    assert_eq!(app_label(r"C:\a\Spotify.EXE"), "Spotify");
    assert_eq!(app_label(r"C:\a\javaw.exe|1332"), "javaw");
    assert_eq!(
        (app_label("音乐"), app_label("音乐.exe")),
        ("音乐".into(), "音乐".into())
    );
    assert_eq!(
        (app_label(".exe"), app_label("")),
        (".exe".into(), String::new())
    );
    assert_eq!(
        l(&[r"C:\a\x.exe", r"C:\b\X.exe", r"C:\b\y.exe"]),
        ["x (in a)", "X (in b)", "y"]
    );
    assert_eq!(
        l(&[r"C:\a\b\x.exe", r"C:\c\b\x.exe"]),
        [r"x (in C:\a\b)", r"x (in C:\c\b)"]
    );
    // Two that Java runs: 90 seconds apart.
    let java = l(&[
        r"C:\Java\javaw.exe|134000000000000000",
        r"C:\Java\javaw.exe|134000000900000000",
        r"C:\b\y.exe",
    ]);
    let time = |l: &str| {
        let t = l.strip_prefix(r"javaw (in C:\Java, started ")?;
        Some(t.strip_suffix(')')?.to_string())
    };
    let (one, two) = (time(&java[0]).unwrap(), time(&java[1]).unwrap());
    assert!(
        one.len() == 8 && two.len() == 8 && one != two,
        "{one} {two}"
    );
    assert_eq!(java[2], "y");
}

fn sv<'v>(v: &'v Value, k: &str) -> &'v str {
    v[k].as_str().unwrap_or("")
}

fn b(v: &Value, k: &str) -> bool {
    v[k].as_bool().unwrap_or(false)
}

/// One frame's layout and drawing. Everything is laid out twice where a
/// box's height depends on what's inside it: once to measure, once to draw.
struct Ctx<'a> {
    c: &'a Canvas<'a>,
    draw: bool,
    icons: &'a HashMap<String, Icon>,
    mouse: (f32, f32),
    /// The part of the window the page shows in; clicks count only there.
    clip: RectF,
    focused: Option<Field>,
    pinned: Option<&'a str>,
    hits: Vec<(RectF, Act)>,
    fields: Vec<(Field, RectF)>,
    /// The cards files can be dropped on.
    drops: Vec<(RectF, String)>,
    bubble: Option<(RectF, String)>,
    /// Where a question about files is.
    asks_at: Option<f32>,
}

impl Ctx<'_> {
    fn hover(&self, r: RectF) -> bool {
        self.draw
            && r.contains(self.mouse.0, self.mouse.1)
            && self.clip.contains(self.mouse.0, self.mouse.1)
    }

    fn hit(&mut self, r: RectF, a: Act) {
        // Only what can be seen: not what's scrolled under a bar at the top.
        let (x, y) = (r.x.max(self.clip.x), r.y.max(self.clip.y));
        let (right, bottom) = (r.right().min(self.clip.right()), r.bottom().min(self.clip.bottom()));
        if self.draw && right > x && bottom > y {
            let r = RectF::new(x, y, right - x, bottom - y);
            self.hits.push((r, a));
        }
    }

    fn icon(&self, name: &str, x: f32, y: f32, size: f32, color: u32) {
        if self.draw
            && let Some(i) = self.icons.get(name)
        {
            self.c.icon(i, x, y, size, color);
        }
    }

    fn width(&self, t: &str, size: f32, w: Weight) -> f32 {
        self.c.measure(t, size, w)
    }

    /// Wrapped text; returns its height.
    #[allow(clippy::too_many_arguments)]
    fn text(&self, t: &str, x: f32, y: f32, w: f32, size: f32, wt: Weight, color: u32) -> f32 {
        if self.draw {
            self.c.text(
                t,
                RectF::new(x, y, w, 0.0),
                size,
                wt,
                color,
                Align::Left,
                true,
            )
        } else {
            self.c.measure_wrapped(t, w, size, wt)
        }
    }

    /// One line, cut with "..." when too long.
    #[allow(clippy::too_many_arguments)]
    fn line(
        &self,
        t: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        size: f32,
        wt: Weight,
        color: u32,
        a: Align,
    ) {
        if self.draw {
            self.c
                .text(t, RectF::new(x, y, w, h), size, wt, color, a, false);
        }
    }

    /// A line of explanation with an optional small icon in front.
    #[allow(clippy::too_many_arguments)]
    fn note(&self, t: &str, icon: &str, tone: Tone, x: f32, y: f32, w: f32, size: f32) -> f32 {
        if t.is_empty() {
            return 0.0;
        }
        let ink = match tone {
            Tone::Ok => OK,
            Tone::Warn => WARN,
            Tone::Plain => DIM,
        };
        let tx = if icon.is_empty() { x } else { x + 28.0 };
        self.icon(icon, x, y, 20.0, ink);
        let h = self.text(
            t,
            tx,
            y + if icon.is_empty() { 0.0 } else { 1.0 },
            w - (tx - x),
            size,
            Weight::Regular,
            ink,
        );
        if icon.is_empty() { h } else { h.max(20.0) }
    }

    /// A rounded button; returns its width.
    #[allow(clippy::too_many_arguments)]
    fn pill(
        &mut self,
        label: &str,
        icon: &str,
        primary: bool,
        x: f32,
        y: f32,
        h: f32,
        a: Act,
    ) -> f32 {
        let tw = self.width(label, 13.0, Weight::SemiBold);
        let w = tw + 32.0 + if icon.is_empty() { 0.0 } else { 24.0 };
        if self.draw {
            let r = RectF::new(x, y, w, h);
            let hov = self.hover(r);
            let (fill, border, ink) = if primary {
                (if hov { 0xff7aeaff } else { ACCENT }, ACCENT, ON_ACCENT)
            } else {
                (if hov { 0x22ffffff } else { PANEL }, BORDER, TEXT)
            };
            self.c.round(r, 18.0_f32.min(RADIUS), fill, border, 1.0);
            let mut cx = x + 16.0;
            if !icon.is_empty() {
                self.icon(icon, cx, y + (h - 16.0) / 2.0, 16.0, ink);
                cx += 24.0;
            }
            self.line(
                label,
                cx,
                y,
                tw + 4.0,
                h,
                13.0,
                Weight::SemiBold,
                ink,
                Align::Left,
            );
            self.hit(r, a);
        }
        w
    }

    /// A row of pills where one is picked. Returns its height and where
    /// its last row ends.
    #[allow(clippy::too_many_arguments)]
    fn choice(
        &mut self,
        opts: &[(&str, &str)],
        value: &str,
        x: f32,
        y: f32,
        maxw: f32,
        mk: &dyn Fn(&str) -> Act,
    ) -> (f32, f32) {
        let (mut cx, mut cy) = (x, y);
        for (k, l) in opts {
            let w = self.width(l, 13.0, Weight::SemiBold) + 32.0;
            if cx > x && cx + w > x + maxw {
                cx = x;
                cy += 44.0;
            }
            if self.draw {
                let r = RectF::new(cx, cy, w, 36.0);
                let on = *k == value;
                let fill = if on {
                    ACCENT
                } else if self.hover(r) {
                    PANEL
                } else {
                    WELL
                };
                self.c
                    .round(r, RADIUS, fill, if on { ACCENT } else { BORDER }, 1.0);
                self.line(
                    l,
                    cx,
                    cy,
                    w,
                    36.0,
                    13.0,
                    Weight::SemiBold,
                    if on { ON_ACCENT } else { TEXT },
                    Align::Center,
                );
                if !on {
                    self.hit(r, mk(k));
                }
            }
            cx += w + 8.0;
        }
        (cy + 36.0 - y, cx - 8.0)
    }

    /// The small (?) beside something most people won't know. Pointing at
    /// it or clicking it shows the explanation.
    fn info(&mut self, name: &str, text: &str, x: f32, y: f32) -> f32 {
        if self.draw {
            let r = RectF::new(x, y, 18.0, 18.0);
            let big = RectF::new(x - 3.0, y - 3.0, 24.0, 24.0);
            let open = self.pinned == Some(name) || self.hover(big);
            self.c.round(
                r,
                9.0,
                if open { 0x22ffffff } else { 0 },
                if open { ACCENT } else { DIM },
                1.4,
            );
            self.line(
                "?",
                x,
                y - 1.0,
                18.0,
                19.0,
                12.0,
                Weight::Bold,
                if open { ACCENT } else { DIM },
                Align::Center,
            );
            self.hit(big, Act::Info(name.to_string()));
            if open {
                self.bubble = Some((r, text.to_string()));
            }
        }
        24.0
    }

    /// An on/off switch with its label. Returns its width.
    fn toggle(
        &mut self,
        label: &str,
        on: bool,
        x: f32,
        y: f32,
        a: Act,
        help: Option<(&str, &str)>,
    ) -> f32 {
        let lw = self.width(label, 14.0, Weight::Regular);
        if self.draw {
            let t = RectF::new(x, y + 1.0, 40.0, 22.0);
            self.c
                .round(t, 11.0, if on { ACCENT } else { TRACK }, BORDER, 1.0);
            self.c.dot(
                if on { x + 29.0 } else { x + 11.0 },
                y + 12.0,
                8.0,
                if on { ON_ACCENT } else { CAP },
            );
            self.line(
                label,
                x + 50.0,
                y,
                lw + 4.0,
                24.0,
                14.0,
                Weight::Regular,
                TEXT,
                Align::Left,
            );
            self.hit(RectF::new(x, y, 54.0 + lw, 24.0), a);
        }
        let mut w = 50.0 + lw;
        if let Some((name, text)) = help {
            w += 10.0 + self.info(name, text, x + w + 10.0, y + 3.0);
        }
        w
    }

    /// A box that opens a list to pick from. Returns its width.
    fn pick(&mut self, label: &str, x: f32, y: f32, maxw: f32, a: Act) -> f32 {
        let w = (self.width(label, 13.0, Weight::Regular) + 24.0 + 30.0)
            .clamp(180.0_f32.min(maxw), maxw);
        if self.draw {
            let r = RectF::new(x, y, w, 34.0);
            self.c.round(
                r,
                10.0,
                if self.hover(r) { PANEL } else { WELL },
                BORDER,
                1.0,
            );
            self.line(
                label,
                x + 12.0,
                y,
                w - 12.0 - 30.0,
                34.0,
                13.0,
                Weight::Regular,
                TEXT,
                Align::Left,
            );
            // The arrow points down: Solar's "chev" points right, so draw
            // a small one by hand.
            let (cx, cy) = (x + w - 18.0, y + 17.0);
            self.c.dot(cx - 4.0, cy - 2.0, 1.4, DIM);
            self.c.dot(cx - 2.0, cy, 1.4, DIM);
            self.c.dot(cx, cy + 2.0, 1.6, DIM);
            self.c.dot(cx + 2.0, cy, 1.4, DIM);
            self.c.dot(cx + 4.0, cy - 2.0, 1.4, DIM);
            self.hit(r, a);
        }
        w
    }

    /// A place for one of Windows' own text boxes.
    fn field(&mut self, f: Field, x: f32, y: f32, w: f32, h: f32) {
        if self.draw {
            let r = RectF::new(x, y, w, h);
            let focus = self.focused == Some(f);
            self.c.round(
                r,
                10.0,
                FIELD,
                if focus { ACCENT } else { BORDER },
                if focus { 1.6 } else { 1.0 },
            );
            let eh = if f == Field::Code { 34.0 } else { 20.0 };
            self.fields
                .push((f, RectF::new(x + 12.0, y + (h - eh) / 2.0, w - 24.0, eh)));
            self.hit(r, Act::Focus(f));
        }
    }

    fn meter(&self, x: f32, y: f32, w: f32, l: f32, r: f32) {
        if !self.draw {
            return;
        }
        for (i, v) in [l, r].into_iter().enumerate() {
            let by = y + i as f32 * 9.0;
            self.c.round(RectF::new(x, by, w, 5.0), 2.5, TRACK, 0, 0.0);
            let fw = w * v.clamp(0.0, 1.0);
            if fw > 0.5 {
                self.c
                    .gradient(RectF::new(x, by, fw, 5.0), METER_LO, METER_HI);
            }
        }
    }

    /// A rounded panel around what `f` lays out at (x, y) in width w.
    fn card(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        f: &mut dyn FnMut(&mut Ctx, f32, f32, f32) -> f32,
    ) -> f32 {
        let pad = 20.0;
        let was = self.draw;
        self.draw = false;
        let h = f(self, x + pad, y + pad, w - 2.0 * pad);
        self.draw = was;
        if was {
            let r = RectF::new(x, y, w, h + 2.0 * pad);
            self.c.round(r, RADIUS, PANEL, BORDER, 1.0);
            // The soft light line along the top of Midnight's glass panels.
            self.c.fill_rect(
                RectF::new(x + RADIUS, y + 1.0, w - 2.0 * RADIUS, 1.0),
                0x26ffffff,
            );
            f(self, x + pad, y + pad, w - 2.0 * pad);
        }
        h + 2.0 * pad
    }
}

/// What the pages are drawn from this frame.
struct View<'a> {
    s: &'a Value,
    levels: &'a Value,
    setup: &'a Setup,
    /// What was wrong with files for a PC (its id).
    files_problem: &'a (String, String),
    confirm: Option<&'a str>,
    ask_key: bool,
    show_address: bool,
    show_report: bool,
    report: &'a str,
    copied: Option<&'a str>,
    addr_err: &'a str,
    away_err: &'a str,
    tray_on: bool,
}

fn page_head(c: &mut Ctx, title: &str, sub: &str, x: f32, y: f32, w: f32) -> f32 {
    c.line(title, x, y, w, 34.0, 24.0, Weight::Bold, TEXT, Align::Left);
    let mut h = 38.0;
    if !sub.is_empty() {
        h += c.text(sub, x, y + h, w, 14.0, Weight::Regular, DIM);
    }
    h + 20.0
}

fn welcome(c: &mut Ctx, v: &View, logo: Option<&Picture>, x0: f32, y0: f32, avail: f32) -> f32 {
    let w = (avail - 64.0).min(620.0);
    let x = x0 + (avail - w) / 2.0;
    let mut y = y0 + 36.0;
    if let (Some(p), true) = (logo, c.draw) {
        c.c.picture(p, RectF::new(x + (w - 96.0) / 2.0, y, 96.0, 96.0));
    }
    y += 96.0 + 18.0;
    c.line(
        "Welcome to Lantern Link",
        x,
        y,
        w,
        40.0,
        30.0,
        Weight::Bold,
        TEXT,
        Align::Center,
    );
    y += 40.0 + 18.0;
    let sub = "Send sound, video and files between your PCs, privately and with very little delay. It works with any sound: a game, music, a microphone or a whole PC. You can also show a screen, a window or a camera. No special gear needed.";
    let sh = c.c.measure_wrapped(sub, w, 15.0, Weight::Regular);
    if c.draw {
        c.c.text(
            sub,
            RectF::new(x, y, w, 0.0),
            15.0,
            Weight::Regular,
            DIM,
            Align::Center,
            true,
        );
    }
    y += sh + 18.0;
    let s = v.s;
    y += c.card(x, y, w, &mut |c, x, y, w| {
        let mut cy = y;
        let nw = c.width("Name this PC", 14.0, Weight::Bold);
        c.line("Name this PC", x, cy, nw + 4.0, 24.0, 14.0, Weight::Bold, TEXT, Align::Left);
        c.info("welcome-name", "Your other PCs see this name, so you can tell them apart. Lantern Link never sends your computer's own name, because it can hold your real name.", x + nw + 10.0, cy + 3.0);
        cy += 24.0 + 16.0;
        c.field(Field::WelcomeName, x, cy, w, 40.0);
        cy += 40.0 + 16.0;
        c.toggle("Link with my PCs at home", b(s, "homeOn"), x, cy, Act::Home(!b(s, "homeOn")), None);
        cy += 24.0 + 16.0;
        c.toggle("Start with Windows", b(s, "startAtLogin"), x, cy, Act::Login(!b(s, "startAtLogin")), None);
        cy += 24.0 + 16.0;
        let note = "Windows will ask once if Lantern Link may use your network. Tick \"Private networks\" (your home) only, then press Allow access.";
        let was = c.draw;
        c.draw = false;
        let nh = c.note(note, "shield", Tone::Plain, x + 12.0, cy + 10.0, w - 24.0, 13.0);
        c.draw = was;
        if c.draw {
            c.c.round(RectF::new(x, cy, w, nh + 20.0), 10.0, WELL, 0, 0.0);
        }
        c.note(note, "shield", Tone::Plain, x + 12.0, cy + 10.0, w - 24.0, 13.0);
        cy += nh + 20.0;
        cy - y
    }) + 18.0;
    let bw = c.width("Get started", 13.0, Weight::SemiBold) + 32.0;
    c.pill(
        "Get started",
        "",
        true,
        x + (w - bw) / 2.0,
        y,
        44.0,
        Act::GetStarted,
    );
    y += 44.0 + 18.0;
    c.line("Free and open source. Made for Lantern Audio, works on its own. Not made by or linked to Beacn.", x, y, w, 20.0, 12.0, Weight::Regular, DIM, Align::Center);
    y + 20.0 + 60.0 - y0
}

fn peer_card(c: &mut Ctx, v: &View, p: &Value, x: f32, y: f32, w: f32) -> f32 {
    let s = v.s;
    let id = s_of(p, "id");
    let name = pc_name(&p["name"]);
    let online = b(p, "online");
    // It was there a moment ago and doesn't answer right now.
    let quiet = b(p, "quiet");
    let paused = b(p, "paused");
    let mode = match s_of(p, "mode") {
        "" => "off".to_string(),
        m => m.to_string(),
    };
    let away = b(p, "away");
    let sending = mode == "send" || mode == "both";
    let receiving = mode == "receive" || mode == "both";
    // Something Windows doesn't have (a mix, from a copied file) shows as
    // nothing picked, and nothing is sent.
    let source = match s_of(p, "source") {
        "" => "all".to_string(),
        m => m.to_string(),
    };
    let kind_off = if away {
        !b(s, "awayOn")
    } else {
        !b(s, "homeOn")
    };
    let lv = |i: usize| v.levels[&id][i].as_f64().unwrap_or(0.0) as f32;
    let h = c.card(x, y, w, &mut |c, x, y, w| {
        let mut cy = y;
        let metered = online && !paused && mode != "off";
        let mw = if metered { (w / 4.0).clamp(80.0, 200.0) } else { 0.0 };
        c.icon("pcs", x, cy, 26.0, if online { ACCENT } else { 0xb3a6acd6 });
        c.line(&name, x + 38.0, cy, w - 38.0 - mw - 20.0, 26.0, 16.0, Weight::Bold, TEXT, Align::Left);
        if metered {
            c.meter(x + w - mw, cy + 8.0, mw, lv(0), lv(1));
        }
        cy += 28.0;
        let state = if !online {
            if kind_off {
                if away { "Off · linking with a PC in another home is off" } else { "Off · linking with my PCs at home is off" }
            } else if mode == "off" {
                "Not connected · switched off here"
            } else if b(p, "offThere") {
                "Not connected · closed or switched off on that PC"
            } else {
                "Not on, or switched off there · reconnects by itself"
            }
        } else if paused {
            "Paused"
        } else if quiet {
            "Trying to reach it..."
        } else {
            "● Connected"
        };
        let sw = c.width(state, 13.0, Weight::Regular);
        c.line(state, x + 38.0, cy, (w - 38.0).min(sw + 4.0), 20.0, 13.0, Weight::Regular, if online && !paused && !quiet { OK } else { DIM }, Align::Left);
        if online && !paused && !quiet {
            let locked = p["locked"].as_bool().unwrap_or(b(s, "lockOn") || away);
            // The delay only means something while sound comes in.
            let delay = if b(p, "flowing") { format!(" · delay {} ms", p["delayMs"].as_i64().unwrap_or(0)) } else { String::new() };
            let lock = format!(
                "  {}{}{delay}",
                if locked { "Locked" } else { "Not locked" },
                if away { " · over the internet" } else { "" },
            );
            c.line(&lock, x + 38.0 + sw, cy, (w - 38.0 - sw).max(0.0), 20.0, 13.0, Weight::Regular, DIM, Align::Left);
        }
        cy += 20.0 + 14.0;
        cy += files_part::from_it(c, v, p, x, cy, w);
        let lx = x + LABEL_W + 8.0;
        let twin = s_of(p, "twin");
        if !online && !twin.is_empty() {
            cy += c.note(&format!("This looks like the same PC as {}, paired another time. If you don't use this one any more, remove it here.", pc_name(&p["twin"])), "", Tone::Plain, x, cy, w.min(600.0), 13.0) + 14.0;
        }
        // (Off ends the connection, so the choice has to stay to come back.)
        if online || (mode == "off" && !kind_off) {
            c.line("This PC", x, cy, LABEL_W, 36.0, 13.0, Weight::Regular, DIM, Align::Left);
            let modes = [("send", "Sends to it"), ("receive", "Receives from it"), ("both", "Both"), ("off", "Off")];
            let pid = id.to_string();
            let (h, ex) = c.choice(&modes, &mode, lx, cy, w - LABEL_W - 8.0 - 32.0, &|k| Act::Mode(pid.clone(), k.into()));
            let help = format!("Pick whether this PC sends its sound to {name}, plays the sound it sends, or both at once. Off ends the connection to that PC. It stays paired and doesn't come back by itself.");
            c.info(&format!("direction:{id}"), &help, ex + 8.0, cy + h - 27.0);
            cy += h + 14.0;
            // This PC sends, but the other one isn't set to play it.
            if online && sending && !paused && p["theyPlay"] == false {
                let note = format!("{name} isn't playing this PC's sound right now. To hear it there, open Lantern Link on {name} and set This PC to Receives from it or Both. Check it isn't paused there too.");
                cy += c.note(&note, "", Tone::Plain, lx, cy, (w - LABEL_W - 8.0).min(600.0), 13.0) + 14.0;
            }
            if online && sending {
                c.line("Send", x, cy, LABEL_W, 36.0, 13.0, Weight::Regular, DIM, Align::Left);
                let sources = [("all", "Everything you hear"), ("apps", "One app"), ("mic", "A microphone")];
                let (h, ex) = c.choice(&sources, &source, lx, cy, w - LABEL_W - 8.0 - 32.0, &|k| Act::Source(pid.clone(), k.into()));
                c.info(&format!("source:{id}"), "Everything you hear sends all the sound this PC plays. One app sends the app you pick and what it starts, and nothing else. A microphone sends one input, like a mic or a capture card.", ex + 8.0, cy + h - 27.0);
                cy += h + 10.0;
                let note = match source.as_str() {
                    "apps" => "Sends the app you pick and what it starts, like a launcher and its games. Lantern Link remembers it and sends it whenever it plays. (An app that runs on Java or Python has to be picked again each time it starts.) Needs Windows 10 (version 2004) or newer.",
                    "mic" => "Sends one input, such as a microphone or a capture card.",
                    "all" => "Sends all the sound this PC plays.",
                    _ => "",
                };
                if !note.is_empty() {
                    cy += c.note(note, "", Tone::Plain, lx, cy, (w - LABEL_W - 8.0).min(600.0), 13.0) + 10.0;
                }
                // No sound is sent, and why.
                let why = s_of(p, "sendNote");
                if !why.is_empty() && !paused {
                    cy += c.note(why, "", Tone::Warn, lx, cy, (w - LABEL_W - 8.0).min(600.0), 13.0) + 10.0;
                }
                if source == "mic" {
                    let mics = s["mics"].as_array().cloned().unwrap_or_default();
                    let label = match p["mic"].as_u64().and_then(|i| mics.get(i as usize)).and_then(|m| m.as_str()) {
                        Some(m) => m.to_string(),
                        None if !b(s, "listed") => "Looking for microphones...".into(),
                        None if mics.is_empty() => "No microphones found".into(),
                        None => "Pick a microphone".into(),
                    };
                    c.pick(&label, lx, cy, w - LABEL_W - 8.0, Act::Mic(pid.clone()));
                    cy += 34.0 + 10.0;
                }
                if source == "apps" {
                    let app = s_of(p, "app");
                    let mut all: Vec<String> = s["apps"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                    all.retain(|a| !crate::sound::same_app(a, app));
                    all.push(app.to_string());
                    let name = app_labels(&all).pop().unwrap_or_default();
                    let label = if app.is_empty() {
                        "Pick an app".to_string()
                    } else if b(p, "appThere") || !crate::sound::app_known(app) {
                        name
                    } else {
                        format!("{name} (not playing right now)")
                    };
                    c.pick(&label, lx, cy, w - LABEL_W - 8.0, Act::App(pid.clone()));
                    cy += 34.0 + 10.0;
                }
                cy += 4.0;
            }
            if online && receiving {
                c.line("Plays on", x, cy, LABEL_W, 34.0, 13.0, Weight::Regular, DIM, Align::Left);
                let outs = s["outputs"].as_array().cloned().unwrap_or_default();
                // -1: the ones picked aren't there.
                let i = p["output"].as_i64().unwrap_or(0);
                let label = match usize::try_from(i) {
                    Ok(i) => outs.get(i).and_then(|m| m.as_str()).unwrap_or("Default speakers"),
                    Err(_) if !b(s, "listed") => "Looking for speakers...",
                    Err(_) => "Pick speakers",
                }
                .to_string();
                c.pick(&label, lx, cy, w - LABEL_W - 8.0, Act::Output(pid.clone()));
                cy += 34.0 + 8.0;
                let why = s_of(p, "playNote");
                if !why.is_empty() && !paused {
                    cy += c.note(why, "", Tone::Warn, lx, cy, (w - LABEL_W - 8.0).min(600.0), 13.0) + 8.0;
                }
                if b(p, "tooLoud") {
                    c.pill("Play again", "play", true, lx, cy, 36.0, Act::PlayAgain(pid.clone()));
                    cy += 36.0 + 10.0;
                }
                cy += c.note("Pick where this PC plays the sound. For OBS, pick a virtual cable.", "", Tone::Plain, lx, cy, (w - LABEL_W - 8.0).min(600.0), 13.0) + 14.0;
            }
        }
        if online && !paused {
            cy += video_part(c, v, p, &name, x, cy, w);
        }
        cy += files_part::to_it(c, v, p, &name, x, cy, w);
        let mut bx = lx;
        if online {
            bx += c.pill(if paused { "Resume" } else { "Pause" }, if paused { "play" } else { "pause" }, false, bx, cy, 36.0, Act::Pause(id.to_string(), !paused)) + 8.0;
        }
        c.pill("Remove", "remove", false, bx, cy, 36.0, Act::Remove(id.to_string()));
        cy += 36.0;
        if v.confirm == Some(id) {
            cy += 10.0;
            cy += c.text(&format!("Remove {name}? You'd need a new code to pair again."), lx, cy, w - LABEL_W - 8.0, 13.0, Weight::Regular, TEXT) + 10.0;
            let rw = c.pill("Remove", "", true, lx, cy, 36.0, Act::RemoveYes(id.to_string()));
            c.pill("Keep it", "", false, lx + rw + 10.0, cy, 36.0, Act::Keep);
            cy += 36.0;
        }
        cy - y
    });
    if c.draw {
        c.drops.push((RectF::new(x, y, w, h), id.to_string()));
    }
    h
}

/// What's being picked to show to a PC.
#[derive(Default)]
struct Setup {
    pc: String,
    kind: String,
    thing: String,
    things: Value,
    problem: String,
    /// What was picked has gone. Nothing takes its place by itself: the
    /// wrong thing would be shown.
    lost: bool,
}

impl Setup {
    /// A new list came: keep what's picked, or start with the first.
    fn keep(&mut self) {
        let l = self.list();
        if l.iter().any(|(id, _)| *id == self.thing) {
            return;
        }
        self.lost |= !self.thing.is_empty();
        self.thing = match l.first() {
            Some((id, _)) if !self.lost => id.clone(),
            _ => String::new(),
        };
    }

    /// The list for the kind being picked.
    fn list(&self) -> Vec<(String, String)> {
        let k = match self.kind.as_str() {
            "screen" => "screens",
            "window" => "windows",
            "camera" => "cameras",
            _ => return Vec::new(),
        };
        self.things[k]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| (sv(t, "id").to_string(), sv(t, "label").to_string()))
            .collect()
    }

    /// The entry picked, if it's still there.
    fn picked(&self) -> Option<(String, String)> {
        self.list().into_iter().find(|(id, _)| *id == self.thing)
    }
}

/// "its screen", "your camera", "a window".
fn thing_words(what: &str, mine: bool) -> &'static str {
    match (what, mine) {
        ("camera", true) => "your camera",
        ("camera", false) => "its camera",
        ("window", _) => "a window",
        (_, true) => "your screen",
        (_, false) => "its screen",
    }
}

/// The video part of a PC's card: what that PC shows, and showing it
/// something. Returns its height.
fn video_part(c: &mut Ctx, v: &View, p: &Value, name: &str, x: f32, y: f32, w: f32) -> f32 {
    let vid = &p["video"];
    let id = s_of(p, "id").to_string();
    let lx = x + LABEL_W + 8.0;
    let lw = w - LABEL_W - 8.0;
    let mut cy = y;
    let label = |c: &mut Ctx, cy: f32| {
        c.line(
            "Video",
            x,
            cy,
            LABEL_W,
            36.0,
            13.0,
            Weight::Regular,
            DIM,
            Align::Left,
        );
    };
    let offered = s_of(vid, "offered");
    let mut labelled = false;
    if !offered.is_empty() {
        label(c, cy);
        labelled = true;
        let t = format!("{name} is showing {}", thing_words(offered, false));
        let watching = b(vid, "watching");
        let btn = if watching { "Stop watching" } else { "Watch" };
        let bw = c.width(btn, 13.0, Weight::SemiBold) + 56.0;
        let tw = c.width(&t, 13.0, Weight::Regular) + 4.0;
        let one = tw + 8.0 + bw <= lw;
        c.line(
            &t,
            lx,
            cy,
            tw.min(lw),
            36.0,
            13.0,
            Weight::Regular,
            TEXT,
            Align::Left,
        );
        let (bx, by) = if one {
            (lx + tw + 8.0, cy)
        } else {
            (lx, cy + 40.0)
        };
        c.pill(
            btn,
            if watching { "eye-off" } else { "eye" },
            !watching,
            bx,
            by,
            36.0,
            Act::Watch(id.clone(), !watching),
        );
        cy = by + 36.0 + 10.0;
        if watching {
            cy += c.note(
                "For OBS, add a window capture and pick the video's window.",
                "",
                Tone::Plain,
                lx,
                cy,
                lw.min(600.0),
                13.0,
            ) + 10.0;
        }
    }
    let out = s_of(vid, "out");
    let setup = (v.setup.pc == id && out.is_empty()).then_some(v.setup);
    if !b(vid, "can") && out.is_empty() {
        if labelled || !b(vid, "old") {
            return cy + 4.0 - y;
        }
        return c.note(
            &format!("To show video to {name}, update Lantern Link or Lantern Audio there."),
            "",
            Tone::Plain,
            lx,
            cy,
            lw.min(600.0),
            12.0,
        ) + 14.0;
    }
    if !labelled {
        label(c, cy);
    }
    if out.is_empty() {
        let kinds = [
            ("screen", "Show a screen"),
            ("window", "Show a window"),
            ("camera", "Show a camera"),
        ];
        let kind = setup.map_or("", |s| s.kind.as_str());
        if offered.is_empty() && kind.is_empty() {
            cy += c.note(&format!("{name} isn't showing anything right now. To see it here, start it on that PC. These buttons show this PC over there:"), "", Tone::Plain, lx, cy, lw.min(600.0), 12.0) + 8.0;
        }
        let (h, ex) = c.choice(&kinds, kind, lx, cy, lw - 32.0, &|k| {
            Act::ShowKind(id.clone(), k.into())
        });
        c.info(&format!("video:{id}"), &format!("Lets someone at {name} see a screen, one window or a camera of this PC, beside the sound. Nothing is sent until you press Start showing here and Watch is pressed there. It goes straight to that PC, always locked. New, and not yet tried on many PCs."), ex + 8.0, cy + h - 27.0);
        cy += h + 10.0;
        let why = match setup {
            Some(s) if !s.problem.is_empty() => s.problem.as_str(),
            _ => s_of(vid, "note"),
        };
        if !why.is_empty() {
            cy += c.note(why, "warn", Tone::Warn, lx, cy, lw.min(600.0), 13.0) + 10.0;
        }
        let Some(s) = setup.filter(|s| !s.kind.is_empty()) else {
            return cy + 4.0 - y;
        };
        let picked = s.picked();
        let some = !s.list().is_empty();
        if some {
            let l = picked.as_ref().map_or("Pick again", |(_, l)| l.as_str());
            c.pick(l, lx, cy, lw.min(420.0), Act::ShowThing(id.clone()));
            cy += 34.0 + 10.0;
        }
        if some && picked.is_none() && s.lost {
            let t = "The one you picked isn't there any more. Pick again.";
            cy += c.note(t, "warn", Tone::Warn, lx, cy, lw.min(600.0), 13.0) + 10.0;
        }
        let about = match (b(&s.things, "ready"), some, s.kind.as_str()) {
            (false, ..) => "Looking for what can be shown...",
            (_, false, "camera") => "No camera was found. Plug one in and it shows up here.",
            (_, false, "window") => "No open window was found. Open one and it shows up here.",
            (_, false, _) => "This PC's screens can't be read.",
            (_, _, "camera") => "The picture from that camera can be seen there until you stop.",
            (_, _, "window") => "Only that window is shown, even when another one covers it.",
            _ => {
                "Everything on that screen can be seen there, private messages too, until you stop."
            }
        };
        cy += c.note(about, "", Tone::Plain, lx, cy, lw.min(600.0), 13.0) + 12.0;
        if picked.is_some() {
            let t = "Nothing is shown yet. Press Start showing to begin.";
            cy += c.text(t, lx, cy, lw.min(600.0), 14.0, Weight::Bold, TEXT) + 12.0;
        }
        let mut bx = lx;
        if picked.is_some() {
            bx += c.pill(
                "Start showing",
                "play",
                true,
                bx,
                cy,
                36.0,
                Act::ShowStart(id.clone()),
            ) + 8.0;
        }
        c.pill(
            "Never mind",
            "",
            false,
            bx,
            cy,
            36.0,
            Act::ShowKind(id.clone(), String::new()),
        );
        cy += 36.0 + 12.0;
    } else {
        let what = match s_of(vid, "words") {
            "" => thing_words(s_of(vid, "what"), true),
            w => w,
        };
        let n = |k: &str| vid[k].as_u64().unwrap_or(0);
        let t = match out {
            "opening" => format!("Starting to show {what}"),
            _ if b(p, "quiet") => format!("Showing {what} · trying to reach {name}"),
            "waiting" => format!("Showing {what} · nobody has pressed Watch there yet"),
            _ if n("w") > 0 => format!(
                "Showing {what} · {} x {}, {} a second{}",
                n("w"),
                n("h"),
                n("fps"),
                if vid["card"] == true {
                    " · by the graphics card"
                } else {
                    ""
                }
            ),
            _ => format!("Showing {what}"),
        };
        if c.draw {
            c.c.dot(lx + 5.0, cy + 18.0, 5.0, DANGER);
        }
        let tw = c.width(&t, 13.0, Weight::Regular) + 4.0;
        let bw = c.width("Stop showing", 13.0, Weight::SemiBold) + 56.0;
        c.line(
            &t,
            lx + 18.0,
            cy,
            tw.min(lw - 18.0),
            36.0,
            13.0,
            Weight::Regular,
            TEXT,
            Align::Left,
        );
        let (bx, by) = if 18.0 + tw + 8.0 + bw <= lw {
            (lx + 18.0 + tw + 8.0, cy)
        } else {
            (lx, cy + 40.0)
        };
        c.pill(
            "Stop showing",
            "eye-off",
            false,
            bx,
            by,
            36.0,
            Act::ShowStop(id.clone()),
        );
        cy = by + 36.0 + 10.0;
        if b(vid, "hidden") && s_of(vid, "out") == "on" {
            let t = format!(
                "That window is minimized, so {name} sees nothing new. Open it again to go on."
            );
            cy += c.note(&t, "warn", Tone::Warn, lx, cy, lw.min(600.0), 13.0) + 10.0;
        }
        if b(vid, "less") {
            cy += c.note(
                "Made smaller or slower for now, so it keeps up with the network and this PC.",
                "",
                Tone::Plain,
                lx,
                cy,
                lw.min(600.0),
                12.0,
            ) + 10.0;
        }
    }
    // How it should look: before and while it's shown.
    let (rows, rate, sharp) = (
        vid["rows"].as_u64().unwrap_or(1080),
        vid["rate"].as_u64().unwrap_or(60),
        b(vid, "sharp"),
    );
    let sx = lx + 72.0;
    let sw = lw - 72.0 - 32.0;
    let row = |c: &mut Ctx,
               cy: &mut f32,
               label: &str,
               opts: &[(&str, &str)],
               value: &str,
               mk: &dyn Fn(&str) -> Act,
               key: &str,
               help: &str| {
        c.line(
            label,
            lx,
            *cy,
            64.0,
            36.0,
            13.0,
            Weight::Regular,
            DIM,
            Align::Left,
        );
        let (h, ex) = c.choice(opts, value, sx, *cy, sw, mk);
        c.info(&format!("{key}:{id}"), help, ex + 8.0, *cy + h - 27.0);
        *cy += h + 8.0;
    };
    row(
        c,
        &mut cy,
        "Best for",
        &[("motion", "Games and video"), ("sharp", "Text and desktop")],
        if sharp { "sharp" } else { "motion" },
        &|k| Act::ShowQuality(id.clone(), rows, rate, k == "sharp"),
        "videofor",
        "When the network is slow, Games and video keeps the movement smooth and lets the picture get softer. Text and desktop keeps small letters sharp and lets it move less smoothly.",
    );
    row(
        c,
        &mut cy,
        "Size",
        &[
            ("720", "720p"),
            ("1080", "1080p"),
            ("1440", "1440p"),
            ("2160", "4K"),
        ],
        &rows.to_string(),
        &|k| Act::ShowQuality(id.clone(), k.parse().unwrap_or(1080), rate, sharp),
        "videosize",
        "The largest picture to send. 1080p suits most PCs. Larger ones look sharper but work both PCs and the network harder. Lantern Link makes it smaller by itself when it has to.",
    );
    if s_of(vid, "out") == "on" && b(vid, "enough") {
        let what = match s_of(vid, "what") {
            "" => "screen",
            w => w,
        };
        let t = format!(
            "Your {what} is {} x {}, so the picture doesn't get larger than that.",
            vid["wholeW"], vid["wholeH"]
        );
        cy += c.note(&t, "", Tone::Plain, sx, cy, sw.min(520.0), 12.0) + 8.0;
    }
    row(
        c,
        &mut cy,
        "Speed",
        &[("30", "30 a second"), ("60", "60 a second")],
        &rate.to_string(),
        &|k| Act::ShowQuality(id.clone(), rows, k.parse().unwrap_or(60), sharp),
        "videorate",
        "How many pictures are sent each second. 60 moves more smoothly, 30 is easier on both PCs.",
    );
    cy + 6.0 - y
}

/// What this PC shows right now, in one line; "" when nothing.
/// Files from other PCs that wait for a yes or no, in words, or "".
fn waiting_text(s: &Value) -> String {
    let list: Vec<&str> = s["peers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| &p["files"]["into"])
        .filter(|f| sv(f, "state") == "asking")
        .map(|f| sv(f, "title"))
        .collect();
    match list.as_slice() {
        [] => String::new(),
        [""] => "A file is waiting for your answer".into(),
        [one] => one.to_string(),
        more => format!("Files from {} PCs are waiting for your answer", more.len()),
    }
}

fn showing_text(s: &Value, named: bool) -> String {
    let list: Vec<&Value> = s["peers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| !sv(&p["video"], "out").is_empty())
        .collect();
    match list.as_slice() {
        [] => String::new(),
        [p] => {
            let start = if sv(&p["video"], "out") == "opening" {
                "Starting to show"
            } else {
                "Showing"
            };
            let what = match sv(&p["video"], "words") {
                w if named && !w.is_empty() => w,
                _ => thing_words(sv(&p["video"], "what"), true),
            };
            format!("{start} {what} to {}", pc_name(&p["name"]))
        }
        more => format!("Showing video to {} PCs", more.len()),
    }
}

fn s_of<'v>(v: &'v Value, k: &str) -> &'v str {
    sv(v, k)
}

fn pcs_page(c: &mut Ctx, v: &View, x: f32, y0: f32, w: f32) -> f32 {
    let s = v.s;
    let mut y = y0
        + page_head(
            c,
            "Your PCs",
            "Send sound, video and files between your PCs. You pair each PC once with a code.",
            x,
            y0,
            w,
        );
    let tw = c.toggle(
        "Link with my PCs at home",
        b(s, "homeOn"),
        x,
        y + 4.0,
        Act::Home(!b(s, "homeOn")),
        None,
    );
    let this = format!("This PC: {}", pc_name(&s["name"]));
    let rw = c.width("Rename", 13.0, Weight::SemiBold) + 32.0;
    let thw = c.width(&this, 13.0, Weight::Regular).min(w - rw - 20.0);
    let (rx, ry) = if tw + 18.0 + thw + 10.0 + rw <= w {
        (x + tw + 18.0, y)
    } else {
        (x, y + 32.0 + 18.0)
    };
    c.line(
        &this,
        rx,
        ry,
        thw + 2.0,
        32.0,
        13.0,
        Weight::Regular,
        DIM,
        Align::Left,
    );
    c.pill("Rename", "", false, rx + thw + 10.0, ry, 32.0, Act::Rename);
    y = ry + 32.0 + 18.0;
    let trouble = sv(s, "trouble");
    if !trouble.is_empty() {
        y += c.note(trouble, "warn", Tone::Warn, x, y, w, 13.0) + 18.0;
    }
    // The key file is damaged: a new key is the way out. It always asks
    // first, because every pairing goes with the old one.
    if b(s, "keyDamaged") {
        y += if v.ask_key {
            c.card(x, y, w, &mut |c, x, y, w| {
                let mut cy = y;
                c.line("Make a new key?", x, cy, w, 24.0, 16.0, Weight::Bold, TEXT, Align::Left);
                cy += 24.0 + 12.0;
                cy += c.note("Your paired PCs won't know this PC any more. This list is cleared, and you pair each one again with a six-digit code. On those PCs, remove the old entry for this PC.", "", Tone::Plain, x, cy, w, 13.0) + 12.0;
                let bw = c.pill("Make a new key", "", true, x, cy, 36.0, Act::NewKeyYes);
                c.pill("Not now", "", false, x + bw + 10.0, cy, 36.0, Act::NewKeyNo);
                cy + 36.0 - y
            })
        } else {
            let bw = c.pill("Make a new key", "", false, x, y, 36.0, Act::NewKey);
            c.info("newkey", "Each PC has its own secret key, made the first time Lantern Link starts. Your other PCs know this PC by it, and it locks the sound between you.", x + bw + 10.0, y + 9.0);
            36.0
        } + 18.0;
    }
    if s["soundWorks"] == json!(false) {
        y += c.note(
            "Lantern Link can't reach this PC's sound, so no sound can move. Your PCs stay paired.",
            "warn",
            Tone::Warn,
            x,
            y,
            w,
            13.0,
        ) + 18.0;
    }
    let peers = s["peers"].as_array().cloned().unwrap_or_default();
    for p in &peers {
        y += peer_card(c, v, p, x, y, w) + 18.0;
    }
    if peers.is_empty() {
        y += c.card(x, y, w, &mut |c, x, y, w| {
            let mut cy = y;
            c.line(
                "No PCs paired yet",
                x,
                cy,
                w,
                24.0,
                16.0,
                Weight::Bold,
                TEXT,
                Align::Left,
            );
            cy += 24.0 + 12.0;
            cy += c.note(
                "Open Lantern Link on your other PC (or turn on Link in Lantern Audio there), then pair the two with a six-digit code.",
                "",
                Tone::Plain,
                x,
                cy,
                w,
                13.0,
            ) + 12.0;
            c.pill("Add a PC", "add", true, x, cy, 36.0, Act::AddPc);
            cy + 36.0 - y
        }) + 18.0;
    }
    let lock = b(s, "lockOn");
    c.toggle(
        "Lock the sound (recommended)",
        lock,
        x,
        y,
        Act::Lock(!lock),
        Some(("lock", "Locked sound can only be heard by the PCs you paired with. Leave it on unless you're asked to turn it off to find a problem.")),
    );
    y += 24.0 + 8.0;
    let note = if lock {
        "Only the PCs you paired with can hear the sound. Pairing and keys are always locked."
    } else {
        "Sound to a PC at home goes unlocked once that PC turns this off too. Pairing and keys are still locked, and sound over the internet is always locked, and so is all video. Turn this back on when you're done."
    };
    y += c.note(
        note,
        "",
        if lock { Tone::Plain } else { Tone::Warn },
        x,
        y,
        w.min(640.0),
        13.0,
    );
    y + 40.0 - y0
}

fn add_page(c: &mut Ctx, v: &View, x: f32, y0: f32, w: f32) -> f32 {
    let s = v.s;
    let step = sv(s, "pairState").to_string();
    let with = pc_name(&s["pairWith"]);
    let left = clock(s["secondsLeft"].as_i64().unwrap_or(300));
    let err = sv(s, "pairError").to_string();
    let mut y = y0
        + page_head(
            c,
            "Add a PC",
            "Pair once with a six-digit code. After that, your PCs find each other by themselves.",
            x,
            y0,
            w,
        );
    match step.as_str() {
        "showing" => {
            let code = sv(s, "shownCode").to_string();
            let reaching = code.is_empty();
            y += c.card(x, y, w, &mut |c, x, y, w| {
                let mut cy = y;
                cy += c.text(&format!("Pair with {with}"), x, cy, w, 15.0, Weight::Bold, TEXT) + 14.0;
                let line = if reaching {
                    format!("Reaching {with}. Check that Lantern Link is open there, or turned on in Lantern Audio.")
                } else {
                    format!("Go to {with} and type this code there:")
                };
                cy += if reaching {
                    c.text(&line, x, cy, w, 13.0, Weight::Regular, DIM)
                } else {
                    c.text(&line, x, cy, w, 22.0, Weight::Bold, TEXT)
                } + 14.0;
                if !reaching {
                    let shown = if code.len() == 6 { format!("{} {}", &code[..3], &code[3..]) } else { code.clone() };
                    c.line(&shown, x, cy, w, 54.0, 40.0, Weight::Bold, ACCENT, Align::Left);
                    cy += 54.0 + 14.0;
                    cy += c.note(&format!("The code never travels over the network, so nobody else can listen in. Nothing is paired until it's typed there. It works for {left} more."), "", Tone::Plain, x, cy, w, 13.0) + 14.0;
                }
                if !err.is_empty() {
                    cy += c.note(&err, "warn", Tone::Warn, x, cy, w, 13.0) + 14.0;
                }
                c.pill("Cancel", "", false, x, cy, 36.0, Act::Cancel);
                cy + 36.0 - y
            });
        }
        "code" => {
            y += c.card(x, y, w, &mut |c, x, y, w| {
                let mut cy = y;
                let who = if with == "the other PC" { "The other PC" } else { &with };
                cy += c.text(&format!("{who} wants to pair with this PC"), x, cy, w, 15.0, Weight::Bold, TEXT) + 14.0;
                cy += c.text(&format!("Look at {with} and type the code it shows here:"), x, cy, w, 22.0, Weight::Bold, TEXT) + 14.0;
                c.field(Field::Code, x, cy, 240.0_f32.min(w), 54.0);
                cy += 54.0 + 14.0;
                cy += c.note(&format!("If you didn't start pairing on that PC, press Not now. Type only the code Lantern Link shows on your other PC's own screen. It's good for one try and works for {left} more."), "", Tone::Plain, x, cy, w, 13.0) + 14.0;
                if !err.is_empty() {
                    cy += c.note(&err, "warn", Tone::Warn, x, cy, w, 13.0) + 14.0;
                }
                let pw = c.pill("Pair", "", true, x, cy, 36.0, Act::Submit);
                c.pill("Not now", "", false, x + pw + 8.0, cy, 36.0, Act::Cancel);
                cy + 36.0 - y
            });
        }
        "done" | "failed" => {
            let done = step == "done";
            y += c.card(x, y, w, &mut |c, x, y, w| {
                let mut cy = y;
                c.icon(if done { "ok" } else { "warn" }, x, cy, 32.0, if done { OK } else { WARN });
                let head = if done { format!("Paired with {with}") } else { "Not paired".into() };
                c.line(&head, x + 44.0, cy, w - 44.0, 32.0, 20.0, Weight::Bold, TEXT, Align::Left);
                cy += 32.0 + 12.0;
                let note = if done {
                    "Next time, just turn both PCs on. They remember each other and connect by themselves, with no code. Now pick what to send.".to_string()
                } else {
                    err.clone()
                };
                cy += c.note(&note, "", Tone::Plain, x, cy, w.min(560.0), 13.0) + 12.0;
                c.pill(if done { "Choose what to send" } else { "Start again" }, "", true, x, cy, 36.0, Act::Next(done));
                cy + 36.0 - y
            });
        }
        _ => {
            let home = b(s, "homeOn");
            let found = if home {
                s["found"].as_array().cloned().unwrap_or_default()
            } else {
                Vec::new()
            };
            y += c.card(x, y, w, &mut |c, x, y, w| {
                let mut cy = y;
                c.line("PCs found at home", x, cy, w, 22.0, 15.0, Weight::Bold, TEXT, Align::Left);
                cy += 22.0 + 14.0;
                if !home {
                    cy += c.note("Linking with your PCs at home is off, so Lantern Link isn't looking for them. Turn on \"Link with my PCs at home\" in Your PCs.", "", Tone::Warn, x, cy, w, 13.0) + 14.0;
                }
                for f in &found {
                    if c.draw {
                        c.c.round(RectF::new(x, cy, w, 62.0), 12.0, WELL, 0, 0.0);
                    }
                    c.icon("pcs", x + 14.0, cy + 18.0, 26.0, ACCENT);
                    let pw = c.width("Pair", 13.0, Weight::SemiBold) + 32.0;
                    c.line(&pc_name(&f["name"]), x + 54.0, cy + 10.0, w - 54.0 - pw - 28.0, 22.0, 15.0, Weight::Bold, TEXT, Align::Left);
                    c.line("Lantern Link is open on it · not paired yet", x + 54.0, cy + 32.0, w - 54.0 - pw - 28.0, 18.0, 12.0, Weight::Regular, DIM, Align::Left);
                    c.pill("Pair", "", true, x + w - 14.0 - pw, cy + 13.0, 36.0, Act::Pair(s_of(f, "id").to_string()));
                    cy += 62.0 + 14.0;
                }
                if home {
                    let lead = if found.is_empty() { "No other PCs found yet." } else { "Don't see it?" };
                    cy += c.note(&format!("{lead} Open Lantern Link on that PC (or turn on Link in Lantern Audio there) and check it's on the same home network. In Windows, that network has to be set to Private (Settings, Network & internet), on both PCs. Or type its address on your home network:"), "", Tone::Plain, x, cy, w, 13.0) + 14.0;
                    c.field(Field::Address, x, cy, 260.0_f32.min(w - 110.0), 38.0);
                    c.pill("Connect", "", false, x + 260.0_f32.min(w - 110.0) + 8.0, cy + 1.0, 36.0, Act::Connect);
                    cy += 38.0 + 14.0;
                    if !v.addr_err.is_empty() {
                        cy += c.note(v.addr_err, "", Tone::Warn, x, cy, w, 13.0) + 14.0;
                    }
                }
                cy - 14.0 - y
            });
        }
    }
    y + 40.0 - y0
}

fn away_page(c: &mut Ctx, v: &View, x: f32, y0: f32, w: f32) -> f32 {
    let s = v.s;
    let on = b(s, "awayOn");
    let router = sv(s, "routerState").to_string();
    let mut y = y0
        + page_head(
            c,
            "A PC in another home",
            "Link with a PC at a friend's place over the internet. PCs at home don't need any of this.",
            x,
            y0,
            w,
        );
    c.toggle(
        "Link with a PC in another home",
        on,
        x,
        y,
        Act::Away(!on),
        Some(("away", "While this is on, a PC outside your home can reach this one, but only to pair with a code or to connect if already paired. Sound over the internet is always locked. Turning it off closes the way in at once.")),
    );
    y += 24.0 + 18.0;
    let home_on = b(s, "homeOn");
    let one = |c: &mut Ctx, y: f32, icon: &'static str, tone: Tone, text: &str| -> f32 {
        let t = text.to_string();
        c.card(x, y, w, &mut |c, x, y, w| {
            c.note(&t, icon, tone, x, y, w, 14.0)
        }) + 18.0
    };
    if !on {
        y += one(
            c,
            y,
            "home",
            Tone::Plain,
            "Off. Nothing outside your home can reach this PC.",
        );
        return y + 22.0 - y0;
    }
    match router.as_str() {
        "checking" => {
            y += one(
                c,
                y,
                "router",
                Tone::Plain,
                "Asking your router to open one way in for Lantern Link...",
            )
        }
        "open" => {
            let addr = sv(s, "publicAddress").to_string();
            let shown = v.show_address;
            let copied = v.copied == Some("address");
            y += c.card(x, y, w, &mut |c, x, y, w| {
                let mut cy = y;
                cy += c.note("Your router opened one way in for Lantern Link. It closes when you turn this off.", "router", Tone::Ok, x, cy, w, 14.0) + 12.0;
                if addr.is_empty() {
                    cy += c.note("Your router didn't say your home's internet address, so Lantern Link can't show it. The easy way: ask the other home to turn this on and send you their address, then connect to them below.", "", Tone::Plain, x, cy, w, 13.0);
                    return cy - y;
                }
                c.line("Your home's internet address", x, cy, w, 20.0, 13.0, Weight::Regular, DIM, Align::Left);
                cy += 20.0 + 12.0;
                let (t, size, color) = if shown { (addr.as_str(), 26.0, ACCENT) } else { ("Hidden", 20.0, DIM) };
                let aw = c.width(t, size, Weight::Bold);
                c.line(t, x, cy, aw + 4.0, 36.0, size, if shown { Weight::Bold } else { Weight::SemiBold }, color, Align::Left);
                let mut bx = x + aw + 14.0;
                bx += c.pill(if shown { "Hide" } else { "Show" }, if shown { "eye-off" } else { "eye" }, false, bx, cy, 36.0, Act::ToggleAddress) + 10.0;
                c.pill(if copied { "Copied" } else { "Copy" }, if copied { "ok" } else { "copy" }, false, bx, cy, 36.0, Act::CopyAddress);
                cy += 36.0 + 12.0;
                cy += c.note("Send it only to people you trust. They type it into Lantern Link on their PC. Their screen then shows a code, and this PC asks you to type it.", "", Tone::Plain, x, cy, w, 13.0);
                cy - y
            }) + 18.0;
        }
        "stopped" => {
            let why = sv(s, "trouble").to_string();
            y += c.card(x, y, w, &mut |c, x, y, w| {
                let mut cy = y;
                cy += c.note("Lantern Link isn't connecting right now, so PCs in other homes can't reach this one.", "warn", Tone::Warn, x, cy, w, 14.0) + 10.0;
                if !why.is_empty() {
                    cy += c.note(&why, "", Tone::Plain, x, cy, w, 13.0);
                }
                cy - y
            }) + 18.0;
        }
        "refused" | "silent" | "taken" => {
            let taken = router == "taken";
            y += c.card(x, y, w, &mut |c, x, y, w| {
                let mut cy = y;
                let (what, how) = if taken {
                    ("Your router's way in for Lantern Link is already open to another PC in your home, so PCs in other homes can't reach this one yet.",
                     "Only one PC in a home can be reached this way at a time. To use this one, turn off \"Link with a PC in another home\" on the other PC, and this PC takes over the way in by itself in about a minute. Or, if the other home's router opens the way in, connect to them below.")
                } else if router == "silent" {
                    ("Your router didn't answer, so PCs in other homes can't reach this one yet.", SILENT)
                } else {
                    ("Your router didn't open the way in, so PCs in other homes can't reach this one yet.", REFUSED)
                };
                cy += c.note(what, "router", Tone::Warn, x, cy, w, 14.0) + 10.0;
                cy += c.note(how, "", Tone::Plain, x, cy, w, 13.0);
                if home_on {
                    cy += 10.0 + c.note("Linking with your PCs at home still works.", "", Tone::Plain, x, cy + 10.0, w, 13.0);
                }
                cy - y
            }) + 18.0;
        }
        "shared" => {
            y += c.card(x, y, w, &mut |c, x, y, w| {
                let mut cy = y;
                cy += c.note("PCs in other homes can't reach this one from the internet.", "away", Tone::Warn, x, cy, w, 14.0) + 10.0;
                let more = format!(
                    "Most often your internet provider shares one address between many homes, which no setting can change. Sometimes there's a second router in front of yours (one from your internet provider, say), and opening the way in on that one fixes it. The easy way: ask the other home to turn this on and send you their address, then connect to them below.{}",
                    if home_on { " Linking with your PCs at home still works." } else { "" }
                );
                cy += c.note(&more, "", Tone::Plain, x, cy, w, 13.0);
                cy - y
            }) + 18.0;
        }
        _ => {}
    }
    if router != "checking" && router != "stopped" {
        y += c.card(x, y, w, &mut |c, x, y, w| {
            let mut cy = y;
            c.line("Connect to a PC in another home", x, cy, w, 22.0, 15.0, Weight::Bold, TEXT, Align::Left);
            cy += 22.0 + 10.0;
            cy += c.note("Ask them for their home's internet address and type it here. This PC then shows a code for them to type.", "", Tone::Plain, x, cy, w, 13.0) + 10.0;
            let fw = 240.0_f32.min(w - 110.0);
            c.field(Field::Theirs, x, cy, fw, 38.0);
            c.pill("Connect", "", false, x + fw + 8.0, cy + 1.0, 36.0, Act::ConnectTheirs);
            cy += 38.0;
            if !v.away_err.is_empty() {
                cy += 10.0 + c.note(v.away_err, "", Tone::Warn, x, cy + 10.0, w, 13.0);
            }
            cy - y
        }) + 18.0;
    }
    y + 22.0 - y0
}

/// The same words as in SettingsPage.qml.
const CARD_HELP: &str = "Newer graphics cards can make AV1 video, which looks better at the same speed and leaves the processor free for games. Lantern Link tests the card for a moment first and uses the processor when the test fails or the other PC can't show AV1. It's new and hasn't been tried on many cards, so turn it off if the video looks wrong.";

fn settings_page(c: &mut Ctx, v: &View, x: f32, y0: f32, w: f32) -> f32 {
    let s = v.s;
    let mut y = y0 + page_head(c, "Settings", "", x, y0, w);
    y += c.card(x, y, w, &mut |c, x, y, w| {
        let mut cy = y;
        c.line("This PC's name", x, cy, w, 22.0, 15.0, Weight::Bold, TEXT, Align::Left);
        cy += 22.0 + 10.0;
        c.field(Field::SettingsName, x, cy, 300.0_f32.min(w), 38.0);
        cy += 38.0 + 10.0;
        cy += c.note("Your other PCs see this name. Your computer's own name is never sent. Leave it empty for \"Lantern PC\".", "", Tone::Plain, x, cy, w, 13.0);
        cy - y
    }) + 18.0;
    y += c.card(x, y, w, &mut |c, x, y, w| {
        let mut cy = y;
        c.line("Window and tray", x, cy, w, 22.0, 15.0, Weight::Bold, TEXT, Align::Left);
        cy += 22.0 + 12.0;
        c.toggle("Start with Windows", b(s, "startAtLogin"), x, cy, Act::Login(!b(s, "startAtLogin")), None);
        cy += 24.0 + 12.0;
        let trouble = sv(s, "loginTrouble");
        if !trouble.is_empty() {
            cy += c.note(trouble, "warn", Tone::Warn, x, cy, w, 13.0) + 12.0;
        }
        let tray = v.tray_on;
        c.toggle("Close button hides to the tray", tray && b(s, "closeToTray"), x, cy, Act::CloseTray(!b(s, "closeToTray")), None);
        cy += 24.0 + 12.0;
        c.toggle("Minimize button hides to the tray", tray && b(s, "minimizeToTray"), x, cy, Act::MinTray(!b(s, "minimizeToTray")), None);
        cy += 24.0 + 12.0;
        let note = if tray {
            "When it starts with Windows, it waits in the tray. The tray menu has Quit, which really closes Lantern Link and stops all sound."
        } else {
            "Windows' tray isn't there right now, so Close quits Lantern Link and stops all sound."
        };
        cy += c.note(note, "", Tone::Plain, x, cy, w, 13.0);
        cy - y
    }) + 18.0;
    y += c.card(x, y, w, &mut |c, x, y, w| {
        let mut cy = y;
        let own = sv(s, "filesFolder");
        let place = if own.is_empty() {
            "\"Lantern Link\" in your Downloads"
        } else {
            own
        };
        c.line(
            "Files from your PCs",
            x,
            cy,
            w,
            22.0,
            15.0,
            Weight::Bold,
            TEXT,
            Align::Left,
        );
        cy += 22.0 + 10.0;
        cy += c.text(place, x, cy, w, 14.0, Weight::Regular, TEXT) + 10.0;
        let bw = c.pill("Pick a folder...", "", false, x, cy, 36.0, Act::PickFolder);
        if !own.is_empty() {
            let bx = x + bw + 8.0;
            c.pill("Use Downloads", "", false, bx, cy, 36.0, Act::UseDownloads);
        }
        cy += 36.0 + 10.0;
        let t = "Files you say yes to go there. Lantern Link still asks every time.";
        cy += c.note(t, "", Tone::Plain, x, cy, w, 13.0);
        cy - y
    }) + 18.0;
    if b(s, "videoCardThere") {
        y += c.card(x, y, w, &mut |c, x, y, w| {
            let mut cy = y;
            c.line(
                "Video",
                x,
                cy,
                w,
                22.0,
                15.0,
                Weight::Bold,
                TEXT,
                Align::Left,
            );
            cy += 22.0 + 12.0;
            let on = b(s, "videoCard");
            c.toggle(
                "Use the graphics card for video (Experimental)",
                on,
                x,
                cy,
                Act::VideoCard(!on),
                Some(("videocard", CARD_HELP)),
            );
            cy += 24.0;
            let note = sv(s, "videoCardNote");
            if !note.is_empty() {
                cy += 12.0 + c.note(note, "warn", Tone::Warn, x, cy + 12.0, w, 13.0);
            }
            cy - y
        }) + 18.0;
    }
    // About Lantern Link itself. It only looks online when this is pressed.
    y += c.card(x, y, w, &mut |c, x, y, w| {
        let mut cy = y;
        let title = format!("Lantern Link {}", sv(s, "version"));
        c.line(&title, x, cy, w, 22.0, 15.0, Weight::Bold, TEXT, Align::Left);
        cy += 22.0 + 10.0;
        let news: Value =
            serde_json::from_str(&crate::app_update::state(&PROGRAM)).unwrap_or_default();
        let step = sv(&news, "step");
        let t = match step {
            "checking" => "Looking...".to_string(),
            "newest" => "You have the newest version.".to_string(),
            "newer" => format!(
                "Lantern Link {} is out. Download the new one, quit Lantern Link, and open the new one in its place. Your settings stay.",
                sv(&news, "version")
            ),
            "unknown" => "Couldn't check right now. Is the internet working? Try again in a moment.".to_string(),
            _ => "Lantern Link only looks online for a new version when you press this, and sends nothing about you.".to_string(),
        };
        cy += c.note(&t, "", Tone::Plain, x, cy, w, 13.0) + 10.0;
        if step != "checking" {
            let label = if step == "newer" { "Open the download page" } else { "Check for updates" };
            c.pill(label, "", false, x, cy, 36.0, Act::News);
        }
        cy += 36.0;
        cy - y
    }) + 18.0;
    let copied = v.copied == Some("report");
    y += c.card(x, y, w, &mut |c, x, y, w| {
        let mut cy = y;
        c.line("Help", x, cy, w, 22.0, 15.0, Weight::Bold, TEXT, Align::Left);
        cy += 22.0 + 10.0;
        let rw = c.pill("Report a problem", "bug", false, x, cy, 36.0, Act::Report);
        c.info("report", "Makes a short report you can read, then copy into a message or a bug report. It holds the app version, your system's name (like Windows), your settings, how many packets were sent or turned away, and how the connection to each PC is doing (as PC 1, PC 2), never addresses, keys, codes or PC names.", x + rw + 10.0, cy + 9.0);
        cy += 36.0;
        if v.show_report {
            cy += 10.0;
            let was = c.draw;
            c.draw = false;
            let th = c.text(v.report, x + 12.0, cy + 10.0, w - 24.0, 12.0, Weight::Regular, TEXT);
            c.draw = was;
            if c.draw {
                c.c.round(RectF::new(x, cy, w, th + 20.0), 10.0, WELL, BORDER, 1.0);
            }
            c.text(v.report, x + 12.0, cy + 10.0, w - 24.0, 12.0, Weight::Regular, TEXT);
            cy += th + 20.0 + 10.0;
            c.pill(if copied { "Copied" } else { "Copy the report" }, if copied { "ok" } else { "copy" }, false, x, cy, 36.0, Act::CopyReport);
            cy += 36.0;
        }
        cy - y
    }) + 18.0;
    let credits = format!(
        "Lantern Link {} for Windows · free and open source (GPL-3.0-or-later) · made for Lantern Audio and works on its own. Not made by or linked to Beacn. Font: Manrope (SIL Open Font License). Solar icons by 480 Design, CC BY 4.0.",
        sv(s, "version")
    );
    y += c.text(&credits, x, y, w, 12.0, Weight::Regular, DIM);
    y + 40.0 - y0
}

struct EditBox {
    hwnd: HWND,
    /// Where it was last put, in screen pixels (None: hidden).
    at: Option<(i32, i32, i32, i32)>,
}

struct App {
    engine: Engine,
    fonts: Fonts,
    logo: Option<Picture>,
    icons: HashMap<String, Icon>,
    hwnd: HWND,
    k: f32,
    snap: Value,
    levels: Value,
    page: Page,
    scroll: f32,
    content_h: f32,
    hits: Vec<(RectF, Act)>,
    down: Option<RectF>,
    mouse: (f32, f32),
    tracking: bool,
    pinned: Option<String>,
    confirm: Option<String>,
    /// Asking whether to make a new key in place of the damaged one.
    ask_key: bool,
    show_address: bool,
    show_report: bool,
    report: String,
    report_at: Instant,
    copied: Option<(&'static str, Instant)>,
    addr_err: String,
    away_err: String,
    last_pair: String,
    /// The text box that had the typing when it was hidden for a moment.
    refocus: Option<Field>,
    /// The window's icon, also shown in the tray.
    icon: H,
    /// The tray icon is there.
    tray_on: bool,
    /// The one-time "still running in the tray" notice was shown.
    told_tray: bool,
    /// Windows' "the taskbar came back" message (Explorer restarted).
    taskbar_created: u32,
    edits: Vec<EditBox>,
    edit_font: H,
    code_font: H,
    edit_brush: H,
    /// Set while the app changes a box's text itself.
    quiet: bool,
    /// The login entry waits for the saved settings to be readable.
    login_waits: bool,
    /// Switched off under Startup apps in Task Manager when last looked.
    login_off: bool,
    /// The text box that had the keyboard when the window went behind
    /// another one.
    typed_in: HWND,
    name_edited: [bool; 2],
    ticks: u64,
    /// What's being picked to show.
    setup: Setup,
    /// The windows of the PCs being watched, each with its number.
    watching: HashMap<String, (usize, VideoWindow)>,
    numbers: usize,
    /// The tray icon with a red dot, for while video is shown.
    icon_showing: H,
    /// What was shown at the last look ("" for nothing).
    showing: String,
    /// The tray icon with an amber dot, for while files wait for an answer.
    icon_waiting: H,
    /// What waits for an answer ("" for nothing), since when, and how often
    /// it was said again.
    waiting: String,
    waiting_since: Instant,
    waiting_said: usize,
    /// Bring the card that asks into view with the next drawing.
    show_asking: bool,
    /// What was last said about each PC's video: offered, shown.
    said: HashMap<String, (String, String)>,
    told: HashMap<String, Instant>,
    /// Where files can be dropped now, and for which PC.
    drops: Vec<(RectF, String)>,
    files_problem: (String, String),
    /// What the window last showed about files with a PC (coming in or
    /// not), and since when.
    files_said: HashMap<(String, bool), (String, Instant)>,
    /// Questions about files that came too soon after the last message: a
    /// PC and what waits there, told once the 20 seconds are over.
    files_later: HashMap<String, String>,
    /// When files last came, went or ended.
    files_moved: Option<Instant>,
}

impl App {
    fn call(&self, cmd: &str, args: Value) -> Value {
        let args = args.as_array().cloned().unwrap_or_default();
        self.engine.call(cmd, &args)
    }

    fn refresh(&mut self) {
        self.snap = self.engine.snapshot();
        // Put right some other way: the question goes.
        self.ask_key &= b(&self.snap, "keyDamaged");
    }

    fn invalidate(&self) {
        // SAFETY: our own window.
        unsafe { InvalidateRect(self.hwnd, null(), 0) };
    }

    fn edit(&self, f: Field) -> HWND {
        self.edits[f as usize].hwnd
    }

    fn get_text(&self, f: Field) -> String {
        let h = self.edit(f);
        // SAFETY: our own text box, read into a buffer of its length.
        unsafe {
            let n = GetWindowTextLengthW(h);
            let mut buf = vec![0u16; n as usize + 1];
            let got = GetWindowTextW(h, buf.as_mut_ptr(), n + 1);
            String::from_utf16_lossy(&buf[..got.max(0) as usize])
        }
    }

    fn set_text(&mut self, f: Field, t: &str) {
        if self.get_text(f) == t {
            return;
        }
        self.quiet = true;
        let w = wide(t);
        // SAFETY: our own text box.
        unsafe { SetWindowTextW(self.edit(f), w.as_ptr()) };
        self.quiet = false;
    }

    fn focus(&self, f: Field) {
        // SAFETY: our own text box.
        unsafe {
            SetFocus(self.edit(f));
            SendMessageW(self.edit(f), EM_SETSEL, 0, -1);
        }
    }

    fn focused_field(&self) -> Option<Field> {
        // SAFETY: plain question.
        let f = unsafe { GetFocus() };
        FIELDS
            .iter()
            .copied()
            .find(|x| self.edit(*x) == f && !f.is_null())
    }

    /// Save a name the person typed (like the Linux window, only a name
    /// that was typed is saved, with line breaks turned into spaces).
    fn commit_name(&mut self, f: Field) {
        let i = if f == Field::WelcomeName { 0 } else { 1 };
        if !self.name_edited[i] {
            return;
        }
        let t: String = self
            .get_text(f)
            .chars()
            .map(|c| {
                if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let n = self.call("rename", json!([t]));
        self.name_edited[i] = false;
        self.refresh();
        self.set_text(f, n.as_str().unwrap_or(""));
    }

    /// A name typed before switching to another program isn't lost when
    /// Link closes.
    fn commit_names(&mut self) {
        self.commit_name(Field::WelcomeName);
        self.commit_name(Field::SettingsName);
    }

    fn go(&mut self, p: Page) {
        if p == self.page {
            return;
        }
        self.refocus = None;
        // Leaving a page tidies it, as the Linux window does.
        match self.page {
            Page::Add => {
                let st = sv(&self.snap, "pairState");
                if st == "done" || st == "failed" {
                    self.call("cancelPair", json!([]));
                }
                self.set_text(Field::Address, "");
                self.addr_err.clear();
            }
            Page::Away => {
                self.show_address = false;
                self.away_err.clear();
                self.set_text(Field::Theirs, "");
            }
            Page::Settings => self.show_report = false,
            Page::Pcs => self.setup = Setup::default(),
        }
        self.confirm = None;
        self.ask_key = false;
        self.pinned = None;
        self.page = p;
        self.scroll = 0.0;
        // SAFETY: our own window; focus leaves any text box on the old page.
        unsafe { SetFocus(self.hwnd) };
    }

    /// "Start with Windows" is an entry under the user's own Run key,
    /// written once the welcome page is done and kept pointing at this
    /// copy of the program. If it can't be written, the switch goes off
    /// and the reason shows.
    fn sync_login(&mut self) {
        // While the saved choice can't be read, the entry stays as it is;
        // the tick calls this again once it can.
        self.login_waits = b(&self.snap, "settingsBlocked");
        if self.login_waits {
            return;
        }
        let want = b(&self.snap, "startAtLogin") && !b(&self.snap, "firstRun");
        let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let name = wide("Lantern Link");
        self.login_off = want && off_in_task_manager();
        if want {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            if in_temp(&exe) {
                self.engine.set_login_trouble("Lantern Link runs from a temporary folder, probably from inside the .zip, so it can't start with Windows. Quit it, move it out of the .zip to a folder of yours, and open it from there.");
                self.refresh();
                return;
            }
            let value = wide(&format!("\"{}\" --minimized", exe.display()));
            // SAFETY: the user's own Run key, a plain text value.
            let r = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            };
            if r != 0 {
                self.call("set", json!(["startAtLogin", false]));
                self.engine.set_login_trouble("Windows didn't let Lantern Link add itself to the programs that start with Windows, so it won't start by itself.");
            } else if self.login_off {
                self.engine.set_login_trouble("Lantern Link is turned off under Startup apps in Task Manager, so it won't start by itself. Turn it on there.");
            } else {
                self.engine.set_login_trouble("");
            }
        } else {
            // SAFETY: as above; a missing value is fine.
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
            // Off, there's nothing to say about it any more.
            self.engine.set_login_trouble("");
        }
        self.refresh();
    }

    fn copy(&self, text: &str) -> bool {
        let w = wide(text);
        // SAFETY: the clipboard's documented use: a moveable block handed
        // over to the clipboard, which then owns it.
        unsafe {
            if OpenClipboard(self.hwnd) == 0 {
                return false;
            }
            EmptyClipboard();
            let mem = GlobalAlloc(2, w.len() * 2);
            let mut ok = false;
            if !mem.is_null() {
                let p = GlobalLock(mem) as *mut u16;
                if !p.is_null() {
                    std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                    GlobalUnlock(mem);
                    ok = !SetClipboardData(13, mem).is_null();
                }
                if !ok {
                    GlobalFree(mem);
                }
            }
            CloseClipboard();
            ok
        }
    }

    /// A Windows list to pick from, under the box at `r`. Returns the
    /// position picked.
    fn tray_data(&self) -> NOTIFYICONDATAW {
        // SAFETY: a plain struct, all zeros is its empty value.
        let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        d.size = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        d.hwnd = self.hwnd;
        d.id = 1;
        d
    }

    /// Put Lantern Link's icon in the tray (again, after Explorer restarts).
    fn tray_add(&mut self) {
        let mut d = self.tray_data();
        d.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.callback = WM_APP_TRAY;
        d.icon = self.icon;
        copy_wide(&mut d.tip, "Lantern Link");
        // SAFETY: our own icon data. (Adding one that's still there fails:
        // Windows also says "TaskbarCreated" when only the screen's scale
        // changed. Then the icon is there, and brought up to date.)
        self.tray_on = unsafe {
            Shell_NotifyIconW(NIM_ADD, &d) != 0 || Shell_NotifyIconW(NIM_MODIFY, &d) != 0
        };
        self.tray_sign();
    }

    /// A short notice from the tray icon.
    fn tray_notice(&self, title: &str, text: &str) {
        let mut d = self.tray_data();
        d.flags = NIF_INFO;
        d.info_flags = NIIF_INFO;
        copy_wide(&mut d.info_title, title);
        copy_wide(&mut d.info, text);
        // SAFETY: our own icon.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
    }

    fn tray_remove(&mut self) {
        if self.tray_on {
            let d = self.tray_data();
            // SAFETY: our own icon.
            unsafe { Shell_NotifyIconW(NIM_DELETE, &d) };
            self.tray_on = false;
        }
    }

    /// Hide the window; Lantern Link keeps running in the tray. The first
    /// time, Windows shows a short notice saying so.
    fn hide_to_tray(&mut self) {
        if !self.showing.is_empty() {
            // Windows tucks tray icons away, so while video is shown the
            // window stays in the taskbar, with what it shows as its name.
            // SAFETY: our own window.
            unsafe { ShowWindow(self.hwnd, 6) };
            return;
        }
        // SAFETY: our own window and icon.
        unsafe {
            if GetFocus() != self.hwnd {
                SetFocus(self.hwnd);
            }
            ShowWindow(self.hwnd, SW_HIDE);
            if !self.told_tray {
                self.told_tray = true;
                self.tray_notice(
                    "Lantern Link is still running",
                    "It keeps sending and playing sound. Click its icon here to open it, or right-click it to quit.",
                );
            }
        }
    }

    fn show_window(&mut self) {
        // SAFETY: our own window.
        unsafe {
            ShowWindow(self.hwnd, SW_SHOW);
            if IsIconic(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            }
            SetForegroundWindow(self.hwnd);
        }
        self.refresh();
        self.invalidate();
    }

    fn tray_menu(&mut self) {
        // SAFETY: a menu made, shown and freed here; the window comes to the
        // front first so the menu closes when clicked away from.
        let got = unsafe {
            let m = CreatePopupMenu();
            AppendMenuW(m, MF_STRING, 1, wide("Open Lantern Link").as_ptr());
            if !self.showing.is_empty() {
                AppendMenuW(m, MF_STRING, 3, wide("Stop showing video").as_ptr());
            }
            AppendMenuW(m, MF_SEPARATOR, 0, null());
            AppendMenuW(m, MF_STRING, 2, wide("Quit Lantern Link").as_ptr());
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            let got = TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                null(),
            );
            PostMessageW(self.hwnd, 0, 0, 0);
            DestroyMenu(m);
            got
        };
        match got {
            1 => self.show_window(),
            3 => self.stop_showing(),
            // SAFETY: our own window; closing it for real ends Lantern Link.
            2 => unsafe {
                DestroyWindow(self.hwnd);
            },
            _ => {}
        }
    }

    fn menu(&self, r: RectF, items: &[(String, bool, bool)]) -> Option<usize> {
        // SAFETY: a menu made, shown and freed here.
        unsafe {
            let m = CreatePopupMenu();
            for (i, (label, checked, enabled)) in items.iter().enumerate() {
                let w = wide(&menu_text(label));
                let flags = MF_STRING
                    | if *checked { MF_CHECKED } else { 0 }
                    | if *enabled { 0 } else { MF_GRAYED };
                AppendMenuW(m, flags, i + 1, w.as_ptr());
            }
            let mut pt = POINT {
                x: (r.x * self.k) as i32,
                y: (r.bottom() * self.k) as i32 + 2,
            };
            ClientToScreen(self.hwnd, &mut pt);
            let got = TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(m);
            (got > 0).then(|| got as usize - 1)
        }
    }

    fn peer(&self, id: &str) -> Value {
        self.snap["peers"]
            .as_array()
            .and_then(|a| a.iter().find(|p| sv(p, "id") == id).cloned())
            .unwrap_or(Value::Null)
    }

    fn act(&mut self, a: Act, r: RectF) {
        if !matches!(a, Act::Info(_)) {
            self.pinned = None;
        }
        if !matches!(a, Act::Focus(_)) {
            // SAFETY: our own window; a click elsewhere leaves the text box
            // (which saves a name being typed).
            unsafe { SetFocus(self.hwnd) };
        }
        match a {
            Act::Nav(p) => self.go(p),
            Act::Waiting => self.open_waiting(),
            Act::Home(on) => {
                self.call("setHome", json!([on]));
            }
            Act::Lock(on) => {
                self.call("setLock", json!([on]));
            }
            Act::Away(on) => {
                self.call("setAway", json!([on]));
                self.show_address = false;
                self.away_err.clear();
            }
            Act::Login(on) => {
                self.call("set", json!(["startAtLogin", on]));
                self.refresh();
                self.sync_login();
            }
            Act::VideoCard(on) => {
                self.call("set", json!(["videoCard", on]));
                self.refresh();
            }
            Act::CloseTray(on) => {
                self.call("set", json!(["closeToTray", on]));
                self.refresh();
            }
            Act::MinTray(on) => {
                self.call("set", json!(["minimizeToTray", on]));
                self.refresh();
            }
            Act::Rename => {
                self.go(Page::Settings);
                self.refresh();
                self.paint_now();
                self.focus(Field::SettingsName);
            }
            Act::AddPc => self.go(Page::Add),
            Act::Mode(id, k) => {
                self.call("setMode", json!([id, k]));
            }
            Act::Source(id, k) => {
                self.call("setSource", json!([id, k]));
            }
            Act::Mic(id) => {
                let cur = self.peer(&id)["mic"].as_i64().unwrap_or(0);
                // The list may change while the menu is open.
                let ids = self.snap["micIds"].clone();
                let items: Vec<_> = self.snap["mics"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .enumerate()
                            .map(|(i, m)| {
                                (m.as_str().unwrap_or("").to_string(), i as i64 == cur, true)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let items = if items.is_empty() {
                    vec![("No microphones found".to_string(), false, false)]
                } else {
                    items
                };
                if let Some(i) = self.menu(r, &items) {
                    self.call("setMic", json!([id, i, ids[i]]));
                }
            }
            Act::Output(id) => {
                let cur = self.peer(&id)["output"].as_i64().unwrap_or(0);
                let ids = self.snap["outputIds"].clone();
                let items: Vec<_> = self.snap["outputs"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .enumerate()
                            .map(|(i, m)| {
                                (m.as_str().unwrap_or("").to_string(), i as i64 == cur, true)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(i) = self.menu(r, &items) {
                    self.call("setOutput", json!([id, i, ids[i]]));
                }
            }
            Act::App(id) => {
                let cur = sv(&self.peer(&id), "app").to_string();
                let apps: Vec<String> = self.snap["apps"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut items: Vec<_> = app_labels(&apps)
                    .into_iter()
                    .zip(&apps)
                    .map(|(l, a)| (l, crate::sound::same_app(a, &cur), true))
                    .collect();
                if items.is_empty() {
                    items.push((
                        "No apps are playing sound right now. Start the app, then try again."
                            .into(),
                        false,
                        false,
                    ));
                }
                if let Some(i) = self.menu(r, &items)
                    && let Some(app) = apps.get(i)
                {
                    self.call("setApp", json!([id, app]));
                }
            }
            Act::Pause(id, on) => {
                self.call("setPaused", json!([id, on]));
            }
            Act::PlayAgain(id) => {
                self.call("playAgain", json!([id]));
            }
            Act::NewKey => self.ask_key = true,
            Act::NewKeyNo => self.ask_key = false,
            Act::NewKeyYes => {
                self.ask_key = false;
                self.call("newKey", json!([]));
                self.refresh();
            }
            Act::Remove(id) => self.confirm = Some(id),
            Act::RemoveYes(id) => {
                self.confirm = None;
                self.call("remove", json!([id]));
            }
            Act::Keep => self.confirm = None,
            Act::Info(name) => {
                self.pinned = if self.pinned.as_deref() == Some(name.as_str()) {
                    None
                } else {
                    Some(name)
                };
            }
            Act::Pair(id) => {
                self.call("startPair", json!([id]));
            }
            Act::Connect => {
                let t = self.get_text(Field::Address);
                let err = self.call("connectTo", json!([t, false]));
                self.addr_err = err.as_str().unwrap_or("").to_string();
                if self.addr_err.is_empty() {
                    self.set_text(Field::Address, "");
                }
            }
            Act::Cancel => {
                self.call("cancelPair", json!([]));
            }
            Act::Submit => {
                let code = self.get_text(Field::Code);
                if code.is_empty() {
                    return;
                }
                let ok = self
                    .call("submitCode", json!([code]))
                    .as_bool()
                    .unwrap_or(false);
                if !ok && code.len() == 6 {
                    self.set_text(Field::Code, "");
                }
            }
            Act::Next(done) => {
                self.call("cancelPair", json!([]));
                if done {
                    self.go(Page::Pcs);
                }
            }
            Act::ToggleAddress => self.show_address = !self.show_address,
            Act::CopyAddress => {
                if self.copy(sv(&self.snap, "publicAddress")) {
                    self.copied = Some(("address", Instant::now()));
                }
            }
            Act::CopyReport => {
                self.report = self
                    .call("reportText", json!([]))
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                if self.copy(&self.report.clone()) {
                    self.copied = Some(("report", Instant::now()));
                }
            }
            Act::ConnectTheirs => {
                let t = self.get_text(Field::Theirs);
                let err = self.call("connectTo", json!([t, true]));
                self.away_err = err.as_str().unwrap_or("").to_string();
                if self.away_err.is_empty() {
                    self.set_text(Field::Theirs, "");
                    self.go(Page::Add);
                }
            }
            Act::GetStarted => {
                self.commit_name(Field::WelcomeName);
                self.call("set", json!(["firstRun", false]));
                self.refresh();
                self.sync_login();
                let p = if sv(&self.snap, "pairState") == "code" {
                    Page::Add
                } else {
                    Page::Pcs
                };
                self.page = Page::Settings; // so go() below always moves
                self.go(p);
            }
            Act::Report => {
                self.show_report = !self.show_report;
                self.report = self
                    .call("reportText", json!([]))
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                self.report_at = Instant::now();
            }
            Act::News => {
                let news: Value =
                    serde_json::from_str(&crate::app_update::state(&PROGRAM)).unwrap_or_default();
                if sv(&news, "step") == "newer" {
                    open_page(self.hwnd, "https://github.com/Fett-Ohart/Lantern-Link/releases");
                } else {
                    crate::app_update::check(&PROGRAM);
                }
            }
            Act::Focus(f) => self.focus(f),
            Act::ShowKind(id, kind) => {
                self.call("videoStop", json!([id]));
                self.setup = Setup {
                    pc: id,
                    kind,
                    ..Setup::default()
                };
                self.look_for_things();
            }
            Act::ShowThing(id) => {
                let (list, picked) = (self.setup.list(), self.setup.picked());
                let items: Vec<(String, bool, bool)> = list
                    .iter()
                    .map(|t| (t.1.replace('&', "&&"), Some(t) == picked.as_ref(), true))
                    .collect();
                if self.setup.pc == id
                    && let Some(i) = self.menu(r, &items)
                {
                    self.setup.thing = list[i].0.clone();
                    self.setup.lost = false;
                }
            }
            Act::ShowStart(id) => {
                if let Some((thing, _)) = self.setup.picked()
                    && self.setup.pc == id
                {
                    let why = self.call("videoStart", json!([id, self.setup.kind, thing]));
                    let why = why.as_str().unwrap_or("That didn't work. Try again.");
                    if why.is_empty() {
                        self.setup = Setup::default();
                    } else {
                        self.setup.problem = why.into();
                    }
                }
            }
            Act::ShowStop(id) => {
                self.call("videoStop", json!([id]));
            }
            Act::ShowStopAll => self.stop_showing(),
            Act::ShowQuality(id, rows, rate, sharp) => {
                self.call("videoQuality", json!([id, rows, rate, sharp]));
            }
            Act::Watch(id, on) => {
                self.call("videoWatch", json!([id, on]));
            }
            Act::PickFiles(id) => self.pick_files(id),
            Act::PickFolder => self.pick_folder(),
            Act::UseDownloads => {
                self.call("filesFolder", json!([""]));
            }
            Act::Files(id, what, shown) => self.files_act(id, what, shown),
        }
        self.refresh();
        self.follow_video();
        self.follow_files();
        self.follow_waiting();
        self.invalidate();
    }

    /// Read again what can be shown, while something is being picked.
    fn look_for_things(&mut self) {
        if !self.setup.kind.is_empty() {
            self.setup.things = self.call("videoThings", json!([]));
            self.setup.keep();
        }
    }

    fn stop_showing(&mut self) {
        for p in self.snap["peers"].as_array().into_iter().flatten() {
            self.call("videoStop", json!([sv(p, "id")]));
        }
    }

    /// The same message about a PC, once in 20 seconds at most, however
    /// often that PC changes its mind. False when it came too soon.
    fn tell_once(&mut self, key: String, title: &str, text: &str, always: bool) -> bool {
        let now = Instant::now();
        let again = |t: &Instant| now.duration_since(*t) >= Duration::from_secs(20);
        if !self.told.get(&key).is_none_or(again) {
            return false;
        }
        if self.tell(title, text, always) {
            self.told.insert(key, now);
        }
        true
    }

    /// A small message by the clock, only while the window isn't in front
    /// (or `always`). Whether it was shown.
    fn tell(&self, title: &str, text: &str, always: bool) -> bool {
        // SAFETY: plain questions, and our own icon.
        unsafe {
            if !self.tray_on || (!always && GetForegroundWindow() == self.hwnd) {
                return false;
            }
            let mut d = self.tray_data();
            d.flags = NIF_INFO;
            d.info_flags = NIIF_INFO;
            copy_wide(&mut d.info_title, title);
            copy_wide(&mut d.info, text);
            Shell_NotifyIconW(NIM_MODIFY, &d) != 0
        }
    }

    /// Keep the video windows, the tray icon and the messages in step with
    /// what's shown and watched.
    fn follow_video(&mut self) {
        let peers = self.snap["peers"].as_array().cloned().unwrap_or_default();
        let mut said = HashMap::new();
        for p in &peers {
            let (id, vid) = (sv(p, "id").to_string(), &p["video"]);
            let name = p["name"]
                .as_str()
                .filter(|n| !n.is_empty())
                .unwrap_or("The other PC");
            let (offered, out) = (sv(vid, "offered").to_string(), sv(vid, "out").to_string());
            let was = self.said.get(&id).cloned().unwrap_or_default();
            if b(vid, "watching") && !self.watching.contains_key(&id) {
                self.numbers += 1;
                let what = if offered.is_empty() {
                    "screen"
                } else {
                    &offered
                };
                let w = VideoWindow::open(
                    self.engine.watched(),
                    id.clone(),
                    name.to_string(),
                    what,
                    self.hwnd as usize,
                    WM_APP_UNWATCH,
                    self.numbers,
                );
                self.watching.insert(id.clone(), (self.numbers, w));
            }
            if let Some((_, w)) = self.watching.get(&id) {
                w.away(!b(p, "online") || b(p, "quiet"));
            }
            if !offered.is_empty() && offered != was.0 && !b(vid, "watching") {
                self.tell_once(
                    format!("{id}:offer:{offered}"),
                    &format!("{name} is showing {}", thing_words(&offered, false)),
                    "Open Lantern Link and press Watch to see it.",
                    false,
                );
            }
            if out == "on" && was.1 != "on" {
                self.tell_once(
                    format!("{id}:watch:{}", sv(vid, "what")),
                    &format!("{name} is watching {}", thing_words(sv(vid, "what"), true)),
                    "Press Stop showing in Lantern Link to end it.",
                    false,
                );
            }
            // While a PC is out of touch its offer is unknown, not gone.
            let offered = if b(p, "online") && !b(p, "quiet") {
                offered
            } else {
                was.0
            };
            said.insert(id, (offered, out));
        }
        self.said = said;
        self.watching.retain(|id, _| {
            peers
                .iter()
                .any(|p| sv(p, "id") == id && b(&p["video"], "watching"))
        });
        // Without its name, for the window's title and the tray.
        let showing = showing_text(&self.snap, false);
        if showing != self.showing {
            self.showing = showing;
            self.tray_sign();
            let name = if self.showing.is_empty() {
                "Lantern Link".to_string()
            } else {
                format!("{} - Lantern Link", self.showing)
            };
            // SAFETY: our own window, and a text ended by a zero.
            unsafe { SetWindowTextW(self.hwnd, crate::video_win::wide(&name).as_ptr()) };
        }
    }

    /// Files that wait for an answer: the bar on every other page, the tray
    /// icon, and the message again after 2 and after 10 minutes.
    fn follow_waiting(&mut self) {
        let waiting = waiting_text(&self.snap);
        if waiting != self.waiting {
            self.waiting = waiting;
            self.waiting_since = Instant::now();
            self.waiting_said = 0;
            self.tray_sign();
            self.invalidate();
        }
        if self.waiting.is_empty() {
            return;
        }
        let due = [120, 600].get(self.waiting_said).copied();
        if due.is_some_and(|s| self.waiting_since.elapsed() >= Duration::from_secs(s)) {
            self.waiting_said += 1;
            let title = self.waiting.clone();
            self.tell(
                &title,
                "Open Lantern Link to say yes or no.",
                self.page != Page::Pcs,
            );
        }
    }

    /// Pressed in the bar or the message by the clock: to the question.
    fn open_waiting(&mut self) {
        self.go(Page::Pcs);
        self.show_asking = true;
        self.invalidate();
    }

    /// Flash in the taskbar until the window is in front.
    pub(crate) fn flash(&self) {
        let f = FLASHWINFO {
            size: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd: self.hwnd,
            flags: 2 | 12, // the taskbar button, until it's in front
            count: 0,
            timeout: 0,
        };
        // SAFETY: our own window and a plain struct.
        unsafe { FlashWindowEx(&f) };
    }

    /// The tray icon and its text: a red dot while video is shown, an amber
    /// one while files wait for an answer.
    fn tray_sign(&self) {
        if !self.tray_on {
            return;
        }
        let mut d = self.tray_data();
        d.flags = NIF_ICON | NIF_TIP;
        let on = !self.showing.is_empty();
        d.icon = if on {
            self.icon_showing
        } else if !self.waiting.is_empty() {
            self.icon_waiting
        } else {
            self.icon
        };
        let tip = if on {
            format!("Lantern Link: {}", self.showing)
        } else if !self.waiting.is_empty() {
            format!("Lantern Link: {}", self.waiting)
        } else {
            "Lantern Link".into()
        };
        copy_wide(&mut d.tip, &tip);
        // SAFETY: our own icon.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
    }

    /// The bar about waiting files shows: not on the page with the question.
    fn waits_here(&self) -> bool {
        !self.waiting.is_empty() && self.page != Page::Pcs && !b(&self.snap, "firstRun")
    }

    fn paint_now(&mut self) {
        // SAFETY: our own window: draw at once (used before moving focus
        // to a text box that only exists once its page is drawn).
        unsafe {
            let dc = GetDC(self.hwnd);
            self.paint(dc);
            ReleaseDC(self.hwnd, dc);
        }
    }

    fn paint(&mut self, hdc: H) {
        let mut rc = RECT::default();
        // SAFETY: our own window; a back buffer made and freed here, so the
        // window never flickers.
        unsafe {
            GetClientRect(self.hwnd, &mut rc);
            let (pw, ph) = (rc.right.max(1), rc.bottom.max(1));
            let mem = CreateCompatibleDC(hdc);
            let bmp = CreateCompatibleBitmap(hdc, pw, ph);
            let old = SelectObject(mem, bmp);
            let k = self.k;
            let (w, h) = (pw as f32 / k, ph as f32 / k);
            let mut hits = Vec::new();
            let mut fields = Vec::new();
            if let Some(c) = Canvas::on_hdc(mem, &self.fonts) {
                c.scale(k);
                c.gradient(RectF::new(0.0, 0.0, w, h), BG, BG2);
                let first = b(&self.snap, "firstRun");
                let left = if first { 0.0 } else { RAIL_W };
                // Room for the red bar while video is shown.
                let bar = if self.showing.is_empty() || first {
                    0.0
                } else {
                    44.0
                };
                // Then an amber one while files wait, on every other page.
                let ask = if self.waits_here() { 44.0 } else { 0.0 };
                let (red, bar) = (bar, bar + ask);
                let clip = RectF::new(left, bar, w - left, h - bar);
                let mut ctx = Ctx {
                    c: &c,
                    draw: true,
                    icons: &self.icons,
                    mouse: self.mouse,
                    clip,
                    focused: self.focused_field(),
                    pinned: self.pinned.as_deref(),
                    hits: Vec::new(),
                    fields: Vec::new(),
                    drops: Vec::new(),
                    bubble: None,
                    asks_at: None,
                };
                let report = self.report.clone();
                let view = View {
                    s: &self.snap,
                    levels: &self.levels,
                    setup: &self.setup,
                    files_problem: &self.files_problem,
                    confirm: self.confirm.as_deref(),
                    ask_key: self.ask_key,
                    show_address: self.show_address,
                    show_report: self.show_report,
                    report: &report,
                    copied: self.copied.map(|(k, _)| k),
                    addr_err: &self.addr_err,
                    away_err: &self.away_err,
                    tray_on: self.tray_on,
                };
                c.clip(Some(clip));
                let top = bar - self.scroll;
                let content = if first {
                    welcome(&mut ctx, &view, self.logo.as_ref(), 0.0, top, w)
                } else {
                    let x = left + 32.0;
                    let cw = (w - left - 64.0).min(900.0);
                    let y = top + 28.0;
                    let h = match self.page {
                        Page::Pcs => pcs_page(&mut ctx, &view, x, y, cw),
                        Page::Add => add_page(&mut ctx, &view, x, y, cw),
                        Page::Away => away_page(&mut ctx, &view, x, y, cw),
                        Page::Settings => settings_page(&mut ctx, &view, x, y, cw),
                    };
                    bar + h + 28.0
                };
                c.clip(None);
                if ask > 0.0 {
                    ctx.clip = RectF::new(0.0, 0.0, w, h);
                    c.fill_rect(RectF::new(left, red, w - left, ask), 0x29ffb547);
                    c.fill_rect(RectF::new(left, bar - 1.0, w - left, 1.0), 0x80ffb547);
                    c.dot(left + 29.0, red + ask / 2.0, 5.0, WARN);
                    let answer = "Answer";
                    let bw = ctx.width(answer, 13.0, Weight::SemiBold) + 32.0;
                    ctx.line(
                        &self.waiting,
                        left + 46.0,
                        red,
                        w - left - 46.0 - bw - 30.0,
                        ask,
                        13.0,
                        Weight::SemiBold,
                        TEXT,
                        Align::Left,
                    );
                    ctx.pill(
                        answer,
                        "",
                        false,
                        w - bw - 18.0,
                        red + 7.0,
                        30.0,
                        Act::Waiting,
                    );
                }
                let bar = red;
                if bar > 0.0 {
                    ctx.clip = RectF::new(0.0, 0.0, w, h);
                    c.fill_rect(RectF::new(left, 0.0, w - left, bar), 0x29ff4f7b);
                    c.fill_rect(RectF::new(left, bar - 1.0, w - left, 1.0), 0x80ff4f7b);
                    c.dot(left + 29.0, bar / 2.0, 5.0, DANGER);
                    let stop = "Stop showing";
                    let bw = ctx.width(stop, 13.0, Weight::SemiBold) + 32.0;
                    ctx.line(
                        &showing_text(&self.snap, true),
                        left + 46.0,
                        0.0,
                        w - left - 46.0 - bw - 30.0,
                        bar,
                        13.0,
                        Weight::SemiBold,
                        TEXT,
                        Align::Left,
                    );
                    ctx.pill(stop, "", false, w - bw - 18.0, 7.0, 30.0, Act::ShowStopAll);
                }
                // A thin bar shows where the page is when it's taller than
                // the window.
                if content > h {
                    let bh = (h * h / content).max(30.0);
                    let by = (self.scroll / (content - h)) * (h - bh);
                    c.round(
                        RectF::new(w - 6.0, by + 2.0, 4.0, bh - 4.0),
                        2.0,
                        0x40ffffff,
                        0,
                        0.0,
                    );
                }
                if !first {
                    c.fill_rect(RectF::new(0.0, 0.0, RAIL_W, h), RAIL);
                    c.fill_rect(RectF::new(RAIL_W - 1.0, 0.0, 1.0, h), 0x18ffffff);
                    if let Some(p) = &self.logo {
                        c.picture(p, RectF::new((RAIL_W - 36.0) / 2.0, 12.0, 36.0, 36.0));
                    }
                    ctx.clip = RectF::new(0.0, 0.0, w, h);
                    let nav = [
                        ("pcs", "Your PCs", Page::Pcs),
                        ("add", "Add a PC", Page::Add),
                        ("away", "A PC in another home", Page::Away),
                        ("gear", "Settings", Page::Settings),
                    ];
                    for (i, (icon, label, p)) in nav.into_iter().enumerate() {
                        let r = RectF::new(10.0, 64.0 + i as f32 * 66.0, 56.0, 56.0);
                        let on = self.page == p;
                        let fill = if on {
                            0x243fe0ff
                        } else if ctx.hover(r) {
                            0x0feef0ff
                        } else {
                            0
                        };
                        if fill != 0 {
                            c.round(r, 18.0, fill, 0, 0.0);
                        }
                        if on {
                            c.round(RectF::new(0.0, r.y + 15.0, 3.0, 26.0), 1.5, ACCENT, 0, 0.0);
                        }
                        ctx.icon(
                            icon,
                            r.x + 14.0,
                            r.y + 14.0,
                            28.0,
                            if on { ACCENT } else { DIM },
                        );
                        if p == Page::Pcs && !self.waiting.is_empty() {
                            c.dot(r.x + 42.0, r.y + 15.0, 7.0, BG);
                            c.dot(r.x + 42.0, r.y + 15.0, 5.0, WARN);
                        }
                        ctx.hit(r, Act::Nav(p));
                        if ctx.hover(r) {
                            ctx.bubble = Some((r, label.to_string()));
                        }
                    }
                }
                // The open (?) explanation, or a page's name by the rail.
                if let Some((r, text)) = ctx.bubble.take() {
                    let bw = 320.0_f32.min(w - 24.0);
                    let th = c.measure_wrapped(&text, bw - 24.0, 13.0, Weight::Regular);
                    let (mut bx, mut by) = if r.x < RAIL_W && !first {
                        (r.right() + 8.0, r.y + 14.0)
                    } else {
                        (r.x - 12.0, r.bottom() + 8.0)
                    };
                    let one = c.measure(&text, 13.0, Weight::Regular) + 24.0;
                    let bw = bw.min(one + 2.0);
                    bx = bx.min(w - bw - 8.0).max(8.0);
                    if by + th + 20.0 > h - 8.0 {
                        by = r.y - th - 28.0;
                    }
                    let br = RectF::new(bx, by, bw, th + 20.0);
                    c.round(br, 10.0, 0xf2161b3a, BORDER, 1.0);
                    c.text(
                        &text,
                        RectF::new(bx + 12.0, by + 10.0, bw - 24.0, 0.0),
                        13.0,
                        Weight::Regular,
                        TEXT,
                        Align::Left,
                        true,
                    );
                }
                hits = std::mem::take(&mut ctx.hits);
                fields = std::mem::take(&mut ctx.fields);
                self.drops = std::mem::take(&mut ctx.drops);
                if self.show_asking {
                    self.show_asking = false;
                    if let Some(y) = ctx.asks_at
                        && (y < bar + 20.0 || y + 160.0 > h)
                    {
                        self.scroll += y - bar - 60.0;
                        self.invalidate();
                    }
                }
                self.content_h = content;
            }
            BitBlt(hdc, 0, 0, pw, ph, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
            self.hits = hits;
            let top = if self.showing.is_empty() { 0.0 } else { 44.0 };
            let ask = if self.waits_here() { 44.0 } else { 0.0 };
            self.place_edits(&fields, h, top + ask);
        }
        // The page got shorter than where it was scrolled to.
        let was = self.scroll;
        self.clamp_scroll();
        if self.scroll != was {
            self.invalidate();
        }
        // The page got shorter than where it was scrolled to.
        let was = self.scroll;
        self.clamp_scroll();
        if self.scroll != was {
            self.invalidate();
        }
    }

    /// Put Windows' text boxes where this frame drew their places, and
    /// hide the ones not on the page (or partly scrolled out of view).
    fn place_edits(&mut self, fields: &[(Field, RectF)], h: f32, top: f32) {
        let first = b(&self.snap, "firstRun");
        let left = if first { 0.0 } else { RAIL_W };
        for f in FIELDS {
            let want = fields
                .iter()
                .find(|(x, _)| *x == f)
                .map(|(_, r)| *r)
                .filter(|r| r.y >= top && r.bottom() <= h && r.x >= left);
            let at = want.map(|r| {
                let k = self.k;
                (
                    (r.x * k).round() as i32,
                    (r.y * k).round() as i32,
                    (r.w * k).round() as i32,
                    (r.h * k).round() as i32,
                )
            });
            let (hwnd, was) = (self.edits[f as usize].hwnd, self.edits[f as usize].at);
            if was == at {
                continue;
            }
            // SAFETY: our own text boxes.
            unsafe {
                match at {
                    Some((x, y, w, hh)) => {
                        SetWindowPos(hwnd, null_mut(), x, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE);
                        if was.is_none() {
                            ShowWindow(hwnd, SW_SHOWNA);
                            // A box hidden for a moment while typed in
                            // (the page redrawn as it changed) gets the
                            // typing back.
                            if self.refocus == Some(f) {
                                SetFocus(hwnd);
                                self.refocus = None;
                            }
                        }
                    }
                    None => {
                        if GetFocus() == hwnd {
                            SetFocus(self.hwnd);
                            self.refocus = Some(f);
                        }
                        ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
            self.edits[f as usize].at = at;
        }
    }

    fn make_fonts(&mut self) {
        // SAFETY: fonts made here and freed when replaced.
        unsafe {
            for f in [self.edit_font, self.code_font] {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
            let face = wide("Manrope");
            self.edit_font = CreateFontW(
                -(14.0 * self.k).round() as i32,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                face.as_ptr(),
            );
            self.code_font = CreateFontW(
                -(26.0 * self.k).round() as i32,
                0,
                0,
                0,
                700,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                face.as_ptr(),
            );
            for f in FIELDS {
                let font = if f == Field::Code {
                    self.code_font
                } else {
                    self.edit_font
                };
                SendMessageW(self.edit(f), WM_SETFONT, font as usize, 1);
            }
        }
        for e in &mut self.edits {
            e.at = None;
        }
    }

    fn tick(&mut self) {
        self.ticks += 1;
        self.levels = self.engine.levels();
        if self.ticks.is_multiple_of(2) {
            self.refresh();
            self.follow_video();
            self.follow_files();
            self.follow_waiting();
            if self.ticks.is_multiple_of(20) {
                self.look_for_things();
            }
            if self.login_waits && !b(&self.snap, "settingsBlocked") {
                self.sync_login();
            }
            // Task Manager doesn't say when its switch changes, so the
            // warning about it is looked at again every few seconds.
            if self.ticks.is_multiple_of(60)
                && !self.login_waits
                && b(&self.snap, "startAtLogin")
                && !b(&self.snap, "firstRun")
                && off_in_task_manager() != self.login_off
            {
                self.sync_login();
            }
            let st = sv(&self.snap, "pairState").to_string();
            // Another PC asked to pair: show where to type its code, and
            // ask for attention.
            if st == "code" && self.last_pair != "code" {
                if !b(&self.snap, "firstRun") {
                    HOLD_NAME.store(true, Ordering::Relaxed);
                    self.go(Page::Add);
                    HOLD_NAME.store(false, Ordering::Relaxed);
                }
                self.set_text(Field::Code, "");
                // SAFETY: our own window.
                unsafe {
                    // (Put away in the tray while minimized, it stays there.)
                    if IsIconic(self.hwnd) != 0 && IsWindowVisible(self.hwnd) != 0 {
                        ShowWindow(self.hwnd, SW_RESTORE);
                    }
                    FlashWindow(self.hwnd, 1);
                    if IsWindowVisible(self.hwnd) == 0 {
                        self.tray_notice(
                            "Another PC wants to pair",
                            "Click Lantern Link's icon here to type the code it shows.",
                        );
                    }
                }
                self.paint_now();
                self.focus(Field::Code);
            }
            self.last_pair = st;
            // Names shown in the boxes follow the saved one, but never
            // while being typed in.
            let name = sv(&self.snap, "name").to_string();
            for (i, f) in [Field::WelcomeName, Field::SettingsName]
                .into_iter()
                .enumerate()
            {
                if !self.name_edited[i] && self.focused_field() != Some(f) {
                    self.set_text(f, &name);
                }
            }
            if self.show_report && self.report_at.elapsed() > Duration::from_secs(1) {
                self.report = self
                    .call("reportText", json!([]))
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                self.report_at = Instant::now();
            }
            if self
                .copied
                .is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(2))
            {
                self.copied = None;
            }
        }
        // SAFETY: plain questions about our own window.
        let shown = unsafe { IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0 };
        if shown {
            self.invalidate();
        }
    }

    fn clamp_scroll(&mut self) {
        let mut rc = RECT::default();
        // SAFETY: our own window.
        unsafe { GetClientRect(self.hwnd, &mut rc) };
        let h = rc.bottom as f32 / self.k;
        self.scroll = self.scroll.min((self.content_h - h).max(0.0)).max(0.0);
    }
}

/// Text boxes pass Enter to the window (Connect, Pair), and don't beep.
/// The text on the clipboard.
fn pasted(owner: HWND) -> Option<String> {
    // SAFETY: the clipboard's documented use: its block is only read, within
    // its size, while the clipboard is open.
    unsafe {
        if OpenClipboard(owner) == 0 {
            return None;
        }
        let mem = GetClipboardData(13);
        let mut text = None;
        if !mem.is_null() {
            let p = GlobalLock(mem) as *const u16;
            if !p.is_null() {
                let all = std::slice::from_raw_parts(p, GlobalSize(mem) / 2);
                let end = all.iter().position(|c| *c == 0).unwrap_or(all.len());
                text = Some(String::from_utf16_lossy(&all[..end]));
                GlobalUnlock(mem);
            }
        }
        CloseClipboard();
        text
    }
}

unsafe extern "system" fn edit_proc(h: HWND, m: u32, w: usize, l: isize) -> isize {
    // SAFETY: the old procedure was kept in the box's user data.
    unsafe {
        let old: WNDPROC = std::mem::transmute(GetWindowLongPtrW(h, GWLP_USERDATA));
        if m == WM_KEYDOWN && w == VK_RETURN {
            PostMessageW(GetParent(h), WM_APP_ENTER, GetDlgCtrlID(h) as usize, 0);
            return 0;
        }
        if m == WM_CHAR && (w == 13 || w == 10) {
            return 0;
        }
        // The other window shows the code as "123 456", and it's sent that
        // way in a chat: a box for six digits wouldn't take it.
        if m == WM_PASTE
            && GetDlgCtrlID(h) as usize == EDIT_IDS + Field::Code as usize
            && let Some(code) = pasted(h).and_then(|t| crate::convert::pasted_code(&t))
        {
            SendMessageW(h, EM_SETSEL, 0, -1);
            SendMessageW(h, EM_REPLACESEL, 1, wide(&code).as_ptr() as isize);
            return 0;
        }
        CallWindowProcW(old, h, m, w, l)
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, m: u32, w: usize, l: isize) -> isize {
    // SAFETY: the App lives in the window's user data from WM_CREATE until
    // WM_DESTROY; messages come on this one thread.
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
        if p.is_null() {
            return DefWindowProcW(hwnd, m, w, l);
        }
        let app = &mut *p;
        match m {
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                app.paint(dc);
                EndPaint(hwnd, &ps);
                0
            }
            WM_ERASEBKGND => 1,
            WM_SIZE => {
                if w == SIZE_MINIMIZED && app.tray_on && b(&app.snap, "minimizeToTray") {
                    app.hide_to_tray();
                    return 0;
                }
                app.clamp_scroll();
                app.invalidate();
                0
            }
            WM_TIMER => {
                app.tick();
                0
            }
            // Back from another program, typing goes on in the same box:
            // Windows itself hands the keyboard to the window only.
            WM_ACTIVATE => {
                if w & 0xffff == 0 {
                    let f = GetFocus();
                    app.typed_in = if !f.is_null() && GetParent(f) == hwnd {
                        f
                    } else {
                        null_mut()
                    };
                }
                DefWindowProcW(hwnd, m, w, l)
            }
            WM_SETFOCUS => {
                let f = std::mem::replace(&mut app.typed_in, null_mut());
                if !f.is_null() && IsWindowVisible(f) != 0 {
                    SetFocus(f);
                }
                0
            }
            WM_GETMINMAXINFO => {
                let mm = &mut *(l as *mut MINMAXINFO);
                // (Never more than the screen has: at 250 % that's less.)
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.size = size_of::<MONITORINFO>() as u32;
                let known = GetMonitorInfoW(MonitorFromWindow(hwnd, 2), (&raw mut mi).cast()) != 0;
                let most = |all: i32| if known { all } else { i32::MAX };
                mm.min_track = POINT {
                    x: ((640.0 * app.k) as i32).min(most(mi.work.right - mi.work.left)),
                    y: ((480.0 * app.k) as i32).min(most(mi.work.bottom - mi.work.top)),
                };
                0
            }
            WM_DPICHANGED => {
                app.k = lo(w) as f32 / 96.0;
                let r = &*(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                app.make_fonts();
                app.invalidate();
                0
            }
            WM_MOUSEMOVE => {
                let (x, y) = mouse_xy(l);
                app.mouse = (x / app.k, y / app.k);
                if !app.tracking {
                    let mut t = TRACKMOUSEEVENT {
                        size: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        flags: 2,
                        hwnd,
                        hover_time: 0,
                    };
                    TrackMouseEvent(&mut t);
                    app.tracking = true;
                }
                app.invalidate();
                0
            }
            WM_MOUSELEAVE => {
                app.tracking = false;
                app.mouse = (-1.0, -1.0);
                app.invalidate();
                0
            }
            WM_LBUTTONDOWN => {
                let (x, y) = mouse_xy(l);
                let (x, y) = (x / app.k, y / app.k);
                if app.settling(x, y) {
                    app.down = None;
                    return 0;
                }
                app.down = app
                    .hits
                    .iter()
                    .rev()
                    .find(|(r, _)| r.contains(x, y))
                    .map(|(r, _)| *r);
                if app.down.is_none() {
                    app.pinned = None;
                    SetFocus(hwnd);
                    app.invalidate();
                }
                0
            }
            WM_LBUTTONUP => {
                let (x, y) = mouse_xy(l);
                let (x, y) = (x / app.k, y / app.k);
                let hit = app
                    .hits
                    .iter()
                    .rev()
                    .find(|(r, _)| r.contains(x, y))
                    .cloned();
                if let (Some((r, a)), Some(d)) = (hit, app.down.take())
                    && r == d
                {
                    app.act(a, r);
                }
                0
            }
            WM_MOUSEWHEEL => {
                let delta = hi(w) as i16 as f32 / 120.0;
                app.scroll -= delta * 60.0;
                app.clamp_scroll();
                app.invalidate();
                0
            }
            WM_SETCURSOR if lo(l as usize) == 1 && w as HWND == hwnd => {
                let (x, y) = app.mouse;
                let over = app.hits.iter().any(|(r, _)| r.contains(x, y));
                SetCursor(LoadCursorW(
                    null_mut(),
                    if over { IDC_HAND } else { IDC_ARROW },
                ));
                1
            }
            WM_CTLCOLOREDIT => {
                SetTextColor(w as H, colorref(TEXT));
                SetBkColor(w as H, colorref(FIELD));
                app.edit_brush as isize
            }
            WM_COMMAND => {
                let id = lo(w) as usize;
                let code = hi(w);
                if (100..105).contains(&id) {
                    let f = FIELDS[id - EDIT_IDS];
                    match code {
                        EN_CHANGE if !app.quiet => {
                            match f {
                                Field::WelcomeName => app.name_edited[0] = true,
                                Field::SettingsName => app.name_edited[1] = true,
                                // All six digits typed: try the code.
                                Field::Code if app.get_text(f).len() == 6 => {
                                    app.act(Act::Submit, RectF::default())
                                }
                                _ => {}
                            }
                        }
                        EN_KILLFOCUS => {
                            // Half-typed when another program or a pairing
                            // question comes in between: not saved yet.
                            let held = HOLD_NAME.load(Ordering::Relaxed) || GetFocus().is_null();
                            if (f == Field::WelcomeName || f == Field::SettingsName) && !held {
                                app.commit_name(f);
                            }
                            app.invalidate();
                        }
                        EN_SETFOCUS => app.invalidate(),
                        _ => {}
                    }
                }
                0
            }
            WM_APP_ENTER => {
                let f = FIELDS.get(w.wrapping_sub(100)).copied();
                match f {
                    Some(Field::Address) => app.act(Act::Connect, RectF::default()),
                    Some(Field::Theirs) => app.act(Act::ConnectTheirs, RectF::default()),
                    Some(Field::Code) => app.act(Act::Submit, RectF::default()),
                    Some(f @ (Field::WelcomeName | Field::SettingsName)) => {
                        app.commit_name(f);
                        SetFocus(hwnd);
                    }
                    None => {}
                }
                0
            }
            WM_CLOSE => {
                // (A name typed before switching to another program.)
                app.commit_names();
                if app.tray_on && b(&app.snap, "closeToTray") {
                    app.hide_to_tray();
                } else {
                    DestroyWindow(hwnd);
                }
                0
            }
            WM_APP_TRAY => {
                match l as u32 {
                    WM_LBUTTONUP_ | WM_LBUTTONDBLCLK => app.show_window(),
                    // The message by the clock was pressed.
                    NIN_BALLOONUSERCLICK => {
                        app.show_window();
                        if !app.waiting.is_empty() {
                            app.open_waiting();
                        }
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => app.tray_menu(),
                    _ => {}
                }
                0
            }
            WM_APP_UNWATCH => {
                let id = app
                    .watching
                    .iter()
                    .find(|(_, (n, _))| *n == w)
                    .map(|(id, _)| id.clone());
                if let Some(id) = id {
                    app.watching.remove(&id);
                    app.act(Act::Watch(id, false), RectF::default());
                }
                0
            }
            WM_APP_PICKED => {
                app.picked();
                0
            }
            WM_DROPFILES => {
                app.dropped(w as H);
                0
            }
            WM_APP_SHOW => {
                app.show_window();
                0
            }
            // Windows shuts down or the person signs out: the program is
            // ended right after this, so the goodbyes go out now and the
            // router's opening is closed.
            WM_ENDSESSION => {
                if w != 0 {
                    app.commit_names();
                    app.engine.close();
                }
                0
            }
            WM_DESTROY => {
                app.tray_remove();
                PostQuitMessage(0);
                0
            }
            _ if m != 0 && m == app.taskbar_created => {
                app.tray_on = false;
                app.tray_add();
                0
            }
            _ => DefWindowProcW(hwnd, m, w, l),
        }
    }
}

/// The screen's scale for this window (1.0 at 100%).
fn window_scale(hwnd: HWND) -> f32 {
    // SAFETY: GetDpiForWindow is looked up, since Windows before 10 lacks it.
    unsafe {
        let user = LoadLibraryW(wide("user32.dll").as_ptr());
        let f = GetProcAddress(user, c"GetDpiForWindow".as_ptr().cast());
        let dpi = if f.is_null() {
            let dc = GetDC(null_mut());
            let d = GetDeviceCaps(dc, 88);
            ReleaseDC(null_mut(), dc);
            d as u32
        } else {
            let f: extern "system" fn(HWND) -> u32 = std::mem::transmute(f);
            f(hwnd)
        };
        if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
    }
}

fn fail(text: &str) -> i32 {
    let t = wide(text);
    let c = wide("Lantern Link");
    // SAFETY: a plain message box.
    unsafe { MessageBoxW(null_mut(), t.as_ptr(), c.as_ptr(), 0x10) };
    1
}

/// What to do when the router says no.
const SILENT: &str = "Lantern Link asked for a way in, but no router answered. A VPN on this PC often causes that, since this PC can't reach your own router through it. Without a VPN: turn on UPnP in your router's settings, or let port 47801 (UDP) through to this PC by hand. Only one of the two PCs needs to be reachable, so if the other home's router opens the way in, you can connect to them below.";
const REFUSED: &str = "To fix it, turn on UPnP in your router's settings, or let port 47801 (UDP) through to this PC by hand. Only one of the two PCs needs to be reachable, so if the other home's router opens the way in, you can connect to them below.";

/// Where a window of size `want` at (`x`, `y`) goes so it fits in `area`.
fn fit(x: i32, y: i32, want: (i32, i32), area: Option<&RECT>) -> (i32, i32, i32, i32) {
    let Some(a) = area else {
        return (x, y, want.0, want.1);
    };
    let w = want.0.min(a.right - a.left);
    let h = want.1.min(a.bottom - a.top);
    (
        x.min(a.right - w).max(a.left),
        y.min(a.bottom - h).max(a.top),
        w,
        h,
    )
}

/// Whether the person switched Lantern Link off under Startup apps in Task
/// Manager. Windows keeps that apart from the entry itself: twelve bytes, the
/// first one odd for "off".
fn off_in_task_manager() -> bool {
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
    let name = wide("Lantern Link");
    let mut data = [0u8; 16];
    let mut size = data.len() as u32;
    // SAFETY: a read of the user's own key into a buffer of the size given.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_BINARY,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    r == 0 && size > 0 && data[0] & 1 == 1
}

/// Whether a program runs from Windows' temporary folder, as one opened from
/// inside a .zip does.
fn in_temp(exe: &std::path::Path) -> bool {
    let full = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.into());
    full(exe).starts_with(full(&std::env::temp_dir()))
}

/// Lantern Link for Windows: one copy at a time, the engine, the window.
pub fn run() -> i32 {
    let class = wide(CLASS);
    // SAFETY: plain Win32 start-up on the main thread.
    unsafe {
        // A second copy brings the first one forward and ends. One that has
        // no window is starting, or was just quit and is still closing the
        // router's opening: then this one waits a moment and tries again.
        let since = std::time::Instant::now();
        loop {
            let mutex = CreateMutexW(null(), 0, wide("Local\\LanternLinkForWindows").as_ptr());
            if mutex.is_null() || GetLastError() != 183 {
                break;
            }
            let other = FindWindowW(class.as_ptr(), null());
            if !other.is_null() {
                let mut r = 0usize;
                // The first copy may be hidden in the tray: it shows itself.
                AllowSetForegroundWindow(-1);
                SendMessageTimeoutW(other, WM_APP_SHOW, 0, 0, 2, 1000, &mut r);
                return 0;
            }
            if since.elapsed() > std::time::Duration::from_secs(15) {
                return 0;
            }
            CloseHandle(mutex);
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        if !gdip::startup() {
            return fail("Lantern Link couldn't start Windows' drawing (GDI+).");
        }
        // The edit boxes use Manrope too.
        let regular: &'static [u8] =
            include_bytes!("../../../app/qml/LanternLink/fonts/Manrope-Regular.ttf");
        let bold: &'static [u8] =
            include_bytes!("../../../app/qml/LanternLink/fonts/Manrope-Bold.ttf");
        for f in [regular, bold] {
            let mut n = 0u32;
            AddFontMemResourceEx(f.as_ptr().cast(), f.len() as u32, null_mut(), &mut n);
        }
    }

    let engine = Engine::start(options());
    let minimized = std::env::args().any(|a| a == "--minimized");

    // SAFETY: as above.
    unsafe {
        let inst = GetModuleHandleW(null());
        let logo = Picture::from_png(include_bytes!(
            "../../../app/qml/LanternLink/images/lantern-link-256.png"
        ));
        // The icon built into the program (resource 1), else one from the logo.
        let mut icon = LoadIconW(inst, 1);
        if icon.is_null() {
            icon = logo.as_ref().map(|p| p.icon()).unwrap_or(null_mut());
        }
        // The tray's small size (16 at 100%), drawn from the icon's own
        // small picture rather than shrunk.
        let small = LoadImageW(inst, 1, 1, GetSystemMetrics(49), GetSystemMetrics(50), 0);
        let tray_icon = if small.is_null() { icon } else { small };
        let icon_showing = Picture::from_png(include_bytes!(
            "../../../app/qml/LanternLink/images/lantern-link-showing-64.png"
        ))
        .map(|p| p.icon())
        .unwrap_or(tray_icon);
        let icon_waiting = Picture::from_png(include_bytes!(
            "../../../app/qml/LanternLink/images/lantern-link-waiting-64.png"
        ))
        .map(|p| p.icon())
        .unwrap_or(tray_icon);
        let wc = WNDCLASSEXW {
            size: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            proc_: wnd_proc,
            cls_extra: 0,
            wnd_extra: 0,
            instance: inst,
            icon,
            cursor: LoadCursorW(null_mut(), IDC_ARROW),
            background: null_mut(),
            menu_name: null(),
            class_name: class.as_ptr(),
            icon_sm: icon,
        };
        RegisterClassExW(&wc);
        let title = wide("Lantern Link");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1000,
            720,
            null_mut(),
            null_mut(),
            inst,
            null_mut(),
        );
        if hwnd.is_null() {
            return fail("Lantern Link couldn't open its window.");
        }
        let k = window_scale(hwnd);
        // No bigger than the screen it's on, and all of it there.
        let mut at = RECT::default();
        GetWindowRect(hwnd, &mut at);
        let mut mi = MONITORINFO {
            size: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let known = GetMonitorInfoW(MonitorFromWindow(hwnd, 2), (&raw mut mi).cast()) != 0;
        let want = ((1000.0 * k) as i32, (720.0 * k) as i32);
        let (x, y, w, h) = fit(at.left, at.top, want, known.then_some(&mi.work));
        SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        // A dark title bar, in the rail's color where Windows allows it.
        let dark: i32 = 1;
        DwmSetWindowAttribute(hwnd, 20, (&dark as *const i32).cast(), 4);
        DwmSetWindowAttribute(hwnd, 19, (&dark as *const i32).cast(), 4);
        let caption: u32 = colorref(RAIL);
        DwmSetWindowAttribute(hwnd, 35, (&caption as *const u32).cast(), 4);

        let edit_class = wide("EDIT");
        let cues = [
            "Lantern PC",
            "Lantern PC",
            "for example 192.168.0.42",
            "their address",
            "6 digits",
        ];
        let mut edits = Vec::new();
        for (i, f) in FIELDS.iter().enumerate() {
            let style = WS_CHILD
                | WS_TABSTOP
                | ES_AUTOHSCROLL
                | if *f == Field::Code {
                    ES_NUMBER | ES_CENTER
                } else {
                    0
                };
            let e = CreateWindowExW(
                0,
                edit_class.as_ptr(),
                null(),
                style,
                0,
                0,
                10,
                10,
                hwnd,
                (EDIT_IDS + i) as H,
                inst,
                null_mut(),
            );
            let limit = match f {
                Field::WelcomeName | Field::SettingsName => 40,
                Field::Code => 6,
                _ => 255,
            };
            SendMessageW(e, EM_SETLIMITTEXT, limit, 0);
            let cue = wide(cues[i]);
            SendMessageW(e, EM_SETCUEBANNER, 0, cue.as_ptr() as isize);
            let old = SetWindowLongPtrW(e, GWLP_WNDPROC, edit_proc as *const () as usize as isize);
            SetWindowLongPtrW(e, GWLP_USERDATA, old);
            edits.push(EditBox { hwnd: e, at: None });
        }

        let fonts = Fonts::load();
        let mut app = Box::new(App {
            snap: engine.snapshot(),
            levels: json!({}),
            engine,
            fonts,
            logo,
            icons: icons::all(),
            hwnd,
            k,
            page: Page::Pcs,
            scroll: 0.0,
            content_h: 0.0,
            hits: Vec::new(),
            down: None,
            mouse: (-1.0, -1.0),
            tracking: false,
            pinned: None,
            confirm: None,
            ask_key: false,
            show_address: false,
            show_report: false,
            report: String::new(),
            report_at: Instant::now(),
            copied: None,
            addr_err: String::new(),
            away_err: String::new(),
            last_pair: "idle".into(),
            refocus: None,
            icon: tray_icon,
            tray_on: false,
            told_tray: false,
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            edits,
            edit_font: null_mut(),
            code_font: null_mut(),
            edit_brush: CreateSolidBrush(colorref(FIELD)),
            quiet: false,
            login_waits: false,
            login_off: false,
            typed_in: null_mut(),
            name_edited: [false; 2],
            ticks: 0,
            setup: Setup::default(),
            watching: HashMap::new(),
            numbers: 0,
            icon_showing,
            showing: String::new(),
            icon_waiting,
            waiting: String::new(),
            waiting_since: Instant::now(),
            waiting_said: 0,
            show_asking: false,
            said: HashMap::new(),
            told: HashMap::new(),
            drops: Vec::new(),
            files_problem: Default::default(),
            files_said: HashMap::new(),
            files_later: HashMap::new(),
            files_moved: None,
        });
        app.make_fonts();
        let name = sv(&app.snap, "name").to_string();
        app.set_text(Field::WelcomeName, &name);
        app.set_text(Field::SettingsName, &name);
        // Keep the login entry pointing at this copy (it may have moved).
        app.sync_login();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut *app as *mut App as isize);
        SetTimer(hwnd, 1, TICK_MS, null());
        files_part::DragAcceptFiles(hwnd, 1);
        app.tray_add();
        // Started with Windows: just the tray icon, or minimized where the
        // tray isn't there.
        if !minimized {
            ShowWindow(hwnd, SW_SHOWNORMAL);
        } else if !app.tray_on {
            ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        // Dropping the app stops the engine, which closes the router's
        // opening and Link's port.
        drop(app);
        msg.wparam as i32
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn LoadIconW(inst: H, id: usize) -> H;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn GetCursorPos(p: *mut POINT) -> i32;
    fn AllowSetForegroundWindow(pid: i32) -> i32;
    fn LoadImageW(inst: H, name: usize, kind: u32, w: i32, h: i32, flags: u32) -> H;
    fn GetSystemMetrics(i: i32) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(msg: u32, data: *const NOTIFYICONDATAW) -> i32;
    fn ShellExecuteW(
        owner: HWND,
        verb: *const u16,
        file: *const u16,
        args: *const u16,
        dir: *const u16,
        show: i32,
    ) -> H;
}

/// This program, for "Check for updates".
static PROGRAM: crate::app_update::Program = crate::app_update::Program {
    package: "lantern-link",
    repo: "Fett-Ohart/Lantern-Link",
    tag: "windows-v",
    version: env!("CARGO_PKG_VERSION"),
};

/// Open one of our own web pages in the person's browser.
fn open_page(hwnd: HWND, page: &'static str) {
    let (verb, page) = (wide("open"), wide(page));
    // SAFETY: both texts outlive the call.
    unsafe {
        ShellExecuteW(hwnd, verb.as_ptr(), page.as_ptr(), null_mut(), null_mut(), 1);
    }
}

/// FLASHWINFO.
#[repr(C)]
struct FLASHWINFO {
    size: u32,
    hwnd: HWND,
    flags: u32,
    count: u32,
    timeout: u32,
}

/// NOTIFYICONDATAW, Windows Vista and newer layout.
#[repr(C)]
struct NOTIFYICONDATAW {
    size: u32,
    hwnd: HWND,
    id: u32,
    flags: u32,
    callback: u32,
    icon: H,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    timeout_or_version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: [u8; 16],
    balloon_icon: H,
}

/// Text into a fixed Windows text field, cut to fit, always ended.
fn copy_wide(dst: &mut [u16], text: &str) {
    let w: Vec<u16> = text.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

/// The engine's settings for this PC: the same as the Linux app's, with
/// Windows' own sound.
fn options() -> Options {
    let dir = config_dir();
    let key = dir.as_ref().map(|d| d.join("link-key"));
    Options {
        bind: format!("0.0.0.0:{HOME_PORT}"),
        find_at: vec![SocketAddr::from(([255, 255, 255, 255], HOME_PORT))],
        dir,
        make_lock: Box::new(move || {
            let path = key
                .as_ref()
                .ok_or_else(|| "Lantern Link couldn't find your settings folder.".to_string())?;
            lantern_lock::key_file::load_or_make(path)
                .map(|l| Box::new(l) as Box<dyn lantern_link::lock::Lock>)
                .map_err(|e| {
                    if e.kind() == std::io::ErrorKind::InvalidData {
                        "This PC's Link key is damaged, so Lantern Link isn't connecting. Nothing was sent. A new key fixes it, but you'll need to pair your PCs again.".to_string()
                    } else {
                        "Lantern Link couldn't read or save this PC's key in your settings folder, so it isn't connecting. Nothing was sent. Check that your drive has free space.".to_string()
                    }
                })
        }),
        video: crate::video_win::system(),
        sound: SoundSystem::windows(),
        router: RouterLook::Home,
        router_port: HOME_PORT,
        plat: "windows",
    }
}
