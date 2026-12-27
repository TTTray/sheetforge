//! Outlines as areas of metal. Everything that has to know what's inside what, what's a copy of
//! what, or what two shapes make together goes through here, so the CAM, the checks, nesting and
//! the drawing tools can't disagree.
//!
//! * [`nesting`]: which loop sits in which (even depth = metal, odd = a hole in it).
//! * [`duplicates`]: outlines drawn exactly on top of an earlier one.
//! * [`combine`] / [`weld`]: union, subtract, intersect and exclude of whole shapes, holes and
//!   all, with true arcs in the result.
//! * [`BoxIndex`]: "what's near here?" without looking at every shape in the drawing.

use crate::geom::{BBox, BoolOp, Contour, Seg, V2, Vertex, point_in_poly, seg_intersections, v2};
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

// ------------------------------------------------------------------ finding things nearby

/// Boxes sorted into a grid of cells. Asking for what's at a place looks at a handful of boxes
/// instead of all of them, which is what keeps a 10,000-hole panel quick.
pub struct BoxIndex {
    cell: f64,
    cells: HashMap<(i32, i32), Vec<u32>>,
    /// Boxes over many cells (the plate around all the holes): always looked at.
    big: Vec<u32>,
    boxes: Vec<BBox>,
}

impl BoxIndex {
    pub fn new(boxes: Vec<BBox>) -> BoxIndex {
        let all = boxes.iter().filter(|b| !b.is_empty()).fold(BBox::EMPTY, |a, b| a.union(b));
        let n = boxes.len().max(1) as f64;
        // About one box a cell if they were spread evenly.
        let cell = if all.is_empty() { 1.0 } else { (all.w().max(1e-3) * all.h().max(1e-3) / n).sqrt().max(all.w().max(all.h()) / 2000.0).max(1e-3) };
        let mut ix = BoxIndex { cell, cells: HashMap::new(), big: vec![], boxes };
        for i in 0..ix.boxes.len() {
            let b = ix.boxes[i];
            if b.is_empty() {
                continue;
            }
            let (x0, y0, x1, y1) = ix.range(&b);
            if (x1 - x0 + 1) as i64 * (y1 - y0 + 1) as i64 > 64 {
                ix.big.push(i as u32);
                continue;
            }
            for x in x0..=x1 {
                for y in y0..=y1 {
                    ix.cells.entry((x, y)).or_default().push(i as u32);
                }
            }
        }
        ix
    }

    fn range(&self, b: &BBox) -> (i32, i32, i32, i32) {
        let f = |v: f64| (v / self.cell).floor().clamp(-1e9, 1e9) as i32;
        (f(b.min.x), f(b.min.y), f(b.max.x), f(b.max.y))
    }

