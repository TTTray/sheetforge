//! Importers: DXF, SVG, raster images (traced), and G-code (for preview).

use crate::curves::{fit_arcs, flatten_cubic, flatten_quad};
use crate::gcode;
use crate::geom::{Contour, V2, Vertex, Xform, v2};
use std::collections::HashMap;

/// What came out of an import: contours sorted into named layers, in mm.
#[derive(Default, Debug)]
pub struct Imported {
    pub layers: Vec<(String, Vec<Contour>)>,
    pub warnings: Vec<String>,
    /// For traced pictures: the whole picture's size in the output units (mm), so a preview can
    /// lay the paths over the image.
    pub image_mm: Option<V2>,
    /// The file didn't say what units it's in (a guess was made): worth asking the user.
    pub units_guessed: bool,
}

impl Imported {
    fn push(&mut self, layer: &str, c: Contour) {
        if let Some((_, v)) = self.layers.iter_mut().find(|(n, _)| n == layer) {
            v.push(c);
        } else {
            self.layers.push((layer.to_string(), vec![c]));
        }
    }
    pub fn count(&self) -> usize {
        self.layers.iter().map(|l| l.1.len()).sum()
    }
    pub fn transform(&mut self, xf: &Xform) {
        for (_, cs) in &mut self.layers {
            for c in cs {
                c.transform(xf);
            }
        }
    }
    pub fn bbox(&self) -> crate::geom::BBox {
        let mut b = crate::geom::BBox::EMPTY;
        for (_, cs) in &self.layers {
            for c in cs {
                b = b.union(&c.bbox());
            }
        }
        b
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ImportOpts {
    /// Join endpoints closer than this (mm).
    pub join_tol: f64,
    /// Fallback units for unitless files: mm per drawing unit.
    pub unitless_scale: f64,
    /// Curve flattening / arc fitting tolerance (mm).
    pub tol: f64,
}

impl Default for ImportOpts {
    fn default() -> Self {
        ImportOpts { join_tol: 0.05, unitless_scale: 25.4, tol: 0.01 }
    }
}

// ---------------------------------------------------------------------------------------------
// Chaining loose segments into contours
// ---------------------------------------------------------------------------------------------

/// The place halfway along an open contour of this length.
fn middle(c: &Contour, len: f64) -> V2 {
    let mut left = len * 0.5;
    for s in c.segs() {
        let l = s.length();
        if l >= left && l > 0.0 {
            return s.at(left / l);
        }
        left -= l;
    }
    c.end()
}

/// Join open contours whose endpoints meet into longer chains; close chains that loop.
pub fn chain(open: Vec<Contour>, tol: f64) -> Vec<Contour> {
    let key = |p: V2| ((p.x / tol).round() as i64, (p.y / tol).round() as i64);
    // The same line or arc drawn twice (common in downloaded DXFs) would join to itself and
    // fold the outline back on itself: keep one copy. Same ends and same length isn't enough,
    // the two halves of a circle have that: they have to go through the same middle too.
    let mut kept: HashMap<(i64, i64), Vec<(V2, V2, V2, f64)>> = HashMap::new();
    let open: Vec<Contour> = open
        .into_iter()
        .filter(|c| {
            if c.closed || c.verts.is_empty() {
                return true;
            }
            let (a, b, len) = (c.start(), c.end(), c.length());
            let mid = middle(c, len);
            let (kx, ky) = key(a);
            let same = |k: &(V2, V2, V2, f64)| ((k.0.near(a, tol) && k.1.near(b, tol)) || (k.0.near(b, tol) && k.1.near(a, tol))) && k.2.near(mid, tol * 2.0) && (k.3 - len).abs() < tol * 2.0;
            if (-1..=1).any(|dx| (-1..=1).any(|dy| kept.get(&(kx + dx, ky + dy)).is_some_and(|v| v.iter().any(same)))) {
                return false;
            }
            kept.entry(key(a)).or_default().push((a, b, mid, len));
            kept.entry(key(b)).or_default().push((a, b, mid, len));
            true
        })
        .collect();
    let mut pieces: Vec<Option<Contour>> = open.into_iter().map(Some).collect();
    // Endpoint index: grid cell -> list of (piece index, is_end)
    let mut grid: HashMap<(i64, i64), Vec<(usize, bool)>> = HashMap::new();
    for (i, p) in pieces.iter().enumerate() {
        let p = p.as_ref().unwrap();
        grid.entry(key(p.start())).or_default().push((i, false));
        grid.entry(key(p.end())).or_default().push((i, true));
    }
    let find = |grid: &HashMap<(i64, i64), Vec<(usize, bool)>>, pieces: &Vec<Option<Contour>>, p: V2, skip: usize| -> Option<((usize, bool), f64)> {
        // The nearest end within reach: past an edge shorter than that there are two to choose from,
        // and taking the far one leaves the edge behind.
        let mut best: Option<((usize, bool), f64)> = None;
        let (kx, ky) = key(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(list) = grid.get(&(kx + dx, ky + dy)) {
                    for &(i, is_end) in list {
                        if i == skip {
                            continue;
                        }
                        if let Some(c) = &pieces[i] {
                            let q = if is_end { c.end() } else { c.start() };
                            let d = q.dist(p);
                            if q.near(p, tol) && best.is_none_or(|b| d < b.1) {
                                best = Some(((i, is_end), d));
                            }
                        }
                    }
                }
            }
        }
        best
    };
    // Back at the start: that's the outline closed, unless a tiny edge still fits in between.
    let done = |cur: &Contour, next: Option<((usize, bool), f64)>, pieces: &Vec<Option<Contour>>| {
        let gap = cur.start().dist(cur.end());
        cur.verts.len() > 2 && gap <= tol && !next.is_some_and(|((j, _), d)| d < gap - 1e-9 && pieces[j].as_ref().is_some_and(|c| c.length() <= tol))
    };
    let mut out = vec![];
    for i in 0..pieces.len() {
        let Some(mut cur) = pieces[i].take() else { continue };
        if cur.closed {
            out.push(cur);
            continue;
        }
        // Grow forward.
        loop {
            let next = find(&grid, &pieces, cur.end(), usize::MAX);
            let Some(((j, is_end), _)) = next.filter(|_| !done(&cur, next, &pieces)) else { break };
            let mut next = pieces[j].take().unwrap();
            if is_end {
                next.reverse();
            }
            // cur's last vertex is replaced by next's first (same point).
            cur.verts.pop();
            cur.verts.extend(next.verts);
        }
        // Grow backward.
        loop {
            let next = find(&grid, &pieces, cur.start(), usize::MAX);
            let Some(((j, is_end), _)) = next.filter(|_| !done(&cur, next, &pieces)) else { break };
            let mut prev = pieces[j].take().unwrap();
            if !is_end {
                prev.reverse();
            }
            prev.verts.pop();
            prev.verts.extend(cur.verts);
            cur = prev;
        }
        // Loops of 3+ vertices, or a 2-vertex chain whose arc comes back to its start, that
        // enclose something (A→B→A folded back on itself is not a closed shape).
        if (cur.verts.len() > 2 || (cur.verts.len() == 2 && cur.verts[0].b.abs() > 0.0)) && cur.start().near(cur.end(), tol) {
            let mut c = cur.clone();
            c.verts.pop();
            c.closed = true;
            if c.area().abs() > tol * tol {
                cur = c;
            }
        }
        out.push(cur);
    }
    // A crumb left over beside an outline it belonged to would be cut as a line of its own: a
    // pierce on the edge of the part.
    if out.len() > 1 {
        let crumb: Vec<bool> = out.iter().map(|c| !c.closed && !c.verts.is_empty() && c.length() <= tol).collect();
        if crumb.iter().any(|&c| c) {
            let ix = crate::region::BoxIndex::new(out.iter().map(|c| c.bbox()).collect());
            let keep: Vec<bool> = (0..out.len())
                .map(|i| {
                    let p = out[i].start();
                    !crumb[i] || !ix.any(&crate::geom::BBox { min: p, max: p }.expand(tol), |j| !crumb[j] && out[j].distance(p) <= tol)
                })
                .collect();
            let mut k = keep.iter();
            out.retain(|_| *k.next().unwrap());
        }
    }
    out
}

/// Import a DXF or SVG by its extension. Files that don't say what units they're in are taken to
/// be in `units`. `fonts` draws any text left in an SVG.
pub fn import_file(path: &std::path::Path, units: crate::doc::Units, fonts: Option<&crate::text::FontLib>) -> Result<Imported, String> {
    let opts = ImportOpts { unitless_scale: units.scale(), ..Default::default() };
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default().as_str() {
        "dxf" => import_dxf(path, &opts),
        // read_file also finds files picked or dropped in the browser version.
        "svg" => import_svg(&crate::util::read_file(path).map_err(|e| format!("Can't read {}: {e}", path.display()))?, fonts.map(|f| f.fontdb().clone()), &opts),
        ext => Err(format!("Can't import .{ext} files: use DXF or SVG")),
    }
}

// ---------------------------------------------------------------------------------------------
// DXF
// ---------------------------------------------------------------------------------------------

pub fn import_dxf(path: &std::path::Path, opts: &ImportOpts) -> Result<Imported, String> {
    let bytes = crate::util::read_file(path).map_err(|e| format!("Can't read {}: {e}", path.display()))?;
    import_dxf_bytes(&bytes, opts)
}

pub fn import_dxf_bytes(bytes: &[u8], opts: &ImportOpts) -> Result<Imported, String> {
    let mut cur = std::io::Cursor::new(bytes);
    let frozen = frozen_layers(bytes);
    match dxf::Drawing::load(&mut cur) {
        Ok(drawing) => import_dxf_drawing(&drawing, opts, &frozen),
        Err(first) => {
            // Many art sites write sloppy DXF (e.g. "1.0E 20" floats). Clean it up and retry.
            let fixed = sanitize_dxf(bytes);
            let mut cur = std::io::Cursor::new(fixed);
            let drawing = dxf::Drawing::load(&mut cur).map_err(|_| format!("DXF read error: {first}"))?;
            let mut imp = import_dxf_drawing(&drawing, opts, &frozen)?;
            imp.warnings.push("File had formatting errors that were repaired".into());
            Ok(imp)
        }
    }
}

/// Repair common malformations in ASCII DXF: floats like "1.0E 20" / "1.0E+ 20", stray spaces.
pub fn sanitize_dxf(bytes: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (body, nl) = match line.strip_suffix("\r\n") {
            Some(b) => (b, "\r\n"),
            None => match line.strip_suffix('\n') {
                Some(b) => (b, "\n"),
                None => (line, ""),
            },
        };
        let t = body.trim();
        let looks_float = !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || " .eE+-".contains(c)) && t.chars().any(|c| c.is_ascii_digit());
        if looks_float && t.contains(' ') {
            let compact: String = t.chars().filter(|c| *c != ' ').collect();
            let compact = match compact.find(['e', 'E']) {
                Some(i) if !compact[i + 1..].starts_with(['+', '-']) => format!("{}E+{}", &compact[..i], &compact[i + 1..]),
                _ => compact,
            };
            out.push_str(&compact);
        } else {
            out.push_str(body);
        }
        out.push_str(nl);
    }
    out.into_bytes()
}

