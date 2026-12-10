//! True-shape raster nesting: parts (outer loop + everything inside it) are rasterised at several
//! rotations and dropped bottom-left onto the sheet. Small parts can land inside the holes of big
//! ones.

use crate::doc::{Document, Id};
use crate::geom::{BBox, Contour, V2, Xform, offset_outward, point_in_poly, v2};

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
}

impl Default for NestOpts {
    fn default() -> Self {
        NestOpts { spacing: 0.25 * 25.4, margin: 0.25 * 25.4, rotation_step: 90.0, cell: 0.0, fill_holes: true }
    }
}

#[derive(Clone, Debug)]
pub struct Part {
    pub entities: Vec<Id>,
    pub outer: Contour,
    pub holes: Vec<Contour>,
    pub area: f64,
}

#[derive(Debug, Default)]
pub struct NestResult {
    pub placed: Vec<(Vec<Id>, Xform)>,
    pub unplaced: Vec<Vec<Id>>,
    pub utilisation: f64,
}

/// Find parts among the given entities: each top-level closed loop and everything inside it.
pub fn find_parts(doc: &Document, ids: &[Id]) -> Vec<Part> {
    struct L {
        ent: Id,
        c: Contour,
        poly: Vec<V2>,
        bb: BBox,
        area: f64,
    }
    let mut loops: Vec<L> = vec![];
    let mut loose: Vec<(Id, BBox)> = vec![];
    for e in doc.entities.iter().filter(|e| ids.contains(&e.id)) {
        let mut any = false;
        for c in &e.contours {
            if c.closed && c.area().abs() > 1e-6 {
                loops.push(L { ent: e.id, c: c.clone(), poly: c.flatten(0.1), bb: c.bbox(), area: c.area().abs() });
                any = true;
            }
        }
        if !any {
            loose.push((e.id, e.bbox()));
        }
    }
    loops.sort_by(|a, b| b.area.partial_cmp(&a.area).unwrap());
    let mut parent: Vec<Option<usize>> = vec![None; loops.len()];
    for i in 0..loops.len() {
        let probe = loops[i].c.seg(0).at(0.5);
        for j in (0..i).rev() {
            if loops[j].bb.contains_box(&loops[i].bb) && point_in_poly(&loops[j].poly, probe) {
                parent[i] = Some(j);
                break;
            }
        }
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
        let r = root(i);
        let pi = *part_of_root.entry(r).or_insert_with(|| {
            parts.push(Part { entities: vec![], outer: loops[r].c.clone(), holes: vec![], area: loops[r].area });
            parts.len() - 1
        });
        if !parts[pi].entities.contains(&loops[i].ent) {
            parts[pi].entities.push(loops[i].ent);
        }
        if parent[i] == Some(r) {
            parts[pi].holes.push(loops[i].c.clone());
        }
    }
    // Entities that are a single loop but also belong to the same entity as a root (multi-contour
    // text etc.) are merged: an entity can only be in one part.
    let mut merged: Vec<Part> = vec![];
    for p in parts {
        if let Some(m) = merged.iter_mut().find(|m| m.entities.iter().any(|e| p.entities.contains(e))) {
            for e in p.entities {
                if !m.entities.contains(&e) {
                    m.entities.push(e);
                }
            }
            m.holes.push(p.outer.clone());
            m.holes.extend(p.holes);
            m.area += p.area;
            // Grow the outer to the union bbox so the raster covers both.
            let bb = m.outer.bbox().union(&p.outer.bbox());
            if !m.outer.bbox().contains_box(&p.outer.bbox()) {
                m.holes.retain(|_| false);
                m.outer = Contour::rect(bb.min, bb.max);
            }
        } else {
            merged.push(p);
        }
    }
    // Loose open paths inside a part go with it.
    for (id, bb) in loose {
        if let Some(p) = merged.iter_mut().find(|p| p.outer.bbox().contains_box(&bb)) {
            p.entities.push(id);
        }
    }
    merged
}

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
    fn count(&self) -> usize {
        self.rows.iter().map(|w| w.count_ones() as usize).sum()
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
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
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

pub fn nest(doc: &Document, ids: &[Id], kerf: f64, opts: &NestOpts) -> NestResult {
    let parts = find_parts(doc, ids);
    let mut res = NestResult::default();
    let (sw, sh) = (doc.sheet.w, doc.sheet.h);
    let cell = if opts.cell > 0.0 { opts.cell } else { (sw.max(sh) / 350.0).max(0.5) };
    let gw = ((sw - 2.0 * opts.margin) / cell).floor().max(1.0) as usize;
    let gh = ((sh - 2.0 * opts.margin) / cell).floor().max(1.0) as usize;
    let mut sheet = Mask::new(gw, gh);
    let grow = (opts.spacing + kerf) * 0.5 + cell * 0.75;
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by(|&a, &b| parts[b].area.partial_cmp(&parts[a].area).unwrap());
    let rotations: Vec<f64> = if opts.rotation_step <= 0.0 {
        vec![0.0]
    } else {
        let n = (360.0 / opts.rotation_step).round().max(1.0) as usize;
        (0..n).map(|i| (i as f64 * opts.rotation_step).to_radians()).collect()
    };
    let mut used_area = 0.0;
    for &pi in &order {
        let part = &parts[pi];
        let c0 = part.outer.bbox().center();
        let mut best: Option<(usize, usize, f64, Mask, V2)> = None; // (x, y, rot, mask, origin offset)
        for &rot in &rotations {
            let xf = Xform::rotate(rot).then_after(&Xform::translate(-c0));
            let outer = part.outer.transformed(&xf);
            let grown = offset_outward(&outer, grow);
            let Some(grown) = grown.into_iter().max_by(|a, b| a.area().abs().partial_cmp(&b.area().abs()).unwrap()) else { continue };
            let mut loops = vec![grown.flatten(cell * 0.25)];
            if opts.fill_holes {
                for h in &part.holes {
                    let hh = h.transformed(&xf);
                    for s in offset_outward(&hh, -grow) {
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
            // Bottom-left: lowest y, then lowest x.
            let found = 'search: {
                let limit_y = best.as_ref().map(|b| b.1).unwrap_or(gh);
                for y in 0..=(gh - h).min(limit_y) {
                    for x in 0..=(gw - w) {
                        if !collides(&sheet, &mask, x, y) {
                            break 'search Some((x, y));
                        }
                    }
                }
                None
            };
            if let Some((x, y)) = found {
                let better = match &best {
                    None => true,
                    Some(b) => (y, x) < (b.1, b.0),
                };
                if better {
                    best = Some((x, y, rot, mask, bb.min));
                }
            }
        }
        match best {
            Some((x, y, rot, mask, bbmin)) => {
                stamp(&mut sheet, &mask, x, y);
                // World position of the mask's corner on the sheet.
                let corner = v2(opts.margin + x as f64 * cell, opts.margin + y as f64 * cell);
                let xf = Xform::translate(corner - bbmin).then_after(&Xform::rotate(rot)).then_after(&Xform::translate(-c0));
                used_area += part.area;
                res.placed.push((part.entities.clone(), xf));
            }
            None => res.unplaced.push(part.entities.clone()),
        }
    }
    let _ = sheet.count();
    res.utilisation = used_area / (sw * sh);
    res
}

/// Make `copies` of the given entities (total, including the originals) and nest them all. With
/// `fill`, keep adding copies until the sheet is full. Returns the result and every placed id.
pub fn nest_copies(doc: &mut Document, ids: &[Id], kerf: f64, opts: &NestOpts, copies: usize, fill: bool) -> (NestResult, Vec<Id>) {
    let mut all: Vec<Id> = ids.to_vec();
    let base: Vec<Id> = ids.to_vec();
    let bb = doc.bbox_of(&base);
    if bb.is_empty() {
        return (NestResult::default(), all);
    }
    // Upper bound from area so "fill" can't run away.
    let cap = ((doc.sheet.w * doc.sheet.h) / (bb.w() * bb.h()).max(1.0)).ceil() as usize + 1;
    let want = if fill { cap.min(2000) } else { copies.max(1).min(5000) };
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
            let off = v2(doc.sheet.w + 50.0 + (made + k) as f64 * (bb.w() + 20.0), 0.0);
            let new = doc.duplicate(&base, off);
            all.extend(new);
        }
        made += n;
        if !fill {
            break;
        }
        let r = nest(doc, &all, kerf, opts);
        if !r.unplaced.is_empty() || made >= want {
            // Drop the copies that didn't fit and stop.
            let drop: Vec<Id> = r.unplaced.concat();
            doc.remove_entities(&drop);
            all.retain(|i| !drop.contains(i));
            break;
        }
        batch = (batch * 2).min(64);
    }
    let r = nest(doc, &all, kerf, opts);
    for (ents, xf) in &r.placed {
        doc.transform_entities(ents, xf, None);
    }
    (r, all)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let (r2, all2) = nest_copies(&mut d, &[id], 1.5, &NestOpts::default(), 1, false);
        assert!(r2.placed.len() >= 1 && !all2.is_empty());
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
}
