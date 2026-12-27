//! Changes to the drawing that both the window and the command API make: combining, joining,
//! offsetting, copying and placing shapes. One copy of each, so the button and the command do
//! the same thing. Every function either does the whole job or changes nothing and says why.

use crate::doc::{Document, Entity, Group, Id, IdSet, Layer, Prim, Shared};
use crate::geom::{BBox, BoolOp, Contour, V2, Xform, v2};
use crate::region;
use crate::text::FontLib;

/// Gap left between things placed side by side, mm.
pub const PLACE_GAP: f64 = 12.7;

// ------------------------------------------------------------------ combining

/// The solid shapes these ids stand for, in the order given: each entity with the holes drawn
/// in it. In a group (an imported part, whose outlines are separate shapes) an outline inside
/// another is a hole in it too.
fn solids(doc: &Document, ids: &[Id]) -> Vec<Vec<Contour>> {
    let ents: Vec<&Entity> = ids.iter().filter_map(|id| doc.entity(*id)).filter(|e| e.contours.iter().any(|c| c.closed)).collect();
    let mut out: Vec<(Option<Id>, Vec<Contour>)> = vec![];
    let mut groups: Vec<Id> = vec![];
    for e in &ents {
        match e.group {
            None => out.push((None, region::weld(&e.contours))),
            Some(g) if groups.contains(&g) => {}
            Some(g) => {
                groups.push(g);
                let cs: Vec<Contour> = ents.iter().filter(|x| x.group == Some(g)).flat_map(|x| x.contours.iter()).filter(|c| c.closed).cloned().collect();
                let nest = region::nesting(&cs);
                // One shape per solid outline (even depth), with the holes directly in it.
                for i in (0..cs.len()).filter(|&i| nest.depth[i].is_multiple_of(2)) {
                    out.push((Some(g), std::iter::once(i).chain(nest.children(i)).map(|k| cs[k].clone()).collect()));
                }
            }
        }
    }
    out.into_iter().map(|x| x.1).filter(|s| !s.is_empty()).collect()
}

/// Union, subtract or intersect shapes; the first id is the one the others are taken from. Holes
/// stay holes, and open paths among the shapes are kept as they are. Returns the new shape.
pub fn boolean(doc: &mut Document, ids: &[Id], op: BoolOp) -> Result<Id, String> {
    let shapes = solids(doc, ids);
    if shapes.len() < 2 {
        return Err("pick at least two closed shapes".into());
    }
    let out = region::combine(&shapes, op);
    if out.is_empty() {
        return Err("nothing is left after that, so the shapes weren't changed".into());
    }
    replace_closed(doc, ids, out)
}

/// Merge overlapping shapes into one clean set of outlines. Returns the new shape and how many
/// outlines it has.
pub fn weld(doc: &mut Document, ids: &[Id]) -> Result<(Id, usize), String> {
    let cs: Vec<Contour> = doc.picked(ids).iter().flat_map(|e| e.contours.clone()).collect();
    let out = region::weld(&cs);
    if out.is_empty() {
        return Err("pick closed shapes to weld".into());
    }
    let n = out.len();
    Ok((replace_closed(doc, ids, out)?, n))
}

/// Cut stencil bridges so pieces inside cut-outs stay attached.
pub fn bridges(doc: &mut Document, ids: &[Id], width: f64, vertical: bool) -> Result<Id, String> {
    let cs: Vec<Contour> = doc.picked(ids).iter().flat_map(|e| e.contours.iter().filter(|c| c.closed).cloned().collect::<Vec<_>>()).collect();
    if cs.is_empty() {
        return Err("pick closed shapes to bridge".into());
    }
    if !region::nesting(&cs).parent.iter().any(|p| p.is_some()) {
        return Err("nothing there would drop out: no outline sits inside another".into());
    }
    let out = crate::generators::add_bridges(&cs, width, vertical, false);
    if out.is_empty() {
        return Err("bridges that wide would fill the whole shape: make them narrower".into());
    }
    replace_closed(doc, ids, out)
}

