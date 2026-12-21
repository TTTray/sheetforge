//! Core 2D geometry: points, bulge polylines ("contours"), transforms and measurements.
//!
//! Every shape in SheetForge is a [`Contour`]: a list of vertices where each vertex carries the
//! *bulge* of the segment that leaves it (DXF LWPOLYLINE convention). A bulge of 0 is a straight
//! line; otherwise `bulge = tan(sweep / 4)`, positive for counter-clockwise arcs. This keeps true
//! arcs all the way from import through kerf offsetting to G2/G3 output.
//!
//! Internal units are millimetres.

use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};
use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

pub const EPS: f64 = 1e-9;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct V2 {
    pub x: f64,
    pub y: f64,
}

pub const fn v2(x: f64, y: f64) -> V2 {
    V2 { x, y }
}

impl V2 {
    pub const ZERO: V2 = v2(0.0, 0.0);
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn len2(self) -> f64 {
        self.x * self.x + self.y * self.y
    }
    pub fn dot(self, o: V2) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn cross(self, o: V2) -> f64 {
        self.x * o.y - self.y * o.x
    }
    pub fn norm(self) -> V2 {
        let l = self.len();
        if l < EPS { V2::ZERO } else { self * (1.0 / l) }
    }
    /// Left-hand perpendicular (rotate +90°).
    pub fn perp(self) -> V2 {
        v2(-self.y, self.x)
    }
    pub fn rot(self, a: f64) -> V2 {
        let (s, c) = a.sin_cos();
        v2(self.x * c - self.y * s, self.x * s + self.y * c)
    }
    pub fn dist(self, o: V2) -> f64 {
        (self - o).len()
    }
    pub fn lerp(self, o: V2, t: f64) -> V2 {
        self + (o - self) * t
    }
    pub fn angle(self) -> f64 {
        self.y.atan2(self.x)
    }
    pub fn from_angle(a: f64) -> V2 {
        v2(a.cos(), a.sin())
    }
    pub fn min(self, o: V2) -> V2 {
        v2(self.x.min(o.x), self.y.min(o.y))
    }
    pub fn max(self, o: V2) -> V2 {
        v2(self.x.max(o.x), self.y.max(o.y))
    }
    pub fn near(self, o: V2, tol: f64) -> bool {
        (self - o).len2() <= tol * tol
    }
}

impl Add for V2 {
    type Output = V2;
    fn add(self, o: V2) -> V2 {
        v2(self.x + o.x, self.y + o.y)
    }
}
impl AddAssign for V2 {
    fn add_assign(&mut self, o: V2) {
        self.x += o.x;
        self.y += o.y;
    }
}
impl Sub for V2 {
    type Output = V2;
    fn sub(self, o: V2) -> V2 {
        v2(self.x - o.x, self.y - o.y)
    }
}
impl SubAssign for V2 {
    fn sub_assign(&mut self, o: V2) {
        self.x -= o.x;
        self.y -= o.y;
    }
}
impl Mul<f64> for V2 {
    type Output = V2;
    fn mul(self, s: f64) -> V2 {
        v2(self.x * s, self.y * s)
    }
}
impl Neg for V2 {
    type Output = V2;
    fn neg(self) -> V2 {
        v2(-self.x, -self.y)
    }
}

/// Normalise an angle into (-PI, PI].
pub fn wrap_pi(a: f64) -> f64 {
    let mut a = a % TAU;
    if a <= -PI {
        a += TAU;
    } else if a > PI {
        a -= TAU;
    }
    a
}

// ---------------------------------------------------------------------------------------------
// Bounding boxes
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BBox {
    pub min: V2,
    pub max: V2,
}

impl Default for BBox {
    fn default() -> Self {
        BBox::EMPTY
    }
}

impl BBox {
    pub const EMPTY: BBox = BBox { min: v2(f64::INFINITY, f64::INFINITY), max: v2(f64::NEG_INFINITY, f64::NEG_INFINITY) };
    pub fn from_pts(a: V2, b: V2) -> BBox {
        BBox { min: a.min(b), max: a.max(b) }
    }
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y
    }
    pub fn add(&mut self, p: V2) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }
    pub fn union(&self, o: &BBox) -> BBox {
        BBox { min: self.min.min(o.min), max: self.max.max(o.max) }
    }
    pub fn w(&self) -> f64 {
        self.max.x - self.min.x
    }
    pub fn h(&self) -> f64 {
        self.max.y - self.min.y
    }
    pub fn size(&self) -> V2 {
        v2(self.w(), self.h())
    }
    pub fn center(&self) -> V2 {
        (self.min + self.max) * 0.5
    }
    pub fn contains(&self, p: V2) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }
    pub fn contains_box(&self, o: &BBox) -> bool {
        o.min.x >= self.min.x - 1e-7 && o.max.x <= self.max.x + 1e-7 && o.min.y >= self.min.y - 1e-7 && o.max.y <= self.max.y + 1e-7
    }
    pub fn intersects(&self, o: &BBox) -> bool {
        !(o.min.x > self.max.x || o.max.x < self.min.x || o.min.y > self.max.y || o.max.y < self.min.y)
    }
    pub fn expand(&self, d: f64) -> BBox {
        BBox { min: self.min - v2(d, d), max: self.max + v2(d, d) }
    }
}

