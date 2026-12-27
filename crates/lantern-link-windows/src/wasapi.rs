// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Windows' own sound system (WASAPI), reached through its system calls
//! directly, so no outside library or driver is needed:
//! - "loopback" recording: a copy of what an output plays;
//! - one app's sound, or everything except Lantern Link's own, through
//!   Windows 10 (version 2004) and newer's per-app loopback;
//! - a microphone, only when one is picked to send;
//! - playing received sound on an output;
//! - the list of outputs, microphones and apps playing sound.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use crate::convert::{Format, SampleKind};
use crate::sound::{app_known, app_path, same_app};
use std::ffi::c_void;
use std::ptr::null_mut;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid(u32, u16, u16, [u8; 8]);

const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid(
    0xBCDE0395,
    0xE52F,
    0x467C,
    [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
);
const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid(
    0xA95664D2,
    0x9614,
    0x4F35,
    [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
);
const IID_IAUDIO_CLIENT: Guid = Guid(
    0x1CB9AD4C,
    0xDBFA,
    0x4C32,
    [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
);
const IID_IAUDIO_RENDER_CLIENT: Guid = Guid(
    0xF294ACFC,
    0x3146,
    0x4483,
    [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2],
);
const IID_IAUDIO_SESSION_MANAGER2: Guid = Guid(
    0x77AA99A0,
    0x1BD6,
    0x484F,
    [0x8B, 0xC7, 0x2C, 0x65, 0x4C, 0x9A, 0x9B, 0x6F],
);
const IID_IAUDIO_SESSION_CONTROL2: Guid = Guid(
    0xBFB7FF88,
    0x7239,
    0x4FC9,
    [0x8F, 0xA2, 0x07, 0xC9, 0x50, 0xBE, 0x9C, 0x6D],
);
const IID_IUNKNOWN: Guid = Guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IACTIVATE_COMPLETION_HANDLER: Guid = Guid(
    0x41D949AB,
    0x9862,
    0x444A,
    [0x80, 0xF6, 0xC2, 0x61, 0x33, 0x4D, 0xA5, 0xEB],
);
const IID_IAGILE_OBJECT: Guid = Guid(
    0x94EA2B94,
    0xE9CC,
    0x49E0,
    [0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90],
);
const IID_IAUDIO_CAPTURE_CLIENT: Guid = Guid(
    0xC8ADBD64,
    0xE71E,
    0x48A0,
    [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
);
const SUBTYPE_FLOAT: Guid = Guid(
    0x00000003,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
);
const SUBTYPE_PCM: Guid = Guid(
    0x00000001,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
);

#[repr(C)]
struct PropertyKey {
    fmtid: Guid,
    pid: u32,
}
const PKEY_DEVICE_FRIENDLY_NAME: PropertyKey = PropertyKey {
    fmtid: Guid(
        0xA45C254E,
        0xDF1C,
        0x4EFD,
        [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    ),
    pid: 14,
};

const CLSCTX_ALL: u32 = 0x17;
const E_RENDER: u32 = 0;
/// Recording devices: a microphone, only when one is picked to send. (The
/// developers' Wine check build also records the default one in place of
/// loopback, which Wine 9 doesn't have.)
const E_CAPTURE: u32 = 1;
const E_CONSOLE: u32 = 0;
const DEVICE_STATE_ACTIVE: u32 = 1;
const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
const AUDCLNT_STREAMFLAGS_EVENTCALLBACK: u32 = 0x0004_0000;
const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;
const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const VT_LPWSTR: u16 = 31;

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: *mut c_void,
        ctx: u32,
        iid: *const Guid,
        out: *mut *mut c_void,
    ) -> i32;
    fn CoTaskMemFree(p: *mut c_void);
    fn PropVariantClear(p: *mut c_void) -> i32;
}

/// A COM object pointer. Its first field points at its table of functions.
struct Com(*mut c_void);

impl Com {
    /// The `n`th function in the object's table.
    unsafe fn f(&self, n: usize) -> *const c_void {
        // SAFETY: the caller names a slot that exists for this interface.
        unsafe { *(*(self.0 as *const *const *const c_void)).add(n) }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: slot 2 of every COM interface is Release.
            unsafe {
                let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(self.f(2));
                release(self.0);
            }
        }
    }
}

// Each object is made and used on one sound thread only.
unsafe impl Send for Com {}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(attrs: *mut c_void, manual: i32, initial: i32, name: *const u16)
    -> *mut c_void;
    fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
    fn CloseHandle(h: *mut c_void) -> i32;
    fn FileTimeToLocalFileTime(utc: *const u64, here: *mut u64) -> i32;
    fn FileTimeToSystemTime(time: *const u64, parts: *mut u16) -> i32;
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn GetExitCodeProcess(h: *mut c_void, code: *mut u32) -> i32;
    fn GetProcessTimes(
        h: *mut c_void,
        made: *mut u64,
        ended: *mut u64,
        kernel: *mut u64,
        user: *mut u64,
    ) -> i32;
    fn QueryFullProcessImageNameW(
        p: *mut c_void,
        flags: u32,
        name: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
    fn Process32FirstW(snap: *mut c_void, entry: *mut ProcessEntry) -> i32;
    fn Process32NextW(snap: *mut c_void, entry: *mut ProcessEntry) -> i32;
}

/// A Windows event, closed when dropped.
struct Event(*mut c_void);
unsafe impl Send for Event {}
impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: a handle from CreateEventW, closed once.
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn hr(code: i32, what: &str) -> Result<(), String> {
    if code < 0 {
        Err(format!(
            "{what} failed (Windows code 0x{:08X})",
            code as u32
        ))
    } else {
        Ok(())
    }
}

/// Start COM on this thread (once per thread).
pub fn com_init() {
    // SAFETY: plain call; "already started" answers are fine.
    unsafe {
        CoInitializeEx(null_mut(), 0);
    }
}

fn enumerator() -> Result<Com, String> {
    let mut p = null_mut();
    // SAFETY: standard object creation with matching ids.
    hr(
        unsafe {
            CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut p,
            )
        },
        "Opening the sound device list",
    )?;
    Ok(Com(p))
}

fn wide_to_string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    // SAFETY: Windows gives a zero-ended wide string.
    unsafe {
        while *p.add(n) != 0 && n < 4096 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

fn device_name(dev: &Com) -> String {
    // SAFETY: IMMDevice::OpenPropertyStore (slot 4), IPropertyStore::GetValue (slot 5).
    unsafe {
        let open: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(dev.f(4));
        let mut store = null_mut();
        if open(dev.0, 0, &mut store) < 0 || store.is_null() {
            return "(no name)".into();
        }
        let store = Com(store);
        let get: unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut c_void) -> i32 =
            std::mem::transmute(store.f(5));
        let mut pv = [0u64; 3];
        let mut name = "(no name)".to_string();
        if get(store.0, &PKEY_DEVICE_FRIENDLY_NAME, pv.as_mut_ptr().cast()) >= 0
            && (pv[0] & 0xFFFF) as u16 == VT_LPWSTR
        {
            name = wide_to_string(pv[1] as *const u16);
        }
        PropVariantClear(pv.as_mut_ptr().cast());
        name
    }
}

fn device_id(dev: &Com) -> String {
    // SAFETY: IMMDevice::GetId (slot 5); the string is freed with CoTaskMemFree.
    unsafe {
        let get: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
            std::mem::transmute(dev.f(5));
        let mut p = null_mut();
        if get(dev.0, &mut p) < 0 {
            return String::new();
        }
        let s = wide_to_string(p);
        CoTaskMemFree(p.cast());
        s
    }
}

/// The outputs (speakers, headsets) that are on, as (name, Windows' id).
pub fn outputs() -> Result<Vec<(String, String)>, String> {
    devices(E_RENDER)
}

fn devices(flow: u32) -> Result<Vec<(String, String)>, String> {
    let en = enumerator()?;
    // SAFETY: IMMDeviceEnumerator::EnumAudioEndpoints (slot 3),
    // IMMDeviceCollection::GetCount (3) and Item (4).
    unsafe {
        let enum_f: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(en.f(3));
        let mut col = null_mut();
        hr(
            enum_f(en.0, flow, DEVICE_STATE_ACTIVE, &mut col),
            "Listing sound devices",
        )?;
        let col = Com(col);
        let count_f: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
            std::mem::transmute(col.f(3));
        let item_f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(col.f(4));
        let mut n = 0;
        hr(count_f(col.0, &mut n), "Counting sound outputs")?;
        let mut out = Vec::new();
        for i in 0..n {
            let mut d = null_mut();
            if item_f(col.0, i, &mut d) >= 0 && !d.is_null() {
                let d = Com(d);
                let id = device_id(&d);
                // Without one it can't be told from the default.
                if !id.is_empty() {
                    out.push((device_name(&d), id));
                }
            }
        }
        Ok(out)
    }
}

/// What to record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A copy of what an output plays: its Windows id, or "" for the default.
    Output(String),
    /// A microphone, by its Windows id.
    Mic(String),
    /// One app, and the programs it started.
    App(u32),
    /// Everything this PC plays except one app and the programs it started
    /// (Lantern Link itself, so sound it plays isn't sent back).
    AllBut(u32),
}

