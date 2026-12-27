//! True-shape raster nesting: parts (outer loop + everything inside it) are rasterised at several
//! rotations and dropped bottom-left onto the sheet. Small parts can land inside the holes of big
//! ones.

use crate::doc::{Document, Id};
use crate::geom::{BBox, Contour, V2, Xform, offset_outward, v2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NestOpts {
    /// Gap between parts (mm). Kerf is added on top.
    pub spacing: f64,
    /// Gap to the sheet edge (mm).
    pub margin: f64,
    /// Rotation step in degrees (90 = 0/90/180/270; 0 = no rotation).
    pub rotation_step: f64,
    /// Grid cell size (mm). 0 = automatic.
    pub cell: f64,
    /// Allow parts inside holes of other parts.
    pub fill_holes: bool,
    /// Which way parts pack: Left leaves the leftover as a clean strip on the right (best for
    /// remnants), Bottom leaves it along the top.
    pub gravity: Gravity,
    /// Try several part orders and keep the tightest result (slower, usually better).
    pub thorough: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gravity {
    Left,
    Bottom,
}

impl Default for NestOpts {
    fn default() -> Self {
        NestOpts { spacing: 0.25 * 25.4, margin: 0.25 * 25.4, rotation_step: 90.0, cell: 0.0, fill_holes: true, gravity: Gravity::Left, thorough: true }
    }
}

#[derive(Clone, Debug)]
pub struct Part {
    pub entities: Vec<Id>,
    pub outer: Contour,
    pub holes: Vec<Contour>,
    /// Loops deeper inside the holes (a part or island sitting in a hole, and holes in those):
    /// (loop, solid?). They move with the part, and nothing may be nested on top of them.
    pub islands: Vec<(Contour, bool)>,
    pub area: f64,
}

#[derive(Debug, Default)]
pub struct NestResult {
    pub placed: Vec<(Vec<Id>, Xform)>,
    pub unplaced: Vec<Vec<Id>>,
    pub utilisation: f64,
    /// How far along the gravity direction the parts reach (mm, from the sheet edge, plus one
    /// spacing): the rest of the sheet is a clean remnant.
    pub extent: f64,
}

/// Find parts among the given entities: each top-level closed loop and everything inside it.
pub fn find_parts(doc: &Document, ids: &[Id]) -> Vec<Part> {
    struct L {
        ent: Id,
        c: Contour,
        bb: BBox,
        area: f64,
    }
    let mut loops: Vec<L> = vec![];
    let mut loose: Vec<(Id, BBox, bool)> = vec![];
    let wanted: std::collections::HashSet<Id> = ids.iter().copied().collect();
    for e in doc.entities.iter().filter(|e| wanted.contains(&e.id)) {
        // Shapes on reference layers (a title-block frame, bend lines) are never parts: they
        // ride along with the part they sit on instead of swallowing the whole job.
        let cut_layer = doc.layer(e.layer).is_none_or(|l| l.cut);
        let mut any = false;
        for c in &e.contours {
            if cut_layer && c.closed && c.area().abs() > 1e-6 {
                loops.push(L { ent: e.id, c: c.clone(), bb: c.bbox(), area: c.area().abs() });
                any = true;
            }
        }
        if !any {
            loose.push((e.id, e.bbox(), cut_layer));
        }
    }
    loops.sort_by(|a, b| b.area.total_cmp(&a.area));
    let mut parent: Vec<Option<usize>> = vec![None; loops.len()];
    // A loop drawn exactly on top of another (stacked DXF copies, paste in place) is the same
    // part, not a hole in it: it rides along with the one it copies.
    let mut dup_of: Vec<Option<usize>> = vec![None; loops.len()];
    let near = crate::region::BoxIndex::new(loops.iter().map(|l| l.bb).collect());
    for i in 0..loops.len() {
        // (Only what's over the same corner: a perforated panel has thousands of alike holes.)
        for j in near.touching(&BBox { min: loops[i].bb.min, max: loops[i].bb.min }.expand(0.05)).into_iter().rev().filter(|&j| j < i) {
            let (a, b) = (&loops[j], &loops[i]);
            if (a.area - b.area).abs() <= 0.005 * a.area && a.bb.min.near(b.bb.min, 0.05) && a.bb.max.near(b.bb.max, 0.05) {
                dup_of[i] = Some(dup_of[j].unwrap_or(j));
                break;
            }
        }
    }
    // What's inside what, by the same rule as the cutting: a part laid half over another is not
    // a hole in it, and nesting takes the two apart.
    let own: Vec<usize> = (0..loops.len()).filter(|&i| dup_of[i].is_none()).collect();
    let inside = crate::region::nesting(&own.iter().map(|&i| &loops[i].c).collect::<Vec<_>>());
    for (k, &i) in own.iter().enumerate() {
        parent[i] = inside.parent[k].map(|p| own[p]);
    }
    let root = |mut i: usize| {
        while let Some(p) = parent[i] {
            i = p;
        }
        i
    };
    let mut parts: Vec<Part> = vec![];
    let mut part_of_root: std::collections::HashMap<usize, usize> = Default::default();
    for i in 0..loops.len() {
        if let Some(j) = dup_of[i] {
            // Same part as the loop it copies: just come along.
            let r = root(j);
            let pi = *part_of_root.entry(r).or_insert_with(|| {
                parts.push(Part { entities: vec![], outer: loops[r].c.clone(), holes: vec![], islands: vec![], area: loops[r].area });
                parts.len() - 1
            });
            if !parts[pi].entities.contains(&loops[i].ent) {
                parts[pi].entities.push(loops[i].ent);
            }
            continue;
        }
        let r = root(i);
        let pi = *part_of_root.entry(r).or_insert_with(|| {
            parts.push(Part { entities: vec![], outer: loops[r].c.clone(), holes: vec![], islands: vec![], area: loops[r].area });
            parts.len() - 1
        });
        if !parts[pi].entities.contains(&loops[i].ent) {
            parts[pi].entities.push(loops[i].ent);
        }
        if parent[i] == Some(r) {
            parts[pi].holes.push(loops[i].c.clone());
        } else if i != r {
            let mut depth = 0;
            let mut k = i;
            while let Some(p) = parent[k] {
                depth += 1;
                k = p;
            }
            parts[pi].islands.push((loops[i].c.clone(), depth % 2 == 0));
        }
    }
    // Parts that share an entity (multi-contour text etc.) are one part: an entity can only be
    // moved once. Merged until nothing shares (A–AB–B chains included).
    let mut same_as: Vec<usize> = (0..parts.len()).collect();
    fn first(same_as: &mut [usize], mut i: usize) -> usize {
        while same_as[i] != i {
            same_as[i] = same_as[same_as[i]];
            i = same_as[i];
        }
        i
    }
    let mut owner: std::collections::HashMap<Id, usize> = Default::default();
    for (i, p) in parts.iter().enumerate() {
        for e in &p.entities {
            let j = *owner.entry(*e).or_insert(i);
            let (a, b) = (first(&mut same_as, i), first(&mut same_as, j));
            same_as[a.max(b)] = a.min(b);
        }
    }
    let mut merged: Vec<Part> = vec![];
    let mut place: Vec<usize> = vec![0; parts.len()];
    for (i, p) in parts.into_iter().enumerate() {
        let r = first(&mut same_as, i);
        if r == i {
            place[i] = merged.len();
            merged.push(p);
            continue;
        }
        let m = &mut merged[place[r]];
        for e in p.entities {
            if !m.entities.contains(&e) {
                m.entities.push(e);
            }
        }
        // Two separate solid pieces of one shape (e.g. letters of one text): block their
        // combined box. Recording the second piece as a hole would let other parts be nested
        // on top of it.
        m.area += p.area;
        let bb = m.outer.bbox().union(&p.outer.bbox());
        m.holes.clear();
        m.islands.clear();
        m.outer = Contour::rect(bb.min, bb.max);
    }
    // Loose open paths (and reference shapes) go with the smallest part they sit inside; one
    // that's inside no part is a part of its own (its box), so it's moved and avoided too.
    for (id, bb, cut_layer) in loose {
        if bb.is_empty() {
            continue;
        }
        let c = bb.center();
        let host = merged
            .iter_mut()
            .filter(|p| p.outer.bbox().contains_box(&bb) && p.outer.contains(c))
            .min_by(|a, b| a.area.total_cmp(&b.area));
        match host {
            Some(p) => p.entities.push(id),
            // A reference shape on its own (a title frame) isn't cut: leave it where it is.
            None if !cut_layer => {}
            None => {
                let r = Contour::rect(bb.min, v2(bb.max.x.max(bb.min.x + 0.5), bb.max.y.max(bb.min.y + 0.5)));
                merged.push(Part { entities: vec![id], area: r.area().abs(), outer: r, holes: vec![], islands: vec![] });
            }
        }
    }
    merged
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Mask {
    w: usize,
    h: usize,
    words: usize,
    rows: Vec<u64>,
}

impl Mask {
    fn new(w: usize, h: usize) -> Mask {
        let words = w.div_ceil(64).max(1);
        Mask { w, h, words, rows: vec![0; words * h.max(1)] }
    }
    fn set(&mut self, x: usize, y: usize) {
        self.rows[y * self.words + x / 64] |= 1u64 << (x % 64);
    }
    fn row(&self, y: usize) -> &[u64] {
        &self.rows[y * self.words..(y + 1) * self.words]
    }
}

/// Rasterise loops (even-odd) into a mask. `org` is the world position of cell (0,0)'s corner.
fn rasterize(loops: &[Vec<V2>], org: V2, cell: f64, w: usize, h: usize) -> Mask {
    let mut m = Mask::new(w, h);
    let mut xs: Vec<f64> = vec![];
    for y in 0..h {
        let cy = org.y + (y as f64 + 0.5) * cell;
        xs.clear();
        for poly in loops {
            for k in 0..poly.len() {
                let a = poly[k];
                let b = poly[(k + 1) % poly.len()];
                if (a.y > cy) != (b.y > cy) {
                    xs.push(a.x + (cy - a.y) * (b.x - a.x) / (b.y - a.y));
                }
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks(2) {
            if pair.len() < 2 {
                break;
            }
            let x0 = ((pair[0] - org.x) / cell - 0.5).ceil().max(0.0) as usize;
            let x1 = ((pair[1] - org.x) / cell - 0.5).floor();
            if x1 < 0.0 {
                continue;
            }
            let x1 = (x1 as usize).min(w.saturating_sub(1));
            for x in x0..=x1 {
                if x < w {
                    m.set(x, y);
                }
            }
        }
    }
    m
}

/// Does `part` placed with its cell (0,0) at (px, py) overlap `sheet`?
fn collides(sheet: &Mask, part: &Mask, px: usize, py: usize) -> bool {
    if px + part.w > sheet.w || py + part.h > sheet.h {
        return true;
    }
    let shift = px % 64;
    let base = px / 64;
    for y in 0..part.h {
        let srow = sheet.row(py + y);
        let prow = part.row(y);
        for (k, &pw) in prow.iter().enumerate() {
            if pw == 0 {
                continue;
            }
            let lo = pw << shift;
            if base + k < sheet.words && srow[base + k] & lo != 0 {
                return true;
            }
            if shift != 0 {
                let hi = pw >> (64 - shift);
                if hi != 0 && base + k + 1 < sheet.words && srow[base + k + 1] & hi != 0 {
                    return true;
                }
            }
        }
    }
    false
}

fn stamp(sheet: &mut Mask, part: &Mask, px: usize, py: usize) {
    let shift = px % 64;
    let base = px / 64;
    for y in 0..part.h {
        let words = sheet.words;
        for k in 0..part.words {
            let pw = part.rows[y * part.words + k];
            if pw == 0 {
                continue;
            }
            let idx = (py + y) * words + base + k;
            if base + k < words {
                sheet.rows[idx] |= pw << shift;
            }
            if shift != 0 && base + k + 1 < words {
                sheet.rows[idx + 1] |= pw >> (64 - shift);
            }
        }
    }
}

/// One rasterised orientation of a part.
struct Shape {
    rot: f64,
    mask: Mask,
    bbmin: V2,
    /// Centre of mass of the mask (cells from its corner). Placing by the centre of mass rather
    /// than the corner makes odd shapes (triangles, L-brackets) turn to interlock.
    com: (f64, f64),
}

/// Rasterise every part at every rotation once (the expensive bit), shared by all orders tried.
fn part_shapes(part: &Part, rotations: &[f64], grow: f64, cell: f64, fill_holes: bool, gw: usize, gh: usize) -> Vec<Shape> {
    let c0 = part.outer.bbox().center();
    let mut out = vec![];
    for &rot in rotations {
        let xf = Xform::rotate(rot).then_after(&Xform::translate(-c0));
        let outer = part.outer.transformed(&xf);
        let Some(grown) = offset_outward(&outer, grow).into_iter().max_by(|a, b| a.area().abs().total_cmp(&b.area().abs())) else { continue };
        let mut loops = vec![grown.flatten(cell * 0.25)];
        if fill_holes {
            for h in &part.holes {
                for s in offset_outward(&h.transformed(&xf), -grow) {
                    loops.push(s.flatten(cell * 0.25));
                }
            }
            for (c, solid) in &part.islands {
                for s in offset_outward(&c.transformed(&xf), if *solid { grow } else { -grow }) {
                    loops.push(s.flatten(cell * 0.25));
                }
            }
        }
        let bb = grown.bbox();
        let w = (bb.w() / cell).ceil() as usize + 1;
        let h = (bb.h() / cell).ceil() as usize + 1;
        if w > gw || h > gh {
            continue;
        }
        let mask = rasterize(&loops, bb.min, cell, w, h);
        let com = com_of(&mask);
        out.push(Shape { rot, mask, bbmin: bb.min, com });
    }
    out
}

/// The sheet's own shape as blocked cells (for remnants that aren't rectangles).
fn sheet_mask(doc: &Document, opts: &NestOpts, cell: f64, gw: usize, gh: usize) -> Mask {
    let mut m = Mask::new(gw, gh);
    if let Some(outline) = &doc.sheet.outline {
        // Allowed = inside the outline shrunk by the margin; everything else is blocked.
        let inner: Vec<Vec<V2>> = offset_outward(outline, -opts.margin).iter().map(|c| c.flatten(cell * 0.25)).collect();
        let allowed = rasterize(&inner, v2(opts.margin, opts.margin), cell, gw, gh);
        for i in 0..m.rows.len() {
            m.rows[i] = !allowed.rows[i];
        }
        // Clear the padding bits past the last column.
        let extra = m.words * 64 - gw;
        if extra > 0 {
            let keep = u64::MAX >> extra;
            for y in 0..gh {
                m.rows[y * m.words + m.words - 1] &= keep;
            }
        }
    }
    m
}

fn com_of(mask: &Mask) -> (f64, f64) {
    let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
    for y in 0..mask.h {
        for x in 0..mask.w {
            if mask.rows[y * mask.words + x / 64] >> (x % 64) & 1 == 1 {
                sx += x as f64;
                sy += y as f64;
                n += 1.0;
            }
        }
    }
    if n > 0.0 { (sx / n, sy / n) } else { (mask.w as f64 / 2.0, mask.h as f64 / 2.0) }
}

/// One way to place a unit: its mask plus where each member part sits inside it.
struct UnitShape {
    mask: Mask,
    com: (f64, f64),
    /// (part index, that part's shape index, mask offset x, y in cells)
    members: Vec<(usize, usize, usize, usize)>,
}

/// What the nester moves as one piece: a single part, or two identical parts interlocked
/// (one turned 180°), which is how triangles, L-brackets and wedges pack tightly.
struct Unit {
    parts: Vec<usize>,
    shapes: Vec<UnitShape>,
    area: f64,
    w: f64,
    h: f64,
}

fn single_unit(pi: usize, part: &Part, shapes: &[Shape]) -> Unit {
    let bb = part.outer.bbox();
    Unit {
        parts: vec![pi],
        shapes: shapes.iter().enumerate().map(|(si, sh)| UnitShape { mask: sh.mask.clone(), com: sh.com, members: vec![(pi, si, 0, 0)] }).collect(),
        area: part.area,
        w: bb.w(),
        h: bb.h(),
    }
}

/// Tightest spot for `b` next to `a` (smallest combined bounding box). Returns the union mask and
/// the offsets of a and b inside it.
fn pair_masks(a: &Mask, b: &Mask) -> Option<(Mask, (usize, usize), (usize, usize))> {
    let (cw, ch) = (a.w + 2 * b.w, a.h + 2 * b.h);
    let mut canvas = Mask::new(cw, ch);
    stamp(&mut canvas, a, b.w, b.h);
    let mut best: Option<(usize, usize, isize, isize)> = None; // (area, max side, dx, dy)
    for dy in -(b.h as isize - 1)..=(a.h as isize - 1) {
        for dx in -(b.w as isize - 1)..=(a.w as isize - 1) {
            let uw = (a.w as isize).max(dx + b.w as isize) - dx.min(0);
            let uh = (a.h as isize).max(dy + b.h as isize) - dy.min(0);
            let area = (uw * uh) as usize;
            let side = uw.max(uh) as usize;
            if best.is_some_and(|bb| (area, side) >= (bb.0, bb.1)) {
                continue;
            }
            if !collides(&canvas, b, (b.w as isize + dx) as usize, (b.h as isize + dy) as usize) {
                best = Some((area, side, dx, dy));
            }
        }
    }
    let (_, _, dx, dy) = best?;
    let oa = ((-dx).max(0) as usize, (-dy).max(0) as usize);
    let ob = (dx.max(0) as usize, dy.max(0) as usize);
    let uw = (oa.0 + a.w).max(ob.0 + b.w);
    let uh = (oa.1 + a.h).max(ob.1 + b.h);
    let mut m = Mask::new(uw, uh);
    stamp(&mut m, a, oa.0, oa.1);
    stamp(&mut m, b, ob.0, ob.1);
    Some((m, oa, ob))
}

/// Pair up identical parts that pack badly on their own. None if nothing was worth pairing.
fn paired_units(parts: &[Part], shapes: &[Vec<Shape>], gw: usize, gh: usize) -> Option<Vec<Unit>> {
    use std::f64::consts::{PI, TAU};
    // Same geometry ⇒ same signature (copies, or the same part drawn twice).
    let sig = |p: &Part| {
        let bb = p.outer.bbox();
        ((p.area * 10.0).round() as i64, (bb.w() * 10.0).round() as i64, (bb.h() * 10.0).round() as i64, p.holes.len())
    };
    // The signature only narrows it down: a mirrored copy (left/right brackets) has the same
    // area and box. Members must also have the same rasters at every rotation, since the pair
    // is built from the first member's shape and the rotation indices are shared.
    let same_shape = |a: usize, b: usize| {
        shapes[a].len() == shapes[b].len()
            && shapes[a].iter().zip(&shapes[b]).all(|(x, y)| {
                if (x.rot - y.rot).abs() > 1e-9 || x.mask.w != y.mask.w || x.mask.h != y.mask.h {
                    return false;
                }
                let diff: u32 = x.mask.rows.iter().zip(&y.mask.rows).map(|(p, q)| (p ^ q).count_ones()).sum();
                let set: u32 = x.mask.rows.iter().map(|p| p.count_ones()).sum();
                diff <= (set / 100).max(2)
            })
    };
    let mut groups: Vec<((i64, i64, i64, usize), Vec<usize>)> = vec![];
    for (i, p) in parts.iter().enumerate() {
        let s = sig(p);
        match groups.iter_mut().find(|g| g.0 == s && same_shape(g.1[0], i)) {
            Some(g) => g.1.push(i),
            None => groups.push((s, vec![i])),
        }
    }
    let mut units = vec![];
    let mut any = false;
    for (_, members) in groups {
        let p0 = members[0];
        let bb = parts[p0].outer.bbox();
        let fill = parts[p0].area / (bb.w() * bb.h()).max(1e-9);
        let mut pair_shapes: Vec<(Mask, (usize, usize), usize, (usize, usize), usize)> = vec![];
        if members.len() >= 2 && fill < 0.8 {
            for (si, a) in shapes[p0].iter().enumerate() {
                let want = (a.rot + PI).rem_euclid(TAU);
                let Some(sj) = shapes[p0].iter().position(|b| ((b.rot.rem_euclid(TAU) - want).abs() < 1e-6) || ((b.rot.rem_euclid(TAU) - want).abs() - TAU).abs() < 1e-6) else { continue };
                if let Some((m, oa, ob)) = pair_masks(&a.mask, &shapes[p0][sj].mask) {
                    // Only worth it if the pair is clearly smaller than two separate boxes.
                    let single = (a.mask.w * a.mask.h) as f64;
                    if ((m.w * m.h) as f64) < 1.8 * single && m.w <= gw && m.h <= gh {
                        pair_shapes.push((m, oa, si, ob, sj));
                    }
                }
            }
        }
        if pair_shapes.is_empty() {
            units.extend(members.iter().map(|&pi| single_unit(pi, &parts[pi], &shapes[pi])));
            continue;
        }
        any = true;
        let mut it = members.chunks(2);
        for ch in &mut it {
            if ch.len() == 2 {
                let (pa, pb) = (ch[0], ch[1]);
                let shp: Vec<UnitShape> = pair_shapes
                    .iter()
                    .map(|(m, oa, si, ob, sj)| UnitShape { mask: m.clone(), com: com_of(m), members: vec![(pa, *si, oa.0, oa.1), (pb, *sj, ob.0, ob.1)] })
                    .collect();
                let (w, h) = (bb.w().max(bb.h()) * 1.2, bb.w().min(bb.h()) * 1.2);
                units.push(Unit { parts: vec![pa, pb], shapes: shp, area: parts[pa].area + parts[pb].area, w, h });
            } else {
                units.push(single_unit(ch[0], &parts[ch[0]], &shapes[ch[0]]));
            }
        }
    }
    any.then_some(units)
}

/// Place units in `order` greedily. Returns placements (unit, shape, x, y), unplaced units and
/// the extent used along the gravity axis (cells).
fn place_in_order(units: &[Unit], order: &[usize], base: &Mask, gravity: Gravity) -> (Vec<(usize, usize, usize, usize)>, Vec<usize>, usize) {
    let mut sheet = base.clone();
    let (gw, gh) = (sheet.w, sheet.h);
    let mut placed = vec![];
    let mut unplaced = vec![];
    let mut extent = 0usize;
    // The sheet only fills up: where a shape didn't fit before, a copy of it doesn't fit now. So
    // each shape's search carries on from where the last one like it ended.
    let mut tried: std::collections::HashMap<&Mask, usize> = Default::default();
    for &ui in order {
        let mut best: Option<(usize, usize, usize, f64)> = None; // (shape, x, y, score)
        for (si, sh) in units[ui].shapes.iter().enumerate() {
            let (w, h) = (sh.mask.w, sh.mask.h);
            if w > gw || h > gh {
                continue;
            }
            // Score = where the centre of mass lands along the gravity axis (then across it).
            let (along, across) = match gravity {
                Gravity::Left => (sh.com.0, sh.com.1),
                Gravity::Bottom => (sh.com.1, sh.com.0),
            };
            let limit = best.map(|b| (b.3 - along).floor().max(0.0) as usize).unwrap_or(usize::MAX);
            // Places in the order they're tried: up each column and on to the next (or along the rows).
            let (lines, per_line) = match gravity {
                Gravity::Left => (gw - w + 1, gh - h + 1),
                Gravity::Bottom => (gh - h + 1, gw - w + 1),
            };
            let place = |k: usize| match gravity {
                Gravity::Left => (k / per_line, k % per_line),
                Gravity::Bottom => (k % per_line, k / per_line),
            };
            let from = tried.entry(&sh.mask).or_insert(0);
            let end = limit.saturating_add(1).min(lines) * per_line;
            let found = (*from..end).find(|&k| {
                let (x, y) = place(k);
                !collides(&sheet, &sh.mask, x, y)
            });
            *from = found.unwrap_or(end.max(*from));
            let found = found.map(place);
            if let Some((x, y)) = found {
                let (a, c) = match gravity {
                    Gravity::Left => (x as f64, y as f64),
                    Gravity::Bottom => (y as f64, x as f64),
                };
                let score = a + along + (c + across) * 1e-3;
                if best.is_none_or(|b| score < b.3) {
                    best = Some((si, x, y, score));
                }
            }
        }
        match best {
            Some((si, x, y, _)) => {
                let m = &units[ui].shapes[si].mask;
                stamp(&mut sheet, m, x, y);
                extent = extent.max(match gravity {
                    Gravity::Left => x + m.w,
                    Gravity::Bottom => y + m.h,
                });
                placed.push((ui, si, x, y));
            }
            None => unplaced.push(ui),
        }
    }
    (placed, unplaced, extent)
}

/// Nest onto the first sheet. Other cut shapes already on the sheet are kept out of the way of.
pub fn nest(doc: &Document, ids: &[Id], kerf: f64, opts: &NestOpts) -> NestResult {
    nest_on(doc, ids, kerf, opts, 0)
}

/// Entities on cut layers, not in `ids`, that sit on sheet `k`.
fn obstacles_on(doc: &Document, ids: &[Id], k: usize) -> Vec<Id> {
    let org = doc.sheet_origin(k);
    let sheet = BBox::from_pts(org, org + v2(doc.sheet.w, doc.sheet.h));
    doc.entities
        .iter()
        .filter(|e| !ids.contains(&e.id) && doc.layer(e.layer).is_none_or(|l| l.cut))
        .filter(|e| {
            let bb = e.bbox();
            !bb.is_empty() && sheet.intersects(&bb)
        })
        .map(|e| e.id)
        .collect()
}

/// Nest onto sheet `k` (0-based). Placements are world transforms.
pub fn nest_on(doc: &Document, ids: &[Id], kerf: f64, opts: &NestOpts, k: usize) -> NestResult {
    let parts = find_parts(doc, ids);
    let mut res = NestResult::default();
    let (sw, sh) = (doc.sheet.w, doc.sheet.h);
    let cell = if opts.cell > 0.0 { opts.cell } else { (sw.max(sh) / 350.0).max(0.5) };
    let gw = ((sw - 2.0 * opts.margin) / cell).floor().max(1.0) as usize;
    let gh = ((sh - 2.0 * opts.margin) / cell).floor().max(1.0) as usize;
    let mut base = sheet_mask(doc, opts, cell, gw, gh);
    let grow = (opts.spacing + kerf) * 0.5 + cell * 0.75;
    // Parts already on this sheet that aren't being nested stay where they are.
    let org = doc.sheet_origin(k);
    let raster_org = org + v2(opts.margin, opts.margin);
    let obstacle_ids = obstacles_on(doc, ids, k);
    let mut used_by_obstacles = 0.0;
    for part in find_parts(doc, &obstacle_ids) {
        used_by_obstacles += part.area;
        let mut loops: Vec<Vec<V2>> = offset_outward(&part.outer, grow).iter().map(|c| c.flatten(cell * 0.25)).collect();
        if opts.fill_holes {
            for h in &part.holes {
                for c in offset_outward(h, -grow) {
                    loops.push(c.flatten(cell * 0.25));
                }
            }
            // Parts or islands sitting in those holes are solid again.
            for (c, solid) in &part.islands {
                for c in offset_outward(c, if *solid { grow } else { -grow }) {
                    loops.push(c.flatten(cell * 0.25));
                }
            }
        }
        let m = rasterize(&loops, raster_org, cell, gw, gh);
        for (a, b) in base.rows.iter_mut().zip(&m.rows) {
            *a |= *b;
        }
    }
    // Loose open shapes (no closed loop) block their bounding box.
    let claimed: Vec<Id> = find_parts(doc, &obstacle_ids).into_iter().flat_map(|p| p.entities).collect();
    for id in obstacle_ids.iter().filter(|i| !claimed.contains(i)) {
        if let Some(e) = doc.entity(*id) {
            let bb = e.bbox().expand(grow);
            let r = Contour::rect(bb.min, bb.max).flatten(cell);
            let m = rasterize(&[r], raster_org, cell, gw, gh);
            for (a, b) in base.rows.iter_mut().zip(&m.rows) {
                *a |= *b;
            }
        }
    }
    let rotations: Vec<f64> = if opts.rotation_step <= 0.0 {
        vec![0.0]
    } else {
        // At least 1° apart, and more with a lot of parts: every part is drawn at every angle,
        // and a job that takes an hour to nest is no use.
        let most = (12_000 / parts.len().max(1)).clamp(8, 360) as f64;
        let step = opts.rotation_step.max(1.0).max(360.0 / most);
        // (Stay on the angles asked for: a multiple of the step, if it has to be bigger.)
        let step = (step / opts.rotation_step.max(1.0)).ceil() * opts.rotation_step.max(1.0);
        let n = (360.0 / step).round().max(1.0) as usize;
        (0..n).map(|i| (i as f64 * step).to_radians()).collect()
    };
    let shapes: Vec<Vec<Shape>> = parts.iter().map(|p| part_shapes(p, &rotations, grow, cell, opts.fill_holes, gw, gh)).collect();
    // Unit sets to try: every part on its own, and identical awkward parts paired up.
    let mut sets: Vec<Vec<Unit>> = vec![parts.iter().enumerate().map(|(i, p)| single_unit(i, p, &shapes[i])).collect()];
    if let Some(p) = paired_units(&parts, &shapes, gw, gh) {
        sets.push(p);
    }
    // Candidate orders: biggest area first, then tallest / widest / longest-side / bbox first.
    let orders_for = |units: &[Unit]| -> Vec<Vec<usize>> {
        let by = |f: &dyn Fn(&Unit) -> f64| {
            let mut o: Vec<usize> = (0..units.len()).collect();
            o.sort_by(|&a, &b| f(&units[b]).total_cmp(&f(&units[a])));
            o
        };
        let mut orders = vec![by(&|u| u.area)];
        if opts.thorough && units.len() > 1 {
            orders.push(by(&|u| u.h));
            orders.push(by(&|u| u.w));
            orders.push(by(&|u| u.w.max(u.h)));
            orders.push(by(&|u| u.w * u.h));
            orders.dedup();
        }
        orders
    };
    let unplaced_parts = |set: &[Unit], un: &[usize]| un.iter().map(|&u| set[u].parts.len()).sum::<usize>();
    let mut best: Option<(usize, Vec<(usize, usize, usize, usize)>, Vec<usize>, usize)> = None;
    for (si, set) in sets.iter().enumerate() {
        for o in orders_for(set) {
            let (placed, un, ext) = place_in_order(set, &o, &base, opts.gravity);
            let better = match &best {
                None => true,
                // Fewer parts left over wins; then the tighter pack along the gravity axis.
                Some(b) => (unplaced_parts(set, &un), ext) < (unplaced_parts(&sets[b.0], &b.2), b.3),
            };
            if better {
                best = Some((si, placed, un, ext));
            }
        }
    }
    let (set_i, placed, unplaced, extent) = best.unwrap_or_default();
    let units = &sets[set_i];
    let mut used_area = 0.0;
    for (ui, usi, x, y) in placed {
        for &(pi, si, ox, oy) in &units[ui].shapes[usi].members {
            let part = &parts[pi];
            let shp = &shapes[pi][si];
            let c0 = part.outer.bbox().center();
            let corner = org + v2(opts.margin + (x + ox) as f64 * cell, opts.margin + (y + oy) as f64 * cell);
            let xf = Xform::translate(corner - shp.bbmin).then_after(&Xform::rotate(shp.rot)).then_after(&Xform::translate(-c0));
            used_area += part.area;
            res.placed.push((part.entities.clone(), xf));
        }
    }
    for ui in unplaced {
        for &pi in &units[ui].parts {
            res.unplaced.push(parts[pi].entities.clone());
        }
    }
    res.utilisation = (used_area + used_by_obstacles) / (sw * sh);
    res.extent = opts.margin + extent as f64 * cell + opts.spacing;
    res
}

/// What a multi-sheet nest did.
#[derive(Debug, Default)]
pub struct SheetsResult {
    /// Parts placed on each sheet.
    pub per_sheet: Vec<usize>,
    /// Utilisation of each sheet (0..1).
    pub utilisation: Vec<f64>,
    /// Parts that didn't fit on any sheet (left where they were).
    pub unplaced: Vec<Vec<Id>>,
}

impl SheetsResult {
    pub fn placed(&self) -> usize {
        self.per_sheet.iter().sum()
    }
    pub fn summary(&self) -> String {
        let used: Vec<String> = self.utilisation.iter().enumerate().map(|(i, u)| format!("sheet {} {:.0}%", i + 1, u * 100.0)).collect();
        format!(
            "Placed {} part(s) on {} sheet(s), {} didn't fit · {}",
            self.placed(),
            self.per_sheet.iter().filter(|n| **n > 0).count(),
            self.unplaced.len(),
            used.join(", ")
        )
    }
}

/// Nest onto sheet 1, overflowing onto sheet 2, 3, … (up to `max_sheets`, laid out side by side
/// on the canvas). Applies the placements and grows `doc.sheet_count` as needed.
pub fn nest_sheets(doc: &mut Document, ids: &[Id], kerf: f64, opts: &NestOpts, max_sheets: usize) -> SheetsResult {
    let mut out = SheetsResult::default();
    let mut remaining: Vec<Id> = ids.to_vec();
    // Move everything being nested out of the way first, so a part already sitting on sheet 2
    // isn't treated as an obstacle while the earlier sheets are filled.
    let mut k = 0;
    while !remaining.is_empty() && k < max_sheets.max(1) {
        let r = nest_on(doc, &remaining, kerf, opts, k);
        for (ents, xf) in &r.placed {
            doc.transform_entities(ents, xf, None);
        }
        out.per_sheet.push(r.placed.len());
        out.utilisation.push(r.utilisation);
        remaining = r.unplaced.concat();
        if r.placed.is_empty() && r.utilisation <= 0.0 {
            // Nothing fits even on an empty sheet: don't add blank sheets forever.
            break;
        }
        k += 1;
    }
    let used = out.per_sheet.iter().rposition(|n| *n > 0).map(|i| i + 1).unwrap_or(1);
    doc.sheet_count = doc.sheet_count.max(used).max(1);
    if !remaining.is_empty() {
        out.unplaced = find_parts(doc, &remaining).into_iter().map(|p| p.entities).collect();
        park_unplaced(doc, &out.unplaced);
    }
    out
}

/// Parts that didn't fit: line them up beside the last sheet, off the material, so they can't
/// be cut on top of a placed part by mistake (and are easy to see).
pub fn park_unplaced(doc: &mut Document, groups: &[Vec<Id>]) {
    if groups.is_empty() {
        return;
    }
    // Below the sheets, in a row: never where another sheet would go (they'd become parts of
    // it), and plainly off every sheet, so the job check stops them being cut by accident.
    let top = -crate::doc::SHEET_GAP;
    let mut x = 0.0;
    for g in groups {
        let bb = doc.bbox_of(g);
        if bb.is_empty() {
            continue;
        }
        doc.transform_entities(g, &Xform::translate(v2(x - bb.min.x, top - bb.max.y)), None);
        x += bb.w() + 0.5 * 25.4;
    }
}

/// The cut parts on sheet `k` (ids).
pub fn parts_on_sheet(doc: &Document, k: usize) -> Vec<Id> {
    obstacles_on(doc, &[], k)
}

/// The usable leftover of sheet `k` after the parts on it are cut, in sheet-local mm.
/// `strip` = the biggest clean rectangle along the right or top edge; otherwise a staircase
/// outline that hugs the parts (keeps more material, for putting the same sheet back on the table).
/// On a leftover piece that isn't a rectangle, only what lies inside its own outline counts.
/// Returns (outline, area) or None if there's nothing worth keeping.
pub fn leftover(doc: &Document, k: usize, clearance: f64, strip: bool) -> Option<(Contour, f64)> {
    let (sw, sh) = (doc.sheet.w, doc.sheet.h);
    let cell = (sw.max(sh) / 400.0).max(1.0);
    let gw = (sw / cell).ceil() as usize;
    let gh = (sh / cell).ceil() as usize;
    let org = doc.sheet_origin(k);
    let ids = parts_on_sheet(doc, k);
    let mut occ = Mask::new(gw, gh);
    for part in find_parts(doc, &ids) {
        let loops: Vec<Vec<V2>> = offset_outward(&part.outer, clearance).iter().map(|c| c.flatten(cell * 0.5)).collect();
        let m = rasterize(&loops, org, cell, gw, gh);
        for (a, b) in occ.rows.iter_mut().zip(&m.rows) {
            *a |= *b;
        }
    }
    let bit = |x: usize, y: usize| occ.rows[y * occ.words + x / 64] >> (x % 64) & 1 == 1;
    // Rightmost occupied column per row (exclusive, in cells), topmost occupied row per column.
    let right: Vec<usize> = (0..gh).map(|y| (0..gw).rev().find(|&x| bit(x, y)).map(|x| x + 1).unwrap_or(0)).collect();
    let top: Vec<usize> = (0..gw).map(|x| (0..gh).rev().find(|&y| bit(x, y)).map(|y| y + 1).unwrap_or(0)).collect();
    let min_size = 2.0 * 25.4;
    let sheet_area = sw * sh;
    let mut best: Option<(Contour, f64)> = None;
    let mut consider = |c: Contour| {
        // Metal the sheet doesn't have isn't left over.
        let c = match &doc.sheet.outline {
            Some(o) if !strip => match crate::region::combine(&[[c], [o.clone()]], crate::geom::BoolOp::Intersect).into_iter().max_by(|a, b| a.area().abs().total_cmp(&b.area().abs())) {
                Some(c) => c,
                None => return,
            },
            _ => c,
        };
        let a = c.area().abs();
        let bb = c.bbox();
        if bb.w() < min_size || bb.h() < min_size || a < sheet_area * 0.03 {
            return;
        }
        if best.as_ref().is_none_or(|b| a > b.1) {
            best = Some((c, a));
        }
    };
    if let Some(o) = doc.sheet.outline.as_ref().filter(|_| strip) {
        // Cells wholly on the metal: take the outline in by a cell first.
        let on = rasterize(&crate::geom::offset(o, -cell).iter().chain(crate::geom::offset(o, cell).iter()).min_by(|a, b| a.area().abs().total_cmp(&b.area().abs())).map(|c| c.flatten(cell * 0.5)).into_iter().collect::<Vec<_>>(), V2::ZERO, cell, gw, gh);
        let free = |x: usize, y: usize| !bit(x, y) && on.rows[y * on.words + x / 64] >> (x % 64) & 1 == 1;
        if let Some((x0, y0, x1, y1)) = biggest_rect(gw, gh, free) {
            consider(Contour::rect(v2(x0 as f64 * cell, y0 as f64 * cell), v2((x1 as f64 * cell).min(sw), (y1 as f64 * cell).min(sh))));
        }
    } else if strip {
        let x0 = right.iter().copied().max().unwrap_or(0) as f64 * cell;
        let y0 = top.iter().copied().max().unwrap_or(0) as f64 * cell;
        if x0 < sw {
            consider(Contour::rect(v2(x0, 0.0), v2(sw, sh)));
        }
        if y0 < sh {
            consider(Contour::rect(v2(0.0, y0), v2(sw, sh)));
        }
    } else {
        // Staircases from the right edge (rows) and from the top edge (columns); bands are merged
        // while they stay within an inch so the outline has few, cuttable steps.
        let tol = (25.4 / cell).round().max(1.0) as usize;
        let bands = |v: &[usize]| -> Vec<(usize, usize, usize)> {
            let mut out: Vec<(usize, usize, usize)> = vec![]; // (start, end, value)
            for (i, &x) in v.iter().enumerate() {
                match out.last_mut() {
                    Some(b) if (b.2 as isize - x as isize).unsigned_abs() <= tol => {
                        b.1 = i + 1;
                        b.2 = b.2.max(x);
                    }
                    _ => out.push((i, i + 1, x)),
                }
            }
            out
        };
        let rb = bands(&right);
        if rb.iter().any(|b| (b.2 as f64) * cell < sw - min_size) {
            let mut pts = vec![v2(sw, 0.0), v2(sw, sh)];
            for b in rb.iter().rev() {
                let x = (b.2 as f64 * cell).min(sw);
                pts.push(v2(x, (b.1 as f64 * cell).min(sh)));
                pts.push(v2(x, b.0 as f64 * cell));
            }
            consider(staircase(pts));
        }
        let cb = bands(&top);
        if cb.iter().any(|b| (b.2 as f64) * cell < sh - min_size) {
            let mut pts = vec![v2(sw, sh), v2(0.0, sh)];
            for b in cb.iter() {
                let y = (b.2 as f64 * cell).min(sh);
                pts.push(v2(b.0 as f64 * cell, y));
                pts.push(v2((b.1 as f64 * cell).min(sw), y));
            }
            consider(staircase(pts));
        }
    }
    best
}

/// The biggest rectangle of free cells in a grid: (x0, y0, x1, y1), ends not included.
fn biggest_rect(w: usize, h: usize, free: impl Fn(usize, usize) -> bool) -> Option<(usize, usize, usize, usize)> {
    let mut up = vec![0usize; w]; // free cells above each other, ending in this row
    let mut best: Option<(usize, (usize, usize, usize, usize))> = None;
    for y in 0..h {
        let mut open: Vec<(usize, usize)> = vec![]; // (where it starts, how high), rising
        for x in 0..=w {
            let height = if x < w { up[x] = if free(x, y) { up[x] + 1 } else { 0 }; up[x] } else { 0 };
            let mut start = x;
            while let Some(&(x0, tall)) = open.last().filter(|o| o.1 >= height) {
                open.pop();
                start = x0;
                let area = tall * (x - x0);
                if area > 0 && best.is_none_or(|b| area > b.0) {
                    best = Some((area, (x0, y + 1 - tall, x, y + 1)));
                }
            }
            open.push((start, height));
        }
    }
    best.map(|b| b.1)
}

/// Clean a staircase point list into a closed contour (drop repeats and collinear points).
fn staircase(pts: Vec<V2>) -> Contour {
    let mut p: Vec<V2> = vec![];
    for q in pts {
        if p.last().is_none_or(|l: &V2| l.dist(q) > 1e-6) {
            p.push(q);
        }
    }
    while p.len() > 1 && p[0].dist(p[p.len() - 1]) < 1e-6 {
        p.pop();
    }
    let mut changed = true;
    while changed && p.len() > 3 {
        changed = false;
        for i in 0..p.len() {
            let a = p[(i + p.len() - 1) % p.len()];
            let b = p[i];
            let c = p[(i + 1) % p.len()];
            if ((b - a).cross(c - b)).abs() < 1e-6 {
                p.remove(i);
                changed = true;
                break;
            }
        }
    }
    let mut c = Contour::polyline(&p, true);
    if c.area() < 0.0 {
        c.reverse();
    }
    c
}

/// Make `copies` of the given entities (total, including the originals) and nest them all. With
/// `fill`, keep adding copies until the sheet is full. Returns the result and every placed id.
pub fn nest_copies(doc: &mut Document, ids: &[Id], kerf: f64, opts: &NestOpts, copies: usize, fill: bool) -> (NestResult, Vec<Id>) {
    let (r, all) = make_copies(doc, ids, kerf, opts, copies, fill);
    let r = match r {
        Some(r) => r,
        None => return (NestResult::default(), all),
    };
    for (ents, xf) in &r.placed {
        doc.transform_entities(ents, xf, None);
    }
    // What didn't fit (an original too big for the sheet) waits off the sheet, never under the
    // parts that were just placed.
    park_unplaced(doc, &r.unplaced);
    (r, all)
}

/// Make the copies (spread out off the sheets) and, when filling, find how many fit.
/// Returns the final single-sheet nest (not applied) and all ids.
fn make_copies(doc: &mut Document, ids: &[Id], kerf: f64, opts: &NestOpts, copies: usize, fill: bool) -> (Option<NestResult>, Vec<Id>) {
    let mut all: Vec<Id> = ids.to_vec();
    let base: Vec<Id> = ids.to_vec();
    let bb = doc.bbox_of(&base);
    if bb.is_empty() {
        return (None, all);
    }
    // Upper bound from area so "fill" can't run away.
    let cap = ((doc.sheet.w * doc.sheet.h) / (bb.w() * bb.h()).max(1.0)).ceil() as usize + 1;
    let want = if fill { cap.min(2000) } else { copies.clamp(1, 5000) };
    let mut made = 1;
    // Add copies in batches; when filling, stop once something no longer fits.
    let mut batch = if fill { 4 } else { want - 1 };
    loop {
        if made >= want {
            break;
        }
        let n = batch.min(want - made);
        for k in 0..n {
            // Spread copies out (off the sheet) so they never overlap before nesting —
            // stacked copies would look like one nested part.
            let off = v2(doc.sheet_origin(doc.sheet_count).x + 50.0 + (made + k) as f64 * (bb.w() + 20.0), -bb.max.y - doc.sheet.h - 100.0);
            let new = doc.duplicate(&base, off);
            all.extend(new);
        }
        made += n;
        if !fill {
            break;
        }
        let r = nest(doc, &all, kerf, opts);
        if !r.unplaced.is_empty() || made >= want {
            // Drop the copies that didn't fit and stop. Never the user's own original, even
            // when it doesn't fit (too big for the sheet): that's their drawing.
            let drop: Vec<Id> = r.unplaced.concat().into_iter().filter(|i| !base.contains(i)).collect();
            doc.remove_entities(&drop);
            all.retain(|i| !drop.contains(i));
            break;
        }
        batch *= 2;
    }
    let r = nest(doc, &all, kerf, opts);
    (Some(r), all)
}

/// `copies` of the shapes in total across up to `max_sheets` sheets.
pub fn nest_copies_sheets(doc: &mut Document, ids: &[Id], kerf: f64, opts: &NestOpts, copies: usize, max_sheets: usize) -> (SheetsResult, Vec<Id>) {
    let mut all: Vec<Id> = ids.to_vec();
    let bb = doc.bbox_of(ids);
    if !bb.is_empty() {
        for k in 1..copies.clamp(1, 5000) {
            let off = v2(doc.sheet_origin(doc.sheet_count).x + 50.0 + k as f64 * (bb.w() + 20.0), -bb.max.y - doc.sheet.h - 100.0);
            all.extend(doc.duplicate(ids, off));
        }
    }
    let r = nest_sheets(doc, &all, kerf, opts, max_sheets);
    (r, all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::point_in_poly;

    #[test]
    fn parts_laid_over_each_other_come_apart() {
        // Pasted a little over one another, as copies often are, and one with a real hole.
        let mut d = Document::default();
        let l = d.default_layer();
        let plate = d.add_entity(l, vec![Contour::circle(v2(100.0, 100.0), 60.0)], None);
        let over = d.add_entity(l, vec![Contour::rect(v2(120.0, 120.0), v2(158.0, 150.0))], None);
        let hole = d.add_entity(l, vec![Contour::circle(v2(80.0, 80.0), 10.0)], None);
        let parts = find_parts(&d, &[plate, over, hole]);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!(parts.iter().any(|p| p.entities == [plate, hole] && p.holes.len() == 1) && parts.iter().any(|p| p.entities == [over]), "{parts:?}");
    }

    #[test]
    fn fill_sheet_with_copies() {
        let mut d = Document::default();
        d.sheet.w = 200.0;
        d.sheet.h = 120.0;
        let l = d.default_layer();
        let id = d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(40.0, 40.0))], None);
        let (r, all) = nest_copies(&mut d, &[id], 1.5, &NestOpts { spacing: 5.0, margin: 5.0, rotation_step: 0.0, ..Default::default() }, 1, true);
        assert!(r.unplaced.is_empty());
        // Two rows of ~3-4 parts fit (each part needs ~47 mm with spacing, kerf and raster slack).
        assert!(all.len() >= 6, "{}", all.len());
        assert_eq!(d.entities.len(), all.len());
        // The rest of the sheet is now taken: re-nesting one part puts it back in its own gap.
        let (r2, all2) = nest_copies(&mut d, &[id], 1.5, &NestOpts { spacing: 5.0, margin: 5.0, rotation_step: 0.0, ..Default::default() }, 1, false);
        assert!(r2.placed.len() == 1 && !all2.is_empty());
    }

    #[test]
    fn nests_squares_without_overlap() {
        let mut d = Document::default();
        d.sheet.w = 300.0;
        d.sheet.h = 300.0;
        let l = d.default_layer();
        let mut ids = vec![];
        for i in 0..6 {
            ids.push(d.add_entity(l, vec![Contour::rect(v2(i as f64 * 500.0, 0.0), v2(i as f64 * 500.0 + 80.0, 80.0))], None));
        }
        let r = nest(&d, &ids, 1.5, &NestOpts { spacing: 5.0, margin: 5.0, ..Default::default() });
        assert_eq!(r.placed.len(), 6);
        let boxes: Vec<BBox> = r
            .placed
            .iter()
            .map(|(ents, xf)| d.entity(ents[0]).unwrap().contours[0].transformed(xf).bbox())
            .collect();
        for (i, a) in boxes.iter().enumerate() {
            assert!(a.min.x >= 0.0 && a.max.x <= 300.0 && a.min.y >= 0.0 && a.max.y <= 300.0, "{a:?}");
            for b in &boxes[i + 1..] {
                let ov = a.expand(-0.5).intersects(&b.expand(-0.5));
                assert!(!ov, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn overflows_onto_more_sheets_and_splits_programs() {
        let mut d = Document::default();
        d.sheet.w = 200.0;
        d.sheet.h = 100.0;
        let l = d.default_layer();
        let id = d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(80.0, 80.0))], None);
        let o = NestOpts { spacing: 5.0, margin: 5.0, rotation_step: 0.0, ..Default::default() };
        let (r, all) = nest_copies_sheets(&mut d, &[id], 1.5, &o, 5, 10);
        assert_eq!(all.len(), 5);
        assert!(r.unplaced.is_empty(), "{}", r.summary());
        // Two 80 mm squares per 200 mm sheet → 3 sheets.
        assert_eq!(d.sheet_count, 3, "{}", r.summary());
        for k in 0..3 {
            let on = parts_on_sheet(&d, k);
            assert!(!on.is_empty() && on.len() <= 2, "sheet {k}: {on:?}");
        }
        d.operations.push(crate::cam::Operation::default());
        let tp = crate::cam::generate(&d);
        let per = tp.split_sheets(&d);
        assert_eq!(per.len(), 3);
        for p in &per {
            assert!(!p.cuts.is_empty());
            for c in &p.cuts {
                for m in &c.moves {
                    let t = m.to();
                    assert!(t.x > -10.0 && t.x < 210.0, "{t:?} not sheet-local");
                }
            }
        }
        // Sheet order: all of sheet 1's cuts come first.
        let sheets: Vec<usize> = tp.cuts.iter().map(|c| d.nearest_sheet(d.entity(c.entity).unwrap().bbox().center())).collect();
        assert!(sheets.windows(2).all(|w| w[0] <= w[1]), "{sheets:?}");
    }

    #[test]
    fn nests_around_parts_already_placed() {
        let mut d = Document::default();
        d.sheet.w = 300.0;
        d.sheet.h = 100.0;
        let l = d.default_layer();
        // A part sitting in the bottom-left corner, not selected.
        let fixed = d.add_entity(l, vec![Contour::rect(v2(5.0, 5.0), v2(95.0, 95.0))], None);
        let id = d.add_entity(l, vec![Contour::rect(v2(500.0, 0.0), v2(560.0, 60.0))], None);
        let r = nest(&d, &[id], 1.5, &NestOpts { spacing: 5.0, margin: 5.0, rotation_step: 0.0, ..Default::default() });
        assert_eq!(r.placed.len(), 1);
        let placed = d.entity(id).unwrap().contours[0].transformed(&r.placed[0].1).bbox();
        let f = d.entity(fixed).unwrap().bbox();
        assert!(!placed.intersects(&f.expand(4.0)), "{placed:?} overlaps the fixed part");
        assert!(placed.max.x <= 300.0 && placed.min.y >= 0.0);
    }

    /// A leftover that's an L: what's left of it stays on the L.
    #[test]
    fn leftover_of_a_shaped_piece_stays_on_the_metal() {
        let mut d = Document::default();
        (d.sheet.w, d.sheet.h) = (600.0, 600.0);
        let l = Contour::polyline(&[v2(0.0, 0.0), v2(600.0, 0.0), v2(600.0, 200.0), v2(200.0, 200.0), v2(200.0, 600.0), v2(0.0, 600.0)], true);
        d.sheet.outline = Some(l.clone());
        let layer = d.default_layer();
        d.add_entity(layer, vec![Contour::rect(v2(10.0, 10.0), v2(150.0, 150.0))], None);
        for strip in [true, false] {
            let (o, area) = leftover(&d, 0, 5.0, strip).unwrap();
            assert!(area < l.area().abs() - 140.0 * 140.0 + 1.0, "strip {strip}: {area}");
            assert!(area > 60_000.0, "strip {strip}: {area}");
            for p in o.flatten(1.0) {
                assert!(l.contains(p) || l.distance(p) < 0.5, "strip {strip}: {p:?} is off the metal");
            }
        }
    }

    #[test]
    fn leftover_strip_and_staircase() {
        let mut d = Document::default();
        d.sheet.w = 1000.0;
        d.sheet.h = 500.0;
        let l = d.default_layer();
        // Parts fill the left 300 mm fully and the bottom half out to 600 mm.
        d.add_entity(l, vec![Contour::rect(v2(10.0, 10.0), v2(300.0, 490.0))], None);
        d.add_entity(l, vec![Contour::rect(v2(310.0, 10.0), v2(600.0, 240.0))], None);
        let (strip, a) = leftover(&d, 0, 5.0, true).unwrap();
        let bb = strip.bbox();
        assert!((bb.min.x - 605.0).abs() < 6.0 && (bb.max.x - 1000.0).abs() < 1e-6, "{bb:?}");
        let (stair, a2) = leftover(&d, 0, 5.0, false).unwrap();
        assert!(a2 > a + 50_000.0, "staircase {a2} should keep more than the strip {a}");
        assert!(stair.area() > 0.0);
        // The staircase never covers a part.
        let p = stair.flatten(0.5);
        assert!(!point_in_poly(&p, v2(500.0, 100.0)));
        assert!(point_in_poly(&p, v2(500.0, 400.0)));
        assert!(point_in_poly(&p, v2(900.0, 100.0)));
    }

    #[test]
    fn nests_inside_a_remnant_outline() {
        let mut d = Document::default();
        d.sheet.w = 400.0;
        d.sheet.h = 200.0;
        // L-shaped remnant: the bottom-left 200×100 is gone.
        d.sheet.outline = Some(Contour::polyline(&[v2(200.0, 0.0), v2(400.0, 0.0), v2(400.0, 200.0), v2(0.0, 200.0), v2(0.0, 100.0), v2(200.0, 100.0)], true));
        let l = d.default_layer();
        let id = d.add_entity(l, vec![Contour::rect(v2(0.0, -300.0), v2(80.0, -220.0))], None);
        let r = nest(&d, &[id], 1.5, &NestOpts { spacing: 5.0, margin: 5.0, rotation_step: 0.0, ..Default::default() });
        assert_eq!(r.placed.len(), 1);
        let bb = d.entity(id).unwrap().contours[0].transformed(&r.placed[0].1).bbox();
        assert!(!(bb.min.x < 195.0 && bb.min.y < 95.0), "landed in the missing corner: {bb:?}");
    }

    #[test]
    #[ignore]
    fn packing_density_report() {
        let mut d = Document::default();
        d.sheet.w = 24.0 * 25.4;
        d.sheet.h = 12.0 * 25.4;
        let l = d.default_layer();
        let cs = crate::generators::generate("Gusset", &crate::generators::defaults("Gusset"), v2(0.0, 0.0));
        let id = d.add_entity(l, cs, None);
        let t = std::time::Instant::now();
        let (_r, all) = nest_copies(&mut d, &[id], 1.5, &NestOpts { spacing: 0.25 * 25.4, ..Default::default() }, 1, true);
        eprintln!("gussets on 24x12: {} in {:?}", all.len(), t.elapsed());
        if let Ok(p) = std::env::var("NEST_SVG") {
            std::fs::write(p, crate::api::preview_svg(&d, false)).unwrap();
        }
    }

    /// Does any point along a's outline sit inside b (or the other way round)?
    fn polys_overlap(a: &[V2], b: &[V2]) -> bool {
        let probe = |p: &[V2], q: &[V2]| {
            (0..p.len()).any(|i| {
                let (s, e) = (p[i], p[(i + 1) % p.len()]);
                (0..20).any(|k| {
                    let pt = s.lerp(e, k as f64 / 20.0);
                    // A little inside q, not just touching it.
                    point_in_poly(q, pt) && Contour::polyline(q, true).distance(pt) > 0.5
                })
            })
        };
        probe(a, b) || probe(b, a)
    }

    #[test]
    fn stacked_copies_loose_lines_and_title_frames_nest_safely() {
        let mut d = Document::default();
        d.sheet.w = 600.0;
        d.sheet.h = 400.0;
        let l = d.default_layer();
        // The same plate twice, stacked (a common DXF mistake), plus a small square.
        let a = d.add_entity(l, vec![Contour::rect(v2(700.0, 0.0), v2(1000.0, 250.0))], None);
        let b = d.add_entity(l, vec![Contour::rect(v2(700.0, 0.0), v2(1000.0, 250.0))], None);
        let sq = d.add_entity(l, vec![Contour::rect(v2(1100.0, 0.0), v2(1140.0, 40.0))], None);
        // A lone etched line, inside no part.
        let line = d.add_entity(l, vec![Contour::polyline(&[v2(1200.0, 0.0), v2(1200.0, 60.0)], false)], None);
        // A title frame on a reference layer around everything.
        let refl = d.layer_named("TITLE");
        let frame = d.add_entity(refl, vec![Contour::rect(v2(650.0, -50.0), v2(1300.0, 300.0))], None);
        let ids = vec![a, b, sq, line, frame];
        let parts = find_parts(&d, &ids);
        // The stacked copy rides with its twin (no hole), the frame doesn't swallow the job.
        let plate = parts.iter().find(|p| p.entities.contains(&a)).unwrap();
        assert!(plate.entities.contains(&b) && plate.holes.is_empty(), "{:?}", plate.entities);
        assert!(parts.iter().any(|p| p.entities == vec![line]), "the loose line is a part of its own");
        let r = nest(&d, &ids, 1.5, &NestOpts { spacing: 3.0, margin: 5.0, rotation_step: 90.0, ..Default::default() });
        assert!(r.unplaced.is_empty(), "{:?}", r.unplaced);
        let boxes: Vec<BBox> = r.placed.iter().map(|(ents, xf)| ents.iter().filter(|e| **e != frame).flat_map(|e| d.entity(*e).unwrap().contours.iter().map(|c| c.transformed(xf).bbox())).fold(BBox::EMPTY, |bb, b| bb.union(&b))).collect();
        for i in 0..boxes.len() {
            for j in i + 1..boxes.len() {
                assert!(!boxes[i].expand(-0.5).intersects(&boxes[j].expand(-0.5)), "parts {i} and {j} overlap: {:?} {:?}", boxes[i], boxes[j]);
            }
        }
    }

    #[test]
    fn copies_that_dont_fit_never_sit_under_placed_parts() {
        let mut d = Document::default();
        d.sheet.w = 200.0;
        d.sheet.h = 200.0;
        let l = d.default_layer();
        let big = d.add_entity(l, vec![Contour::rect(v2(10.0, 10.0), v2(260.0, 60.0))], None);
        let small = d.add_entity(l, vec![Contour::rect(v2(10.0, 100.0), v2(40.0, 130.0))], None);
        let (_r, all) = nest_copies(&mut d, &[big, small], 1.5, &NestOpts { spacing: 3.0, margin: 5.0, ..Default::default() }, 4, false);
        let bb_big = d.entity(big).unwrap().bbox();
        assert!(d.sheet_at(bb_big.center()).is_none(), "the original that can't fit is parked off the sheet: {bb_big:?}");
        for id in all.iter().filter(|i| **i != big) {
            assert!(!d.entity(*id).unwrap().bbox().intersects(&bb_big));
        }
    }

    #[test]
    fn mirrored_parts_are_not_paired_as_copies() {
        // Left and right L brackets have the same area and box but aren't the same shape.
        let l_pts = |m: f64| -> Vec<V2> { [(0.0, 0.0), (100.0, 0.0), (100.0, 20.0), (20.0, 20.0), (20.0, 80.0), (0.0, 80.0)].iter().map(|&(x, y)| v2(x * m, y)).collect() };
        let mut d = Document::default();
        d.sheet.w = 400.0;
        d.sheet.h = 300.0;
        let l = d.default_layer();
        let mut ids = vec![];
        for k in 0..4 {
            let m = if k % 2 == 0 { 1.0 } else { -1.0 };
            let pts: Vec<V2> = l_pts(m).into_iter().map(|p| p + v2(600.0 + k as f64 * 250.0, 0.0)).collect();
            ids.push(d.add_entity(l, vec![Contour::polyline(&pts, true)], None));
        }
        let r = nest(&d, &ids, 1.5, &NestOpts { spacing: 3.0, margin: 5.0, rotation_step: 90.0, ..Default::default() });
        assert_eq!(r.placed.len(), 4);
        let polys: Vec<Vec<V2>> = r.placed.iter().map(|(ents, xf)| d.entity(ents[0]).unwrap().contours[0].transformed(xf).flatten(0.1)).collect();
        for i in 0..polys.len() {
            for j in i + 1..polys.len() {
                assert!(!polys_overlap(&polys[i], &polys[j]), "parts {i} and {j} overlap");
            }
        }
    }

    #[test]
    fn fill_sheet_keeps_an_original_too_big_for_the_sheet() {
        let mut d = Document::default();
        d.sheet.w = 100.0;
        d.sheet.h = 100.0;
        let l = d.default_layer();
        let id = d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(150.0, 40.0))], None);
        let _ = nest_copies(&mut d, &[id], 1.5, &NestOpts { spacing: 5.0, margin: 5.0, rotation_step: 0.0, ..Default::default() }, 1, true);
        assert!(d.entity(id).is_some(), "the user's part was deleted");
    }

}
