// SPDX-License-Identifier: GPL-3.0-or-later AND CC-BY-4.0
// Copyright (C) 2026 Lantern Link contributors
//! The window's icons: the same Solar "Bold Duotone" icons as the Linux
//! window (Solar icons by 480 Design, CC BY 4.0; see THIRD_PARTY_NOTICES.md),
//! read from the drawing paths the Linux window already carries
//! (app/qml/LanternLink/style/IconPaths.qml) and turned into curves Windows
//! can draw.

use std::collections::HashMap;

/// One closed or open outline: a start point, then cubic curves
/// (two control points and an end point each).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Figure {
    pub start: (f32, f32),
    pub curves: Vec<[f32; 6]>,
    pub closed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub opacity: f32,
    /// "evenodd" filling (holes), else "nonzero".
    pub even_odd: bool,
    pub figures: Vec<Figure>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    pub layers: Vec<Layer>,
}

/// The size the paths are drawn at (24 by 24).
pub const VIEW: f32 = 24.0;

const SOURCE: &str = include_str!("../../../app/qml/LanternLink/style/IconPaths.qml");

/// Every icon, by name ("pcs", "add", "away", "gear", ...).
pub fn all() -> HashMap<String, Icon> {
    let mut out = HashMap::new();
    let (Some(a), Some(b)) = (SOURCE.find("({"), SOURCE.rfind("})")) else {
        return out;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&SOURCE[a + 1..b + 1]) else {
        return out;
    };
    let Some(icons) = v["icons"].as_object() else {
        return out;
    };
    for (name, icon) in icons {
        let layers = icon["layers"]
            .as_array()
            .map(|ls| {
                ls.iter()
                    .map(|l| Layer {
                        opacity: l["op"].as_f64().unwrap_or(1.0) as f32,
                        even_odd: l["rule"] == "evenodd",
                        figures: parse(l["d"].as_str().unwrap_or("")),
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.insert(name.clone(), Icon { layers });
    }
    out
}

struct Tokens<'a> {
    s: &'a [u8],
    i: usize,
}

impl Tokens<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len()
            && (self.s[self.i] == b' '
                || self.s[self.i] == b','
                || self.s[self.i].is_ascii_whitespace())
        {
            self.i += 1;
        }
    }
    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() && c != b'e' && c != b'E' {
            self.i += 1;
            Some(c)
        } else {
            None
        }
    }
    fn has_number(&mut self) -> bool {
        self.skip();
        self.s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_digit() || *c == b'-' || *c == b'+' || *c == b'.')
    }
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.i;
        let mut seen_dot = false;
        let mut seen_e = false;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        while let Some(&c) = self.s.get(self.i) {
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !seen_dot && !seen_e {
                seen_dot = true;
                self.i += 1;
            } else if (c == b'e' || c == b'E') && !seen_e {
                seen_e = true;
                self.i += 1;
                if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()?
            .parse()
            .ok()
    }
    /// An arc's 0 or 1 flag, which may be written with no space after it.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }
}

