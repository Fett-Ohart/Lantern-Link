// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Screens and windows on X11 desktops whose own sharing dialog can't do it
//! (Linux Mint's Cinnamon, say). Written from the X libraries' public
//! documentation; they're opened while the app runs, so nothing here is
//! needed on a desktop without X11.
//!
//! Pictures are read through shared memory, compared with the last one, and
//! only handed on when something changed. A window is read from its own
//! picture (the Composite extension), so windows on top of it never show.

use crate::video::Thing;
use crate::video_linux::thing;
use lantern_video::live::{Eye, Look, OpenEye, Taken, Trouble};
use lantern_video::pixels::Format;
use std::cell::Cell;
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type Display = c_void;
type Window = c_ulong;

#[repr(C)]
struct XImage {
    width: c_int,
    height: c_int,
    xoffset: c_int,
    format: c_int,
    data: *mut c_char,
    byte_order: c_int,
    bitmap_unit: c_int,
    bitmap_bit_order: c_int,
    bitmap_pad: c_int,
    depth: c_int,
    bytes_per_line: c_int,
    bits_per_pixel: c_int,
    red_mask: c_ulong,
    green_mask: c_ulong,
    blue_mask: c_ulong,
    obdata: *mut c_void,
    create: *const c_void,
    destroy: Option<unsafe extern "C" fn(*mut XImage) -> c_int>,
    rest: [*const c_void; 4],
}

#[repr(C)]
struct ShmInfo {
    seg: c_ulong,
    id: c_int,
    at: *mut c_char,
    read_only: c_int,
}

#[repr(C)]
struct Attributes {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    border: c_int,
    depth: c_int,
    visual: *mut c_void,
    root: Window,
    class: c_int,
    gravity: [c_int; 2],
    backing_store: c_int,
    backing: [c_ulong; 2],
    save_under: c_int,
    colormap: c_ulong,
    map_installed: c_int,
    map_state: c_int,
    masks: [c_long; 3],
    override_redirect: c_int,
    screen: *mut c_void,
}

#[repr(C)]
struct Monitor {
    name: c_ulong,
    primary: c_int,
    automatic: c_int,
    outputs: c_int,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    mm: [c_int; 2],
    list: *mut c_void,
}

#[repr(C)]
struct CursorImage {
    x: i16,
    y: i16,
    width: u16,
    height: u16,
    xhot: u16,
    yhot: u16,
    serial: c_ulong,
    pixels: *mut c_ulong,
    atom: c_ulong,
    name: *const c_char,
}

type ErrorHandler = Option<unsafe extern "C" fn(*mut Display, *mut c_void) -> c_int>;

macro_rules! library {
    ($($lib:literal { $($name:ident: fn($($t:ty),*) $(-> $r:ty)?;)* })*) => {
        #[allow(non_snake_case)]
        struct Api { $($($name: unsafe extern "C" fn($($t),*) $(-> $r)?,)*)* }
        impl Api {
            #[allow(non_snake_case)]
            fn load() -> Option<Api> {
                $(
                    // SAFETY: a system library opened by name; never closed.
                    let lib = unsafe { dlopen($lib.as_ptr(), 2) };
                    if lib.is_null() { return None; }
                    $(
                        // SAFETY: a live library and a C string.
                        let $name = unsafe { dlsym(lib, CString::new(stringify!($name)).ok()?.as_ptr()) };
                        if $name.is_null() { return None; }
                    )*
                )*
                Some(Api { $($(
                    // SAFETY: the function's own signature, from its documentation.
                    $name: unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($t),*) $(-> $r)?>($name) },
                )*)* })
            }
        }
    };
}

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
    fn shmget(key: c_int, size: usize, flags: c_int) -> c_int;
    fn shmat(id: c_int, at: *const c_void, flags: c_int) -> *mut c_void;
    fn shmdt(at: *const c_void) -> c_int;
    fn shmctl(id: c_int, cmd: c_int, buf: *mut c_void) -> c_int;
}

