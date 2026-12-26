// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Where Lantern Link's video comes from and goes to on this PC, behind
//! small traits so the engine's tests run with pretend screens. The real
//! ones are src/video_linux.rs here and wincapture.rs in the Windows app.
//!
//! Privacy: nothing is ever captured before the person picks it and presses
//! Show, for that one time. What was picked isn't saved. The names of
//! screens and windows stay on this PC: the other PC only hears "a screen",
//! "a window" or "a camera".

use lantern_link::video::What;
use lantern_video::card::Card;
use lantern_video::live::{Eye, OpenEye, Shot, Trouble};
use lantern_video::plan::Wish;
use std::sync::Arc;

/// Something to show, as listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thing {
    /// This PC's own name for it, good until the next list.
    pub id: String,
    pub label: String,
}

/// What there is to show on this PC.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Things {
    /// The desktop asks which screen or window in its own dialog, so the
    /// lists of those are empty.
    pub asks_screen: bool,
    pub asks_window: bool,
    pub screens: Vec<Thing>,
    pub windows: Vec<Thing>,
    pub cameras: Vec<Thing>,
}

impl Things {
    /// The list for one kind, and whether the desktop asks instead.
    pub fn of(&self, what: What) -> (&[Thing], bool) {
        match what {
            What::Screen => (&self.screens, self.asks_screen),
            What::Window => (&self.windows, self.asks_window),
            What::Camera => (&self.cameras, false),
        }
    }
}

/// A camera device on this PC that shows video from another one.
pub trait CameraOut: Send {
    /// An app is using it now.
    fn watched(&self) -> bool;
    fn alive(&self) -> bool;
    fn show(&mut self, shot: &Shot);
}

type List = Box<dyn FnMut() -> Things + Send>;
pub type Open = Box<dyn Fn(What, &str) -> OpenEye + Send>;
/// Device name, the name shown, and the size of its pictures.
pub type OpenOut = Box<dyn FnMut(&str, &str, (usize, usize)) -> Option<Box<dyn CameraOut>> + Send>;

pub struct VideoSystem {
    /// Lists what can be shown. May take a moment: it runs on its own thread.
    pub list: List,
    pub open: Open,
    /// `None` where this system can't have such a device.
    pub open_out: Option<OpenOut>,
    /// A graphics card that may pack AV1, where this system has a way to one.
    pub card: Option<Box<dyn Card>>,
}

impl VideoSystem {
    /// Nothing to show: for tests that aren't about video.
    pub fn none() -> VideoSystem {
        VideoSystem {
            list: Box::new(Things::default),
            open: Box::new(|_, _| {
                Box::new(|_| Err(Trouble::Why("There's nothing to show.".into())))
            }),
            open_out: None,
            card: None,
        }
    }
}

/// How the person likes the video, per paired PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quality {
    /// Rows: 720, 1080, 1440 or 2160.
    pub rows: usize,
    pub fps: u32,
    /// "Text and desktop" rather than "Games and video".
    pub sharp: bool,
}

pub const ROWS: [usize; 4] = [720, 1080, 1440, 2160];
pub const RATES: [u32; 2] = [30, 60];

impl Default for Quality {
    fn default() -> Quality {
        Quality {
            rows: 1080,
            fps: 60,
            sharp: false,
        }
    }
}

impl Quality {
    pub fn wish(self) -> Wish {
        Wish {
            // Wide enough for ultra-wide screens to keep their rows.
            max: (self.rows * 64 / 27, self.rows),
            fps: self.fps,
            sharp: self.sharp,
        }
    }

    /// Only values the window offers.
    pub fn sane(self) -> Quality {
        let d = Quality::default();
        Quality {
            rows: if ROWS.contains(&self.rows) {
                self.rows
            } else {
                d.rows
            },
            fps: if RATES.contains(&self.fps) {
                self.fps
            } else {
                d.fps
            },
            sharp: self.sharp,
        }
    }
}

pub fn what_from_key(k: &str) -> Option<What> {
    [What::Screen, What::Window, What::Camera]
        .into_iter()
        .find(|w| w.key() == k)
}

/// Pretend screens, for trying the window and for checks by hand
/// (LANTERN_LINK_PRETEND_VIDEO=1): made-up moving pictures only.
pub fn pretend() -> VideoSystem {
    let one = |id: &str, label: &str| Thing {
        id: id.into(),
        label: label.into(),
    };
    VideoSystem {
        list: Box::new(move || Things {
            screens: vec![one("s1", "Pretend screen (1920 x 1080)")],
            windows: vec![one("w1", "Pretend window")],
            cameras: vec![one("c1", "Pretend camera")],
            ..Things::default()
        }),
        open: Box::new(|what, _| {
            let (w, h, fps) = match what {
                What::Screen => (1920, 1080, 60),
                What::Window => (1000, 700, 60),
                What::Camera => (640, 480, 30),
            };
            Box::new(move |_| {
                Ok(Box::new(lantern_video::live::Pretend::new(w, h, fps)) as Box<dyn Eye>)
            })
        }),
        open_out: None,
        card: None,
    }
}

/// A picture shown at another size: kept whole, with black around it, for a
/// camera device whose size can't change.
pub fn onto(shot: &Shot, w: usize, h: usize, out: &mut Vec<u8>) {
    if (shot.w, shot.h) == (w, h) {
        out.clear();
        out.extend_from_slice(&shot.pixels);
        return;
    }
    out.clear();
    out.resize(w * h * 4, 0);
    if shot.w == 0 || shot.h == 0 {
        return;
    }
    let s = (w as f64 / shot.w as f64).min(h as f64 / shot.h as f64);
    let (tw, th) = (
        ((shot.w as f64 * s) as usize).clamp(1, w),
        ((shot.h as f64 * s) as usize).clamp(1, h),
    );
    let (x0, y0) = ((w - tw) / 2, (h - th) / 2);
    let across: Vec<usize> = (0..tw).map(|x| x * shot.w / tw * 4).collect();
    for y in 0..th {
        let src = &shot.pixels[y * shot.h / th * shot.w * 4..][..shot.w * 4];
        let dst = &mut out[((y0 + y) * w + x0) * 4..][..tw * 4];
        for (d, x) in dst.chunks_exact_mut(4).zip(&across) {
            d.copy_from_slice(&src[*x..x + 4]);
        }
    }
}

/// The shot type the window reads.
pub type Picture = Arc<Shot>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_from_a_file_is_only_what_the_window_offers() {
        let q = Quality {
            rows: 99999,
            fps: 0,
            sharp: true,
        }
        .sane();
        assert_eq!(
            q,
            Quality {
                sharp: true,
                ..Quality::default()
            }
        );
        assert_eq!(Quality::default().wish().max.1, 1080);
        assert!(Quality::default().wish().max.0 >= 2520);
    }

    #[test]
    fn a_picture_of_another_shape_gets_black_around_it() {
        let shot = Shot {
            n: 1,
            w: 4,
            h: 2,
            pixels: vec![200; 32],
        };
        let mut out = Vec::new();
        onto(&shot, 8, 8, &mut out);
        assert_eq!(out.len(), 256);
        let at = |x: usize, y: usize| out[(y * 8 + x) * 4];
        assert_eq!(
            (at(0, 0), at(0, 1), at(0, 2), at(7, 5), at(3, 6)),
            (0, 0, 200, 200, 0)
        );
        onto(&shot, 4, 2, &mut out);
        assert_eq!(out, shot.pixels);
    }
}