// ---------------------------------------------------------------------------------------------
// Segments
// ---------------------------------------------------------------------------------------------

/// A resolved segment of a contour.
#[derive(Clone, Copy, Debug)]
pub enum Seg {
    Line { a: V2, b: V2 },
    /// `sweep` is signed: positive counter-clockwise.
    Arc { a: V2, b: V2, c: V2, r: f64, start: f64, sweep: f64 },
}

impl Seg {
    pub fn new(a: V2, b: V2, bulge: f64) -> Seg {
        if bulge.abs() < 1e-9 || a.near(b, 1e-12) {
            return Seg::Line { a, b };
        }
        let chord = b - a;
        let d = chord.len();
        let mid = (a + b) * 0.5;
        let off = d * (1.0 - bulge * bulge) / (4.0 * bulge);
        let c = mid + chord.perp().norm() * off;
        let r = d * (1.0 + bulge * bulge) / (4.0 * bulge.abs());
        let start = (a - c).angle();
        let sweep = 4.0 * bulge.atan();
        Seg::Arc { a, b, c, r, start, sweep }
    }
    pub fn start(&self) -> V2 {
        match *self {
            Seg::Line { a, .. } | Seg::Arc { a, .. } => a,
        }
    }
    pub fn end(&self) -> V2 {
        match *self {
            Seg::Line { b, .. } | Seg::Arc { b, .. } => b,
        }
    }
    pub fn length(&self) -> f64 {
        match *self {
            Seg::Line { a, b } => a.dist(b),
            Seg::Arc { r, sweep, .. } => r * sweep.abs(),
        }
    }
    /// Point at parameter t in [0,1].
    pub fn at(&self, t: f64) -> V2 {
        match *self {
            Seg::Line { a, b } => a.lerp(b, t),
            Seg::Arc { c, r, start, sweep, .. } => c + V2::from_angle(start + sweep * t) * r,
        }
    }
    /// Unit tangent (direction of travel) at parameter t.
    pub fn tangent(&self, t: f64) -> V2 {
        match *self {
            Seg::Line { a, b } => (b - a).norm(),
            Seg::Arc { start, sweep, .. } => {
                let ang = start + sweep * t;
                let radial = V2::from_angle(ang);
                if sweep > 0.0 { radial.perp() } else { -radial.perp() }
            }
        }
    }
    pub fn bulge(&self) -> f64 {
        match *self {
            Seg::Line { .. } => 0.0,
            Seg::Arc { sweep, .. } => (sweep / 4.0).tan(),
        }
    }
    /// Closest parameter and distance to point p.
    pub fn closest(&self, p: V2) -> (f64, f64) {
        match *self {
            Seg::Line { a, b } => {
                let d = b - a;
                let l2 = d.len2();
                let t = if l2 < EPS { 0.0 } else { ((p - a).dot(d) / l2).clamp(0.0, 1.0) };
                (t, p.dist(a + d * t))
            }
            Seg::Arc { a, b, c, r, start, sweep } => {
                let ang = (p - c).angle();
                let rel = if sweep > 0.0 { (ang - start).rem_euclid(TAU) } else { (start - ang).rem_euclid(TAU) };
                if rel <= sweep.abs() + 1e-12 {
                    let t = (rel / sweep.abs()).clamp(0.0, 1.0);
                    (t, ((p - c).len() - r).abs())
                } else {
                    let da = p.dist(a);
                    let db = p.dist(b);
                    if da < db { (0.0, da) } else { (1.0, db) }
                }
            }
        }
    }
    /// Split at parameter t, returning bulges of the two halves.
    pub fn split_bulges(&self, t: f64) -> (f64, f64) {
        match *self {
            Seg::Line { .. } => (0.0, 0.0),
            Seg::Arc { sweep, .. } => ((sweep * t / 4.0).tan(), (sweep * (1.0 - t) / 4.0).tan()),
        }
    }
    pub fn bbox(&self) -> BBox {
        let mut bb = BBox::from_pts(self.start(), self.end());
        if let Seg::Arc { c, r, start, sweep, .. } = *self {
            for k in 0..4 {
                let ang = k as f64 * PI / 2.0;
                let rel = if sweep > 0.0 { (ang - start).rem_euclid(TAU) } else { (start - ang).rem_euclid(TAU) };
                if rel <= sweep.abs() {
                    bb.add(c + V2::from_angle(ang) * r);
                }
            }
        }
        bb
    }
    /// Append points (excluding the start point) approximating this segment within `tol`.
    pub fn flatten_into(&self, tol: f64, out: &mut Vec<V2>) {
        match *self {
            Seg::Line { b, .. } => out.push(b),
            Seg::Arc { b, c, r, start, sweep, .. } => {
                let n = arc_steps(r, sweep, tol);
                for i in 1..n {
                    out.push(c + V2::from_angle(start + sweep * i as f64 / n as f64) * r);
                }
                out.push(b);
            }
        }
    }
}

pub fn arc_steps(r: f64, sweep: f64, tol: f64) -> usize {
    let tol = tol.max(1e-6);
    if r <= tol {
        return 1;
    }
    let max_step = 2.0 * (1.0 - tol / r).clamp(-1.0, 1.0).acos();
    let max_step = if max_step.is_finite() && max_step > 1e-4 { max_step } else { 0.1 };
    ((sweep.abs() / max_step).ceil() as usize).clamp(1, 4096)
}