/// Put `out` in the place of the closed outlines of `ids`, on the first shape's layer and in its
/// group. Open paths stay where they were.
fn replace_closed(doc: &mut Document, ids: &[Id], out: Vec<Contour>) -> Result<Id, String> {
    let first = ids.iter().filter_map(|id| doc.entity(*id)).find(|e| e.contours.iter().any(|c| c.closed)).ok_or("no closed shapes")?;
    let (layer, group) = (first.layer, first.group);
    for id in ids {
        let Some(e) = doc.entity_mut(*id) else { continue };
        if e.contours.iter().any(|c| c.closed) {
            e.contours.retain(|c| !c.closed);
            e.prim = None;
        }
    }
    let empty: Vec<Id> = doc.picked(ids).iter().filter(|e| e.contours.is_empty()).map(|e| e.id).collect();
    doc.remove_entities(&empty);
    let id = doc.add_entity(layer, out, None);
    doc.entity_mut(id).unwrap().group = group;
    Ok(id)
}

pub struct Joined {
    pub ids: Vec<Id>,
    pub open_before: usize,
    /// How many of the joined paths are closed loops now.
    pub closed: usize,
}

/// Join open paths whose ends meet within `tol`. Only paths on the same layer are joined to each
/// other; closed outlines are left alone.
pub fn join(doc: &mut Document, ids: &[Id], tol: f64) -> Result<Joined, String> {
    let ents = doc.picked(ids);
    let mut layers: Vec<Id> = vec![];
    for e in ents.iter().filter(|e| e.contours.iter().any(|c| !c.closed)) {
        if !layers.contains(&e.layer) {
            layers.push(e.layer);
        }
    }
    if layers.is_empty() {
        return Err("there are no open paths there to join".into());
    }
    let mut r = Joined { ids: vec![], open_before: 0, closed: 0 };
    for layer in layers {
        let with: Vec<&Shared<Entity>> = ents.iter().filter(|e| e.layer == layer && e.contours.iter().any(|c| !c.closed)).collect();
        let group = with[0].group;
        let open: Vec<Contour> = with.iter().flat_map(|e| e.contours.iter().filter(|c| !c.closed).cloned()).collect();
        r.open_before += open.len();
        for e in &with {
            let keep: Vec<Contour> = e.contours.iter().filter(|c| c.closed).cloned().collect();
            if keep.is_empty() {
                doc.remove_entities(&[e.id]);
            } else if let Some(x) = doc.entity_mut(e.id) {
                x.contours = keep;
                x.prim = None;
            }
        }
        for c in crate::import::chain(open, tol) {
            r.closed += c.closed as usize;
            let id = doc.add_entity(layer, vec![c], None);
            doc.entity_mut(id).unwrap().group = group;
            r.ids.push(id);
        }
    }
    r.ids.extend(ents.iter().map(|e| e.id).filter(|id| doc.entity(*id).is_some()));
    Ok(r)
}

/// Split shapes into one shape per outline.
pub fn explode(doc: &mut Document, ids: &[Id]) -> Vec<Id> {
    let mut out = vec![];
    for e in doc.picked(ids) {
        if e.contours.len() <= 1 {
            if let Some(x) = doc.entity_mut(e.id).filter(|x| x.prim.is_some()) {
                x.prim = None;
            }
            out.push(e.id);
            continue;
        }
        doc.remove_entities(&[e.id]);
        for c in &e.contours {
            let id = doc.add_entity(e.layer, vec![c.clone()], None);
            doc.entity_mut(id).unwrap().group = e.group;
            out.push(id);
        }
    }
    out
}