/// An SVG path's outlines (M, L, H, V, C, S, A and Z, either case), with
/// every piece as a cubic curve.
pub fn parse(d: &str) -> Vec<Figure> {
    let mut t = Tokens {
        s: d.as_bytes(),
        i: 0,
    };
    let mut figs: Vec<Figure> = Vec::new();
    let mut cur = (0.0f32, 0.0f32);
    let mut start = (0.0f32, 0.0f32);
    let mut last_ctrl: Option<(f32, f32)> = None;
    let mut cmd = 0u8;
    // After Z, drawing goes on from the start point in a new outline.
    let mut need_figure = false;
    let line = |figs: &mut Vec<Figure>, a: (f32, f32), b: (f32, f32)| {
        if let Some(f) = figs.last_mut() {
            f.curves.push([a.0, a.1, b.0, b.1, b.0, b.1]);
        }
    };
    loop {
        if let Some(c) = t.command() {
            cmd = c;
        } else if !t.has_number() || cmd == 0 {
            break;
        }
        let rel = cmd.is_ascii_lowercase();
        if need_figure && !matches!(cmd, b'M' | b'm' | b'Z' | b'z') {
            figs.push(Figure {
                start: cur,
                ..Default::default()
            });
        }
        need_figure = false;
        let base = if rel { cur } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            b'M' => {
                let (Some(x), Some(y)) = (t.number(), t.number()) else {
                    break;
                };
                cur = (base.0 + x, base.1 + y);
                start = cur;
                figs.push(Figure {
                    start: cur,
                    ..Default::default()
                });
                last_ctrl = None;
                // Further pairs after a move are lines.
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let (Some(x), Some(y)) = (t.number(), t.number()) else {
                    break;
                };
                let to = (base.0 + x, base.1 + y);
                line(&mut figs, cur, to);
                cur = to;
                last_ctrl = None;
            }
            b'H' => {
                let Some(x) = t.number() else { break };
                let to = (if rel { cur.0 + x } else { x }, cur.1);
                line(&mut figs, cur, to);
                cur = to;
                last_ctrl = None;
            }
            b'V' => {
                let Some(y) = t.number() else { break };
                let to = (cur.0, if rel { cur.1 + y } else { y });
                line(&mut figs, cur, to);
                cur = to;
                last_ctrl = None;
            }
            b'C' => {
                let mut v = [0.0f32; 6];
                for x in v.iter_mut() {
                    let Some(n) = t.number() else { return figs };
                    *x = n;
                }
                let c = [
                    base.0 + v[0],
                    base.1 + v[1],
                    base.0 + v[2],
                    base.1 + v[3],
                    base.0 + v[4],
                    base.1 + v[5],
                ];
                if let Some(f) = figs.last_mut() {
                    f.curves.push(c);
                }
                last_ctrl = Some((c[2], c[3]));
                cur = (c[4], c[5]);
            }
            b'S' => {
                let mut v = [0.0f32; 4];
                for x in v.iter_mut() {
                    let Some(n) = t.number() else { return figs };
                    *x = n;
                }
                let c1 = last_ctrl.map_or(cur, |p| (2.0 * cur.0 - p.0, 2.0 * cur.1 - p.1));
                let c = [
                    c1.0,
                    c1.1,
                    base.0 + v[0],
                    base.1 + v[1],
                    base.0 + v[2],
                    base.1 + v[3],
                ];
                if let Some(f) = figs.last_mut() {
                    f.curves.push(c);
                }
                last_ctrl = Some((c[2], c[3]));
                cur = (c[4], c[5]);
            }
            b'A' => {
                let (Some(rx), Some(ry), Some(rot)) = (t.number(), t.number(), t.number()) else {
                    break;
                };
                let (Some(large), Some(sweep)) = (t.flag(), t.flag()) else {
                    break;
                };
                let (Some(x), Some(y)) = (t.number(), t.number()) else {
                    break;
                };
                let to = (base.0 + x, base.1 + y);
                if let Some(f) = figs.last_mut() {
                    f.curves.extend(arc(cur, rx, ry, rot, large, sweep, to));
                }
                cur = to;
                last_ctrl = None;
            }
            b'Z' => {
                if let Some(f) = figs.last_mut() {
                    f.closed = true;
                }
                cur = start;
                last_ctrl = None;
                need_figure = true;
                if t.has_number() {
                    break;
                }
            }
            _ => break,
        }
    }
    figs.retain(|f| !f.curves.is_empty());
    figs
}

