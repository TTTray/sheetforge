//! Node editing and path repair for plain contours: insert, delete, break, join, smooth, and
//! the "Find problems" check (little loops, specks, doubled nodes, spikes, gaps) with its fixes.

use crate::doc::{Document, Id, Prim};
use crate::geom::{BBox, Contour, Seg, V2, Vertex, seg_intersections};

// ------------------------------------------------------------------------------------- editing

/// The three kinds of node, as Torchmate CAD names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Sharp,
    Tangent,
    Rounded,
}

impl Contour {
    /// Neighbours of a vertex along the path (None past the end of an open path).
    pub fn prev_index(&self, vi: usize) -> Option<usize> {
        if vi > 0 { Some(vi - 1) } else if self.closed && self.verts.len() > 1 { Some(self.verts.len() - 1) } else { None }
    }
    pub fn next_index(&self, vi: usize) -> Option<usize> {
        if vi + 1 < self.verts.len() { Some(vi + 1) } else if self.closed && self.verts.len() > 1 { Some(0) } else { None }
    }
    /// An end of an open path.
    pub fn is_end(&self, vi: usize) -> bool {
        !self.closed && (vi == 0 || vi + 1 == self.verts.len())
    }

    /// Add a node at `t` (0..1) along segment `si`; the shape doesn't change. Returns its index.
    pub fn insert_node(&mut self, si: usize, t: f64) -> usize {
        let s = self.seg(si);
        let (b1, b2) = s.split_bulges(t);
        self.verts[si].b = b1;
        self.verts.insert(si + 1, Vertex { p: s.at(t), b: b2 });
        si + 1
    }

    /// Delete nodes. Neighbours join up with a straight line (or keep the arc when the node was
    /// just a split in the middle of one arc). Returns false when too little is left to be a path.
    pub fn delete_nodes(&mut self, which: &[usize]) -> bool {
        let mut w: Vec<usize> = which.iter().copied().filter(|&i| i < self.verts.len()).collect();
        w.sort_unstable();
        w.dedup();
        for &vi in w.iter().rev() {
            let n = self.verts.len();
            if n <= 1 {
                self.verts.clear();
                return false;
            }
            if let (Some(p), Some(_)) = (self.prev_index(vi), self.next_index(vi)) {
                let (a, b) = (self.seg(p), self.seg(vi));
                self.verts[p].b = match (a, b) {
                    // Two pieces of the same arc: put the arc back together.
                    (Seg::Arc { c: c0, r: r0, sweep: s0, .. }, Seg::Arc { c: c1, r: r1, sweep: s1, .. })
                        if c0.dist(c1) < 1e-4 * r0.max(1.0) && (r0 - r1).abs() < 1e-4 * r0.max(1.0) && s0 * s1 > 0.0 && (s0 + s1).abs() < 6.0 =>
                    {
                        ((s0 + s1) / 4.0).tan()
                    }
                    _ => 0.0,
                };
            }
            self.verts.remove(vi);
        }
        if !self.closed
            && let Some(l) = self.verts.last_mut()
        {
            l.b = 0.0;
        }
        let round = self.verts.iter().any(|v| v.b != 0.0);
        if self.closed { self.verts.len() >= 3 || (self.verts.len() == 2 && round) } else { self.verts.len() >= 2 }
    }

    /// Cut the path at a node. A closed path becomes one open path starting and ending there; an
    /// open one becomes two.
    pub fn break_at(&self, vi: usize) -> Vec<Contour> {
        let n = self.verts.len();
        if vi >= n || n < 2 {
            return vec![self.clone()];
        }
        if self.closed {
            let mut v: Vec<Vertex> = (0..n).map(|k| self.verts[(vi + k) % n]).collect();
            v.push(Vertex { p: self.verts[vi].p, b: 0.0 });
            return vec![Contour::new(v, false)];
        }
        if vi == 0 || vi + 1 == n {
            return vec![self.clone()];
        }
        let mut a = self.verts[..=vi].to_vec();
        a[vi].b = 0.0;
        vec![Contour::new(a, false), Contour::new(self.verts[vi..].to_vec(), false)]
    }

    /// Take one segment out, leaving the path open there.
    pub fn delete_segment(&self, si: usize) -> Vec<Contour> {
        let n = self.verts.len();
        if si >= self.seg_count() {
            return vec![self.clone()];
        }
        if self.closed {
            let mut v: Vec<Vertex> = (1..=n).map(|k| self.verts[(si + k) % n]).collect();
            v[n - 1].b = 0.0;
            return if v.len() >= 2 { vec![Contour::new(v, false)] } else { vec![] };
        }
        let mut a = self.verts[..=si].to_vec();
        a[si].b = 0.0;
        [a, self.verts[si + 1..].to_vec()].into_iter().filter(|v| v.len() >= 2).map(|v| Contour::new(v, false)).collect()
    }

    /// Close an open path. Ends within `tol` become one node at the middle; otherwise a straight
    /// line is added between them.
    pub fn close(&mut self, tol: f64) {
        if self.closed || self.verts.len() < 2 {
            return;
        }
        let (a, b) = (self.start(), self.end());
        if a.near(b, tol) && self.verts.len() > 2 {
            self.verts.pop();
            self.verts[0].p = (a + b) * 0.5;
        }
        self.closed = true;
    }

    /// Nodes strictly between `from` and `to`, going forward along the path.
    fn between(&self, from: usize, to: usize) -> Vec<usize> {
        let n = self.verts.len();
        let mut out = vec![];
        let mut i = from;
        while let Some(k) = self.next_index(i) {
            if k == to || out.len() > n {
                break;
            }
            out.push(k);
            i = k;
        }
        out
    }