/// New outlines `dist` away from these. A shape grows as a piece of metal: its outside moves out
/// and the holes drawn in it get smaller. Open paths move to the left of their direction.
pub fn offset(doc: &mut Document, ids: &[Id], dist: f64, keep_original: bool) -> Result<Vec<Id>, String> {
    sane(dist)?;
    let mut made = vec![];
    for e in doc.picked(ids) {
        let cs = &e.contours;
        let nest = region::nesting(cs);
        let mut out: Vec<Contour> = cs.iter().filter(|c| !c.closed).flat_map(|c| crate::geom::offset(c, dist)).collect();
        // Each solid outline moved out, less the holes in it moved in; pieces that grew into
        // each other become one.
        let mut pieces: Vec<Vec<Contour>> = vec![];
        for i in (0..cs.len()).filter(|&i| cs[i].closed && nest.depth[i].is_multiple_of(2)) {
            let outside = crate::geom::offset_outward(&cs[i], dist);
            let holes: Vec<Vec<Contour>> = nest.children(i).flat_map(|k| crate::geom::offset_outward(&cs[k], -dist)).map(|h| vec![h]).collect();
            pieces.push(if holes.is_empty() || outside.is_empty() { outside } else { region::combine(&[vec![outside], holes].concat(), BoolOp::Subtract) });
        }
        pieces.retain(|p| !p.is_empty());
        out.extend(if pieces.len() == 1 { pieces.remove(0) } else { region::combine(&pieces, BoolOp::Union) });
        if !out.is_empty() {
            made.push((e, out));
        }
    }
    if made.is_empty() {
        return Err("nothing is left at that distance, so nothing was changed".into());
    }
    let mut new = vec![];
    for (e, out) in made {
        let id = doc.add_entity(e.layer, out, None);
        doc.entity_mut(id).unwrap().group = e.group.filter(|_| !keep_original);
        if !keep_original {
            doc.remove_entities(&[e.id]);
        }
        new.push(id);
    }
    Ok(new)
}

/// A distance no sheet is big enough for is a slip of the keyboard, and working it out could
/// take minutes.
fn sane(dist: f64) -> Result<(), String> {
    if dist.abs() <= 20_000.0 { Ok(()) } else { Err("that distance is bigger than any sheet: check the number".into()) }
}

/// A solid plate `dist` bigger all round than the art, one shape per piece.
pub fn backing_plate(doc: &mut Document, ids: &[Id], dist: f64, layer: Id) -> Result<Vec<Id>, String> {
    sane(dist)?;
    let cs: Vec<Contour> = doc.picked(ids).iter().flat_map(|e| e.contours.clone()).collect();
    let out = crate::generators::outline(&cs, dist);
    if out.is_empty() {
        return Err("no closed shapes to put a plate behind".into());
    }
    Ok(out.into_iter().map(|c| doc.add_entity(layer, vec![c], None)).collect())
}

/// Rewrite each outline of these shapes with `f`. A shape it leaves as it was keeps its
/// parameters (a circle stays a circle).
fn rework(doc: &mut Document, ids: &[Id], mut f: impl FnMut(&Contour) -> Contour) {
    for e in doc.picked(ids) {
        let new: Vec<Contour> = e.contours.iter().map(&mut f).collect();
        if new != e.contours
            && let Some(x) = doc.entity_mut(e.id)
        {
            x.contours = new;
            x.prim = None;
        }
    }
}

/// Round (or chamfer) every sharp corner. Returns how many, and how many of those had to be
/// made smaller because the edges beside them are short.
pub fn corners(doc: &mut Document, ids: &[Id], radius: f64, chamfer: bool) -> Result<(usize, usize), String> {
    let (mut n, mut smaller) = (0, 0);
    rework(doc, ids, |c| {
        let (c, a, b) = crate::curves::fillet_corners(c, radius, chamfer);
        n += a;
        smaller += b;
        c
    });
    if n == 0 { Err("there are no sharp corners between straight edges there".into()) } else { Ok((n, smaller)) }
}

/// Re-fit dense paths into fewer lines and arcs. Returns (points before, points after).
pub fn simplify(doc: &mut Document, ids: &[Id], tol: f64) -> (usize, usize) {
    let (mut before, mut after) = (0, 0);
    rework(doc, ids, |c| {
        let s = crate::curves::simplify(c, tol);
        before += c.verts.len();
        after += s.verts.len();
        s
    });
    (before, after)
}

// ------------------------------------------------------------------ copy and paste

/// Copied shapes with the layers and groups they were on, so they land on the same ones in
/// another drawing.
#[derive(Clone, Default)]
pub struct Clip {
    pub entities: Vec<Shared<Entity>>,
    layers: Vec<Layer>,
    groups: Vec<Group>,
}