library! {
    c"libX11.so.6" {
        XInitThreads: fn() -> c_int;
        XOpenDisplay: fn(*const c_char) -> *mut Display;
        XCloseDisplay: fn(*mut Display) -> c_int;
        XDefaultRootWindow: fn(*mut Display) -> Window;
        XSetErrorHandler: fn(ErrorHandler) -> ErrorHandler;
        XSync: fn(*mut Display, c_int) -> c_int;
        XFree: fn(*mut c_void) -> c_int;
        XInternAtom: fn(*mut Display, *const c_char, c_int) -> c_ulong;
        XGetAtomName: fn(*mut Display, c_ulong) -> *mut c_char;
        XGetWindowProperty: fn(*mut Display, Window, c_ulong, c_long, c_long, c_int, c_ulong, *mut c_ulong, *mut c_int, *mut c_ulong, *mut c_ulong, *mut *mut u8) -> c_int;
        XGetWindowAttributes: fn(*mut Display, Window, *mut Attributes) -> c_int;
        XTranslateCoordinates: fn(*mut Display, Window, Window, c_int, c_int, *mut c_int, *mut c_int, *mut Window) -> c_int;
        XFreePixmap: fn(*mut Display, c_ulong) -> c_int;
        XQueryExtension: fn(*mut Display, *const c_char, *mut c_int, *mut c_int, *mut c_int) -> c_int;
    }
    c"libXext.so.6" {
        XShmQueryExtension: fn(*mut Display) -> c_int;
        XShmCreateImage: fn(*mut Display, *mut c_void, c_uint, c_int, *mut c_char, *mut ShmInfo, c_uint, c_uint) -> *mut XImage;
        XShmAttach: fn(*mut Display, *mut ShmInfo) -> c_int;
        XShmDetach: fn(*mut Display, *mut ShmInfo) -> c_int;
        XShmGetImage: fn(*mut Display, c_ulong, *mut XImage, c_int, c_int, c_ulong) -> c_int;
    }
    c"libXrandr.so.2" {
        XRRGetMonitors: fn(*mut Display, Window, c_int, *mut c_int) -> *mut Monitor;
        XRRFreeMonitors: fn(*mut Monitor);
    }
    c"libXcomposite.so.1" {
        XCompositeQueryVersion: fn(*mut Display, *mut c_int, *mut c_int) -> c_int;
        XCompositeRedirectWindow: fn(*mut Display, Window, c_int);
        XCompositeUnredirectWindow: fn(*mut Display, Window, c_int);
        XCompositeNameWindowPixmap: fn(*mut Display, Window) -> c_ulong;
    }
    c"libXfixes.so.3" {
        XFixesQueryVersion: fn(*mut Display, *mut c_int, *mut c_int) -> c_int;
        XFixesGetCursorImage: fn(*mut Display) -> *mut CursorImage;
    }
}

/// The libraries, with our error handler set once.
fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        let a = Api::load()?;
        // SAFETY: plain calls. The handler outlives the program, and passes
        // on errors that aren't about our own connections.
        unsafe {
            let old = (a.XSetErrorHandler)(Some(on_error));
            *BEFORE.lock().unwrap_or_else(|e| e.into_inner()) = old;
        }
        Some(a)
    })
    .as_ref()
}

/// Get Xlib ready for use from several threads. Call at the very start,
/// before anything else (Qt) uses it.
pub fn prepare() {
    if std::env::var_os("DISPLAY").is_some()
        && let Some(a) = api()
    {
        // SAFETY: allowed any time, meant to be the first call.
        unsafe { (a.XInitThreads)() };
    }
}

static BEFORE: Mutex<ErrorHandler> = Mutex::new(None);
/// Our own connections, by address.
static OURS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

thread_local! {
    /// An X error came in on this thread since the last look. Xlib calls the
    /// handler on the thread that reads its answers: our own.
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "C" fn on_error(d: *mut Display, e: *mut c_void) -> c_int {
    if OURS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&(d as usize))
    {
        FAILED.with(|f| f.set(true));
        return 0;
    }
    let before = *BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    match before {
        // SAFETY: the handler that was there before, with its own arguments.
        Some(h) => unsafe { h(d, e) },
        None => 0,
    }
}

/// A connection of our own to the X server.
struct Server {
    a: &'static Api,
    d: *mut Display,
    root: Window,
}

impl Drop for Server {
    fn drop(&mut self) {
        // SAFETY: our own connection, closed once.
        unsafe { (self.a.XCloseDisplay)(self.d) };
        OURS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|x| *x != self.d as usize);
    }
}

