// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Cameras on Linux, read straight from the kernel (Video4Linux2), written
//! from the kernel's public documentation. The camera is only opened while
//! it's shown, so its light tells the truth.

use crate::video::Thing;
use crate::video_linux::thing;
use lantern_link::link_api::now_us;
use lantern_video::live::{Eye, Look, OpenEye, Taken, Trouble};
use lantern_video::pixels::Format;
use std::ffi::{c_int, c_ulong, c_void};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::Duration;

unsafe extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn mmap(
        at: *mut c_void,
        len: usize,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        off: i64,
    ) -> *mut c_void;
    fn munmap(at: *mut c_void, len: usize) -> c_int;
    fn poll(fds: *mut PollFd, n: c_ulong, ms: c_int) -> c_int;
    /// cpp/video_view.cpp
    fn ll_jpeg_read(
        data: *const u8,
        len: usize,
        out: *mut u8,
        room: usize,
        w: *mut u32,
        h: *mut u32,
    ) -> usize;
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

const O_NONBLOCK: i32 = 0o4000;
const O_CLOEXEC: i32 = 0o2000000;
const CAPTURE: u32 = 1; // V4L2_BUF_TYPE_VIDEO_CAPTURE
const MMAP: u32 = 1; // V4L2_MEMORY_MMAP
const CAP_CAPTURE: u32 = 1;
const CAP_STREAMING: u32 = 0x0400_0000;
const CAP_DEVICE_CAPS: u32 = 0x8000_0000;

const fn four(c: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*c)
}
const YUYV: u32 = four(b"YUYV");
const NV12: u32 = four(b"NV12");
const MJPG: u32 = four(b"MJPG");
const JPEG: u32 = four(b"JPEG");

/// _IOC from the kernel's headers: direction, 'V', number, size.
const fn ioc(dir: c_ulong, nr: c_ulong, size: usize) -> c_ulong {
    dir << 30 | (size as c_ulong) << 16 | (b'V' as c_ulong) << 8 | nr
}
const R: c_ulong = 2;
const W: c_ulong = 1;
const RW: c_ulong = 3;

#[repr(C)]
struct Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[repr(C)]
struct FmtDesc {
    index: u32,
    kind: u32,
    flags: u32,
    description: [u8; 32],
    pixelformat: u32,
    mbus_code: u32,
    reserved: [u32; 3],
}

#[repr(C)]
struct FrmSize {
    index: u32,
    pixel_format: u32,
    kind: u32,
    /// Discrete: width, height. Else: min, max and step of each.
    sizes: [u32; 6],
    reserved: [u32; 2],
}

#[repr(C)]
struct FrmIval {
    index: u32,
    pixel_format: u32,
    width: u32,
    height: u32,
    kind: u32,
    /// Discrete: numerator, denominator. Else three of those.
    ival: [u32; 6],
    reserved: [u32; 2],
}

/// v4l2_format: the type, then a 200 byte union that starts 8 bytes in.
#[repr(C, align(8))]
struct Fmt {
    kind: u32,
    pad: u32,
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    rest: [u32; 44],
}

/// v4l2_streamparm: the type, then a 200 byte union.
#[repr(C)]
struct Parm {
    kind: u32,
    capability: u32,
    mode: u32,
    numerator: u32,
    denominator: u32,
    rest: [u32; 46],
}

#[repr(C)]
struct ReqBufs {
    count: u32,
    kind: u32,
    memory: u32,
    capabilities: u32,
    flags: u32,
}

#[repr(C)]
struct Buffer {
    index: u32,
    kind: u32,
    bytesused: u32,
    flags: u32,
    field: u32,
    pad: u32,
    time: [i64; 2],
    timecode: [u32; 4],
    sequence: u32,
    memory: u32,
    /// A union as wide as a pointer; the offset is in its first half.
    offset: u64,
    length: u32,
    reserved2: u32,
    request: u32,
    pad2: u32,
}