// ---------------------------------------------------------------------------------------------
// Contours
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vertex {
    pub p: V2,
    /// Bulge of the segment from this vertex to the next.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub b: f64,
}

fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

pub fn vx(x: f64, y: f64, b: f64) -> Vertex {
    Vertex { p: v2(x, y), b }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Contour {
    pub verts: Vec<Vertex>,
    pub closed: bool,
}

impl Contour {
    pub fn new(verts: Vec<Vertex>, closed: bool) -> Self {
        Contour { verts, closed }
    }
    pub fn polyline(pts: &[V2], closed: bool) -> Self {
        Contour { verts: pts.iter().map(|&p| Vertex { p, b: 0.0 }).collect(), closed }
    }
    pub fn line(a: V2, b: V2) -> Self {
        Contour::polyline(&[a, b], false)
    }
    pub fn rect(a: V2, b: V2) -> Self {
        let (lo, hi) = (a.min(b), a.max(b));
        Contour::polyline(&[lo, v2(hi.x, lo.y), hi, v2(lo.x, hi.y)], true)
    }
    pub fn rounded_rect(a: V2, b: V2, r: f64) -> Self {
        let (lo, hi) = (a.min(b), a.max(b));
        let r = r.min((hi.x - lo.x) / 2.0).min((hi.y - lo.y) / 2.0).max(0.0);
        if r < 1e-6 {
            return Contour::rect(a, b);
        }
        let k = (PI / 8.0).tan(); // 90° CCW arc
        Contour::new(
            vec![
                vx(lo.x + r, lo.y, 0.0),
                vx(hi.x - r, lo.y, k),
                vx(hi.x, lo.y + r, 0.0),
                vx(hi.x, hi.y - r, k),
                vx(hi.x - r, hi.y, 0.0),
                vx(lo.x + r, hi.y, k),
                vx(lo.x, hi.y - r, 0.0),
                vx(lo.x, lo.y + r, k),
            ],
            true,
        )
    }
    /// Full circle as two CCW half arcs (exactly what FireControl wants).
    pub fn circle(c: V2, r: f64) -> Self {
        Contour::new(vec![vx(c.x + r, c.y, 1.0), vx(c.x - r, c.y, 1.0)], true)
    }
    /// Open arc from start angle with signed sweep (radians).
    pub fn arc(c: V2, r: f64, start: f64, sweep: f64) -> Self {
        // More than once round is still one circle (and a huge sweep would mean billions of
        // points).
        let sweep = if sweep.is_finite() { sweep.clamp(-TAU, TAU) } else { 0.0 };
        let n = (sweep.abs() / (PI * 0.999)).ceil().max(1.0) as usize;
        let mut verts = Vec::new();
        let step = sweep / n as f64;
        let b = (step / 4.0).tan();
        for i in 0..=n {
            let p = c + V2::from_angle(start + step * i as f64) * r;
            verts.push(Vertex { p, b: if i < n { b } else { 0.0 } });
        }
        Contour::new(verts, false)
    }
    pub fn polygon(c: V2, r: f64, sides: usize, rot: f64) -> Self {
        let sides = sides.clamp(3, 10_000);
        let pts: Vec<V2> = (0..sides).map(|i| c + V2::from_angle(rot + TAU * i as f64 / sides as f64) * r).collect();
        Contour::polyline(&pts, true)
    }
    pub fn star(c: V2, r_out: f64, r_in: f64, points: usize, rot: f64) -> Self {
        let n = points.clamp(2, 10_000) * 2;
        let pts: Vec<V2> = (0..n)
            .map(|i| {
                let r = if i % 2 == 0 { r_out } else { r_in };
                c + V2::from_angle(rot + TAU * i as f64 / n as f64) * r
            })
            .collect();
        Contour::polyline(&pts, true)
    }
    /// Obround slot between two centre points.
    pub fn slot(a: V2, b: V2, r: f64) -> Self {
        let d = (b - a).norm();
        if d == V2::ZERO {
            return Contour::circle(a, r);
        }
        let n = d.perp() * r;
        Contour::new(
            vec![Vertex { p: a - n, b: 0.0 }, Vertex { p: b - n, b: 1.0 }, Vertex { p: b + n, b: 0.0 }, Vertex { p: a + n, b: 1.0 }],
            true,
        )
    }
    pub fn ellipse(c: V2, rx: f64, ry: f64, rot: f64) -> Self {
        let n = 96;
        let pts: Vec<V2> = (0..n)
            .map(|i| {
                let t = TAU * i as f64 / n as f64;
                c + v2(t.cos() * rx, t.sin() * ry).rot(rot)
            })
            .collect();
        crate::curves::fit_arcs(&pts, true, 0.01)
    }

    pub fn len(&self) -> usize {
        self.verts.len()
    }
    pub fn is_empty(&self) -> bool {
        self.verts.is_empty()
    }
    pub fn seg_count(&self) -> usize {
        let n = self.verts.len();
        if n < 2 {
            0
        } else if self.closed {
            n
        } else {
            n - 1
        }
    }
    pub fn seg(&self, i: usize) -> Seg {
        let n = self.verts.len();
        let a = self.verts[i];
        let b = self.verts[(i + 1) % n];
        Seg::new(a.p, b.p, a.b)
    }
    pub fn segs(&self) -> impl Iterator<Item = Seg> + '_ {
        (0..self.seg_count()).map(move |i| self.seg(i))
    }
    pub fn start(&self) -> V2 {
        self.verts.first().map(|v| v.p).unwrap_or_default()
    }
    pub fn end(&self) -> V2 {
        if self.closed { self.start() } else { self.verts.last().map(|v| v.p).unwrap_or_default() }
    }
    pub fn length(&self) -> f64 {
        self.segs().map(|s| s.length()).sum()
    }
    /// Flatten into points. Closed contours repeat the first point at the end.
    pub fn flatten(&self, tol: f64) -> Vec<V2> {
        let mut out = Vec::with_capacity(self.verts.len() + 8);
        if self.verts.is_empty() {
            return out;
        }
        out.push(self.verts[0].p);
        for s in self.segs() {
            s.flatten_into(tol, &mut out);
        }
        out
    }
    pub fn bbox(&self) -> BBox {
        let mut bb = BBox::EMPTY;
        if self.verts.len() == 1 {
            bb.add(self.verts[0].p);
        }
        for s in self.segs() {
            bb = bb.union(&s.bbox());
        }
        bb
    }
    /// Signed area (positive = counter-clockwise). Zero for open contours.
    pub fn area(&self) -> f64 {
        if !self.closed || self.verts.len() < 2 {
            return 0.0;
        }
        let mut a = 0.0;
        for s in self.segs() {
            let (p, q) = (s.start(), s.end());
            a += p.cross(q) * 0.5;
            if let Seg::Arc { r, sweep, .. } = s {
                a += 0.5 * r * r * (sweep - sweep.sin());
            }
        }
        a
    }
    pub fn is_ccw(&self) -> bool {
        self.area() > 0.0
    }
    pub fn reverse(&mut self) {
        let n = self.verts.len();
        if n < 2 {
            return;
        }
        if self.closed {
            // Segment i goes v[i] -> v[i+1] with bulge b[i]. Reversed: v[i+1] -> v[i] with -b[i].
            let old = self.verts.clone();
            let mut out = Vec::with_capacity(n);
            for k in 0..n {
                let i = (n - k) % n; // vertex index in old order: 0, n-1, n-2, ...
                let prev = (i + n - 1) % n; // segment prev -> i becomes i -> prev
                out.push(Vertex { p: old[i].p, b: -old[prev].b });
            }
            self.verts = out;
        } else {
            let old = self.verts.clone();
            let mut out = Vec::with_capacity(n);
            for k in 0..n {
                let i = n - 1 - k;
                let b = if i > 0 { -old[i - 1].b } else { 0.0 };
                out.push(Vertex { p: old[i].p, b });
            }
            self.verts = out;
        }
    }
    pub fn reversed(&self) -> Contour {
        let mut c = self.clone();
        c.reverse();
        c
    }
    /// Winding-number containment test (closed contours only).
    pub fn contains(&self, p: V2) -> bool {
        if !self.closed {
            return false;
        }
        let pts = self.flatten(0.05);
        point_in_poly(&pts, p)
    }
    pub fn distance(&self, p: V2) -> f64 {
        let mut d = f64::INFINITY;
        for s in self.segs() {
            d = d.min(s.closest(p).1);
        }
        if self.verts.len() == 1 {
            d = p.dist(self.verts[0].p);
        }
        d
    }
    /// Closest (segment index, t, distance).
    pub fn closest(&self, p: V2) -> Option<(usize, f64, f64)> {
        let mut best: Option<(usize, f64, f64)> = None;
        for (i, s) in self.segs().enumerate() {
            let (t, d) = s.closest(p);
            if best.is_none_or(|b| d < b.2) {
                best = Some((i, t, d));
            }
        }
        best
    }
    pub fn transform(&mut self, xf: &Xform) {
        if !xf.is_similarity() && self.verts.iter().any(|v| v.b != 0.0) {
            // Arcs do not survive non-uniform scaling: flatten them first, then refit. Flatten
            // finely enough for the size it will be after the transform (a block in inches
            // scaled to mm), so the refit still finds the arcs.
            let s = xf.uniform_scale();
            let ftol = if s.is_finite() && s > 1e-12 { (0.004 / s).max(1e-6) } else { 0.004 };
            let pts = self.flatten(ftol);
            let pts: Vec<V2> = if self.closed { pts[..pts.len() - 1].to_vec() } else { pts };
            let pts: Vec<V2> = pts.into_iter().map(|p| xf.apply(p)).collect();
            *self = crate::curves::fit_arcs(&pts, self.closed, 0.01);
            return;
        }
        let mirror = xf.det() < 0.0;
        for v in &mut self.verts {
            v.p = xf.apply(v.p);
            if mirror {
                v.b = -v.b;
            }
        }
    }
    pub fn transformed(&self, xf: &Xform) -> Contour {
        let mut c = self.clone();
        c.transform(xf);
        c
    }
    /// Remove zero-length segments.
    pub fn cleanup(&mut self, tol: f64) {
        if self.verts.len() < 2 {
            return;
        }
        let mut out: Vec<Vertex> = Vec::with_capacity(self.verts.len());
        for v in self.verts.iter() {
            if let Some(last) = out.last_mut()
                && last.p.near(v.p, tol)
            {
                last.b = v.b;
                continue;
            }
            out.push(*v);
        }
        if self.closed && out.len() > 1 && out[0].p.near(out[out.len() - 1].p, tol) {
            out.pop();
        }
        self.verts = out;
    }
    /// Rotate the start of a closed contour to the point at (segment, t), splitting the segment.
    pub fn set_start(&mut self, seg: usize, t: f64) {
        if !self.closed || self.verts.is_empty() {
            return;
        }
        let n = self.verts.len();
        let s = self.seg(seg);
        let (b1, b2) = s.split_bulges(t);
        let p = s.at(t);
        let mut out = Vec::with_capacity(n + 1);
        let tiny = s.length() * t < 1e-6;
        let tiny_end = s.length() * (1.0 - t) < 1e-6;
        if tiny {
            for k in 0..n {
                out.push(self.verts[(seg + k) % n]);
            }
        } else if tiny_end {
            for k in 0..n {
                out.push(self.verts[(seg + 1 + k) % n]);
            }
        } else {
            out.push(Vertex { p, b: b2 });
            for k in 1..n {
                out.push(self.verts[(seg + k) % n]);
            }
            let mut last = self.verts[seg];
            last.b = b1;
            out.push(last);
        }
        self.verts = out;
    }
    pub fn centroid(&self) -> V2 {
        let pts = self.flatten(0.1);
        if pts.is_empty() {
            return V2::ZERO;
        }
        let mut a = 0.0;
        let mut c = V2::ZERO;
        for w in pts.windows(2) {
            let cr = w[0].cross(w[1]);
            a += cr;
            c += (w[0] + w[1]) * cr;
        }
        if a.abs() < 1e-12 {
            return self.bbox().center();
        }
        c * (1.0 / (3.0 * a))
    }
}