impl Clip {
    pub fn copy(doc: &Document, ids: &[Id]) -> Clip {
        let entities = doc.picked(ids);
        let layers = doc.layers.iter().filter(|l| entities.iter().any(|e| e.layer == l.id)).cloned().collect();
        let groups = doc.groups.iter().filter(|g| entities.iter().any(|e| e.group == Some(g.id))).cloned().collect();
        Clip { entities, layers, groups }
    }
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }
    pub fn bbox(&self) -> BBox {
        self.entities.iter().fold(BBox::EMPTY, |b, e| b.union(&e.bbox()))
    }

    /// Paste a copy moved by `by`. Layers go by name (the numbers mean something else in another
    /// drawing); one that isn't here is made, still cut or not cut as it was.
    pub fn paste(&self, doc: &mut Document, by: V2, fonts: Option<&FontLib>) -> Vec<Id> {
        let mut layer = std::collections::HashMap::new();
        for l in &self.layers {
            let id = match doc.layers.iter().find(|x| x.name.eq_ignore_ascii_case(&l.name)) {
                Some(x) => x.id,
                None => {
                    let id = doc.add_layer(&l.name);
                    let n = doc.layer_mut(id).unwrap();
                    (n.color, n.cut) = (l.color, l.cut);
                    id
                }
            };
            layer.insert(l.id, id);
        }
        let group: std::collections::HashMap<Id, Id> = self.groups.iter().map(|g| (g.id, doc.add_group(&g.name))).collect();
        let fallback = doc.default_layer();
        let mut ids = vec![];
        for e in &self.entities {
            let mut e = (**e).clone();
            e.id = doc.new_id();
            e.layer = layer.get(&e.layer).copied().unwrap_or(fallback);
            e.group = e.group.and_then(|g| group.get(&g).copied());
            e.transform(&Xform::translate(by), fonts);
            ids.push(e.id);
            doc.entities.push(e.into());
        }
        ids
    }
}

// ------------------------------------------------------------------ adding things

/// Everything a pattern in this shape has to keep clear of: its outline, and the closed shapes
/// already inside it.
pub fn pattern_area(doc: &Document, id: Id) -> Result<(Contour, Vec<Contour>), String> {
    let e = doc.entity(id).ok_or_else(|| format!("there is no shape {id}"))?;
    let outer = e.contours.iter().filter(|c| c.closed).max_by(|a, b| a.area().abs().total_cmp(&b.area().abs())).ok_or("only a closed shape can be filled")?.clone();
    let bb = outer.bbox();
    let holes = doc.entities.iter().flat_map(|e| &e.contours).filter(|c| c.closed && **c != outer && bb.contains_box(&c.bbox())).cloned().collect();
    Ok((outer, holes))
}

/// Fill a closed shape with a grid of holes, on the shape's own layer. Returns the new shape and
/// how many holes it has.
pub fn pattern_fill(doc: &mut Document, id: Id, o: &crate::generators::PatternOpts) -> Result<(Id, usize), String> {
    let (outer, holes) = pattern_area(doc, id)?;
    let least = crate::generators::closest_pitch(&outer);
    if o.pitch < least {
        return Err(format!("the holes are too close together for a shape this big: space them at least {} {} apart", doc.units.fmt(least), doc.units.suffix()));
    }
    let layer = doc.entity(id).unwrap().layer;
    let cs = crate::generators::pattern_fill(&outer, &holes, o);
    if cs.is_empty() {
        return Err("no holes of that size fit: try smaller holes or a smaller margin".into());
    }
    let n = cs.len();
    Ok((doc.add_entity(layer, cs, None), n))
}

/// Add outlines as one group, a shape each.
pub fn add_grouped(doc: &mut Document, layer: Id, name: &str, cs: impl IntoIterator<Item = Contour>) -> Vec<Id> {
    let g = doc.add_group(name);
    cs.into_iter()
        .map(|c| {
            let id = doc.add_entity(layer, vec![c], None);
            doc.entity_mut(id).unwrap().group = Some(g);
            id
        })
        .collect()
}

/// Where to put something new: the sheet corner, or beside what's already there.
pub fn placement_for(doc: &Document, size: V2) -> V2 {
    let existing = doc.bbox();
    if existing.is_empty() {
        return v2(PLACE_GAP, PLACE_GAP);
    }
    let right = v2(existing.max.x + PLACE_GAP, PLACE_GAP);
    if right.x + size.x <= doc.sheet.w { right } else { v2(PLACE_GAP, existing.max.y + PLACE_GAP) }
}