const QUERYCAP: c_ulong = ioc(R, 0, size_of::<Capability>());
const ENUM_FMT: c_ulong = ioc(RW, 2, size_of::<FmtDesc>());
const S_FMT: c_ulong = ioc(RW, 5, size_of::<Fmt>());
const REQBUFS: c_ulong = ioc(RW, 8, size_of::<ReqBufs>());
const QUERYBUF: c_ulong = ioc(RW, 9, size_of::<Buffer>());
const QBUF: c_ulong = ioc(RW, 15, size_of::<Buffer>());
const DQBUF: c_ulong = ioc(RW, 17, size_of::<Buffer>());
const STREAMON: c_ulong = ioc(W, 18, 4);
const STREAMOFF: c_ulong = ioc(W, 19, 4);
const S_PARM: c_ulong = ioc(RW, 22, size_of::<Parm>());
const ENUM_FRAMESIZES: c_ulong = ioc(RW, 74, size_of::<FrmSize>());
const ENUM_FRAMEIVALS: c_ulong = ioc(RW, 75, size_of::<FrmIval>());

/// One of the calls above with its struct.
fn ask<T>(f: &File, request: c_ulong, arg: &mut T) -> std::io::Result<()> {
    // SAFETY: every request here is built from the size of the struct it's
    // used with, so the kernel writes no further than `arg`.
    let r = unsafe { ioctl(f.as_raw_fd(), request, arg as *mut T) };
    if r < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// All-zero, for the kernel structs above.
fn zero<T>() -> T {
    // SAFETY: only used for the plain number structs in this file.
    unsafe { std::mem::zeroed() }
}

fn text(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

fn open_device(path: &str) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NONBLOCK | O_CLOEXEC)
        .open(path)
}

/// What a camera is, to tell it from another one that got its number after
/// it was unplugged.
fn camera_mark(f: &File) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut c: Capability = zero();
    ask(f, QUERYCAP, &mut c).ok()?;
    let mut h = std::hash::DefaultHasher::new();
    (text(&c.card), text(&c.bus)).hash(&mut h);
    Some(h.finish())
}

/// Its name, if it's something that gives pictures.
fn camera_name(f: &File) -> Option<String> {
    let mut c: Capability = zero();
    ask(f, QUERYCAP, &mut c).ok()?;
    let caps = if c.capabilities & CAP_DEVICE_CAPS != 0 {
        c.device_caps
    } else {
        c.capabilities
    };
    (caps & CAP_CAPTURE != 0 && caps & CAP_STREAMING != 0 && !formats(f).is_empty())
        .then(|| text(&c.card))
}

/// The formats it has that can be read here.
fn formats(f: &File) -> Vec<u32> {
    let mut out = Vec::new();
    for index in 0..64 {
        let mut d = FmtDesc {
            index,
            kind: CAPTURE,
            ..zero()
        };
        if ask(f, ENUM_FMT, &mut d).is_err() {
            break;
        }
        if [YUYV, NV12, MJPG, JPEG].contains(&d.pixelformat) {
            out.push(d.pixelformat);
        }
    }
    out
}

/// The cameras plugged in now.
pub fn list() -> Vec<Thing> {
    let mut nodes: Vec<(u32, String)> = std::fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            Some((
                name.strip_prefix("video")?.parse().ok()?,
                format!("/dev/{name}"),
            ))
        })
        .collect();
    nodes.sort();
    let mut out: Vec<Thing> = Vec::new();
    for (n, path) in nodes {
        let Ok(f) = open_device(&path) else {
            continue;
        };
        let (Some(name), Some(mark)) = (camera_name(&f), camera_mark(&f)) else {
            continue;
        };
        let mut t = thing(
            format!("{path}:{mark:x}"),
            &name,
            &format!("Camera {}", n + 1),
        );
        // Two of the same kind: tell them apart.
        let same = out
            .iter()
            .filter(|o| o.label == t.label || o.label.starts_with(&format!("{} (", t.label)))
            .count();
        if same > 0 {
            t.label = format!("{} ({})", t.label, same + 1);
        }
        out.push(t);
    }
    out
}

/// A size, format and speed a camera has.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Offer {
    format: u32,
    w: u32,
    h: u32,
    fps: f64,
}

/// The best one for a live picture: smooth first, then big, up to 1080
/// rows; plain formats before JPEG when they're as good.
fn best(offers: &[Offer]) -> Option<Offer> {
    let worth = |o: &Offer| {
        let size = (o.w.min(1920) as f64 * o.h.min(1080) as f64).sqrt();
        let too_big = o.w > 1920 || o.h > 1200;
        let plain = o.format == YUYV || o.format == NV12;
        o.fps.min(30.0) * 40.0 + o.fps.min(60.0) * 2.0 + size + if plain { 40.0 } else { 0.0 }
            - if too_big { 800.0 } else { 0.0 }
    };
    offers
        .iter()
        .copied()
        .max_by(|a, b| worth(a).total_cmp(&worth(b)))
}

