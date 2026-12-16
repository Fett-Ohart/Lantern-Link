// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Smooth drawing for the window through GDI+, which every Windows has,
//! reached through its system calls directly (no outside library). Small
//! wrappers that free what they make.

#![allow(non_snake_case)]

use crate::icons::{Icon, VIEW};
use std::ffi::c_void;
use std::ptr::null_mut;

type G = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> RectF {
        RectF { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PointF {
    x: f32,
    y: f32,
}

#[repr(C)]
struct StartupInput {
    version: u32,
    callback: *mut c_void,
    no_thread: i32,
    no_codecs: i32,
}

#[link(name = "gdiplus")]
unsafe extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const StartupInput, output: *mut c_void) -> i32;
    fn GdipCreateFromHDC(hdc: *mut c_void, g: *mut G) -> i32;
    fn GdipDeleteGraphics(g: G) -> i32;
    fn GdipSetSmoothingMode(g: G, mode: i32) -> i32;
    fn GdipSetTextRenderingHint(g: G, hint: i32) -> i32;
    fn GdipSetPixelOffsetMode(g: G, mode: i32) -> i32;
    fn GdipCreateSolidFill(argb: u32, brush: *mut G) -> i32;
    fn GdipCreateLineBrush(
        p1: *const PointF,
        p2: *const PointF,
        c1: u32,
        c2: u32,
        wrap: i32,
        brush: *mut G,
    ) -> i32;
    fn GdipDeleteBrush(b: G) -> i32;
    fn GdipCreatePen1(argb: u32, width: f32, unit: i32, pen: *mut G) -> i32;
    fn GdipDeletePen(p: G) -> i32;
    fn GdipCreatePath(fill_mode: i32, path: *mut G) -> i32;
    fn GdipDeletePath(p: G) -> i32;
    fn GdipAddPathArc(p: G, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    fn GdipAddPathBeziers(p: G, pts: *const PointF, n: i32) -> i32;
    fn GdipStartPathFigure(p: G) -> i32;
    fn GdipClosePathFigure(p: G) -> i32;
    fn GdipFillPath(g: G, b: G, p: G) -> i32;
    fn GdipDrawPath(g: G, pen: G, p: G) -> i32;
    fn GdipFillRectangle(g: G, b: G, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipFillEllipse(g: G, b: G, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipNewPrivateFontCollection(c: *mut G) -> i32;
    fn GdipPrivateAddMemoryFont(c: G, mem: *const c_void, len: i32) -> i32;
    fn GdipCreateFontFamilyFromName(name: *const u16, c: G, fam: *mut G) -> i32;
    fn GdipCreateFont(fam: G, size: f32, style: i32, unit: i32, font: *mut G) -> i32;
    fn GdipDeleteFont(f: G) -> i32;
    fn GdipCreateStringFormat(flags: i32, lang: u16, fmt: *mut G) -> i32;
    fn GdipDeleteStringFormat(f: G) -> i32;
    fn GdipSetStringFormatAlign(f: G, a: i32) -> i32;
    fn GdipSetStringFormatLineAlign(f: G, a: i32) -> i32;
    fn GdipSetStringFormatTrimming(f: G, t: i32) -> i32;
    fn GdipDrawString(g: G, s: *const u16, len: i32, font: G, r: *const RectF, fmt: G, b: G)
    -> i32;
    fn GdipMeasureString(
        g: G,
        s: *const u16,
        len: i32,
        font: G,
        r: *const RectF,
        fmt: G,
        out: *mut RectF,
        chars: *mut i32,
        lines: *mut i32,
    ) -> i32;
    fn GdipResetClip(g: G) -> i32;
    fn GdipSetClipRect(g: G, x: f32, y: f32, w: f32, h: f32, mode: i32) -> i32;
    fn GdipScaleWorldTransform(g: G, sx: f32, sy: f32, order: i32) -> i32;
    fn GdipSetInterpolationMode(g: G, mode: i32) -> i32;
    fn GdipCreateBitmapFromStream(stream: *mut c_void, img: *mut G) -> i32;
    fn GdipDrawImageRect(g: G, img: G, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipCreateHICONFromBitmap(img: G, icon: *mut *mut c_void) -> i32;
    fn GdipDisposeImage(img: G) -> i32;
}

#[link(name = "shlwapi")]
unsafe extern "system" {
    fn SHCreateMemStream(data: *const u8, len: u32) -> *mut c_void;
}

/// A picture (PNG) read from bytes built into the app.
pub struct Picture(G);

unsafe impl Send for Picture {}

impl Picture {
    pub fn from_png(data: &'static [u8]) -> Option<Picture> {
        // SAFETY: the stream copies the bytes; it's released once the
        // bitmap holds what it needs (GDI+ keeps its own reference).
        unsafe {
            let stream = SHCreateMemStream(data.as_ptr(), data.len() as u32);
            if stream.is_null() {
                return None;
            }
            let mut img = null_mut();
            let ok = GdipCreateBitmapFromStream(stream, &mut img) == 0;
            // IUnknown::Release is the third entry of the stream's table.
            let vtbl = *(stream as *const *const usize);
            let release: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
            if !ok {
                release(stream);
                return None;
            }
            // GDI+ reads the stream lazily, so it stays alive with the bitmap.
            Some(Picture(img))
        }
    }

    /// A Windows icon made from the picture (for the title bar and taskbar).
    pub fn icon(&self) -> *mut c_void {
        let mut h = null_mut();
        // SAFETY: a live bitmap.
        unsafe { GdipCreateHICONFromBitmap(self.0, &mut h) };
        h
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: made in from_png, freed once.
        unsafe { GdipDisposeImage(self.0) };
    }
}

/// Start GDI+ once for the app.
pub fn startup() -> bool {
    let mut token = 0usize;
    let input = StartupInput {
        version: 1,
        callback: null_mut(),
        no_thread: 0,
        no_codecs: 0,
    };
    // SAFETY: the documented start-up, once.
    unsafe { GdiplusStartup(&mut token, &input, null_mut()) == 0 }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The Manrope weights the window uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
    Bold,
}

/// Manrope, loaded from the app itself (it's shipped with the Linux
/// window too; SIL Open Font License). Each weight is its own family here.
pub struct Fonts {
    coll: G,
    families: Vec<(Weight, G)>,
}

unsafe impl Send for Fonts {}

impl Fonts {
    pub fn load() -> Fonts {
        let files: [(Weight, &'static [u8]); 4] = [
            (
                Weight::Regular,
                include_bytes!("../../../app/qml/LanternLink/fonts/Manrope-Regular.ttf"),
            ),
            (
                Weight::Medium,
                include_bytes!("../../../app/qml/LanternLink/fonts/Manrope-Medium.ttf"),
            ),
            (
                Weight::SemiBold,
                include_bytes!("../../../app/qml/LanternLink/fonts/Manrope-SemiBold.ttf"),
            ),
            (
                Weight::Bold,
                include_bytes!("../../../app/qml/LanternLink/fonts/Manrope-Bold.ttf"),
            ),
        ];
        let mut families = Vec::new();
        let mut coll = null_mut();
        // SAFETY: a private collection holding fonts from memory that lives
        // as long as the program (they're built in).
        unsafe {
            GdipNewPrivateFontCollection(&mut coll);
            for (w, data) in files {
                GdipPrivateAddMemoryFont(coll, data.as_ptr().cast(), data.len() as i32);
                let _ = w;
            }
            for (w, name) in [
                (Weight::Regular, "Manrope"),
                (Weight::Medium, "Manrope Medium"),
                (Weight::SemiBold, "Manrope SemiBold"),
                (Weight::Bold, "Manrope"),
            ] {
                let mut n = wide(name);
                n.push(0);
                let mut fam = null_mut();
                if GdipCreateFontFamilyFromName(n.as_ptr(), coll, &mut fam) == 0 {
                    families.push((w, fam));
                }
            }
            // If Manrope couldn't be read, fall back to Windows' own font.
            if families.is_empty() {
                let n: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
                let mut fam = null_mut();
                if GdipCreateFontFamilyFromName(n.as_ptr(), null_mut(), &mut fam) == 0 {
                    families.push((Weight::Regular, fam));
                }
            }
        }
        Fonts { coll, families }
    }

    /// A font in pixels. Bold is Manrope's bold file drawn as bold.
    fn font(&self, size: f32, w: Weight) -> G {
        let fam = self
            .families
            .iter()
            .find(|(x, _)| *x == w)
            .or(self.families.first())
            .map(|(_, f)| *f)
            .unwrap_or(null_mut());
        let style = if w == Weight::Bold { 1 } else { 0 };
        let mut f = null_mut();
        // SAFETY: a family from this collection; unit 2 is pixels.
        unsafe { GdipCreateFont(fam, size, style, 2, &mut f) };
        f
    }

    pub fn ok(&self) -> bool {
        !self.coll.is_null() && !self.families.is_empty()
    }
}

/// Where text sits in its box.
#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// One frame's drawing.
pub struct Canvas<'a> {
    g: G,
    fonts: &'a Fonts,
}

impl<'a> Canvas<'a> {
    /// # Safety
    /// `hdc` must be a live device context that outlasts the canvas.
    pub unsafe fn on_hdc(hdc: *mut c_void, fonts: &'a Fonts) -> Option<Canvas<'a>> {
        let mut g = null_mut();
        // SAFETY: the caller keeps the device context alive.
        unsafe {
            if GdipCreateFromHDC(hdc, &mut g) != 0 {
                return None;
            }
            GdipSetSmoothingMode(g, 4);
            GdipSetPixelOffsetMode(g, 4);
            GdipSetTextRenderingHint(g, 4);
            GdipSetInterpolationMode(g, 7);
        }
        Some(Canvas { g, fonts })
    }

    fn with_brush(&self, argb: u32, f: impl FnOnce(G)) {
        let mut b = null_mut();
        // SAFETY: made, used once, freed.
        unsafe {
            if GdipCreateSolidFill(argb, &mut b) == 0 {
                f(b);
                GdipDeleteBrush(b);
            }
        }
    }

    /// Draw everything after this `k` times larger (for screens set
    /// above 100%), so the layout stays in plain pixels.
    pub fn scale(&self, k: f32) {
        // SAFETY: a plain call on this frame's graphics.
        unsafe { GdipScaleWorldTransform(self.g, k, k, 0) };
    }

    pub fn picture(&self, p: &Picture, r: RectF) {
        // SAFETY: a live picture and graphics.
        unsafe { GdipDrawImageRect(self.g, p.0, r.x, r.y, r.w, r.h) };
    }

    pub fn clip(&self, r: Option<RectF>) {
        // SAFETY: plain calls on this frame's graphics.
        unsafe {
            match r {
                Some(r) => GdipSetClipRect(self.g, r.x, r.y, r.w, r.h, 0),
                None => GdipResetClip(self.g),
            };
        }
    }

    pub fn fill_rect(&self, r: RectF, argb: u32) {
        // SAFETY: a live brush and graphics.
        self.with_brush(argb, |b| unsafe {
            GdipFillRectangle(self.g, b, r.x, r.y, r.w, r.h);
        });
    }

    /// A straight-line blend from `c1` at the top left to `c2` at the
    /// bottom right.
    pub fn gradient(&self, r: RectF, c1: u32, c2: u32) {
        let (p1, p2) = (
            PointF { x: r.x, y: r.y },
            PointF {
                x: r.right() + 1.0,
                y: r.bottom() + 1.0,
            },
        );
        let mut b = null_mut();
        // SAFETY: made, used once, freed.
        unsafe {
            if GdipCreateLineBrush(&p1, &p2, c1, c2, 0, &mut b) == 0 {
                GdipFillRectangle(self.g, b, r.x, r.y, r.w, r.h);
                GdipDeleteBrush(b);
            }
        }
    }

    pub fn dot(&self, cx: f32, cy: f32, radius: f32, argb: u32) {
        // SAFETY: a live brush and graphics.
        self.with_brush(argb, |b| unsafe {
            GdipFillEllipse(
                self.g,
                b,
                cx - radius,
                cy - radius,
                radius * 2.0,
                radius * 2.0,
            );
        });
    }

    fn rounded_path(r: RectF, radius: f32) -> G {
        let mut p = null_mut();
        let d = (radius * 2.0).min(r.w).min(r.h).max(0.1);
        // SAFETY: a new path, filled by the caller and freed there.
        unsafe {
            GdipCreatePath(0, &mut p);
            GdipAddPathArc(p, r.x, r.y, d, d, 180.0, 90.0);
            GdipAddPathArc(p, r.right() - d, r.y, d, d, 270.0, 90.0);
            GdipAddPathArc(p, r.right() - d, r.bottom() - d, d, d, 0.0, 90.0);
            GdipAddPathArc(p, r.x, r.bottom() - d, d, d, 90.0, 90.0);
            GdipClosePathFigure(p);
        }
        p
    }

    /// A rounded box, filled and (when `border` isn't 0) outlined.
    pub fn round(&self, r: RectF, radius: f32, fill: u32, border: u32, border_w: f32) {
        let p = Canvas::rounded_path(r, radius);
        // SAFETY: the path and brushes live through these calls.
        unsafe {
            if fill != 0 {
                self.with_brush(fill, |b| {
                    GdipFillPath(self.g, b, p);
                });
            }
            if border != 0 {
                let mut pen = null_mut();
                if GdipCreatePen1(border, border_w, 2, &mut pen) == 0 {
                    GdipDrawPath(self.g, pen, p);
                    GdipDeletePen(pen);
                }
            }
            GdipDeletePath(p);
        }
    }

    /// A Solar icon in a square, in one color (its lighter layers drawn
    /// at their own strength, as in the Linux window).
    pub fn icon(&self, icon: &Icon, x: f32, y: f32, size: f32, argb: u32) {
        let k = size / VIEW;
        let base_a = (argb >> 24) as f32 / 255.0;
        for l in &icon.layers {
            let mut p = null_mut();
            // SAFETY: a new path, filled once and freed.
            unsafe {
                GdipCreatePath(if l.even_odd { 0 } else { 1 }, &mut p);
                for f in &l.figures {
                    let mut pts = Vec::with_capacity(1 + f.curves.len() * 3);
                    pts.push(PointF {
                        x: x + f.start.0 * k,
                        y: y + f.start.1 * k,
                    });
                    for c in &f.curves {
                        for i in 0..3 {
                            pts.push(PointF {
                                x: x + c[i * 2] * k,
                                y: y + c[i * 2 + 1] * k,
                            });
                        }
                    }
                    GdipStartPathFigure(p);
                    GdipAddPathBeziers(p, pts.as_ptr(), pts.len() as i32);
                    // Icons are filled, so open and closed shapes alike
                    // are closed for filling.
                    GdipClosePathFigure(p);
                }
                let a = ((base_a * l.opacity).clamp(0.0, 1.0) * 255.0).round() as u32;
                self.with_brush((a << 24) | (argb & 0x00FF_FFFF), |b| {
                    GdipFillPath(self.g, b, p);
                });
                GdipDeletePath(p);
            }
        }
    }

    fn format(align: Align, wrap: bool, middle: bool) -> G {
        let mut f = null_mut();
        // SAFETY: a new format, freed by the caller. Flag 0x1000: no wrapping.
        unsafe {
            GdipCreateStringFormat(if wrap { 0 } else { 0x1000 }, 0, &mut f);
            GdipSetStringFormatAlign(
                f,
                match align {
                    Align::Left => 0,
                    Align::Center => 1,
                    Align::Right => 2,
                },
            );
            GdipSetStringFormatLineAlign(f, if middle { 1 } else { 0 });
            // Cut long text with "..." at the end of a word or character.
            GdipSetStringFormatTrimming(f, if wrap { 1 } else { 3 });
        }
        f
    }

    /// Text in a box: one line, or wrapped when `wrap` is true. Returns the
    /// height it took.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &self,
        s: &str,
        r: RectF,
        size: f32,
        w: Weight,
        argb: u32,
        align: Align,
        wrap: bool,
    ) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let ws = wide(s);
        let font = self.fonts.font(size, w);
        let fmt = Canvas::format(align, wrap, !wrap);
        let mut used = RectF::default();
        // SAFETY: the font, format and brush live through these calls.
        unsafe {
            let layout = RectF {
                h: if wrap { 10_000.0 } else { r.h },
                ..r
            };
            GdipMeasureString(
                self.g,
                ws.as_ptr(),
                ws.len() as i32,
                font,
                &layout,
                fmt,
                &mut used,
                null_mut(),
                null_mut(),
            );
            let draw = if wrap {
                RectF {
                    h: used.h.max(1.0) + 2.0,
                    ..r
                }
            } else {
                r
            };
            self.with_brush(argb, |b| {
                GdipDrawString(self.g, ws.as_ptr(), ws.len() as i32, font, &draw, fmt, b);
            });
            GdipDeleteStringFormat(fmt);
            GdipDeleteFont(font);
        }
        if wrap { used.h } else { r.h }
    }

    /// How wide one line of text is.
    pub fn measure(&self, s: &str, size: f32, w: Weight) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let ws = wide(s);
        let font = self.fonts.font(size, w);
        let fmt = Canvas::format(Align::Left, false, false);
        let mut used = RectF::default();
        // SAFETY: as in `text`.
        unsafe {
            let layout = RectF::new(0.0, 0.0, 10_000.0, 1000.0);
            GdipMeasureString(
                self.g,
                ws.as_ptr(),
                ws.len() as i32,
                font,
                &layout,
                fmt,
                &mut used,
                null_mut(),
                null_mut(),
            );
            GdipDeleteStringFormat(fmt);
            GdipDeleteFont(font);
        }
        used.w
    }

    /// How tall wrapped text is in a given width.
    pub fn measure_wrapped(&self, s: &str, width: f32, size: f32, w: Weight) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let ws = wide(s);
        let font = self.fonts.font(size, w);
        let fmt = Canvas::format(Align::Left, true, false);
        let mut used = RectF::default();
        // SAFETY: as in `text`.
        unsafe {
            let layout = RectF::new(0.0, 0.0, width, 10_000.0);
            GdipMeasureString(
                self.g,
                ws.as_ptr(),
                ws.len() as i32,
                font,
                &layout,
                fmt,
                &mut used,
                null_mut(),
                null_mut(),
            );
            GdipDeleteStringFormat(fmt);
            GdipDeleteFont(font);
        }
        used.h
    }
}

impl Drop for Canvas<'_> {
    fn drop(&mut self) {
        // SAFETY: made in on_hdc, freed once.
        unsafe { GdipDeleteGraphics(self.g) };
    }
}