fn dxf_scale(u: dxf::enums::Units, fallback: f64) -> f64 {
    use dxf::enums::Units as U;
    match u {
        U::Inches => 25.4,
        U::Feet => 304.8,
        U::Millimeters => 1.0,
        U::Centimeters => 10.0,
        U::Meters => 1000.0,
        U::Mils => 0.0254,
        U::Microns => 0.001,
        U::Yards => 914.4,
        U::Decimeters => 100.0,
        _ => fallback,
    }
}

/// Layers frozen in a (text) DXF: hidden there just like ones switched off, but the reader drops
/// that flag.
fn frozen_layers(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text.lines().map(|l| l.trim());
    let mut out = vec![];
    let (mut in_layer, mut name, mut flags) = (false, String::new(), 0i64);
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        match code {
            "0" => {
                if in_layer && flags & 1 == 1 {
                    out.push(std::mem::take(&mut name));
                }
                // The tables come before any shapes.
                if value == "ENDSEC" && !out.is_empty() || value == "LINE" || value == "LWPOLYLINE" {
                    break;
                }
                (in_layer, flags) = (value == "LAYER", 0);
            }
            "2" if in_layer => name = value.to_string(),
            "70" if in_layer => flags = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    out
}

fn import_dxf_drawing(drawing: &dxf::Drawing, opts: &ImportOpts, frozen: &[String]) -> Result<Imported, String> {
    use dxf::enums::Units as U;
    let du = drawing.header.default_drawing_units;
    let known = matches!(du, U::Inches | U::Feet | U::Millimeters | U::Centimeters | U::Meters | U::Mils | U::Microns | U::Yards | U::Decimeters);
    // No $INSUNITS: a drawing marked metric ($MEASUREMENT, common in R12/R14 exports) is mm.
    let metric = du == U::Unitless && drawing.header.drawing_units == dxf::enums::DrawingUnits::Metric;
    let scale = if metric { 1.0 } else { dxf_scale(du, opts.unitless_scale) };
    let blocks: HashMap<String, &dxf::Block> = drawing.blocks().map(|b| (b.name.clone(), b)).collect();
    let mut loose: HashMap<String, Vec<Contour>> = HashMap::new();
    let mut out = Imported::default();
    let mut skipped: HashMap<&'static str, usize> = HashMap::new();
    let root = Xform::scale(scale, scale);
    // Layers that should never be cut: switched off or frozen in the DXF, or AutoCAD's Defpoints.
    let hidden: std::collections::HashSet<String> = drawing.layers().filter(|l| !l.is_layer_on || frozen.iter().any(|f| f.eq_ignore_ascii_case(&l.name)) || l.name.eq_ignore_ascii_case("defpoints")).map(|l| l.name.clone()).collect();
    let mut hidden_count = 0usize;
    DXF_BUDGET.with(|b| b.set(DXF_MAX_ENTITIES));
    DXF_HIDDEN.with(|h| *h.borrow_mut() = hidden.clone());
    for e in drawing.entities() {
        // Paper space (layouts: title blocks, viewports, notes) isn't the part.
        if hidden.contains(&e.common.layer) || !e.common.is_visible || e.common.is_in_paper_space {
            hidden_count += 1;
            continue;
        }
        dxf_entity(e, &root, &blocks, &mut loose, &mut out, &mut skipped, opts, 0, None);
    }
    if hidden_count > 0 {
        out.warnings.push(format!("Skipped {hidden_count} entities on hidden, frozen or Defpoints layers or in paper space"));
    }
    if DXF_BUDGET.with(|b| b.get()) == 0 {
        out.warnings.push(format!("Stopped after {DXF_MAX_ENTITIES} shapes: the file repeats blocks far too many times (a broken or hostile DXF)"));
    }
    let mut names: Vec<String> = loose.keys().cloned().collect();
    names.sort();
    for name in names {
        let pieces = loose.remove(&name).unwrap();
        for c in chain(pieces, opts.join_tol) {
            out.push(&name, c);
        }
    }
    for (k, n) in skipped {
        out.warnings.push(format!("Skipped {n} {k} entit{}", if n == 1 { "y" } else { "ies" }));
    }
    if metric {
        out.warnings.push("DXF has no units set but is marked metric: read as millimetres".into());
    } else if !known {
        out.units_guessed = true;
        if du == U::Unitless {
            out.warnings.push(format!("DXF has no units set; assumed 1 unit = {} mm", opts.unitless_scale));
        } else {
            out.warnings.push(format!("DXF units {du:?} aren't supported; assumed 1 unit = {} mm", opts.unitless_scale));
        }
    }
    Ok(out)
}

/// Most entities one DXF may expand to (block inserts and arrays multiply): stops a tiny file
/// from asking for billions of copies.
const DXF_MAX_ENTITIES: usize = 2_000_000;
thread_local! {
    static DXF_BUDGET: std::cell::Cell<usize> = const { std::cell::Cell::new(DXF_MAX_ENTITIES) };
    /// Layers of the drawing being imported that are switched off (or Defpoints).
    static DXF_HIDDEN: std::cell::RefCell<std::collections::HashSet<String>> = std::cell::RefCell::new(Default::default());
}

#[allow(clippy::too_many_arguments)]
fn dxf_entity(
    e: &dxf::entities::Entity,
    xf: &Xform,
    blocks: &HashMap<String, &dxf::Block>,
    loose: &mut HashMap<String, Vec<Contour>>,
    out: &mut Imported,
    skipped: &mut HashMap<&'static str, usize>,
    opts: &ImportOpts,
    depth: usize,
    parent_layer: Option<&str>,
) {
    use dxf::entities::EntityType as T;
    // Inside blocks too: hidden entities and ones on switched-off or Defpoints layers are never
    // cut (top-level ones are filtered and counted by the caller).
    if depth > 0 && (!e.common.is_visible || DXF_HIDDEN.with(|h| h.borrow().contains(&e.common.layer))) {
        *skipped.entry("hidden entity inside a block").or_default() += 1;
        return;
    }
    // Every entity (and every block copy) spends from the budget; at zero, stop.
    if DXF_BUDGET.with(|b| {
        let left = b.get();
        if left == 0 {
            return true;
        }
        b.set(left - 1);
        false
    }) {
        return;
    }
    let layer_raw = e.common.layer.as_str();
    let layer = if layer_raw == "0" { parent_layer.unwrap_or("0") } else { layer_raw };
    let p = |pt: &dxf::Point| v2(pt.x, pt.y);
    let add = |c: Contour, loose: &mut HashMap<String, Vec<Contour>>, out: &mut Imported| {
        let c = c.transformed(xf);
        if c.closed {
            out.push(layer, c);
        } else {
            loose.entry(layer.to_string()).or_default().push(c);
        }
    };
    // Arcs whose extrusion points down are mirrored in X.
    let ocs = |n: &dxf::Vector| if n.z < 0.0 { Xform::scale(-1.0, 1.0) } else { Xform::IDENTITY };
    // Curves are fitted before the block/unit scale is applied: fit to the tolerance as it will
    // be in mm, not in drawing units (an inch drawing would be 25× coarser).
    let fit_tol = {
        let det = (xf.a * xf.d - xf.b * xf.c).abs().sqrt();
        if det.is_finite() && det > 1e-12 { opts.tol / det } else { opts.tol }
    };
    match &e.specific {
        T::Line(l) => add(Contour::line(p(&l.p1), p(&l.p2)), loose, out),
        T::Circle(c) => add(Contour::circle(p(&c.center), c.radius).transformed(&ocs(&c.normal)), loose, out),
        T::Arc(a) => {
            let s = a.start_angle.to_radians();
            let e_ang = a.end_angle.to_radians();
            if !s.is_finite() || !e_ang.is_finite() {
                *skipped.entry("broken arc").or_default() += 1;
                return;
            }
            // Counter-clockwise from start to end, less than a turn; equal angles = full circle.
            // (Worked out directly: stepping by 360° from a huge angle would never finish.)
            let tau = std::f64::consts::TAU;
            let sweep = (e_ang - s).rem_euclid(tau);
            let sweep = if sweep < 1e-12 { tau } else { sweep };
            add(Contour::arc(p(&a.center), a.radius, s.rem_euclid(tau), sweep).transformed(&ocs(&a.normal)), loose, out)
        }
        T::LwPolyline(pl) => {
            let verts: Vec<Vertex> = pl.vertices.iter().map(|v| Vertex { p: v2(v.x, v.y), b: v.bulge }).collect();
            let closed = pl.is_closed();
            let mut c = Contour::new(verts, closed).transformed(&ocs(&pl.extrusion_direction));
            c.cleanup(1e-9);
            if !closed && c.verts.len() > 2 && c.start().near(c.end(), 1e-6) {
                c.verts.pop();
                c.closed = true;
            }
            add(c, loose, out)
        }
        T::Polyline(pl) => {
            // Meshes are 3D surfaces, not outlines; a spline-fit polyline's frame points aren't on
            // the curve (they'd make a zigzag).
            if pl.is_polyface_mesh() || pl.is_3d_polygon_mesh() {
                *skipped.entry("3D mesh").or_default() += 1;
                return;
            }
            let verts: Vec<Vertex> = pl.vertices().filter(|v| !v.is_spline_frame_control_point() && !v.is_polyface_mesh_vertex()).map(|v| Vertex { p: v2(v.location.x, v.location.y), b: v.bulge }).collect();
            let mut c = Contour::new(verts, pl.is_closed()).transformed(&ocs(&pl.normal));
            c.cleanup(1e-9);
            add(c, loose, out)
        }
        T::Ellipse(el) => {
            let c = p(&el.center);
            // Centre and major axis are already in world coordinates; the minor axis is
            // normal × major, which turns the other way when the normal points down.
            let major = v2(el.major_axis.x, el.major_axis.y);
            let minor = if el.normal.z < 0.0 { -major.perp() } else { major.perp() } * el.minor_axis_ratio;
            let (t0, t1) = (el.start_parameter, el.end_parameter);
            if !t0.is_finite() || !t1.is_finite() || t0.abs() > 1e6 || t1.abs() > 1e6 {
                *skipped.entry("broken ellipse").or_default() += 1;
                return;
            }
            // End after start, by at most one turn (an equal end means the full ellipse).
            let tau = std::f64::consts::TAU;
            let span = t1 - t0;
            let span = if span > 0.0 && span <= tau + 1e-9 {
                span
            } else {
                let r = span.rem_euclid(tau);
                if r < 1e-12 { tau } else { r }
            };
            let t1 = t0 + span;
            let full = (t1 - t0 - std::f64::consts::TAU).abs() < 1e-6;
            let n = 128;
            let pts: Vec<V2> = (0..=n)
                .map(|i| {
                    let t = t0 + (t1 - t0) * i as f64 / n as f64;
                    c + major * t.cos() + minor * t.sin()
                })
                .collect();
            let pts = if full { pts[..n].to_vec() } else { pts };
            add(fit_arcs(&pts, full, fit_tol), loose, out)
        }
        T::Spline(sp) => {
            let pts = spline_points(sp);
            if pts.len() >= 2 {
                let closed = sp.is_closed() || (pts.len() > 3 && pts[0].near(*pts.last().unwrap(), 1e-6));
                let pts = if closed && pts[0].near(*pts.last().unwrap(), 1e-6) { pts[..pts.len() - 1].to_vec() } else { pts };
                add(fit_arcs(&pts, closed, fit_tol), loose, out)
            }
        }
        T::Solid(s) => {
            let pts = [p(&s.first_corner), p(&s.second_corner), p(&s.fourth_corner), p(&s.third_corner)];
            add(Contour::polyline(&pts, true), loose, out)
        }
        T::Insert(ins) => {
            if depth > 16 {
                return;
            }
            // Block names aren't case-sensitive in DXF.
            let b = blocks.get(&ins.name).or_else(|| blocks.iter().find(|(k, _)| k.eq_ignore_ascii_case(&ins.name)).map(|(_, v)| v));
            if b.is_none() {
                *skipped.entry("insert of a missing block").or_default() += 1;
            }
            if let Some(b) = b {
                let local = Xform::translate(p(&ins.location))
                    .then_after(&Xform::rotate(ins.rotation.to_radians()))
                    .then_after(&Xform::scale(ins.x_scale_factor, ins.y_scale_factor))
                    .then_after(&Xform::translate(-p(&b.base_point)));
                let rows = ins.row_count.max(1);
                let cols = ins.column_count.max(1);
                if rows as i64 * cols as i64 > 100_000 {
                    *skipped.entry("block array with over 100,000 copies").or_default() += 1;
                    return;
                }
                for r in 0..rows {
                    for col in 0..cols {
                        let arr = Xform::translate(v2(col as f64 * ins.column_spacing, r as f64 * ins.row_spacing).rot(ins.rotation.to_radians()));
                        let full = xf.then_after(&arr).then_after(&local);
                        for be in &b.entities {
                            dxf_entity(be, &full, blocks, loose, out, skipped, opts, depth + 1, Some(layer));
                        }
                    }
                }
            }
        }
        T::Text(_) | T::MText(_) => *skipped.entry("text (explode text to outlines in your CAD app, or use the Text tool)").or_default() += 1,
        T::RotatedDimension(_) | T::RadialDimension(_) | T::DiameterDimension(_) | T::AngularThreePointDimension(_) | T::OrdinateDimension(_) => {
            *skipped.entry("dimension").or_default() += 1
        }
        T::ModelPoint(_) => {}
        _ => *skipped.entry("other").or_default() += 1,
    }
}

fn spline_points(sp: &dxf::entities::Spline) -> Vec<V2> {
    let deg = sp.degree_of_curve.max(1) as usize;
    let ctrl: Vec<V2> = sp.control_points.iter().map(|p| v2(p.x, p.y)).collect();
    let knots = &sp.knot_values;
    if ctrl.len() > deg && knots.len() == ctrl.len() + deg + 1 {
        let w: Vec<f64> = if sp.weight_values.len() == ctrl.len() { sp.weight_values.clone() } else { vec![1.0; ctrl.len()] };
        let (t0, t1) = (knots[deg], knots[ctrl.len()]);
        let n = (ctrl.len() * 16).clamp(32, 4000);
        return (0..=n).map(|i| de_boor(deg, knots, &ctrl, &w, t0 + (t1 - t0) * i as f64 / n as f64)).collect();
    }
    if sp.fit_points.len() >= 2 {
        return sp.fit_points.iter().map(|p| v2(p.x, p.y)).collect();
    }
    ctrl
}

fn de_boor(p: usize, u: &[f64], ctrl: &[V2], w: &[f64], t: f64) -> V2 {
    let n = ctrl.len();
    // Find knot span.
    let mut k = p;
    while k < n - 1 && t >= u[k + 1] {
        k += 1;
    }
    let mut d: Vec<(V2, f64)> = (0..=p).map(|j| (ctrl[j + k - p] * w[j + k - p], w[j + k - p])).collect();
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = j + k - p;
            let denom = u[i + p + 1 - r] - u[i];
            let a = if denom.abs() < 1e-12 { 0.0 } else { (t - u[i]) / denom };
            d[j] = (d[j - 1].0 * (1.0 - a) + d[j].0 * a, d[j - 1].1 * (1.0 - a) + d[j].1 * a);
        }
    }
    let (pt, wt) = d[p];
    if wt.abs() < 1e-12 { pt } else { pt * (1.0 / wt) }
}