/// Parameter (0..1) of a point known to lie on a segment.
fn param_on(s: &Seg, p: V2) -> Option<f64> {
    let (t, d) = s.closest(p);
    if d < 1e-6 { Some(t) } else { None }
}

/// Intersections of two segments as (t on a, t on b).
pub fn seg_intersections(a: &Seg, b: &Seg) -> Vec<(f64, f64)> {
    let mut pts: Vec<V2> = vec![];
    match (*a, *b) {
        (Seg::Line { a: p0, b: p1 }, Seg::Line { a: q0, b: q1 }) => {
            let r = p1 - p0;
            let s = q1 - q0;
            let den = r.cross(s);
            if den.abs() < 1e-12 {
                return vec![];
            }
            let t = (q0 - p0).cross(s) / den;
            let u = (q0 - p0).cross(r) / den;
            if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
                return vec![(t.clamp(0.0, 1.0), u.clamp(0.0, 1.0))];
            }
            return vec![];
        }
        (Seg::Line { a: p0, b: p1 }, Seg::Arc { c, r, .. }) | (Seg::Arc { c, r, .. }, Seg::Line { a: p0, b: p1 }) => {
            let d = p1 - p0;
            let f = p0 - c;
            let qa = d.dot(d);
            let qb = 2.0 * f.dot(d);
            let qc = f.dot(f) - r * r;
            let disc = qb * qb - 4.0 * qa * qc;
            if disc < 0.0 || qa < 1e-18 {
                return vec![];
            }
            let sq = disc.sqrt();
            for t in [(-qb - sq) / (2.0 * qa), (-qb + sq) / (2.0 * qa)] {
                if (-1e-9..=1.0 + 1e-9).contains(&t) {
                    pts.push(p0 + d * t.clamp(0.0, 1.0));
                }
            }
        }
        (Seg::Arc { c: c0, r: r0, .. }, Seg::Arc { c: c1, r: r1, .. }) => {
            let d = c1 - c0;
            let dist = d.len();
            if dist < 1e-12 || dist > r0 + r1 + 1e-9 || dist < (r0 - r1).abs() - 1e-9 {
                return vec![];
            }
            let a_ = (r0 * r0 - r1 * r1 + dist * dist) / (2.0 * dist);
            let h = (r0 * r0 - a_ * a_).max(0.0).sqrt();
            let m = c0 + d * (a_ / dist);
            let n = d.perp() * (1.0 / dist);
            pts.push(m + n * h);
            if h > 1e-9 {
                pts.push(m - n * h);
            }
        }
    }
    pts.into_iter().filter_map(|p| Some((param_on(a, p)?, param_on(b, p)?))).collect()
}