impl Server {
    fn open() -> Option<Server> {
        std::env::var_os("DISPLAY")?;
        let a = api()?;
        // SAFETY: the usual way to connect; the rest only with a connection.
        unsafe {
            let d = (a.XOpenDisplay)(std::ptr::null());
            if d.is_null() {
                return None;
            }
            OURS.lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(d as usize);
            Some(Server {
                a,
                d,
                root: (a.XDefaultRootWindow)(d),
            })
        }
    }

    /// Whether everything asked so far went well.
    fn fine(&self) -> bool {
        // SAFETY: our own connection.
        unsafe { (self.a.XSync)(self.d, 0) };
        !FAILED.with(|f| f.replace(false))
    }

    fn atom(&self, name: &CStr) -> c_ulong {
        // SAFETY: our own connection and a C string.
        unsafe { (self.a.XInternAtom)(self.d, name.as_ptr(), 0) }
    }

    /// A window's property as numbers (32-bit ones) or bytes.
    fn property(&self, w: Window, name: &CStr) -> (Vec<c_ulong>, Vec<u8>) {
        let (mut kind, mut format, mut n, mut left, mut data) = (0, 0, 0, 0, std::ptr::null_mut());
        // SAFETY: our own connection; Xlib fills in the rest. A 32-bit
        // property comes as an array of longs.
        unsafe {
            let r = (self.a.XGetWindowProperty)(
                self.d,
                w,
                self.atom(name),
                0,
                4096,
                0,
                0,
                &mut kind,
                &mut format,
                &mut n,
                &mut left,
                &mut data,
            );
            if r != 0 || data.is_null() {
                return Default::default();
            }
            let out = match format {
                32 => (
                    std::slice::from_raw_parts(data as *const c_ulong, n as usize).to_vec(),
                    Vec::new(),
                ),
                8 => (
                    Vec::new(),
                    std::slice::from_raw_parts(data, n as usize).to_vec(),
                ),
                _ => Default::default(),
            };
            (self.a.XFree)(data as *mut c_void);
            out
        }
    }

    fn attributes(&self, w: Window) -> Option<Attributes> {
        // SAFETY: plain numbers and pointers; filled in below.
        let mut at: Attributes = unsafe { std::mem::zeroed() };
        // SAFETY: our own connection and struct.
        let r = unsafe { (self.a.XGetWindowAttributes)(self.d, w, &mut at) };
        (r != 0).then_some(at)
    }

    /// Each monitor: its name, and where it is.
    fn monitors(&self) -> Vec<(String, [c_int; 4])> {
        let all = self.monitors_and_main().into_iter();
        all.map(|(name, at, _)| (name, at)).collect()
    }

    /// Their names, where they are, and which is the main one.
    fn monitors_and_main(&self) -> Vec<(String, [c_int; 4], bool)> {
        let mut n = 0;
        let mut out = Vec::new();
        // SAFETY: our own connection; the list is freed after use.
        unsafe {
            let m = (self.a.XRRGetMonitors)(self.d, self.root, 1, &mut n);
            if m.is_null() {
                return out;
            }
            for m in std::slice::from_raw_parts(m, n.max(0) as usize) {
                let name = (self.a.XGetAtomName)(self.d, m.name);
                if name.is_null() {
                    continue;
                }
                out.push((
                    CStr::from_ptr(name).to_string_lossy().into_owned(),
                    [m.x, m.y, m.width, m.height],
                    m.primary != 0,
                ));
                (self.a.XFree)(name as *mut c_void);
            }
            (self.a.XRRFreeMonitors)(m);
        }
        out
    }

    fn on_wayland(&self) -> bool {
        let (mut a, mut b, mut c) = (0, 0, 0);
        // SAFETY: our own connection and three numbers to fill in.
        let there = unsafe {
            (self.a.XQueryExtension)(self.d, c"XWAYLAND".as_ptr(), &mut a, &mut b, &mut c)
        };
        there != 0
            || self
                .monitors()
                .iter()
                .any(|(n, _)| n.starts_with("XWAYLAND"))
    }