    /// The stretch a set of picked nodes covers, as (first, last) going forward. On a closed path
    /// that is the way round with the widest unpicked gap left out.
    pub fn stretch(&self, picked: &[usize]) -> Option<(usize, usize)> {
        let mut w: Vec<usize> = picked.iter().copied().filter(|&i| i < self.verts.len()).collect();
        w.sort_unstable();
        w.dedup();
        if w.len() < 2 {
            return None;
        }
        if !self.closed {
            return Some((w[0], w[w.len() - 1]));
        }
        // Lengths up to each vertex, to find the longest unpicked gap.
        let mut at = vec![0.0; self.verts.len() + 1];
        for i in 0..self.verts.len() {
            at[i + 1] = at[i] + self.seg(i).length();
        }
        let total = at[self.verts.len()];
        let mut best = (-1.0, 0);
        for k in 0..w.len() {
            let gap = if k + 1 < w.len() { at[w[k + 1]] - at[w[k]] } else { total - at[w[k]] + at[w[0]] };
            if gap > best.0 {
                best = (gap, k);
            }
        }
        Some((w[(best.1 + 1) % w.len()], w[best.1]))
    }

    /// Replace everything between the picked nodes with one straight line, or one arc through
    /// the middle of the old stretch.
    pub fn replace_stretch(&mut self, picked: &[usize], arc: bool) -> bool {
        let Some((from, to)) = self.stretch(picked) else { return false };
        let mid = {
            let inner = self.between(from, to);
            let mut path = vec![self.verts[from]];
            path.extend(inner.iter().map(|&i| self.verts[i]));
            path.push(Vertex { p: self.verts[to].p, b: 0.0 });
            let c = Contour::new(path, false);
            let half = c.length() / 2.0;
            let mut run = 0.0;
            let mut m = c.start().lerp(c.end(), 0.5);
            for s in c.segs() {
                let l = s.length();
                if run + l >= half && l > 0.0 {
                    m = s.at((half - run) / l);
                    break;
                }
                run += l;
            }
            m
        };
        let (a, b) = (self.verts[from].p, self.verts[to].p);
        self.verts[from].b = if arc { bulge_through(a, b, mid) } else { 0.0 };
        let mut inner = self.between(from, to);
        inner.sort_unstable();
        for i in inner.into_iter().rev() {
            self.verts.remove(i);
        }
        true
    }

    /// Merge a run of neighbouring nodes into one at their average position.
    pub fn merge_nodes(&mut self, picked: &[usize]) -> bool {
        let Some((from, to)) = self.stretch(picked) else { return false };
        let inner = self.between(from, to);
        // Only nodes that sit next to each other (nothing unpicked in between) can become one.
        if inner.iter().any(|i| !picked.contains(i)) {
            return false;
        }
        let mut all = vec![from];
        all.extend(inner);
        all.push(to);
        if self.verts.len() - (all.len() - 1) < 2 {
            return false;
        }
        let avg = all.iter().fold(V2::ZERO, |s, &i| s + self.verts[i].p) * (1.0 / all.len() as f64);
        self.verts[from] = Vertex { p: avg, b: self.verts[to].b };
        let mut gone = all[1..].to_vec();
        gone.sort_unstable();
        for i in gone.into_iter().rev() {
            self.verts.remove(i);
        }
        true
    }

    /// Make the path flow through these nodes with no corner: the segments either side become
    /// arcs that share a direction at the node.
    pub fn smooth_nodes(&mut self, picked: &[usize]) {
        let n = self.verts.len();
        let mut tan: Vec<Option<V2>> = vec![None; n];
        for &i in picked {
            if i < n && let (Some(a), Some(b)) = (self.prev_index(i), self.next_index(i)) {
                tan[i] = circle_tangent(self.verts[a].p, self.verts[i].p, self.verts[b].p);
            }
        }
        let mut out: Vec<Vertex> = Vec::with_capacity(n + picked.len());
        for i in 0..n {
            let v = self.verts[i];
            let Some(k) = self.next_index(i) else {
                out.push(v);
                continue;
            };
            let (p, q) = (v.p, self.verts[k].p);
            match (tan[i], tan[k]) {
                (None, None) => out.push(v),
                (Some(t), None) => out.push(Vertex { p, b: half_tan(t, q - p) }),
                (None, Some(t)) => out.push(Vertex { p, b: half_tan(q - p, t) }),
                (Some(t0), Some(t1)) => match biarc_joint(p, t0, q, t1) {
                    Some(j) => {
                        out.push(Vertex { p, b: half_tan(t0, j - p) });
                        out.push(Vertex { p: j, b: half_tan(q - j, t1) });
                    }
                    None => out.push(Vertex { p, b: half_tan(t0, q - p) }),
                },
            }
        }
        self.verts = out;
    }

    /// What a node is: a corner, the smooth end of a straight line, or part of a flowing curve.
    pub fn node_kind(&self, i: usize) -> NodeKind {
        let (Some(a), Some(_)) = (self.prev_index(i), self.next_index(i)) else { return NodeKind::Sharp };
        let (s, t) = (self.seg(a), self.seg(i));
        let (t0, t1) = (s.tangent(1.0).norm(), t.tangent(0.0).norm());
        if t0.cross(t1).atan2(t0.dot(t1)).abs() > 0.02 {
            return NodeKind::Sharp;
        }
        match (s, t) {
            (Seg::Line { .. }, Seg::Line { .. }) => NodeKind::Sharp,
            (Seg::Arc { .. }, Seg::Arc { .. }) => NodeKind::Rounded,
            _ => NodeKind::Tangent,
        }
    }