/// Outlines moved so they sit beside what's already drawn, never on top of it.
pub fn placed_beside(doc: &Document, cs: Vec<Contour>) -> Vec<Contour> {
    let bb = cs.iter().fold(BBox::EMPTY, |b, c| b.union(&c.bbox()));
    if bb.is_empty() {
        return cs;
    }
    let xf = Xform::translate(placement_for(doc, bb.size()) - bb.min);
    cs.iter().map(|c| c.transformed(&xf)).collect()
}

/// Add an imported file as one group, on layers named as in the file. `place` puts it beside
/// what's already there instead of at the file's own coordinates.
pub fn add_imported(doc: &mut Document, mut imp: crate::import::Imported, name: &str, place: bool) -> Vec<Id> {
    let bb = imp.bbox();
    if place && !bb.is_empty() {
        imp.transform(&Xform::translate(placement_for(doc, bb.size()) - bb.min));
    }
    let g = doc.add_group(name);
    let single = imp.layers.len() == 1;
    let mut ids = vec![];
    for (lname, cs) in imp.layers {
        // A file that names no layers of its own goes on the first one here.
        let layer = if single && (lname == "0" || lname == "SVG") { doc.default_layer() } else { doc.layer_named(&lname) };
        for c in cs {
            let id = doc.add_entity(layer, vec![c], None);
            doc.entity_mut(id).unwrap().group = Some(g);
            ids.push(id);
        }
    }
    ids
}

/// Put a stack's layers on the sheet: the top layer replaces the original art in place, each
/// layer below goes to the right of the one above. Returns ids per layer.
pub fn place_stack(doc: &mut Document, original: &[Id], layers: Vec<Vec<Contour>>, gap: f64) -> Vec<Vec<Id>> {
    let mut x = doc.bbox_of(original).min.x;
    doc.remove_entities(original);
    let mut out = vec![];
    for (k, cs) in layers.into_iter().enumerate() {
        let lb = cs.iter().fold(BBox::EMPTY, |b, c| b.union(&c.bbox()));
        let shift = if k == 0 { V2::ZERO } else { v2(x - lb.min.x, 0.0) };
        x = lb.max.x + shift.x + gap;
        let layer = doc.layer_named(&if k == 0 { "Stack 1 (top)".to_string() } else { format!("Stack {}", k + 1) });
        let xf = Xform::translate(shift);
        out.push(add_grouped(doc, layer, &format!("Stack layer {}", k + 1), cs.iter().map(|c| c.transformed(&xf))));
    }
    out
}

/// Trim the line or arc nearest `at` back to where other shapes cross it. Returns how many
/// pieces of it are left. Sketches are trimmed with their own tool.
pub fn trim(doc: &mut Document, at: V2, reach: f64) -> Result<usize, String> {
    let near = |e: &Entity| e.contours.iter().enumerate().map(|(k, c)| (k, c.distance(at))).min_by(|a, b| a.1.total_cmp(&b.1));
    let (id, ci, d) = doc
        .entities
        .iter()
        .filter(|e| !matches!(e.prim, Some(Prim::Sketch(_))))
        .filter_map(|e| near(e).map(|(k, d)| (e.id, k, d)))
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .ok_or("nothing to trim")?;
    if d > reach {
        return Err(format!("no line or arc within {:.0} mm of that point", reach));
    }
    let target = &doc.entity(id).unwrap().contours[ci];
    let cutters: Vec<&Contour> = doc.entities.iter().flat_map(|e| e.contours.iter().enumerate().filter(move |(k, _)| !(e.id == id && *k == ci)).map(|(_, c)| c)).collect();
    let rest = crate::geom::trim_contour(target, &cutters, at).ok_or("nothing to trim")?;
    let n = rest.len();
    let e = doc.entity_mut(id).unwrap();
    e.prim = None;
    e.contours.splice(ci..=ci, rest);
    if e.contours.is_empty() {
        doc.remove_entities(&[id]);
    }
    Ok(n)
}