/// An SVG arc as cubic curves (the SVG spec's centre form, split into
/// pieces of at most a quarter turn).
fn arc(
    from: (f32, f32),
    rx: f32,
    ry: f32,
    rot_deg: f32,
    large: bool,
    sweep: bool,
    to: (f32, f32),
) -> Vec<[f32; 6]> {
    let (x1, y1, x2, y2) = (from.0 as f64, from.1 as f64, to.0 as f64, to.1 as f64);
    let mut rx = (rx as f64).abs();
    let mut ry = (ry as f64).abs();
    if rx == 0.0 || ry == 0.0 || (x1 == x2 && y1 == y2) {
        return vec![[from.0, from.1, to.0, to.1, to.0, to.1]];
    }
    let phi = (rot_deg as f64).to_radians();
    let (cp, sp) = (phi.cos(), phi.sin());
    let dx = (x1 - x2) / 2.0;
    let dy = (y1 - y2) / 2.0;
    let x1p = cp * dx + sp * dy;
    let y1p = -sp * dx + cp * dy;
    let lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lam > 1.0 {
        rx *= lam.sqrt();
        ry *= lam.sqrt();
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut co = (num / den).max(0.0).sqrt();
    if large == sweep {
        co = -co;
    }
    let cxp = co * rx * y1p / ry;
    let cyp = -co * ry * x1p / rx;
    let cx = cp * cxp - sp * cyp + (x1 + x2) / 2.0;
    let cy = sp * cxp + cp * cyp + (y1 + y2) / 2.0;
    let ang = |ux: f64, uy: f64, vx: f64, vy: f64| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    let t1 = ang(1.0, 0.0, (x1p - cxp) / rx, (y1p - cyp) / ry);
    let mut dt = ang(
        (x1p - cxp) / rx,
        (y1p - cyp) / ry,
        (-x1p - cxp) / rx,
        (-y1p - cyp) / ry,
    );
    if !sweep && dt > 0.0 {
        dt -= std::f64::consts::TAU;
    } else if sweep && dt < 0.0 {
        dt += std::f64::consts::TAU;
    }
    let n = (dt.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = dt / n as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let point = |t: f64| {
        let (c, s) = (t.cos(), t.sin());
        (
            cx + rx * c * cp - ry * s * sp,
            cy + rx * c * sp + ry * s * cp,
        )
    };
    let deriv = |t: f64| {
        let (c, s) = (t.cos(), t.sin());
        (-rx * s * cp - ry * c * sp, -rx * s * sp + ry * c * cp)
    };
    let mut out = Vec::with_capacity(n);
    let mut a = t1;
    for i in 0..n {
        let b = a + step;
        let p0 = point(a);
        let p3 = if i + 1 == n { (x2, y2) } else { point(b) };
        let d0 = deriv(a);
        let d3 = deriv(b);
        out.push([
            (p0.0 + k * d0.0) as f32,
            (p0.1 + k * d0.1) as f32,
            (p3.0 - k * d3.0) as f32,
            (p3.1 - k * d3.1) as f32,
            p3.0 as f32,
            p3.1 as f32,
        ]);
        a = b;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_the_window_uses_is_read() {
        let all = all();
        for name in [
            "pcs", "add", "away", "gear", "lock", "pause", "play", "remove", "chev", "warn",
            "shield", "eye", "eye-off", "copy", "bug", "router", "home", "check",
        ] {
            let i = all.get(name).unwrap_or_else(|| panic!("{name} is missing"));
            assert!(
                !i.layers.is_empty() && i.layers.iter().all(|l| !l.figures.is_empty()),
                "{name} has nothing to draw"
            );
            for l in &i.layers {
                for f in &l.figures {
                    for c in &f.curves {
                        assert!(
                            c.iter().all(|v| v.is_finite() && (-2.0..=26.0).contains(v)),
                            "{name}: {c:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn lines_curves_and_arcs_land_where_they_should() {
        let f = parse("M2 2H10V10h-4l-2 -2Z");
        assert_eq!(f.len(), 1);
        assert!(f[0].closed);
        let ends: Vec<(f32, f32)> = f[0].curves.iter().map(|c| (c[4], c[5])).collect();
        assert_eq!(
            ends,
            vec![(10.0, 2.0), (10.0, 10.0), (6.0, 10.0), (4.0, 8.0)]
        );
        // A half circle of radius 5 from (0,5) to (10,5) passes (5,0) or (5,10).
        let f = parse("M0 5a5 5 0 0 1 10 0");
        let last = f[0].curves.last().unwrap();
        assert!((last[4] - 10.0).abs() < 1e-3 && (last[5] - 5.0).abs() < 1e-3);
        let mid = f[0].curves[0];
        assert!(
            (mid[4] - 5.0).abs() < 1e-3 && (mid[5] - 0.0).abs() < 1e-3,
            "{mid:?}"
        );
        // Flags written with no spaces, and numbers run together.
        let f = parse("M1 1a1 1 0 011-1L.5.5");
        let ends: Vec<(f32, f32)> = f[0].curves.iter().map(|c| (c[4], c[5])).collect();
        assert_eq!(ends.last(), Some(&(0.5, 0.5)));
        assert!(
            ends.iter()
                .any(|e| (e.0 - 2.0).abs() < 1e-4 && e.1.abs() < 1e-4),
            "{ends:?}"
        );
        // Drawing on after Z starts a new outline at the start point.
        let f = parse("M0 0H4V4ZM6 6h1zl1 1");
        assert_eq!(f.len(), 3);
        assert_eq!(f[2].start, (6.0, 6.0));
    }
}