    /// The line on one side of each node stays straight and the other side leaves it smoothly.
    pub fn tangent_nodes(&mut self, picked: &[usize]) {
        for &i in picked {
            let (Some(a), Some(b)) = (self.prev_index(i), self.next_index(i)) else { continue };
            let (pa, p, pb) = (self.verts[a].p, self.verts[i].p, self.verts[b].p);
            let after_is_line = matches!(self.seg(i), Seg::Line { .. }) && matches!(self.seg(a), Seg::Arc { .. });
            if after_is_line {
                self.verts[a].b = half_tan(p - pa, (pb - p).norm());
            } else {
                self.verts[a].b = 0.0;
                self.verts[i].b = half_tan((p - pa).norm(), pb - p);
            }
        }
    }

    /// Every node on one circle, round the middle of them all.
    pub fn circle_nodes(&mut self) {
        let n = self.verts.len();
        if n < 2 || !self.closed {
            return;
        }
        let ccw = self.is_ccw();
        let c = self.verts.iter().fold(V2::ZERO, |m, v| m + v.p) * (1.0 / n as f64);
        let r = self.verts.iter().map(|v| v.p.dist(c)).sum::<f64>() / n as f64;
        if r < 1e-9 {
            return;
        }
        // In the order they were in, spread by the way they faced.
        let mut ang: Vec<f64> = self.verts.iter().map(|v| (v.p - c).angle()).collect();
        let turn = |a: f64, b: f64| (if ccw { b - a } else { a - b }).rem_euclid(std::f64::consts::TAU);
        if (0..n).map(|i| turn(ang[i], ang[(i + 1) % n])).sum::<f64>() > std::f64::consts::TAU + 1e-6 {
            // They don't go round just once: space them evenly.
            let step = std::f64::consts::TAU / n as f64 * if ccw { 1.0 } else { -1.0 };
            ang = (0..n).map(|i| ang[0] + step * i as f64).collect();
        }
        for i in 0..n {
            let sweep = turn(ang[i], ang[(i + 1) % n]);
            self.verts[i] = Vertex { p: c + V2::from_angle(ang[i]) * r, b: (sweep / 4.0).tan() * if ccw { 1.0 } else { -1.0 } };
        }
    }

    /// Straight lines either side of these nodes.
    pub fn sharpen_nodes(&mut self, picked: &[usize]) {
        for &i in picked {
            if i >= self.verts.len() {
                continue;
            }
            self.verts[i].b = 0.0;
            if let Some(a) = self.prev_index(i) {
                self.verts[a].b = 0.0;
            }
        }
    }
}

/// Join two open paths at the given ends (`a_end`: the last node of `a`, else its first). Ends
/// within `tol` become one node at the middle; otherwise a line is added between them.
pub fn join_paths(a: &Contour, a_end: bool, b: &Contour, b_end: bool, tol: f64) -> Contour {
    let mut a = if a_end { a.clone() } else { a.reversed() };
    let b = if b_end { b.reversed() } else { b.clone() };
    let (Some(l), Some(f)) = (a.verts.last().copied(), b.verts.first().copied()) else { return a };
    if l.p.near(f.p, tol) {
        a.verts.pop();
        a.verts.push(Vertex { p: (l.p + f.p) * 0.5, b: f.b });
        a.verts.extend(b.verts.iter().skip(1));
    } else {
        a.verts.extend(b.verts.iter());
    }
    a
}

/// Bulge of the arc from `a` to `b` that passes through `m`.
fn bulge_through(a: V2, b: V2, m: V2) -> f64 {
    let (u, w) = (m - a, b - m);
    let turn = u.cross(w).atan2(u.dot(w)); // half the sweep
    if turn.abs() < 1e-6 { 0.0 } else { (turn / 2.0).tan().clamp(-1e3, 1e3) }
}

/// Bulge of an arc whose start direction is `t` and chord is `d` (or chord `t`, end direction `d`).
pub(crate) fn half_tan(t: V2, d: V2) -> f64 {
    let a = t.cross(d).atan2(t.dot(d));
    if a.abs() < 1e-9 { 0.0 } else { (a / 2.0).tan().clamp(-1e3, 1e3) }
}

/// Direction at `p` of the circle through three points (straight on when they line up).
pub(crate) fn circle_tangent(a: V2, p: V2, b: V2) -> Option<V2> {
    let (u, w) = (p - a, b - p);
    if u.len() < 1e-9 || w.len() < 1e-9 {
        return None;
    }
    // Along each chord the direction turns by half that piece's sweep; the tangent at p splits
    // the turn between the chords in proportion to the angles they subtend.
    let c = b - a;
    if c.len() < 1e-9 {
        return Some(u.norm().perp());
    }
    let ang = c.cross(w).atan2(c.dot(w)); // angle at b between chord ab and pb
    Some(u.norm().rot(ang))
}

/// Where two arcs meet that leave `p` along `t0` and arrive at `q` along `t1`.
pub(crate) fn biarc_joint(p: V2, t0: V2, q: V2, t1: V2) -> Option<V2> {
    let v = q - p;
    let t = t0 + t1;
    let k = 2.0 * (1.0 - t0.dot(t1));
    let d = if k.abs() < 1e-9 {
        let vt = v.dot(t1);
        if vt.abs() < 1e-9 {
            return None;
        }
        v.dot(v) / (4.0 * vt)
    } else {
        let vt = v.dot(t);
        (-vt + (vt * vt + k * v.dot(v)).sqrt()) / k
    };
    if !d.is_finite() || d <= 0.0 {
        return None;
    }
    Some((p + q + (t0 - t1) * d) * 0.5)
}

// ------------------------------------------------------------------------------------ problems

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProblemKind {
    /// A small loop where the path crosses itself.
    Loop,
    /// The path crosses itself and both sides are big: could be meant that way.
    Crossing,
    /// Two nodes on the same spot.
    Doubled,
    /// A tiny jog between two much longer pieces.
    Tiny,
    /// The path runs out and straight back along itself.
    Spike,
    /// A whole shape too small to cut.
    Speck,
    /// Open ends that nearly touch.
    Gap,
}

