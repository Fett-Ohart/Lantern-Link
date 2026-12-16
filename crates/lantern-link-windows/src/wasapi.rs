// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Windows' own "loopback" recording (WASAPI): a copy of what a speaker or
//! headset output is playing, with no driver. Reached through the system
//! calls directly, so no outside library is needed.
//!
//! It only ever opens outputs for loopback; it never opens a microphone.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use crate::convert::{Format, SampleKind};
use std::ffi::c_void;
use std::ptr::null_mut;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid(u32, u16, u16, [u8; 8]);

const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid(0xBCDE0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid(0xA95664D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
const IID_IAUDIO_CLIENT: Guid = Guid(0x1CB9AD4C, 0xDBFA, 0x4C32, [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2]);
const IID_IAUDIO_CAPTURE_CLIENT: Guid = Guid(0xC8ADBD64, 0xE71E, 0x48A0, [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17]);
const SUBTYPE_FLOAT: Guid = Guid(0x00000003, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
const SUBTYPE_PCM: Guid = Guid(0x00000001, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);

#[repr(C)]
struct PropertyKey {
    fmtid: Guid,
    pid: u32,
}
const PKEY_DEVICE_FRIENDLY_NAME: PropertyKey =
    PropertyKey { fmtid: Guid(0xA45C254E, 0xDF1C, 0x4EFD, [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0]), pid: 14 };

const CLSCTX_ALL: u32 = 0x17;
const E_RENDER: u32 = 0;
/// Recording devices: only used by the developers' Wine check build (Wine
/// 9 has no loopback recording, so that build records a pretend output's
/// "monitor" instead). The normal build never opens one.
#[cfg(feature = "wine-check")]
const E_CAPTURE: u32 = 1;
const E_CONSOLE: u32 = 0;
const DEVICE_STATE_ACTIVE: u32 = 1;
const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;
const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const VT_LPWSTR: u16 = 31;

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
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
                let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(self.f(2));
                release(self.0);
            }
        }
    }
}

// The objects are made and used on the capture thread only.
unsafe impl Send for Com {}

fn hr(code: i32, what: &str) -> Result<(), String> {
    if code < 0 { Err(format!("{what} failed (Windows code 0x{:08X})", code as u32)) } else { Ok(()) }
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
    hr(unsafe { CoCreateInstance(&CLSID_MM_DEVICE_ENUMERATOR, null_mut(), CLSCTX_ALL, &IID_IMM_DEVICE_ENUMERATOR, &mut p) }, "Opening the sound device list")?;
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
        let open: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 = std::mem::transmute(dev.f(4));
        let mut store = null_mut();
        if open(dev.0, 0, &mut store) < 0 || store.is_null() {
            return "(no name)".into();
        }
        let store = Com(store);
        let get: unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut c_void) -> i32 = std::mem::transmute(store.f(5));
        let mut pv = [0u64; 3];
        let mut name = "(no name)".to_string();
        if get(store.0, &PKEY_DEVICE_FRIENDLY_NAME, pv.as_mut_ptr().cast()) >= 0 && (pv[0] & 0xFFFF) as u16 == VT_LPWSTR {
            name = wide_to_string(pv[1] as *const u16);
        }
        PropVariantClear(pv.as_mut_ptr().cast());
        name
    }
}