// ---------------------------------------------------------------------------------------------
// SVG
// ---------------------------------------------------------------------------------------------

pub fn import_svg(data: &[u8], fontdb: Option<std::sync::Arc<fontdb::Database>>, opts: &ImportOpts) -> Result<Imported, String> {
    let uopts = usvg::Options::default();
    let resolver = match fontdb {
        Some(db) => usvg::FontdbResolver::new(move || db),
        None => usvg::FontdbResolver::default(),
    };
    let resolvers = usvg::Resolvers { font: &resolver, ..Default::default() };
    let tree = usvg::Tree::from_data(data, &uopts, &resolvers).map_err(|e| format!("SVG read error: {e}"))?;
    let px = 25.4 / 96.0;
    let h = tree.size().height() as f64;
    let mut out = Imported::default();
    let mut loose: Vec<Contour> = vec![];
    walk_svg(tree.root(), &mut |path: &usvg::Path| {
        // visibility="hidden" paths are kept by the SVG reader but shouldn't be cut.
        if !path.is_visible() {
            return;
        }
        let t = path.abs_transform();
        let map = |x: f32, y: f32| -> V2 {
            let (x, y) = (x as f64, y as f64);
            let wx = t.sx as f64 * x + t.kx as f64 * y + t.tx as f64;
            let wy = t.ky as f64 * x + t.sy as f64 * y + t.ty as f64;
            v2(wx * px, (h - wy) * px)
        };
        let mut cur: Vec<V2> = vec![];
        let flush = |cur: &mut Vec<V2>, closed: bool, out: &mut Imported, loose: &mut Vec<Contour>| {
            if cur.len() >= 2 {
                let mut pts = std::mem::take(cur);
                let closed = closed || (pts.len() > 2 && pts[0].near(*pts.last().unwrap(), 1e-6));
                if closed && pts.len() > 1 && pts[0].near(*pts.last().unwrap(), 1e-6) {
                    pts.pop();
                }
                let c = fit_arcs(&pts, closed, opts.tol);
                if c.closed {
                    out.push("SVG", c);
                } else {
                    loose.push(c);
                }
            }
            cur.clear();
        };
        let tol = opts.tol * 0.5;
        for seg in path.data().segments() {
            use usvg::tiny_skia_path::PathSegment as S;
            match seg {
                S::MoveTo(p) => {
                    flush(&mut cur, false, &mut out, &mut loose);
                    cur.push(map(p.x, p.y));
                }
                S::LineTo(p) => cur.push(map(p.x, p.y)),
                S::QuadTo(c, p) => {
                    let last = *cur.last().unwrap_or(&V2::ZERO);
                    flatten_quad(last, map(c.x, c.y), map(p.x, p.y), tol, &mut cur);
                }
                S::CubicTo(c1, c2, p) => {
                    let last = *cur.last().unwrap_or(&V2::ZERO);
                    flatten_cubic(last, map(c1.x, c1.y), map(c2.x, c2.y), map(p.x, p.y), tol, &mut cur);
                }
                S::Close => {
                    let first = cur.first().copied();
                    flush(&mut cur, true, &mut out, &mut loose);
                    if let Some(f) = first {
                        cur.push(f);
                    }
                }
            }
        }
        flush(&mut cur, false, &mut out, &mut loose);
    });
    for c in chain(loose, opts.join_tol) {
        out.push("SVG", c);
    }
    Ok(out)
}