impl ProblemKind {
    pub fn label(self) -> &'static str {
        match self {
            ProblemKind::Loop => "Little loop",
            ProblemKind::Crossing => "Crosses itself",
            ProblemKind::Doubled => "Doubled node",
            ProblemKind::Tiny => "Tiny jog",
            ProblemKind::Spike => "Spike",
            ProblemKind::Speck => "Speck",
            ProblemKind::Gap => "Small gap",
        }
    }
    pub fn fix_label(self) -> &'static str {
        match self {
            ProblemKind::Loop => "Remove loop",
            ProblemKind::Crossing => "Split here",
            ProblemKind::Doubled | ProblemKind::Tiny => "Merge nodes",
            ProblemKind::Spike => "Remove spike",
            ProblemKind::Speck => "Delete speck",
            ProblemKind::Gap => "Close gap",
        }
    }
    /// Safe to fix without looking. A big crossing may be on purpose, so it isn't.
    pub fn auto(self) -> bool {
        self != ProblemKind::Crossing
    }
}

/// What counts as a problem (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProblemLimits {
    /// Loops up to this big across are "little".
    pub loop_size: f64,
    /// Shapes smaller than this are specks.
    pub speck: f64,
    /// Jogs shorter than this, between longer pieces, are tiny.
    pub tiny: f64,
    /// Open ends closer than this should meet.
    pub gap: f64,
}

impl Default for ProblemLimits {
    fn default() -> Self {
        // 1/4" loops, 1/32" specks, 0.004" jogs, 0.04" gaps.
        ProblemLimits { loop_size: 6.35, speck: 0.8, tiny: 0.1, gap: 1.0 }
    }
}

/// Nodes closer than this are the same node.
const SAME: f64 = 0.002;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Problem {
    pub kind: ProblemKind,
    pub entity: Id,
    pub contour: usize,
    /// Where to look.
    pub at: V2,
    /// How big it is (mm).
    pub size: f64,
    /// The bad stretch in path parameters (segment index + t). For a closed path the end may
    /// run past the last segment and wrap round.
    pub span: (f64, f64),
    /// Gap: the other path's end (entity, contour, is it its last node).
    pub other: Option<(Id, usize, bool)>,
}

/// Points where a path meets itself, as pairs of path parameters `a < b`.
fn self_hits(c: &Contour) -> Vec<(f64, f64, V2)> {
    let n = c.seg_count();
    let segs: Vec<Seg> = c.segs().collect();
    let bbs: Vec<BBox> = segs.iter().map(|s| s.bbox().expand(1e-6)).collect();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| bbs[a].min.x.total_cmp(&bbs[b].min.x));
    let mut hits: Vec<(f64, f64, V2)> = vec![];
    for (k, &i) in order.iter().enumerate() {
        for &j in &order[k + 1..] {
            if bbs[j].min.x > bbs[i].max.x {
                break;
            }
            if !bbs[i].intersects(&bbs[j]) {
                continue;
            }
            let (i, j) = (i.min(j), i.max(j));
            for (t, u) in seg_intersections(&segs[i], &segs[j]) {
                let p = segs[i].at(t);
                // Neighbours always meet at the node they share; that isn't a crossing.
                let next = j == i + 1 && p.near(segs[i].end(), SAME);
                let wrap = c.closed && i == 0 && j == n - 1 && p.near(segs[i].start(), SAME);
                if next || wrap {
                    continue;
                }
                let (a, b) = (i as f64 + t, j as f64 + u);
                if !hits.iter().any(|h| h.2.near(p, SAME) && (h.0 - a).abs() < 1.5 && (h.1 - b).abs() < 1.5) {
                    hits.push((a, b, p));
                }
            }
        }
        if hits.len() > 400 {
            break;
        }
    }
    hits
}