/// A running recording.
pub struct Capture {
    _dev: Option<Com>,
    client: Com,
    capture: Com,
    /// Per-app recordings say when sound is ready instead of being asked.
    event: Option<Event>,
    pub format: Format,
    pub name: String,
}

/// The first test's name for it.
pub type Loopback = Capture;

type Fn0 = unsafe extern "system" fn(*mut c_void) -> i32;

unsafe fn get_device(en: &Com, flow: u32, id: &str) -> Result<Com, String> {
    let mut dev = null_mut();
    // SAFETY: IMMDeviceEnumerator 4 GetDefaultAudioEndpoint, 5 GetDevice.
    unsafe {
        if id.is_empty() {
            let def: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(en.f(4));
            hr(
                def(en.0, flow, E_CONSOLE, &mut dev),
                "Finding the default sound device",
            )?;
        } else {
            let w = wide(id);
            let get: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> i32 =
                std::mem::transmute(en.f(5));
            hr(get(en.0, w.as_ptr(), &mut dev), "Opening that sound device")?;
        }
    }
    if dev.is_null() {
        return Err("Windows found no such sound device".into());
    }
    Ok(Com(dev))
}

unsafe fn activate(dev: &Com, iid: &Guid) -> Result<Com, String> {
    let mut p = null_mut();
    // SAFETY: IMMDevice::Activate (slot 3).
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const Guid,
            u32,
            *mut c_void,
            *mut *mut c_void,
        ) -> i32 = std::mem::transmute(dev.f(3));
        hr(
            f(dev.0, iid, CLSCTX_ALL, null_mut(), &mut p),
            "Opening the device's sound",
        )?;
    }
    Ok(Com(p))
}

/// IAudioClient: format (owned by Windows until freed), Initialize, service, Start.
unsafe fn mix_format(client: &Com) -> Result<*mut u8, String> {
    let mut wfx: *mut u8 = null_mut();
    // SAFETY: IAudioClient::GetMixFormat (slot 8).
    unsafe {
        let mix: unsafe extern "system" fn(*mut c_void, *mut *mut u8) -> i32 =
            std::mem::transmute(client.f(8));
        hr(mix(client.0, &mut wfx), "Reading the device's sound format")?;
    }
    Ok(wfx)
}

unsafe fn init(client: &Com, flags: u32, hns: i64, wfx: *const u8) -> Result<(), String> {
    // SAFETY: IAudioClient::Initialize (slot 3), shared mode.
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            i64,
            i64,
            *const u8,
            *const Guid,
        ) -> i32 = std::mem::transmute(client.f(3));
        hr(
            f(client.0, 0, flags, hns, 0, wfx, std::ptr::null()),
            "Starting the sound stream",
        )
    }
}