    /// Tells a window apart from another program's that got its number after
    /// it was closed: made from its program's number and kind.
    fn owner(&self, w: Window) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        self.property(w, c"_NET_WM_PID").0.hash(&mut h);
        self.property(w, c"WM_CLASS").1.hash(&mut h);
        h.finish()
    }

    fn windows(&self) -> Vec<Thing> {
        let me = std::process::id() as c_ulong;
        let skip = self.atom(c"_NET_WM_STATE_SKIP_TASKBAR");
        let (list, _) = self.property(self.root, c"_NET_CLIENT_LIST");
        let mut out = Vec::new();
        for w in list.into_iter().take(200) {
            if self.property(w, c"_NET_WM_PID").0.first() == Some(&me)
                || self.property(w, c"_NET_WM_STATE").0.contains(&skip)
            {
                continue;
            }
            let mut name = self.property(w, c"_NET_WM_NAME").1;
            if name.is_empty() {
                name = self.property(w, c"WM_NAME").1;
            }
            // Minimized windows have no picture to show.
            if self.attributes(w).is_none_or(|a| a.map_state != 2) {
                continue;
            }
            out.push(thing(
                format!("x11w:{w}:{:x}", self.owner(w)),
                &String::from_utf8_lossy(&name),
                "A window with no name",
            ));
        }
        self.fine();
        out
    }
}

fn names(all: &[(String, [c_int; 4])]) -> Vec<String> {
    let mut n: Vec<_> = all.iter().map(|(n, _)| n.clone()).collect();
    n.sort();
    n
}

/// The screens and windows there now. None on a Wayland desktop: its X
/// server only knows X11 apps, and its screens are black.
pub fn list() -> (Vec<Thing>, Vec<Thing>) {
    let Some(s) = Server::open().filter(|s| !s.on_wayland()) else {
        return Default::default();
    };
    let m = s.monitors_and_main();
    let at: Vec<_> = m.iter().map(|(_, at, main)| (*at, *main)).collect();
    let screens = m
        .iter()
        .zip(lantern_video::live::screen_names(&at))
        .map(|((name, ..), label)| thing(format!("x11s:{name}"), &label, "Screen"))
        .collect();
    (screens, s.windows())
}

/// Shared memory the X server draws pictures into.
struct Room {
    a: &'static Api,
    d: *mut Display,
    image: *mut XImage,
    shm: Box<ShmInfo>,
}

impl Drop for Room {
    fn drop(&mut self) {
        // SAFETY: made by `Room::new`, given back once. The image's data is
        // the shared memory, so it's taken out before the image is freed.
        unsafe {
            (self.a.XShmDetach)(self.d, &mut *self.shm);
            (self.a.XSync)(self.d, 0);
            (*self.image).data = std::ptr::null_mut();
            if let Some(free) = (*self.image).destroy {
                free(self.image);
            }
            shmdt(self.shm.at as *const c_void);
        }
    }
}

impl Room {
    fn new(s: &Server, at: &Attributes, w: usize, h: usize) -> Option<Room> {
        let mut shm = Box::new(ShmInfo {
            seg: 0,
            id: -1,
            at: std::ptr::null_mut(),
            read_only: 0,
        });
        // SAFETY: the documented steps for a shared picture, each checked.
        unsafe {
            let image = (s.a.XShmCreateImage)(
                s.d,
                at.visual,
                at.depth as c_uint,
                2,
                std::ptr::null_mut(),
                &mut *shm,
                w as c_uint,
                h as c_uint,
            );
            if image.is_null() {
                return None;
            }
            let free = |image: *mut XImage| {
                if let Some(f) = (*image).destroy {
                    f(image);
                }
            };
            let size = (*image).bytes_per_line as usize * h;
            // Only this account can open it.
            shm.id = shmget(0, size, 0o1000 | 0o600);
            if shm.id < 0 {
                free(image);
                return None;
            }
            let p = shmat(shm.id, std::ptr::null(), 0);
            if p as isize == -1 {
                shmctl(shm.id, 0, std::ptr::null_mut());
                free(image);
                return None;
            }
            shm.at = p as *mut c_char;
            (*image).data = shm.at;
            (s.a.XShmAttach)(s.d, &mut *shm);
            let ok = s.fine();
            // Gone by itself once both sides let go, even after a crash.
            shmctl(shm.id, 0, std::ptr::null_mut());
            if !ok {
                (*image).data = std::ptr::null_mut();
                free(image);
                shmdt(p);
                return None;
            }
            Some(Room {
                a: s.a,
                d: s.d,
                image,
                shm,
            })
        }
    }
}

enum Target {
    Monitor {
        name: String,
        place: [c_int; 4],
        /// The names of all there were.
        all: Vec<String>,
    },
    Window {
        id: Window,
        pixmap: c_ulong,
    },
}

/// After this many pictures refused in a row, it isn't going to work.
const REFUSED: u32 = 120;