impl Contour {
    /// The open sub-path between global parameters `a` < `b` (segment index + t). For closed
    /// contours `b` may run past the end and wrap around.
    pub fn sub_path(&self, a: f64, b: f64) -> Contour {
        let n = self.seg_count();
        let mut verts: Vec<Vertex> = vec![];
        if n == 0 || b <= a {
            return Contour::new(verts, false);
        }
        let mut s = a;
        while s < b - 1e-12 {
            let i = (s.floor() as usize).min(if self.closed { usize::MAX } else { n - 1 });
            let seg = self.seg(i % n);
            let t0 = s - i as f64;
            let t1 = (b - i as f64).min(1.0);
            if t1 - t0 > 1e-12 {
                // Bulge of the [t0, t1] piece.
                let sub_b = match seg {
                    Seg::Line { .. } => 0.0,
                    Seg::Arc { sweep, .. } => (sweep * (t1 - t0) / 4.0).tan(),
                };
                verts.push(Vertex { p: seg.at(t0), b: sub_b });
                if t1 >= 1.0 - 1e-12 || i as f64 + t1 >= b - 1e-12 {
                    if i as f64 + t1 >= b - 1e-12 {
                        verts.push(Vertex { p: seg.at(t1), b: 0.0 });
                        break;
                    }
                }
            }
            s = i as f64 + 1.0;
            if !self.closed && s >= n as f64 {
                verts.push(Vertex { p: seg.end(), b: 0.0 });
                break;
            }
        }
        let mut c = Contour::new(verts, false);
        c.cleanup(1e-9);
        c
    }
}

