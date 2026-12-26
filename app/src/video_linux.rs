// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Screens, windows and cameras on Linux.
//!
//! - Where the desktop has a sharing dialog (Wayland desktops, SteamOS), that
//!   dialog picks the screen or window (cpp/portal.cpp), and pictures come
//!   through PipeWire (cpp/pw_video.cpp).
//! - On X11 desktops without one (Linux Mint's Cinnamon, say), src/x11.rs
//!   reads the screen or window straight from the X server.
//! - Cameras are read straight from the kernel (src/camera.rs).

use crate::video::{CameraOut, Thing, Things, VideoSystem, onto};
use crate::{camera, x11};
use lantern_link::video::What;
use lantern_video::Packer;
use lantern_video::card::Card;
use lantern_video::live::{Eye, Look, OpenEye, Shot, Taken, Trouble};
use lantern_video::pixels::Format;
use lantern_video::va::LinuxCard;
use std::ffi::{CString, c_char, c_void};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

unsafe extern "C" {
    fn ll_portal_kinds() -> i32;
    fn ll_portal_open(kind: i32, stop: *const u8, why: *mut i32) -> *mut c_void;
    fn ll_portal_video(handle: *mut c_void) -> *mut c_void;
    fn ll_portal_ended(handle: *mut c_void) -> i32;
    fn ll_portal_free(handle: *mut c_void);
    fn ll_vcap_active(handle: *mut c_void, on: i32);
    fn ll_vcap_wait(
        handle: *mut c_void,
        n: *mut u64,
        ms: i32,
        w: *mut u32,
        h: *mut u32,
        stride: *mut u32,
        red_first: *mut i32,
    ) -> i32;
    fn ll_vcap_copy(handle: *mut c_void, out: *mut u8, room: usize) -> usize;
    fn ll_vcam_new(name: *const c_char, label: *const c_char, w: u32, h: u32) -> *mut c_void;
    fn ll_vcam_watched(handle: *mut c_void) -> i32;
    fn ll_vcam_alive(handle: *mut c_void) -> i32;
    fn ll_vcam_push(handle: *mut c_void, pixels: *const u8, size: usize);
    fn ll_vcam_free(handle: *mut c_void);
}

/// A screen or window picked in the desktop's dialog.
struct Shared {
    h: *mut c_void,
    n: u64,
}

// SAFETY: made, used and freed on the video's own thread only; the box is
// just handed from its opener to its loop there.
unsafe impl Send for Shared {}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: a live handle, freed once.
        unsafe { ll_portal_free(self.h) }
    }
}

impl Eye for Shared {
    fn rest(&mut self, wait: Duration) -> bool {
        // SAFETY: a live handle.
        unsafe { ll_vcap_active(ll_portal_video(self.h), 0) };
        std::thread::sleep(wait);
        // SAFETY: a live handle; the last picture is only counted as seen.
        unsafe {
            ll_portal_ended(self.h) == 0
                && ll_vcap_wait(
                    ll_portal_video(self.h),
                    &mut self.n,
                    0,
                    &mut 0,
                    &mut 0,
                    &mut 0,
                    &mut 0,
                ) >= 0
        }
    }

    fn look(&mut self, out: &mut Taken, wait: Duration) -> Look {
        let (mut w, mut h, mut stride, mut red) = (0, 0, 0, 0);
        // SAFETY: a live handle; the numbers are our own.
        let got = unsafe {
            if ll_portal_ended(self.h) != 0 {
                return Look::Gone;
            }
            ll_vcap_active(ll_portal_video(self.h), 1);
            let ms = wait.as_micros().div_ceil(1000).min(1000) as i32;
            ll_vcap_wait(
                ll_portal_video(self.h),
                &mut self.n,
                ms,
                &mut w,
                &mut h,
                &mut stride,
                &mut red,
            )
        };
        match got {
            0 => return Look::Same,
            1 => {}
            _ => return Look::Gone,
        }
        let size = stride as usize * h as usize;
        out.data.resize(size, 0);
        // SAFETY: `size` bytes at `out.data`.
        let n = unsafe { ll_vcap_copy(ll_portal_video(self.h), out.data.as_mut_ptr(), size) };
        if n != size {
            // It changed size just now: the next look gets it.
            return Look::Same;
        }
        out.format = Some(if red != 0 { Format::Rgbx } else { Format::Bgrx });
        (out.w, out.h, out.stride, out.at_us) = (w as usize, h as usize, stride as usize, 0);
        Look::New
    }
}

/// This PC's graphics card, when it packs AV1. Finding out loads the card's
/// driver, and a driver that goes wrong would take the app down at every
/// start. So another copy of the program looks, and only says yes or no.
#[derive(Default)]
struct PcCard {
    there: OnceLock<bool>,
}

/// What that copy is started with.
pub const LOOK_FOR_CARD: &str = "--look-for-graphics-card";

/// What that copy does. 0 is yes.
pub fn look_for_card() -> i32 {
    !LinuxCard.there() as i32
}

