//! More sketch tools: patterns whose copies follow the original, chamfers, moving, copying and
//! scaling part of a sketch, reference dimensions, and text.

use crate::geom::{V2, Xform, v2};
use crate::sketch::{Constraint, Curve, DimInfo, Pattern, Sketch, SketchText};
use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;

/// More copies than this in one pattern is a typing mistake.
const MOST: usize = 500;

impl Sketch {
    // ------------------------------------------------------------------------------- dimensions

    /// What a dimension measures as the sketch stands (mm or degrees).
    pub fn measure(&self, k: &Constraint) -> Option<f64> {
        let pt = |i: usize| self.points[i].p;
        let round = |c: usize| Some((pt(self.centre_of(c)?), self.radius_of(c)?));
        Some(match *k {
            Constraint::Distance(a, b, _) => pt(a).dist(pt(b)),
            Constraint::HDistance(a, b, _) => (pt(a).x - pt(b).x).abs(),
            Constraint::VDistance(a, b, _) => (pt(a).y - pt(b).y).abs(),
            Constraint::Length(c, _) => match self.curves[c] {
                Curve::Line { a, b } => pt(a).dist(pt(b)),
                _ => self.radius_of(c)?,
            },
            Constraint::Radius(c, _) => self.radius_of(c)?,
            Constraint::Diameter(c, _) => self.radius_of(c)? * 2.0,
            Constraint::Angle(a, b, _) => self.angle_between(a, b)?,
            Constraint::PointLineDistance(p, l, _) => self.line_off(l, pt(p)),
            Constraint::LineDistance(a, b, _) => self.line_off(a, pt(self.ends_of(b)?.0)),
            Constraint::LineCircle(l, c, _) => {
                let (o, r) = round(c)?;
                (self.line_off(l, o) - r).abs()
            }
            Constraint::PointCircle(p, c, _) => {
                let (o, r) = round(c)?;
                (o.dist(pt(p)) - r).abs()
            }
            Constraint::CircleCircle(a, b, _) => {
                let ((oa, ra), (ob, rb)) = (round(a)?, round(b)?);
                let d = oa.dist(ob);
                if d <= (ra - rb).abs() { (ra - rb).abs() - d } else { (d - ra - rb).abs() }
            }
            _ => return None,
        })
    }

    pub fn info(&self, k: usize) -> DimInfo {
        self.dims.get(k).cloned().unwrap_or_default()
    }

    pub fn info_mut(&mut self, k: usize) -> &mut DimInfo {
        if self.dims.len() < self.constraints.len().max(k + 1) {
            self.dims.resize(self.constraints.len().max(k + 1), DimInfo::default());
        }
        &mut self.dims[k]
    }

    /// Shown for reference: measured, not held.
    pub fn is_driven(&self, k: usize) -> bool {
        self.dims.get(k).is_some_and(|d| d.driven)
    }

    /// Reference dimensions show what the sketch measures now.
    pub(crate) fn refresh_driven(&mut self) {
        for i in 0..self.dims.len().min(self.constraints.len()) {
            if self.dims[i].driven
                && let Some(v) = self.measure(&self.constraints[i])
            {
                self.constraints[i].set_value(v);
            }
        }
    }

    /// Whether anything but the sketch's own zero holds it in place.
    pub fn is_pinned(&self) -> bool {
        self.points.iter().enumerate().any(|(i, p)| p.fixed && Some(i) != self.origin)
    }

    /// Give the sketch a zero point at `at` if it hasn't got one.
    pub fn add_origin(&mut self, at: V2) -> usize {
        if let Some(o) = self.origin {
            return o;
        }
        let o = match self.points.iter().position(|p| p.fixed && p.p.near(at, 1e-9)) {
            Some(i) => i,
            None => self.add_point(at),
        };
        self.points[o].fixed = true;
        self.origin = Some(o);
        o
    }

    // ------------------------------------------------------------------------------- trim

    /// Trim the span `lo`..`hi` (0..1 along it) out of an ellipse or spline: what's left becomes
    /// smooth arcs.
    pub(crate) fn trim_free(&mut self, ci: usize, lo: f64, hi: f64) {
        let path = self.free_path(ci);
        let n = path.seg_count() as f64;
        let rest = if self.curves[ci].is_loop() {
            vec![path.sub_path(hi * n, if lo <= hi { (lo + 1.0) * n } else { lo * n })]
        } else {
            vec![path.sub_path(0.0, lo * n), path.sub_path(hi * n, n)]
        };
        let dashed = self.construction.contains(&ci);
        self.remove_curve(ci);
        let (points, before) = (self.points.len(), self.curves.len());
        self.append_contours(&rest.into_iter().filter(|c| c.verts.len() >= 2 && c.length() > 1e-6).collect::<Vec<_>>(), 1e-6);
        self.attach_new(points, before);
        if dashed {
            self.construction.extend(before..self.curves.len());
        }
    }