    /// Indices of the boxes that touch `b`, lowest first, each once.
    pub fn touching(&self, b: &BBox) -> Vec<usize> {
        let mut out: Vec<u32> = self.big.iter().copied().filter(|&i| self.boxes[i as usize].intersects(b)).collect();
        if !b.is_empty() {
            let (x0, y0, x1, y1) = self.range(b);
            if (x1 as i64 - x0 as i64 + 1) * (y1 as i64 - y0 as i64 + 1) > self.boxes.len() as i64 {
                // Asking about nearly everything: just look at the boxes.
                out = (0..self.boxes.len() as u32).filter(|&i| self.boxes[i as usize].intersects(b)).collect();
            } else {
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        if let Some(v) = self.cells.get(&(x, y)) {
                            out.extend(v.iter().copied().filter(|&i| self.boxes[i as usize].intersects(b)));
                        }
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out.into_iter().map(|i| i as usize).collect()
    }

    pub fn at(&self, p: V2) -> Vec<usize> {
        self.touching(&BBox { min: p, max: p })
    }

    /// Is there a box within reach of `b` for which `f` holds?
    pub fn any(&self, b: &BBox, f: impl FnMut(usize) -> bool) -> bool {
        self.touching(b).into_iter().any(f)
    }
}

// ------------------------------------------------------------------ what's inside what

/// Which loop sits directly inside which. Open paths have no parent and depth 0.
pub struct Nesting {
    pub parent: Vec<Option<usize>>,
    /// 0 = outermost, 1 = a hole in it, 2 = an island in that hole…
    pub depth: Vec<usize>,
}

impl Nesting {
    pub fn children(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        self.parent.iter().enumerate().filter(move |(_, p)| **p == Some(i)).map(|(k, _)| k)
    }
    /// The outermost loop around `i` (itself when nothing is).
    pub fn root(&self, mut i: usize) -> usize {
        while let Some(p) = self.parent[i] {
            i = p;
        }
        i
    }
}

/// How far a hole may stick out of the outline around it and still be its hole: drawings are
/// often a hair off, and a torch can't tell.
const POKE: f64 = 0.1;

/// The pieces of one outline, sorted for finding which are near something.
struct Edges {
    segs: Vec<Seg>,
    ix: BoxIndex,
}

impl Edges {
    fn new(c: &Contour) -> Edges {
        let segs: Vec<Seg> = c.segs().collect();
        Edges { ix: BoxIndex::new(segs.iter().map(|s| s.bbox()).collect()), segs }
    }
    /// Does `c` cross to the outside of this outline (`poly` is the same one, flattened)?
    fn pokes_out(&self, c: &Contour, poly: &[V2]) -> bool {
        c.segs().any(|s| {
            // Pieces nowhere near the outline can't cross it.
            let near = self.ix.touching(&s.bbox());
            let mut ts: Vec<f64> = near.iter().flat_map(|&i| seg_intersections(&s, &self.segs[i])).map(|t| t.0).collect();
            if ts.is_empty() {
                return false;
            }
            ts.extend([0.0, 1.0]);
            ts.sort_by(f64::total_cmp);
            // Between two crossings it's all in or all out, and furthest off about halfway.
            ts.windows(2).any(|w| {
                let q = s.at((w[0] + w[1]) * 0.5);
                !point_in_poly(poly, q) && self.segs.iter().all(|e| e.closest(q).1 > POKE)
            })
        })
    }
    fn crosses(&self, c: &Contour) -> bool {
        c.segs().any(|s| self.ix.any(&s.bbox(), |i| !seg_intersections(&s, &self.segs[i]).is_empty()))
    }
}

/// The same outlines with those that cross each other made into one, as they'd come off the
/// table. Everything else is left as it is.
pub fn merge_crossing(cs: &[Contour]) -> Vec<Contour> {
    let boxes: Vec<BBox> = cs.iter().map(|c| if solid(c) { c.bbox() } else { BBox::EMPTY }).collect();
    let ix = BoxIndex::new(boxes.clone());
    let edges: Vec<std::cell::OnceCell<Edges>> = cs.iter().map(|_| Default::default()).collect();
    // Which bunch each outline belongs to: the lowest number in it.
    let mut group: Vec<usize> = (0..cs.len()).collect();
    fn top(g: &[usize], mut i: usize) -> usize {
        while g[i] != i {
            i = g[i];
        }
        i
    }
    for i in 0..cs.len() {
        for j in ix.touching(&boxes[i]).into_iter().filter(|&j| j > i) {
            let (a, b) = (top(&group, i), top(&group, j));
            // The longer one is looked up, the shorter one walked along.
            let (long, short) = if cs[i].verts.len() >= cs[j].verts.len() { (i, j) } else { (j, i) };
            if a != b && edges[long].get_or_init(|| Edges::new(&cs[long])).crosses(&cs[short]) {
                group[a.max(b)] = a.min(b);
            }
        }
    }
    let mut bunches: Vec<Vec<Contour>> = vec![vec![]; cs.len()];
    for (i, c) in cs.iter().enumerate() {
        bunches[top(&group, i)].push(c.clone());
    }
    bunches.into_iter().flat_map(|b| if b.len() > 1 { weld(&b) } else { b }).collect()
}

pub fn nesting<C: AsRef<Contour>>(cs: &[C]) -> Nesting {
    let n = cs.len();
    let boxes: Vec<BBox> = cs.iter().map(|c| if c.as_ref().closed { c.as_ref().bbox() } else { BBox::EMPTY }).collect();
    let areas: Vec<f64> = cs.iter().map(|c| c.as_ref().area().abs()).collect();
    // Flattened only for the loops something might be inside of.
    let polys: Vec<std::cell::OnceCell<Vec<V2>>> = (0..n).map(|_| Default::default()).collect();
    let edges: Vec<std::cell::OnceCell<Edges>> = (0..n).map(|_| Default::default()).collect();
    let ix = BoxIndex::new(boxes.clone());
    let mut parent = vec![None; n];
    for i in 0..n {
        let c = cs[i].as_ref();
        if !c.closed || c.verts.is_empty() || areas[i] < 1e-9 {
            continue;
        }
        // Three places on the outline, two out of three: one of them may sit right on the edge
        // of the loop around it.
        let k = c.seg_count();
        let probes = [c.seg(0).at(0.5), c.seg(k / 3).at(0.31), c.seg(2 * k / 3).at(0.73)];
        let mut best: Option<usize> = None;
        for j in ix.touching(&boxes[i]) {
            if j == i || areas[j] <= areas[i] || !boxes[j].contains_box(&boxes[i]) || best.is_some_and(|b| areas[b] <= areas[j]) {
                continue;
            }
            let poly = polys[j].get_or_init(|| cs[j].as_ref().flatten(0.05));
            if probes.iter().filter(|p| point_in_poly(poly, **p)).count() >= 2
                && !edges[j].get_or_init(|| Edges::new(cs[j].as_ref())).pokes_out(c, poly)
            {
                best = Some(j);
            }
        }
        parent[i] = best;
    }
    // Largest first, so a loop's parent always has its depth before the loop needs it.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| areas[b].total_cmp(&areas[a]));
    let mut depth = vec![0; n];
    for i in order {
        depth[i] = parent[i].map_or(0, |p: usize| depth[p] + 1);
    }
    Nesting { parent, depth }
}

impl AsRef<Contour> for Contour {
    fn as_ref(&self) -> &Contour {
        self
    }
}

/// Metal area of these outlines: holes taken off, whichever way each is drawn.
pub fn net_area<C: AsRef<Contour>>(cs: &[C]) -> f64 {
    let nest = nesting(cs);
    cs.iter()
        .zip(&nest.depth)
        .filter(|(c, _)| c.as_ref().closed)
        .map(|(c, d)| if d % 2 == 0 { c.as_ref().area().abs() } else { -c.as_ref().area().abs() })
        .sum()
}

// ------------------------------------------------------------------ copies

/// Do two outlines run along the same line (whichever way round, wherever they start)?
pub fn same_outline(a: &Contour, b: &Contour) -> bool {
    const TOL: f64 = 0.05;
    if a.closed != b.closed || a.verts.is_empty() || b.verts.is_empty() {
        return false;
    }
    let (ba, bb) = (a.bbox(), b.bbox());
    if !ba.min.near(bb.min, TOL) || !ba.max.near(bb.max, TOL) || (a.length() - b.length()).abs() > 0.002 * a.length() + TOL {
        return false;
    }
    if (a.area().abs() - b.area().abs()).abs() > 0.002 * a.area().abs().max(1e-9) + 1e-3 {
        return false;
    }
    let on = |x: &Contour, y: &Contour| {
        let n = x.seg_count();
        (0..n).step_by((n / 24).max(1)).all(|k| y.distance(x.seg(k).at(0.0)) < TOL && y.distance(x.seg(k).at(0.5)) < TOL)
    };
    on(a, b) && on(b, a)
}

/// For each outline, the first earlier one it's a copy of (none = not a copy).
pub fn duplicates<C: AsRef<Contour>>(cs: &[C]) -> Vec<Option<usize>> {
    let boxes: Vec<BBox> = cs.iter().map(|c| c.as_ref().bbox()).collect();
    // Copies have the same centre and size: compare only outlines whose centres meet.
    let ix = BoxIndex::new(boxes.iter().map(|b| if b.is_empty() { *b } else { BBox { min: b.center(), max: b.center() }.expand(0.05) }).collect());
    let mut out: Vec<Option<usize>> = vec![None; cs.len()];
    for i in 0..cs.len() {
        if boxes[i].is_empty() {
            continue;
        }
        out[i] = ix.at(boxes[i].center()).into_iter().take_while(|&j| j < i).find(|&j| out[j].is_none() && same_outline(cs[j].as_ref(), cs[i].as_ref()));
    }
    out
}

// ------------------------------------------------------------------ booleans

/// How far the polygons used to work out a result may stray from the true arcs. The result
/// itself is rebuilt from the original arcs, so this only decides which piece is which.
const FLAT: f64 = 0.002;
type Path = Vec<[f64; 2]>;

/// The shapes a result is made from, to turn its polygon edges back into the lines and arcs
/// they came from.
struct Source {
    segs: Vec<Seg>,
    ix: BoxIndex,
}

impl Source {
    fn new<'a>(cs: impl Iterator<Item = &'a Contour>) -> Source {
        let segs: Vec<Seg> = cs.flat_map(|c| c.segs()).filter(|s| s.length() > 1e-9).collect();
        let ix = BoxIndex::new(segs.iter().map(|s| s.bbox().expand(0.01)).collect());
        Source { segs, ix }
    }

    /// Does the polygon edge a→b lie on this line or arc?
    fn on(seg: &Seg, a: V2, b: V2) -> bool {
        match *seg {
            Seg::Line { a: p, b: q } => {
                let d = (q - p).norm();
                let len = p.dist(q);
                [a, b].iter().all(|x| d.cross(*x - p).abs() < 1e-4 && (-1e-4..=len + 1e-4).contains(&d.dot(*x - p)))
            }
            Seg::Arc { c, r, start, sweep, .. } => {
                let m = (a + b) * 0.5;
                // A chord of the arc: both ends on it (or just inside, where another shape cut
                // the chord), and running along it, not across.
                let slack = 0.01 / r.max(0.01);
                let mut t = (m.y - c.y).atan2(m.x - c.x) - start;
                if sweep < 0.0 {
                    t = -t;
                }
                t = t.rem_euclid(TAU);
                let inside = t <= sweep.abs() + slack || t >= TAU - slack;
                let close = [a, b].iter().all(|x| (-(FLAT + 1e-4)..=1e-4).contains(&(x.dist(c) - r)));
                // Across the arc would pass well inside the circle at the middle.
                inside && close && r - m.dist(c) < 2.0 * FLAT + 2e-4 && (b - a).norm().dot((m - c).norm()).abs() < 0.2
            }
        }
    }

    fn find(&self, a: V2, b: V2, prev: Option<usize>) -> Option<usize> {
        if let Some(p) = prev
            && Self::on(&self.segs[p], a, b)
        {
            return prev;
        }
        self.ix.at((a + b) * 0.5).into_iter().find(|&i| Self::on(&self.segs[i], a, b))
    }

    /// Where two of the originals really meet, near `p`.
    fn meet(&self, a: Option<usize>, b: Option<usize>, p: V2) -> V2 {
        let (sa, sb) = (a.map(|i| self.segs[i]), b.map(|i| self.segs[i]));
        // A corner both already had.
        for s in [&sa, &sb].into_iter().flatten() {
            for e in [s.start(), s.end()] {
                if e.near(p, 1e-4) {
                    return e;
                }
            }
        }
        if let (Some(sa), Some(sb)) = (&sa, &sb)
            && let Some(q) = carrier_crossings(sa, sb).into_iter().min_by(|x, y| x.dist(p).total_cmp(&y.dist(p)))
            && q.dist(p) < 0.25
        {
            return q;
        }
        for s in [&sa, &sb].into_iter().flatten() {
            if let Seg::Arc { c, r, .. } = *s {
                return c + (p - c).norm() * r;
            }
        }
        p
    }
}

/// Crossings of the whole lines and whole circles two segments lie on.
fn carrier_crossings(a: &Seg, b: &Seg) -> Vec<V2> {
    match (*a, *b) {
        (Seg::Line { a: p, b: p1 }, Seg::Line { a: q, b: q1 }) => {
            let (r, s) = (p1 - p, q1 - q);
            let den = r.cross(s);
            if den.abs() < 1e-9 * r.len() * s.len() { vec![] } else { vec![p + r * ((q - p).cross(s) / den)] }
        }
        (Seg::Line { a: p, b: p1 }, Seg::Arc { c, r, .. }) | (Seg::Arc { c, r, .. }, Seg::Line { a: p, b: p1 }) => {
            let d = (p1 - p).norm();
            let foot = p + d * d.dot(c - p);
            let h2 = r * r - foot.dist(c).powi(2);
            // Just touching: the nearest point.
            let h = h2.max(0.0).sqrt();
            if h2 < -1e-3 * r { vec![] } else { vec![foot + d * h, foot - d * h] }
        }
        (Seg::Arc { c: c0, r: r0, .. }, Seg::Arc { c: c1, r: r1, .. }) => {
            let d = c1 - c0;
            let l = d.len();
            if l < 1e-9 {
                return vec![];
            }
            let x = (r0 * r0 - r1 * r1 + l * l) / (2.0 * l);
            let h2 = r0 * r0 - x * x;
            if h2 < -1e-3 * r0 {
                return vec![];
            }
            let h = h2.max(0.0).sqrt();
            let m = c0 + d * (x / l);
            let n = d.perp() * (1.0 / l);
            vec![m + n * h, m - n * h]
        }
    }
}

/// A closed outline as a fine polygon. Arc points sit at fixed angles round the centre, so two
/// shapes sharing an arc share its points too and their common edge cancels exactly.
fn path_of(c: &Contour) -> Path {
    let mut out: Path = vec![];
    for s in c.segs() {
        out.push([s.start().x, s.start().y]);
        if let Seg::Arc { c, r, start, sweep, .. } = s {
            let steps = (TAU / (2.0 * (1.0 - (FLAT / r).min(0.5)).acos())).ceil().max(12.0);
            let step = TAU / steps;
            let (lo, hi) = if sweep > 0.0 { (start, start + sweep) } else { (start + sweep, start) };
            let mut ks: Vec<i64> = ((lo / step).floor() as i64..=(hi / step).ceil() as i64).filter(|k| *k as f64 * step > lo + step * 0.02 && (*k as f64) * step < hi - step * 0.02).collect();
            if sweep < 0.0 {
                ks.reverse();
            }
            // Same angle, same number, whichever arc it's for.
            out.extend(ks.into_iter().map(|k| {
                let p = c + V2::from_angle(k.rem_euclid(steps as i64) as f64 * step) * r;
                [p.x, p.y]
            }));
        }
    }
    out
}

/// One shape (outlines with their holes, drawn in any direction) as clean polygons: outer loops
/// one way round, holes the other.
fn normal(cs: &[Contour]) -> Vec<Path> {
    use i_overlay::core::fill_rule::FillRule;
    use i_overlay::float::simplify::SimplifyShape;
    let p: Vec<Path> = cs.iter().filter(|c| solid(c)).map(path_of).collect();
    if p.is_empty() { vec![] } else { p.simplify_shape(FillRule::EvenOdd).into_iter().flatten().collect() }
}

fn solid(c: &Contour) -> bool {
    c.closed && c.area().abs() > 1e-9
}

fn added(paths: Vec<Path>) -> Vec<Path> {
    use i_overlay::core::fill_rule::FillRule;
    use i_overlay::float::simplify::SimplifyShape;
    if paths.is_empty() { vec![] } else { paths.simplify_shape(FillRule::NonZero).into_iter().flatten().collect() }
}

/// Union, subtract, intersect or exclude whole shapes. Each shape is its outlines together, a
/// loop inside a loop being a hole; the first is the one the others are taken from. Lines stay
/// lines and arcs stay the same arcs. Open paths aren't areas and are left out.
pub fn combine<S: AsRef<[Contour]>>(shapes: &[S], op: BoolOp) -> Vec<Contour> {
    use i_overlay::core::{fill_rule::FillRule, overlay_rule::OverlayRule};
    use i_overlay::float::single::SingleFloatOverlay;
    let Some((first, rest)) = shapes.split_first() else { return vec![] };
    let two = |a: Vec<Path>, b: Vec<Path>, rule: OverlayRule| -> Vec<Path> {
        if a.is_empty() || b.is_empty() {
            return match rule {
                OverlayRule::Intersect => vec![],
                OverlayRule::Xor if a.is_empty() => b,
                _ => a,
            };
        }
        a.overlay(&b, rule, FillRule::NonZero).into_iter().flatten().collect()
    };
    let base = normal(first.as_ref());
    let out = match op {
        BoolOp::Union => added(shapes.iter().flat_map(|s| normal(s.as_ref())).collect()),
        BoolOp::Subtract => two(base, added(rest.iter().flat_map(|s| normal(s.as_ref())).collect()), OverlayRule::Difference),
        BoolOp::Intersect => rest.iter().fold(base, |a, s| two(a, normal(s.as_ref()), OverlayRule::Intersect)),
        BoolOp::Xor => rest.iter().fold(base, |a, s| two(a, normal(s.as_ref()), OverlayRule::Xor)),
    };
    let src = Source::new(shapes.iter().flat_map(|s| s.as_ref()).filter(|c| solid(c)));
    out.iter().filter_map(|p| rebuild(p, &src)).collect()
}

/// Merge overlapping outlines (script lettering, layered art) into one clean set. A loop wholly
/// inside another is a hole in it; loops that only overlap become one.
pub fn weld(cs: &[Contour]) -> Vec<Contour> {
    let cs: Vec<Contour> = cs.iter().filter(|c| solid(c)).cloned().collect();
    let nest = nesting(&cs);
    let paths = cs
        .iter()
        .zip(&nest.depth)
        .map(|(c, d)| {
            let mut p = path_of(c);
            if c.is_ccw() != (d % 2 == 0) {
                p.reverse();
            }
            p
        })
        .collect::<Vec<Path>>();
    let src = Source::new(cs.iter());
    // Outlines count up and holes count down, so where two holes overlap it's below zero: still
    // a hole.
    use i_overlay::core::fill_rule::FillRule;
    use i_overlay::float::simplify::SimplifyShape;
    let out: Vec<Path> = if paths.is_empty() { vec![] } else { paths.simplify_shape(FillRule::Positive).into_iter().flatten().collect() };
    out.iter().filter_map(|p| rebuild(p, &src)).collect()
}

/// Turn a result polygon back into lines and arcs. None when it's a hairline left where two
/// edges all but met: nothing a torch (or a laser) could ever cut.
fn rebuild(path: &Path, src: &Source) -> Option<Contour> {
    let mut pts: Vec<V2> = Vec::with_capacity(path.len());
    for p in path {
        let p = v2(p[0], p[1]);
        if pts.last().is_none_or(|l: &V2| !l.near(p, 2e-4)) {
            pts.push(p);
        }
    }
    while pts.len() > 1 && pts[0].near(pts[pts.len() - 1], 2e-4) {
        pts.pop();
    }
    let n = pts.len();
    if n < 3 {
        return None;
    }
    let edge = |i: usize| (pts[i % n], pts[(i + 1) % n]);
    let (mut area, mut per) = (0.0, 0.0);
    for i in 0..n {
        let (a, b) = edge(i);
        area += a.cross(b) * 0.5;
        per += a.dist(b);
    }
    if area.abs() < 0.003 * per {
        return None;
    }
    // Which original each edge is a piece of.
    let mut of: Vec<Option<usize>> = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = edge(i);
        let prev = of.last().copied().flatten();
        of.push(src.find(a, b, prev));
    }
    let same = |x: Option<usize>, y: Option<usize>| match (x, y) {
        (Some(x), Some(y)) if x == y => true,
        (Some(x), Some(y)) => match (src.segs[x], src.segs[y]) {
            (Seg::Arc { c, r, .. }, Seg::Arc { c: c1, r: r1, .. }) => c.near(c1, 1e-5) && (r - r1).abs() < 1e-5,
            (Seg::Line { a, b }, Seg::Line { a: a1, b: b1 }) => {
                let d = (b - a).norm();
                [a1, b1].iter().all(|p| d.cross(*p - a).abs() < 1e-5)
            }
            _ => false,
        },
        _ => false,
    };
    // Start where one original hands over to another. A loop that's all one circle has no such
    // place: it is that circle.
    let Some(first) = (0..n).find(|&i| !same(of[(i + n - 1) % n], of[i])) else {
        if let Some(Seg::Arc { c, r, .. }) = of[0].map(|i| src.segs[i]) {
            let k = Contour::circle(c, r);
            return Some(if area > 0.0 { k } else { k.reversed() });
        }
        return Some(Contour::polyline(&pts, true));
    };
    let mut verts: Vec<Vertex> = vec![];
    let mut i = 0;
    while i < n {
        let k = (first + i) % n;
        let mut len = 1;
        while i + len < n && same(of[k], of[(k + len) % n]) {
            len += 1;
        }
        let from = src.meet(of[(k + n - 1) % n], of[k], pts[k]);
        match of[k].map(|s| src.segs[s]) {
            Some(Seg::Arc { c, r, .. }) => {
                let to = src.meet(of[(k + len - 1) % n], of[(k + len) % n], pts[(k + len) % n]);
                // The turn, added up edge by edge so it's right past half a circle too.
                let ang = |p: V2| (p - c).angle();
                let turn: f64 = (0..len).map(|j| edge(k + j)).map(|(a, b)| crate::geom::wrap_pi(ang(b) - ang(a))).sum();
                let exact = crate::geom::wrap_pi(ang(to) - ang(from));
                let sweep = exact + TAU * ((turn - exact) / TAU).round();
                let pieces = if sweep.abs() > PI + 1e-6 { 2 } else { 1 };
                let b = (sweep / pieces as f64 / 4.0).tan();
                verts.push(Vertex { p: from, b });
                if pieces == 2 {
                    verts.push(Vertex { p: c + V2::from_angle(ang(from) + sweep / 2.0) * r, b });
                }
            }
            _ => {
                verts.push(Vertex { p: from, b: 0.0 });
                // Edges nothing was found for keep their own points.
                if of[k].is_none() {
                    verts.extend((1..len).map(|j| Vertex { p: pts[(k + j) % n], b: 0.0 }));
                }
            }
        }
        i += len;
    }
    let mut c = Contour::new(verts, true);
    c.cleanup(1e-6);
    (c.verts.len() >= 2 && c.area().abs() > 1e-9).then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sq(x: f64, y: f64, w: f64, h: f64) -> Contour {
        Contour::rect(v2(x, y), v2(x + w, y + h))
    }
    fn arcs(cs: &[Contour]) -> usize {
        cs.iter().flat_map(|c| &c.verts).filter(|v| v.b != 0.0).count()
    }