/// Problems in one path (gaps to other paths are found by [`find_problems`]).
pub fn contour_problems(c: &Contour, lim: &ProblemLimits) -> Vec<Problem> {
    let mk = |kind, at, size, span| Problem { kind, entity: 0, contour: 0, at, size, span, other: None };
    let n = c.seg_count();
    let bb = c.bbox();
    if n == 0 || bb.is_empty() {
        return vec![mk(ProblemKind::Speck, c.verts.first().map(|v| v.p).unwrap_or_default(), 0.0, (0.0, 0.0))];
    }
    let size = bb.w().max(bb.h());
    if size < lim.speck {
        return vec![mk(ProblemKind::Speck, bb.center(), size, (0.0, n as f64))];
    }
    let mut out = vec![];
    let len: Vec<f64> = c.segs().map(|s| s.length()).collect();
    let nb = |i: usize, d: isize| -> Option<usize> {
        let k = i as isize + d;
        if c.closed { Some(k.rem_euclid(n as isize) as usize) } else if k >= 0 && (k as usize) < n { Some(k as usize) } else { None }
    };
    for i in 0..n {
        let s = c.seg(i);
        let around = [nb(i, -1), nb(i, 1)].into_iter().flatten().filter(|&k| k != i).map(|k| len[k]).fold(f64::INFINITY, f64::min);
        if len[i] < SAME {
            out.push(mk(ProblemKind::Doubled, s.start(), len[i], (i as f64, i as f64 + 1.0)));
        } else if len[i] < lim.tiny && around.is_finite() && around > len[i] * 5.0 {
            out.push(mk(ProblemKind::Tiny, s.at(0.5), len[i], (i as f64, i as f64 + 1.0)));
        }
        // Out and straight back: this segment and the next run over each other.
        if let Some(k) = nb(i, 1)
            && k != i
            && n > 2
            && len[i] >= SAME
            && len[k] >= SAME
            && let (Seg::Line { a, b }, Seg::Line { b: d, .. }) = (s, c.seg(k))
        {
            let (u, w) = ((b - a).norm(), (d - b).norm());
            if u.dot(w) < -0.99995 {
                out.push(mk(ProblemKind::Spike, b, len[i].min(len[k]), (i as f64, i as f64 + 2.0)));
            }
        }
    }
    // Loops, smallest first; one inside another is only reported once.
    let mut cum = vec![0.0; n + 1];
    for i in 0..n {
        cum[i + 1] = cum[i] + len[i];
    }
    let total = cum[n];
    let along = |x: f64| -> f64 {
        let i = (x.floor() as usize).min(n - 1);
        cum[i] + len[i] * (x - i as f64)
    };
    let mut loops: Vec<Problem> = vec![];
    for (a, b, p) in self_hits(c) {
        let inner = along(b) - along(a);
        let mut span = (a, b);
        let mut l = inner;
        if c.closed && total - inner < inner {
            span = (b, a + n as f64);
            l = total - inner;
        }
        if l < SAME {
            continue;
        }
        let lb = c.sub_path(span.0, span.1).bbox();
        let across = lb.w().max(lb.h());
        if across <= lim.loop_size && l < total * 0.4 {
            loops.push(mk(ProblemKind::Loop, p, across, span));
        } else if c.closed {
            loops.push(mk(ProblemKind::Crossing, p, across, span));
        }
    }
    loops.sort_by(|a, b| a.size.total_cmp(&b.size));
    let mut kept: Vec<Problem> = vec![];
    for l in loops {
        let covers = |k: &Problem| {
            let m = n as f64;
            [0.0, m, -m].iter().any(|d| k.span.0 + d >= l.span.0 - 1e-6 && k.span.1 + d <= l.span.1 + 1e-6)
        };
        if l.kind == ProblemKind::Loop && kept.iter().any(covers) {
            continue;
        }
        kept.push(l);
    }
    out.extend(kept);
    if !c.closed && c.verts.len() > 2 {
        let d = c.start().dist(c.end());
        if d <= lim.gap && c.length() > d * 4.0 {
            out.push(mk(ProblemKind::Gap, (c.start() + c.end()) * 0.5, d, (0.0, 0.0)));
        }
    }
    out
}

/// Shapes the check looks at: cut paths you can see. Sketches are left to the Sketch tab.
fn checked(doc: &Document, ids: Option<&[Id]>) -> Vec<Id> {
    doc.entities
        .iter()
        .filter(|e| ids.is_none_or(|w| w.contains(&e.id)))
        .filter(|e| !matches!(e.prim, Some(Prim::Sketch(_))))
        .filter(|e| doc.layers.iter().find(|l| l.id == e.layer).is_none_or(|l| l.visible))
        .map(|e| e.id)
        .collect()
}

/// Look over the given shapes (or everything visible) for bits that will cut badly.
pub fn find_problems(doc: &Document, ids: Option<&[Id]>, lim: &ProblemLimits) -> Vec<Problem> {
    let mut out = vec![];
    let ids = checked(doc, ids);
    // Open ends of all the paths, for gaps between two of them.
    let mut ends: Vec<(V2, Id, usize, bool)> = vec![];
    for &id in &ids {
        let Some(e) = doc.entity(id) else { continue };
        for (ci, c) in e.contours.iter().enumerate() {
            let ps = contour_problems(c, lim);
            let self_gap = ps.iter().any(|p| matches!(p.kind, ProblemKind::Gap | ProblemKind::Speck));
            out.extend(ps.into_iter().map(|p| Problem { entity: id, contour: ci, ..p }));
            if !c.closed && !self_gap && c.verts.len() >= 2 {
                ends.push((c.start(), id, ci, false));
                ends.push((c.end(), id, ci, true));
            }
        }
    }
    ends.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    let mut used = vec![false; ends.len()];
    for i in 0..ends.len() {
        if used[i] {
            continue;
        }
        let mut best: Option<(f64, usize)> = None;
        for j in i + 1..ends.len() {
            if ends[j].0.x - ends[i].0.x > lim.gap {
                break;
            }
            let d = ends[i].0.dist(ends[j].0);
            if !used[j] && d <= lim.gap && (ends[j].1, ends[j].2) != (ends[i].1, ends[i].2) && best.is_none_or(|b| d < b.0) {
                best = Some((d, j));
            }
        }
        if let Some((d, j)) = best {
            used[i] = true;
            used[j] = true;
            let (p, id, ci, last) = ends[i];
            // `span.0` says which end of the first path: 0 = start, 1 = end.
            out.push(Problem {
                kind: ProblemKind::Gap,
                entity: id,
                contour: ci,
                at: (p + ends[j].0) * 0.5,
                size: d,
                span: (if last { 1.0 } else { 0.0 }, 0.0),
                other: Some((ends[j].1, ends[j].2, ends[j].3)),
            });
        }
    }
    out
}