unsafe fn service(client: &Com, iid: &Guid) -> Result<Com, String> {
    let mut p = null_mut();
    // SAFETY: IAudioClient::GetService (slot 14).
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
            std::mem::transmute(client.f(14));
        hr(f(client.0, iid, &mut p), "Opening the sound stream")?;
    }
    Ok(Com(p))
}

unsafe fn start(client: &Com) -> Result<(), String> {
    // SAFETY: IAudioClient::Start (slot 10).
    unsafe {
        let f: Fn0 = std::mem::transmute(client.f(10));
        hr(f(client.0), "Starting the sound stream")
    }
}

impl Capture {
    /// The output whose name contains `want` (any case), or the default
    /// output when `want` is empty (the first test's way to pick).
    pub fn open(want: &str) -> Result<Capture, String> {
        if want.is_empty() {
            return Capture::start(&Source::Output(String::new()));
        }
        let want_l = want.to_lowercase();
        let Some((_, id)) = outputs()?
            .into_iter()
            .find(|(n, _)| n.to_lowercase().contains(&want_l))
        else {
            return Err(format!(
                "No sound output has \"{want}\" in its name. Use --list to see them."
            ));
        };
        Capture::start(&Source::Output(id))
    }

    pub fn start(src: &Source) -> Result<Capture, String> {
        // Wine 9 has neither kind of loopback, so the developers' check
        // build records the default recording device for every source
        // (a pretend output's monitor, set up by the test).
        #[cfg(feature = "wine-check")]
        let src = &match src {
            Source::Mic(id) => Source::Mic(id.clone()),
            _ => Source::Mic(String::new()),
        };
        match src {
            Source::Output(id) => endpoint(E_RENDER, id, AUDCLNT_STREAMFLAGS_LOOPBACK),
            // Never the default one, which nobody picked.
            #[cfg(not(feature = "wine-check"))]
            Source::Mic(id) if id.is_empty() => Err("No microphone was picked".into()),
            Source::Mic(id) => endpoint(E_CAPTURE, id, 0),
            Source::App(pid) => process_loopback(*pid, true),
            Source::AllBut(pid) => process_loopback(*pid, false),
        }
    }

    /// Hand every waiting packet to `each(bytes, frames, silent)`.
    pub fn read(&mut self, mut each: impl FnMut(&[u8], usize, bool)) -> Result<(), String> {
        let fb = self.format.bytes_per_frame();
        if let Some(e) = &self.event {
            // SAFETY: a live event handle.
            unsafe { WaitForSingleObject(e.0, 10) };
        }
        // SAFETY: IAudioCaptureClient 5 GetNextPacketSize, 3 GetBuffer,
        // 4 ReleaseBuffer; the buffer is read only between Get and Release.
        unsafe {
            let next: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
                std::mem::transmute(self.capture.f(5));
            let get: unsafe extern "system" fn(
                *mut c_void,
                *mut *mut u8,
                *mut u32,
                *mut u32,
                *mut u64,
                *mut u64,
            ) -> i32 = std::mem::transmute(self.capture.f(3));
            let release: unsafe extern "system" fn(*mut c_void, u32) -> i32 =
                std::mem::transmute(self.capture.f(4));
            for _ in 0..64 {
                let mut n = 0;
                hr(next(self.capture.0, &mut n), "Reading the recording")?;
                if n == 0 {
                    break;
                }
                let mut data = null_mut();
                let mut frames = 0;
                let mut flags = 0;
                hr(
                    get(
                        self.capture.0,
                        &mut data,
                        &mut frames,
                        &mut flags,
                        null_mut(),
                        null_mut(),
                    ),
                    "Reading the recording",
                )?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT != 0 || data.is_null();
                if silent {
                    each(&[], frames as usize, true);
                } else {
                    each(
                        std::slice::from_raw_parts(data, frames as usize * fb),
                        frames as usize,
                        false,
                    );
                }
                release(self.capture.0, frames);
            }
        }
        Ok(())
    }
}

/// A device's own stream: a copy of an output (loopback), or a microphone.
fn endpoint(flow: u32, id: &str, flags: u32) -> Result<Capture, String> {
    let en = enumerator()?;
    // SAFETY: COM calls with their documented slots, through the helpers.
    unsafe {
        let dev = get_device(&en, flow, id)?;
        let name = device_name(&dev);
        let client = activate(&dev, &IID_IAUDIO_CLIENT)?;
        let wfx = mix_format(&client)?;
        let format = read_format(wfx);
        // 200 ms of room, in 100-nanosecond steps.
        let r = init(&client, flags, 2_000_000, wfx);
        CoTaskMemFree(wfx.cast());
        r?;
        let format =
            format.ok_or("This device uses a sound format Lantern Link doesn't read yet.")?;
        let capture = service(&client, &IID_IAUDIO_CAPTURE_CLIENT)?;
        start(&client)?;
        Ok(Capture {
            _dev: Some(dev),
            client,
            capture,
            event: None,
            format,
            name,
        })
    }
}

/// Link's own format, asked of per-app recordings (they have no format of
/// their own, so Windows converts to this): 48,000 a second, stereo, 16-bit.
const LINK_WAVE_FORMAT: [u8; 18] = {
    let mut w = [0u8; 18];
    let v: [(usize, u32, usize); 6] = [
        (0, 1, 2),
        (2, 2, 2),
        (4, 48_000, 4),
        (8, 192_000, 4),
        (12, 4, 2),
        (14, 16, 2),
    ];
    let mut i = 0;
    while i < v.len() {
        let (at, val, len) = v[i];
        let mut b = 0;
        while b < len {
            w[at + b] = (val >> (8 * b)) as u8;
            b += 1;
        }
        i += 1;
    }
    w
};

type ActivateFn = unsafe extern "system" fn(
    *const u16,
    *const Guid,
    *const c_void,
    *mut c_void,
    *mut *mut c_void,
) -> i32;