fn offers(f: &File) -> Vec<Offer> {
    let mut out = Vec::new();
    for format in formats(f) {
        for index in 0..100 {
            let mut s = FrmSize {
                index,
                pixel_format: format,
                ..zero()
            };
            if ask(f, ENUM_FRAMESIZES, &mut s).is_err() {
                break;
            }
            let (w, h) = if s.kind == 1 {
                (s.sizes[0], s.sizes[1])
            } else {
                // Any size in a range: 1080 rows, or the most it has.
                (
                    s.sizes[1].clamp(1, 1920) & !1,
                    s.sizes[4].clamp(1, 1080) & !1,
                )
            };
            if !(16..=4096).contains(&w) || !(16..=4096).contains(&h) {
                continue;
            }
            let mut fps: f64 = 0.0;
            for i in 0..50 {
                let mut v = FrmIval {
                    index: i,
                    pixel_format: format,
                    width: w,
                    height: h,
                    ..zero()
                };
                if ask(f, ENUM_FRAMEIVALS, &mut v).is_err() {
                    break;
                }
                if v.ival[0] > 0 {
                    let rate = v.ival[1] as f64 / v.ival[0] as f64;
                    fps = if fps == 0.0 || (rate <= 60.5 && rate > fps) {
                        rate
                    } else {
                        fps
                    };
                }
                if v.kind != 1 {
                    break;
                }
            }
            out.push(Offer {
                format,
                w,
                h,
                fps: if fps > 0.0 { fps } else { 30.0 },
            });
            if s.kind != 1 {
                break;
            }
        }
        if !out.iter().any(|o| o.format == format) {
            out.push(Offer {
                format,
                w: 640,
                h: 480,
                fps: 30.0,
            });
        }
    }
    out
}

struct Mapped {
    at: *mut c_void,
    len: usize,
}

struct Camera {
    f: File,
    maps: Vec<Mapped>,
    format: u32,
    w: usize,
    h: usize,
    stride: usize,
    last: u64,
    /// The camera gives pictures (its light is on).
    on: bool,
}

// SAFETY: the maps belong to this camera alone and are only read through it.
unsafe impl Send for Camera {}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop();
        for m in &self.maps {
            // SAFETY: mapped by `start`, unmapped once.
            unsafe { munmap(m.at, m.len) };
        }
    }
}

fn start(path: &str) -> std::io::Result<Camera> {
    let bad = |why: &str| std::io::Error::other(why.to_string());
    let f = open_device(path)?;
    let o = best(&offers(&f)).ok_or_else(|| bad("no format"))?;
    let mut fmt = Fmt {
        kind: CAPTURE,
        width: o.w,
        height: o.h,
        pixelformat: o.format,
        field: 1,
        ..zero()
    };
    ask(&f, S_FMT, &mut fmt)?;
    // What it really gives now.
    if ![YUYV, NV12, MJPG, JPEG].contains(&fmt.pixelformat)
        || !(2..=8192).contains(&fmt.width)
        || !(2..=8192).contains(&fmt.height)
    {
        return Err(bad("another format"));
    }
    let mut p = Parm {
        kind: CAPTURE,
        numerator: 1,
        denominator: o.fps.round().max(1.0) as u32,
        ..zero()
    };
    let _ = ask(&f, S_PARM, &mut p);
    let mut r = ReqBufs {
        count: 4,
        kind: CAPTURE,
        memory: MMAP,
        ..zero()
    };
    ask(&f, REQBUFS, &mut r)?;
    if r.count < 2 {
        return Err(bad("no memory"));
    }
    let least = if fmt.pixelformat == YUYV {
        fmt.width as usize * 2
    } else {
        fmt.width as usize
    };
    let mut cam = Camera {
        f,
        maps: Vec::new(),
        format: fmt.pixelformat,
        w: fmt.width as usize,
        h: fmt.height as usize,
        stride: (fmt.bytesperline as usize).max(least),
        last: now_us(),
        on: false,
    };
    for index in 0..r.count.min(32) {
        let mut b = Buffer {
            index,
            kind: CAPTURE,
            memory: MMAP,
            ..zero()
        };
        ask(&cam.f, QUERYBUF, &mut b)?;
        let len = b.length as usize;
        // SAFETY: a fresh shared map of the length the kernel gave.
        let at = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                1,
                1,
                cam.f.as_raw_fd(),
                (b.offset & 0xffff_ffff) as i64,
            )
        };
        if at as isize == -1 {
            return Err(std::io::Error::last_os_error());
        }
        cam.maps.push(Mapped { at, len });
    }
    // Shows now that it works; it rests until someone watches.
    cam.go()?;
    Ok(cam)
}