/// Fix a problem inside one path. None = the path should go.
fn fix_contour(c: &Contour, p: &Problem) -> Vec<Contour> {
    let n = c.verts.len();
    match p.kind {
        ProblemKind::Speck => vec![],
        ProblemKind::Doubled | ProblemKind::Tiny => {
            let i = p.span.0 as usize;
            let mut c = c.clone();
            if i + 1 < n {
                c.verts[i].b = c.verts[i + 1].b;
                // The last node of an open path is an end: keep it where it is.
                if !c.closed && i + 2 == n && i > 0 {
                    c.verts[i].p = c.verts[i + 1].p;
                }
                c.verts.remove(i + 1);
            } else if c.closed {
                c.verts.remove(i);
            }
            if c.verts.len() < 2 { vec![] } else { vec![c] }
        }
        ProblemKind::Spike => {
            let mut c = c.clone();
            let i = (p.span.0 as usize + 1) % n;
            if c.delete_nodes(&[i]) { vec![c] } else { vec![] }
        }
        ProblemKind::Loop | ProblemKind::Crossing => {
            let segs = c.seg_count() as f64;
            let (a, b) = p.span;
            let ring = |a: f64, b: f64| {
                let mut k = c.sub_path(a, b);
                k.close(0.01);
                k
            };
            let keep = if c.closed {
                // What's left goes from the end of the loop round to its start.
                let (s, e) = if b >= segs { (b - segs, a) } else { (b, a + segs) };
                ring(s, e)
            } else {
                let first = c.sub_path(0.0, a);
                let last = c.sub_path(b, segs);
                match (first.verts.len() >= 2, last.verts.len() >= 2) {
                    (true, true) => join_paths(&first, true, &last, false, 0.01),
                    (true, false) => first,
                    _ => last,
                }
            };
            let mut out = vec![keep];
            if p.kind == ProblemKind::Crossing && c.closed {
                out.push(ring(a, b));
            }
            out.retain(|c| c.seg_count() > 0);
            out
        }
        ProblemKind::Gap => {
            let mut c = c.clone();
            let d = c.start().dist(c.end());
            c.close(d + 1e-9);
            vec![c]
        }
    }
}

/// Join two open ends in the drawing: (shape, path, is it the path's last node). Ends within
/// `tol` meet in the middle, otherwise a line is added between them. The result lands in the
/// first shape; a shape left with nothing is deleted.
pub fn join_ends(doc: &mut Document, a: (Id, usize, bool), b: (Id, usize, bool), tol: f64) -> bool {
    let Some(ca) = doc.entity(a.0).and_then(|e| e.contours.get(a.1)).cloned() else { return false };
    let Some(cb) = doc.entity(b.0).and_then(|e| e.contours.get(b.1)).cloned() else { return false };
    if ca.closed || cb.closed {
        return false;
    }
    if (a.0, a.1) == (b.0, b.1) {
        // Both ends of the same path: close it.
        if a.2 == b.2 || ca.verts.len() < 3 {
            return false;
        }
        if let Some(e) = doc.entity_mut(a.0) {
            e.prim = None;
            e.contours[a.1].close(tol);
        }
        return true;
    }
    let joined = join_paths(&ca, a.2, &cb, b.2, tol);
    if let Some(e) = doc.entity_mut(a.0) {
        e.prim = None;
        e.contours[a.1] = joined;
    }
    if let Some(e) = doc.entity_mut(b.0) {
        e.prim = None;
        e.contours.remove(b.1);
        if e.contours.is_empty() {
            doc.remove_entities(&[b.0]);
        }
    }
    true
}

/// Fix one problem found by [`find_problems`] on this same drawing. Returns false when it no
/// longer matches. A shape with nothing left is deleted.
pub fn fix_problem(doc: &mut Document, p: &Problem) -> bool {
    if let (ProblemKind::Gap, Some(other)) = (p.kind, p.other) {
        return join_ends(doc, (p.entity, p.contour, p.span.0 > 0.5), other, p.size + 1e-9);
    }
    let Some(e) = doc.entity_mut(p.entity) else { return false };
    let Some(c) = e.contours.get(p.contour) else { return false };
    let new = fix_contour(c, p);
    e.prim = None;
    e.contours.splice(p.contour..=p.contour, new);
    if e.contours.is_empty() {
        doc.remove_entities(&[p.entity]);
    }
    true
}