/// Whether this Windows can record everything but one app (Windows 10 May
/// 2020 update, build 19041, and newer).
pub fn leaves_apps_out() -> bool {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetNtVersionNumbers(major: *mut u32, minor: *mut u32, build: *mut u32);
    }
    let (mut major, mut minor, mut build) = (0, 0, 0);
    // SAFETY: three numbers to fill in.
    unsafe { RtlGetNtVersionNumbers(&mut major, &mut minor, &mut build) };
    new_enough(major, build) && activate_async().is_some()
}

fn new_enough(major: u32, build: u32) -> bool {
    // The top bits say what kind of build it is.
    (major, build & 0xffff) >= (10, 19041)
}

/// Windows 10's ActivateAudioInterfaceAsync, looked up while running so
/// older Windows just says per-app sound isn't there.
fn activate_async() -> Option<ActivateFn> {
    let lib = wide("mmdevapi.dll");
    // SAFETY: plain lookups; the library stays loaded for the app's life.
    unsafe {
        let m = LoadLibraryW(lib.as_ptr());
        if m.is_null() {
            return None;
        }
        let f = GetProcAddress(m, c"ActivateAudioInterfaceAsync".as_ptr().cast());
        (!f.is_null()).then(|| std::mem::transmute::<*const c_void, ActivateFn>(f))
    }
}

/// The small object Windows calls back once a per-app recording is ready.
#[repr(C)]
struct Handler {
    vtbl: *const HandlerVtbl,
    refs: std::sync::atomic::AtomicU32,
    done: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

#[repr(C)]
struct HandlerVtbl {
    qi: unsafe extern "system" fn(*mut Handler, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut Handler) -> u32,
    release: unsafe extern "system" fn(*mut Handler) -> u32,
    completed: unsafe extern "system" fn(*mut Handler, *mut c_void) -> i32,
}

fn same(a: &Guid, b: &Guid) -> bool {
    a.0 == b.0 && a.1 == b.1 && a.2 == b.2 && a.3 == b.3
}

unsafe extern "system" fn h_qi(this: *mut Handler, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    // SAFETY: Windows passes a valid id and place for the answer.
    unsafe {
        let iid = &*iid;
        if same(iid, &IID_IUNKNOWN)
            || same(iid, &IID_IACTIVATE_COMPLETION_HANDLER)
            || same(iid, &IID_IAGILE_OBJECT)
        {
            h_add_ref(this);
            *out = this.cast();
            0
        } else {
            *out = null_mut();
            0x8000_4002u32 as i32
        }
    }
}

unsafe extern "system" fn h_add_ref(this: *mut Handler) -> u32 {
    // SAFETY: `this` is a live Handler.
    unsafe {
        (*this)
            .refs
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1
    }
}

unsafe extern "system" fn h_release(this: *mut Handler) -> u32 {
    // SAFETY: `this` is a live Handler; the last release frees it once.
    unsafe {
        let left = (*this)
            .refs
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel)
            - 1;
        if left == 0 {
            drop(Box::from_raw(this));
        }
        left
    }
}

unsafe extern "system" fn h_completed(this: *mut Handler, _op: *mut c_void) -> i32 {
    // SAFETY: `this` is a live Handler.
    let done = unsafe { (*this).done.clone() };
    *done.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    done.1.notify_all();
    0
}

static HANDLER_VTBL: HandlerVtbl = HandlerVtbl {
    qi: h_qi,
    add_ref: h_add_ref,
    release: h_release,
    completed: h_completed,
};

/// One app's sound (`include`), or everything but it, through Windows'
/// per-app loopback (Windows 10 version 2004 and newer). No driver.
fn process_loopback(pid: u32, include: bool) -> Result<Capture, String> {
    let f = activate_async().ok_or("This version of Windows can't record one app's sound. Windows 10 (May 2020 update) or newer is needed.")?;
    // AUDIOCLIENT_ACTIVATION_PARAMS: process loopback, the app, include or exclude.
    let params: [u32; 3] = [1, pid, if include { 0 } else { 1 }];
    // A PROPVARIANT holding it as a blob: type 65 (VT_BLOB), size, pointer.
    let pv: [u64; 3] = [65, 12, params.as_ptr() as u64];
    let done = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let handler = Box::into_raw(Box::new(Handler {
        vtbl: &HANDLER_VTBL,
        refs: 1.into(),
        done: done.clone(),
    }));
    let path = wide("VAD\\Process_Loopback");
    let mut op = null_mut();
    // SAFETY: the documented call; the handler is a valid COM object with
    // its own count, released here once and by Windows when it's done.
    let r = unsafe {
        f(
            path.as_ptr(),
            &IID_IAUDIO_CLIENT,
            pv.as_ptr().cast(),
            handler.cast(),
            &mut op,
        )
    };
    if r < 0 {
        // SAFETY: our own reference.
        unsafe { h_release(handler) };
        return hr(r, "Asking Windows for an app's sound").map(|_| unreachable!());
    }
    let op = Com(op);
    {
        let mut ready = done.0.lock().unwrap_or_else(|e| e.into_inner());
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !*ready {
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break;
            }
            ready = done
                .1
                .wait_timeout(ready, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
    // SAFETY: our own reference, released once.
    unsafe { h_release(handler) };
    if !*done.0.lock().unwrap_or_else(|e| e.into_inner()) {
        return Err("Windows didn't answer when asked for an app's sound".into());
    }
    // SAFETY: IActivateAudioInterfaceAsyncOperation::GetActivateResult
    // (slot 3), then the IAudioClient calls through the helpers.
    unsafe {
        let get: unsafe extern "system" fn(*mut c_void, *mut i32, *mut *mut c_void) -> i32 =
            std::mem::transmute(op.f(3));
        let mut result = 0;
        let mut unk = null_mut();
        hr(get(op.0, &mut result, &mut unk), "Reading Windows' answer")?;
        hr(result, "Opening an app's sound")?;
        let unk = Com(unk);
        // What comes back is only promised to be some object.
        let ask: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
            std::mem::transmute(unk.f(0));
        let mut client = null_mut();
        hr(
            ask(unk.0, &IID_IAUDIO_CLIENT, &mut client),
            "Opening an app's sound",
        )?;
        let client = Com(client);
        init(
            &client,
            AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            2_000_000,
            LINK_WAVE_FORMAT.as_ptr(),
        )?;
        let ev = CreateEventW(null_mut(), 0, 0, std::ptr::null());
        if ev.is_null() {
            return Err("Windows couldn't make a sound event".into());
        }
        let event = Event(ev);
        let set: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32 =
            std::mem::transmute(client.f(13));
        hr(set(client.0, event.0), "Starting an app's sound")?;
        let capture = service(&client, &IID_IAUDIO_CAPTURE_CLIENT)?;
        start(&client)?;
        let format = read_format(LINK_WAVE_FORMAT.as_ptr()).ok_or("format")?;
        let name = program_path(pid).map_or("an app".into(), |p| file_name(&p).to_string());
        Ok(Capture {
            _dev: None,
            client,
            capture,
            event: Some(event),
            format,
            name,
        })
    }
}

impl Capture {
    /// For the default output: whether another one is the default now.
    pub fn moved(&self) -> bool {
        self._dev.as_ref().is_some_and(default_output_moved)
    }
}

/// Whether the default output is another one than `dev` now.
fn default_output_moved(dev: &Com) -> bool {
    enumerator()
        // SAFETY: the device list, as in `endpoint`.
        .and_then(|en| unsafe { get_device(&en, E_RENDER, "") })
        .is_ok_and(|now| device_id(&now) != device_id(dev))
}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: IAudioClient::Stop (slot 11).
        unsafe {
            let stop: Fn0 = std::mem::transmute(self.client.f(11));
            stop(self.client.0);
        }
    }
}