fn walk_svg(g: &usvg::Group, f: &mut dyn FnMut(&usvg::Path)) {
    for node in g.children() {
        match node {
            usvg::Node::Group(g) => walk_svg(g, f),
            usvg::Node::Path(p) => f(p),
            usvg::Node::Text(t) => walk_svg(t.flattened(), f),
            usvg::Node::Image(_) => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Raster image tracing
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceOpts {
    /// 0..255: pixels darker than this are "metal".
    pub threshold: u8,
    pub invert: bool,
    /// Drop specks smaller than this many pixels across.
    pub speckle: usize,
    /// Corner threshold in degrees (higher = smoother).
    pub corner: i32,
    /// Output width in mm.
    pub width_mm: f64,
    pub adaptive: bool,
}

impl Default for TraceOpts {
    fn default() -> Self {
        TraceOpts { threshold: 128, invert: false, speckle: 8, corner: 60, width_mm: 12.0 * 25.4, adaptive: false }
    }
}

pub fn load_image(path: &std::path::Path) -> Result<image::RgbaImage, String> {
    let bytes = crate::util::read_file(path).map_err(|e| format!("Can't read {}: {e}", path.display()))?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("Image read error: {e}"))?;
    Ok(img.to_rgba8())
}

/// Trace a raster image into closed contours (mm), bottom-left at the origin.
pub fn trace_image(img: &image::RgbaImage, t: &TraceOpts) -> Result<Imported, String> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("The picture is empty (0 pixels)".into());
    }
    if w as u64 * h as u64 > 100_000_000 {
        return Err(format!("The picture is too big to trace ({w} × {h} pixels); shrink it below 100 megapixels"));
    }
    let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
    for p in img.pixels() {
        let [r, g, b, a] = p.0;
        // Composite onto white so transparent areas count as background.
        let af = a as f32 / 255.0;
        let mut c = [r, g, b].map(|v| (v as f32 * af + 255.0 * (1.0 - af)).round() as u8);
        if t.invert {
            c = c.map(|v| 255 - v);
        }
        pixels.extend_from_slice(&[c[0], c[1], c[2], 255]);
    }
    let cimg = vtracer::ColorImage { pixels, width: w as usize, height: h as usize };
    let mut cfg = vtracer::Config::from_preset(vtracer::Preset::Bw);
    cfg.binary_threshold = t.threshold;
    cfg.binary_adaptive = t.adaptive;
    cfg.filter_speckle = t.speckle.max(1);
    cfg.corner_threshold = t.corner;
    cfg.mode = vtracer::FitMode::Spline;
    let svg = cfg.build().map_err(|e| format!("trace: {e:?}"))?.to_svg(&cimg).map_err(|e| format!("trace: {e:?}"))?;
    let mut imp = import_svg(svg.as_bytes(), None, &ImportOpts { tol: 0.02, ..Default::default() })?;
    // SVG import assumes 96 dpi; rescale to the requested width.
    let bb = imp.bbox();
    if !bb.is_empty() {
        let px_mm = 25.4 / 96.0;
        let s = t.width_mm / (w as f64 * px_mm);
        imp.transform(&Xform::scale(s, s));
    }
    // (Black-and-white tracing returns only dark areas: a shape as big as the picture, like a
    // border frame cropped tight, is real and kept.)
    for l in &mut imp.layers {
        l.0 = "Traced".into();
    }
    Ok(imp)
}