/// Whether `look` ends with a yes, and soon.
fn says_yes(look: &mut Command) -> bool {
    let look = look
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut look) = look else { return false };
    for _ in 0..200 {
        match look.try_wait() {
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Ok(Some(how)) => return how.success(),
            Err(_) => break,
        }
    }
    let _ = look.kill();
    // A driver stuck in the kernel can't be stopped: nobody waits for that.
    let _ = std::thread::Builder::new().spawn(move || look.wait());
    false
}

impl Card for PcCard {
    fn there(&self) -> bool {
        *self.there.get_or_init(|| {
            std::env::current_exe().is_ok_and(|me| says_yes(Command::new(me).arg(LOOK_FOR_CARD)))
        })
    }

    fn packer(
        &self,
        w: usize,
        h: usize,
        fps: u32,
        bps: u32,
        text: bool,
    ) -> Result<Box<dyn Packer>, String> {
        // Not started where that copy found none (or didn't come back).
        if !self.there() {
            return Err("no graphics card here packs AV1".into());
        }
        LinuxCard.packer(w, h, fps, bps, text)
    }
}

fn open_shared(what: What) -> OpenEye {
    Box::new(move |stop: &AtomicBool| {
        let mut why = 0;
        let kind = if what == What::Window { 2 } else { 1 };
        // SAFETY: `stop` outlives the call; an AtomicBool is one byte.
        let h = unsafe { ll_portal_open(kind, stop.as_ptr() as *const u8, &mut why) };
        if h.is_null() {
            return Err(if why == 1 {
                Trouble::Cancelled
            } else {
                Trouble::Why("Your desktop didn't let Lantern Link show that. Try again, or restart the PC if it keeps happening.".into())
            });
        }
        Ok(Box::new(Shared { h, n: 0 }) as Box<dyn Eye>)
    })
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// "Lantern Link: video from ..." as a camera other apps can pick.
struct PwCamera {
    h: *mut c_void,
    size: (usize, usize),
    room: Vec<u8>,
}

// SAFETY: the C++ side guards its pictures with a mutex and runs PipeWire on
// the camera's own loop thread.
unsafe impl Send for PwCamera {}

impl Drop for PwCamera {
    fn drop(&mut self) {
        // SAFETY: a live handle, freed once.
        unsafe { ll_vcam_free(self.h) }
    }
}

impl CameraOut for PwCamera {
    fn watched(&self) -> bool {
        // SAFETY: a live handle.
        unsafe { ll_vcam_watched(self.h) != 0 }
    }
    fn alive(&self) -> bool {
        // SAFETY: a live handle.
        unsafe { ll_vcam_alive(self.h) != 0 }
    }
    fn show(&mut self, shot: &Shot) {
        let p = if (shot.w, shot.h) == self.size {
            &shot.pixels
        } else {
            onto(shot, self.size.0, self.size.1, &mut self.room);
            &self.room
        };
        // SAFETY: the bytes live until the call returns.
        unsafe { ll_vcam_push(self.h, p.as_ptr(), p.len()) }
    }
}

/// The real one for this PC.
pub fn system() -> VideoSystem {
    if std::env::var_os("LANTERN_LINK_PRETEND_VIDEO").is_some() {
        return VideoSystem {
            open_out: camera_out(),
            ..crate::video::pretend()
        };
    }
    let mut kinds = 0;
    VideoSystem {
        list: Box::new(move || {
            // On X11 the screens can be read without the desktop's dialog,
            // which some desktops offer there and then can't show.
            let wayland = wayland();
            let (screens, windows) = if wayland {
                Default::default()
            } else {
                x11::list()
            };
            // Asked until it answers: what the desktop can doesn't change
            // while it runs, but it may be slow to start.
            if screens.is_empty() && kinds == 0 {
                // SAFETY: no arguments.
                kinds = unsafe { ll_portal_kinds() };
            }
            let k = if screens.is_empty() { kinds } else { 0 };
            let mut t = Things {
                asks_screen: k & 1 != 0,
                asks_window: k & 2 != 0,
                cameras: camera::list(),
                screens,
                windows,
            };
            if t.asks_window {
                t.windows.clear();
            }
            t
        }),
        open: Box::new(|what, id| match what {
            What::Camera => camera::open(id),
            _ if id.is_empty() => open_shared(what),
            _ => x11::open(id),
        }),
        open_out: camera_out(),
        card: Some(Box::new(PcCard::default())),
    }
}

/// Wayland: there the X server only sees X11 apps, and black screens.
fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland")
}

#[allow(clippy::type_complexity)]
fn camera_out()
-> Option<Box<dyn FnMut(&str, &str, (usize, usize)) -> Option<Box<dyn CameraOut>> + Send>> {
    Some(Box::new(|name, label, size| {
        // SAFETY: the strings live until the call returns.
        let h = unsafe {
            ll_vcam_new(
                c(name).as_ptr(),
                c(label).as_ptr(),
                size.0 as u32,
                size.1 as u32,
            )
        };
        (!h.is_null()).then(|| {
            Box::new(PwCamera {
                h,
                size,
                room: Vec::new(),
            }) as Box<dyn CameraOut>
        })
    }))
}