fn device_id(dev: &Com) -> String {
    // SAFETY: IMMDevice::GetId (slot 5); the string is freed with CoTaskMemFree.
    unsafe {
        let get: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 = std::mem::transmute(dev.f(5));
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
    let en = enumerator()?;
    // SAFETY: IMMDeviceEnumerator::EnumAudioEndpoints (slot 3),
    // IMMDeviceCollection::GetCount (3) and Item (4).
    unsafe {
        let enum_f: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 = std::mem::transmute(en.f(3));
        let mut col = null_mut();
        hr(enum_f(en.0, E_RENDER, DEVICE_STATE_ACTIVE, &mut col), "Listing sound outputs")?;
        let col = Com(col);
        let count_f: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 = std::mem::transmute(col.f(3));
        let item_f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 = std::mem::transmute(col.f(4));
        let mut n = 0;
        hr(count_f(col.0, &mut n), "Counting sound outputs")?;
        let mut out = Vec::new();
        for i in 0..n {
            let mut d = null_mut();
            if item_f(col.0, i, &mut d) >= 0 && !d.is_null() {
                let d = Com(d);
                out.push((device_name(&d), device_id(&d)));
            }
        }
        Ok(out)
    }
}

/// A running loopback recording of one output.
pub struct Loopback {
    _dev: Com,
    client: Com,
    capture: Com,
    pub format: Format,
    pub name: String,
}

impl Loopback {
    /// Open the output whose name contains `want` (any case), or the
    /// default output when `want` is empty.
    pub fn open(want: &str) -> Result<Loopback, String> {
        let en = enumerator()?;
        // SAFETY: COM calls with the documented slot numbers and arguments
        // (IMMDeviceEnumerator 4 GetDefaultAudioEndpoint, 5 GetDevice;
        // IMMDevice 3 Activate; IAudioClient 8 GetMixFormat, 3 Initialize,
        // 14 GetService, 10 Start).
        unsafe {
            let mut dev = null_mut();
            #[cfg(feature = "wine-check")]
            let (flow, flags) = (E_CAPTURE, 0u32);
            #[cfg(not(feature = "wine-check"))]
            let (flow, flags) = (E_RENDER, AUDCLNT_STREAMFLAGS_LOOPBACK);
            if want.is_empty() {
                let def: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 = std::mem::transmute(en.f(4));
                hr(def(en.0, flow, E_CONSOLE, &mut dev), "Finding the default sound output")?;
            } else {
                let want_l = want.to_lowercase();
                let Some((_, id)) = outputs()?.into_iter().find(|(n, _)| n.to_lowercase().contains(&want_l)) else {
                    return Err(format!("No sound output has \"{want}\" in its name. Use --list to see them."));
                };
                let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
                let get: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> i32 = std::mem::transmute(en.f(5));
                hr(get(en.0, wide.as_ptr(), &mut dev), "Opening that sound output")?;
            }
            let dev = Com(dev);
            let name = device_name(&dev);

            let activate: unsafe extern "system" fn(*mut c_void, *const Guid, u32, *mut c_void, *mut *mut c_void) -> i32 = std::mem::transmute(dev.f(3));
            let mut client = null_mut();
            hr(activate(dev.0, &IID_IAUDIO_CLIENT, CLSCTX_ALL, null_mut(), &mut client), "Opening the output's sound")?;
            let client = Com(client);

            let mix: unsafe extern "system" fn(*mut c_void, *mut *mut u8) -> i32 = std::mem::transmute(client.f(8));
            let mut wfx: *mut u8 = null_mut();
            hr(mix(client.0, &mut wfx), "Reading the output's sound format")?;
            let format = read_format(wfx);

            let init: unsafe extern "system" fn(*mut c_void, u32, u32, i64, i64, *const u8, *const Guid) -> i32 = std::mem::transmute(client.f(3));
            // 200 ms of room, in 100-nanosecond steps.
            let r = init(client.0, 0, flags, 2_000_000, 0, wfx, std::ptr::null());
            CoTaskMemFree(wfx.cast());
            hr(r, "Starting loopback recording")?;
            let format = format.ok_or("This output uses a sound format the test build doesn't read yet.")?;

            let svc: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 = std::mem::transmute(client.f(14));
            let mut cap = null_mut();
            hr(svc(client.0, &IID_IAUDIO_CAPTURE_CLIENT, &mut cap), "Opening the recording")?;
            let capture = Com(cap);

            let start: unsafe extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(client.f(10));
            hr(start(client.0), "Starting the recording")?;
            Ok(Loopback { _dev: dev, client, capture, format, name })
        }
    }

    /// Hand every waiting packet to `each(bytes, frames, silent)`.
    pub fn read(&mut self, mut each: impl FnMut(&[u8], usize, bool)) -> Result<(), String> {
        let fb = self.format.bytes_per_frame();
        // SAFETY: IAudioCaptureClient 5 GetNextPacketSize, 3 GetBuffer,
        // 4 ReleaseBuffer; the buffer is read only between Get and Release.
        unsafe {
            let next: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 = std::mem::transmute(self.capture.f(5));
            let get: unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32, *mut u64, *mut u64) -> i32 =
                std::mem::transmute(self.capture.f(3));
            let release: unsafe extern "system" fn(*mut c_void, u32) -> i32 = std::mem::transmute(self.capture.f(4));
            for _ in 0..64 {
                let mut n = 0;
                hr(next(self.capture.0, &mut n), "Reading the recording")?;
                if n == 0 {
                    break;
                }
                let mut data = null_mut();
                let mut frames = 0;
                let mut flags = 0;
                hr(get(self.capture.0, &mut data, &mut frames, &mut flags, null_mut(), null_mut()), "Reading the recording")?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT != 0 || data.is_null();
                if silent {
                    each(&[], frames as usize, true);
                } else {
                    each(std::slice::from_raw_parts(data, frames as usize * fb), frames as usize, false);
                }
                release(self.capture.0, frames);
            }
        }
        Ok(())
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        // SAFETY: IAudioClient::Stop (slot 11).
        unsafe {
            let stop: unsafe extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(self.client.f(11));
            stop(self.client.0);
        }
    }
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
        Some(Format { rate, channels, kind })
    }
}