impl Eye for Camera {
    fn rest(&mut self, wait: Duration) -> bool {
        self.stop();
        std::thread::sleep(wait);
        // An unplugged camera doesn't answer any more.
        let mut c: Capability = zero();
        ask(&self.f, QUERYCAP, &mut c).is_ok()
    }

    fn look(&mut self, out: &mut Taken, wait: Duration) -> Look {
        if !self.on && self.go().is_err() {
            return Look::Gone;
        }
        let mut p = PollFd {
            fd: self.f.as_raw_fd(),
            events: 1,
            revents: 0,
        };
        // SAFETY: one entry, our own.
        let r = unsafe {
            poll(
                &mut p,
                1,
                wait.as_micros().div_ceil(1000).min(1000) as c_int,
            )
        };
        if r > 0 && p.revents & 1 == 0 {
            // Only trouble, no picture: unplugged.
            return Look::Gone;
        }
        // The newest of the pictures waiting.
        let mut newest: Option<Buffer> = None;
        loop {
            let mut b = Buffer {
                kind: CAPTURE,
                memory: MMAP,
                ..zero()
            };
            match ask(&self.f, DQBUF, &mut b) {
                Ok(()) => {
                    if let Some(mut old) = newest.replace(b) {
                        let _ = ask(&self.f, QBUF, &mut old);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Look::Gone,
            }
        }
        let now = now_us();
        let Some(mut b) = newest else {
            // Some cameras stop giving pictures without saying why.
            return if now.saturating_sub(self.last) > 10_000_000 {
                Look::Gone
            } else {
                Look::Same
            };
        };
        self.last = now;
        let m = self.maps.get(b.index as usize);
        let ok = b.flags & 0x40 == 0 && m.is_some_and(|m| self.read(m, b.bytesused as usize, out));
        let back = ask(&self.f, QBUF, &mut b);
        if back.is_err() {
            return Look::Gone;
        }
        if ok { Look::New } else { Look::Same }
    }
}

impl Camera {
    /// Start giving pictures.
    fn go(&mut self) -> std::io::Result<()> {
        for index in 0..self.maps.len() as u32 {
            let mut b = Buffer {
                index,
                kind: CAPTURE,
                memory: MMAP,
                ..zero()
            };
            ask(&self.f, QBUF, &mut b)?;
        }
        let mut kind = CAPTURE;
        ask(&self.f, STREAMON, &mut kind)?;
        (self.on, self.last) = (true, now_us());
        Ok(())
    }

    /// Stop: the camera's light goes off, and every buffer is ours again.
    fn stop(&mut self) {
        if std::mem::take(&mut self.on) {
            let mut kind = CAPTURE;
            let _ = ask(&self.f, STREAMOFF, &mut kind);
        }
    }

    fn read(&self, m: &Mapped, used: usize, out: &mut Taken) -> bool {
        let used = used.min(m.len);
        // SAFETY: `used` bytes of a live map the kernel isn't writing to
        // until the buffer is queued again.
        let src = unsafe { std::slice::from_raw_parts(m.at as *const u8, used) };
        out.at_us = 0;
        if self.format == MJPG || self.format == JPEG {
            let (mut w, mut h) = (0, 0);
            out.data.resize(self.w * self.h * 4, 0);
            for _ in 0..2 {
                // SAFETY: both ranges are valid for their lengths.
                let n = unsafe {
                    ll_jpeg_read(
                        src.as_ptr(),
                        src.len(),
                        out.data.as_mut_ptr(),
                        out.data.len(),
                        &mut w,
                        &mut h,
                    )
                };
                if n == 0 {
                    // A torn picture: common while a camera starts.
                    return false;
                }
                if n <= out.data.len() {
                    out.data.truncate(n);
                    out.format = Some(Format::Bgrx);
                    (out.w, out.h, out.stride) = (w as usize, h as usize, w as usize * 4);
                    return true;
                }
                out.data.resize(n, 0);
            }
            return false;
        }
        let rows = if self.format == NV12 {
            self.h + self.h / 2
        } else {
            self.h
        };
        if src.len() < self.stride * rows {
            return false;
        }
        out.data.clear();
        out.data.extend_from_slice(&src[..self.stride * rows]);
        out.format = Some(if self.format == NV12 {
            Format::Nv12
        } else {
            Format::Yuyv
        });
        (out.w, out.h, out.stride) = (self.w, self.h, self.stride);
        true
    }
}

pub fn open(id: &str) -> OpenEye {
    let id = id.to_string();
    Box::new(move |stop| {
        let (path, mark) = id.split_once(':').unwrap_or((&id, ""));
        // Only ever a camera from the list.
        if !path
            .strip_prefix("/dev/video")
            .is_some_and(|n| n.parse::<u32>().is_ok())
        {
            return Err(Trouble::Why("That camera isn't there any more.".into()));
        }
        let is = open_device(path).ok().and_then(|f| camera_mark(&f));
        if is.is_some_and(|is| format!("{is:x}") != mark) {
            return Err(Trouble::Why(
                "Another camera is plugged in there now. Pick it again.".into(),
            ));
        }
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Trouble::Cancelled);
        }
        match start(path) {
            Ok(c) => Ok(Box::new(c) as Box<dyn Eye>),
            Err(e) => Err(Trouble::Why(match e.raw_os_error() {
                // EBUSY
                Some(16) => {
                    "Another app is using that camera. Close it there, then try again.".into()
                }
                Some(13) => "This PC doesn't let your account use that camera.".into(),
                Some(2 | 6 | 19) => {
                    "That camera isn't there any more. Check that it's plugged in.".into()
                }
                _ => "That camera didn't start. Unplug it, plug it back in, then try again.".into(),
            })),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernels_structs_have_the_right_sizes() {
        // From linux/videodev2.h on 64-bit PCs.
        assert_eq!(size_of::<Capability>(), 104);
        assert_eq!(size_of::<FmtDesc>(), 64);
        assert_eq!(size_of::<FrmSize>(), 44);
        assert_eq!(size_of::<FrmIval>(), 52);
        assert_eq!(size_of::<Fmt>(), 208);
        assert_eq!(size_of::<Parm>(), 204);
        assert_eq!(size_of::<ReqBufs>(), 20);
        assert_eq!(size_of::<Buffer>(), 88);
        assert_eq!(QUERYCAP, 0x8068_5600);
        assert_eq!(DQBUF, 0xC058_5611);
        assert_eq!(S_FMT, 0xC0D0_5605);
        assert_eq!(STREAMON, 0x4004_5612);
    }

    #[test]
    fn a_smooth_picture_is_picked_over_a_huge_one() {
        let o = |format, w, h, fps| Offer { format, w, h, fps };
        // A usual webcam: plain is slow when big, JPEG isn't.
        let cam = [
            o(YUYV, 640, 480, 30.0),
            o(YUYV, 1280, 720, 10.0),
            o(YUYV, 1920, 1080, 5.0),
            o(MJPG, 640, 480, 30.0),
            o(MJPG, 1280, 720, 60.0),
            o(MJPG, 1920, 1080, 30.0),
            o(MJPG, 3840, 2160, 30.0),
        ];
        assert_eq!(best(&cam), Some(o(MJPG, 1920, 1080, 30.0)));
        // A capture card with plain pictures at full speed.
        let card = [o(NV12, 1920, 1080, 60.0), o(MJPG, 1920, 1080, 60.0)];
        assert_eq!(best(&card).unwrap().format, NV12);
        assert_eq!(best(&[]), None);
    }

    #[test]
    fn jpeg_pictures_are_read_and_junk_isnt() {
        // Without the app, Qt takes the first thread that uses it for its
        // main one and trips over it at exit if it's gone by then. So this
        // one stays. (The app starts Qt on its real main thread.)
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // SAFETY: valid ranges.
            let n = unsafe {
                ll_jpeg_read(
                    [0xffu8, 0xd8, 0xff, 1, 2, 3].as_ptr(),
                    6,
                    std::ptr::null_mut(),
                    0,
                    &mut 0,
                    &mut 0,
                )
            };
            let _ = tx.send(n);
            loop {
                std::thread::park();
            }
        });
        let n = rx.recv().unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn only_cameras_are_opened() {
        let no = std::sync::atomic::AtomicBool::new(false);
        for p in [
            "/etc/passwd",
            "/dev/video",
            "/dev/video0/../../etc/passwd",
            "",
            "/dev/video99999",
        ] {
            assert!(matches!(open(p)(&no), Err(Trouble::Why(_))), "{p}");
        }
    }
}