struct Screen {
    // Before the server, so it's given back while still connected.
    room: Option<Room>,
    s: Server,
    target: Target,
    size: (usize, usize),
    last: Vec<u8>,
    /// Pictures refused in a row.
    refused: u32,
    /// It ended because the screens were changed around.
    changed: bool,
    /// It's a window, and minimized.
    hidden: bool,
    /// The shadow a window draws around itself (left, right, top, bottom),
    /// which isn't shown, and when it was last asked for.
    shadow: [usize; 4],
    asked: Option<Instant>,
}

// SAFETY: the connection is only used by the one thread that holds this.
unsafe impl Send for Screen {}

impl Drop for Screen {
    fn drop(&mut self) {
        self.room = None;
        if let Target::Window { id, pixmap } = self.target {
            // SAFETY: our own connection and pixmap.
            unsafe {
                if pixmap != 0 {
                    (self.s.a.XFreePixmap)(self.s.d, pixmap);
                }
                (self.s.a.XCompositeUnredirectWindow)(self.s.d, id, 0);
            }
            self.s.fine();
        }
    }
}

impl Screen {
    fn open(id: &str) -> Option<Screen> {
        let s = Server::open()?;
        FAILED.with(|f| f.set(false));
        let (mut major, mut minor) = (0, 4);
        // SAFETY: our own connection.
        unsafe {
            if (s.a.XShmQueryExtension)(s.d) == 0 {
                return None;
            }
            (s.a.XFixesQueryVersion)(s.d, &mut major, &mut minor);
        }
        let target = if let Some(name) = id.strip_prefix("x11s:") {
            let all = s.monitors();
            let place = all.iter().find(|(n, _)| n == name)?.1;
            Target::Monitor {
                name: name.into(),
                place,
                all: names(&all),
            }
        } else {
            let (id, owner) = id.strip_prefix("x11w:")?.split_once(':')?;
            let id: Window = id.parse().ok()?;
            s.attributes(id)?;
            if u64::from_str_radix(owner, 16).ok()? != s.owner(id) {
                return None;
            }
            // SAFETY: our own connection.
            unsafe {
                if (s.a.XCompositeQueryVersion)(s.d, &mut major, &mut minor) == 0 {
                    return None;
                }
                (s.a.XCompositeRedirectWindow)(s.d, id, 0);
            }
            Target::Window { id, pixmap: 0 }
        };
        let mut out = Screen {
            room: None,
            s,
            target,
            size: (0, 0),
            last: Vec::new(),
            refused: 0,
            changed: false,
            hidden: false,
            shadow: [0; 4],
            asked: None,
        };
        out.s.fine();
        // Once, so what can't be read at all is known now.
        out.ready().then_some(out)
    }

    /// Make room for the picture at the size it has now. False when what's
    /// shown has gone.
    fn ready(&mut self) -> bool {
        match &mut self.target {
            Target::Monitor { name, place, all } => {
                // Asked for every picture: with several screens, a change
                // could put another one where this one was. Then it stops.
                // Only another size, as games ask for, is fine.
                let there = self.s.monitors();
                let now = there.iter().find(|(n, _)| n == name).map(|(_, p)| *p);
                let same = |p: &[c_int; 4]| {
                    p == place
                        || (names(&there) == *all && (all.len() == 1 || p[..2] == place[..2]))
                };
                let Some(now) = now.filter(same) else {
                    self.changed = true;
                    return false;
                };
                if self.room.is_none() || now != *place {
                    *place = now;
                    self.room = None;
                    self.size = (now[2].max(0) as usize, now[3].max(0) as usize);
                    let Some(at) = self.s.attributes(self.s.root) else {
                        return false;
                    };
                    self.room = Room::new(&self.s, &at, self.size.0, self.size.1);
                }
                self.room.is_some()
            }
            Target::Window { id, pixmap } => {
                let Some(at) = self.s.attributes(*id) else {
                    self.s.fine();
                    return false;
                };
                // Minimized: keep showing the last picture.
                self.hidden = at.map_state != 2;
                if self.hidden {
                    self.room = None;
                    return true;
                }
                let size = (at.width.max(0) as usize, at.height.max(0) as usize);
                if size != self.size || self.asked.is_none_or(|t| t.elapsed().as_secs() > 0) {
                    self.asked = Some(Instant::now());
                    let edge = self.s.property(*id, c"_GTK_FRAME_EXTENTS").0;
                    self.shadow = match edge[..] {
                        [l, r, t, b]
                            if l.max(r) < 500
                                && t.max(b) < 500
                                && (l + r) as usize + 16 < size.0
                                && (t + b) as usize + 16 < size.1 =>
                        {
                            [l, r, t, b].map(|n| n as usize)
                        }
                        _ => [0; 4],
                    };
                }
                if self.room.is_none() || size != self.size {
                    self.room = None;
                    self.size = size;
                    // SAFETY: our own connection and pixmap.
                    unsafe {
                        if *pixmap != 0 {
                            (self.s.a.XFreePixmap)(self.s.d, *pixmap);
                        }
                        *pixmap = (self.s.a.XCompositeNameWindowPixmap)(self.s.d, *id);
                    }
                    if !self.s.fine() {
                        // Between two sizes: next time.
                        *pixmap = 0;
                        return true;
                    }
                    self.room = Room::new(&self.s, &at, size.0, size.1);
                }
                true
            }
        }
    }

