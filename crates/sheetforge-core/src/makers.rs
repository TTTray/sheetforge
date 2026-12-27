//! Makers: signs, monograms and stacked-layer art, ready to cut as one piece. Letters are welded,
//! anything that would fall out gets bridges, and mounting/spacer holes are placed for you.

use crate::geom::{BBox, BoolOp, Contour, V2, point_in_poly, v2};
use crate::region::{combine, nesting, weld};
use crate::text::{Align, FontLib, TextSpec};
use serde::{Deserialize, Serialize};

const TOL: f64 = 0.05;

fn from_shapes(shapes: Vec<Vec<Vec<[f64; 2]>>>) -> Vec<Contour> {
    let mut out = vec![];
    for shape in shapes {
        for contour in shape {
            let pts: Vec<V2> = contour.iter().map(|p| v2(p[0], p[1])).collect();
            if pts.len() >= 3 && !is_sliver(&pts) {
                let c = crate::curves::fit_arcs(&pts, true, TOL);
                if c.verts.len() >= 2 && c.area().abs() > 1e-6 {
                    out.push(c);
                }
            }
        }
    }
    out
}

/// Grow the outside of the art by `d` with round corners (holes ignored). Polygon-based, so it
/// copes with outlines that trip up an exact arc offset (many tiny arcs from welded text).
pub fn grow(cs: &[Contour], d: f64) -> Vec<Contour> {
    // A long way out from a finely detailed outline, every little edge draws a big arc over all
    // the others. A short way first smooths it, and the rest of the way is then quick; the two
    // together come to the same shape.
    const FIRST: f64 = 8.0;
    if d > FIRST * 1.5 {
        return grow_once(&grow_once(cs, FIRST), d - FIRST);
    }
    grow_once(cs, d)
}

fn grow_once(cs: &[Contour], d: f64) -> Vec<Contour> {
    use i_overlay::mesh::float::outline::offset::OutlineOffset;
    use i_overlay::mesh::float::style::{LineJoin, OutlineStyle};
    let nest = nesting(cs);
    let mut shapes: Vec<Vec<Vec<[f64; 2]>>> = vec![];
    for (c, depth) in cs.iter().zip(&nest.depth) {
        if !c.closed || c.area().abs() < 1e-6 || *depth > 0 {
            continue;
        }
        let mut k = c.clone();
        if !k.is_ccw() {
            k.reverse();
        }
        let mut pts: Vec<[f64; 2]> = k.flatten(TOL).iter().map(|q| [q.x, q.y]).collect();
        pts.pop();
        shapes.push(vec![pts]);
    }
    if shapes.is_empty() {
        return vec![];
    }
    let style = OutlineStyle::new(d).line_join(LineJoin::Round(0.12));
    from_shapes(shapes.outline(&style))
}

/// A boolean leftover: a loop with (almost) no area, or a hairline far thinner than any kerf.
/// Cutting it would be junk; treating it as nothing is what the metal really does.
fn is_sliver(pts: &[V2]) -> bool {
    let n = pts.len();
    let (mut a, mut per) = (0.0, 0.0);
    for i in 0..n {
        let (p, q) = (pts[i], pts[(i + 1) % n]);
        a += p.x * q.y - q.x * p.y;
        per += (q - p).len();
    }
    let a = (a * 0.5).abs();
    a < 1.0 || 2.0 * a / per.max(1e-9) < 0.3
}

/// Drop slivers from finished metal.
fn clean(cs: Vec<Contour>) -> Vec<Contour> {
    cs.into_iter().filter(|c| !is_sliver(&c.flatten(TOL))).collect()
}

/// Merge everything into clean regions (outer loops counter-clockwise, holes clockwise).
pub fn union(cs: &[Contour]) -> Vec<Contour> {
    clean(weld(cs))
}

/// Union of separate solid pieces (each piece a region of its own: a ring, a letter, a bar).
/// Each is normalised on its own first, so overlapping pieces simply add up: no guessing which
/// loop is a hole from what it happens to sit inside.
pub fn union_pieces(pieces: &[Vec<Contour>]) -> Vec<Contour> {
    clean(combine(&pieces.iter().map(|p| weld(p)).collect::<Vec<_>>(), BoolOp::Union))
}

/// `a` minus `b`, both read as regions (loops inside loops are holes).
pub fn subtract(a: &[Contour], b: &[Contour]) -> Vec<Contour> {
    clean(combine(&[weld(a), weld(b)], BoolOp::Subtract))
}

/// `a` ∩ `b` as regions.
pub fn intersect(a: &[Contour], b: &[Contour]) -> Vec<Contour> {
    clean(combine(&[weld(a), weld(b)], BoolOp::Intersect))
}

/// Region membership: inside an odd number of loops.
pub fn inside(cs: &[Contour], polys: &[Vec<V2>], p: V2) -> bool {
    let mut n = 0;
    for (c, poly) in cs.iter().zip(polys) {
        if c.bbox().contains(p) && point_in_poly(poly, p) {
            n += 1;
        }
    }
    n % 2 == 1
}

/// Does bridge `a` reach island `b`: a corner of one on the edge of the other, or right round it
/// (a bridge can be wider than the dot it holds)?
fn touching(a: &Contour, b: &Contour) -> bool {
    let on = |a: &Contour, b: &Contour| a.verts.iter().any(|v| b.distance(v.p) < 0.1);
    on(a, b) || on(b, a) || a.bbox().contains_box(&b.bbox())
}