/// `cols` × `rows` copies with `gap` between them, the originals being the first. Returns the
/// ids of the new shapes.
pub fn array(doc: &mut Document, ids: &[Id], cols: usize, rows: usize, gap: V2) -> Result<Vec<Id>, String> {
    let bb = doc.bbox_of(ids);
    if bb.is_empty() {
        return Err("nothing to copy".into());
    }
    let set = IdSet::new(ids);
    let n = doc.entities.iter().filter(|e| set.has(e.id)).count();
    if cols.saturating_mul(rows).saturating_mul(n) > 100_000 {
        return Err(format!("{cols} × {rows} copies of {n} shapes is too many (over 100,000 shapes): copy fewer shapes or make a smaller array"));
    }
    let mut all = vec![];
    for k in 1..cols * rows {
        all.extend(doc.duplicate(ids, v2((k % cols) as f64 * (bb.w() + gap.x), (k / cols) as f64 * (bb.h() + gap.y))));
    }
    Ok(all)
}

/// `count` in all, spread over `degrees` round `center`; the originals are the first. `turn` =
/// each copy is turned to match its place, else they all keep facing the same way.
pub fn array_round(doc: &mut Document, ids: &[Id], count: usize, degrees: f64, center: V2, turn: bool, fonts: Option<&FontLib>) -> Result<Vec<Id>, String> {
    let bb = doc.bbox_of(ids);
    if bb.is_empty() {
        return Err("nothing to copy".into());
    }
    // All the way round, the last one would land on the first.
    let gaps = if (degrees.abs() - 360.0).abs() < 1e-6 { count } else { count.saturating_sub(1) };
    let step = degrees.to_radians() / gaps.max(1) as f64;
    let mut all = vec![];
    for k in 1..count {
        let a = step * k as f64;
        let from = bb.center();
        let xf = if turn { Xform::about(center, Xform::rotate(a)) } else { Xform::translate(center + (from - center).rot(a) - from) };
        let new = doc.duplicate(ids, V2::ZERO);
        doc.transform_entities(&new, &xf, fonts);
        all.extend(new);
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(doc: &Document) -> f64 {
        region::net_area(&doc.entities.iter().flat_map(|e| e.contours.iter()).collect::<Vec<_>>())
    }

    #[test]
    fn an_imported_plate_keeps_its_holes_in_a_union() {
        // Imports make a shape per outline, tied together by a group.
        let mut d = Document::default();
        let l = d.default_layer();
        let mut ids = add_grouped(&mut d, l, "Plate", [Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0)), Contour::circle(v2(30.0, 30.0), 10.0)]);
        ids.push(d.add_entity(l, vec![Contour::rect(v2(90.0, 40.0), v2(140.0, 60.0))], None));
        boolean(&mut d, &ids, BoolOp::Union).unwrap();
        let want = 10000.0 + 40.0 * 20.0 - std::f64::consts::PI * 100.0;
        assert!((area(&d) - want).abs() < 0.01, "{} {want}", area(&d));
        // A script's overlapping shapes are in one group too, and still add up.
        let mut d = Document::default();
        let l = d.default_layer();
        let ids = add_grouped(&mut d, l, "Script", [Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0)), Contour::rect(v2(5.0, 0.0), v2(15.0, 10.0))]);
        boolean(&mut d, &ids, BoolOp::Union).unwrap();
        assert!((area(&d) - 150.0).abs() < 0.01);
    }

    #[test]
    fn combining_leaves_open_paths_alone() {
        let mut d = Document::default();
        let l = d.default_layer();
        let a = d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0))], None);
        let b = d.add_entity(l, vec![Contour::rect(v2(5.0, 0.0), v2(15.0, 10.0))], None);
        let line = d.add_entity(l, vec![Contour::line(v2(0.0, 0.0), v2(50.0, 50.0))], None);
        boolean(&mut d, &[a, b, line], BoolOp::Union).unwrap();
        assert!(d.entity(line).is_some());
        assert_eq!(d.entities.len(), 2);
    }

    #[test]
    fn growing_a_washer_shrinks_its_hole() {
        let mut d = Document::default();
        let l = d.default_layer();
        let w = d.add_entity(l, vec![Contour::circle(V2::ZERO, 20.0), Contour::circle(V2::ZERO, 10.0)], None);
        let n = offset(&mut d, &[w], 1.0, false).unwrap();
        let mut r: Vec<f64> = d.entity(n[0]).unwrap().contours.iter().map(|c| c.bbox().w() / 2.0).collect();
        r.sort_by(f64::total_cmp);
        assert!((r[0] - 9.0).abs() < 1e-6 && (r[1] - 21.0).abs() < 1e-6, "{r:?}");
        // So big a shrink that nothing's left: refused, the washer stays.
        assert!(offset(&mut d, &n, -50.0, false).is_err());
        assert_eq!(d.entities.len(), 1);
    }

    #[test]
    fn join_never_mixes_layers_or_touches_closed_shapes() {
        let mut d = Document::default();
        let (cut, bend) = (d.default_layer(), d.layer_named("BEND"));
        let a = d.add_entity(cut, vec![Contour::line(v2(0.0, 0.0), v2(10.0, 0.0))], None);
        let b = d.add_entity(cut, vec![Contour::line(v2(10.0, 0.0), v2(10.0, 10.0))], None);
        let c = d.add_entity(bend, vec![Contour::line(v2(10.0, 10.0), v2(0.0, 0.0))], None);
        let circle = Prim::Circle { c: v2(50.0, 50.0), r: 5.0 };
        let k = d.add_entity(cut, circle.build(None), Some(circle));
        let r = join(&mut d, &[a, b, c, k], 0.1).unwrap();
        assert_eq!((r.open_before, r.closed, d.entities.len()), (3, 0, 3));
        assert!(d.entity(k).unwrap().prim.is_some(), "the circle lost its parameters");
        assert!(join(&mut d, &[k], 0.1).is_err());
    }

    #[test]
    fn pasting_into_another_drawing_goes_by_layer_name() {
        let mut from = Document::default();
        let plate = from.layer_named("Plate");
        let bend = from.layer_named("BEND_UP");
        let ids = add_grouped(&mut from, plate, "Part", [Contour::circle(V2::ZERO, 5.0), Contour::circle(V2::ZERO, 2.0)]);
        let e = from.add_entity(bend, vec![Contour::line(V2::ZERO, v2(5.0, 0.0))], None);
        let clip = Clip::copy(&from, &[ids[0], ids[1], e]);
        // Here the same layer numbers mean other layers.
        let mut to = Document::default();
        to.layer_named("Notes");
        to.layer_named("Plate");
        let new = clip.paste(&mut to, V2::ZERO, None);
        let layer = |id: Id| to.layer(to.entity(id).unwrap().layer).unwrap().clone();
        assert_eq!(layer(new[0]).name, "Plate");
        assert_eq!((layer(new[2]).name.as_str(), layer(new[2]).cut), ("BEND_UP", false));
        let g = to.entity(new[0]).unwrap().group;
        assert!(g.is_some() && g == to.entity(new[1]).unwrap().group);
    }

    #[test]
    fn corners_and_arrays_say_when_they_cant() {
        let mut d = Document::default();
        let l = d.default_layer();
        let sq = d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0))], None);
        assert_eq!(corners(&mut d, &[sq], 2.0, false).unwrap(), (4, 0));
        assert!(corners(&mut d, &[sq], 2.0, false).is_err(), "nothing sharp left");
        let small = d.add_entity(l, vec![Contour::rect(v2(20.0, 0.0), v2(21.0, 1.0))], None);
        assert_eq!(corners(&mut d, &[small], 2.0, false).unwrap(), (4, 4));
        d.remove_entities(&[small]);
        assert_eq!(array(&mut d, &[sq], 3, 2, v2(5.0, 5.0)).unwrap().len(), 5);
        let bb = d.bbox();
        assert!((bb.w() - 40.0).abs() < 1e-9 && (bb.h() - 25.0).abs() < 1e-9);
        // Round a point: four in a full turn, a quarter apart, none on top of the first.
        let mut r = Document::default();
        let l = r.default_layer();
        let c = r.add_entity(l, vec![Contour::circle(v2(10.0, 0.0), 1.0)], None);
        let ids = array_round(&mut r, &[c], 4, 360.0, V2::ZERO, true, None).unwrap();
        let at: Vec<V2> = ids.iter().map(|i| r.entity(*i).unwrap().bbox().center()).collect();
        for (p, want) in at.iter().zip([v2(0.0, 10.0), v2(-10.0, 0.0), v2(0.0, -10.0)]) {
            assert!(p.dist(want) < 1e-6, "{p:?} {want:?}");
        }
        assert!(array(&mut d, &[sq], 5000, 5000, v2(1.0, 1.0)).is_err());
    }
}