// ---------------------------------------------------------------------------------------------
// Halftone
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HalftoneOpts {
    /// Output width in mm (height follows the image aspect).
    pub width_mm: f64,
    /// Centre-to-centre spacing, mm.
    pub pitch: f64,
    /// Smallest hole worth cutting, mm (smaller dots are dropped).
    pub min_d: f64,
    /// Largest hole, mm (leave a web: keep below pitch).
    pub max_d: f64,
    /// Dark areas become big holes (false) or light areas do (true).
    pub invert: bool,
    /// Offset alternate rows.
    pub stagger: bool,
    /// Contrast curve exponent (1 = linear).
    pub gamma: f64,
    /// Add a border plate around the pattern, mm (0 = none).
    pub border: f64,
}

impl Default for HalftoneOpts {
    fn default() -> Self {
        HalftoneOpts { width_mm: 18.0 * 25.4, pitch: 0.35 * 25.4, min_d: 0.1 * 25.4, max_d: 0.3 * 25.4, invert: false, stagger: true, gamma: 1.0, border: 0.75 * 25.4 }
    }
}

/// Turn a picture into a field of round holes whose size follows the image darkness.
pub fn halftone(img: &image::RgbaImage, o: &HalftoneOpts) -> Imported {
    let (w, h) = img.dimensions();
    let mut out = Imported::default();
    if w == 0 || h == 0 || !(o.pitch > 0.0) || !(o.width_mm > 0.0) || !o.width_mm.is_finite() {
        return out;
    }
    let scale = o.width_mm / w as f64; // mm per pixel
    let height_mm = h as f64 * scale;
    // At most ~1500 dots across the long side: a tiny pitch would mean billions of holes (and a
    // step too small to move x at all).
    let mut oc = *o;
    oc.pitch = o.pitch.max(o.width_mm.max(height_mm) / 1500.0).max(0.05);
    let o = &oc;
    let row_h = if o.stagger { o.pitch * 3f64.sqrt() / 2.0 } else { o.pitch };
    // Average brightness in a pitch-sized window around (x,y) mm (y up).
    let lum = |xm: f64, ym: f64| -> f64 {
        let r = (o.pitch / 2.0 / scale).max(0.5);
        let cx = xm / scale;
        let cy = (height_mm - ym) / scale;
        let (x0, x1) = ((cx - r).floor().max(0.0) as u32, (cx + r).ceil().min(w as f64 - 1.0) as u32);
        let (y0, y1) = ((cy - r).floor().max(0.0) as u32, (cy + r).ceil().min(h as f64 - 1.0) as u32);
        let (mut sum, mut n) = (0.0, 0.0);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let p = img.get_pixel(x, y).0;
                let a = p[3] as f64 / 255.0;
                let l = (0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64) / 255.0;
                sum += l * a + (1.0 - a);
                n += 1.0;
            }
        }
        if n > 0.0 { sum / n } else { 1.0 }
    };
    let mut holes = vec![];
    let margin = o.max_d / 2.0;
    let mut j = 0;
    let mut y = margin;
    while y <= height_mm - margin {
        let off = if o.stagger && j % 2 == 1 { o.pitch / 2.0 } else { 0.0 };
        let mut x = margin + off;
        while x <= o.width_mm - margin {
            let l = lum(x, y);
            let dark = if o.invert { l } else { 1.0 - l };
            let t = dark.clamp(0.0, 1.0).powf(o.gamma.max(0.05));
            let d = t * o.max_d;
            if d >= o.min_d {
                holes.push(Contour::circle(v2(x, y), d / 2.0));
            }
            x += o.pitch;
        }
        y += row_h;
        j += 1;
    }
    let n = holes.len();
    out.layers.push(("Halftone".into(), holes));
    if o.border > 0.0 {
        let b = o.border;
        out.layers[0].1.push(Contour::rounded_rect(v2(-b, -b), v2(o.width_mm + b, height_mm + b), b * 0.5));
    }
    out.warnings.push(format!("{n} holes"));
    out
}