/// Find pieces that would drop out (a loop of metal sitting inside a cut-out) and tie each one
/// to the metal around it with bridges across the gap: vertical, plus horizontal for big ones.
pub fn bridge_islands(metal: &[Contour], width: f64) -> (Vec<Contour>, usize) {
    let mut metal = union(metal);
    let mut added = 0;
    for _round in 0..6 {
        let nest = nesting(&metal);
        let mut bridges: Vec<Contour> = vec![];
        for i in 0..metal.len() {
            // Islands are outer loops inside a cut-out: even depth, 2 or more.
            let d = nest.depth[i];
            if d < 2 || d % 2 == 1 {
                continue;
            }
            let Some(h) = nest.parent[i] else { continue };
            let (ib, hb) = (metal[i].bbox(), metal[h].bbox());
            let c = ib.center();
            let mut strips = vec![Contour::rect(v2(c.x - width * 0.5, hb.min.y - 1.0), v2(c.x + width * 0.5, hb.max.y + 1.0))];
            if ib.w() > width * 12.0 || ib.w() > ib.h() * 1.6 {
                strips.push(Contour::rect(v2(hb.min.x - 1.0, c.y - width * 0.5), v2(hb.max.x + 1.0, c.y + width * 0.5)));
            }
            // Keep each strip inside this cut-out, and only across the gap: not over the island
            // itself (or anything else sitting in the same cut-out).
            let hole_region = [metal[h].clone()];
            let solid_inside: Vec<Contour> = nest.children(h).map(|k| metal[k].clone()).collect();
            for st in strips {
                let across = intersect(&[st], &hole_region);
                let gap_only = if solid_inside.is_empty() { across } else { subtract(&across, &solid_inside) };
                // Only the pieces that reach this island: further along the strip they'd be bars
                // that hold nothing.
                bridges.extend(gap_only.into_iter().filter(|b| touching(b, &metal[i])));
            }
        }
        if bridges.is_empty() {
            break;
        }
        added += bridges.len();
        let mut pieces = vec![metal.clone()];
        pieces.extend(bridges.into_iter().map(|b| vec![b]));
        metal = union_pieces(&pieces);
    }
    (metal, added)
}

/// Tie on pieces that sit loose outside the main one (the dot of an i, an apostrophe, a hyphen):
/// each gets one bar to the nearest metal, straight up, down or sideways where that's about as
/// short as any.
pub fn tie_loose(metal: Vec<Contour>, width: f64) -> (Vec<Contour>, usize) {
    let mut metal = metal;
    let mut added = 0;
    loop {
        let nest = nesting(&metal);
        let outer: Vec<usize> = (0..metal.len()).filter(|&i| nest.depth[i] == 0).collect();
        let Some(&main) = outer.iter().max_by(|&&a, &&b| metal[a].area().abs().total_cmp(&metal[b].area().abs())) else { break };
        let body = metal[main].flatten(TOL);
        // The loose piece with the shortest way to the main one goes first: it may be what the
        // next one is tied to.
        let best = outer.iter().filter(|&&i| i != main).filter_map(|&i| tie_line(&metal[i].flatten(TOL), &body)).min_by(|a, b| (a.1 - a.0).len().total_cmp(&(b.1 - b.0).len()));
        let Some((p, q, dir)) = best else { break };
        // Half a width into the metal at both ends, so the bar is part of both.
        let (p, q, n) = (p - dir * (width * 0.5), q + dir * (width * 0.5), v2(-dir.y, dir.x) * (width * 0.5));
        let bar = Contour::polyline(&[p - n, q - n, q + n, p + n], true);
        let next = union_pieces(&[metal.clone(), vec![bar]]);
        let left = nesting(&next).depth.iter().filter(|d| **d == 0).count();
        if left >= outer.len() {
            break;
        }
        metal = next;
        added += 1;
    }
    (metal, added)
}

/// Where a bar from loop `a` to loop `b` (one outside the other) should run: from, to, direction.
fn tie_line(a: &[V2], b: &[V2]) -> Option<(V2, V2, V2)> {
    let edges = |l: &[V2]| (0..l.len()).map(|i| (l[i], l[(i + 1) % l.len()])).collect::<Vec<_>>();
    let (ea, eb) = (edges(a), edges(b));
    // Nearest corner of one to an edge of the other, both ways round.
    let mut near: Option<(V2, V2)> = None;
    let mut offer = |p: V2, q: V2| {
        if near.is_none_or(|(a, b)| (q - p).len() < (b - a).len()) {
            near = Some((p, q));
        }
    };
    let foot = |p: V2, (s, e): (V2, V2)| {
        let d = e - s;
        s + d * ((p - s).dot(d) / d.dot(d).max(1e-12)).clamp(0.0, 1.0)
    };
    for &p in a {
        for &e in &eb {
            offer(p, foot(p, e));
        }
    }
    for &q in b {
        for &e in &ea {
            offer(foot(q, e), q);
        }
    }
    let (p, q) = near?;
    let mid = a.iter().fold(BBox::EMPTY, |b, p| b.union(&BBox { min: *p, max: *p })).center();
    let short = (q - p).len();
    // Straight through the middle of the piece looks better than corner to corner.
    let mut straight: Option<(V2, V2)> = None;
    for up in [true, false] {
        let at = |l: &[(V2, V2)]| -> Vec<f64> {
            l.iter().filter_map(|&(s, e)| {
                let (u0, u1, w0, w1, m) = if up { (s.x, e.x, s.y, e.y, mid.x) } else { (s.y, e.y, s.x, e.x, mid.y) };
                ((u0 > m) != (u1 > m)).then(|| w0 + (w1 - w0) * (m - u0) / (u1 - u0))
            }).collect()
        };
        for &w in &at(&ea) {
            for &z in &at(&eb) {
                let (s, e) = if up { (v2(mid.x, w), v2(mid.x, z)) } else { (v2(w, mid.y), v2(z, mid.y)) };
                if (e - s).len() <= short * 1.5 + 0.5 && straight.is_none_or(|(a, b)| (e - s).len() < (b - a).len()) {
                    straight = Some((s, e));
                }
            }
        }
    }
    let (p, q) = straight.unwrap_or((p, q));
    let dir = if (q - p).len() > 1e-6 { (q - p).norm() } else { (q - mid).norm() };
    Some((p, q, dir))
}