/// Received sound, played on an output.
pub struct Render {
    _dev: Com,
    client: Com,
    render: Com,
    pub format: Format,
    /// The most frames Windows holds for it.
    pub buffer_frames: u32,
    pub name: String,
}

impl Render {
    /// Play on the output with this Windows id, or the default one for "".
    pub fn open(id: &str) -> Result<Render, String> {
        let en = enumerator()?;
        // SAFETY: COM calls with their documented slots (IAudioClient 4
        // GetBufferSize), through the helpers.
        unsafe {
            let dev = get_device(&en, E_RENDER, id)?;
            let name = device_name(&dev);
            let client = activate(&dev, &IID_IAUDIO_CLIENT)?;
            let wfx = mix_format(&client)?;
            let format = read_format(wfx);
            // 100 ms of room.
            let r = init(&client, 0, 1_000_000, wfx);
            CoTaskMemFree(wfx.cast());
            r?;
            let format =
                format.ok_or("This output uses a sound format Lantern Link doesn't play yet.")?;
            let size: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
                std::mem::transmute(client.f(4));
            let mut buffer_frames = 0;
            hr(
                size(client.0, &mut buffer_frames),
                "Reading the output's room",
            )?;
            let render = service(&client, &IID_IAUDIO_RENDER_CLIENT)?;
            start(&client)?;
            Ok(Render {
                _dev: dev,
                client,
                render,
                format,
                buffer_frames,
                name,
            })
        }
    }

    /// For the default output: whether another one is the default now.
    pub fn moved(&self) -> bool {
        default_output_moved(&self._dev)
    }

    /// Frames still waiting to be played.
    pub fn queued(&self) -> Result<u32, String> {
        let mut n = 0;
        // SAFETY: IAudioClient::GetCurrentPadding (slot 6).
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
                std::mem::transmute(self.client.f(6));
            hr(f(self.client.0, &mut n), "Playing")?;
        }
        Ok(n)
    }

    /// Hand `frames` frames (in the output's own shape) to Windows.
    pub fn write(&mut self, bytes: &[u8], frames: u32) -> Result<(), String> {
        if frames == 0 {
            return Ok(());
        }
        let need = frames as usize * self.format.bytes_per_frame();
        if bytes.len() < need {
            return Err("short write".into());
        }
        // SAFETY: IAudioRenderClient 3 GetBuffer, 4 ReleaseBuffer; the
        // buffer holds `frames` frames between the two.
        unsafe {
            let get: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> i32 =
                std::mem::transmute(self.render.f(3));
            let rel: unsafe extern "system" fn(*mut c_void, u32, u32) -> i32 =
                std::mem::transmute(self.render.f(4));
            let mut p = null_mut();
            hr(get(self.render.0, frames, &mut p), "Playing")?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, need);
            hr(rel(self.render.0, frames, 0), "Playing")?;
        }
        Ok(())
    }
}

impl Drop for Render {
    fn drop(&mut self) {
        // SAFETY: IAudioClient::Stop (slot 11).
        unsafe {
            let stop: Fn0 = std::mem::transmute(self.client.f(11));
            stop(self.client.0);
        }
    }
}

/// The microphones (and other recording devices) that are on, as (name, Windows' id).
pub fn mics() -> Result<Vec<(String, String)>, String> {
    devices(E_CAPTURE)
}

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    base: i32,
    flags: u32,
    exe: [u16; 260],
}