/// A list entry with a name fit to show.
pub fn thing(id: String, label: &str, fallback: &str) -> Thing {
    let label: String = lantern_link::link_api::clean_name(label);
    Thing {
        id,
        label: if label.is_empty() {
            fallback.into()
        } else {
            label
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card's driver that crashes, hangs or says no takes nothing down.
    #[test]
    fn a_look_for_a_card_ends_whatever_happens() {
        let sh = |what: &str| says_yes(Command::new("sh").args(["-c", what]));
        assert!(sh("exit 0"));
        assert!(!sh("exit 1") && !sh("kill -SEGV $$"));
        assert!(!says_yes(&mut Command::new("/no/such/program")));
        let from = std::time::Instant::now();
        assert!(!sh("exec sleep 60"));
        assert!(from.elapsed() < Duration::from_secs(15));
        // (This program isn't the app, so it has no answer.)
        assert!(!PcCard::default().there());
        let no = PcCard::default().packer(320, 192, 60, 1_000_000, false);
        assert_eq!(no.err().unwrap(), "no graphics card here packs AV1");
    }
    use std::time::Instant;

    unsafe extern "C" {
        fn lantern_link_app_new(name: *const c_char) -> *mut c_void;
    }

    fn first(eye: &mut dyn Eye, secs: u64) -> Option<Taken> {
        let mut t = Taken::default();
        let until = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < until {
            match eye.look(&mut t, Duration::from_millis(50)) {
                Look::New => return Some(t),
                Look::Same => {}
                Look::Gone => return None,
            }
        }
        None
    }

    /// Needs PipeWire, WirePlumber and tests/helpers/fake_portal.cpp running
    /// on this session's D-Bus (LANTERN_PORTAL says how it acts).
    #[test]
    #[ignore]
    fn a_screen_shared_by_the_desktop() {
        let how = std::env::var("LANTERN_PORTAL").unwrap_or_default();
        // Qt's event loops need the app object, as in the app
        // (QT_QPA_PLATFORM=offscreen).
        // SAFETY: made once, before any other use of Qt here.
        unsafe { lantern_link_app_new(c"test".as_ptr()) };
        // SAFETY: no arguments.
        assert_eq!(unsafe { ll_portal_kinds() }, 3);
        let stop = AtomicBool::new(false);
        let open = open_shared(What::Screen);
        if how == "slow" {
            // The person presses Stop here while the dialog is still open.
            let t = Instant::now();
            let got = std::thread::scope(|s| {
                s.spawn(|| {
                    std::thread::sleep(Duration::from_millis(600));
                    stop.store(true, std::sync::atomic::Ordering::SeqCst);
                });
                open(&stop)
            });
            assert!(matches!(got, Err(Trouble::Cancelled)));
            assert!(t.elapsed() < Duration::from_secs(3));
            return;
        }
        let got = open(&stop);
        if how == "no" {
            assert!(matches!(got, Err(Trouble::Cancelled)));
            return;
        }
        let mut eye = got.unwrap_or_else(|_| panic!("not shared"));
        if how == "swap" {
            // A webcam is joined to it: that's never shown, and this ends.
            let (mut n, mut white) = (0, 0);
            let mut t = Taken::default();
            let until = Instant::now() + Duration::from_secs(5);
            let ended = loop {
                match eye.look(&mut t, Duration::from_millis(50)) {
                    Look::New if t.data[..3] == [255; 3] => white += 1,
                    Look::New => n += 1,
                    Look::Same => {}
                    Look::Gone => break true,
                }
                if Instant::now() > until {
                    break false;
                }
            };
            println!("LIVE {n} of the screen, {white} of the webcam, ended {ended}");
            assert!(n > 20 && white == 0 && ended);
            return;
        }
        let t = first(eye.as_mut(), 8).expect("a picture");
        assert_eq!((t.w, t.h, t.stride), (640, 480, 2560));
        assert_eq!(t.format, Some(Format::Bgrx));
        assert_eq!((t.data[0], t.data[1], t.data[400 * 4 + 1]), (200, 40, 90));
        let t0 = Instant::now();
        let mut n = 0;
        let mut t = Taken::default();
        while t0.elapsed() < Duration::from_secs(1) {
            n += (eye.look(&mut t, Duration::from_millis(50)) == Look::New) as i32;
        }
        assert!(n > 40, "moves smoothly: {n} pictures in a second");
        // Nobody watches: paused, and then on again with a new picture.
        for _ in 0..10 {
            assert!(eye.rest(Duration::from_millis(50)));
        }
        assert!(first(eye.as_mut(), 3).is_some(), "it goes on after a rest");
        if how == "end" {
            // The person stops sharing from the desktop's own sign.
            let until = Instant::now() + Duration::from_secs(4);
            while eye.rest(Duration::from_millis(50)) {
                assert!(Instant::now() < until, "the end is noticed");
            }
        }
    }
}
