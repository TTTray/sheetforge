//! Sketch tools beyond the basics: extend, break, whole-chain picks, smooth curves through
//! points, centre rectangles, and working out which dimension a pick means.

use crate::geom::{Contour, Seg, V2, seg_intersections};
use crate::sketch::{Constraint, Curve, Sketch};
use std::f64::consts::TAU;

/// Below this (mm) two points are the same place.
const SAME: f64 = 1e-6;

impl Sketch {
    /// The two points an open curve runs between.
    pub fn ends_of(&self, ci: usize) -> Option<(usize, usize)> {
        match self.curves[ci] {
            Curve::Line { a, b } | Curve::Arc { a, b, .. } => Some((a, b)),
            Curve::Spline { ref pts, closed: false } => Some((*pts.first()?, *pts.last()?)),
            _ => None,
        }
    }

    /// The point a curve is centred on (arcs and circles).
    pub fn centre_of(&self, ci: usize) -> Option<usize> {
        match self.curves[ci] {
            Curve::Arc { c, .. } | Curve::Circle { c, .. } | Curve::Ellipse { c, .. } => Some(c),
            _ => None,
        }
    }

    pub fn radius_of(&self, ci: usize) -> Option<f64> {
        match self.curves[ci] {
            Curve::Arc { c, a, .. } => Some(self.points[a].p.dist(self.points[c].p)),
            Curve::Circle { r, .. } | Curve::Ellipse { r, .. } => Some(r),
            _ => None,
        }
    }

    /// Every curve joined end to end with `ci` (itself included). Construction lines don't carry
    /// the chain on, and a point where three or more curves meet ends it.
    pub fn chain(&self, ci: usize) -> Vec<usize> {
        let solid = |c: usize| self.construction.contains(&c) == self.construction.contains(&ci);
        let at = |p: usize| -> Vec<usize> { (0..self.curves.len()).filter(|&c| solid(c) && self.ends_of(c).is_some_and(|(a, b)| a == p || b == p)).collect() };
        let mut out = vec![ci];
        let mut todo = vec![ci];
        while let Some(c) = todo.pop() {
            let Some((a, b)) = self.ends_of(c) else { continue };
            for p in [a, b] {
                let here = at(p);
                if here.len() == 2 {
                    for n in here {
                        if !out.contains(&n) {
                            out.push(n);
                            todo.push(n);
                        }
                    }
                }
            }
        }
        out
    }

    /// Split a curve in two at the spot nearest `w`. Returns the new point.
    pub fn break_curve(&mut self, ci: usize, w: V2) -> Result<usize, String> {
        let segs = self.curve_segs(ci);
        let q = segs.iter().map(|s| (s.closest(w), s)).min_by(|a, b| a.0.1.total_cmp(&b.0.1)).map(|((t, _), s)| s.at(t)).ok_or("nothing there")?;
        // Sizes and pairings are about the whole curve; directions hold for both halves.
        let split = |k: &Constraint, new: usize| -> Option<Constraint> {
            match *k {
                Constraint::Horizontal(c) if c == ci => Some(Constraint::Horizontal(new)),
                Constraint::Vertical(c) if c == ci => Some(Constraint::Vertical(new)),
                _ => None,
            }
        };
        let whole = |k: &Constraint| match *k {
            Constraint::Length(c, _) => c == ci,
            Constraint::Equal(a, b) => a == ci || b == ci,
            Constraint::Midpoint(_, c) => c == ci,
            _ => false,
        };
        match self.curves[ci] {
            Curve::Line { a, b } => {
                if q.near(self.points[a].p, SAME) || q.near(self.points[b].p, SAME) {
                    return Err("that's already the end of the line".into());
                }
                let m = self.add_point(q);
                let keep: Vec<bool> = self.constraints.iter().map(|k| !whole(k)).collect();
                self.keep_only(&keep);
                self.curves[ci] = Curve::Line { a, b: m };
                self.curves.push(Curve::Line { a: m, b });
                let new = self.curves.len() - 1;
                let add: Vec<Constraint> = self.constraints.iter().filter_map(|k| split(k, new)).collect();
                if add.is_empty() {
                    // Still one straight line until something says otherwise.
                    self.constraints.push(Constraint::Collinear(ci, new));
                } else {
                    self.constraints.extend(add);
                }
                self.hand_over(ci, new, b);
                self.keep_construction(ci, &[new]);
                Ok(m)
            }
            Curve::Arc { c, a, b } => {
                if q.near(self.points[a].p, SAME) || q.near(self.points[b].p, SAME) {
                    return Err("that's already the end of the arc".into());
                }
                let m = self.add_point(q);
                let keep: Vec<bool> = self.constraints.iter().map(|k| !whole(k)).collect();
                self.keep_only(&keep);
                self.curves[ci] = Curve::Arc { c, a, b: m };
                self.curves.push(Curve::Arc { c, a: m, b });
                let new = self.curves.len() - 1;
                self.hand_over(ci, new, b);
                self.keep_construction(ci, &[new]);
                Ok(m)
            }
            Curve::Circle { c, .. } => {
                // A circle opens into two arcs: at the click and straight across from it.
                let pc = self.points[c].p;
                let (m, o) = (self.add_point(q), self.add_point(pc * 2.0 - q));
                let keep: Vec<bool> = self.constraints.iter().map(|k| !whole(k)).collect();
                self.keep_only(&keep);
                self.curves[ci] = Curve::Arc { c, a: m, b: o };
                self.curves.push(Curve::Arc { c, a: o, b: m });
                let new = self.curves.len() - 1;
                self.keep_construction(ci, &[new]);
                Ok(m)
            }
            Curve::Ellipse { .. } | Curve::Spline { .. } => Err("ellipses and splines can't be broken; trim them instead".into()),
        }
    }