    /// Where the picture's corner is on the whole desktop.
    fn corner(&self) -> (c_int, c_int) {
        match &self.target {
            Target::Monitor { place, .. } => (place[0], place[1]),
            Target::Window { id, .. } => {
                let (mut x, mut y, mut child) = (0, 0, 0);
                // SAFETY: our own connection.
                unsafe {
                    (self.s.a.XTranslateCoordinates)(
                        self.s.d,
                        *id,
                        self.s.root,
                        0,
                        0,
                        &mut x,
                        &mut y,
                        &mut child,
                    )
                };
                (x + self.shadow[0] as c_int, y + self.shadow[2] as c_int)
            }
        }
    }

    /// Draw the mouse pointer into the picture, as the desktop does.
    fn pointer(&self, out: &mut [u8], w: usize, h: usize) {
        // SAFETY: our own connection; freed below.
        let c = unsafe { (self.s.a.XFixesGetCursorImage)(self.s.d) };
        if c.is_null() {
            return;
        }
        let (cx, cy) = self.corner();
        // SAFETY: Xlib gave width * height pixels, one in each long.
        unsafe {
            let i = &*c;
            let px = std::slice::from_raw_parts(i.pixels, i.width as usize * i.height as usize);
            let (x0, y0) = (
                i.x as c_int - i.xhot as c_int - cx,
                i.y as c_int - i.yhot as c_int - cy,
            );
            // Only while it points inside.
            let (tx, ty) = (i.x as c_int - cx, i.y as c_int - cy);
            if tx >= 0 && ty >= 0 && (tx as usize) < w && (ty as usize) < h {
                blend(out, w, h, px, i.width as usize, (x0, y0));
            }
            (self.s.a.XFree)(c as *mut c_void);
        }
    }
}

/// Lay a picture with see-through parts (already mixed with black, as X
/// gives it) over another.
fn blend(out: &mut [u8], w: usize, h: usize, px: &[c_ulong], cw: usize, at: (c_int, c_int)) {
    if cw == 0 {
        return;
    }
    for (y, row) in px.chunks_exact(cw).enumerate() {
        let y = y as c_int + at.1;
        if y < 0 || y as usize >= h {
            continue;
        }
        for (x, p) in row.iter().enumerate() {
            let x = x as c_int + at.0;
            if x < 0 || x as usize >= w {
                continue;
            }
            let alpha = (p >> 24 & 255) as u32;
            let o = &mut out[(y as usize * w + x as usize) * 4..][..3];
            for (i, o) in o.iter_mut().enumerate() {
                let c = (p >> (8 * i) & 255) as u32;
                *o = (c + *o as u32 * (255 - alpha) / 255).min(255) as u8;
            }
        }
    }
}

impl Eye for Screen {
    fn rest(&mut self, wait: Duration) -> bool {
        // Only asks whether it's there; no picture is read.
        std::thread::sleep(wait);
        self.ready()
    }