// ---------------------------------------------------------------------------------------------
// G-code (preview of existing programs)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct GcodePreview {
    /// (is_rapid, polyline points) in mm.
    pub paths: Vec<(bool, Vec<V2>)>,
    pub pierces: Vec<V2>,
}

pub fn parse_gcode(text: &str) -> GcodePreview {
    let mut out = GcodePreview::default();
    // The Accumove takes a program for inches until it says otherwise; it fires with a bare M64.
    let accumove = text.lines().any(|l| l.contains("M64") && gcode::fires(&gcode::words(l)));
    let mut scale = if accumove { 25.4 } else { 1.0 };
    let mut abs = true;
    let mut ij_places = false; // after G90.1, I and J are places on the table
    let mut off = V2::ZERO; // what the program calls a place, less where that is (G92)
    let mut mode = 0; // 0,1,2,3
    let mut pos = V2::ZERO;
    let mut cur: Vec<V2> = vec![pos];
    let mut cur_rapid = true;
    let push = |out: &mut GcodePreview, cur: &mut Vec<V2>, rapid: bool, at: V2| {
        if cur.len() > 1 {
            out.paths.push((rapid, std::mem::take(cur)));
        }
        cur.clear();
        cur.push(at);
    };
    // A preview, not a cut: stop drawing past a few million points (a huge or hostile file
    // could otherwise ask for more memory than the computer has).
    const BUDGET: usize = 4_000_000;
    for (n, raw) in text.lines().enumerate() {
        if n % 1024 == 0 && out.paths.iter().map(|p| p.1.len()).sum::<usize>() + cur.len() > BUDGET {
            break;
        }
        let words = gcode::words(raw);
        scale = gcode::units(&words).unwrap_or(scale);
        if gcode::fires(&words) {
            out.pierces.push(pos);
        }
        let mut target = pos + off;
        let mut has_xy = false;
        let mut here = false;
        let mut arc = gcode::ArcWords::default();
        for &(l, v) in &words {
            match l {
                'G' => {
                    let g = (v * 10.0).round() as i32;
                    match g {
                        0 => mode = 0,
                        10 => mode = 1,
                        20 => mode = 2,
                        30 => mode = 3,
                        900 => abs = true,
                        910 => abs = false,
                        901 => ij_places = true,
                        911 => ij_places = false,
                        920 => here = true,
                        _ => {}
                    }
                }
                'X' => {
                    target.x = if abs || here { v * scale } else { target.x + v * scale };
                    has_xy = true;
                }
                'Y' => {
                    target.y = if abs || here { v * scale } else { target.y + v * scale };
                    has_xy = true;
                }
                _ => arc.take(l, v * scale),
            }
        }
        if here {
            // Not a move: from now on this spot goes by another name.
            off = target - pos;
            continue;
        }
        let turn = mode >= 2 && arc.has_centre();
        if !has_xy && !turn {
            continue;
        }
        let (from, to) = (pos + off, target);
        target = to - off;
        let rapid = mode == 0;
        if rapid != cur_rapid {
            push(&mut out, &mut cur, cur_rapid, pos);
            cur_rapid = rapid;
        }
        match mode {
            2 | 3 => {
                let (c, ccw) = (arc.centre(from, to, mode == 3, ij_places) - off, mode == 3);
                let mut draw = |a: V2, b: V2| {
                    let seg = crate::cam::Move::Arc { to: b, c, ccw }.seg(a);
                    // Coarser on big arcs so one line can't make thousands of points.
                    seg.flatten_into(0.05_f64.max(seg.length() / 512.0), &mut cur);
                };
                if turn && target.near(pos, 1e-6) {
                    // Back to where it started is all the way round.
                    let half = c * 2.0 - pos;
                    draw(pos, half);
                    draw(half, target);
                } else {
                    draw(pos, target);
                }
            }
            _ => cur.push(target),
        }
        pos = target;
    }
    push(&mut out, &mut cur, cur_rapid, pos);
    out
}