/// The piece that trimming at `click` would remove (for previews).
pub fn trim_preview(c: &Contour, cutters: &[&Contour], click: V2) -> Option<Contour> {
    let rest = trim_contour(c, cutters, click)?;
    if rest.is_empty() {
        return Some(c.clone());
    }
    // The removed piece is what lies between the remaining pieces' ends around the click.
    let n = c.seg_count() as f64;
    let (si, t, _) = c.closest(click)?;
    let sc = si as f64 + t;
    let param = |p: V2| c.closest(p).map(|(i, t, _)| i as f64 + t);
    let mut lo: Option<f64> = None;
    let mut hi: Option<f64> = None;
    for r in &rest {
        for e in [r.start(), r.end()] {
            if let Some(x) = param(e) {
                if x <= sc + 1e-9 && lo.is_none_or(|l| x > l) {
                    lo = Some(x);
                }
                if x >= sc - 1e-9 && hi.is_none_or(|h| x < h) {
                    hi = Some(x);
                }
            }
        }
    }
    let (a, b) = match (lo, hi) {
        (Some(a), Some(b)) => (a, b),
        (None, Some(b)) => if c.closed { (rest.iter().filter_map(|r| param(r.end())).fold(0.0, f64::max) - n, b) } else { (0.0, b) },
        (Some(a), None) => if c.closed { (a, rest.iter().filter_map(|r| param(r.start())).fold(n, f64::min) + n) } else { (a, n) },
        (None, None) => return Some(c.clone()),
    };
    if a < 0.0 {
        let mut p = c.sub_path(a + n, n);
        let q = c.sub_path(0.0, b);
        if let Some(first) = q.verts.first().copied() {
            if p.verts.last().is_some_and(|l| l.p.near(first.p, 1e-9)) {
                p.verts.pop();
            }
            p.verts.extend(q.verts);
        }
        return Some(p);
    }
    Some(c.sub_path(a, b))
}

/// What trimming the piece of `c` nearest `click` leaves behind, given the other contours that
/// cut it. Returns None if `click` isn't near `c`.
pub fn trim_contour(c: &Contour, cutters: &[&Contour], click: V2) -> Option<Vec<Contour>> {
    let n = c.seg_count();
    if n == 0 {
        return None;
    }
    let (si, t, _) = c.closest(click)?;
    let sc = si as f64 + t;
    let mut cuts: Vec<f64> = vec![];
    for i in 0..n {
        let s1 = c.seg(i);
        let bb = s1.bbox().expand(1e-6);
        for other in cutters {
            for s2 in other.segs() {
                if !bb.intersects(&s2.bbox()) {
                    continue;
                }
                for (ta, _) in seg_intersections(&s1, &s2) {
                    cuts.push(i as f64 + ta);
                }
            }
        }
        // Self intersections with non-adjacent segments.
        for j in 0..n {
            let adjacent = j == i || (j + 1) % n == i || (i + 1) % n == j;
            if adjacent && (c.closed || (j as isize - i as isize).abs() <= 1) {
                continue;
            }
            for (ta, _) in seg_intersections(&s1, &c.seg(j)) {
                cuts.push(i as f64 + ta);
            }
        }
    }
    let end = n as f64;
    cuts.retain(|&x| x > 1e-7 && x < end - 1e-7 || c.closed);
    cuts.sort_by(|a, b| a.total_cmp(b));
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    if cuts.is_empty() {
        return Some(vec![]); // nothing crosses it: the whole thing goes
    }
    let lo = cuts.iter().copied().filter(|&x| x < sc).last();
    let hi = cuts.iter().copied().find(|&x| x > sc);
    let mut out = vec![];
    if c.closed {
        if cuts.len() == 1 {
            return Some(vec![]);
        }
        let lo = lo.unwrap_or(*cuts.last().unwrap() - end);
        let hi = hi.unwrap_or(cuts[0] + end);
        // Keep from `hi` round to `lo` (+ one lap).
        let piece = c.sub_path(hi, lo + end);
        if piece.verts.len() >= 2 {
            out.push(piece);
        }
    } else {
        if let Some(lo) = lo {
            let p = c.sub_path(0.0, lo);
            if p.verts.len() >= 2 {
                out.push(p);
            }
        }
        if let Some(hi) = hi {
            let p = c.sub_path(hi, end);
            if p.verts.len() >= 2 {
                out.push(p);
            }
        }
    }
    Some(out)
}