    fn look(&mut self, out: &mut Taken, wait: Duration) -> Look {
        // X11 has no pictures of its own accord: take one when it's time.
        std::thread::sleep(wait);
        if !self.ready() {
            return Look::Gone;
        }
        let Some(room) = &self.room else {
            return Look::Same;
        };
        let (w, h) = self.size;
        let (drawable, x, y) = match &self.target {
            Target::Monitor { place, .. } => (self.s.root, place[0], place[1]),
            Target::Window { pixmap, .. } => (*pixmap, 0, 0),
        };
        // SAFETY: our own connection and picture.
        let got = unsafe { (self.s.a.XShmGetImage)(self.s.d, drawable, room.image, x, y, !0) };
        if !self.s.fine() || got == 0 {
            // Its size changed just now, or it's going: looked at again next
            // time, when `ready` knows which.
            self.room = None;
            self.refused += 1;
            return if self.refused > REFUSED {
                Look::Gone
            } else {
                Look::Same
            };
        }
        self.refused = 0;
        // Still the same screen in the same place? Else what was just read
        // may be another one's, and is dropped.
        let place = self.corner();
        if matches!(self.target, Target::Monitor { .. }) {
            if !self.ready() {
                return Look::Gone;
            }
            if self.corner() != place || self.size != (w, h) {
                return Look::Same;
            }
        }
        let Some(room) = &self.room else {
            return Look::Same;
        };
        // SAFETY: a live image.
        let (stride, bits, red) = unsafe {
            (
                (*room.image).bytes_per_line as usize,
                (*room.image).bits_per_pixel,
                (*room.image).red_mask,
            )
        };
        if bits != 32 || w < 2 || h < 2 {
            return Look::Gone;
        }
        // SAFETY: the shared memory holds `h` rows of `stride` bytes.
        let src = unsafe { std::slice::from_raw_parts(room.shm.at as *const u8, stride * h) };
        let mut now = std::mem::take(&mut out.data);
        // Told apart from the last picture after the pointer is drawn in.
        self.last.clear();
        self.last.extend_from_slice(&now);
        now.clear();
        let [l, r, t, b] = self.shadow;
        let (all, w, h) = (h, w - l - r, h - t - b);
        for row in src.chunks_exact(stride).take(all - b).skip(t) {
            now.extend_from_slice(&row[l * 4..][..w * 4]);
        }
        self.pointer(&mut now, w, h);
        let same = now == self.last && (out.w, out.h) == (w, h);
        *out = Taken {
            format: Some(if red == 0xff {
                Format::Rgbx
            } else {
                Format::Bgrx
            }),
            w,
            h,
            stride: w * 4,
            data: now,
            at_us: 0,
        };
        if same { Look::Same } else { Look::New }
    }

    fn hidden(&self) -> bool {
        self.hidden
    }

    fn why(&self) -> Option<String> {
        self.changed.then(|| {
            "Your screens were changed around, so the video stopped. Press Show a screen to go on."
                .into()
        })
    }
}

