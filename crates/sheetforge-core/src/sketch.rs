//! Constraint sketches: points shared by lines, arcs and circles, held in shape by geometric
//! constraints and driving dimensions. A Levenberg–Marquardt solver keeps everything satisfied
//! while staying as close as possible to where things were (so dragging feels natural).
//!
//! Sketches turn into ordinary contours for CAM, so a sketch is just another shape to cut.

use crate::geom::{Contour, V2, Vertex, v2};
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SPoint {
    pub p: V2,
    #[serde(default)]
    pub fixed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Curve {
    Line { a: usize, b: usize },
    /// Counter-clockwise from `a` to `b` around centre `c`.
    Arc { c: usize, a: usize, b: usize },
    Circle { c: usize, r: f64 },
}

impl Curve {
    pub fn points(&self) -> Vec<usize> {
        match *self {
            Curve::Line { a, b } => vec![a, b],
            Curve::Arc { c, a, b } => vec![c, a, b],
            Curve::Circle { c, .. } => vec![c],
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Curve::Line { .. } => "line",
            Curve::Arc { .. } => "arc",
            Curve::Circle { .. } => "circle",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Constraint {
    Coincident(usize, usize),
    Horizontal(usize),
    Vertical(usize),
    Parallel(usize, usize),
    Perpendicular(usize, usize),
    /// Equal length (lines) or radius (arcs/circles).
    Equal(usize, usize),
    /// Tangent where two curves meet (line–arc or arc–arc sharing an end point).
    Tangent(usize, usize),
    PointOnCurve(usize, usize),
    Midpoint(usize, usize),
    /// Driving dimensions (mm / degrees).
    Distance(usize, usize, f64),
    HDistance(usize, usize, f64),
    VDistance(usize, usize, f64),
    Length(usize, f64),
    Radius(usize, f64),
    Angle(usize, usize, f64),
    /// Two points mirror each other across a line.
    Symmetric(usize, usize, usize),
}

impl Constraint {
    pub fn label(&self) -> &'static str {
        match self {
            Constraint::Coincident(..) => "Coincident",
            Constraint::Horizontal(_) => "Horizontal",
            Constraint::Vertical(_) => "Vertical",
            Constraint::Parallel(..) => "Parallel",
            Constraint::Perpendicular(..) => "Perpendicular",
            Constraint::Equal(..) => "Equal",
            Constraint::Tangent(..) => "Tangent",
            Constraint::PointOnCurve(..) => "Point on curve",
            Constraint::Midpoint(..) => "Midpoint",
            Constraint::Distance(..) => "Distance",
            Constraint::HDistance(..) => "Horizontal distance",
            Constraint::VDistance(..) => "Vertical distance",
            Constraint::Length(..) => "Length",
            Constraint::Radius(..) => "Radius",
            Constraint::Angle(..) => "Angle",
            Constraint::Symmetric(..) => "Symmetric",
        }
    }
    /// The dimension value (mm or degrees), if this is a dimension.
    pub fn value(&self) -> Option<f64> {
        match *self {
            Constraint::Distance(_, _, v) | Constraint::HDistance(_, _, v) | Constraint::VDistance(_, _, v) | Constraint::Length(_, v) | Constraint::Radius(_, v) | Constraint::Angle(_, _, v) => Some(v),
            _ => None,
        }
    }
    pub fn set_value(&mut self, nv: f64) {
        match self {
            Constraint::Distance(_, _, v) | Constraint::HDistance(_, _, v) | Constraint::VDistance(_, _, v) | Constraint::Length(_, v) | Constraint::Radius(_, v) | Constraint::Angle(_, _, v) => *v = nv,
            _ => {}
        }
    }
    pub fn is_angle(&self) -> bool {
        matches!(self, Constraint::Angle(..))
    }
    /// Curves this constraint refers to (for drawing glyphs).
    pub fn curves(&self) -> Vec<usize> {
        match *self {
            Constraint::Horizontal(c) | Constraint::Vertical(c) | Constraint::Length(c, _) | Constraint::Radius(c, _) => vec![c],
            Constraint::Parallel(a, b) | Constraint::Perpendicular(a, b) | Constraint::Equal(a, b) | Constraint::Tangent(a, b) | Constraint::Angle(a, b, _) => vec![a, b],
            Constraint::PointOnCurve(_, c) | Constraint::Midpoint(_, c) | Constraint::Symmetric(_, _, c) => vec![c],
            _ => vec![],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sketch {
    pub points: Vec<SPoint>,
    pub curves: Vec<Curve>,
    pub constraints: Vec<Constraint>,
    /// Curves used only as references (centre lines etc.): solved, drawn dashed, never cut.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub construction: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolveReport {
    pub converged: bool,
    pub residual: f64,
    /// Remaining degrees of freedom (0 = fully constrained).
    pub dof: usize,
    pub iterations: usize,
}

impl Sketch {
    /// Every curve, constraint and construction mark points at things that exist (a damaged
    /// file can say otherwise, and the solver would index past the end).
    pub fn indices_ok(&self) -> bool {
        let np = self.points.len();
        let nc = self.curves.len();
        let pt = |i: usize| i < np;
        let cv = |i: usize| i < nc;
        self.curves.iter().all(|c| c.points().iter().all(|&i| pt(i)))
            && self.construction.iter().all(|&i| cv(i))
            && self.points.iter().all(|p| p.p.x.is_finite() && p.p.y.is_finite())
            && self.constraints.iter().all(|k| match *k {
                Constraint::Coincident(a, b) | Constraint::Distance(a, b, _) | Constraint::HDistance(a, b, _) | Constraint::VDistance(a, b, _) => pt(a) && pt(b),
                Constraint::Horizontal(c) | Constraint::Vertical(c) | Constraint::Length(c, _) | Constraint::Radius(c, _) => cv(c),
                Constraint::Parallel(a, b) | Constraint::Perpendicular(a, b) | Constraint::Equal(a, b) | Constraint::Tangent(a, b) | Constraint::Angle(a, b, _) => cv(a) && cv(b),
                Constraint::PointOnCurve(p, c) | Constraint::Midpoint(p, c) => pt(p) && cv(c),
                Constraint::Symmetric(a, b, c) => pt(a) && pt(b) && cv(c),
            })
    }

    pub fn add_point(&mut self, p: V2) -> usize {
        self.points.push(SPoint { p, fixed: false });
        self.points.len() - 1
    }
    /// Reuse an existing point within `tol`, else add one.
    pub fn point_at(&mut self, p: V2, tol: f64) -> usize {
        if let Some(i) = self.points.iter().position(|q| q.p.near(p, tol)) {
            return i;
        }
        self.add_point(p)
    }
    pub fn add_line(&mut self, a: V2, b: V2, tol: f64) -> usize {
        let a = self.point_at(a, tol);
        let b = self.point_at(b, tol);
        self.curves.push(Curve::Line { a, b });
        self.curves.len() - 1
    }
    pub fn add_circle(&mut self, c: V2, r: f64, tol: f64) -> usize {
        let c = self.point_at(c, tol);
        self.curves.push(Curve::Circle { c, r });
        self.curves.len() - 1
    }
    pub fn add_arc(&mut self, c: V2, a: V2, b: V2, tol: f64) -> usize {
        let c = self.point_at(c, tol);
        let a = self.point_at(a, tol);
        let b = self.point_at(b, tol);
        self.curves.push(Curve::Arc { c, a, b });
        self.curves.len() - 1
    }

    fn radius_of(&self, x: &[V2], radii: &[f64], ci: usize) -> f64 {
        match self.curves[ci] {
            Curve::Circle { .. } => radii[ci],
            Curve::Arc { c, a, .. } => (x[a] - x[c]).len(),
            Curve::Line { a, b } => (x[b] - x[a]).len(),
        }
    }

    fn dir(&self, x: &[V2], ci: usize) -> Option<V2> {
        match self.curves[ci] {
            Curve::Line { a, b } => Some(x[b] - x[a]),
            _ => None,
        }
    }

    /// Shared point of two curves (end/start points only).
    fn shared(&self, c1: usize, c2: usize) -> Option<usize> {
        let ends = |c: &Curve| -> Vec<usize> {
            match *c {
                Curve::Line { a, b } | Curve::Arc { a, b, .. } => vec![a, b],
                Curve::Circle { .. } => vec![],
            }
        };
        let e1 = ends(&self.curves[c1]);
        let e2 = ends(&self.curves[c2]);
        e1.into_iter().find(|p| e2.contains(p))
    }

    /// All residuals for positions `x` and circle radii.
    fn residuals(&self, x: &[V2], radii: &[f64], out: &mut Vec<f64>) {
        out.clear();
        // Implicit: arcs keep both ends on one circle.
        for cv in &self.curves {
            if let Curve::Arc { c, a, b } = *cv {
                out.push((x[a] - x[c]).len() - (x[b] - x[c]).len());
            }
        }
        for k in &self.constraints {
            match *k {
                Constraint::Coincident(p, q) => {
                    out.push(x[p].x - x[q].x);
                    out.push(x[p].y - x[q].y);
                }
                Constraint::Horizontal(c) => {
                    if let Some(d) = self.dir(x, c) {
                        out.push(d.y);
                    }
                }
                Constraint::Vertical(c) => {
                    if let Some(d) = self.dir(x, c) {
                        out.push(d.x);
                    }
                }
                Constraint::Parallel(c1, c2) => {
                    if let (Some(d1), Some(d2)) = (self.dir(x, c1), self.dir(x, c2)) {
                        out.push(d1.norm().cross(d2.norm()) * 10.0);
                    }
                }
                Constraint::Perpendicular(c1, c2) => {
                    if let (Some(d1), Some(d2)) = (self.dir(x, c1), self.dir(x, c2)) {
                        out.push(d1.norm().dot(d2.norm()) * 10.0);
                    }
                }
                Constraint::Equal(c1, c2) => out.push(self.radius_of(x, radii, c1) - self.radius_of(x, radii, c2)),
                Constraint::Tangent(c1, c2) => {
                    let (l, arc) = match (self.curves[c1], self.curves[c2]) {
                        (Curve::Line { .. }, Curve::Arc { .. } | Curve::Circle { .. }) => (Some(c1), c2),
                        (Curve::Arc { .. } | Curve::Circle { .. }, Curve::Line { .. }) => (Some(c2), c1),
                        _ => (None, c1),
                    };
                    match l {
                        Some(li) => {
                            let Curve::Line { a, b } = self.curves[li] else { continue };
                            let centre = match self.curves[arc] {
                                Curve::Arc { c, .. } | Curve::Circle { c, .. } => x[c],
                                _ => continue,
                            };
                            let d = x[b] - x[a];
                            match self.shared(c1, c2) {
                                // Meeting at an end point: the radius there is perpendicular to the
                                // line. (Distance-equals-radius would have a zero gradient at the
                                // solution and stall the solver.)
                                Some(p) => out.push((x[p] - centre).norm().dot(d.norm()) * 10.0),
                                None => {
                                    let r = self.radius_of(x, radii, arc);
                                    let dist = d.cross(centre - x[a]) / d.len().max(1e-9);
                                    out.push(dist.abs() - r);
                                }
                            }
                        }
                        None => {
                            let centre_of = |ci: usize| match self.curves[ci] {
                                Curve::Arc { c, .. } | Curve::Circle { c, .. } => Some(c),
                                _ => None,
                            };
                            if let (Some(ca), Some(cb)) = (centre_of(c1), centre_of(c2)) {
                                match self.shared(c1, c2) {
                                    // Arcs meeting at an end: centres and the shared point in line.
                                    Some(p) => out.push((x[p] - x[ca]).norm().cross((x[p] - x[cb]).norm()) * 10.0),
                                    // Circles (or arcs) apart: they touch, from outside when they
                                    // sit side by side, from inside when one is within the other.
                                    None => {
                                        let (r1, r2) = (self.radius_of(x, radii, c1), self.radius_of(x, radii, c2));
                                        let d = (x[ca] - x[cb]).len();
                                        out.push(if d >= r1.max(r2) { d - (r1 + r2) } else { d - (r1 - r2).abs() });
                                    }
                                }
                            }
                        }
                    }
                }
                Constraint::PointOnCurve(p, c) => match self.curves[c] {
                    Curve::Line { a, b } => {
                        let d = x[b] - x[a];
                        out.push(d.cross(x[p] - x[a]) / d.len().max(1e-9));
                    }
                    Curve::Arc { c: cc, .. } | Curve::Circle { c: cc, .. } => {
                        let r = self.radius_of(x, radii, c);
                        out.push((x[p] - x[cc]).len() - r);
                    }
                },
                Constraint::Midpoint(p, c) => {
                    if let Curve::Line { a, b } = self.curves[c] {
                        let m = (x[a] + x[b]) * 0.5;
                        out.push(x[p].x - m.x);
                        out.push(x[p].y - m.y);
                    }
                }
                Constraint::Distance(p, q, v) => out.push((x[q] - x[p]).len() - v),
                Constraint::HDistance(p, q, v) => out.push((x[q].x - x[p].x).abs() - v),
                Constraint::VDistance(p, q, v) => out.push((x[q].y - x[p].y).abs() - v),
                Constraint::Length(c, v) => out.push(self.radius_of(x, radii, c) - v),
                Constraint::Radius(c, v) => out.push(self.radius_of(x, radii, c) - v),
                Constraint::Symmetric(p, q, l) => {
                    if let Curve::Line { a, b } = self.curves[l] {
                        let d = x[b] - x[a];
                        let m = (x[p] + x[q]) * 0.5;
                        out.push(d.cross(m - x[a]) / d.len().max(1e-9));
                        out.push((x[q] - x[p]).dot(d) / d.len().max(1e-9));
                    }
                }
                Constraint::Angle(c1, c2, deg) => {
                    if let (Some(d1), Some(d2)) = (self.dir(x, c1), self.dir(x, c2)) {
                        let ang = d1.cross(d2).atan2(d1.dot(d2)).abs();
                        // Between two lines the angle is 0–180°: 270° means 90°, 200° means 160°.
                        let want = deg.abs().rem_euclid(360.0);
                        let want = if want > 180.0 { 360.0 - want } else { want };
                        let mut e = ang - want.to_radians();
                        while e > PI {
                            e -= TAU;
                        }
                        out.push(e * 10.0);
                    }
                }
            }
        }
    }

    /// Variable layout: free point x/y, then circle radii.
    fn vars(&self) -> (Vec<(usize, u8)>, Vec<usize>) {
        let mut pv = vec![];
        for (i, p) in self.points.iter().enumerate() {
            if !p.fixed {
                pv.push((i, 0));
                pv.push((i, 1));
            }
        }
        let rv: Vec<usize> = self.curves.iter().enumerate().filter(|(_, c)| matches!(c, Curve::Circle { .. })).map(|(i, _)| i).collect();
        (pv, rv)
    }

    /// Solve all constraints. `drag` softly pulls a point toward a target (for interactive drags).
    pub fn solve(&mut self, drag: Option<(usize, V2)>) -> SolveReport {
        let (pv, rv) = self.vars();
        let n = pv.len() + rv.len();
        let mut x: Vec<V2> = self.points.iter().map(|p| p.p).collect();
        let mut radii: Vec<f64> = self.curves.iter().map(|c| if let Curve::Circle { r, .. } = c { *r } else { 0.0 }).collect();
        let x0 = x.clone();
        let r0 = radii.clone();
        let get = |x: &[V2], radii: &[f64]| -> Vec<f64> {
            let mut v = Vec::with_capacity(n);
            for &(i, k) in &pv {
                v.push(if k == 0 { x[i].x } else { x[i].y });
            }
            for &c in &rv {
                v.push(radii[c]);
            }
            v
        };
        let set = |v: &[f64], x: &mut [V2], radii: &mut [f64]| {
            for (j, &(i, k)) in pv.iter().enumerate() {
                if k == 0 {
                    x[i].x = v[j];
                } else {
                    x[i].y = v[j];
                }
            }
            for (j, &c) in rv.iter().enumerate() {
                radii[c] = v[pv.len() + j];
            }
        };
        // Soft terms: stay near the start (tiny weight) and follow the drag (strong weight).
        let full = |me: &Sketch, x: &[V2], radii: &[f64], out: &mut Vec<f64>| {
            me.residuals(x, radii, out);
            let hard = out.len();
            if let Some((pi, t)) = drag
                && !me.points[pi].fixed
            {
                out.push((x[pi].x - t.x) * 0.3);
                out.push((x[pi].y - t.y) * 0.3);
            }
            hard
        };
        let mut v = get(&x, &radii);
        let mut r = vec![];
        let mut hard = full(self, &x, &radii, &mut r);
        let cost = |r: &[f64]| r.iter().map(|e| e * e).sum::<f64>();
        let mut c = cost(&r);
        let mut lambda = 1e-3;
        let mut iterations = 0;
        if n > 0 && !r.is_empty() {
            for it in 0..200 {
                iterations = it + 1;
                if r[..hard].iter().all(|e| e.abs() < 1e-9) && drag.is_none() {
                    break;
                }
                // Numeric Jacobian.
                let m = r.len();
                let mut jac = vec![0.0; m * n];
                let mut rp = vec![];
                for j in 0..n {
                    let h = 1e-7 * v[j].abs().max(1.0);
                    let mut vj = v.clone();
                    vj[j] += h;
                    let (mut xj, mut rj) = (x.clone(), radii.clone());
                    set(&vj, &mut xj, &mut rj);
                    full(self, &xj, &rj, &mut rp);
                    for i in 0..m {
                        jac[i * n + j] = (rp[i] - r[i]) / h;
                    }
                }
                // (JᵀJ + λ·diag + μI) δ = −Jᵀr, with a small μ that prefers minimal motion.
                let mut a = vec![0.0; n * n];
                let mut g = vec![0.0; n];
                for i in 0..m {
                    for p in 0..n {
                        let jp = jac[i * n + p];
                        if jp == 0.0 {
                            continue;
                        }
                        g[p] += jp * r[i];
                        for q in 0..n {
                            a[p * n + q] += jp * jac[i * n + q];
                        }
                    }
                }
                let mut improved = false;
                for _ in 0..10 {
                    let mut aa = a.clone();
                    for p in 0..n {
                        aa[p * n + p] += lambda * (a[p * n + p] + 1e-6) + 1e-9;
                    }
                    let Some(delta) = solve_linear(&mut aa, &g.iter().map(|x| -x).collect::<Vec<_>>(), n) else { break };
                    let vn: Vec<f64> = v.iter().zip(&delta).map(|(a, b)| a + b).collect();
                    let (mut xn, mut rn) = (x.clone(), radii.clone());
                    set(&vn, &mut xn, &mut rn);
                    let mut resn = vec![];
                    let hn = full(self, &xn, &rn, &mut resn);
                    let cn = cost(&resn);
                    if cn < c {
                        v = vn;
                        x = xn;
                        radii = rn;
                        r = resn;
                        hard = hn;
                        let rel = (c - cn) / c.max(1e-30);
                        c = cn;
                        lambda = (lambda * 0.3).max(1e-12);
                        improved = true;
                        if rel < 1e-14 {
                            break;
                        }
                        break;
                    }
                    lambda *= 10.0;
                }
                if !improved {
                    break;
                }
            }
        }
        let residual = r[..hard.min(r.len())].iter().map(|e| e * e).sum::<f64>().sqrt();
        let converged = residual < 1e-6;
        if converged || drag.is_some() {
            for (i, p) in self.points.iter_mut().enumerate() {
                p.p = x[i];
            }
            for (i, cv) in self.curves.iter_mut().enumerate() {
                if let Curve::Circle { r, .. } = cv {
                    *r = radii[i].abs().max(1e-6);
                }
            }
        } else {
            // Couldn't satisfy: keep the previous geometry.
            for (i, p) in self.points.iter_mut().enumerate() {
                p.p = x0[i];
            }
            for (i, cv) in self.curves.iter_mut().enumerate() {
                if let Curve::Circle { r, .. } = cv {
                    *r = r0[i];
                }
            }
        }
        SolveReport { converged, residual, dof: self.dof(), iterations }
    }

    /// Degrees of freedom left: variables minus the rank of the constraint Jacobian.
    pub fn dof(&self) -> usize {
        let (pv, rv) = self.vars();
        let n = pv.len() + rv.len();
        if n == 0 {
            return 0;
        }
        let x: Vec<V2> = self.points.iter().map(|p| p.p).collect();
        let radii: Vec<f64> = self.curves.iter().map(|c| if let Curve::Circle { r, .. } = c { *r } else { 0.0 }).collect();
        let mut r0 = vec![];
        self.residuals(&x, &radii, &mut r0);
        let m = r0.len();
        if m == 0 {
            return n;
        }
        let mut jac = vec![0.0; m * n];
        let mut rp = vec![];
        for j in 0..n {
            let (mut xj, mut rj) = (x.clone(), radii.clone());
            let h = 1e-6;
            if j < pv.len() {
                let (i, k) = pv[j];
                if k == 0 {
                    xj[i].x += h;
                } else {
                    xj[i].y += h;
                }
            } else {
                rj[rv[j - pv.len()]] += h;
            }
            self.residuals(&xj, &rj, &mut rp);
            for i in 0..m {
                jac[i * n + j] = (rp[i] - r0[i]) / h;
            }
        }
        n - matrix_rank(&mut jac, m, n, 1e-6)
    }

    /// Contours for cutting: curves chained into loops/paths through shared points.
    pub fn contours(&self) -> Vec<Contour> {
        let mut out = vec![];
        let mut used = vec![false; self.curves.len()];
        for &c in &self.construction {
            if c < used.len() {
                used[c] = true;
            }
        }
        // Circles are their own loops.
        for (i, c) in self.curves.iter().enumerate() {
            if let Curve::Circle { c, r } = *c
                && !used[i]
            {
                out.push(Contour::circle(self.points[c].p, r));
                used[i] = true;
            }
        }
        // Each piece is (start point, end point, bulge).
        let piece = |i: usize, rev: bool| -> (usize, usize, f64) {
            match self.curves[i] {
                Curve::Line { a, b } => {
                    if rev {
                        (b, a, 0.0)
                    } else {
                        (a, b, 0.0)
                    }
                }
                Curve::Arc { c, a, b } => {
                    let pc = self.points[c].p;
                    let s = (self.points[a].p - pc).angle();
                    let e = (self.points[b].p - pc).angle();
                    let mut sweep = e - s;
                    while sweep <= 1e-9 {
                        sweep += TAU;
                    }
                    let bulge = (sweep / 4.0).tan();
                    if rev { (b, a, -bulge) } else { (a, b, bulge) }
                }
                Curve::Circle { .. } => unreachable!(),
            }
        };
        let ends = |i: usize| -> (usize, usize) {
            match self.curves[i] {
                Curve::Line { a, b } | Curve::Arc { a, b, .. } => (a, b),
                Curve::Circle { c, .. } => (c, c),
            }
        };
        // Points used by 1 or 3+ curves end chains; start from those so open paths come out whole.
        let mut degree = vec![0usize; self.points.len()];
        for (i, _) in self.curves.iter().enumerate().filter(|(i, _)| !used[*i]) {
            let (a, b) = ends(i);
            degree[a] += 1;
            degree[b] += 1;
        }
        let mut order: Vec<usize> = (0..self.curves.len()).filter(|i| !used[*i]).collect();
        order.sort_by_key(|&i| {
            let (a, b) = ends(i);
            if degree[a] != 2 || degree[b] != 2 { 0 } else { 1 }
        });
        for start in order {
            if used[start] {
                continue;
            }
            used[start] = true;
            let (a, b) = ends(start);
            let rev0 = degree[b] != 2 && degree[a] == 2;
            let (s0, mut cur, bulge) = piece(start, rev0);
            let mut verts = vec![Vertex { p: self.points[s0].p, b: bulge }];
            let mut closed = false;
            loop {
                if cur == s0 {
                    closed = true;
                    break;
                }
                let next = (0..self.curves.len()).find(|&j| !used[j] && {
                    let (x, y) = ends(j);
                    x == cur || y == cur
                });
                let Some(j) = next else { break };
                used[j] = true;
                let (x, _) = ends(j);
                let (_, e, bj) = piece(j, x != cur);
                verts.push(Vertex { p: self.points[cur].p, b: bj });
                cur = e;
            }
            if !closed {
                verts.push(Vertex { p: self.points[cur].p, b: 0.0 });
            }
            let _ = (a, b);
            let mut c = Contour::new(verts, closed);
            c.cleanup(1e-9);
            if c.verts.len() >= 2 {
                out.push(c);
            }
        }
        out
    }

    /// Turn existing contours into a sketch (each vertex becomes a point, each segment a line or
    /// arc), adding horizontal/vertical constraints to axis-aligned lines and tangency where
    /// segments meet smoothly.
    pub fn from_contours(cs: &[Contour]) -> Sketch {
        let mut s = Sketch::default();
        s.append_contours(cs, 1e-6);
        s
    }

    /// Add contours to this sketch, merging end points within `tol` with existing points.
    pub fn append_contours(&mut self, cs: &[Contour], tol: f64) {
        let s = self;
        for c in cs {
            // A two-vertex loop of half circles is a circle.
            if c.closed && c.verts.len() == 2 && (c.verts[0].b - 1.0).abs() < 1e-9 && (c.verts[1].b - 1.0).abs() < 1e-9 {
                let ctr = (c.verts[0].p + c.verts[1].p) * 0.5;
                s.add_circle(ctr, c.verts[0].p.dist(ctr), tol);
                continue;
            }
            let mut ids = vec![];
            for seg in c.segs() {
                let id = match seg {
                    crate::geom::Seg::Line { a, b } => s.add_line(a, b, tol),
                    crate::geom::Seg::Arc { a, b, c: ctr, sweep, .. } => {
                        if sweep > 0.0 {
                            s.add_arc(ctr, a, b, tol)
                        } else {
                            s.add_arc(ctr, b, a, tol)
                        }
                    }
                };
                ids.push(id);
            }
            s.auto_constraints(&ids, c.closed);
        }
    }

    /// A curve as plain segments (a circle is two half arcs), for intersecting.
    pub fn curve_segs(&self, ci: usize) -> Vec<crate::geom::Seg> {
        use crate::geom::Seg;
        let pt = |i: usize| self.points[i].p;
        match self.curves[ci] {
            Curve::Line { a, b } => vec![Seg::Line { a: pt(a), b: pt(b) }],
            Curve::Arc { c, a, b } => {
                let (pc, pa, pb) = (pt(c), pt(a), pt(b));
                let start = (pa - pc).angle();
                let mut sweep = (pb - pc).angle() - start;
                while sweep <= 1e-9 {
                    sweep += TAU;
                }
                vec![Seg::Arc { a: pa, b: pb, c: pc, r: pa.dist(pc), start, sweep }]
            }
            Curve::Circle { c, r } => {
                let pc = pt(c);
                vec![
                    Seg::Arc { a: pc + v2(r, 0.0), b: pc - v2(r, 0.0), c: pc, r, start: 0.0, sweep: PI },
                    Seg::Arc { a: pc - v2(r, 0.0), b: pc + v2(r, 0.0), c: pc, r, start: PI, sweep: PI },
                ]
            }
        }
    }

    /// Where `q` sits along curve `ci`, 0..1 (lines: from a; arcs: CCW from a; circles: angle / 2π).
    fn curve_param(&self, ci: usize, q: V2) -> f64 {
        let pt = |i: usize| self.points[i].p;
        match self.curves[ci] {
            Curve::Line { a, b } => {
                let d = pt(b) - pt(a);
                d.dot(q - pt(a)) / d.dot(d).max(1e-18)
            }
            Curve::Arc { c, a, b } => {
                let (pc, pa, pb) = (pt(c), pt(a), pt(b));
                let start = (pa - pc).angle();
                let mut sweep = (pb - pc).angle() - start;
                while sweep <= 1e-9 {
                    sweep += TAU;
                }
                let ang = ((q - pc).angle() - start).rem_euclid(TAU);
                if ang <= sweep + 1e-12 {
                    ang / sweep
                } else if ang - sweep < TAU - ang {
                    // Past the end: beyond 1.
                    1.0 + (ang - sweep) / sweep
                } else {
                    // Before the start: below 0.
                    -(TAU - ang) / sweep
                }
            }
            Curve::Circle { c, .. } => ((q - pt(c)).angle().rem_euclid(TAU)) / TAU,
        }
    }

    /// Distance from `w` to curve `ci`.
    pub fn curve_distance(&self, ci: usize, w: V2) -> f64 {
        self.curve_segs(ci).iter().map(|s| s.closest(w).1).fold(f64::INFINITY, f64::min)
    }

    /// Where a curve can be cut: crossings with other curves and other curves' end points lying on
    /// it. (param, position, existing point to reuse, curve that crosses here).
    fn cut_points(&self, ci: usize) -> Vec<(f64, V2, Option<usize>, Option<usize>)> {
        let mine = self.curve_segs(ci);
        let own: Vec<usize> = self.curves[ci].points();
        let mut out: Vec<(f64, V2, Option<usize>, Option<usize>)> = vec![];
        let tol = 1e-6 * self.points.iter().map(|p| p.p.x.abs().max(p.p.y.abs())).fold(1.0, f64::max);
        for oj in 0..self.curves.len() {
            if oj == ci {
                continue;
            }
            // End points of the other curve lying on this one (T-junctions, corners).
            for &pi in self.curves[oj].points().iter() {
                if matches!(self.curves[oj], Curve::Arc { c, .. } | Curve::Circle { c, .. } if c == pi) {
                    continue;
                }
                if own.contains(&pi) {
                    continue;
                }
                let q = self.points[pi].p;
                if self.curve_distance(ci, q) < tol.max(1e-6) {
                    out.push((self.curve_param(ci, q), q, Some(pi), None));
                }
            }
            for sa in &mine {
                for sb in self.curve_segs(oj) {
                    for (ta, _) in crate::geom::seg_intersections(sa, &sb) {
                        let q = sa.at(ta);
                        if out.iter().any(|o| o.1.near(q, tol.max(1e-6))) {
                            continue;
                        }
                        out.push((self.curve_param(ci, q), q, None, Some(oj)));
                    }
                }
            }
        }
        out
    }

    /// The piece of curve `ci` that a trim at `w` would remove, as points for a preview.
    pub fn trim_preview(&self, w: V2, tol: f64) -> Option<Vec<V2>> {
        let (ci, lo, hi) = self.trim_span(w, tol)?;
        let segs = self.curve_segs(ci);
        let mut pts = vec![];
        let n = 48;
        match self.curves[ci] {
            Curve::Circle { c, r } => {
                let pc = self.points[c].p;
                let (a0, mut a1) = (lo * TAU, hi * TAU);
                if a1 <= a0 {
                    a1 += TAU;
                }
                for k in 0..=n {
                    pts.push(pc + V2::from_angle(a0 + (a1 - a0) * k as f64 / n as f64) * r);
                }
            }
            _ => {
                let s = segs[0];
                for k in 0..=n {
                    pts.push(s.at(lo + (hi - lo) * k as f64 / n as f64));
                }
            }
        }
        Some(pts)
    }

    /// Which curve a click at `w` trims, and the removed span (lo, hi) in its parameter.
    fn trim_span(&self, w: V2, tol: f64) -> Option<(usize, f64, f64)> {
        let ci = (0..self.curves.len()).map(|i| (i, self.curve_distance(i, w))).filter(|x| x.1 <= tol).min_by(|a, b| a.1.total_cmp(&b.1))?.0;
        let tc = self.curve_param(ci, w);
        let mut ts: Vec<f64> = self.cut_points(ci).into_iter().map(|c| c.0).collect();
        ts.sort_by(|a, b| a.total_cmp(b));
        let eps = 1e-7;
        if let Curve::Circle { .. } = self.curves[ci] {
            if ts.is_empty() {
                return Some((ci, 0.0, 1.0));
            }
            let lo = ts.iter().copied().filter(|t| *t < tc).fold(f64::NAN, f64::max);
            let lo = if lo.is_nan() { *ts.last().unwrap() } else { lo };
            let hi = ts.iter().copied().find(|t| *t > tc).unwrap_or(ts[0]);
            return Some((ci, lo, hi));
        }
        let lo = ts.iter().copied().filter(|t| *t > eps && *t < tc).fold(0.0, f64::max);
        let hi = ts.iter().copied().filter(|t| *t < 1.0 - eps && *t > tc).fold(1.0, f64::min);
        Some((ci, lo, hi))
    }

    /// Trim the piece of a curve under `w`: it's cut back to the nearest crossing (or end of
    /// another curve) on either side. New ends stay attached to what crossed them.
    pub fn trim_at(&mut self, w: V2, tol: f64) -> Result<String, String> {
        let (ci, lo, hi) = self.trim_span(w, tol).ok_or("click on a sketch curve")?;
        let cuts = self.cut_points(ci);
        let eps = 1e-7;
        // The point at parameter t: reuse an existing end point there, or make one and tie it to
        // the curve that crosses it.
        let mut new_pts: Vec<usize> = vec![];
        let mut point_at = |s: &mut Sketch, t: f64| -> usize {
            let c = cuts.iter().min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())).copied();
            match c {
                Some((_, _, Some(pi), _)) => pi,
                Some((_, q, None, cutter)) => {
                    let pi = s.add_point(q);
                    if let Some(oc) = cutter {
                        s.constraints.push(Constraint::PointOnCurve(pi, oc));
                    }
                    new_pts.push(pi);
                    pi
                }
                None => unreachable!(),
            }
        };
        let old_pts = self.curves[ci].points();
        let full = matches!(self.curves[ci], Curve::Circle { .. }) && cuts.len() < 2 || !matches!(self.curves[ci], Curve::Circle { .. }) && lo <= eps && hi >= 1.0 - eps;
        let msg;
        if full {
            if matches!(self.curves[ci], Curve::Circle { .. }) && cuts.len() == 1 {
                return Err("a circle needs two crossings to trim a piece out".into());
            }
            self.remove_curve(ci);
            msg = "Removed the curve (nothing crosses it there)".to_string();
        } else {
            // Constraints that would fight the shorter curve go; H/V stay.
            self.constraints.retain(|k| !matches!(k, Constraint::Length(c, _) | Constraint::Equal(c, _) | Constraint::Midpoint(_, c) if *c == ci) && !matches!(k, Constraint::Equal(_, c) if *c == ci));
            match self.curves[ci] {
                Curve::Line { a, b } => {
                    if lo <= eps {
                        let ph = point_at(self, hi);
                        self.curves[ci] = Curve::Line { a: ph, b };
                    } else if hi >= 1.0 - eps {
                        let pl = point_at(self, lo);
                        self.curves[ci] = Curve::Line { a, b: pl };
                    } else {
                        let pl = point_at(self, lo);
                        let ph = point_at(self, hi);
                        self.curves[ci] = Curve::Line { a, b: pl };
                        self.curves.push(Curve::Line { a: ph, b });
                        let n = self.curves.len() - 1;
                        let copies: Vec<Constraint> = self
                            .constraints
                            .iter()
                            .filter_map(|k| match *k {
                                Constraint::Horizontal(c) if c == ci => Some(Constraint::Horizontal(n)),
                                Constraint::Vertical(c) if c == ci => Some(Constraint::Vertical(n)),
                                _ => None,
                            })
                            .collect();
                        self.constraints.extend(copies);
                        // Keep the two halves on one line.
                        self.constraints.push(Constraint::PointOnCurve(ph, ci));
                        self.constraints.push(Constraint::PointOnCurve(b, ci));
                        if self.construction.contains(&ci) {
                            self.construction.push(n);
                        }
                    }
                }
                Curve::Arc { c, a, b } => {
                    if lo <= eps {
                        let ph = point_at(self, hi);
                        self.curves[ci] = Curve::Arc { c, a: ph, b };
                    } else if hi >= 1.0 - eps {
                        let pl = point_at(self, lo);
                        self.curves[ci] = Curve::Arc { c, a, b: pl };
                    } else {
                        let pl = point_at(self, lo);
                        let ph = point_at(self, hi);
                        self.curves[ci] = Curve::Arc { c, a, b: pl };
                        self.curves.push(Curve::Arc { c, a: ph, b });
                        let n = self.curves.len() - 1;
                        if self.construction.contains(&ci) {
                            self.construction.push(n);
                        }
                    }
                }
                Curve::Circle { c, .. } => {
                    // What's left runs counter-clockwise from the far cut round to the near one.
                    let ph = point_at(self, hi);
                    let pl = point_at(self, lo);
                    self.curves[ci] = Curve::Arc { c, a: ph, b: pl };
                }
            }
            // Tangency only makes sense while the curves still meet.
            let keep: Vec<bool> = self.constraints.iter().map(|k| match *k {
                Constraint::Tangent(x, y) if x == ci || y == ci => self.shared(x, y).is_some(),
                _ => true,
            }).collect();
            let mut it = keep.iter();
            self.constraints.retain(|_| *it.next().unwrap());
            msg = "Trimmed".to_string();
        }
        // Ends that nothing uses any more go away.
        let mut dead: Vec<usize> = old_pts.into_iter().filter(|&p| p < self.points.len() && !self.curves.iter().any(|c| c.points().contains(&p))).collect();
        dead.sort_unstable_by(|a, b| b.cmp(a));
        dead.dedup();
        for p in dead {
            self.remove_point(p);
        }
        self.solve(None);
        Ok(msg)
    }

    /// Add freshly drawn contours: like `append_contours`, but lines drawn within a few degrees of
    /// level or plumb get a Horizontal/Vertical constraint (and are straightened by the solve).
    pub fn append_drawn(&mut self, cs: &[Contour], tol: f64, snap_deg: f64) -> Vec<usize> {
        let before = self.curves.len();
        self.append_contours(cs, tol);
        let lim = snap_deg.to_radians().tan();
        for i in before..self.curves.len() {
            if let Curve::Line { a, b } = self.curves[i] {
                let has = self.constraints.iter().any(|k| matches!(k, Constraint::Horizontal(c) | Constraint::Vertical(c) if *c == i));
                if has {
                    continue;
                }
                let d = self.points[b].p - self.points[a].p;
                if d.len() < 1e-6 {
                    continue;
                }
                if d.y.abs() <= d.x.abs() * lim {
                    self.constraints.push(Constraint::Horizontal(i));
                } else if d.x.abs() <= d.y.abs() * lim {
                    self.constraints.push(Constraint::Vertical(i));
                }
            }
        }
        if self.curves.len() > before {
            self.solve(None);
        }
        (before..self.curves.len()).collect()
    }

    /// Round the corner at point `pi` where two lines meet with an arc of radius `r`. The lines are
    /// trimmed back, the arc is tangent to both and carries a radius dimension. Returns the arc.
    pub fn fillet_point(&mut self, pi: usize, r: f64) -> Result<usize, String> {
        if r <= 0.0 {
            return Err("radius must be more than zero".into());
        }
        let lines: Vec<usize> = self.curves.iter().enumerate().filter(|(_, c)| matches!(c, Curve::Line { a, b } if *a == pi || *b == pi)).map(|(i, _)| i).collect();
        let others = self.curves.iter().filter(|c| !matches!(c, Curve::Line { .. }) && c.points().contains(&pi)).count();
        if lines.len() != 2 || others > 0 {
            return Err("pick a corner where exactly two lines meet".into());
        }
        let far = |ci: usize| match self.curves[ci] {
            Curve::Line { a, b } => if a == pi { b } else { a },
            _ => unreachable!(),
        };
        let p = self.points[pi].p;
        let (q1, q2) = (self.points[far(lines[0])].p, self.points[far(lines[1])].p);
        let (u1, u2) = ((q1 - p).norm(), (q2 - p).norm());
        let theta = u1.cross(u2).atan2(u1.dot(u2)).abs();
        if theta < 1e-3 || (PI - theta) < 1e-3 {
            return Err("the lines are straight through: nothing to round".into());
        }
        let t = r / (theta / 2.0).tan();
        if t > (q1 - p).len() - 1e-6 || t > (q2 - p).len() - 1e-6 {
            return Err("radius too big for these lines".into());
        }
        let t1 = p + u1 * t;
        let t2 = p + u2 * t;
        let bis = (u1 + u2).norm();
        let c = p + bis * (r / (theta / 2.0).sin());
        let (i1, i2, ic) = (self.add_point(t1), self.add_point(t2), self.add_point(c));
        for (ci, ni) in [(lines[0], i1), (lines[1], i2)] {
            if let Curve::Line { a, b } = &mut self.curves[ci] {
                if *a == pi {
                    *a = ni;
                } else {
                    *b = ni;
                }
            }
        }
        // A length on a trimmed line would now fight the fillet.
        self.constraints.retain(|k| !matches!(k, Constraint::Length(c, _) if *c == lines[0] || *c == lines[1]));
        let arc = if (t1 - c).cross(t2 - c) > 0.0 { Curve::Arc { c: ic, a: i1, b: i2 } } else { Curve::Arc { c: ic, a: i2, b: i1 } };
        self.curves.push(arc);
        let ai = self.curves.len() - 1;
        self.constraints.push(Constraint::Tangent(lines[0], ai));
        self.constraints.push(Constraint::Tangent(lines[1], ai));
        self.constraints.push(Constraint::Radius(ai, r));
        // The sharp corner point is gone; anything that hung off it goes too.
        let used = self.curves.iter().any(|c| c.points().contains(&pi));
        if !used {
            self.remove_point(pi);
        }
        self.solve(None);
        Ok(ai)
    }

    /// Mirror curves across a line. Mirrored points are tied with Symmetric constraints (points on
    /// the line are shared), circles get Equal radius. Returns the new curves.
    pub fn mirror(&mut self, curves: &[usize], axis: usize) -> Result<Vec<usize>, String> {
        let Some(Curve::Line { a: la, b: lb }) = self.curves.get(axis).copied() else { return Err("pick a line to mirror across".into()) };
        let (p0, p1) = (self.points[la].p, self.points[lb].p);
        let d = (p1 - p0).norm();
        if (p1 - p0).len() < 1e-9 {
            return Err("the mirror line has no length".into());
        }
        let refl = |q: V2| {
            let v = q - p0;
            let along = d * v.dot(d);
            p0 + along * 2.0 - v
        };
        let mut map: std::collections::HashMap<usize, usize> = Default::default();
        let mut out = vec![];
        let tol = 1e-6 * (p1 - p0).len().max(1.0);
        let mut mp = |s: &mut Sketch, pi: usize| -> usize {
            if let Some(&m) = map.get(&pi) {
                return m;
            }
            let q = s.points[pi].p;
            let on_axis = pi == la || pi == lb || d.cross(q - p0).abs() < tol;
            let m = if on_axis {
                pi
            } else {
                let m = s.add_point(refl(q));
                s.constraints.push(Constraint::Symmetric(pi, m, axis));
                m
            };
            map.insert(pi, m);
            m
        };
        for &ci in curves {
            if ci == axis || ci >= self.curves.len() {
                continue;
            }
            let nc = match self.curves[ci] {
                Curve::Line { a, b } => Curve::Line { a: mp(self, a), b: mp(self, b) },
                // Mirroring flips the turning direction: swap the ends to stay counter-clockwise.
                Curve::Arc { c, a, b } => Curve::Arc { c: mp(self, c), a: mp(self, b), b: mp(self, a) },
                Curve::Circle { c, r } => Curve::Circle { c: mp(self, c), r },
            };
            self.curves.push(nc);
            let ni = self.curves.len() - 1;
            if matches!(nc, Curve::Circle { .. }) {
                self.constraints.push(Constraint::Equal(ci, ni));
            }
            if self.construction.contains(&ci) {
                self.construction.push(ni);
            }
            out.push(ni);
        }
        if out.is_empty() {
            return Err("select the curves to mirror and then the mirror line".into());
        }
        self.solve(None);
        Ok(out)
    }

    /// Offset curves by `d` (positive = outward for closed loops, left of travel for open
    /// chains). Circles stay circles around the same centre. Returns the new curves.
    pub fn offset_curves(&mut self, curves: &[usize], d: f64) -> Result<Vec<usize>, String> {
        if d.abs() < 1e-9 {
            return Err("distance must not be zero".into());
        }
        let before = self.curves.len();
        let mut rest = vec![];
        for &ci in curves {
            match self.curves.get(ci).copied() {
                Some(Curve::Circle { c, r }) => {
                    let nr = r + d;
                    if nr <= 1e-6 {
                        return Err("the offset swallows the circle".into());
                    }
                    self.curves.push(Curve::Circle { c, r: nr });
                }
                Some(_) => rest.push(ci),
                None => {}
            }
        }
        if !rest.is_empty() {
            // Chain just the chosen curves into contours and offset those.
            let mut tmp = self.clone();
            tmp.construction = (0..tmp.curves.len()).filter(|i| !rest.contains(i)).collect();
            let mut new_cs = vec![];
            for c in tmp.contours() {
                // Closed: + is outward. Open: + is to the left of the chain's direction (as the
                // Offset button says).
                let off = if c.closed { crate::geom::offset_outward(&c, d) } else { crate::geom::offset(&c, d) };
                new_cs.extend(off);
            }
            if new_cs.is_empty() {
                return Err("nothing left after the offset (distance too big?)".into());
            }
            self.append_contours(&new_cs, 1e-6);
        }
        if self.curves.len() == before {
            return Err("select lines, arcs or circles to offset".into());
        }
        self.solve(None);
        Ok((before..self.curves.len()).collect())
    }

    /// Add obvious constraints between consecutive curves `ids` (H/V lines, smooth tangency).
    pub fn auto_constraints(&mut self, ids: &[usize], closed: bool) {
        for &i in ids {
            if let Curve::Line { a, b } = self.curves[i] {
                let d = self.points[b].p - self.points[a].p;
                if d.len() > 1e-6 {
                    if d.y.abs() < 1e-6 * d.len().max(1.0) {
                        self.constraints.push(Constraint::Horizontal(i));
                    } else if d.x.abs() < 1e-6 * d.len().max(1.0) {
                        self.constraints.push(Constraint::Vertical(i));
                    }
                }
            }
        }
        let n = ids.len();
        let pairs = if closed { n } else { n.saturating_sub(1) };
        for k in 0..pairs {
            let (c1, c2) = (ids[k], ids[(k + 1) % n]);
            let is_arc = |c: usize| matches!(self.curves[c], Curve::Arc { .. });
            if !(is_arc(c1) || is_arc(c2)) {
                continue;
            }
            if let Some(p) = self.shared(c1, c2) {
                let t1 = self.tangent_at(c1, p);
                let t2 = self.tangent_at(c2, p);
                if let (Some(t1), Some(t2)) = (t1, t2)
                    && t1.cross(t2).abs() < 1e-4
                {
                    self.constraints.push(Constraint::Tangent(c1, c2));
                }
            }
        }
    }

    fn tangent_at(&self, ci: usize, p: usize) -> Option<V2> {
        match self.curves[ci] {
            Curve::Line { a, b } => Some((self.points[b].p - self.points[a].p).norm()),
            Curve::Arc { c, .. } => Some((self.points[p].p - self.points[c].p).norm().perp()),
            Curve::Circle { .. } => None,
        }
    }

    /// Apply a similarity transform (positions, radii and length dimensions).
    pub fn transform(&mut self, xf: &crate::geom::Xform) {
        let s = xf.uniform_scale();
        for p in &mut self.points {
            p.p = xf.apply(p.p);
        }
        for c in &mut self.curves {
            if let Curve::Circle { r, .. } = c {
                *r *= s;
            }
        }
        for k in &mut self.constraints {
            if let Some(v) = k.value()
                && !k.is_angle()
            {
                k.set_value(v * s);
            }
        }
        // Horizontal / vertical are about the sheet's axes, not the shape: after a quarter turn
        // they swap, after a half turn they stay, and at any other angle they no longer hold
        // (keeping them would pull the turned sketch back crooked on the next solve).
        let d = xf.apply(crate::geom::v2(1.0, 0.0)) - xf.apply(crate::geom::V2::ZERO);
        let turns = d.y.atan2(d.x) / std::f64::consts::FRAC_PI_2;
        let q = turns.round();
        if (turns - q).abs() < 1e-6 {
            if (q as i64).rem_euclid(2) == 1 {
                for k in &mut self.constraints {
                    *k = match *k {
                        Constraint::Horizontal(c) => Constraint::Vertical(c),
                        Constraint::Vertical(c) => Constraint::Horizontal(c),
                        Constraint::HDistance(a, b, v) => Constraint::VDistance(a, b, v),
                        Constraint::VDistance(a, b, v) => Constraint::HDistance(a, b, v),
                        k => k,
                    };
                }
            }
        } else {
            self.constraints.retain(|k| !matches!(k, Constraint::Horizontal(_) | Constraint::Vertical(_) | Constraint::HDistance(..) | Constraint::VDistance(..)));
        }
    }

    /// Remove a point and everything that uses it.
    pub fn remove_point(&mut self, pi: usize) {
        let dead: Vec<usize> = self.curves.iter().enumerate().filter(|(_, c)| c.points().contains(&pi)).map(|(i, _)| i).collect();
        for ci in dead.into_iter().rev() {
            self.remove_curve(ci);
        }
        self.constraints.retain(|k| !constraint_points(k).contains(&pi));
        self.points.remove(pi);
        let fix = |i: &mut usize| {
            if *i > pi {
                *i -= 1;
            }
        };
        for c in &mut self.curves {
            match c {
                Curve::Line { a, b } => {
                    fix(a);
                    fix(b);
                }
                Curve::Arc { c, a, b } => {
                    fix(c);
                    fix(a);
                    fix(b);
                }
                Curve::Circle { c, .. } => fix(c),
            }
        }
        for k in &mut self.constraints {
            remap_points(k, &fix);
        }
    }

    /// Remove a curve and the constraints on it (its points stay).
    pub fn remove_curve(&mut self, ci: usize) {
        self.constraints.retain(|k| !k.curves().contains(&ci));
        self.curves.remove(ci);
        self.construction.retain(|&c| c != ci);
        for c in &mut self.construction {
            if *c > ci {
                *c -= 1;
            }
        }
        for k in &mut self.constraints {
            remap_curves(k, ci);
        }
    }
}

fn constraint_points(k: &Constraint) -> Vec<usize> {
    match *k {
        Constraint::Coincident(a, b) | Constraint::Distance(a, b, _) | Constraint::HDistance(a, b, _) | Constraint::VDistance(a, b, _) => vec![a, b],
        Constraint::PointOnCurve(p, _) | Constraint::Midpoint(p, _) => vec![p],
        Constraint::Symmetric(p, q, _) => vec![p, q],
        _ => vec![],
    }
}

fn remap_points(k: &mut Constraint, f: &dyn Fn(&mut usize)) {
    match k {
        Constraint::Coincident(a, b) | Constraint::Distance(a, b, _) | Constraint::HDistance(a, b, _) | Constraint::VDistance(a, b, _) => {
            f(a);
            f(b);
        }
        Constraint::PointOnCurve(p, _) | Constraint::Midpoint(p, _) => f(p),
        Constraint::Symmetric(p, q, _) => {
            f(p);
            f(q);
        }
        _ => {}
    }
}

fn remap_curves(k: &mut Constraint, removed: usize) {
    let fix = |i: &mut usize| {
        if *i > removed {
            *i -= 1;
        }
    };
    match k {
        Constraint::Horizontal(c) | Constraint::Vertical(c) | Constraint::Length(c, _) | Constraint::Radius(c, _) => fix(c),
        Constraint::Parallel(a, b) | Constraint::Perpendicular(a, b) | Constraint::Equal(a, b) | Constraint::Tangent(a, b) | Constraint::Angle(a, b, _) => {
            fix(a);
            fix(b);
        }
        Constraint::PointOnCurve(_, c) | Constraint::Midpoint(_, c) | Constraint::Symmetric(_, _, c) => fix(c),
        _ => {}
    }
}

/// Parse a length typed by a person: "1.25", "3/4", "1 1/2", "1-1/2", "25mm", "2in", "1.5\"",
/// "-0.5". Plain numbers are in `default_mm_per_unit` units. Returns millimetres.
pub fn parse_length(text: &str, default_mm_per_unit: f64) -> Option<f64> {
    let t = text.trim().to_lowercase().replace(',', ".");
    if t.is_empty() {
        return None;
    }
    let (num, scale) = if let Some(x) = t.strip_suffix("mm") {
        (x.trim().to_string(), 1.0)
    } else if let Some(x) = t.strip_suffix("cm") {
        (x.trim().to_string(), 10.0)
    } else if let Some(x) = t.strip_suffix("in").or_else(|| t.strip_suffix('"')) {
        (x.trim().to_string(), 25.4)
    } else if let Some(x) = t.strip_suffix("ft").or_else(|| t.strip_suffix('\'')) {
        (x.trim().to_string(), 304.8)
    } else {
        (t.clone(), default_mm_per_unit)
    };
    let (neg, num) = match num.strip_prefix('-') {
        Some(r) => (true, r.trim().to_string()),
        None => (false, num),
    };
    let frac = |f: &str| -> Option<f64> {
        match f.split_once('/') {
            Some((a, b)) => {
                let (a, b) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
                if b == 0.0 { None } else { Some(a / b) }
            }
            None => f.trim().parse::<f64>().ok(),
        }
    };
    let v = if num.contains('/') && (num.contains(' ') || num.contains('-')) {
        let (whole, f) = num.split_once([' ', '-'])?;
        whole.trim().parse::<f64>().ok()? + frac(f)?
    } else {
        frac(&num)?
    };
    let v = v * scale;
    // "nan", "inf" and overflowing numbers parse as floats but aren't lengths.
    if !v.is_finite() {
        return None;
    }
    Some(if neg { -v } else { v })
}

/// Gaussian elimination with partial pivoting. `a` is n×n row-major (destroyed).
fn solve_linear(a: &mut [f64], b: &[f64], n: usize) -> Option<Vec<f64>> {
    let mut b = b.to_vec();
    for col in 0..n {
        let piv = (col..n).max_by(|&i, &j| a[i * n + col].abs().total_cmp(&a[j * n + col].abs()))?;
        if a[piv * n + col].abs() < 1e-300 {
            return None;
        }
        if piv != col {
            for k in 0..n {
                a.swap(piv * n + k, col * n + k);
            }
            b.swap(piv, col);
        }
        let d = a[col * n + col];
        for row in col + 1..n {
            let f = a[row * n + col] / d;
            if f == 0.0 {
                continue;
            }
            for k in col..n {
                a[row * n + k] -= f * a[col * n + k];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for row in (0..n).rev() {
        let mut s = b[row];
        for k in row + 1..n {
            s -= a[row * n + k] * x[k];
        }
        x[row] = s / a[row * n + row];
    }
    Some(x)
}

/// Rank of an m×n row-major matrix (destroyed) by elimination with a relative tolerance.
fn matrix_rank(a: &mut [f64], m: usize, n: usize, tol: f64) -> usize {
    let scale = a.iter().fold(0.0f64, |s, x| s.max(x.abs())).max(1e-12);
    let mut rank = 0;
    let mut row = 0;
    for col in 0..n {
        if row >= m {
            break;
        }
        let piv = (row..m).max_by(|&i, &j| a[i * n + col].abs().total_cmp(&a[j * n + col].abs())).unwrap();
        if a[piv * n + col].abs() <= tol * scale {
            continue;
        }
        for k in 0..n {
            a.swap(piv * n + k, row * n + k);
        }
        for r in row + 1..m {
            let f = a[r * n + col] / a[row * n + col];
            for k in col..n {
                a[r * n + k] -= f * a[row * n + k];
            }
        }
        row += 1;
        rank += 1;
    }
    rank
}

/// The centre of the circle through three points (for 3-point arcs).
pub fn circle_centre(a: V2, b: V2, c: V2) -> Option<V2> {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, b2, c2) = (a.len2(), b.len2(), c.len2());
    Some(v2((a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d, (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_sketch() -> Sketch {
        // A sloppy quadrilateral that constraints will square up.
        let mut s = Sketch::default();
        let p = [v2(0.0, 0.0), v2(48.0, 2.0), v2(51.0, 31.0), v2(-1.0, 29.0)];
        let l: Vec<usize> = (0..4).map(|i| s.add_line(p[i], p[(i + 1) % 4], 1e-6)).collect();
        s.points[0].fixed = true;
        s.constraints.push(Constraint::Horizontal(l[0]));
        s.constraints.push(Constraint::Horizontal(l[2]));
        s.constraints.push(Constraint::Vertical(l[1]));
        s.constraints.push(Constraint::Vertical(l[3]));
        s.constraints.push(Constraint::Length(l[0], 50.0));
        s.constraints.push(Constraint::Length(l[1], 30.0));
        s
    }

    #[test]
    fn rectangle_solves_fully() {
        let mut s = rect_sketch();
        let r = s.solve(None);
        assert!(r.converged, "{r:?}");
        assert_eq!(r.dof, 0, "{r:?}");
        let cs = s.contours();
        assert_eq!(cs.len(), 1);
        assert!(cs[0].closed);
        assert!((cs[0].area().abs() - 1500.0).abs() < 1e-6, "{}", cs[0].area());
    }

    #[test]
    fn changing_a_dimension_resizes() {
        let mut s = rect_sketch();
        s.solve(None);
        let li = s.constraints.iter().position(|k| matches!(k, Constraint::Length(_, v) if (*v - 50.0).abs() < 1e-9)).unwrap();
        s.constraints[li].set_value(80.0);
        let r = s.solve(None);
        assert!(r.converged);
        assert!((s.contours()[0].bbox().w() - 80.0).abs() < 1e-6);
    }

    #[test]
    fn under_constrained_reports_dof() {
        let mut s = Sketch::default();
        s.add_line(v2(0.0, 0.0), v2(10.0, 0.0), 1e-6);
        assert_eq!(s.dof(), 4);
        s.constraints.push(Constraint::Horizontal(0));
        assert_eq!(s.dof(), 3);
    }

    #[test]
    fn tangent_line_arc() {
        // Slot outline from contours keeps tangency and stays valid when the width changes.
        let slot = Contour::slot(v2(0.0, 0.0), v2(40.0, 0.0), 5.0);
        let mut s = Sketch::from_contours(&[slot]);
        assert!(s.constraints.iter().any(|k| matches!(k, Constraint::Tangent(..))));
        let r = s.solve(None);
        assert!(r.converged, "{r:?}");
        let cs = s.contours();
        assert_eq!(cs.len(), 1);
        assert!(cs[0].closed);
        let want = 40.0 * 10.0 + std::f64::consts::PI * 25.0;
        assert!((cs[0].area().abs() - want).abs() < 1e-6, "{} vs {want}", cs[0].area());
    }

    #[test]
    fn drag_moves_free_point_only() {
        let mut s = rect_sketch();
        s.solve(None);
        // Drag corner 2 (opposite the fixed origin): with full constraints nothing can move.
        let before = s.points[2].p;
        s.solve(Some((2, before + v2(10.0, 10.0))));
        let r = s.solve(None);
        assert!(r.converged);
        assert!(s.points[2].p.near(before, 1e-4), "{:?}", s.points[2].p);
        // Remove the length dimension: now the drag stretches it.
        s.constraints.retain(|k| !matches!(k, Constraint::Length(_, v) if (*v - 50.0).abs() < 1e-9));
        s.solve(Some((2, before + v2(10.0, 0.0))));
        assert!(s.points[2].p.x > before.x + 5.0, "{:?}", s.points[2].p);
        assert!(s.solve(None).converged);
    }

    #[test]
    fn circle_radius_dimension() {
        let mut s = Sketch::default();
        let c = s.add_circle(v2(10.0, 10.0), 4.0, 1e-6);
        s.constraints.push(Constraint::Radius(c, 7.5));
        assert!(s.solve(None).converged);
        if let Curve::Circle { r, .. } = s.curves[c] {
            assert!((r - 7.5).abs() < 1e-6);
        }
    }
}

#[cfg(test)]
mod dof_tests {
    use super::*;

    #[test]
    fn parse_lengths() {
        let close = |t: &str, d: f64, want: f64| (parse_length(t, d).unwrap() - want).abs() < 1e-9;
        assert!(close("3/4", 25.4, 19.05));
        assert!(close("1 1/2", 25.4, 38.1));
        assert!(close("1-1/2", 25.4, 38.1));
        assert!(close("25mm", 25.4, 25.0));
        assert!(close("2in", 1.0, 50.8));
        assert!((parse_length("0.125", 25.4).unwrap() - 3.175).abs() < 1e-9);
        assert_eq!(parse_length("abc", 25.4), None);
    }

    #[test]
    fn construction_and_symmetry() {
        let mut s = Sketch::default();
        let axis = s.add_line(v2(10.0, -5.0), v2(10.0, 25.0), 1e-6);
        s.construction.push(axis);
        let p = s.add_point(v2(3.0, 4.0));
        let q = s.add_point(v2(18.0, 6.0));
        s.constraints.push(Constraint::Symmetric(p, q, axis));
        s.constraints.push(Constraint::Vertical(axis));
        assert!(s.solve(None).converged);
        assert!(((s.points[p].p.x + s.points[q].p.x) / 2.0 - s.points[0].p.x).abs() < 1e-6);
        assert!((s.points[p].p.y - s.points[q].p.y).abs() < 1e-6);
        assert!(s.contours().is_empty(), "construction lines are never cut");
    }
    #[test]
    fn rounded_rect_has_eight_dof() {
        // Position (2) + width + height + 4 corner radii.
        let c = Contour::rounded_rect(v2(0.0, 0.0), v2(120.0, 80.0), 15.0);
        let s = Sketch::from_contours(&[c]);
        assert_eq!(s.dof(), 8);
    }

    #[test]
    fn fillet_a_rectangle_corner() {
        let mut s = Sketch::from_contours(&[Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))]);
        let corner = s.points.iter().position(|p| p.p.near(v2(100.0, 50.0), 1e-6)).unwrap();
        let arc = s.fillet_point(corner, 10.0).unwrap();
        let r = s.solve(None);
        assert!(r.converged, "{r:?}");
        let Curve::Arc { c, a, b } = s.curves[arc] else { panic!() };
        let ctr = s.points[c].p;
        assert!(ctr.near(v2(90.0, 40.0), 1e-4), "{ctr:?}");
        for q in [s.points[a].p, s.points[b].p] {
            assert!((q.dist(ctr) - 10.0).abs() < 1e-4);
        }
        // Still one closed loop; the arc runs the short way around.
        let cs = s.contours();
        assert_eq!(cs.len(), 1);
        assert!(cs[0].closed);
        let expect = 100.0 * 50.0 - (100.0 - 25.0 * PI);
        assert!((cs[0].area().abs() - expect).abs() < 0.5, "{} vs {expect}", cs[0].area().abs());
        // Radius dimension drives it.
        let k = s.constraints.iter().position(|k| matches!(k, Constraint::Radius(..))).unwrap();
        s.constraints[k].set_value(20.0);
        assert!(s.solve(None).converged);
        let Curve::Arc { c, a, .. } = s.curves[arc] else { panic!() };
        assert!((s.points[a].p.dist(s.points[c].p) - 20.0).abs() < 1e-3);
        assert!(s.fillet_point(0, 500.0).is_err());
    }

    #[test]
    fn mirror_and_offset() {
        let mut s = Sketch::default();
        let axis = s.add_line(v2(0.0, -50.0), v2(0.0, 50.0), 1e-6);
        s.construction.push(axis);
        // A centre line normally sits still (fixed or dimensioned to the origin).
        s.points[0].fixed = true;
        s.points[1].fixed = true;
        let l1 = s.add_line(v2(0.0, 20.0), v2(30.0, 20.0), 1e-6);
        let l2 = s.add_line(v2(30.0, 20.0), v2(30.0, -20.0), 1e-6);
        let l3 = s.add_line(v2(30.0, -20.0), v2(0.0, -20.0), 1e-6);
        let circ = s.add_circle(v2(15.0, 0.0), 5.0, 1e-6);
        let new = s.mirror(&[l1, l2, l3, circ], axis).unwrap();
        assert_eq!(new.len(), 4);
        assert!(s.solve(None).converged);
        // The mirrored half closes the outline: one 60×40 loop plus two circles.
        let cs = s.contours();
        let loops: Vec<&Contour> = cs.iter().filter(|c| c.closed && c.area().abs() > 1000.0).collect();
        assert_eq!(loops.len(), 1, "{:?}", cs.iter().map(|c| c.area()).collect::<Vec<_>>());
        assert!((loops[0].area().abs() - 2400.0).abs() < 1e-3);
        // Moving a point drags its mirror image along.
        let p = s.points.iter().position(|q| q.p.near(v2(30.0, 20.0), 1e-6)).unwrap();
        s.solve(Some((p, v2(40.0, 20.0))));
        assert!(s.points.iter().any(|q| q.p.near(v2(-40.0, 20.0), 1e-3)));
        // Offset the circles out by 2: concentric circles of radius 7.
        let circles: Vec<usize> = (0..s.curves.len()).filter(|&i| matches!(s.curves[i], Curve::Circle { .. })).collect();
        let off = s.offset_curves(&circles, 2.0).unwrap();
        assert_eq!(off.len(), 2);
        for i in off {
            let Curve::Circle { r, .. } = s.curves[i] else { panic!() };
            assert!((r - 7.0).abs() < 1e-9);
        }
        // Offset the whole outline out by 5.
        let outline: Vec<usize> = (0..s.curves.len()).filter(|&i| matches!(s.curves[i], Curve::Line { .. }) && i != axis).collect();
        let n0 = s.curves.len();
        s.offset_curves(&outline, 5.0).unwrap();
        assert!(s.curves.len() > n0);
    }

    #[test]
    fn nearly_level_lines_snap() {
        let mut s = Sketch::default();
        s.append_drawn(&[Contour::polyline(&[v2(0.0, 0.0), v2(100.0, 3.0)], false)], 1e-6, 4.0);
        assert!(matches!(s.constraints[0], Constraint::Horizontal(_)));
        assert!((s.points[0].p.y - s.points[1].p.y).abs() < 1e-6);
        s.append_drawn(&[Contour::polyline(&[v2(0.0, 0.0), v2(50.0, 40.0)], false)], 1e-6, 4.0);
        assert_eq!(s.constraints.len(), 1, "a diagonal stays free");
    }

    #[test]
    fn mirror_after_fillet() {
        let i = 25.4;
        let mut s = Sketch::from_contours(&[Contour::rect(v2(1.0 * i, 1.0 * i), v2(7.0 * i, 4.0 * i))]);
        s.add_circle(v2(3.0 * i, 2.5 * i), 0.5 * i, 1e-6);
        let axis_l = s.add_line(v2(8.0 * i, 0.0), v2(8.0 * i, 5.0 * i), 1e-6);
        s.auto_constraints(&[axis_l], false);
        s.solve(None);
        s.fillet_point(3, 0.5 * i).unwrap();
        s.fillet_point(2, 0.5 * i).unwrap();
        // The fillets trimmed the top edge to 5" too: pick the axis by position, not length.
        let axis = (0..s.curves.len()).find(|&c| matches!(s.curves[c], Curve::Line { a, b } if (s.points[a].p.x - 8.0 * i).abs() < 1e-6 && (s.points[b].p.x - 8.0 * i).abs() < 1e-6)).unwrap();
        let others: Vec<usize> = (0..s.curves.len()).filter(|&c| c != axis).collect();
        s.mirror(&others, axis).unwrap();
        assert!(s.solve(None).converged);
        let bb = s.contours().iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
        assert!((bb.max.x / i - 15.0).abs() < 1e-3 && (bb.min.x / i - 1.0).abs() < 1e-3, "{bb:?}");
    }

    #[test]
    fn trim_notch_out_of_a_rectangle() {
        // 100 × 50 rectangle with a circle (r 10) across the middle of its top side.
        let mut s = Sketch::from_contours(&[Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))]);
        let circ = s.add_circle(v2(50.0, 50.0), 10.0, 1e-6);
        let _ = circ;
        // Trim the piece of the top side inside the circle, then the upper half of the circle.
        s.trim_at(v2(50.0, 50.0), 1.0).unwrap();
        s.trim_at(v2(50.0, 60.0), 1.0).unwrap();
        let r = s.solve(None);
        assert!(r.converged, "{r:?}");
        // One closed outline with a semicircular notch: area = rect - half circle.
        let cs = s.contours();
        let closed: Vec<&Contour> = cs.iter().filter(|c| c.closed).collect();
        assert_eq!(closed.len(), 1, "{:?}", cs.iter().map(|c| (c.closed, c.area())).collect::<Vec<_>>());
        let want = 100.0 * 50.0 - PI * 100.0 / 2.0;
        assert!((closed[0].area().abs() - want).abs() < 0.5, "{} vs {want}", closed[0].area().abs());
        // Nothing moved.
        assert!(s.points.iter().any(|p| p.p.near(v2(40.0, 50.0), 1e-6)));
        assert!(s.points.iter().any(|p| p.p.near(v2(60.0, 50.0), 1e-6)));
    }

    #[test]
    fn trim_line_ends_and_lone_curves() {
        // A plus sign: trim one arm back to the crossing.
        let mut s = Sketch::default();
        let h = s.add_line(v2(-50.0, 0.0), v2(50.0, 0.0), 1e-6);
        s.add_line(v2(0.0, -50.0), v2(0.0, 50.0), 1e-6);
        s.constraints.push(Constraint::Horizontal(h));
        s.trim_at(v2(30.0, 0.0), 1.0).unwrap();
        let Curve::Line { a, b } = s.curves[h] else { panic!() };
        let (pa, pb) = (s.points[a].p, s.points[b].p);
        assert!(pa.near(v2(-50.0, 0.0), 1e-6) && pb.near(v2(0.0, 0.0), 1e-6), "{pa:?} {pb:?}");
        assert!(s.solve(None).converged);
        // A line crossing nothing is removed entirely.
        let lone = s.add_line(v2(200.0, 200.0), v2(300.0, 200.0), 1e-6);
        let n = s.curves.len();
        s.trim_at(v2(250.0, 200.0), 1.0).unwrap();
        assert_eq!(s.curves.len(), n - 1);
        let _ = lone;
        // Trimming the middle of a line crossed twice splits it in two.
        let mut s = Sketch::default();
        let l = s.add_line(v2(0.0, 0.0), v2(100.0, 0.0), 1e-6);
        s.add_line(v2(30.0, -10.0), v2(30.0, 10.0), 1e-6);
        s.add_line(v2(70.0, -10.0), v2(70.0, 10.0), 1e-6);
        s.trim_at(v2(50.0, 0.0), 1.0).unwrap();
        assert_eq!(s.curves.iter().filter(|c| matches!(c, Curve::Line { .. })).count(), 4);
        let Curve::Line { b, .. } = s.curves[l] else { panic!() };
        assert!(s.points[b].p.near(v2(30.0, 0.0), 1e-6));
        assert!(s.solve(None).converged);
        let pv = s.trim_preview(v2(50.0, 0.0), 1.0);
        assert!(pv.is_none(), "the gap is empty now");
    }

    #[test]
    fn sketch_fixes_from_review() {
        // Lengths that aren't numbers are refused.
        for t in ["nan", "inf", "-inf", "1e400"] {
            assert_eq!(parse_length(t, 25.4), None, "{t}");
        }
        // A quarter turn swaps horizontal and vertical; another angle drops them.
        let mut s = Sketch::default();
        let a = s.add_point(crate::geom::v2(0.0, 0.0));
        let b = s.add_point(crate::geom::v2(10.0, 0.0));
        s.curves.push(Curve::Line { a, b });
        let l = s.curves.len() - 1;
        s.constraints.push(Constraint::Horizontal(l));
        let mut q = s.clone();
        q.transform(&crate::geom::Xform::rotate(std::f64::consts::FRAC_PI_2));
        assert_eq!(q.constraints, vec![Constraint::Vertical(l)]);
        let mut r = s.clone();
        r.transform(&crate::geom::Xform::rotate(0.3));
        assert!(r.constraints.is_empty());
        let before = r.points[b].p;
        r.solve(None);
        assert!(r.points[b].p.dist(before) < 1e-6, "the turned line stays where it was put");
        // Open chains offset to the left for a positive distance.
        let mut o = s.clone();
        o.constraints.clear();
        let new = o.offset_curves(&[l], 2.0).unwrap();
        let ys: Vec<f64> = new.iter().flat_map(|&ci| o.curves[ci].points()).map(|p| o.points[p].p.y).collect();
        assert!(ys.iter().all(|&y| (y - 2.0).abs() < 1e-6), "{ys:?}");
    }

}