    /// A circle touching two or three picked lines, arcs or circles, near where they were clicked.
    pub fn tangent_circle(&mut self, curves: &[usize], at: &[V2]) -> Result<usize, String> {
        if curves.len() < 2 || curves.iter().any(|&c| c >= self.curves.len() || self.curves[c].is_free()) {
            return Err("pick lines, arcs or circles for it to touch".into());
        }
        let was = self.clone();
        // Start in the middle of the clicks: with two lines, off to the side they open to.
        let mid = at.iter().fold(V2::ZERO, |m, p| m + *p) * (1.0 / at.len().max(1) as f64);
        let r = curves.iter().map(|&c| self.curve_distance(c, mid)).sum::<f64>() / curves.len() as f64;
        let r = if r > 1e-6 { r } else { at.iter().map(|p| p.dist(mid)).fold(1.0, f64::max) / 2.0 };
        let new = self.add_circle(mid, r, 0.0);
        self.constraints.extend(curves.iter().map(|&c| Constraint::Tangent(c, new)));
        // Everything that was there stays put while it finds its place.
        let held: Vec<bool> = self.points.iter().map(|p| p.fixed).collect();
        let c = self.centre_of(new).unwrap_or(0);
        for (i, p) in self.points.iter_mut().enumerate() {
            p.fixed = i != c;
        }
        let ok = self.solve(None).converged && self.radius_of(new).is_some_and(|r| r > 1e-6);
        for (p, f) in self.points.iter_mut().zip(held) {
            p.fixed = f;
        }
        if !ok {
            *self = was;
            return Err("No circle touches all of those. Try other lines or circles".into());
        }
        Ok(new)
    }

    /// The first size of a drawing: what it measures, and all that's joined to it, is scaled so the
    /// shape stays as drawn.
    pub fn scale_drawn(&mut self, k: &Constraint, by: f64) {
        let mut on: Vec<usize> = k.points().into_iter().chain(k.curves().iter().flat_map(|&c| self.curves[c].points())).collect();
        let mut curves: Vec<usize> = k.curves();
        loop {
            let more: Vec<usize> = (0..self.curves.len()).filter(|c| !curves.contains(c) && self.curves[*c].points().iter().any(|p| on.contains(p) && Some(*p) != self.origin)).collect();
            if more.is_empty() {
                break;
            }
            on.extend(more.iter().flat_map(|&c| self.curves[c].points()));
            curves.extend(more);
        }
        curves.sort_unstable();
        curves.dedup();
        let bb = self.contours_of(&curves).iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
        let about = match self.origin {
            Some(o) if on.contains(&o) => self.points[o].p,
            _ if bb.is_empty() => return,
            _ => bb.min,
        };
        let xf = Xform::about(about, Xform::scale(by, by));
        on.sort_unstable();
        on.dedup();
        for p in on {
            if !self.points[p].fixed {
                self.points[p].p = xf.apply(self.points[p].p);
            }
        }
        for &c in &curves {
            if let Curve::Circle { r, .. } | Curve::Ellipse { r, .. } = &mut self.curves[c] {
                *r *= by;
            }
        }
        for i in 0..self.constraints.len() {
            let mut n = self.constraints[i];
            if n == *k
                && let Some(v) = n.value()
            {
                n.set_value(v * by);
                self.constraints[i] = n;
            }
        }
        self.solve(None);
    }

    // ------------------------------------------------------------------------------- chamfer

    /// Cut off the corner at point `pi` where two lines meet, `d1` back along one and `d2` along
    /// the other. The corner stays as a reference point, and the two sizes hold. Returns the line.
    pub fn chamfer_point(&mut self, pi: usize, d1: f64, d2: f64) -> Result<usize, String> {
        if d1 <= 0.0 || d2 <= 0.0 {
            return Err("the size must be more than zero".into());
        }
        let lines: Vec<usize> = (0..self.curves.len()).filter(|i| !self.construction.contains(i) && self.curves[*i].points().contains(&pi)).collect();
        let [l1, l2] = lines[..] else { return Err("pick a corner where exactly two lines meet".into()) };
        let far = |c: usize| match self.curves[c] {
            Curve::Line { a, b } if a == pi => Some(b),
            Curve::Line { a, .. } => Some(a),
            _ => None,
        };
        let (Some(f1), Some(f2)) = (far(l1), far(l2)) else { return Err("pick a corner where exactly two lines meet".into()) };
        let (p, q1, q2) = (self.points[pi].p, self.points[f1].p, self.points[f2].p);
        if p.dist(q1) <= d1 + 1e-6 || p.dist(q2) <= d2 + 1e-6 {
            return Err("too big for these lines".into());
        }
        if (q1 - p).norm().cross((q2 - p).norm()).abs() < 1e-3 {
            return Err("the lines are straight through: there's no corner".into());
        }
        // Sizes on the sides mean the sharp corner: they move to a point-to-point size.
        for k in &mut self.constraints {
            *k = match *k {
                Constraint::Length(c, v) if c == l1 => Constraint::Distance(pi, f1, v),
                Constraint::Length(c, v) if c == l2 => Constraint::Distance(pi, f2, v),
                k => k,
            };
        }
        let keep: Vec<bool> = self.constraints.iter().map(|k| !matches!(*k, Constraint::Equal(a, b) if [a, b].iter().any(|c| *c == l1 || *c == l2)) && !matches!(*k, Constraint::Midpoint(_, c) if c == l1 || c == l2)).collect();
        self.keep_only(&keep);
        let (i1, i2) = (self.add_point(p + (q1 - p).norm() * d1), self.add_point(p + (q2 - p).norm() * d2));
        for (l, n) in [(l1, i1), (l2, i2)] {
            if let Curve::Line { a, b } = &mut self.curves[l] {
                if *a == pi { *a = n } else { *b = n }
            }
            self.constraints.push(Constraint::PointOnCurve(pi, l));
        }
        self.constraints.extend([Constraint::Distance(pi, i1, d1), Constraint::Distance(pi, i2, d2)]);
        self.curves.push(Curve::Line { a: i1, b: i2 });
        let new = self.curves.len() - 1;
        self.solve(None);
        Ok(new)
    }