pub fn open(id: &str) -> OpenEye {
    let id = id.to_string();
    Box::new(move |_| match Screen::open(&id) {
        Some(s) => Ok(Box::new(s) as Box<dyn Eye>),
        None => Err(Trouble::Why(
            if id.starts_with("x11w:") {
                "That window isn't there any more. Pick it again."
            } else {
                "That screen can't be shown. Pick it again."
            }
            .into(),
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_is_laid_over_the_picture_and_never_outside() {
        let mut out = vec![100u8; 4 * 4 * 4];
        // Two by two: solid red, see-through, half white (mixed with
        // black), solid blue.
        let px = [0xFFFF_0000, 0, 0x8080_8080, 0xFF00_00FF];
        blend(&mut out, 4, 4, &px, 2, (1, 1));
        let at = |o: &[u8], x: usize, y: usize| {
            [
                o[(y * 4 + x) * 4],
                o[(y * 4 + x) * 4 + 1],
                o[(y * 4 + x) * 4 + 2],
            ]
        };
        assert_eq!(at(&out, 1, 1), [0, 0, 255]);
        assert_eq!(at(&out, 2, 1), [100, 100, 100]);
        assert_eq!(at(&out, 1, 2), [177, 177, 177]);
        assert_eq!(at(&out, 2, 2), [255, 0, 0]);
        for p in [(-1, -1), (3, 3), (-9, 0), (0, 99)] {
            blend(&mut out, 4, 4, &px, 2, p);
        }
        blend(&mut out, 4, 4, &[], 0, (0, 0));
    }

    #[test]
    fn made_up_ids_open_nothing() {
        for id in [
            "",
            "x11s:",
            "x11s:nothing",
            "x11w:",
            "x11w:0",
            "x11w:99999999",
            "x11w:-1",
            "/dev/video0",
        ] {
            let no = std::sync::atomic::AtomicBool::new(false);
            assert!(open(id)(&no).is_err(), "{id}");
        }
    }

    /// On a pretend screen: `xvfb-run cargo test -p lantern-link-app
    /// real_screen -- --ignored`. Needs a way to draw on it, so it draws
    /// with `xsetroot`-like calls of its own.
    #[test]
    #[ignore]
    fn a_real_screen_is_read() {
        let (screens, _) = list();
        assert_eq!(screens.len(), 1, "{screens:?}");
        assert!(screens[0].label.starts_with("Your screen, "));
        let no = std::sync::atomic::AtomicBool::new(false);
        let mut eye = open(&screens[0].id)(&no).unwrap();
        let mut t = Taken::default();
        assert_eq!(eye.look(&mut t, Duration::ZERO), Look::New);
        assert!(t.w >= 640 && t.data.len() == t.w * t.h * 4);
        assert_eq!(eye.look(&mut t, Duration::from_millis(5)), Look::Same);
    }

    /// Needs `tests/helpers/xwin.c` running on that screen: a blue window
    /// with a moving yellow square, partly under a green one; halfway it
    /// grows, then it closes.
    #[test]
    #[ignore]
    fn a_real_window_is_read_without_what_covers_it() {
        let (_, windows) = list();
        let w = windows
            .iter()
            .find(|w| w.label == "Test window")
            .expect("the test window");
        let no = std::sync::atomic::AtomicBool::new(false);
        let mut eye = open(&w.id)(&no).unwrap();
        let mut t = Taken::default();
        let (mut new, mut sizes) = (0, Vec::new());
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < end);
            match eye.look(&mut t, Duration::from_millis(10)) {
                Look::Gone => break,
                Look::Same => continue,
                Look::New => {}
            }
            new += 1;
            if sizes.last() != Some(&(t.w, t.h)) {
                sizes.push((t.w, t.h));
            }
            // Where the green window lies over it: still blue or yellow.
            let p = &t.data[(150 * t.w + 100) * 4..][..3];
            assert_ne!(p, [0, 255, 0], "the window on top shows");
        }
        assert!(new > 100, "{new}");
        assert_eq!(sizes, [(400, 300), (500, 360)]);
    }

    /// Needs `tests/helpers/xshadow.c` running on that screen: a green window
    /// with a black shadow, which is minimized after a while.
    #[test]
    #[ignore]
    fn a_windows_shadow_isnt_shown_and_minimized_is_noticed() {
        let mut t = Taken::default();
        let no = std::sync::atomic::AtomicBool::new(false);
        let one = list().1.into_iter().find(|w| w.label == "Shadow").unwrap();
        let mut eye = open(&one.id)(&no).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        let mut got = 0;
        while !eye.hidden() {
            assert!(Instant::now() < end);
            if eye.look(&mut t, Duration::from_millis(5)) == Look::New {
                got += 1;
                assert_eq!((t.w, t.h), (300, 200));
                assert_eq!(t.data[..3], [0, 255, 0], "no black corner");
                assert_eq!(t.data[t.data.len() - 4..][..3], [0, 255, 0]);
            }
        }
        assert!(got > 0);
        assert_eq!(eye.look(&mut t, Duration::ZERO), Look::Same);
    }

    /// Needs `tests/helpers/xmon.c` running on that screen: LEFT gets
    /// smaller, then it goes away and RIGHT takes its place.
    #[test]
    #[ignore]
    fn another_screen_is_never_shown_when_they_change() {
        let mut t = Taken::default();
        let no = std::sync::atomic::AtomicBool::new(false);
        let mut eye = open("x11s:LEFT")(&no).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        let (mut got, mut sizes) = (0, Vec::new());
        loop {
            assert!(Instant::now() < end);
            match eye.look(&mut t, Duration::ZERO) {
                Look::Gone => break,
                Look::Same | Look::New => got += 1,
            }
            if sizes.last() != Some(&(t.w, t.h)) {
                sizes.push((t.w, t.h));
            }
            let p = &t.data[(200 * t.w + 300) * 4..][..3];
            assert_eq!(p, [255, 0, 0], "only the blue one");
        }
        assert!(got > 100, "{got}");
        assert_eq!(sizes, [(600, 400), (400, 300)]);
        assert!(eye.why().unwrap().contains("changed around"));
    }
}