/// A length for a message, in both units (makers don't know which the drawing uses).
fn both(mm: f64) -> String {
    format!("{:.2}\" ({:.1} mm)", mm / 25.4, mm)
}

fn bbox_of(cs: &[Contour]) -> BBox {
    cs.iter().fold(BBox::EMPTY, |b, c| b.union(&c.bbox()))
}

fn translate(cs: Vec<Contour>, d: V2) -> Vec<Contour> {
    let xf = crate::geom::Xform::translate(d);
    cs.into_iter().map(|c| c.transformed(&xf)).collect()
}

/// Text laid out flat with its bottom-left glyph box at the origin.
fn text_shapes(fonts: &FontLib, text: &str, family: &str, bold: bool, cap: f64, align: Align) -> Vec<Contour> {
    let spec = TextSpec { text: text.into(), family: family.into(), bold, size: cap, pos: V2::ZERO, align, ..Default::default() };
    fonts.layout(&spec)
}

fn ring(c: V2, r_out: f64, r_in: f64) -> Vec<Contour> {
    let mut inner = Contour::circle(c, r_in);
    inner.reverse();
    vec![Contour::circle(c, r_out), inner]
}

// ------------------------------------------------------------------------------------- signs

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SignStyle {
    /// A plate with the letters cut out of it (letter centres held by bridges).
    #[default]
    CutOut,
    /// The letters themselves are the sign, joined by rails (and the frame if there is one).
    Connected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SignBorder {
    None,
    /// Plain edge (cut-out: the plate edge; connected: a frame around the letters).
    #[default]
    Plain,
    /// Rounded corners.
    Rounded,
    /// Plate with an inner frame line cut in (bridged so the middle stays).
    Double,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignOpts {
    pub line1: String,
    pub line2: String,
    pub family: String,
    pub bold: bool,
    /// Cap height of the first line (mm); the second line is `line2_scale` of it.
    pub size: f64,
    pub line2_scale: f64,
    pub style: SignStyle,
    pub border: SignBorder,
    /// Space between the letters and the edge / frame (mm).
    pub margin: f64,
    /// Frame / rail / bridge width (mm).
    pub web: f64,
    /// 0, 2 or 4 mounting holes, diameter (mm).
    pub holes: usize,
    pub hole_d: f64,
    /// Connected style: rail along the top of the letters too.
    pub top_rail: bool,
}

impl Default for SignOpts {
    fn default() -> Self {
        SignOpts {
            line1: "THE SMITHS".into(),
            line2: "EST. 2024".into(),
            family: "Sans".into(),
            bold: true,
            size: 3.0 * 25.4,
            line2_scale: 0.45,
            style: SignStyle::CutOut,
            border: SignBorder::Rounded,
            margin: 1.0 * 25.4,
            web: 0.25 * 25.4,
            holes: 2,
            hole_d: 0.25 * 25.4,
            top_rail: false,
        }
    }
}

/// What a maker made: cut paths plus notes for the person.
#[derive(Clone, Debug, Default)]
pub struct Made {
    pub contours: Vec<Contour>,
    pub notes: Vec<String>,
}

/// A size setting must be a real number within sensible limits (mm).
fn check_size(what: &str, v: f64, lo: f64, hi: f64) -> Result<(), String> {
    if !v.is_finite() || v < lo || v > hi {
        return Err(format!("{what} must be between {} and {}", both(lo), both(hi)));
    }
    Ok(())
}

pub fn make_sign(fonts: &FontLib, o: &SignOpts) -> Result<Made, String> {
    if o.line1.trim().is_empty() && o.line2.trim().is_empty() {
        return Err("type some text for the sign".into());
    }
    check_size("letter height", o.size, 3.0, 5000.0)?;
    check_size("margin", o.margin, 0.0, 2000.0)?;
    check_size("rail / bridge width", o.web, 0.0, 500.0)?;
    check_size("hole size", o.hole_d, 0.0, 500.0)?;
    let mut notes = vec![];
    // Lay out the lines, centred on x = 0, first line's baseline at y = 0.
    let l1 = if o.line1.trim().is_empty() { vec![] } else { text_shapes(fonts, o.line1.trim(), &o.family, o.bold, o.size, Align::Center) };
    let cap2 = o.size * o.line2_scale.clamp(0.15, 1.0);
    let gap = o.size * 0.45;
    let mut lines: Vec<(Vec<Contour>, f64, f64)> = vec![]; // (glyphs, baseline, cap)
    if !l1.is_empty() {
        lines.push((l1, 0.0, o.size));
    }
    if !o.line2.trim().is_empty() {
        let base = if lines.is_empty() { 0.0 } else { -(gap + cap2) };
        let glyphs = text_shapes(fonts, o.line2.trim(), &o.family, o.bold, cap2, Align::Center);
        lines.push((translate(glyphs, v2(0.0, base)), base, cap2));
    }
    let text: Vec<Contour> = lines.iter().flat_map(|l| l.0.clone()).collect();
    if text.is_empty() {
        return Err("no font could draw that text".into());
    }
    let tb = bbox_of(&text);
    let web = o.web.max(1.0);
    let mut m = o.margin.max(web);
    // A cut-out plate needs room in the margin for its mounting holes and metal round them,
    // or a hole would break into the letters.
    if o.style == SignStyle::CutOut && o.holes > 0 && o.hole_d > 0.0 {
        // Plain: the hole sits mid-margin. Double: on the frame line at 0.45 × margin.
        let need = if o.border == SignBorder::Double { (1.5 * web + o.hole_d * 0.5) / 0.55 } else { o.hole_d + 2.0 * web };
        if m < need {
            m = need;
            notes.push(format!("Margin widened to {} to fit the mounting holes", both(m)));
        }
    }
    // The frame line of a double border keeps a full `web` of metal between it and the letters.
    if o.style == SignStyle::CutOut && o.border == SignBorder::Double && m < 2.0 * web / 0.55 {
        m = 2.0 * web / 0.55;
        notes.push(format!("Margin widened to {} to fit the double border", both(m)));
    }
    if o.style == SignStyle::Connected && o.border == SignBorder::None && o.holes > 2 {
        notes.push("Letters without a border take 2 mounting holes, at the ends of the bottom rail".into());
    }
    let r = match o.border {
        SignBorder::Rounded | SignBorder::Double => (m * 0.8).max(web),
        _ => 0.0,
    };
    let (x0, y0, x1, y1) = (tb.min.x - m, tb.min.y - m, tb.max.x + m, tb.max.y + m);
    let mut metal: Vec<Contour>;
    // Double border: the inner frame line runs `frame_i` in from the edge, `web` wide.
    let frame_i = m * 0.45;
    let hole_inset = if o.style == SignStyle::CutOut && o.border == SignBorder::Double {
        // Sit the hole on the frame line, which breaks round it with a pad of metal.
        frame_i + web * 0.5
    } else {
        m * 0.5
    };
    // Mounting hole centres.
    let mut hole_pts: Vec<V2> = vec![];
    if o.holes > 0 && o.hole_d > 0.0 {
        match (o.style, o.border) {
            (SignStyle::Connected, SignBorder::None) => {
                let base = lines.last().map(|l| l.1).unwrap_or(0.0);
                hole_pts.push(v2(tb.min.x - web, base));
                hole_pts.push(v2(tb.max.x + web, base));
            }
            _ => {
                let inset = if o.style == SignStyle::Connected { web * 0.5 } else { hole_inset };
                if o.holes >= 4 {
                    hole_pts.extend([v2(x0 + inset, y0 + inset), v2(x1 - inset, y0 + inset), v2(x0 + inset, y1 - inset), v2(x1 - inset, y1 - inset)]);
                } else {
                    let yc = (y0 + y1) * 0.5;
                    hole_pts.extend([v2(x0 + inset, yc), v2(x1 - inset, yc)]);
                }
            }
        }
    }
    let pads: Vec<Contour> = hole_pts.iter().map(|p| Contour::circle(*p, o.hole_d * 0.5 + web)).collect();
    match o.style {
        SignStyle::CutOut => {
            let plate = vec![Contour::rounded_rect(v2(x0, y0), v2(x1, y1), r)];
            let mut cut = text.clone();
            if o.border == SignBorder::Double {
                // Inner frame line, halfway into the margin.
                let i = frame_i;
                let outer = Contour::rounded_rect(v2(x0 + i, y0 + i), v2(x1 - i, y1 - i), (r - i).max(0.0));
                let mut inner = Contour::rounded_rect(v2(x0 + i + web, y0 + i + web), v2(x1 - i - web, y1 - i - web), (r - i - web).max(0.0));
                inner.reverse();
                let ring = union(&[outer, inner]);
                cut.extend(if pads.is_empty() { ring } else { subtract(&ring, &pads) });
            }
            metal = subtract(&plate, &cut);
        }
        SignStyle::Connected => {
            let mut pieces: Vec<Vec<Contour>> = vec![union(&text)];
            let mut parts: Vec<Contour> = vec![];
            // Rails under each line (and over it if asked), overlapping the letters a little.
            let (rx0, rx1) = if o.border == SignBorder::None { (tb.min.x - web, tb.max.x + web) } else { (x0 + web * 0.5, x1 - web * 0.5) };
            for (_, base, cap) in &lines {
                let t = web.max(cap * 0.12);
                parts.push(Contour::rect(v2(rx0, base - t * 0.6), v2(rx1, base + t * 0.4)));
                if o.top_rail {
                    parts.push(Contour::rect(v2(rx0, base + cap - t * 0.4), v2(rx1, base + cap + t * 0.6)));
                }
            }
            if o.border != SignBorder::None {
                let outer = Contour::rounded_rect(v2(x0, y0), v2(x1, y1), r);
                let mut inner = Contour::rounded_rect(v2(x0 + web, y0 + web), v2(x1 - web, y1 - web), (r - web).max(0.0));
                inner.reverse();
                pieces.push(vec![outer, inner]);
                // Uprights tie the rails to the frame at both ends, along the frame's straight
                // sides only (full height, their square ends would poke out of rounded corners).
                let (ya, yb) = (y0 + r.min((y1 - y0) * 0.5), y1 - r.min((y1 - y0) * 0.5));
                if yb > ya {
                    parts.push(Contour::rect(v2(x0, ya), v2(x0 + web, yb)));
                    parts.push(Contour::rect(v2(x1 - web, ya), v2(x1, yb)));
                }
                for (_, base, _) in &lines {
                    parts.push(Contour::rect(v2(x0, base - web * 0.6), v2(rx0 + web, base + web * 0.4)));
                    parts.push(Contour::rect(v2(rx1 - web, base - web * 0.6), v2(x1, base + web * 0.4)));
                }
            } else if lines.len() > 1 {
                // No frame: posts at both ends tie the line rails together into one piece.
                let lo = lines.iter().map(|l| l.1).fold(f64::INFINITY, f64::min);
                let hi = lines.iter().map(|l| l.1).fold(f64::NEG_INFINITY, f64::max);
                for x in [rx0, rx1 - web] {
                    parts.push(Contour::rect(v2(x, lo - web * 0.6), v2(x + web, hi + web * 0.4)));
                }
            }
            if o.border == SignBorder::None && o.holes > 0 {
                // Round pads at the ends of the bottom rail carry the mounting holes.
                let base = lines.last().map(|l| l.1).unwrap_or(0.0);
                for x in [rx0, rx1] {
                    parts.push(Contour::circle(v2(x, base), o.hole_d * 1.4));
                }
            }
            // Bars, rails and pads are solid pieces of their own.
            pieces.extend(parts.into_iter().map(|c| vec![c]));
            metal = union_pieces(&pieces);
        }
    }
    // Mounting holes.
    if !hole_pts.is_empty() {
        let pts = &hole_pts;
        if o.style == SignStyle::Connected {
            // A pad of metal round each hole, so a thin frame or rail isn't cut through.
            let mut pieces = vec![metal.clone()];
            pieces.extend(pads.iter().map(|c| vec![c.clone()]));
            metal = union_pieces(&pieces);
        }
        let holes: Vec<Contour> = pts.iter().map(|p| Contour::circle(*p, o.hole_d * 0.5)).collect();
        metal = subtract(&metal, &holes);
    }
    let (metal, n) = bridge_islands(&metal, web);
    if n > 0 {
        notes.push(format!("{n} bridge(s) added so letter centres and the middle don't fall out"));
    }
    let (metal, n) = tie_loose(metal, web);
    if n > 0 {
        notes.push(format!("{n} bar(s) added to hold loose bits (dots, accents, hyphens)"));
    }
    let bb = bbox_of(&metal);
    Ok(Made { contours: clean(translate(metal, -bb.min)), notes })
}

// --------------------------------------------------------------------------------- monograms

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MonogramOpts {
    /// The big letter (first character used).
    pub initial: String,
    /// Name on the banner (optional) and a smaller line under it (optional).
    pub name: String,
    pub subtitle: String,
    pub family: String,
    pub bold: bool,
    /// Initial's own font (blank = same as the name).
    pub initial_family: String,
    pub diameter: f64,
    pub ring: bool,
    pub ring_w: f64,
    /// Name cap height (mm); shrunk to fit the banner if needed.
    pub name_size: f64,
    pub web: f64,
    pub holes: usize,
    pub hole_d: f64,
}

impl Default for MonogramOpts {
    fn default() -> Self {
        MonogramOpts {
            initial: "S".into(),
            name: "SMITH".into(),
            subtitle: "EST. 2024".into(),
            family: "Sans".into(),
            bold: true,
            initial_family: "Serif".into(),
            diameter: 18.0 * 25.4,
            ring: true,
            ring_w: 0.75 * 25.4,
            name_size: 1.6 * 25.4,
            web: 0.2 * 25.4,
            holes: 1,
            hole_d: 0.25 * 25.4,
        }
    }
}

pub fn make_monogram(fonts: &FontLib, o: &MonogramOpts) -> Result<Made, String> {
    let initial: String = o.initial.trim().chars().take(1).collect();
    if initial.is_empty() {
        return Err("type the initial".into());
    }
    check_size("diameter", o.diameter, 2.0 * 25.4, 5000.0)?;
    check_size("ring width", o.ring_w, 0.0, 1000.0)?;
    check_size("name height", o.name_size, 0.0, 1000.0)?;
    check_size("bridge width", o.web, 0.0, 200.0)?;
    check_size("hole size", o.hole_d, 0.0, 200.0)?;
    let mut notes = vec![];
    let r_out = o.diameter * 0.5;
    let rw = o.ring_w.max(o.web.max(1.0)).min(r_out * 0.4);
    let r_in = r_out - rw;
    let mut pieces: Vec<Vec<Contour>> = vec![];
    if o.ring {
        pieces.push(ring(V2::ZERO, r_out, r_in));
    }
    // The initial: sized so it reaches into the ring top and bottom (one welded piece).
    let fam = if o.initial_family.trim().is_empty() { &o.family } else { &o.initial_family };
    let probe = text_shapes(fonts, &initial, fam, o.bold, 100.0, Align::Center);
    let pb = bbox_of(&probe);
    if pb.is_empty() {
        return Err("no font could draw that initial".into());
    }
    let target_h = if o.ring { 2.0 * r_in + rw * 1.0 } else { o.diameter * 0.9 };
    let mut k = target_h / pb.h().max(1e-6);
    if o.ring {
        // A wide letter (W, M) is shrunk so it doesn't swallow the ring.
        k = k.min(2.3 * r_in / pb.w().max(1e-6));
    }
    let mut glyph = text_shapes(fonts, &initial, fam, o.bold, 100.0 * k, Align::Center);
    let gb = bbox_of(&glyph);
    glyph = translate(glyph, -gb.center());
    let gb = bbox_of(&glyph);
    let mut glyph = union(&glyph);
    if o.ring {
        // Trim anything poking out past the ring, so the outline stays a clean circle.
        let before: f64 = glyph.iter().map(|c| c.area()).sum();
        glyph = intersect(&glyph, &[Contour::circle(V2::ZERO, r_out)]);
        let after: f64 = glyph.iter().map(|c| c.area()).sum();
        if after < before - 1.0 {
            notes.push("The initial is trimmed where it reaches past the ring".into());
        }
    }
    pieces.push(glyph);
    // Banner with the name cut into it.
    let mut cut: Vec<Contour> = vec![];
    let has_name = !o.name.trim().is_empty();
    if has_name {
        let pad = o.web.max(1.0) * 2.0;
        let bw = if o.ring { o.diameter * 1.08 } else { gb.w().max(o.diameter) * 1.05 };
        let max_text_w = bw - 2.0 * pad - 2.0 * o.web;
        // A wide bridge on a small monogram leaves no room (a negative width would flip the
        // name upside down).
        if max_text_w < 0.25 * 25.4 {
            return Err("No room for the name: make the bridge width smaller or the monogram bigger".into());
        }
        let mut cap = o.name_size;
        let mut name = text_shapes(fonts, o.name.trim(), &o.family, o.bold, cap, Align::Center);
        // The longer of the two lines has to stay clear of the ends and of the notches in them,
        // or a letter opens into the notch and its centre drops out. The notches get smaller
        // with the letters (the banner is as tall as its text).
        let has_sub = !o.subtitle.trim().is_empty();
        let sub_w = if has_sub { bbox_of(&text_shapes(fonts, o.subtitle.trim(), &o.family, o.bold, cap * 0.45, Align::Center)).w() } else { 0.0 };
        let per_cap = bbox_of(&name).w().max(sub_w) / cap.max(1e-6);
        let tall = if has_sub { 1.8 } else { 1.0 };
        let fits = (max_text_w / per_cap.max(1e-6)).min((bw - 2.0 * o.web.max(1.0) - 1.4 * pad) / (per_cap + 0.7 * tall));
        if cap > fits {
            cap = fits;
            notes.push(format!("Name shrunk to {} tall to fit the banner", both(cap)));
            name = text_shapes(fonts, o.name.trim(), &o.family, o.bold, cap, Align::Center);
        }
        let sub_cap = cap * 0.45;
        let sub = if o.subtitle.trim().is_empty() { vec![] } else { text_shapes(fonts, o.subtitle.trim(), &o.family, o.bold, sub_cap, Align::Center) };
        let gap = cap * 0.35;
        let bh = cap + 2.0 * pad + if sub.is_empty() { 0.0 } else { sub_cap + gap };
        let by = -o.diameter * 0.18; // banner centre: across the lower part of the initial
        let top = by + bh * 0.5;
        // Name baseline and subtitle under it.
        let name_base = top - pad - cap;
        cut.extend(translate(name, v2(0.0, name_base)));
        if !sub.is_empty() {
            cut.extend(translate(sub, v2(0.0, name_base - gap - sub_cap)));
        }
        // Ribbon ends: notched tails.
        let (bx0, bx1) = (-bw * 0.5, bw * 0.5);
        let (yb, yt) = (by - bh * 0.5, top);
        let notch = bh * 0.35;
        pieces.push(vec![Contour::polyline(
            &[v2(bx0, yb), v2(bx1, yb), v2(bx1 - notch, (yb + yt) * 0.5), v2(bx1, yt), v2(bx0, yt), v2(bx0 + notch, (yb + yt) * 0.5)],
            true,
        )]);
    }
    let mut metal = union_pieces(&pieces);
    if !cut.is_empty() {
        metal = subtract(&metal, &cut);
    }
    // Hanging hole(s) near the top of the ring.
    if o.holes > 0 && o.hole_d > 0.0 {
        // Each hole goes where there's solid metal all round it: start near the top (on the
        // ring if there is one) and move down until it fits.
        let polys: Vec<Vec<V2>> = metal.iter().map(|c| c.flatten(TOL)).collect();
        let need = o.hole_d * 0.5 + o.web.max(1.0);
        let top = bbox_of(&metal).max.y;
        let xs: Vec<f64> = if o.holes >= 2 { vec![-r_out * 0.5, r_out * 0.5] } else { vec![0.0] };
        let mut pts: Vec<V2> = vec![];
        for x in xs {
            let mut y = top - need;
            let floor = top - o.diameter * 0.45;
            while y > floor {
                let p = v2(x, y);
                if inside(&metal, &polys, p) && metal.iter().all(|c| c.distance(p) >= need) {
                    pts.push(p);
                    break;
                }
                y -= (need * 0.25).max(0.5);
            }
        }
        if pts.len() < o.holes.min(2) {
            notes.push(format!("Only room for {} hanging hole(s) with metal round them", pts.len()));
        }
        let holes: Vec<Contour> = pts.iter().map(|p| Contour::circle(*p, o.hole_d * 0.5)).collect();
        if !holes.is_empty() {
            metal = subtract(&metal, &holes);
        }
    }
    let (metal, n) = bridge_islands(&metal, o.web.max(1.0));
    if n > 0 {
        notes.push(format!("{n} bridge(s) added so letter centres don't fall out"));
    }
    let (metal, n) = tie_loose(metal, o.web.max(1.0));
    if n > 0 {
        notes.push(format!("{n} bar(s) added to hold loose bits (dots, accents, hyphens)"));
    }
    let bb = bbox_of(&metal);
    Ok(Made { contours: clean(translate(metal, -bb.min)), notes })
}

// ------------------------------------------------------------------------------ stacked layers

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StackOpts {
    /// 2 or 3 layers.
    pub layers: usize,
    /// How far each layer below grows past the one above (mm).
    pub margin: f64,
    /// Spacer bolt holes: how many and their diameter (mm).
    pub holes: usize,
    pub hole_d: f64,
    /// Minimum metal around a hole (mm).
    pub web: f64,
    /// Gap between the layers when laid out on the sheet (mm).
    pub gap: f64,
}

impl Default for StackOpts {
    fn default() -> Self {
        StackOpts { layers: 2, margin: 0.75 * 25.4, holes: 4, hole_d: 0.25 * 25.4, web: 0.25 * 25.4, gap: 1.0 * 25.4 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Stack {
    /// Top layer first. Each layer in place (same coordinates), so they line up when stacked.
    pub layers: Vec<Vec<Contour>>,
    pub holes: Vec<V2>,
    pub notes: Vec<String>,
}

/// Turn art into a stack: the art on top, solid backing layer(s) below growing by `margin`, and
/// spacer holes through every layer where the top art has enough metal.
pub fn make_stack(art: &[Contour], o: &StackOpts) -> Result<Stack, String> {
    check_size("layer growth", o.margin, 0.0, 1000.0)?;
    check_size("spacer hole size", o.hole_d, 0.0, 200.0)?;
    check_size("metal round holes", o.web, 0.0, 200.0)?;
    check_size("gap", o.gap, 0.0, 10_000.0)?;
    let top = union(art);
    if top.is_empty() {
        return Err("select closed shapes for the top layer".into());
    }
    let mut notes = vec![];
    let n_layers = o.layers.clamp(2, 3);
    let mut layers = vec![top.clone()];
    for k in 1..n_layers {
        let base = grow(&top, o.margin * k as f64);
        if base.is_empty() {
            return Err("couldn't make the backing layer".into());
        }
        layers.push(base);
    }
    // Spacer holes: where the top art has metal with room around the hole.
    let polys: Vec<Vec<V2>> = top.iter().map(|c| c.flatten(TOL)).collect();
    let bb = bbox_of(&top);
    let need = o.hole_d * 0.5 + o.web;
    let step = (o.hole_d * 0.5).max(bb.w().max(bb.h()) / 160.0);
    let mut cands: Vec<V2> = vec![];
    let segs: Vec<crate::geom::Seg> = top.iter().flat_map(|c| c.segs()).collect();
    let near = crate::region::BoxIndex::new(segs.iter().map(|s| s.bbox()).collect());
    let mut y = bb.min.y + need;
    while y <= bb.max.y - need {
        // Where this row goes in and out of the metal, once for the whole row.
        let mut edges: Vec<f64> = polys
            .iter()
            .flat_map(|p| (0..p.len()).map(move |i| (p[i], p[(i + 1) % p.len()])))
            .filter(|(a, b)| (a.y > y) != (b.y > y))
            .map(|(a, b)| a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y))
            .collect();
        edges.sort_by(|a, b| a.total_cmp(b));
        let mut x = bb.min.x + need;
        while x <= bb.max.x - need {
            let p = v2(x, y);
            if edges.partition_point(|e| *e < x) % 2 == 1 && !near.any(&BBox { min: p, max: p }.expand(need), |i| segs[i].closest(p).1 < need) {
                cands.push(p);
            }
            x += step;
        }
        y += step;
    }
    let mut holes: Vec<V2> = vec![];
    if !cands.is_empty() && o.holes > 0 {
        // Spread them out: start far from the middle, then keep taking the farthest point.
        let c = bb.center();
        let first = *cands.iter().max_by(|a, b| a.dist(c).total_cmp(&b.dist(c))).unwrap();
        holes.push(first);
        while holes.len() < o.holes {
            let next = cands.iter().copied().max_by(|a, b| {
                let da = holes.iter().map(|h| h.dist(*a)).fold(f64::INFINITY, f64::min);
                let db = holes.iter().map(|h| h.dist(*b)).fold(f64::INFINITY, f64::min);
                da.total_cmp(&db)
            });
            match next {
                Some(p) if holes.iter().all(|h| h.dist(p) > o.hole_d * 3.0) => holes.push(p),
                _ => break,
            }
        }
    }
    if holes.len() < o.holes {
        notes.push(format!(
            "Only room for {} spacer hole(s) of {:.3}\" with {:.3}\" of metal around them in the top layer",
            holes.len(),
            o.hole_d / 25.4,
            o.web / 25.4
        ));
    }
    if !holes.is_empty() {
        let hc: Vec<Contour> = holes.iter().map(|p| Contour::circle(*p, o.hole_d * 0.5)).collect();
        for l in layers.iter_mut() {
            *l = subtract(l, &hc);
        }
    }
    let layers = layers.into_iter().map(clean).collect();
    Ok(Stack { layers, holes, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> Option<FontLib> {
        let f = FontLib::load();
        (!f.families().is_empty()).then_some(f)
    }

    /// Every piece is one connected part: exactly one outer loop (depth 0); no islands.
    fn islands(cs: &[Contour]) -> (usize, usize) {
        let polys: Vec<Vec<V2>> = cs.iter().map(|c| c.flatten(TOL)).collect();
        let areas: Vec<f64> = cs.iter().map(|c| c.area().abs()).collect();
        let mut outers = 0;
        let mut isl = 0;
        for i in 0..cs.len() {
            let probe = cs[i].start();
            let d = (0..cs.len()).filter(|&j| j != i && areas[j] > areas[i] && cs[j].bbox().contains_box(&cs[i].bbox()) && point_in_poly(&polys[j], probe)).count();
            if d == 0 {
                outers += 1;
            } else if d % 2 == 0 {
                isl += 1;
            }
        }
        (outers, isl)
    }

    #[test]
    fn growing_a_long_way_is_exact_and_quick() {
        // Lettering-like: a wavy outline of thousands of short edges.
        let n = 6000;
        let wavy = Contour::polyline(&(0..n).map(|i| i as f64 / n as f64 * std::f64::consts::TAU).map(|a| V2::from_angle(a) * (150.0 + 12.0 * (a * 23.0).sin())).collect::<Vec<_>>(), true);
        let t = web_time::Instant::now();
        let g = grow(std::slice::from_ref(&wavy), 40.0);
        assert!(t.elapsed().as_secs_f64() < 3.0, "{:?}", t.elapsed());
        assert_eq!(g.len(), 1);
        for s in g[0].segs() {
            for t in [0.0, 0.5] {
                let off = wavy.distance(s.at(t));
                assert!((off - 40.0).abs() < 0.2, "{off}");
            }
        }
    }

    #[test]
    fn signs_are_one_piece() {
        let Some(f) = fonts() else { return };
        for style in [SignStyle::CutOut, SignStyle::Connected] {
            for border in [SignBorder::None, SignBorder::Plain, SignBorder::Rounded, SignBorder::Double] {
                if style == SignStyle::CutOut && border == SignBorder::None {
                    continue;
                }
                let o = SignOpts { style, border, line1: "BOOM OAR".into(), line2: "ABODE".into(), ..Default::default() };
                let m = make_sign(&f, &o).unwrap();
                let (outers, isl) = islands(&m.contours);
                assert_eq!(isl, 0, "{style:?}/{border:?}: islands left");
                assert_eq!(outers, 1, "{style:?}/{border:?}: {outers} separate pieces");
            }
        }
    }

    /// Dots, accents, hyphens and quotes hang on nothing without a frame: they're tied on.
    #[test]
    fn loose_bits_of_letters_are_tied_on() {
        let Some(f) = fonts() else { return };
        for (line1, line2) in [("Jo-Ann's", ""), ("Ñandú i!", "est. 1999"), ("B:B;", "% & @")] {
            for top_rail in [false, true] {
                let o = SignOpts { style: SignStyle::Connected, border: SignBorder::None, line1: line1.into(), line2: line2.into(), top_rail, ..Default::default() };
                let m = make_sign(&f, &o).unwrap();
                assert_eq!(islands(&m.contours), (1, 0), "{line1:?} top rail {top_rail}");
            }
        }
    }

    #[test]
    fn a_double_border_stays_off_the_letters() {
        let Some(f) = fonts() else { return };
        let o = SignOpts { border: SignBorder::Double, line1: "HHH".into(), line2: String::new(), margin: 1.0, web: 6.0, holes: 0, ..Default::default() };
        let m = make_sign(&f, &o).unwrap();
        assert!(m.notes.iter().any(|n| n.contains("double border")), "{:?}", m.notes);
        assert_eq!(islands(&m.contours), (1, 0));
        // Frame line pieces and letters are all openings of their own, a web apart.
        let holes: Vec<&Contour> = m.contours.iter().filter(|c| !c.is_ccw()).collect();
        for (i, a) in holes.iter().enumerate() {
            for b in &holes[i + 1..] {
                let gap = a.flatten(0.05).iter().map(|p| b.distance(*p)).fold(f64::INFINITY, f64::min);
                assert!(gap > 3.0, "openings only {gap} mm apart");
            }
        }
    }

    /// A long name mustn't reach the notches in the banner's ends: its first letter opened into
    /// one and the letter's centre fell out.
    #[test]
    fn long_names_stay_clear_of_the_notches() {
        let Some(f) = fonts() else { return };
        for (name, sub) in [("O'BRIEN-WASHINGTON", ""), ("OO", "ESTABLISHED IN NINETEEN NINETY NINE"), ("OSBOURNE-DOO", "EST. 2024")] {
            for ring in [true, false] {
                let o = MonogramOpts { initial: "S".into(), name: name.into(), subtitle: sub.into(), ring, holes: 0, ..Default::default() };
                let m = make_monogram(&f, &o).unwrap();
                assert_eq!(islands(&m.contours), (1, 0), "{name:?} {sub:?} ring {ring}");
                assert!(!m.notes.iter().any(|n| n.contains("loose")), "{:?}", m.notes);
            }
        }
    }

    #[test]
    fn monogram_is_one_piece() {
        let Some(f) = fonts() else { return };
        for ring in [true, false] {
            let o = MonogramOpts { initial: "B".into(), name: "ROBERTSON".into(), ring, ..Default::default() };
            let m = make_monogram(&f, &o).unwrap();
            let (outers, isl) = islands(&m.contours);
            assert_eq!(isl, 0, "ring {ring}: islands left");
            assert_eq!(outers, 1, "ring {ring}: {outers} pieces");
            let bb = bbox_of(&m.contours);
            assert!(bb.w() > o.diameter * 0.9, "{bb:?}");
        }
    }

    #[test]
    fn stack_holes_line_up() {
        // A 10" square with a big window: holes go in the frame, through both layers.
        let i = 25.4;
        let mut win = Contour::rect(v2(2.0 * i, 2.0 * i), v2(8.0 * i, 8.0 * i));
        win.reverse();
        let art = vec![Contour::rect(v2(0.0, 0.0), v2(10.0 * i, 10.0 * i)), win];
        let s = make_stack(&art, &StackOpts::default()).unwrap();
        assert_eq!(s.layers.len(), 2);
        assert_eq!(s.holes.len(), 4, "{:?}", s.notes);
        for h in &s.holes {
            // In the frame band, not in the window.
            assert!(!(h.x > 2.0 * i && h.x < 8.0 * i && h.y > 2.0 * i && h.y < 8.0 * i), "{h:?}");
        }
        // The base is bigger than the top by the margin all round.
        let (tb, bb) = (bbox_of(&s.layers[0]), bbox_of(&s.layers[1]));
        assert!((bb.w() - tb.w() - 2.0 * 0.75 * i).abs() < 1.0, "{tb:?} {bb:?}");
        // Every layer has a hole at each spot.
        for l in &s.layers {
            let polys: Vec<Vec<V2>> = l.iter().map(|c| c.flatten(0.05)).collect();
            for h in &s.holes {
                assert!(!inside(l, &polys, *h), "hole missing at {h:?}");
            }
        }
    }

    #[test]
    #[ignore]
    fn render_examples() {
        let Some(f) = fonts() else { return };
        let Ok(dir) = std::env::var("DBG_DIR") else { return };
        let svg = |cs: &[Contour], name: &str| {
            let bb = bbox_of(cs);
            let mut s = format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='{} {} {} {}' width='900' style='background:#fff'><path fill-rule='evenodd' fill='#2b2f36' d='", bb.min.x - 5.0, -bb.max.y - 5.0, bb.w() + 10.0, bb.h() + 10.0);
            for c in cs {
                for (k, q) in c.flatten(0.2).iter().enumerate() {
                    s += &format!("{}{:.2},{:.2} ", if k == 0 { "M" } else { "L" }, q.x, -q.y);
                }
                s += "Z ";
            }
            s += "'/></svg>";
            std::fs::write(format!("{dir}/{name}.svg"), s).unwrap();
        };
        let m = make_sign(&f, &SignOpts { border: SignBorder::Double, ..Default::default() }).unwrap();
        svg(&m.contours, "sign_cutout");
        let m = make_sign(&f, &SignOpts { style: SignStyle::Connected, ..Default::default() }).unwrap();
        svg(&m.contours, "sign_connected");
        let m = make_monogram(&f, &MonogramOpts::default()).unwrap();
        svg(&m.contours, "monogram");
    }
}