/// Fix everything that's safe to fix without looking. Text stays editable: its shapes are left
/// alone. Returns how many problems were fixed.
pub fn fix_all(doc: &mut Document, ids: Option<&[Id]>, lim: &ProblemLimits, kinds: Option<ProblemKind>) -> usize {
    let mut ids = checked(doc, ids);
    ids.retain(|id| !doc.entity(*id).is_some_and(|e| matches!(e.prim, Some(Prim::Text(_)))));
    let want = |k: ProblemKind| k.auto() && kinds.is_none_or(|w| w == k);
    let mut fixed = 0;
    for &id in &ids {
        let Some(e) = doc.entity_mut(id) else { continue };
        let mut out: Vec<Contour> = vec![];
        let mut touched = false;
        for c in std::mem::take(&mut e.contours) {
            let mut c = Some(c);
            // Each fix shifts the numbering, so look again after every one.
            for _ in 0..2000 {
                let Some(cur) = &c else { break };
                let Some(p) = contour_problems(cur, lim).into_iter().find(|p| want(p.kind)) else { break };
                let new = fix_contour(cur, &p);
                if new.first() == Some(cur) {
                    break;
                }
                fixed += 1;
                touched = true;
                c = new.into_iter().next();
            }
            out.extend(c);
        }
        e.contours = out;
        if touched {
            e.prim = None;
        }
    }
    ids.retain(|id| doc.entity(*id).is_some_and(|e| !e.contours.is_empty()));
    let empty: Vec<Id> = doc.entities.iter().filter(|e| e.contours.is_empty() && !matches!(e.prim, Some(Prim::Sketch(_) | Prim::Text(_)))).map(|e| e.id).collect();
    doc.remove_entities(&empty);
    if want(ProblemKind::Gap) {
        for _ in 0..2000 {
            let Some(p) = find_problems(doc, Some(&ids), lim).into_iter().find(|p| p.kind == ProblemKind::Gap) else { break };
            if !fix_problem(doc, &p) {
                break;
            }
            fixed += 1;
        }
    }
    fixed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::v2;

    fn poly(pts: &[(f64, f64)], closed: bool) -> Contour {
        Contour::polyline(&pts.iter().map(|p| v2(p.0, p.1)).collect::<Vec<_>>(), closed)
    }
    fn doc_with(cs: Vec<Contour>) -> Document {
        let mut d = Document::default();
        for c in cs {
            d.add_entity(d.layers[0].id, vec![c], None);
        }
        d
    }
    fn kinds(c: &Contour) -> Vec<ProblemKind> {
        contour_problems(c, &ProblemLimits::default()).iter().map(|p| p.kind).collect()
    }

    /// 100 x 60 rectangle whose top edge makes a 3 mm loop on the way across.
    fn looped() -> Contour {
        poly(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (48.0, 60.0), (48.0, 63.0), (51.0, 63.0), (51.0, 57.0), (47.0, 57.0), (47.0, 60.0), (0.0, 60.0)], true)
    }

    #[test]
    fn node_kinds_change_round_and_back() {
        let mut c = Contour::polyline(&[v2(0.0, 0.0), v2(40.0, 0.0), v2(60.0, 20.0), v2(30.0, 50.0), v2(0.0, 40.0)], true);
        assert!((0..5).all(|i| c.node_kind(i) == NodeKind::Sharp));
        c.tangent_nodes(&[1]);
        assert_eq!(c.node_kind(1), NodeKind::Tangent);
        assert!(c.seg(0).tangent(1.0).norm().cross(c.seg(1).tangent(0.0).norm()).abs() < 1e-9);
        c.smooth_nodes(&[2]);
        let i = c.verts.iter().position(|v| v.p.near(v2(60.0, 20.0), 1e-9)).unwrap();
        assert_eq!(c.node_kind(i), NodeKind::Rounded);
        c.sharpen_nodes(&[i]);
        assert_eq!(c.node_kind(i), NodeKind::Sharp);
        // All on a circle, whichever way round it runs.
        for back in [false, true] {
            let mut s = Contour::rect(v2(0.0, 0.0), v2(30.0, 20.0));
            if back {
                s.reverse();
            }
            s.circle_nodes();
            assert_eq!((s.verts.len(), s.is_ccw()), (4, !back));
            let r = (15.0f64 * 15.0 + 100.0).sqrt();
            assert!((s.area().abs() - std::f64::consts::PI * r * r).abs() < 1e-6, "{}", s.area());
        }
        let open = Contour::polyline(&[v2(0.0, 0.0), v2(10.0, 0.0), v2(10.0, 10.0)], false);
        assert_eq!((open.node_kind(0), open.node_kind(2)), (NodeKind::Sharp, NodeKind::Sharp));
    }

    #[test]
    fn clean_shapes_have_no_problems() {
        for c in [Contour::rect(v2(0.0, 0.0), v2(50.0, 30.0)), Contour::circle(v2(0.0, 0.0), 10.0), Contour::slot(v2(0.0, 0.0), v2(20.0, 0.0), 4.0), Contour::star(v2(0.0, 0.0), 20.0, 8.0, 5, 0.0), Contour::ellipse(v2(0.0, 0.0), 30.0, 10.0, 0.3), Contour::rounded_rect(v2(0.0, 0.0), v2(50.0, 30.0), 5.0)] {
            assert_eq!(kinds(&c), vec![], "{c:?}");
        }
    }

    #[test]
    fn little_loop_is_found_and_removed() {
        let c = looped();
        let ps = contour_problems(&c, &ProblemLimits::default());
        assert_eq!(ps.iter().filter(|p| p.kind == ProblemKind::Loop).count(), 1, "{ps:?}");
        assert!(ps[0].at.near(v2(51.0, 60.0), 1e-6) || ps[0].at.near(v2(48.0, 60.0), 1e-6), "{ps:?}");
        let mut d = doc_with(vec![c]);
        assert!(fix_all(&mut d, None, &ProblemLimits::default(), None) >= 1);
        let c = &d.entities[0].contours[0];
        assert!(c.closed && kinds(c).is_empty(), "{c:?}");
        assert!((c.area().abs() - 6000.0).abs() < 15.0, "{}", c.area());
    }

    #[test]
    fn loop_over_the_start_node_is_removed_too() {
        let mut c = looped();
        c.verts.rotate_left(5);
        let mut d = doc_with(vec![c]);
        fix_all(&mut d, None, &ProblemLimits::default(), None);
        let c = &d.entities[0].contours[0];
        assert!(kinds(c).is_empty() && (c.area().abs() - 6000.0).abs() < 15.0, "{c:?}");
    }

    #[test]
    fn big_figure_eight_is_reported_not_auto_fixed() {
        let c = poly(&[(0.0, 0.0), (40.0, 40.0), (40.0, 0.0), (0.0, 40.0)], true);
        assert_eq!(kinds(&c), vec![ProblemKind::Crossing]);
        let mut d = doc_with(vec![c]);
        assert_eq!(fix_all(&mut d, None, &ProblemLimits::default(), None), 0);
        let p = find_problems(&d, None, &ProblemLimits::default())[0];
        assert!(fix_problem(&mut d, &p));
        let e = &d.entities[0];
        assert_eq!(e.contours.len(), 2);
        assert!(e.contours.iter().all(|c| c.closed && c.verts.len() == 3 && (c.area().abs() - 400.0).abs() < 1e-6), "{e:?}");
    }

    #[test]
    fn doubled_tiny_spike_and_speck() {
        let c = poly(&[(0.0, 0.0), (50.0, 0.0), (50.0, 0.0), (50.0, 30.0), (0.0, 30.0)], true);
        assert_eq!(kinds(&c), vec![ProblemKind::Doubled]);
        let c = poly(&[(0.0, 0.0), (50.0, 0.0), (50.05, 0.03), (50.0, 30.0), (0.0, 30.0)], true);
        assert_eq!(kinds(&c), vec![ProblemKind::Tiny]);
        let c = poly(&[(0.0, 0.0), (50.0, 0.0), (50.0, 30.0), (70.0, 30.0), (50.0, 30.0), (0.0, 30.0)], true);
        assert!(kinds(&c).contains(&ProblemKind::Spike), "{:?}", kinds(&c));
        let speck = Contour::rect(v2(5.0, 5.0), v2(5.01, 5.01));
        assert_eq!(kinds(&speck), vec![ProblemKind::Speck]);
        let mut d = doc_with(vec![c, speck, Contour::rect(v2(0.0, 0.0), v2(20.0, 20.0))]);
        fix_all(&mut d, None, &ProblemLimits::default(), None);
        assert_eq!(d.entities.len(), 2);
        assert!((d.entities[0].contours[0].area().abs() - 1500.0).abs() < 1e-6);
        assert!(find_problems(&d, None, &ProblemLimits::default()).is_empty());
    }

    #[test]
    fn dense_small_circle_is_not_tiny() {
        let pts: Vec<V2> = (0..90).map(|i| V2::from_angle(i as f64 * 4f64.to_radians()) * 1.0).collect();
        assert_eq!(kinds(&Contour::polyline(&pts, true)), vec![]);
    }

    #[test]
    fn gaps_close_and_join() {
        let one = poly(&[(0.0, 0.0), (50.0, 0.0), (50.0, 30.0), (0.0, 30.0), (0.0, 0.4)], false);
        assert_eq!(kinds(&one), vec![ProblemKind::Gap]);
        let a = poly(&[(100.0, 0.0), (150.0, 0.0), (150.0, 30.0)], false);
        let b = poly(&[(100.3, 0.2), (100.0, 30.0), (149.8, 30.1)], false);
        let mut d = doc_with(vec![one, a, b]);
        let ps = find_problems(&d, None, &ProblemLimits::default());
        assert_eq!(ps.iter().filter(|p| p.kind == ProblemKind::Gap).count(), 3, "{ps:?}");
        fix_all(&mut d, None, &ProblemLimits::default(), None);
        assert_eq!(d.entities.len(), 2);
        assert!(d.entities.iter().all(|e| e.contours.len() == 1 && e.contours[0].closed && e.contours[0].verts.len() == 4), "{:?}", d.entities);
    }

    #[test]
    fn node_edits_keep_the_shape() {
        let mut c = Contour::circle(v2(0.0, 0.0), 10.0);
        let n = c.verts.len();
        let i = c.insert_node(0, 0.3);
        assert!((c.length() - 20.0 * std::f64::consts::PI).abs() < 1e-6);
        assert!(c.delete_nodes(&[i]));
        assert_eq!(c.verts.len(), n);
        assert!((c.length() - 20.0 * std::f64::consts::PI).abs() < 1e-3);

        let r = Contour::rect(v2(0.0, 0.0), v2(50.0, 30.0));
        let open = r.break_at(1);
        assert!(open.len() == 1 && !open[0].closed && open[0].start().near(open[0].end(), 1e-9));
        let gone = r.delete_segment(0);
        assert!(gone.len() == 1 && (gone[0].length() - 110.0).abs() < 1e-9);
        let two = gone[0].break_at(1);
        assert_eq!(two.len(), 2);
        let back = join_paths(&two[0], true, &two[1], false, 0.01);
        assert_eq!(back, gone[0]);
        let mut shut = back;
        shut.close(0.01);
        assert!((shut.area().abs() - 1500.0).abs() < 1e-9);
    }

    #[test]
    fn stretch_becomes_a_line_or_arc() {
        // Half circle in many small steps on top of a box.
        let mut pts = vec![v2(-10.0, -20.0), v2(10.0, -20.0)];
        pts.extend((0..=18).map(|i| V2::from_angle(i as f64 * 10f64.to_radians()) * 10.0));
        let c = Contour::polyline(&pts, true);
        let picked: Vec<usize> = (2..pts.len()).collect();
        let mut a = c.clone();
        assert!(a.replace_stretch(&picked, true));
        assert_eq!(a.verts.len(), 4);
        assert!((a.area().abs() - (400.0 + 50.0 * std::f64::consts::PI)).abs() < 0.5, "{}", a.area());
        let mut l = c.clone();
        assert!(l.replace_stretch(&[2, pts.len() - 1], false));
        assert!((l.area().abs() - 400.0).abs() < 1e-6);
        // Picked across the start node.
        let mut w = Contour::rect(v2(0.0, 0.0), v2(50.0, 30.0));
        w.insert_node(3, 0.95);
        let n = w.verts.len();
        assert!(w.merge_nodes(&[n - 1, 0]));
        assert_eq!(w.verts.len(), 4);
    }

    #[test]
    fn smooth_nodes_leave_no_corner() {
        let mut c = Contour::rect(v2(0.0, 0.0), v2(50.0, 30.0));
        c.smooth_nodes(&[0, 1, 2, 3]);
        for i in 0..c.verts.len() {
            let a = c.seg(c.prev_index(i).unwrap()).tangent(1.0);
            let b = c.seg(i).tangent(0.0);
            assert!(a.norm().dot(b.norm()) > 0.9999, "corner at {i}: {a:?} {b:?}");
        }
        // All four corners of a rectangle are on one circle.
        let r = v2(25.0, 15.0).len();
        assert!((c.length() - std::f64::consts::TAU * r).abs() < 1e-6, "{}", c.length());
        let mut c = Contour::rect(v2(0.0, 0.0), v2(50.0, 30.0));
        c.smooth_nodes(&[1]);
        assert!(c.seg(0).tangent(1.0).norm().dot(c.seg(1).tangent(0.0).norm()) > 0.9999);
        c.sharpen_nodes(&[1]);
        assert_eq!(c, Contour::rect(v2(0.0, 0.0), v2(50.0, 30.0)));
    }
}