    #[test]
    fn net_area_ignores_drawing_direction() {
        let a = Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0));
        let b = Contour::rect(v2(20.0, 0.0), v2(30.0, 10.0)).reversed();
        let hole = Contour::rect(v2(2.0, 2.0), v2(4.0, 4.0));
        assert!((net_area(&[a, b, hole]) - 196.0).abs() < 1e-9);
    }

    #[test]
    fn plain_booleans_are_exact() {
        let (a, b) = ([sq(0.0, 0.0, 10.0, 10.0)], [sq(5.0, 5.0, 10.0, 10.0)]);
        for (op, want, loops) in [(BoolOp::Union, 175.0, 1), (BoolOp::Subtract, 75.0, 1), (BoolOp::Intersect, 25.0, 1), (BoolOp::Xor, 150.0, 2)] {
            let r = combine(&[&a[..], &b[..]], op);
            assert_eq!(r.len(), loops, "{op:?}");
            assert!((net_area(&r) - want).abs() < 1e-3, "{op:?} {}", net_area(&r));
        }
        // Drawing direction doesn't matter.
        let r = combine(&[&[a[0].reversed()][..], &b[..]], BoolOp::Subtract);
        assert!((net_area(&r) - 75.0).abs() < 1e-3);
    }

    #[test]
    fn arcs_stay_the_same_arcs() {
        // A bite out of a plate edge.
        let r = combine(&[&[sq(0.0, 0.0, 100.0, 50.0)][..], &[Contour::circle(v2(50.0, 50.0), 20.0)][..]], BoolOp::Subtract);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].verts.len(), 6, "{:?}", r[0].verts);
        let arc = r[0].segs().find(|s| matches!(s, Seg::Arc { .. })).unwrap();
        let Seg::Arc { c, r: rad, sweep, .. } = arc else { unreachable!() };
        assert!(c.near(v2(50.0, 50.0), 1e-6) && (rad - 20.0).abs() < 1e-6 && (sweep.abs() - PI).abs() < 1e-6);
        assert!((net_area(&r) - (5000.0 - PI * 200.0)).abs() < 1e-3);
        // More than half a circle left.
        let r = combine(&[&[Contour::circle(v2(0.0, 0.0), 20.0)][..], &[sq(15.0, -30.0, 30.0, 60.0)][..]], BoolOp::Subtract);
        assert_eq!((r.len(), arcs(&r), r[0].verts.len()), (1, 2, 3), "{:?}", r[0].verts);
        let h = (400.0f64 - 225.0).sqrt();
        let want = PI * 400.0 - (400.0 * (0.75f64).acos() - 15.0 * h);
        assert!((net_area(&r) - want).abs() < 1e-3, "{} {want}", net_area(&r));
    }

    #[test]
    fn untouched_circles_come_back_as_circles() {
        let holes = Contour::circle(v2(30.0, 30.0), 7.3);
        let r = combine(&[&[sq(0.0, 0.0, 100.0, 100.0), holes.clone()][..], &[sq(90.0, 10.0, 40.0, 10.0)][..]], BoolOp::Union);
        assert_eq!(r.len(), 2);
        let k = r.iter().find(|c| c.verts.len() == 2).expect("the hole is still a circle");
        assert!(same_outline(k, &holes));
    }

    #[test]
    fn shared_edges_leave_nothing_behind() {
        // Two halves of a plate that share a curved edge fit together with no seam.
        let disc = [Contour::circle(v2(0.0, 0.0), 25.0)];
        let block = [sq(-40.0, -40.0, 80.0, 80.0)];
        let ring = combine(&[&block[..], &disc[..]], BoolOp::Subtract);
        assert_eq!(ring.len(), 2);
        // The same circle, drawn from another start.
        let turned = [disc[0].transformed(&crate::geom::Xform::rotate(0.7))];
        let whole = combine(&[&ring[..], &turned[..]], BoolOp::Union);
        assert_eq!((whole.len(), whole[0].verts.len()), (1, 4), "{whole:?}");
        assert!(combine(&[&disc[..], &turned[..]], BoolOp::Subtract).is_empty());
        assert!(combine(&[&disc[..], &turned[..]], BoolOp::Xor).is_empty());
    }

    #[test]
    fn a_shape_filling_a_hole_only_fills_what_it_covers() {
        let washer = [Contour::circle(v2(0.0, 0.0), 30.0), Contour::circle(v2(0.0, 0.0), 10.0)];
        let bar = [sq(-20.0, -2.0, 40.0, 4.0)];
        let r = combine(&[&washer[..], &bar[..]], BoolOp::Union);
        assert_eq!(r.len(), 3, "an outside and two half-moons");
        let r = combine(&[&washer[..], &washer[1..]], BoolOp::Intersect);
        assert!(r.is_empty(), "the hole has no metal: {r:?}");
    }

    #[test]
    fn random_shapes_agree_with_counting_points() {
        // A cheap random number, so a failure is the same every time.
        let mut s = 12345u64;
        let mut rnd = |lo: f64, hi: f64| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            lo + (hi - lo) * ((s >> 33) as f64 / (1u64 << 31) as f64)
        };
        for round in 0..60 {
            let mut shapes: Vec<Vec<Contour>> = vec![];
            for _ in 0..4 {
                let c = v2(rnd(0.0, 60.0), rnd(0.0, 60.0));
                let r = rnd(8.0, 25.0);
                shapes.push(match rnd(0.0, 4.0) as usize {
                    0 => vec![Contour::circle(c, r), Contour::circle(c, r * 0.5)],
                    1 => vec![Contour::rounded_rect(c - v2(r, r * 0.6), c + v2(r, r * 0.6), r * 0.3)],
                    2 => vec![Contour::slot(c, c + v2(rnd(-20.0, 20.0), rnd(-20.0, 20.0)), r * 0.4)],
                    _ => vec![Contour::star(c, r, r * 0.4, 5, rnd(0.0, 3.0))],
                });
            }
            let polys: Vec<Vec<Vec<V2>>> = shapes.iter().map(|s| s.iter().map(|c| c.flatten(0.001)).collect()).collect();
            let inside = |k: usize, p: V2| polys[k].iter().filter(|q| point_in_poly(q, p)).count() % 2 == 1;
            for op in [BoolOp::Union, BoolOp::Subtract, BoolOp::Intersect, BoolOp::Xor] {
                let out = combine(&shapes, op);
                let flat: Vec<Vec<V2>> = out.iter().map(|c| c.flatten(0.001)).collect();
                for _ in 0..200 {
                    let p = v2(rnd(-30.0, 90.0), rnd(-30.0, 90.0));
                    if shapes.iter().flatten().any(|c| c.distance(p) < 0.02) {
                        continue;
                    }
                    let v: Vec<bool> = (0..4).map(|k| inside(k, p)).collect();
                    let want = match op {
                        BoolOp::Union => v.iter().any(|x| *x),
                        BoolOp::Subtract => v[0] && !v[1..].iter().any(|x| *x),
                        BoolOp::Intersect => v.iter().all(|x| *x),
                        BoolOp::Xor => v.iter().filter(|x| **x).count() % 2 == 1,
                    };
                    let got = flat.iter().filter(|q| point_in_poly(q, p)).count() % 2 == 1;
                    assert_eq!(got, want, "round {round} {op:?} at {p:?}");
                }
                for c in &out {
                    for sg in c.segs() {
                        let m = sg.at(0.5);
                        assert!(shapes.iter().flatten().any(|c| c.distance(m) < 1e-3), "round {round} {op:?}: an edge at {m:?} isn't on any original (off by {})", shapes.iter().flatten().map(|c| c.distance(m)).fold(f64::INFINITY, f64::min));
                    }
                }
            }
        }
    }

    /// Area covered by two circles together.
    fn both(r0: f64, r1: f64, d: f64) -> f64 {
        let a = ((d * d + r0 * r0 - r1 * r1) / (2.0 * d * r0)).acos();
        let b = ((d * d + r1 * r1 - r0 * r0) / (2.0 * d * r1)).acos();
        let lens = r0 * r0 * (a - (2.0 * a).sin() / 2.0) + r1 * r1 * (b - (2.0 * b).sin() / 2.0);
        PI * (r0 * r0 + r1 * r1) - lens
    }

    #[test]
    fn a_circle_poking_out_of_another_is_no_hole_in_it() {
        // Its box is inside the big one's box, and so is most of its outline.
        let big = Contour::circle(v2(0.0, 0.0), 76.2);
        let want = both(76.2, 38.1, 34.925 * 2f64.sqrt());
        for (x, y) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
            let small = Contour::circle(v2(34.925 * x, 34.925 * y), 38.1);
            assert_eq!(nesting(&[big.clone(), small.clone()]).depth, [0, 0], "{x} {y}");
            let w = weld(&[big.clone(), small]);
            assert_eq!(w.len(), 1, "{x} {y}");
            assert!((net_area(&w) - want).abs() < 1.0, "{x} {y}: {} {want}", net_area(&w));
        }
        // One that only touches the edge from inside, or sticks out by a hair, is still a hole.
        for r in [38.1, 38.12] {
            assert_eq!(nesting(&[big.clone(), Contour::circle(v2(26.94, 26.94), r)]).depth, [0, 1], "{r}");
        }
    }

    #[test]
    fn overlapping_holes_weld_into_one_hole() {
        let cs = [sq(0.0, 0.0, 200.0, 100.0), Contour::circle(v2(80.0, 50.0), 20.0), Contour::circle(v2(105.0, 50.0), 20.0)];
        let w = weld(&cs);
        assert_eq!(w.len(), 2);
        assert!((net_area(&w) - (20000.0 - both(20.0, 20.0, 25.0))).abs() < 1.0, "{}", net_area(&w));
    }

    #[test]
    fn only_crossing_outlines_are_merged() {
        // A ring of circles: one outline and the gap left in the middle.
        let ring: Vec<Contour> = (0..6).map(|i| Contour::circle(V2::from_angle(i as f64 * TAU / 6.0) * 40.0, 22.0)).collect();
        let m = merge_crossing(&ring);
        assert_eq!(nesting(&m).depth.iter().fold([0, 0], |mut a, d| { a[*d] += 1; a }), [1, 1]);
        // Holes in a plate stay just as they were drawn, the crossing pair becomes one hole.
        let plate = [sq(0.0, 0.0, 200.0, 100.0), Contour::circle(v2(30.0, 50.0), 10.0), Contour::circle(v2(100.0, 50.0), 20.0), Contour::circle(v2(125.0, 50.0), 20.0)];
        let m = merge_crossing(&plate);
        assert_eq!(m.len(), 3);
        assert!(m[..2] == plate[..2]);
        assert_eq!(nesting(&m).depth, [0, 1, 1]);
    }

    #[test]
    fn nesting_depths_and_copies() {
        let cs = [sq(0.0, 0.0, 100.0, 100.0), sq(10.0, 10.0, 80.0, 80.0), sq(20.0, 20.0, 10.0, 10.0), sq(200.0, 0.0, 10.0, 10.0), sq(10.0, 10.0, 80.0, 80.0).reversed()];
        let n = nesting(&cs);
        assert_eq!(n.parent[1], Some(0));
        assert_eq!((n.depth[0], n.depth[1], n.depth[2], n.depth[3]), (0, 1, 2, 0));
        assert_eq!(n.root(2), 0);
        assert_eq!(duplicates(&cs), vec![None, None, None, None, Some(1)]);
        // A mirror image in the same box isn't a copy.
        let l = Contour::polyline(&[v2(0.0, 0.0), v2(10.0, 0.0), v2(10.0, 3.0), v2(3.0, 3.0), v2(3.0, 10.0), v2(0.0, 10.0)], true);
        let m = l.transformed(&crate::geom::Xform::about(v2(5.0, 5.0), crate::geom::Xform::scale(-1.0, 1.0)));
        assert!(!same_outline(&l, &m));
    }

    #[test]
    fn the_index_finds_everything_a_full_search_does() {
        let mut boxes = vec![BBox::from_pts(v2(-500.0, -500.0), v2(500.0, 500.0)), BBox::EMPTY];
        for k in 0..400 {
            let p = v2((k * 37 % 211) as f64 * 4.0 - 400.0, (k * 53 % 197) as f64 * 4.0 - 400.0);
            boxes.push(BBox::from_pts(p, p + v2(1.0 + (k % 9) as f64, 1.0 + (k % 5) as f64)));
        }
        let ix = BoxIndex::new(boxes.clone());
        for q in [BBox::from_pts(v2(0.0, 0.0), v2(30.0, 30.0)), BBox::from_pts(v2(-400.0, 10.0), v2(400.0, 12.0)), BBox::from_pts(v2(5.0, 5.0), v2(5.0, 5.0)), BBox::from_pts(v2(900.0, 0.0), v2(910.0, 5.0))] {
            let want: Vec<usize> = (0..boxes.len()).filter(|&i| !boxes[i].is_empty() && boxes[i].intersects(&q)).collect();
            assert_eq!(ix.touching(&q), want);
        }
    }
}