/// The whole path of a program's file, or None if it can't be read.
fn program_path(pid: u32) -> Option<String> {
    // SAFETY: plain calls; the handle is closed once.
    unsafe {
        let h = OpenProcess(0x1000, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n);
        CloseHandle(h);
        (ok != 0 && n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// When a program started, to tell a parent from another program that got
/// its number later.
fn started(pid: u32) -> Option<u64> {
    // SAFETY: plain calls; the handle is closed once.
    unsafe {
        let h = OpenProcess(0x1000, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut t = [0u64; 4];
        let p = t.as_mut_ptr();
        let ok = GetProcessTimes(h, p, p.add(1), p.add(2), p.add(3));
        CloseHandle(h);
        (ok != 0).then_some(t[0])
    }
}

/// When an app started, by this PC's clock ("14:05:09"), for those whose
/// key holds it: see `key_of`.
pub fn started_at(key: &str) -> Option<String> {
    let utc: u64 = key.split_once('|')?.1.parse().ok()?;
    let (mut here, mut t) = (0u64, [0u16; 8]);
    // SAFETY: plain numbers, and room for a FILETIME and a SYSTEMTIME.
    let ok = unsafe {
        FileTimeToLocalFileTime(&utc, &mut here) != 0
            && FileTimeToSystemTime(&here, t.as_mut_ptr()) != 0
    };
    // Year, month, weekday and day come first.
    ok.then(|| format!("{:02}:{:02}:{:02}", t[4], t[5], t[6]))
}

/// The file's name in what an app is known by ("Spotify.exe").
pub fn file_name(key: &str) -> &str {
    let path = app_path(key);
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Every running program: (id, parent's id, file name).
fn processes() -> Vec<(u32, u32, String)> {
    let mut out = Vec::new();
    // SAFETY: a Toolhelp snapshot of processes (flag 2), walked and closed.
    unsafe {
        let snap = CreateToolhelp32Snapshot(2, 0);
        if snap.is_null() || snap as isize == -1 {
            return out;
        }
        let mut e: ProcessEntry = std::mem::zeroed();
        e.size = std::mem::size_of::<ProcessEntry>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let n = e.exe.iter().position(|&c| c == 0).unwrap_or(e.exe.len());
            out.push((e.pid, e.parent, String::from_utf16_lossy(&e.exe[..n])));
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// Programs that play sound for the app that started them, which is the one
/// a person knows.
const HELPERS: [&str; 1] = ["msedgewebview2.exe"];

/// The program a person would call the app: the first copy of it (a
/// browser's window, say, not the part of it that plays), or the app that
/// started a helper. None for a helper whose app isn't known.
fn app_of(
    all: &[(u32, u32, String)],
    pid: u32,
    started: &dyn Fn(u32) -> Option<u64>,
    path: &dyn Fn(u32) -> Option<String>,
) -> Option<u32> {
    let find = |pid: u32| all.iter().find(|p| p.0 == pid);
    let helper = |exe: &str| HELPERS.iter().any(|h| h.eq_ignore_ascii_case(exe));
    let mut at = find(pid)?;
    for _ in 0..32 {
        let up = find(at.1).filter(|p| {
            p.0 != at.0
                && match (started(p.0), started(at.0)) {
                    (Some(up), Some(it)) => up <= it,
                    _ => false,
                }
        });
        match up {
            Some(p) if helper(&at.2) => at = p,
            // Another program may have the same file name.
            Some(p)
                if p.2.eq_ignore_ascii_case(&at.2)
                    && match (path(p.0), path(at.0)) {
                        (Some(a), Some(b)) => same_app(&a, &b),
                        _ => true,
                    } =>
            {
                at = p
            }
            _ => break,
        }
    }
    (!helper(&at.2)).then_some(at.0)
}

/// Programs that run many different apps.
const RUNNERS: [&str; 11] = [
    "java.exe",
    "javaw.exe",
    "electron.exe",
    "node.exe",
    "dotnet.exe",
    "mshta.exe",
    "wscript.exe",
    "cscript.exe",
    "powershell.exe",
    "pwsh.exe",
    "rundll32.exe",
];

/// What a running app is known by: its file's whole path, and for those that
/// run many different ones when it started.
fn key_of(pid: u32) -> Option<String> {
    let path = program_path(pid)?;
    let name = file_name(&path).to_lowercase();
    // (Python's have a version in the name, too.)
    if RUNNERS.contains(&&name[..]) || name.starts_with("python") {
        return Some(format!("{path}|{}", started(pid)?));
    }
    Some(path)
}

/// How a copy of an app sounds: not at all, with sound open that's paused,
/// or playing now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Sound {
    None,
    Paused,
    Playing,
}

/// Of the running copies, the one to record: the only one, else the only one
/// that plays, else the only one with sound open. Otherwise it isn't known
/// which is meant.
fn which(copies: &[(u32, Sound)]) -> Option<u32> {
    if let [(one, _)] = copies {
        return Some(*one);
    }
    for s in [Sound::Playing, Sound::Paused] {
        let mut at = copies.iter().filter(|c| c.1 >= s);
        match (at.next(), at.next()) {
            (Some(one), None) => return Some(one.0),
            (None, _) => {}
            _ => return None,
        }
    }
    None
}

/// The programs that started this one: recording one of them would record
/// Lantern Link too.
fn above(all: &[(u32, u32, String)], me: u32, started: &dyn Fn(u32) -> Option<u64>) -> Vec<u32> {
    let mut out = vec![me];
    let mut at = me;
    while let Some(p) = all.iter().find(|p| p.0 == at)
        && let Some(up) = all.iter().find(|u| u.0 == p.1)
        && !out.contains(&up.0)
        && started(up.0) <= started(at)
    {
        at = up.0;
        out.push(at);
    }
    out
}

/// The running copy of an app to record. `key` is from [`sound_apps`].
fn find_app(key: &str) -> Option<u32> {
    let all = processes();
    let above = above(&all, std::process::id(), &started);
    let name = file_name(key);
    let copies: Vec<u32> = (all.iter())
        .filter(|p| p.2.eq_ignore_ascii_case(name))
        .filter(|p| app_of(&all, p.0, &started, &program_path) == Some(p.0))
        .filter(|p| key_of(p.0).is_some_and(|k| same_app(&k, key)))
        .map(|p| p.0)
        .collect();
    let sounds = if copies.len() > 1 {
        sound_programs()
    } else {
        Vec::new()
    };
    let copies: Vec<_> = (copies.iter())
        .map(|c| {
            let mine = |p: &&(u32, bool)| app_of(&all, p.0, &started, &program_path) == Some(*c);
            let s = sounds.iter().filter(mine);
            let s = s.map(|p| if p.1 { Sound::Playing } else { Sound::Paused });
            (*c, s.max().unwrap_or(Sound::None))
        })
        .collect();
    which(&copies).filter(|pid| !above.contains(pid))
}

/// A running app. While this is kept, Windows gives its number to no other
/// program, so nothing else can be recorded for it.
pub struct Running {
    pub pid: u32,
    handle: *mut c_void,
}

impl Running {
    /// The copy of the app `key` to record, or None while there's none, or
    /// it isn't known which.
    pub fn find(key: &str) -> Option<Running> {
        let r = Running::keep(find_app(key)?)?;
        // It may have been another's by the time it was kept.
        let same = key_of(r.pid).is_some_and(|k| same_app(&k, key));
        (same && r.runs()).then_some(r)
    }

    fn keep(pid: u32) -> Option<Running> {
        // SAFETY: a plain call; Drop closes it.
        let handle = unsafe { OpenProcess(0x1000, 0, pid) };
        (!handle.is_null()).then_some(Running { pid, handle })
    }

    /// Whether another copy of the app is the one to record by now: it plays
    /// and this one doesn't.
    pub fn replaced(&self, key: &str) -> bool {
        find_app(key).is_some_and(|pid| pid != self.pid)
    }

    pub fn runs(&self) -> bool {
        let mut code = 0;
        // SAFETY: our own handle. 259: still running.
        unsafe { GetExitCodeProcess(self.handle, &mut code) != 0 && code == 259 }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: closed once.
        unsafe { CloseHandle(self.handle) };
    }
}

/// The apps with sound open on any output right now, each by its file's
/// whole path, so that another program with the same file name is never
/// taken for it. Without Windows' own sounds, its desktop and Lantern Link.
pub fn sound_apps() -> Vec<String> {
    let all = processes();
    let mut out: Vec<String> = Vec::new();
    for (pid, _) in sound_programs() {
        if let Some(key) = app_of(&all, pid, &started, &program_path).and_then(key_of)
            && app_known(&key)
            && !out.iter().any(|o| same_app(o, &key))
        {
            out.push(key);
        }
    }
    out.sort_by_key(|a| (file_name(a).to_lowercase(), a.to_lowercase()));
    out
}

/// The programs with sound open on any output, by number, and whether it
/// plays now.
fn sound_programs() -> Vec<(u32, bool)> {
    let me = std::process::id();
    let mut out: Vec<(u32, bool)> = Vec::new();
    let Ok(en) = enumerator() else { return out };
    let ids: Vec<String> = devices(E_RENDER)
        .unwrap_or_default()
        .into_iter()
        .map(|(_, id)| id)
        .collect();
    for id in ids {
        // SAFETY: COM calls with their documented slots: IAudioSessionManager2
        // 5 GetSessionEnumerator; IAudioSessionEnumerator 3 GetCount,
        // 4 GetSession; IUnknown 0 QueryInterface; IAudioSessionControl 3
        // GetState; IAudioSessionControl2 14 GetProcessId, 15
        // IsSystemSoundsSession.
        unsafe {
            let Ok(dev) = get_device(&en, E_RENDER, &id) else {
                continue;
            };
            let Ok(mgr) = activate(&dev, &IID_IAUDIO_SESSION_MANAGER2) else {
                continue;
            };
            let list_f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                std::mem::transmute(mgr.f(5));
            let mut list = null_mut();
            if list_f(mgr.0, &mut list) < 0 || list.is_null() {
                continue;
            }
            let list = Com(list);
            let count_f: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(list.f(3));
            let item_f: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> i32 =
                std::mem::transmute(list.f(4));
            let mut n = 0;
            if count_f(list.0, &mut n) < 0 {
                continue;
            }
            for i in 0..n.min(256) {
                let mut c = null_mut();
                if item_f(list.0, i, &mut c) < 0 || c.is_null() {
                    continue;
                }
                let c = Com(c);
                let qi: unsafe extern "system" fn(
                    *mut c_void,
                    *const Guid,
                    *mut *mut c_void,
                ) -> i32 = std::mem::transmute(c.f(0));
                let mut c2 = null_mut();
                if qi(c.0, &IID_IAUDIO_SESSION_CONTROL2, &mut c2) < 0 || c2.is_null() {
                    continue;
                }
                let c2 = Com(c2);
                let state_f: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
                    std::mem::transmute(c2.f(3));
                let mut st = 0;
                // 2: expired (the app closed it).
                if state_f(c2.0, &mut st) >= 0 && st == 2 {
                    continue;
                }
                let sys_f: Fn0 = std::mem::transmute(c2.f(15));
                if sys_f(c2.0) == 0 {
                    continue;
                }
                let pid_f: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
                    std::mem::transmute(c2.f(14));
                let mut pid = 0;
                if pid_f(c2.0, &mut pid) < 0 || pid == 0 || pid == me {
                    continue;
                }
                // 1: active.
                match out.iter_mut().find(|p| p.0 == pid) {
                    Some(p) => p.1 |= st == 1,
                    None => out.push((pid, st == 1)),
                }
            }
        }
    }
    out
}

/// Read a WAVEFORMATEX / WAVEFORMATEXTENSIBLE (packed, so read by offset).
fn read_format(p: *const u8) -> Option<Format> {
    if p.is_null() {
        return None;
    }
    // SAFETY: Windows gave a format of at least 18 bytes, more when cbSize
    // says so.
    unsafe {
        let u16_at = |o: usize| std::ptr::read_unaligned(p.add(o) as *const u16);
        let u32_at = |o: usize| std::ptr::read_unaligned(p.add(o) as *const u32);
        let tag = u16_at(0);
        let channels = u16_at(2);
        let rate = u32_at(4);
        let bits = u16_at(14);
        let cb = u16_at(16);
        let float = match tag {
            WAVE_FORMAT_IEEE_FLOAT => true,
            WAVE_FORMAT_PCM => false,
            WAVE_FORMAT_EXTENSIBLE if cb >= 22 => {
                let g = std::ptr::read_unaligned(p.add(24) as *const Guid);
                let same = |a: Guid, b: Guid| a.0 == b.0 && a.1 == b.1 && a.2 == b.2 && a.3 == b.3;
                if same(g, SUBTYPE_FLOAT) {
                    true
                } else if same(g, SUBTYPE_PCM) {
                    false
                } else {
                    return None;
                }
            }
            _ => return None,
        };
        let kind = match (float, bits) {
            (true, 32) => SampleKind::F32,
            (false, 16) => SampleKind::I16,
            (false, 24) => SampleKind::I24,
            (false, 32) => SampleKind::I32,
            _ => return None,
        };
        if channels == 0 || rate == 0 {
            return None;
        }
        Some(Format {
            rate,
            channels,
            kind,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app is the one a person knows: a browser's window, not the part
    /// of it that plays, and the app that shows a web page inside itself.
    #[test]
    fn a_programs_app_is_found_and_never_guessed() {
        let p = |pid, parent, exe: &str| (pid, parent, exe.to_string());
        let all = [
            p(1, 0, "explorer.exe"),
            p(10, 1, "browser.exe"),
            p(11, 10, "Browser.exe"),
            p(12, 11, "browser.exe"),
            p(32, 11, "browser.exe"),
            p(20, 1, "chat.exe"),
            p(21, 20, "msedgewebview2.exe"),
            p(22, 21, "msedgewebview2.exe"),
            // Its app has gone, and its number is a later program's now.
            p(30, 31, "msedgewebview2.exe"),
            p(31, 1, "other.exe"),
            p(40, 99, "msedgewebview2.exe"),
        ];
        let started = |pid: u32| Some(if pid == 31 { 500 } else { u64::from(pid) });
        // (32 is another program with the same name, started by the first.)
        let path = |pid: u32| {
            Some(
                if pid == 32 {
                    r"C:\two\b.exe"
                } else {
                    r"C:\one\b.exe"
                }
                .to_string(),
            )
        };
        let app = |pid| app_of(&all, pid, &started, &path);
        assert_eq!((app(12), app(10)), (Some(10), Some(10)));
        assert_eq!(app(32), Some(32));
        assert_eq!((app(22), app(20)), (Some(20), Some(20)));
        assert_eq!((app(30), app(40), app(77)), (None, None, None));
        assert_eq!(app_of(&all, 12, &|_| None, &path), Some(12));
        // One copy, or the only one that plays; else it isn't guessed.
        use Sound::{None as No, Paused, Playing};
        assert_eq!(which(&[(5, No)]), Some(5));
        assert_eq!(which(&[(5, No), (6, Playing)]), Some(6));
        assert_eq!(which(&[(5, Paused), (6, Playing)]), Some(6));
        assert_eq!(which(&[(5, Paused), (6, No)]), Some(5));
        assert_eq!(which(&[(5, Playing), (6, Playing)]), None);
        assert_eq!(which(&[(5, Paused), (6, Paused)]), None);
        assert_eq!(which(&[(5, No), (6, No)]), None);
        assert_eq!(which(&[]), None);
        // What started Lantern Link (12 here) is never recorded.
        assert_eq!(above(&all, 12, &started), [12, 11, 10, 1]);
        assert_eq!(above(&all, 30, &started), [30]);
    }

    #[test]
    fn only_new_windows_leaves_lantern_link_out() {
        assert!(!new_enough(10, 18_363) && !new_enough(6, 9_600));
        assert!(new_enough(10, 19_041) && new_enough(10, 0xf000_0000 | 26_100));
    }

    /// Two different programs with the same file name are two apps.
    #[test]
    fn a_program_elsewhere_with_the_same_name_is_another_app() {
        let system = std::env::var("ComSpec").expect("cmd");
        let folder = std::env::temp_dir().join(format!("link-app-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let copy = folder.join("linktest.exe");
        std::fs::copy(&system, &copy).unwrap();
        let folder2 = folder.join("two");
        std::fs::create_dir_all(&folder2).unwrap();
        let copy2 = folder2.join("linktest.exe");
        std::fs::copy(&system, &copy2).unwrap();
        let run = |p: &std::path::Path| {
            std::process::Command::new(p)
                .args(["/c", "pause"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("a copy of cmd")
        };
        let mut a = run(&copy);
        let key = program_path(a.id()).expect("its path");
        assert_eq!(find_app(&key), Some(a.id()));
        assert_eq!(find_app(&key.to_uppercase()), Some(a.id()));
        let mut b = run(&copy2);
        let other = program_path(b.id()).expect("its path");
        assert_ne!(key, other);
        let found = |k: &str| Running::find(k).map(|r| r.pid);
        assert_eq!((found(&key), found(&other)), (Some(a.id()), Some(b.id())));
        // Only a name, from an earlier version: not known which.
        assert_eq!(found("linktest.exe"), None);
        // Closed: that's seen at once, and the other isn't taken for it.
        let first = Running::find(&key).expect("still there");
        assert!(first.runs());
        let _ = (a.kill(), a.wait());
        assert!(!first.runs());
        assert_eq!(found(&key), None);
        // One that runs many apps: only the very one that was picked.
        let java = folder.join("javaw.exe");
        std::fs::copy(&system, &java).unwrap();
        let mut one = run(&java);
        let key = key_of(one.id()).expect("its path");
        assert!(key.contains("javaw.exe|"), "{key}");
        assert_eq!(file_name(&key), "javaw.exe");
        assert_eq!(found(&key), Some(one.id()));
        let _ = (one.kill(), one.wait());
        let mut two = run(&java);
        assert_eq!(found(&key), None);
        let _ = (two.kill(), two.wait());
        // What started this program would take its own sound along.
        let me = program_path(std::process::id()).expect("its path");
        assert_eq!(found(&me), None);
        let _ = (b.kill(), b.wait());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The default microphone is never recorded for one nobody picked.
    #[cfg(not(feature = "wine-check"))]
    #[test]
    fn no_microphone_picked_opens_none() {
        com_init();
        assert!(Capture::start(&Source::Mic(String::new())).is_err_and(|e| e.contains("picked")));
    }
}