    pub(crate) fn keep_construction(&mut self, of: usize, new: &[usize]) {
        if self.construction.contains(&of) {
            self.construction.extend(new);
        }
    }

    /// `from` was split and its end at point `at` now belongs to `to`: tangencies and angles with
    /// whatever meets it there go along, and so do points lying on that part.
    fn hand_over(&mut self, from: usize, to: usize, at: usize) {
        let ends: Vec<Option<(usize, usize)>> = (0..self.curves.len()).map(|c| self.ends_of(c)).collect();
        let nearer: Vec<bool> = self.points.iter().map(|p| self.curve_distance(to, p.p) < self.curve_distance(from, p.p)).collect();
        for k in &mut self.constraints {
            match k {
                Constraint::Tangent(x, y) | Constraint::Angle(x, y, _) => {
                    let other = if *x == from { *y } else if *y == from { *x } else { continue };
                    if ends[other].is_some_and(|(a, b)| a == at || b == at) {
                        if *x == from { *x = to } else { *y = to }
                    }
                }
                Constraint::PointOnCurve(p, c) if *c == from && nearer[*p] => *c = to,
                _ => {}
            }
        }
    }

    /// Where an extend at `w` would go: (curve, its end point, new position, curve it reaches).
    fn extend_plan(&self, w: V2, tol: f64) -> Result<(usize, usize, V2, usize), String> {
        let ci = (0..self.curves.len()).map(|c| (self.curve_distance(c, w), c)).filter(|x| x.0 <= tol).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1).ok_or("Click near the end of the line or arc to extend")?;
        let Some((a, b)) = self.ends_of(ci).filter(|_| !self.curves[ci].is_free()) else { return Err("Only lines and arcs can be extended".into()) };
        let end = if self.points[a].p.dist(w) < self.points[b].p.dist(w) { a } else { b };
        let from = self.points[end].p;
        // What the curve would run along past that end.
        let run: Seg = match self.curves[ci] {
            Curve::Line { a, b } => {
                let far = self.points[if end == a { b } else { a }].p;
                let reach = self.points.iter().map(|p| p.p.dist(from)).fold(1.0, f64::max) * 4.0 + 10.0;
                Seg::Line { a: from, b: from + (from - far).norm() * reach }
            }
            Curve::Arc { c, .. } => {
                let Some(Seg::Arc { r, start, sweep, .. }) = self.curve_segs(ci).first().copied() else { return Err("nothing there".into()) };
                let pc = self.points[c].p;
                let rest = TAU - sweep;
                let (s0, sw) = if end == b { (start + sweep, rest) } else { (start, -rest) };
                Seg::Arc { a: from, b: pc + V2::from_angle(s0 + sw) * r, c: pc, r, start: s0, sweep: sw }
            }
            _ => return Err("Only lines and arcs can be extended".into()),
        };
        let len = run.length();
        let mut best: Option<(f64, usize)> = None;
        for oj in (0..self.curves.len()).filter(|&o| o != ci) {
            for s in self.curve_segs(oj) {
                for (t, _) in seg_intersections(&run, &s) {
                    if t * len > 1e-4 && best.is_none_or(|b| t < b.0) {
                        best = Some((t, oj));
                    }
                }
            }
        }
        let (t, oj) = best.ok_or("There's nothing for it to reach that way")?;
        Ok((ci, end, run.at(t), oj))
    }

    /// The piece an extend at `w` would add.
    pub fn extend_preview(&self, w: V2, tol: f64) -> Option<Vec<V2>> {
        let (ci, end, to, _) = self.extend_plan(w, tol).ok()?;
        let from = self.points[end].p;
        match self.curves[ci] {
            Curve::Arc { c, b, .. } => {
                let pc = self.points[c].p;
                let r = pc.dist(from);
                let a0 = (from - pc).angle();
                let mut sw = (to - pc).angle() - a0;
                if end == b {
                    sw = sw.rem_euclid(TAU);
                } else {
                    sw = -(-sw).rem_euclid(TAU);
                }
                Some((0..=24).map(|i| pc + V2::from_angle(a0 + sw * i as f64 / 24.0) * r).collect())
            }
            _ => Some(vec![from, to]),
        }
    }

    /// Lengthen the line or arc nearest `w`, from its end nearest `w`, until it meets something.
    pub fn extend_at(&mut self, w: V2, tol: f64) -> Result<String, String> {
        let (ci, end, to, hit) = self.extend_plan(w, tol)?;
        let shared = self.curves.iter().enumerate().any(|(i, c)| i != ci && c.points().contains(&end));
        if shared {
            return Err("That end is already joined to something".into());
        }
        if self.points[end].fixed {
            return Err("That end is fixed in place".into());
        }
        // A size on the old length can't stay.
        let keep: Vec<bool> = self.constraints.iter().map(|k| match *k {
            Constraint::Length(c, _) => c != ci,
            Constraint::Equal(a, b) => a != ci && b != ci || !matches!(self.curves[ci], Curve::Line { .. }),
            Constraint::Midpoint(p, c) => c != ci && p != end,
            Constraint::Distance(a, b, _) | Constraint::HDistance(a, b, _) | Constraint::VDistance(a, b, _) => a != end && b != end,
            Constraint::PointOnCurve(p, _) | Constraint::PointLineDistance(p, _, _) if p == end => false,
            _ => true,
        }).collect();
        self.keep_only(&keep);
        // Meeting an end: share the point. Meeting the middle: sit on the curve.
        let meet = self.ends_of(hit).and_then(|(a, b)| [a, b].into_iter().find(|&p| self.points[p].p.near(to, 1e-4)));
        match meet {
            Some(p) => {
                match &mut self.curves[ci] {
                    Curve::Line { a, b } | Curve::Arc { a, b, .. } => {
                        if *a == end { *a = p } else { *b = p }
                    }
                    _ => {}
                }
                self.remove_point(end);
            }
            None => {
                self.points[end].p = to;
                self.constraints.push(Constraint::PointOnCurve(end, hit));
            }
        }
        self.solve(None);
        Ok("Extended".into())
    }

    /// Freshly drawn ends (and circle centres) that were put on an existing curve stay on it: in
    /// the middle of a line they stay in the middle. `points` / `curves`: how many there were
    /// before drawing.
    pub fn attach_new(&mut self, points: usize, curves: usize) {
        let mut ends: Vec<usize> = vec![];
        for c in &self.curves[curves.min(self.curves.len())..] {
            match *c {
                Curve::Line { a, b } | Curve::Arc { a, b, .. } => ends.extend([a, b]),
                Curve::Circle { c, .. } | Curve::Ellipse { c, .. } => ends.push(c),
                Curve::Spline { ref pts, .. } => ends.extend(pts),
            }
        }
        ends.retain(|&p| p >= points);
        ends.sort_unstable();
        ends.dedup();
        for p in ends {
            let q = self.points[p].p;
            let on: Vec<usize> = (0..curves).filter(|&c| !matches!(self.curves[c], Curve::Spline { .. }) && self.curve_distance(c, q) < 1e-6).collect();
            for &c in on.iter().take(2) {
                let mid = match self.curves[c] {
                    Curve::Line { a, b } => ((self.points[a].p + self.points[b].p) * 0.5).near(q, 1e-6),
                    _ => false,
                };
                self.constraints.push(if mid { Constraint::Midpoint(p, c) } else { Constraint::PointOnCurve(p, c) });
                if mid {
                    break;
                }
            }
        }
    }

    /// The chosen curves as contours (construction or not).
    pub fn contours_of(&self, curves: &[usize]) -> Vec<Contour> {
        let mut t = self.clone();
        t.construction = (0..t.curves.len()).filter(|i| !curves.contains(i)).collect();
        t.texts.clear();
        t.contours()
    }

    /// How far, and to which side, `w` is from the chosen curves: + is outside a closed loop or to
    /// the left of an open chain, the way [`Sketch::offset_curves`] counts.
    pub fn offset_to(&self, curves: &[usize], w: V2) -> Option<f64> {
        let cs = self.contours_of(curves);
        let c = cs.iter().min_by(|a, b| a.distance(w).total_cmp(&b.distance(w)))?;
        let d = c.distance(w);
        if c.closed {
            return Some(if c.contains(w) { -d } else { d });
        }
        let (i, t, _) = c.closest(w)?;
        let sg = c.seg(i);
        Some(if sg.tangent(t).cross(w - sg.at(t)) >= 0.0 { d } else { -d })
    }

    /// What offsetting would draw.
    pub fn offset_preview(&self, curves: &[usize], d: f64) -> Vec<Contour> {
        self.contours_of(curves).iter().flat_map(|c| if c.closed { crate::geom::offset_outward(c, d) } else { crate::geom::offset(c, d) }).collect()
    }

    /// Construction diagonals through the middle of a freshly drawn rectangle, so its centre can
    /// be dimensioned or lined up with something.
    pub fn add_rect_centre(&mut self, sides: &[usize]) {
        let [s0, s1, ..] = *sides else { return };
        let (Some((a, _)), Some((_, c))) = (self.ends_of(s0), self.ends_of(s1)) else { return };
        let m = self.add_point((self.points[a].p + self.points[c].p) * 0.5);
        self.curves.push(Curve::Line { a, b: c });
        let d = self.curves.len() - 1;
        self.construction.push(d);
        self.constraints.push(Constraint::Midpoint(m, d));
    }

    /// Which dimension these picks mean, measured as things stand. `at` is where the text goes:
    /// beside a slanted line it's its length, above or below it the width, to the side the height.
    pub fn dimension_for(&self, pts: &[usize], cvs: &[usize], at: V2) -> Result<Constraint, String> {
        let line = |c: usize| matches!(self.curves[c], Curve::Line { .. });
        match (pts, cvs) {
            (&[], &[c]) if line(c) => {
                let (a, b) = self.ends_of(c).unwrap_or((0, 0));
                Ok(match self.linear(a, b, at) {
                    Constraint::Distance(_, _, v) => Constraint::Length(c, v),
                    k => k,
                })
            }
            (&[], &[c]) => match self.curves[c] {
                Curve::Circle { r, .. } => Ok(Constraint::Diameter(c, r * 2.0)),
                Curve::Spline { .. } => Err("Pick two of the spline's points to measure between".into()),
                // Off the end of the long axis: the short half; beside it: the long one.
                Curve::Ellipse { c: o, m, r } => {
                    let (o_, m_) = (self.points[o].p, self.points[m].p);
                    let along = (m_ - o_).norm().dot(at - o_).abs();
                    let have = |k: &Constraint| matches!(*k, Constraint::Radius(x, _) if x == c);
                    let minor = along > o_.dist(m_) && !self.constraints.iter().any(have);
                    Ok(if minor { Constraint::Radius(c, r) } else { Constraint::Distance(o, m, o_.dist(m_)) })
                }
                _ => Ok(Constraint::Radius(c, self.radius_of(c).unwrap_or(0.0))),
            },
            (&[a, b], &[]) => Ok(self.linear(a, b, at)),
            (&[p], &[c]) if line(c) => self.off_line(p, c),
            (&[p], &[c]) if self.curves[c].is_round() => {
                let k = Constraint::PointCircle(p, c, 0.0);
                if self.centre_of(c) == Some(p) { return Ok(Constraint::Radius(c, self.radius_of(c).unwrap_or(0.0))); }
                Ok(Constraint::PointCircle(p, c, self.measure(&k).unwrap_or(0.0)))
            }
            (&[p], &[c]) => self.centres(p, self.centre_of(c).ok_or("Pick one of the spline's points instead")?, at),
            (&[], &[a, b]) => match (line(a), line(b)) {
                (true, true) => {
                    let (Some(d1), Some(d2)) = (self.dir(a), self.dir(b)) else { return Err("pick two lines".into()) };
                    if d1.norm().cross(d2.norm()).abs() < 1e-3 {
                        let (p, _) = self.ends_of(b).unwrap_or((0, 0));
                        let v = self.line_off(a, self.points[p].p);
                        if v < 1e-6 { Err("Those lines are in line with each other, so there's no distance between them".into()) } else { Ok(Constraint::LineDistance(a, b, v)) }
                    } else {
                        Ok(Constraint::Angle(a, b, self.angle_between(a, b).unwrap_or(90.0)))
                    }
                }
                (true, false) | (false, true) => {
                    let (l, c) = if line(a) { (a, b) } else { (b, a) };
                    if !self.curves[c].is_round() {
                        return self.off_line(self.centre_of(c).ok_or("Pick one of the spline's points instead")?, l);
                    }
                    Ok(Constraint::LineCircle(l, c, self.measure(&Constraint::LineCircle(l, c, 0.0)).unwrap_or(0.0)))
                }
                (false, false) if self.curves[a].is_round() && self.curves[b].is_round() => Ok(Constraint::CircleCircle(a, b, self.measure(&Constraint::CircleCircle(a, b, 0.0)).unwrap_or(0.0))),
                (false, false) => self.centres(self.centre_of(a).ok_or("Pick the spline's points instead")?, self.centre_of(b).ok_or("Pick the spline's points instead")?, at),
            },
            _ => Err("Pick a line, a circle or arc, or two things to measure between".into()),
        }
    }

    fn centres(&self, a: usize, b: usize, at: V2) -> Result<Constraint, String> {
        if a == b || self.points[a].p.near(self.points[b].p, 1e-6) { Err("Those share a centre, so there's no distance between them".into()) } else { Ok(self.linear(a, b, at)) }
    }

    fn off_line(&self, p: usize, l: usize) -> Result<Constraint, String> {
        let v = self.line_off(l, self.points[p].p);
        if self.curves[l].points().contains(&p) || v < 1e-6 { Err("That point is on the line".into()) } else { Ok(Constraint::PointLineDistance(p, l, v)) }
    }

    /// Distance from `q` to the endless line through line `l`.
    pub fn line_off(&self, l: usize, q: V2) -> f64 {
        let (Some(d), Some((a, _))) = (self.dir(l), self.ends_of(l)) else { return 0.0 };
        d.norm().cross(q - self.points[a].p).abs()
    }

    fn linear(&self, a: usize, b: usize, at: V2) -> Constraint {
        let (p, q) = (self.points[a].p, self.points[b].p);
        let d = q - p;
        let (dx, dy) = (d.x.abs(), d.y.abs());
        let len = d.len();
        // Already level or plumb: only one size makes sense.
        if dx > len * 1e-3 && dy > len * 1e-3 {
            let in_x = at.x >= p.x.min(q.x) && at.x <= p.x.max(q.x);
            let in_y = at.y >= p.y.min(q.y) && at.y <= p.y.max(q.y);
            if in_x && !in_y {
                return Constraint::HDistance(a, b, dx);
            }
            if in_y && !in_x {
                return Constraint::VDistance(a, b, dy);
            }
        }
        Constraint::Distance(a, b, len)
    }
}