    // ------------------------------------------------------------------------------- move, copy, scale

    /// Curves and loose points as the set of points they stand on.
    fn points_of(&self, curves: &[usize], pts: &[usize]) -> Vec<usize> {
        let mut out: Vec<usize> = curves.iter().flat_map(|&c| self.curves[c].points()).chain(pts.iter().copied()).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The same constraint after its things were moved by `xf`. None: it no longer holds.
    fn moved(k: Constraint, xf: &Xform) -> Option<Constraint> {
        let d = xf.apply(v2(1.0, 0.0)) - xf.apply(V2::ZERO);
        let turns = d.y.atan2(d.x) / FRAC_PI_2;
        let quarter = (turns - turns.round()).abs() < 1e-6;
        let odd = (turns.round() as i64).rem_euclid(2) == 1;
        let mut k = match k {
            Constraint::Horizontal(_) | Constraint::Vertical(_) | Constraint::HDistance(..) | Constraint::VDistance(..) if !quarter => return None,
            Constraint::Horizontal(c) if odd => Constraint::Vertical(c),
            Constraint::Vertical(c) if odd => Constraint::Horizontal(c),
            Constraint::HDistance(a, b, v) if odd => Constraint::VDistance(a, b, v),
            Constraint::VDistance(a, b, v) if odd => Constraint::HDistance(a, b, v),
            k => k,
        };
        if let Some(v) = k.value()
            && !k.is_angle()
        {
            k.set_value(v * xf.uniform_scale());
        }
        Some(k)
    }

    /// A corner drawn on the sketch's zero is that very point, and zero never moves. What's about
    /// to move gets its own point there, along with the lines that end on it, so the shape goes
    /// as it is instead of being pulled out of shape by the corner left behind.
    fn leave_zero(&mut self, curves: &[usize], on: &mut Vec<usize>) {
        let Some(o) = self.origin else { return };
        if !curves.iter().any(|&c| self.curves[c].points().contains(&o)) {
            return;
        }
        let at = self.points[o].p;
        let own = self.add_point(at);
        for c in 0..self.curves.len() {
            // Something else centred on zero stays there.
            if curves.contains(&c) || self.centre_of(c) != Some(o) {
                self.curves[c].map_points(&|p| if *p == o { *p = own });
            }
        }
        on.push(own);
        // Sizes and ties between that corner and the rest of what moves are the shape's own.
        let curve_moves: Vec<bool> = (0..self.curves.len()).map(|c| curves.contains(&c) || self.curves[c].points().iter().all(|p| on.contains(p))).collect();
        for k in &mut self.constraints {
            let ps = k.points();
            if ps.len() + k.curves().len() > 1 && ps.contains(&o) && ps.iter().all(|p| *p == o || on.contains(p)) && k.curves().iter().all(|&c| curve_moves[c]) {
                k.remap(&|p| if *p == o { *p = own }, &|_| {});
            }
        }
    }

    /// Move, turn or scale part of the sketch, or a copy of it. What ties a moved part to what
    /// stays is let go where it no longer fits. Returns the curves that moved.
    pub fn move_picked(&mut self, curves: &[usize], pts: &[usize], xf: &Xform, copy: bool) -> Result<Vec<usize>, String> {
        let curves: Vec<usize> = curves.iter().copied().filter(|&c| c < self.curves.len()).collect();
        let mut on: Vec<usize> = self.points_of(&curves, pts).into_iter().filter(|p| Some(*p) != self.origin || copy).collect();
        if on.is_empty() && curves.is_empty() {
            return Err("pick what to move first".into());
        }
        let s = xf.uniform_scale();
        if copy {
            let map: BTreeMap<usize, usize> = on.iter().map(|&p| (p, self.add_point(xf.apply(self.points[p].p)))).collect();
            let first = self.curves.len();
            for &c in &curves {
                let mut n = self.curves[c].clone();
                n.map_points(&|p| *p = map[p]);
                if let Curve::Circle { r, .. } | Curve::Ellipse { r, .. } = &mut n {
                    *r *= s;
                }
                self.curves.push(n);
                let id = self.curves.len() - 1;
                self.keep_construction(c, &[id]);
            }
            let cmap: BTreeMap<usize, usize> = curves.iter().enumerate().map(|(i, &c)| (c, first + i)).collect();
            let more: Vec<Constraint> = self
                .constraints
                .iter()
                .enumerate()
                .filter(|(i, k)| k.pattern().is_none() && !self.is_driven(*i) && k.points().iter().all(|p| map.contains_key(p)) && k.curves().iter().all(|c| cmap.contains_key(c)))
                .filter_map(|(_, k)| {
                    let mut k = Self::moved(*k, xf)?;
                    k.remap(&|p| *p = map[p], &|c| *c = cmap[c]);
                    Some(k)
                })
                .collect();
            self.constraints.extend(more);
            self.solve(None);
            return Ok((first..self.curves.len()).collect());
        }
        if on.iter().any(|&p| self.points[p].fixed) {
            return Err("part of that is fixed in place: free it first (Fix/Unfix)".into());
        }
        // Zero staying where it is (scaled about it, say) goes along with anything.
        let zero = self.origin.filter(|&o| xf.apply(self.points[o].p).near(self.points[o].p, 1e-6));
        if zero.is_none() {
            self.leave_zero(&curves, &mut on);
        }
        for &p in &on {
            self.points[p].p = xf.apply(self.points[p].p);
        }
        for &c in &curves {
            if let Curve::Circle { r, .. } | Curve::Ellipse { r, .. } = &mut self.curves[c] {
                *r *= s;
            }
        }
        let was = self.clone();
        // Wholly inside what moved: it goes along. Partly: it stays while it still holds.
        let within = |k: &Constraint| -> (bool, bool) {
            let goes = |p: &usize| on.contains(p) || zero == Some(*p);
            // A circle's size isn't in its points: another one on the same centre keeps its own.
            let round = |c: usize| !matches!(was.curves[c], Curve::Circle { .. } | Curve::Ellipse { .. }) || curves.contains(&c);
            let ps: Vec<bool> = k.points().iter().map(goes).chain(k.curves().iter().flat_map(|&c| was.curves[c].points().iter().map(goes).chain([round(c)]).collect::<Vec<_>>())).collect();
            (ps.iter().all(|x| *x), ps.iter().any(|x| *x))
        };
        let holds = crate::sketch_engine::holds(&was);
        let mut kept: Vec<(Constraint, usize)> = vec![];
        for (i, k) in was.constraints.iter().enumerate() {
            match within(k) {
                (true, _) => kept.extend(Self::moved(*k, xf).map(|k| (k, i))),
                (false, true) if !holds[i] && !was.is_driven(i) => {}
                _ => kept.push((*k, i)),
            }
        }
        self.constraints = kept.iter().map(|k| k.0).collect();
        self.labels = kept.iter().map(|k| was.labels.get(k.1).copied().flatten()).collect();
        self.dims = kept.iter().map(|k| was.info(k.1)).collect();
        if s != 1.0 {
            for (i, (k, _)) in kept.iter().enumerate() {
                if within(k).0 && k.value().is_some() && !k.is_angle() {
                    self.dims[i].expr.clear();
                }
            }
        }
        self.prune_patterns();
        self.solve(None);
        Ok(curves)
    }

    // ------------------------------------------------------------------------------- patterns

    /// Where each copy goes, as (degrees turned, moved over).
    fn copies(p: &Pattern) -> Vec<(f64, V2)> {
        let [n, m] = p.n.map(|n| n.max(1));
        if p.turn {
            let full = (p.total.abs() - 360.0).abs() < 1e-9;
            let each = p.total / if full { n } else { n.saturating_sub(1).max(1) } as f64;
            return (1..n).map(|k| (each * k as f64, V2::ZERO)).collect();
        }
        (0..n * m).skip(1).map(|k| (0.0, p.step[0] * (k % n) as f64 + p.step[1] * (k / n) as f64)).collect()
    }

    /// Where the copies would be drawn: for a preview.
    pub fn pattern_preview(&self, curves: &[usize], centre: Option<V2>, p: &Pattern) -> Vec<crate::geom::Contour> {
        let base = self.contours_of(curves);
        Self::copies(p)
            .into_iter()
            .take(MOST)
            .flat_map(|(deg, d)| {
                let xf = Xform::about(centre.unwrap_or(V2::ZERO), Xform::rotate(deg.to_radians())).then(&Xform::translate(d));
                base.iter().map(move |c| c.transformed(&xf)).collect::<Vec<_>>()
            })
            .collect()
    }

    /// Copies of curves round a point (`centre`) or in rows. They follow the original from then
    /// on. `p.id` 0 = a new pattern. Returns the copies.
    pub fn add_pattern(&mut self, curves: &[usize], centre: Option<usize>, mut p: Pattern) -> Result<Vec<usize>, String> {
        let curves: Vec<usize> = curves.iter().copied().filter(|&c| c < self.curves.len()).collect();
        if curves.is_empty() {
            return Err("pick what to copy first".into());
        }
        if p.turn && centre.is_none() {
            return Err("pick the point to go round".into());
        }
        let copies = Self::copies(&p);
        if copies.is_empty() {
            return Err("it takes at least 2 to make a pattern".into());
        }
        if copies.len() * curves.len() > MOST {
            return Err(format!("that's {} copies: too many for one sketch", copies.len() * curves.len()));
        }
        if !p.turn && copies.iter().any(|c| c.1.len() < 1e-6) {
            return Err("the spacing must be more than zero".into());
        }
        if p.id == 0 {
            p.id = self.patterns.iter().map(|q| q.id).max().unwrap_or(0) + 1;
        }
        let seeds = self.points_of(&curves, &[]);
        let first = self.curves.len();
        let pivot = centre.map_or(V2::ZERO, |c| self.points[c].p);
        for (deg, d) in copies {
            let xf = Xform::about(pivot, Xform::rotate(deg.to_radians())).then(&Xform::translate(d));
            let mut map: BTreeMap<usize, usize> = BTreeMap::new();
            for &s in &seeds {
                let q = if p.turn && Some(s) == centre { s } else { self.add_point(xf.apply(self.points[s].p)) };
                map.insert(s, q);
                if q != s {
                    self.constraints.push(match centre {
                        Some(c) if p.turn => Constraint::PatternTurn(s, q, c, deg, p.id),
                        _ => Constraint::PatternMove(s, q, d, p.id),
                    });
                }
            }
            for &c in &curves {
                let mut n = self.curves[c].clone();
                n.map_points(&|q| *q = map[q]);
                let sized = matches!(n, Curve::Circle { .. } | Curve::Ellipse { .. });
                self.curves.push(n);
                let id = self.curves.len() - 1;
                if sized {
                    self.constraints.push(Constraint::PatternSize(c, id, p.id));
                }
                self.keep_construction(c, &[id]);
            }
        }
        self.patterns.retain(|q| q.id != p.id);
        self.patterns.push(p);
        self.solve(None);
        Ok((first..self.curves.len()).collect())
    }

    /// The points a pattern was made from, its copies' points, and its centre.
    fn pattern_points(&self, id: u32) -> (Vec<usize>, Vec<usize>, Option<usize>) {
        let (mut from, mut to, mut centre) = (vec![], vec![], None);
        for k in &self.constraints {
            match *k {
                Constraint::PatternTurn(s, q, c, _, i) if i == id => {
                    from.push(s);
                    to.push(q);
                    centre = Some(c);
                }
                Constraint::PatternMove(s, q, _, i) if i == id => {
                    from.push(s);
                    to.push(q);
                }
                _ => {}
            }
        }
        from.sort_unstable();
        from.dedup();
        to.sort_unstable();
        to.dedup();
        (from, to, centre)
    }

    /// The pattern a curve is a copy in, or was the original of.
    pub fn pattern_at(&self, ci: usize) -> Option<Pattern> {
        let mine = self.curves.get(ci)?.points();
        self.patterns.iter().copied().find(|p| {
            let (from, to, _) = self.pattern_points(p.id);
            mine.iter().any(|q| from.contains(q) || to.contains(q))
        })
    }

    /// Change how many, how far apart or how far round: the copies are made again.
    pub fn change_pattern(&mut self, p: Pattern) -> Result<Vec<usize>, String> {
        let (mut from, to, mut centre) = self.pattern_points(p.id);
        if from.is_empty() {
            return Err("that pattern isn't there any more".into());
        }
        for &q in to.iter().rev() {
            self.remove_point(q);
            let shift = |i: &mut usize| {
                if *i > q {
                    *i -= 1;
                }
            };
            from.iter_mut().for_each(shift);
            centre.iter_mut().for_each(shift);
        }
        let seeds: Vec<usize> = (0..self.curves.len()).filter(|&c| self.curves[c].points().iter().all(|q| from.contains(q) || Some(*q) == centre) && self.curves[c].points().iter().any(|q| from.contains(q))).collect();
        self.add_pattern(&seeds, centre, p)
    }

    /// Forget patterns that have no copies left.
    pub(crate) fn prune_patterns(&mut self) {
        if !self.patterns.is_empty() {
            let left: Vec<u32> = self.constraints.iter().filter_map(|k| k.pattern()).collect();
            self.patterns.retain(|p| left.contains(&p.id));
        }
    }

    // ------------------------------------------------------------------------------- text

    /// Put text in the sketch, standing on a point at its lower left. `shape` is how it looks with
    /// that point at 0, 0.
    pub fn add_text(&mut self, at: V2, spec: crate::text::TextSpec, shape: Vec<crate::geom::Contour>, tol: f64) -> usize {
        let p = self.point_at(at, tol);
        self.texts.push(SketchText { p, spec, shape });
        self.texts.len() - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Contour;

    fn plate() -> Sketch {
        let mut s = Sketch::from_contours(&[Contour::rect(v2(0.0, 0.0), v2(100.0, 60.0))]);
        s.add_origin(V2::ZERO);
        s
    }
    fn turn(n: usize, total: f64) -> Pattern {
        Pattern { id: 0, turn: true, n: [n, 1], step: [V2::ZERO; 2], total }
    }

    #[test]
    fn a_bolt_circle_follows_its_first_hole() {
        let mut s = Sketch::default();
        let o = s.add_origin(V2::ZERO);
        let hole = s.add_circle(v2(40.0, 0.0), 5.0, 1e-6);
        let made = s.add_pattern(&[hole], Some(o), turn(6, 360.0)).unwrap();
        assert_eq!(made.len(), 5);
        assert_eq!(s.contours().len(), 6);
        // Bigger hole, further out: all of them.
        s.constraints.push(Constraint::Diameter(hole, 12.0));
        let c = s.centre_of(hole).unwrap();
        s.constraints.push(Constraint::Distance(o, c, 50.0));
        assert!(s.solve(None).converged);
        for ci in 0..s.curves.len() {
            assert!((s.radius_of(ci).unwrap() - 6.0).abs() < 1e-6);
            assert!((s.points[s.centre_of(ci).unwrap()].p.len() - 50.0).abs() < 1e-6);
        }
        // Eight instead of six, and the sizes stay on the first.
        let p = Pattern { n: [8, 1], ..s.patterns[0] };
        s.change_pattern(p).unwrap();
        assert_eq!((s.curves.len(), s.patterns.len()), (8, 1));
        assert!(s.solve(None).converged);
        assert!(s.curves.iter().all(|c| matches!(c, Curve::Circle { r, .. } if (r - 6.0).abs() < 1e-6)));
        // Taking the first hole out frees the rest and forgets the pattern.
        s.remove_curve(0);
        let lone = s.centre_of(0).unwrap();
        assert!(s.indices_ok() && lone < s.points.len());
    }

    #[test]
    fn rows_of_holes_and_part_turns() {
        let mut s = plate();
        let hole = s.add_circle(v2(10.0, 10.0), 3.0, 1e-6);
        let p = Pattern { id: 0, turn: false, n: [4, 3], step: [v2(20.0, 0.0), v2(0.0, 15.0)], total: 0.0 };
        assert_eq!(s.pattern_preview(&[hole], None, &p).len(), 11);
        s.add_pattern(&[hole], None, p).unwrap();
        assert_eq!(s.contours().len(), 13);
        let far = s.curves.iter().filter_map(|c| if let Curve::Circle { c, .. } = c { Some(s.points[*c].p) } else { None }).fold(V2::ZERO, |m, p| m.max(p));
        assert!(far.near(v2(70.0, 40.0), 1e-6), "{far:?}");
        // Spread over 90 degrees the last one sits at the end of it.
        let mut t = Sketch::default();
        let o = t.add_origin(V2::ZERO);
        let h = t.add_circle(v2(10.0, 0.0), 1.0, 1e-6);
        t.add_pattern(&[h], Some(o), turn(4, 90.0)).unwrap();
        assert!(t.points[t.centre_of(3).unwrap()].p.near(v2(0.0, 10.0), 1e-6));
        assert!(t.add_pattern(&[h], Some(o), turn(1, 360.0)).is_err());
        assert!(t.add_pattern(&[h], Some(o), turn(9999, 360.0)).is_err());
    }

    #[test]
    fn chamfer_keeps_the_sharp_corner_sizes() {
        let mut s = plate();
        s.constraints.push(Constraint::Length(0, 100.0));
        let corner = s.points.iter().position(|p| p.p.near(v2(100.0, 0.0), 1e-9)).unwrap();
        s.chamfer_point(corner, 10.0, 10.0).unwrap();
        assert!(s.solve(None).converged);
        let c = s.contours();
        assert_eq!((c.len(), c[0].closed, c[0].verts.len()), (1, true, 5));
        assert!((c[0].area().abs() - (6000.0 - 50.0)).abs() < 1e-3);
        assert!(c[0].bbox().w() - 100.0 < 1e-6);
        assert!(s.chamfer_point(0, 500.0, 5.0).is_err());
    }

    #[test]
    fn moving_copying_and_scaling_part_of_a_sketch() {
        let mut s = plate();
        let hole = s.add_circle(v2(20.0, 20.0), 5.0, 1e-6);
        let c = s.centre_of(hole).unwrap();
        s.constraints.extend([Constraint::Diameter(hole, 10.0), Constraint::HDistance(s.origin.unwrap(), c, 20.0)]);
        // Up keeps the size from the left; the hole's own size goes along.
        s.move_picked(&[hole], &[], &Xform::translate(v2(0.0, 10.0)), false).unwrap();
        assert!(s.points[c].p.near(v2(20.0, 30.0), 1e-6));
        assert!(s.constraints.iter().any(|k| matches!(k, Constraint::HDistance(..))));
        // Sideways lets go of it.
        s.move_picked(&[hole], &[], &Xform::translate(v2(15.0, 0.0)), false).unwrap();
        assert!(s.points[c].p.near(v2(35.0, 30.0), 1e-6));
        assert!(!s.constraints.iter().any(|k| matches!(k, Constraint::HDistance(..))));
        // A copy is on its own, with its own size.
        let new = s.move_picked(&[hole], &[], &Xform::translate(v2(30.0, 0.0)), true).unwrap();
        assert_eq!(new.len(), 1);
        assert_eq!(s.constraints.iter().filter(|k| matches!(k, Constraint::Diameter(..))).count(), 2);
        s.move_picked(&new, &[], &Xform::about(s.points[s.centre_of(new[0]).unwrap()].p, Xform::scale(2.0, 2.0)), false).unwrap();
        assert!((s.radius_of(new[0]).unwrap() - 10.0).abs() < 1e-6 && (s.radius_of(hole).unwrap() - 5.0).abs() < 1e-6);
        assert!(s.solve(None).converged);
    }

    #[test]
    fn a_shape_drawn_from_zero_moves_and_scales_whole() {
        let drawn = || {
            let mut s = Sketch::default();
            s.add_origin(V2::ZERO);
            let q = [v2(0.0, 0.0), v2(100.0, 0.0), v2(100.0, 60.0), v2(0.0, 60.0)];
            for i in 0..4 {
                let l = s.add_line(q[i], q[(i + 1) % 4], 1e-6);
                s.constraints.push(if i % 2 == 0 { Constraint::Horizontal(l) } else { Constraint::Vertical(l) });
            }
            let hole = s.add_circle(v2(20.0, 20.0), 5.0, 1e-6);
            let (o, c) = (s.origin.unwrap(), s.centre_of(hole).unwrap());
            assert!(s.curves.iter().any(|k| k.points().contains(&o)), "the corner is the zero point");
            s.constraints.extend([Constraint::Length(0, 100.0), Constraint::Length(1, 60.0), Constraint::Diameter(hole, 10.0), Constraint::HDistance(o, c, 20.0), Constraint::VDistance(o, c, 20.0)]);
            assert!(s.solve(None).converged);
            assert_eq!(s.dof(), 0);
            s
        };
        // The outline, then the hole.
        let boxes = |s: &Sketch| {
            let mut b: Vec<_> = s.contours().iter().map(|c| c.bbox()).collect();
            b.sort_by(|x, y| y.w().total_cmp(&x.w()));
            b.iter().map(|b| [b.min.x, b.min.y, b.max.x, b.max.y].map(|v| (v * 1e4).round() / 1e4)).collect::<Vec<_>>()
        };
        let all: Vec<usize> = (0..5).collect();
        let sizes = |s: &Sketch| s.constraints.iter().filter(|k| k.value().is_some()).count();
        // Moved: the same shape two over, free of zero but still held together.
        let mut s = drawn();
        s.move_picked(&all, &[], &Xform::translate(v2(50.0, 0.0)), false).unwrap();
        assert_eq!(boxes(&s), [[50.0, 0.0, 150.0, 60.0], [65.0, 15.0, 75.0, 25.0]]);
        assert_eq!((s.dof(), sizes(&s)), (2, 5));
        assert_eq!(s.points[s.origin.unwrap()].p, V2::ZERO);
        // Half the size about its middle, and about zero, where it stays put.
        let mut s = drawn();
        s.move_picked(&all, &[], &Xform::about(v2(50.0, 30.0), Xform::scale(0.5, 0.5)), false).unwrap();
        assert_eq!(boxes(&s), [[25.0, 15.0, 75.0, 45.0], [32.5, 22.5, 37.5, 27.5]]);
        assert_eq!((s.dof(), sizes(&s)), (2, 5));
        let mut s = drawn();
        s.move_picked(&all, &[], &Xform::scale(0.5, 0.5), false).unwrap();
        assert_eq!(boxes(&s), [[0.0, 0.0, 50.0, 30.0], [7.5, 7.5, 12.5, 12.5]]);
        assert_eq!((s.dof(), sizes(&s)), (0, 5));
        // One side of it: its neighbours stretch, nothing comes apart.
        let mut s = drawn();
        let left = (0..4).find(|&c| s.curves[c].points().iter().all(|&p| s.points[p].p.x.abs() < 1e-6)).unwrap();
        s.move_picked(&[left], &[], &Xform::translate(v2(-10.0, 0.0)), false).unwrap();
        assert_eq!(boxes(&s), [[-10.0, 0.0, 100.0, 60.0], [15.0, 15.0, 25.0, 25.0]]);
    }

    #[test]
    fn a_circle_on_zero_moves_and_scales() {
        let two = || {
            let mut s = Sketch::default();
            s.add_origin(V2::ZERO);
            let (a, b) = (s.add_circle(V2::ZERO, 10.0, 1e-6), s.add_circle(V2::ZERO, 20.0, 1e-6));
            s.constraints.extend([Constraint::Diameter(a, 20.0), Constraint::Diameter(b, 40.0)]);
            assert!(s.solve(None).converged);
            (s, a, b)
        };
        // Bigger: only the one that was picked.
        let (mut s, a, b) = two();
        s.move_picked(&[a], &[], &Xform::scale(1.5, 1.5), false).unwrap();
        assert!((s.radius_of(a).unwrap() - 15.0).abs() < 1e-6 && (s.radius_of(b).unwrap() - 20.0).abs() < 1e-6);
        assert!(s.solve(None).converged);
        // Moved off zero: the other stays.
        let (mut s, a, b) = two();
        s.move_picked(&[a], &[], &Xform::translate(v2(5.0, 0.0)), false).unwrap();
        let at = |c: usize| s.points[s.centre_of(c).unwrap()].p;
        assert!(at(a).near(v2(5.0, 0.0), 1e-6) && at(b).near(V2::ZERO, 1e-6));
    }

    #[test]
    fn ellipses_and_splines_solve_and_cut() {
        let mut s = Sketch::default();
        let (c, m) = (s.add_point(v2(0.0, 0.0)), s.add_point(v2(30.0, 0.0)));
        s.curves.push(Curve::Ellipse { c, m, r: 10.0 });
        s.constraints.extend([Constraint::Distance(c, m, 40.0), Constraint::Radius(0, 15.0)]);
        assert!(s.solve(None).converged);
        let e = s.contours();
        assert_eq!((e.len(), e[0].closed), (1, true));
        assert!((e[0].area().abs() - std::f64::consts::PI * 40.0 * 15.0).abs() < 2.0, "{}", e[0].area());
        assert!(e[0].seg_count() < 80, "{}", e[0].seg_count());
        // Smooth all the way round, also between a wide flat one's arcs.
        let n = e[0].seg_count();
        assert!((0..n).all(|i| e[0].seg(i).tangent(1.0).norm().cross(e[0].seg((i + 1) % n).tangent(0.0).norm()).abs() < 1e-6));
        // A spline joined to a line comes out as one path, through its points.
        let mut t = Sketch::default();
        let pts: Vec<usize> = [(0.0, 0.0), (20.0, 15.0), (40.0, 0.0), (60.0, 10.0)].iter().map(|q| t.add_point(v2(q.0, q.1))).collect();
        t.curves.push(Curve::Spline { pts: pts.clone(), closed: false });
        let l = t.add_line(v2(60.0, 10.0), v2(80.0, 10.0), 1e-6);
        let out = t.contours();
        assert_eq!((out.len(), out[0].closed), (1, false));
        for &p in &pts {
            assert!(out[0].distance(t.points[p].p) < 1e-6, "{p}: {} {:?}", out[0].distance(t.points[p].p), out[0].verts);
        }
        // Tangent to the line holds, and moving a point bends it.
        t.constraints.extend([Constraint::Horizontal(l), Constraint::Tangent(0, l)]);
        assert!(t.solve(None).converged);
        let f = t.free_path(0);
        assert!(f.seg(f.seg_count() - 1).tangent(1.0).norm().cross(v2(1.0, 0.0)).abs() < 1e-3);
        t.solve(Some((pts[1], v2(20.0, 30.0))));
        assert!(t.points[pts[1]].p.y > 25.0);
        // Closed, it goes smoothly round.
        let mut r = Sketch::default();
        let ring: Vec<usize> = [(0.0, 0.0), (30.0, -5.0), (40.0, 20.0), (5.0, 30.0)].iter().map(|q| r.add_point(v2(q.0, q.1))).collect();
        r.curves.push(Curve::Spline { pts: ring, closed: true });
        let o = &r.contours()[0];
        let n = o.seg_count();
        assert!(o.closed && (0..n).all(|i| o.seg(i).tangent(1.0).norm().cross(o.seg((i + 1) % n).tangent(0.0).norm()).abs() < 1e-3));
        // One point fewer is still a spline; trimming leaves smooth arcs.
        t.remove_point(pts[1]);
        assert!(matches!(&t.curves[0], Curve::Spline { pts, .. } if pts.len() == 3));
        t.add_line(v2(20.0, -50.0), v2(20.0, 50.0), 1e-6);
        let was = t.curves.len();
        t.trim_at(t.points[0].p.lerp(v2(3.0, 0.0), 0.01), 5.0).unwrap();
        assert!(t.curves.len() > was && t.curves.iter().all(|c| !c.is_free()));
        assert!(t.indices_ok());
    }

    #[test]
    fn sizes_to_the_edge_of_a_circle() {
        let mut s = Sketch::default();
        let l = s.add_line(v2(0.0, 0.0), v2(100.0, 0.0), 1e-6);
        let a = s.add_circle(v2(20.0, 30.0), 10.0, 1e-6);
        let b = s.add_circle(v2(70.0, 30.0), 10.0, 1e-6);
        assert!(matches!(s.dimension_for(&[], &[l, a], V2::ZERO), Ok(Constraint::LineCircle(_, _, v)) if (v - 20.0).abs() < 1e-9));
        assert!(matches!(s.dimension_for(&[], &[a, b], V2::ZERO), Ok(Constraint::CircleCircle(_, _, v)) if (v - 30.0).abs() < 1e-9));
        for p in 0..2 {
            s.points[p].fixed = true;
        }
        s.constraints = vec![Constraint::LineCircle(l, a, 5.0), Constraint::Diameter(a, 20.0), Constraint::CircleCircle(a, b, 12.0), Constraint::Diameter(b, 20.0)];
        assert!(s.solve(None).converged);
        assert!((s.points[s.centre_of(a).unwrap()].p.y - 15.0).abs() < 1e-6);
        assert!((s.measure(&s.constraints[2]).unwrap() - 12.0).abs() < 1e-6);
    }

    #[test]
    fn the_first_size_scales_the_drawing_and_circles_touch() {
        let mut s = Sketch::from_contours(&[Contour::rect(v2(10.0, 10.0), v2(60.0, 40.0)), Contour::circle(v2(200.0, 0.0), 7.0)]);
        s.add_origin(V2::ZERO);
        let k = Constraint::Length(0, 50.0);
        s.constraints.push(k);
        s.scale_drawn(&k, 2.0);
        let bb = s.contours_of(&[0, 1, 2, 3]).iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
        assert!(bb.min.near(v2(10.0, 10.0), 1e-6) && (bb.w() - 100.0).abs() < 1e-6 && (bb.h() - 60.0).abs() < 1e-6, "{bb:?}");
        // What isn't joined to it keeps its size.
        assert!((s.radius_of(4).unwrap() - 7.0).abs() < 1e-9);
        // Three sides of it: a circle that touches all of them.
        let c = s.tangent_circle(&[0, 1, 2], &[v2(60.0, 10.0), v2(110.0, 40.0), v2(60.0, 70.0)]).unwrap();
        let (o, r) = (s.points[s.centre_of(c).unwrap()].p, s.radius_of(c).unwrap());
        assert!((r - 30.0).abs() < 1e-5 && (o.x - 80.0).abs() < 1e-5 && (o.y - 40.0).abs() < 1e-5, "{o:?} {r}");
        assert!(s.solve(None).converged);
        let t = s.tangent_circle(&[0, 3], &[v2(30.0, 10.0), v2(10.0, 30.0)]).unwrap();
        assert!(s.radius_of(t).unwrap() > 1.0);
    }

    #[test]
    fn reference_sizes_follow_and_dont_hold() {
        let mut s = plate();
        s.constraints.push(Constraint::Length(0, 100.0));
        s.constraints.push(Constraint::Length(2, 1.0));
        let k = s.constraints.len() - 1;
        s.info_mut(k).driven = true;
        assert!(s.solve(None).converged);
        assert!((s.constraints[k].value().unwrap() - 100.0).abs() < 1e-6);
        s.constraints[k - 1].set_value(120.0);
        assert!(s.solve(None).converged);
        assert!((s.constraints[k].value().unwrap() - 120.0).abs() < 1e-6);
        // Saved and read back with everything on it.
        s.patterns.push(turn(3, 360.0));
        let t: Sketch = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s, t);
    }
}