#[cfg(test)]
mod tests {
    fn dxf_text(entities: &[&[(i32, &str)]], insunits: i32) -> Vec<u8> {
        let mut t = format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n{insunits}\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
        for e in entities {
            for (c, v) in e.iter() {
                t.push_str(&format!("{c}\n{v}\n"));
            }
        }
        t.push_str("0\nENDSEC\n0\nEOF\n");
        t.into_bytes()
    }

    #[test]
    fn dxf_review_fixes() {
        let opts = ImportOpts { unitless_scale: 1.0, ..Default::default() };
        // Ellipse with its normal pointing down: stays at +X (centre and axis are world coords).
        let el: &[(i32, &str)] = &[(0, "ELLIPSE"), (8, "0"), (10, "100"), (20, "0"), (30, "0"), (11, "10"), (21, "0"), (31, "0"), (210, "0"), (220, "0"), (230, "-1"), (40, "0.5"), (41, "0"), (42, "6.283185307179586")];
        let imp = import_dxf_bytes(&dxf_text(&[el], 4), &opts).unwrap();
        let bb = imp.bbox();
        assert!((bb.center().x - 100.0).abs() < 0.01 && (bb.w() - 20.0).abs() < 0.05 && (bb.h() - 10.0).abs() < 0.05, "{bb:?}");
        // A rectangle of lines with its bottom edge drawn twice: still one closed outline.
        let l = |x1: &'static str, y1: &'static str, x2: &'static str, y2: &'static str| -> Vec<(i32, &'static str)> { vec![(0, "LINE"), (8, "0"), (10, x1), (20, y1), (30, "0"), (11, x2), (21, y2), (31, "0")] };
        let lines = [l("0", "0", "50", "0"), l("0", "0", "50", "0"), l("50", "0", "50", "30"), l("50", "30", "0", "30"), l("0", "30", "0", "0")];
        let refs: Vec<&[(i32, &str)]> = lines.iter().map(|v| v.as_slice()).collect();
        let imp = import_dxf_bytes(&dxf_text(&refs, 4), &opts).unwrap();
        let cs: Vec<&crate::geom::Contour> = imp.layers.iter().flat_map(|(_, c)| c.iter()).collect();
        assert_eq!(cs.len(), 1, "{cs:?}");
        assert!(cs[0].closed && (cs[0].area().abs() - 1500.0).abs() < 1e-6);
        // Paper space (a title block on a layout) isn't imported.
        let mut ps = l("0", "0", "10", "10");
        ps.push((67, "1"));
        let imp = import_dxf_bytes(&dxf_text(&[ps.as_slice(), lines[2].as_slice()], 4), &opts).unwrap();
        assert_eq!(imp.layers.iter().map(|(_, c)| c.len()).sum::<usize>(), 1);
        // Unitless but marked metric ($MEASUREMENT 1): millimetres, no guess.
        let mut t = String::from_utf8(dxf_text(&[lines[2].as_slice()], 0)).unwrap();
        t = t.replace("0\nENDSEC\n0\nSECTION\n2\nENTITIES", "9\n$MEASUREMENT\n70\n1\n0\nENDSEC\n0\nSECTION\n2\nENTITIES");
        let imp = import_dxf_bytes(t.as_bytes(), &ImportOpts { unitless_scale: 25.4, ..Default::default() }).unwrap();
        assert!(!imp.units_guessed);
        assert!((imp.bbox().h() - 30.0).abs() < 1e-6, "{:?}", imp.bbox());
        let imp = import_dxf_bytes(&dxf_text(&[lines[2].as_slice()], 0), &ImportOpts { unitless_scale: 25.4, ..Default::default() }).unwrap();
        assert!(imp.units_guessed);
    }

    use super::*;

    #[test]
    fn chain_square_from_lines() {
        let pts = [v2(0.0, 0.0), v2(10.0, 0.0), v2(10.0, 10.0), v2(0.0, 10.0)];
        let mut lines = vec![];
        for i in 0..4 {
            let mut l = Contour::line(pts[i], pts[(i + 1) % 4]);
            if i == 2 {
                l.reverse();
            }
            lines.push(l);
        }
        let out = chain(lines, 0.01);
        assert_eq!(out.len(), 1);
        assert!(out[0].closed);
        assert!((out[0].area().abs() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn svg_rect_and_circle() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96" viewBox="0 0 96 96">
            <rect x="0" y="0" width="96" height="48" fill="black"/>
            <circle cx="48" cy="72" r="12" fill="black"/></svg>"#;
        let imp = import_svg(svg, None, &ImportOpts::default()).unwrap();
        assert_eq!(imp.count(), 2);
        let bb = imp.bbox();
        assert!((bb.w() - 25.4).abs() < 1e-3, "{bb:?}");
    }

    #[test]
    fn halftone_gradient() {
        let mut img = image::RgbaImage::new(100, 50);
        for (x, _, p) in img.enumerate_pixels_mut() {
            let v = (x as f32 / 99.0 * 255.0) as u8; // dark on the left
            *p = image::Rgba([v, v, v, 255]);
        }
        let o = HalftoneOpts { width_mm: 100.0, pitch: 5.0, min_d: 0.5, max_d: 4.5, border: 0.0, ..Default::default() };
        let r = halftone(&img, &o);
        let holes = &r.layers[0].1;
        assert!(holes.len() > 50);
        let left: f64 = holes.iter().filter(|c| c.bbox().center().x < 30.0).map(|c| c.bbox().w()).sum::<f64>();
        let right: f64 = holes.iter().filter(|c| c.bbox().center().x > 70.0).map(|c| c.bbox().w()).sum::<f64>();
        assert!(left > right * 2.0, "{left} vs {right}");
    }

    #[test]
    fn frozen_layers_are_left_out() {
        let line = |layer: &str, y: f64| format!("0\nLINE\n8\n{layer}\n10\n0.0\n20\n{y}\n30\n0.0\n11\n50.0\n21\n{y}\n31\n0.0\n");
        let layer = |name: &str, flags: i32, colour: i32| format!("0\nLAYER\n2\n{name}\n70\n{flags}\n62\n{colour}\n6\nCONTINUOUS\n");
        let t = format!(
            "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n70\n4\n{}{}{}{}0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{}{}{}{}0\nENDSEC\n0\nEOF\n",
            layer("Cut", 0, 7), layer("Notes", 1, 7), layer("Locked", 4, 7), layer("Off", 0, -7), line("Cut", 0.0), line("Notes", 9.0), line("Locked", 18.0), line("Off", 27.0)
        );
        let imp = import_dxf_bytes(t.as_bytes(), &ImportOpts::default()).unwrap();
        let mut got: Vec<&str> = imp.layers.iter().map(|l| l.0.as_str()).collect();
        got.sort();
        assert_eq!(got, ["Cut", "Locked"], "{:?}", imp.warnings);
        assert!(imp.warnings.iter().any(|w| w.starts_with("Skipped 2")), "{:?}", imp.warnings);
    }

    #[test]
    fn tiny_edges_join_into_the_outline() {
        // A square with one corner cut off by 0.03 mm: less than the joining distance.
        let p = [v2(0.0, 0.0), v2(40.0, 0.0), v2(40.0, 39.98), v2(39.98, 40.0), v2(0.0, 40.0)];
        let line = |i: usize, back: bool| {
            let (a, b) = (p[i], p[(i + 1) % 5]);
            if back { Contour::line(b, a) } else { Contour::line(a, b) }
        };
        // However the pieces are ordered and drawn.
        for first in 0..5 {
            for back in 0..32 {
                for step in [1, 2, 3] {
                    let lines: Vec<Contour> = (0..5).map(|k| (first + k * step) % 5).map(|i| line(i, back >> i & 1 == 1)).collect();
                    let out = chain(lines, 0.05);
                    assert!(out.len() == 1 && out[0].closed && (out[0].area().abs() - 1600.0).abs() < 0.01, "{first} {back} {step}: {out:?}");
                }
            }
        }
        // Small on its own is still a drawing.
        assert_eq!(chain(vec![Contour::line(v2(0.0, 0.0), v2(0.03, 0.0)), Contour::line(v2(9.0, 0.0), v2(9.0, 5.0))], 0.05).len(), 2);
    }

    #[test]
    fn a_circle_drawn_as_two_halves_stays_whole() {
        // Two half circles have the same ends and the same length: they aren't one drawn twice.
        let arc = |a: &'static str, b: &'static str| vec![(0, "ARC"), (8, "0"), (10, "5.0"), (20, "5.0"), (30, "0.0"), (40, "2.0"), (50, a), (51, b)];
        let (top, bottom) = (arc("0.0", "180.0"), arc("180.0", "0.0"));
        let imp = import_dxf_bytes(&dxf_text(&[&top, &bottom], 4), &ImportOpts::default()).unwrap();
        let c = &imp.layers[0].1;
        assert!(c.len() == 1 && c[0].closed && (c[0].area().abs() - std::f64::consts::PI * 4.0).abs() < 1e-6, "{c:?}");
        // With one half there twice it's still that circle.
        let imp = import_dxf_bytes(&dxf_text(&[&top, &bottom, &top], 4), &ImportOpts::default()).unwrap();
        let c = &imp.layers[0].1;
        assert!(c.len() == 1 && c[0].closed && (c[0].area().abs() - std::f64::consts::PI * 4.0).abs() < 1e-6, "{c:?}");
        // The same for two curves that meet at both ends (an eye), and loose lines round a square.
        let p = |v: &[(f64, f64)]| Contour::polyline(&v.iter().map(|p| v2(p.0, p.1)).collect::<Vec<_>>(), false);
        let eye = chain(vec![p(&[(0.0, 0.0), (5.0, 3.0), (10.0, 0.0)]), p(&[(0.0, 0.0), (5.0, -3.0), (10.0, 0.0)])], 0.05);
        assert!(eye.len() == 1 && eye[0].closed && (eye[0].area().abs() - 30.0).abs() < 1e-9, "{eye:?}");
    }

    #[test]
    fn gcode_parse_basic() {
        // Without its G70 a Torchmate program is still in inches.
        let g = "'Made by hand\nG90\nG00X1.058Y1.433\nM64\nG01X0.848Y1.377F100.\nG03X0.793Y1.168CX0.881Y1.256\nM65\nM02\n";
        let p = parse_gcode(g);
        assert_eq!(p.pierces, [v2(1.058, 1.433) * 25.4]);
        let cut = p.paths.iter().find(|p| !p.0).unwrap();
        assert!(cut.1.len() > 5 && cut.1.iter().skip(1).all(|q| (q.dist(v2(0.881, 1.256) * 25.4) - 0.1249 * 25.4).abs() < 0.05), "{:?}", cut.1);
        let g = "G20\nG0 X1 Y1\nM3\nG1 X2 Y1 F100\nG2 X2 Y1 I0.5 J0\n";
        let p = parse_gcode(g);
        assert_eq!(p.pierces.len(), 1);
        assert!(p.paths.len() >= 2);
        // A whole circle: ending where it starts, or with no end given; and by its radius.
        let around = |line: &str| {
            let p = parse_gcode(&format!("G21 G90\nG0 X30 Y20\nM3\n{line}\nM5\n"));
            let pts: Vec<V2> = p.paths.iter().filter(|p| !p.0).flat_map(|p| p.1.clone()).collect();
            assert!(pts.iter().all(|q| (q.dist(v2(20.0, 20.0)) - 10.0).abs() < 0.06), "{line}: {pts:?}");
            pts.iter().fold(crate::geom::BBox::EMPTY, |b, q| b.union(&crate::geom::BBox::from_pts(*q, *q)))
        };
        for line in ["G2 X30 Y20 I-10 J0 F900", "G3 I-10 F900", "G2 X10 Y20 R10 F900\nX30 R10"] {
            let bb = around(line);
            assert!((bb.w() - 20.0).abs() < 0.15 && (bb.h() - 20.0).abs() < 0.15, "{line}: {bb:?}");
        }
        // Zero moved with G92: the cut is still where the torch is.
        let p = parse_gcode("G21 G90\nG0 X50 Y50\nG92 X0 Y0\nM3\nG1 X10 Y0 F900\nG2 X10 Y0 I-5 J0\n");
        let bb = p.paths.iter().filter(|p| !p.0).flat_map(|p| &p.1).fold(crate::geom::BBox::EMPTY, |b, q| b.union(&crate::geom::BBox::from_pts(*q, *q)));
        assert!(p.pierces == [v2(50.0, 50.0)] && bb.min.near(v2(50.0, 45.0), 0.1) && bb.max.near(v2(60.0, 55.0), 0.1), "{bb:?}");
    }
}