/// A smooth curve through points, made of arcs (which is what the table cuts).
pub fn smooth_through(pts: &[V2], closed: bool) -> Contour {
    let mut c = Contour::polyline(pts, closed);
    let all: Vec<usize> = (0..pts.len()).collect();
    c.smooth_nodes(&all);
    c
}

/// A rectangle from one side (`a` to `b`) and a third point that sets how deep it is.
pub fn rect_from_side(a: V2, b: V2, m: V2) -> Option<Contour> {
    let d = b - a;
    if d.len() < SAME {
        return None;
    }
    let n = d.norm().perp();
    let h = n.dot(m - a);
    if h.abs() < SAME {
        return None;
    }
    Some(Contour::polyline(&[a, b, b + n * h, a + n * h], true))
}

/// The arc from `a` to `b` through `m`: (centre, radius, start angle, sweep), sweep signed.
pub fn arc_through(a: V2, b: V2, m: V2) -> Option<(V2, f64, f64, f64)> {
    let c = crate::sketch::circle_centre(a, m, b)?;
    let start = (a - c).angle();
    let ccw = (m - a).cross(b - m) > 0.0;
    let turn = ((b - c).angle() - start).rem_euclid(TAU);
    Some((c, a.dist(c), start, if ccw { turn } else { turn - TAU }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::v2;

    fn lines(pts: &[(f64, f64, f64, f64)]) -> Sketch {
        let mut s = Sketch::default();
        for l in pts {
            s.add_line(v2(l.0, l.1), v2(l.2, l.3), 1e-6);
        }
        s
    }

    #[test]
    fn extend_reaches_the_next_line_and_stays_on_it() {
        let mut s = lines(&[(0.0, 0.0, 30.0, 0.0), (50.0, -20.0, 50.0, 40.0)]);
        assert!(s.extend_preview(v2(29.0, 0.0), 2.0).is_some());
        s.extend_at(v2(29.0, 0.0), 2.0).unwrap();
        let Curve::Line { b, .. } = s.curves[0] else { panic!() };
        assert!(s.points[b].p.near(v2(50.0, 0.0), 1e-6), "{:?}", s.points[b]);
        assert!(s.constraints.contains(&Constraint::PointOnCurve(b, 1)));
        // The other way there's nothing to reach.
        assert!(s.extend_at(v2(1.0, 0.0), 2.0).is_err());
        // Onto a line's end: the point is shared.
        let mut s = lines(&[(0.0, 0.0, 30.0, 0.0), (50.0, 0.0, 50.0, 40.0)]);
        s.extend_at(v2(29.0, 0.0), 2.0).unwrap();
        assert_eq!(s.contours().len(), 1);
        // An arc runs round to the line.
        let mut s = lines(&[(-40.0, 0.0, 40.0, 0.0)]);
        s.add_arc(v2(0.0, 0.0), v2(20.0, 0.0), v2(0.0, 20.0), 1e-6);
        let q = V2::from_angle(1.5) * 20.0;
        s.extend_at(q, 2.0).unwrap();
        let Curve::Arc { b, .. } = s.curves[1] else { panic!() };
        assert!(s.points[b].p.near(v2(-20.0, 0.0), 1e-6), "{:?}", s.points[b]);
    }

    #[test]
    fn break_keeps_the_shape_and_direction() {
        let mut s = lines(&[(0.0, 0.0, 40.0, 0.0)]);
        s.constraints.push(Constraint::Horizontal(0));
        s.constraints.push(Constraint::Length(0, 40.0));
        let m = s.break_curve(0, v2(10.0, 0.5)).unwrap();
        assert!(s.points[m].p.near(v2(10.0, 0.0), 1e-9));
        assert_eq!(s.curves.len(), 2);
        assert_eq!(s.constraints, vec![Constraint::Horizontal(0), Constraint::Horizontal(1)]);
        let mut c = Sketch::default();
        c.add_circle(v2(0.0, 0.0), 10.0, 1e-6);
        c.break_curve(0, v2(10.0, 0.0)).unwrap();
        let cs = c.contours();
        assert!(cs.len() == 1 && cs[0].closed && (cs[0].area().abs() - 100.0 * std::f64::consts::PI).abs() < 1e-6, "{cs:?}");
    }

    #[test]
    fn break_keeps_angles_at_their_corner() {
        let mut s = lines(&[(0.0, 0.0, 120.0, 0.0), (120.0, 0.0, 20.0, 80.0), (20.0, 80.0, 0.0, 0.0)]);
        let v = s.angle_between(0, 1).unwrap();
        s.constraints.extend([Constraint::Horizontal(0), Constraint::Angle(0, 1, v)]);
        let was = s.clone();
        s.break_curve(0, v2(60.0, 0.0)).unwrap();
        assert!(s.solve(None).converged);
        for (p, q) in was.points.iter().zip(&s.points) {
            assert!(p.p.near(q.p, 1e-6), "{:?} {:?}", p.p, q.p);
        }
        assert!(s.constraints.contains(&Constraint::Angle(3, 1, v)), "{:?}", s.constraints);
    }

    #[test]
    fn chain_stops_at_junctions() {
        let s = lines(&[(0.0, 0.0, 10.0, 0.0), (10.0, 0.0, 10.0, 10.0), (10.0, 10.0, 0.0, 10.0), (50.0, 0.0, 60.0, 0.0)]);
        let mut c = s.chain(0);
        c.sort_unstable();
        assert_eq!(c, vec![0, 1, 2]);
    }

    #[test]
    fn picks_make_the_right_dimension() {
        let mut s = lines(&[(0.0, 0.0, 30.0, 40.0), (0.0, 100.0, 50.0, 100.0), (0.0, 120.0, 50.0, 120.0)]);
        s.add_circle(v2(100.0, 0.0), 5.0, 1e-6);
        s.add_circle(v2(100.0, 50.0), 8.0, 1e-6);
        assert_eq!(s.dimension_for(&[], &[0], v2(10.0, 25.0)).unwrap(), Constraint::Length(0, 50.0));
        assert_eq!(s.dimension_for(&[], &[0], v2(15.0, -10.0)).unwrap(), Constraint::HDistance(0, 1, 30.0));
        assert_eq!(s.dimension_for(&[], &[0], v2(60.0, 20.0)).unwrap(), Constraint::VDistance(0, 1, 40.0));
        assert_eq!(s.dimension_for(&[], &[1, 2], V2::ZERO).unwrap(), Constraint::LineDistance(1, 2, 20.0));
        assert_eq!(s.dimension_for(&[], &[3], V2::ZERO).unwrap(), Constraint::Diameter(3, 10.0));
        assert!(matches!(s.dimension_for(&[], &[3, 4], v2(100.0, 25.0)).unwrap(), Constraint::CircleCircle(_, _, v) if (v - 50.0 + s.radius_of(3).unwrap() + s.radius_of(4).unwrap()).abs() < 1e-9));
        assert!(matches!(s.dimension_for(&[], &[0, 1], V2::ZERO).unwrap(), Constraint::Angle(0, 1, _)));
        assert!(matches!(s.dimension_for(&[], &[1, 3], V2::ZERO).unwrap(), Constraint::LineCircle(1, 3, v) if (v - 95.0).abs() < 1e-9));
        assert!(s.dimension_for(&[], &[], V2::ZERO).is_err());
    }

    #[test]
    fn helper_shapes() {
        let (c, r, _, sweep) = arc_through(v2(10.0, 0.0), v2(-10.0, 0.0), v2(0.0, 10.0)).unwrap();
        assert!(c.near(V2::ZERO, 1e-9) && (r - 10.0).abs() < 1e-9 && (sweep - std::f64::consts::PI).abs() < 1e-9);
        let (_, _, _, sweep) = arc_through(v2(10.0, 0.0), v2(-10.0, 0.0), v2(0.0, -10.0)).unwrap();
        assert!((sweep + std::f64::consts::PI).abs() < 1e-9);
        let q = rect_from_side(v2(0.0, 0.0), v2(30.0, 40.0), v2(-10.0, 30.0)).unwrap();
        assert!((q.area().abs() - 50.0 * 26.0).abs() < 1e-6, "{}", q.area());
        let sp = smooth_through(&[v2(0.0, 0.0), v2(20.0, 15.0), v2(40.0, 0.0), v2(60.0, 15.0)], false);
        for i in 1..sp.verts.len() - 1 {
            assert!(sp.seg(i - 1).tangent(1.0).norm().dot(sp.seg(i).tangent(0.0).norm()) > 0.9999);
        }
    }

    #[test]
    fn drawn_ends_stick_to_what_they_were_put_on() {
        let mut s = lines(&[(0.0, 0.0, 100.0, 0.0), (0.0, 0.0, 0.0, 80.0)]);
        // From the middle of the bottom line up to a spot on nothing, then onto the left line.
        s.append_drawn(&[Contour::polyline(&[v2(50.0, 0.0), v2(40.0, 30.0)], false)], 0.1, 3.0);
        assert!(s.constraints.iter().any(|k| matches!(k, Constraint::Midpoint(_, 0))), "{:?}", s.constraints);
        s.append_drawn(&[Contour::polyline(&[v2(40.0, 30.0), v2(0.0, 20.0)], false)], 0.1, 3.0);
        assert!(s.constraints.iter().any(|k| matches!(k, Constraint::PointOnCurve(_, 1))), "{:?}", s.constraints);
        assert_eq!(s.constraints.len(), 2);
    }

    #[test]
    fn a_square_from_overlapping_constraints_holds() {
        let mut s = lines(&[(4.0, 4.0, 140.0, 60.0), (140.0, 60.0, 120.0, 130.0), (120.0, 130.0, 30.0, 110.0), (30.0, 110.0, 4.0, 4.0)]);
        for k in [Constraint::Horizontal(0), Constraint::Perpendicular(0, 1), Constraint::Parallel(0, 2), Constraint::Equal(1, 3), Constraint::Equal(0, 1), Constraint::Length(0, 254.0)] {
            s.constraints.push(k);
            assert!(s.solve(None).converged, "{k:?}");
        }
        for c in 0..4 {
            let l = s.curve_segs(c)[0].length();
            // Constraints that repeat each other stop the solver about 0.01 mm short.
            assert!((l - 254.0).abs() < 0.02, "side {c}: {l}");
        }
    }

    #[test]
    fn rounded_corners_stay_alike() {
        let rect = crate::doc::Prim::Rect { a: v2(0.0, 0.0), b: v2(300.0, 200.0), radius: 25.0 };
        let mut s = Sketch::from_contours(&rect.build(None));
        assert_eq!(s.constraints.iter().filter(|k| matches!(k, Constraint::Equal(..))).count(), 3);
        let st = s.state();
        assert!(st.converged && st.redundant.is_empty() && st.conflicting.is_empty(), "{st:?}");
        // Where it sits, its width, its height and one corner radius.
        assert_eq!(st.dof, 5);
        let l = s.curves.iter().position(|c| matches!(c, Curve::Line { .. })).unwrap();
        s.constraints.push(Constraint::Length(l, 320.0));
        assert!(s.solve(None).converged);
        let r: Vec<f64> = (0..s.curves.len()).filter_map(|c| s.radius_of(c)).collect();
        assert!(r.len() == 4 && r.iter().all(|q| (q - r[0]).abs() < 1e-5), "{r:?}");
    }

    #[test]
    fn a_long_arc_comes_in_whole() {
        let big = crate::doc::Prim::Arc { c: v2(0.0, 0.0), r: 10.0, start: 0.0, sweep: 4.0 };
        let mut s = Sketch::default();
        s.append_contours(&big.build(None), 1e-6);
        assert_eq!((s.curves.len(), s.points.len()), (1, 3), "{:?}", s.curves);
        assert!((s.contours()[0].length() - 40.0).abs() < 1e-6);
        let mut s = Sketch::default();
        s.append_contours(&crate::doc::Prim::Circle { c: v2(5.0, 5.0), r: 3.0 }.build(None), 1e-6);
        assert!(matches!(s.curves[..], [Curve::Circle { .. }]));
    }

    #[test]
    fn offset_side_follows_the_pointer() {
        let mut s = Sketch::default();
        s.append_contours(&[Contour::polyline(&[v2(0.0, 0.0), v2(100.0, 0.0), v2(100.0, 50.0), v2(0.0, 50.0)], true)], 1e-6);
        let all = [0, 1, 2, 3];
        assert!((s.offset_to(&all, v2(50.0, -7.0)).unwrap() - 7.0).abs() < 1e-9);
        assert!((s.offset_to(&all, v2(50.0, 7.0)).unwrap() + 7.0).abs() < 1e-9);
        let c = &s.offset_preview(&all, -7.0)[0];
        assert!((c.area().abs() - 86.0 * 36.0).abs() < 1e-6);
    }

    #[test]
    fn labels_follow_their_dimensions() {
        let mut s = lines(&[(0.0, 0.0, 10.0, 0.0), (0.0, 20.0, 10.0, 20.0), (0.0, 40.0, 30.0, 40.0)]);
        s.constraints = vec![Constraint::Length(0, 10.0), Constraint::Horizontal(1), Constraint::Length(2, 30.0)];
        s.labels = vec![Some(v2(1.0, 1.0)), None, Some(v2(3.0, 3.0))];
        s.info_mut(2).name = "gap".into();
        s.remove_curve(0);
        assert_eq!(s.info(1).name, "gap");
        assert_eq!(s.labels, vec![None, Some(v2(3.0, 3.0))]);
    }
}