pub fn point_in_poly(pts: &[V2], p: V2) -> bool {
    let mut inside = false;
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (pts[i], pts[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

// ---------------------------------------------------------------------------------------------
// Affine transforms
// ---------------------------------------------------------------------------------------------

/// Affine transform: `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Xform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Default for Xform {
    fn default() -> Self {
        Xform::IDENTITY
    }
}

impl Xform {
    pub const IDENTITY: Xform = Xform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };
    pub fn translate(t: V2) -> Xform {
        Xform { e: t.x, f: t.y, ..Xform::IDENTITY }
    }
    pub fn scale(sx: f64, sy: f64) -> Xform {
        Xform { a: sx, d: sy, ..Xform::IDENTITY }
    }
    pub fn rotate(ang: f64) -> Xform {
        let (s, c) = ang.sin_cos();
        Xform { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }
    }
    pub fn about(center: V2, xf: Xform) -> Xform {
        Xform::translate(center).then_after(&xf).then_after(&Xform::translate(-center))
    }
    /// `self ∘ other`: apply `other` first, then `self`.
    pub fn then_after(&self, o: &Xform) -> Xform {
        Xform {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            e: self.a * o.e + self.c * o.f + self.e,
            f: self.b * o.e + self.d * o.f + self.f,
        }
    }
    /// Apply `self` first, then `o`.
    pub fn then(&self, o: &Xform) -> Xform {
        o.then_after(self)
    }
    pub fn apply(&self, p: V2) -> V2 {
        v2(self.a * p.x + self.c * p.y + self.e, self.b * p.x + self.d * p.y + self.f)
    }
    pub fn apply_vec(&self, p: V2) -> V2 {
        v2(self.a * p.x + self.c * p.y, self.b * p.x + self.d * p.y)
    }
    pub fn det(&self) -> f64 {
        self.a * self.d - self.b * self.c
    }
    pub fn is_similarity(&self) -> bool {
        let sx = v2(self.a, self.b).len();
        let sy = v2(self.c, self.d).len();
        // Close enough that an arc stays an arc to well under a micron (x scale 1.0 against
        // 0.9999999 from a CAD round-off is still a similarity).
        (sx - sy).abs() < 1e-6 * sx.max(1e-9) && v2(self.a, self.b).dot(v2(self.c, self.d)).abs() < 1e-6 * sx.max(1e-9) * sy.max(1e-9)
    }
    pub fn uniform_scale(&self) -> f64 {
        self.det().abs().sqrt()
    }
}

// ---------------------------------------------------------------------------------------------
// cavalier_contours bridge
// ---------------------------------------------------------------------------------------------

use cavalier_contours::polyline::{BooleanOp, PlineCreation, PlineSource, PlineSourceMut, PlineVertex, Polyline};

pub fn to_cav(c: &Contour) -> Polyline<f64> {
    let mut p = Polyline::with_capacity(c.verts.len(), c.closed);
    for v in &c.verts {
        p.add_vertex(PlineVertex::new(v.p.x, v.p.y, v.b));
    }
    p
}

pub fn from_cav<P: PlineSource<Num = f64>>(p: &P) -> Contour {
    let mut verts = Vec::with_capacity(p.vertex_count());
    for i in 0..p.vertex_count() {
        let v = p.at(i);
        verts.push(Vertex { p: v2(v.x, v.y), b: v.bulge });
    }
    Contour { verts, closed: p.is_closed() }
}

/// Parallel offset. Positive distance offsets to the LEFT of travel (inward for CCW loops).
pub fn offset(c: &Contour, dist: f64) -> Vec<Contour> {
    if dist.abs() < 1e-9 {
        return vec![c.clone()];
    }
    let mut c2 = c.clone();
    c2.cleanup(1e-6);
    if c2.verts.len() < 2 {
        return vec![];
    }
    let p = to_cav(&c2);
    p.parallel_offset(dist).iter().map(from_cav).collect()
}

/// Metal enclosed by these outlines: holes inside them taken off, whichever way each is drawn.
pub fn net_area(cs: &[&Contour]) -> f64 {
    let closed: Vec<(&Contour, BBox)> = cs.iter().filter(|c| c.closed && !c.verts.is_empty()).map(|c| (*c, c.bbox())).collect();
    closed
        .iter()
        .enumerate()
        .map(|(i, (c, bb))| {
            let q = c.verts[0].p;
            let inside = closed.iter().enumerate().filter(|(j, (o, ob))| *j != i && ob.contains_box(bb) && o.contains(q)).count();
            if inside % 2 == 0 { c.area().abs() } else { -c.area().abs() }
        })
        .sum()
}

/// Offset a closed loop outward (away from its interior) regardless of orientation.
pub fn offset_outward(c: &Contour, dist: f64) -> Vec<Contour> {
    if c.is_ccw() { offset(c, -dist) } else { offset(c, dist) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BoolOp {
    Union,
    Subtract,
    Intersect,
    Xor,
}

/// Boolean of two closed contours. Returns (positive loops, negative/hole loops).
pub fn boolean(a: &Contour, b: &Contour, op: BoolOp) -> (Vec<Contour>, Vec<Contour>) {
    let mut a = a.clone();
    let mut b = b.clone();
    a.cleanup(1e-6);
    b.cleanup(1e-6);
    if !a.is_ccw() {
        a.reverse();
    }
    if !b.is_ccw() {
        b.reverse();
    }
    let pa = to_cav(&a);
    let pb = to_cav(&b);
    let op = match op {
        BoolOp::Union => BooleanOp::Or,
        BoolOp::Subtract => BooleanOp::Not,
        BoolOp::Intersect => BooleanOp::And,
        BoolOp::Xor => BooleanOp::Xor,
    };
    let r = pa.boolean(&pb, op);
    (
        r.pos_plines.iter().map(|x| from_cav(&x.pline)).collect(),
        r.neg_plines.iter().map(|x| from_cav(&x.pline)).collect(),
    )
}

#[allow(dead_code)]
fn _assert_traits() {
    fn f<T: PlineSourceMut>() {}
    f::<Polyline<f64>>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_area_ignores_drawing_direction() {
        let a = Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0));
        let b = Contour::rect(v2(20.0, 0.0), v2(30.0, 10.0)).reversed();
        let hole = Contour::rect(v2(2.0, 2.0), v2(4.0, 4.0));
        assert!((net_area(&[&a, &b, &hole]) - 196.0).abs() < 1e-9);
    }

    #[test]
    fn circle_area_and_bbox() {
        let c = Contour::circle(v2(0.0, 0.0), 10.0);
        assert!((c.area() - PI * 100.0).abs() < 1e-9);
        let bb = c.bbox();
        assert!((bb.w() - 20.0).abs() < 1e-9 && (bb.h() - 20.0).abs() < 1e-9);
        assert!((c.length() - TAU * 10.0).abs() < 1e-9);
    }

    #[test]
    fn reverse_keeps_geometry() {
        let c = Contour::rounded_rect(v2(0.0, 0.0), v2(50.0, 30.0), 5.0);
        let r = c.reversed();
        assert!((c.area() + r.area()).abs() < 1e-9);
        assert!((c.length() - r.length()).abs() < 1e-9);
        let mut open = Contour::arc(v2(0.0, 0.0), 5.0, 0.0, 1.0);
        let l = open.length();
        open.reverse();
        assert!((open.length() - l).abs() < 1e-9);
        assert!(open.start().near(v2(5.0 * 1f64.cos(), 5.0 * 1f64.sin()), 1e-9));
    }

    #[test]
    fn offset_circle() {
        let c = Contour::circle(v2(0.0, 0.0), 10.0);
        let o = offset_outward(&c, 1.0);
        assert_eq!(o.len(), 1);
        assert!((o[0].area().abs() - PI * 121.0).abs() < 1e-6);
    }

    #[test]
    fn set_start_preserves_length() {
        let mut c = Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0));
        let l = c.length();
        c.set_start(1, 0.5);
        assert!((c.length() - l).abs() < 1e-9);
        assert!(c.start().near(v2(10.0, 5.0), 1e-9));
        let mut ci = Contour::circle(v2(0.0, 0.0), 3.0);
        let a = ci.area();
        ci.set_start(0, 0.25);
        assert!((ci.area() - a).abs() < 1e-9);
    }

    #[test]
    fn intersections_basic() {
        let l1 = Seg::Line { a: v2(0.0, 0.0), b: v2(10.0, 0.0) };
        let l2 = Seg::Line { a: v2(5.0, -5.0), b: v2(5.0, 5.0) };
        assert_eq!(seg_intersections(&l1, &l2).len(), 1);
        // Rotate the circle's seams off the line so each crossing is counted once.
        let circle = Contour::circle(v2(5.0, 0.0), 3.0).transformed(&Xform::about(v2(5.0, 0.0), Xform::rotate(0.3)));
        let hits: usize = circle.segs().map(|s| seg_intersections(&l1, &s).len()).sum();
        assert_eq!(hits, 2);
        let c2 = Contour::circle(v2(9.0, 0.0), 3.0);
        let hits: usize = circle.segs().flat_map(|a| c2.segs().map(move |b| seg_intersections(&a, &b).len())).sum();
        assert_eq!(hits, 2);
    }

    #[test]
    fn trim_cross() {
        // A line crossed by another: trimming its right end leaves the left part.
        let line = Contour::line(v2(0.0, 0.0), v2(10.0, 0.0));
        let cutter = Contour::line(v2(4.0, -5.0), v2(4.0, 5.0));
        let left = trim_contour(&line, &[&cutter], v2(8.0, 0.1)).unwrap();
        assert_eq!(left.len(), 1);
        assert!(left[0].end().near(v2(4.0, 0.0), 1e-9) && left[0].start().near(v2(0.0, 0.0), 1e-9));
        // Trimming the middle of a square crossed by a line opens it.
        let sq = Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0));
        let cut = Contour::line(v2(5.0, -2.0), v2(5.0, 12.0));
        let rest = trim_contour(&sq, &[&cut], v2(10.0, 5.0)).unwrap();
        assert_eq!(rest.len(), 1);
        assert!(!rest[0].closed);
        assert!((rest[0].length() - 20.0).abs() < 1e-9, "{}", rest[0].length());
    }

    #[test]
    fn mirror_flips_bulge() {
        let c = Contour::circle(v2(0.0, 0.0), 3.0);
        let m = c.transformed(&Xform::scale(-1.0, 1.0));
        assert!(m.area() < 0.0);
        assert!((m.area().abs() - c.area()).abs() < 1e-9);
    }
}
