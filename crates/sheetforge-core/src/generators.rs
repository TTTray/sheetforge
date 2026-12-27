//! Parametric part generators and geometry helpers (bridges, arrays). All sizes in mm.

use crate::geom::{BoolOp, Contour, V2, Xform, point_in_poly, v2};
use crate::region::{combine, nesting};
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

const IN: f64 = 25.4;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Params(pub Vec<(String, f64)>);

impl Params {
    pub fn get(&self, k: &str) -> f64 {
        self.0.iter().find(|(n, _)| n == k).map(|(_, v)| *v).unwrap_or(0.0)
    }
    pub fn set(&mut self, k: &str, v: f64) {
        if let Some(x) = self.0.iter_mut().find(|(n, _)| n == k) {
            x.1 = v;
        } else {
            self.0.push((k.into(), v));
        }
    }
}

/// Parameter kinds: lengths are converted for display, counts and angles are not.
pub fn is_length(name: &str) -> bool {
    !matches!(name, "teeth" | "holes" | "petals" | "rings" | "count" | "pressure angle" | "start angle" | "module" | "symmetry" | "rows" | "cols")
}

pub fn generator_names() -> &'static [&'static str] {
    &["Flange", "Gusset", "Bracket", "Gear", "Sprocket", "Sign", "Mandala", "Bolt circle", "Kerf test"]
}

pub fn defaults(kind: &str) -> Params {
    let p = |v: &[(&str, f64)]| Params(v.iter().map(|(n, x)| (n.to_string(), *x)).collect());
    match kind {
        "Flange" => p(&[("outer diameter", 6.0 * IN), ("bore", 2.0 * IN), ("bolt circle", 4.5 * IN), ("holes", 6.0), ("hole diameter", 0.5 * IN)]),
        "Gusset" => p(&[("width", 4.0 * IN), ("height", 4.0 * IN), ("chamfer", 0.5 * IN), ("hole diameter", 0.0), ("lightening hole", 1.25 * IN)]),
        "Bracket" => p(&[("width", 4.0 * IN), ("height", 3.0 * IN), ("corner radius", 0.25 * IN), ("hole diameter", 0.375 * IN), ("hole inset", 0.5 * IN), ("slot length", 0.0)]),
        "Gear" => p(&[("teeth", 24.0), ("module", 4.0), ("pressure angle", 20.0), ("bore", 0.75 * IN)]),
        "Sprocket" => p(&[("teeth", 18.0), ("pitch", 0.5 * IN), ("roller diameter", 0.306 * IN), ("bore", 0.75 * IN)]),
        "Sign" => p(&[("width", 18.0 * IN), ("height", 6.0 * IN), ("corner radius", 0.5 * IN), ("border", 0.375 * IN), ("border width", 0.25 * IN), ("hole diameter", 0.25 * IN)]),
        "Mandala" => p(&[("diameter", 12.0 * IN), ("rings", 4.0), ("petals", 12.0), ("web", 0.2 * IN), ("bore", 1.0 * IN)]),
        "Bolt circle" => p(&[("bolt circle", 4.0 * IN), ("holes", 8.0), ("hole diameter", 0.375 * IN), ("start angle", 0.0)]),
        "Kerf test" => p(&[("square", 1.0 * IN), ("hole diameter", 0.5 * IN), ("count", 3.0)]),
        _ => Params(vec![]),
    }
}

/// Keep parameters in a sane range: whole numbers for counts, nothing that would hang or fill
/// memory (a million teeth), real numbers only.
pub fn clamp_params(kind: &str, p: &Params) -> Params {
    let d = defaults(kind);
    Params(
        p.0.iter()
            .map(|(k, v)| {
                let v = if v.is_finite() { *v } else { d.get(k) };
                let v = match k.as_str() {
                    "holes" => v.round().clamp(0.0, 360.0),
                    "teeth" => v.round().clamp(3.0, 500.0),
                    "petals" => v.round().clamp(3.0, 120.0),
                    "rings" => v.round().clamp(1.0, 40.0),
                    "count" | "rows" | "cols" => v.round().clamp(1.0, 100.0),
                    "symmetry" => v.round().clamp(1.0, 64.0),
                    "pressure angle" => v.clamp(10.0, 35.0),
                    "start angle" => v.clamp(-360.0, 360.0),
                    "module" => v.clamp(0.1, 100.0),
                    _ => v.clamp(0.0, 10_000.0),
                };
                (k.clone(), v)
            })
            .collect(),
    )
}

/// Things about these parameters that would make a bad part: holes overlapping each other or
/// breaking through an edge, a bore bigger than the part… Shown next to the preview.
pub fn param_notes(kind: &str, p: &Params, u: crate::doc::Units) -> Vec<String> {
    let p = clamp_params(kind, p);
    let web = 0.1 * IN;
    let mut out = vec![];
    let fmt = |mm: f64| format!("{} {}", u.fmt(mm), u.suffix());
    match kind {
        "Flange" | "Bolt circle" => {
            let n = p.get("holes");
            let (bc, hd) = (p.get("bolt circle"), p.get("hole diameter"));
            if n >= 2.0 && hd > 0.0 && hd + web > bc * (PI / n).sin() {
                out.push(format!("Bolt holes overlap or leave less than {} between them: fewer or smaller holes, or a bigger bolt circle.", fmt(web)));
            }
            if kind == "Flange" {
                let (od, bore) = (p.get("outer diameter"), p.get("bore"));
                if bore >= od - 2.0 * web {
                    out.push("The bore is as big as the flange: it was left out.".into());
                }
                if hd > 0.0 && n > 0.0 && (bc + hd) / 2.0 > od / 2.0 - web {
                    out.push("Bolt holes break through (or nearly) the outside edge.".into());
                }
                if hd > 0.0 && n > 0.0 && bore > 0.0 && (bc - hd) / 2.0 < bore / 2.0 + web {
                    out.push("Bolt holes break into (or nearly) the bore.".into());
                }
            }
        }
        "Bracket" => {
            let (w, h, r) = (p.get("width"), p.get("height"), p.get("corner radius"));
            let (hd, ins, sl) = (p.get("hole diameter"), p.get("hole inset"), p.get("slot length"));
            if hd > 0.0 {
                if ins - hd / 2.0 - sl / 2.0 < web || ins - hd / 2.0 < web {
                    out.push("Holes (or slots) are too close to the edge: more inset, smaller holes or shorter slots.".into());
                }
                if 2.0 * ins + sl + hd + web > w || 2.0 * ins + hd + web > h {
                    out.push("Holes run into each other: the plate is too small for this inset.".into());
                }
                let rr = r.min(w / 2.0).min(h / 2.0);
                if ins < rr && v2(ins, ins).dist(v2(rr, rr)) + hd / 2.0 > rr - web {
                    out.push("Corner holes break out through the rounded corners: a smaller corner radius or more inset.".into());
                }
            }
        }
        "Gusset" => {
            let (w, h, ch) = (p.get("width"), p.get("height"), p.get("chamfer"));
            if ch >= w.min(h) * 0.9 {
                out.push("The chamfer is as big as a leg: it was made smaller.".into());
            }
        }
        "Gear" => {
            let (z, m, bore) = (p.get("teeth"), p.get("module"), p.get("bore"));
            let root = m * z - 2.5 * m;
            if bore > 0.0 && bore > root - 2.0 * web {
                out.push("The bore cuts into the teeth: a smaller bore or more teeth.".into());
            }
        }
        _ => {}
    }
    out
}

/// Distance from `q` to the segment a–b.
fn seg_dist(q: V2, a: V2, b: V2) -> f64 {
    let ab = b - a;
    let t = if ab.len() < 1e-12 { 0.0 } else { ((q - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0) };
    q.dist(a + ab * t)
}

/// Generate a part's contours with its lower-left near `at`.
pub fn generate(kind: &str, p: &Params, at: V2) -> Vec<Contour> {
    let p = &clamp_params(kind, p);
    let mut out = match kind {
        "Flange" => flange(p),
        "Gusset" => gusset(p),
        "Bracket" => bracket(p),
        "Gear" => gear(p),
        "Sprocket" => sprocket(p),
        "Sign" => sign(p),
        "Mandala" => mandala(p),
        "Bolt circle" => bolt_circle(p),
        "Kerf test" => kerf_test(p),
        _ => vec![],
    };
    let bb = out.iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
    if !bb.is_empty() {
        let xf = Xform::translate(at - bb.min);
        for c in &mut out {
            c.transform(&xf);
        }
    }
    out
}

fn flange(p: &Params) -> Vec<Contour> {
    let c = V2::ZERO;
    let od = p.get("outer diameter");
    let mut v = vec![Contour::circle(c, od / 2.0)];
    if p.get("bore") > 0.0 && p.get("bore") < od - 0.2 * IN {
        v.push(Contour::circle(c, p.get("bore") / 2.0));
    }
    let n = p.get("holes").round().max(0.0) as usize;
    for i in 0..n {
        let a = TAU * i as f64 / n as f64;
        v.push(Contour::circle(V2::from_angle(a) * (p.get("bolt circle") / 2.0), p.get("hole diameter") / 2.0));
    }
    v
}

fn bolt_circle(p: &Params) -> Vec<Contour> {
    let n = p.get("holes").round().max(1.0) as usize;
    let a0 = p.get("start angle").to_radians();
    (0..n).map(|i| Contour::circle(V2::from_angle(a0 + TAU * i as f64 / n as f64) * (p.get("bolt circle") / 2.0), p.get("hole diameter") / 2.0)).collect()
}

fn gusset(p: &Params) -> Vec<Contour> {
    let (w, h) = (p.get("width").max(0.5 * IN), p.get("height").max(0.5 * IN));
    // A chamfer as big as a leg would fold the outline over itself.
    let ch = p.get("chamfer").min(w.min(h) * 0.6);
    let mut pts = vec![v2(0.0, 0.0), v2(w, 0.0)];
    if ch > 0.0 {
        pts.push(v2(w, ch));
        pts.push(v2(ch, h));
    }
    pts.push(v2(0.0, h));
    let web = 0.1 * IN;
    // Clearance from a point to the outline (the sloped edge and the two legs).
    let (d0, d1) = if ch > 0.0 { (v2(w, ch), v2(ch, h)) } else { (v2(w, 0.0), v2(0.0, h)) };
    let room = |q: V2| q.x.min(q.y).min(seg_dist(q, d0, d1)).min(w - q.x).min(h - q.y);
    let mut v = vec![Contour::polyline(&pts, true)];
    let hd = p.get("hole diameter");
    let mut mounts: Vec<V2> = vec![];
    if hd > 0.0 {
        // One hole along each leg, slid back from the sloped edge until it clears it.
        for along_x in [true, false] {
            let off = (hd * 1.5).max(hd / 2.0 + web);
            let mut t = 0.8;
            while t > 0.1 {
                let q = if along_x { v2(w * t, off) } else { v2(off, h * t) };
                if room(q) >= hd / 2.0 + web {
                    mounts.push(q);
                    v.push(Contour::circle(q, hd / 2.0));
                    break;
                }
                t -= 0.02;
            }
        }
    }
    let lh = p.get("lightening hole");
    if lh > 0.0 {
        // At the triangle's incentre, if it fits clear of the edges and the mounting holes.
        let hyp = (w * w + h * h).sqrt();
        let ri = (w + h - hyp) / 2.0;
        let q = v2(ri, ri);
        let r = lh / 2.0;
        if room(q) >= r + web && mounts.iter().all(|m| m.dist(q) >= r + hd / 2.0 + web) {
            v.push(Contour::circle(q, r));
        }
    }
    v
}

fn bracket(p: &Params) -> Vec<Contour> {
    let (w, h, r) = (p.get("width"), p.get("height"), p.get("corner radius"));
    let mut v = vec![Contour::rounded_rect(V2::ZERO, v2(w, h), r)];
    let hd = p.get("hole diameter");
    let ins = p.get("hole inset");
    let sl = p.get("slot length");
    if hd > 0.0 {
        for c in [v2(ins, ins), v2(w - ins, ins), v2(ins, h - ins), v2(w - ins, h - ins)] {
            if sl > 0.0 {
                v.push(Contour::slot(c - v2(sl / 2.0, 0.0), c + v2(sl / 2.0, 0.0), hd / 2.0));
            } else {
                v.push(Contour::circle(c, hd / 2.0));
            }
        }
    }
    v
}

fn gear(p: &Params) -> Vec<Contour> {
    let z = p.get("teeth").round().max(6.0);
    let m = p.get("module").max(0.1);
    let pa = p.get("pressure angle").to_radians();
    let rp = m * z / 2.0;
    let rb = rp * pa.cos();
    let ra = rp + m;
    let rf = (rp - 1.25 * m).max(0.1);
    let inv = |a: f64| a.tan() - a;
    // Half tooth angle at pitch circle.
    let half_pitch_ang = PI / (2.0 * z);
    let mut pts: Vec<V2> = vec![];
    let n = 10;
    for k in 0..z as usize {
        let center = TAU * k as f64 / z;
        // Involute flank from base (or root) to tip.
        let mut flank: Vec<(f64, f64)> = vec![]; // (radius, angle offset from tooth centre)
        let r0 = rb.max(rf);
        for i in 0..=n {
            let r = r0 + (ra - r0) * i as f64 / n as f64;
            let a = (rb / r).clamp(-1.0, 1.0).acos();
            let ap = (rb / rp).clamp(-1.0, 1.0).acos();
            let off = half_pitch_ang + inv(ap) - inv(a);
            flank.push((r, off));
        }
        // Root point before the flank.
        let root_off = flank[0].1 + (PI / z - flank[0].1) * 0.5;
        pts.push(V2::from_angle(center - root_off) * rf);
        if rf < rb {
            pts.push(V2::from_angle(center - flank[0].1) * rf);
        }
        for &(r, off) in &flank {
            pts.push(V2::from_angle(center - off) * r);
        }
        for &(r, off) in flank.iter().rev() {
            pts.push(V2::from_angle(center + off) * r);
        }
        if rf < rb {
            pts.push(V2::from_angle(center + flank[0].1) * rf);
        }
    }
    let mut v = vec![crate::curves::fit_arcs(&pts, true, 0.005)];
    if p.get("bore") > 0.0 {
        v.push(Contour::circle(V2::ZERO, p.get("bore") / 2.0));
    }
    v
}

fn sprocket(p: &Params) -> Vec<Contour> {
    let n = p.get("teeth").round().max(6.0);
    let pitch = p.get("pitch");
    let dr = p.get("roller diameter");
    let pd = pitch / (PI / n).sin();
    let seat = 0.505 * dr + 0.069 * (dr / IN).powf(1.0 / 3.0) * IN; // ANSI seating radius
    let od = pitch * (0.6 + 1.0 / (PI / n).tan());
    let ro = od / 2.0;
    let rp = pd / 2.0;
    let mut pts = vec![];
    for k in 0..n as usize {
        let a = TAU * k as f64 / n;
        let c = V2::from_angle(a) * rp;
        // Seat arc facing outward around the roller centre.
        let steps = 12;
        let half = 1.1f64;
        for i in 0..=steps {
            let t = a + PI - half + 2.0 * half * i as f64 / steps as f64;
            pts.push(c + V2::from_angle(t) * seat);
        }
        // Tooth tip between this seat and the next.
        let a2 = a + TAU / n / 2.0;
        pts.push(V2::from_angle(a2) * ro);
    }
    // The seat arcs above trace inward; reverse their order per seat so the outline is simple.
    let mut fixed = vec![];
    let per = 14;
    for k in 0..n as usize {
        let seg = &pts[k * per..k * per + per];
        let mut seat_pts = seg[..13].to_vec();
        seat_pts.reverse();
        fixed.extend(seat_pts);
        fixed.push(seg[13]);
    }
    let mut v = vec![crate::curves::fit_arcs(&fixed, true, 0.01)];
    if p.get("bore") > 0.0 {
        v.push(Contour::circle(V2::ZERO, p.get("bore") / 2.0));
    }
    v
}

fn sign(p: &Params) -> Vec<Contour> {
    let (w, h, r) = (p.get("width"), p.get("height"), p.get("corner radius"));
    let mut v = vec![Contour::rounded_rect(V2::ZERO, v2(w, h), r)];
    let b = p.get("border");
    let bw = p.get("border width");
    if b > 0.0 && bw > 0.0 {
        // Border band cut as 4 pieces: outer border minus (inner border ∪ bridge strips), so the
        // centre of the sign stays attached through the bridges.
        let outer = Contour::rounded_rect(v2(b, b), v2(w - b, h - b), (r - b).max(0.0));
        let inner = Contour::rounded_rect(v2(b + bw, b + bw), v2(w - b - bw, h - b - bw), (r - b - bw).max(0.0));
        // Mounting holes sit in the side bridges: make those wide enough to hold them.
        let hd = p.get("hole diameter");
        let gap = (bw * 1.5).max(if hd > 0.0 { hd + 0.2 * IN } else { 0.0 });
        let bridges = [
            Contour::rect(v2(w / 2.0 - gap / 2.0, -1.0), v2(w / 2.0 + gap / 2.0, h + 1.0)),
            Contour::rect(v2(-1.0, h / 2.0 - gap / 2.0), v2(w + 1.0, h / 2.0 + gap / 2.0)),
        ];
        let centre = combine(&[&[inner][..], &bridges[..1], &bridges[1..]], BoolOp::Union);
        v.extend(combine(&[&[outer][..], &centre[..]], BoolOp::Subtract));
    }
    let hd = p.get("hole diameter");
    if hd > 0.0 {
        // In the border band's side bridge when there's a band, else in from the edge.
        let ins = if b > 0.0 && bw > 0.0 { (b + bw / 2.0).max(hd / 2.0 + 0.1 * IN) } else { (b / 2.0).max(hd) };
        v.push(Contour::circle(v2(ins, h / 2.0), hd / 2.0));
        v.push(Contour::circle(v2(w - ins, h / 2.0), hd / 2.0));
    }
    v
}

fn mandala(p: &Params) -> Vec<Contour> {
    let d = p.get("diameter");
    let rings = p.get("rings").round().max(1.0) as usize;
    let petals = p.get("petals").round().max(3.0) as usize;
    let web = p.get("web").max(0.5);
    let r_out = d / 2.0;
    let bore = p.get("bore") / 2.0;
    let mut v = vec![Contour::circle(V2::ZERO, r_out)];
    let band = (r_out - bore - web) / rings as f64;
    for ring in 0..rings {
        let r0 = bore + web + ring as f64 * band;
        let r1 = r0 + band - web;
        if r1 <= r0 + 0.5 {
            continue;
        }
        let n = petals * (1 + ring % 2) + ring * 2;
        let twist = if ring % 2 == 1 { PI / n as f64 } else { 0.0 };
        for k in 0..n {
            let a = TAU * k as f64 / n as f64 + twist;
            let half = PI / n as f64 - web / ((r0 + r1) / 2.0);
            if half <= 0.02 {
                continue;
            }
            // Petal: teardrop between r0 and r1 within ±half.
            let mut pts = vec![];
            let steps = 16;
            for i in 0..=steps {
                let t = i as f64 / steps as f64;
                let ang = a - half + 2.0 * half * t;
                let bulge = (PI * t).sin();
                let rr = r0 + (r1 - r0) * (0.55 + 0.45 * bulge);
                pts.push(V2::from_angle(ang) * rr);
            }
            pts.push(V2::from_angle(a) * r0);
            v.push(crate::curves::fit_arcs(&pts, true, 0.02));
        }
    }
    if bore > 0.0 {
        v.push(Contour::circle(V2::ZERO, bore));
    }
    v
}

fn kerf_test(p: &Params) -> Vec<Contour> {
    let s = p.get("square");
    let hd = p.get("hole diameter");
    let n = p.get("count").round().max(1.0) as usize;
    let mut v = vec![];
    for i in 0..n {
        let x = i as f64 * (s * 1.5);
        let sq = Contour::rect(v2(x, 0.0), v2(x + s, s));
        v.push(sq);
        if hd > 0.0 && hd < s * 0.8 {
            v.push(Contour::circle(v2(x + s / 2.0, s / 2.0), hd / 2.0));
        }
    }
    v
}

/// Add stencil bridges: for each "cut-out" loop that has islands inside it, cut thin bands
/// across so the islands stay attached. Returns the new set of contours.
pub fn add_bridges(contours: &[Contour], width: f64, vertical: bool, cutout_depth_odd: bool) -> Vec<Contour> {
    let nest = nesting(contours);
    let mut out: Vec<Contour> = vec![];
    let mut consumed = vec![false; contours.len()];
    for (i, cut) in contours.iter().enumerate() {
        let kids: Vec<usize> = nest.children(i).collect();
        if !cut.closed || kids.is_empty() || (nest.depth[i] % 2 == 1) != cutout_depth_odd {
            continue;
        }
        let bb = cut.bbox();
        let mut stays: Vec<Vec<Contour>> = vec![];
        for &k in &kids {
            let c = contours[k].bbox().center();
            stays.push(vec![contours[k].clone()]);
            stays.push(vec![if vertical {
                Contour::rect(v2(c.x - width / 2.0, bb.min.y - 1.0), v2(c.x + width / 2.0, bb.max.y + 1.0))
            } else {
                Contour::rect(v2(bb.min.x - 1.0, c.y - width / 2.0), v2(bb.max.x + 1.0, c.y + width / 2.0))
            }]);
            consumed[k] = true;
        }
        consumed[i] = true;
        stays.insert(0, vec![cut.clone()]);
        out.extend(combine(&stays, BoolOp::Subtract));
    }
    out.extend(contours.iter().zip(consumed).filter(|(_, used)| !used).map(|(c, _)| c.clone()));
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum PatternKind {
    Circle,
    Hexagon,
    Square,
    Diamond,
    Slot,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatternOpts {
    pub kind: PatternKind,
    /// Hole size (diameter / across flats), mm.
    pub size: f64,
    /// Centre-to-centre spacing, mm.
    pub pitch: f64,
    /// Minimum web to the boundary and to existing holes, mm.
    pub margin: f64,
    /// Offset every other row by half a pitch (honeycomb).
    pub stagger: bool,
    /// Grid rotation, degrees.
    pub angle: f64,
}

impl Default for PatternOpts {
    fn default() -> Self {
        PatternOpts { kind: PatternKind::Circle, size: 0.25 * IN, pitch: 0.375 * IN, margin: 0.25 * IN, stagger: true, angle: 0.0 }
    }
}

/// The closest spacing a pattern can have in this shape: any less and it's a hundred thousand
/// holes.
pub fn closest_pitch(boundary: &Contour) -> f64 {
    let bb = boundary.bbox();
    bb.w().hypot(bb.h()) / 400.0
}

/// Fill the region inside `boundary` (minus `holes`) with a grid of holes.
pub fn pattern_fill(boundary: &Contour, holes: &[Contour], o: &PatternOpts) -> Vec<Contour> {
    let mut out = vec![];
    if o.pitch <= 0.0 || o.size <= 0.0 || !boundary.closed {
        return out;
    }
    let poly = boundary.flatten(0.05);
    let hole_polys: Vec<Vec<V2>> = holes.iter().map(|h| h.flatten(0.05)).collect();
    let bb = boundary.bbox();
    let c0 = bb.center();
    let rot = Xform::rotate(o.angle.to_radians());
    let r = o.size / 2.0;
    // Radius of the shape's circumscribed circle, for clearance checks.
    let reach = match o.kind {
        PatternKind::Hexagon => r / (PI / 6.0).cos(),
        PatternKind::Square => r * std::f64::consts::SQRT_2,
        PatternKind::Diamond => r,
        PatternKind::Slot => r * 2.0,
        PatternKind::Circle => r,
    };
    // No more rows and columns than this, whatever pitch was asked for.
    let mut oc = *o;
    oc.pitch = o.pitch.max(closest_pitch(boundary));
    let o = &oc;
    let row_h = if o.stagger { o.pitch * (3f64).sqrt() / 2.0 } else { o.pitch };
    let span = bb.w().hypot(bb.h()) / 2.0 + o.pitch;
    let nx = (span / o.pitch).ceil() as i64;
    let ny = (span / row_h).ceil() as i64;
    // What's near a place, without going over every hole and edge for each.
    let clear = o.margin + reach;
    let edges: Vec<crate::geom::Seg> = boundary.segs().collect();
    let edges_ix = crate::region::BoxIndex::new(edges.iter().map(|s| s.bbox()).collect());
    let holes_ix = crate::region::BoxIndex::new(holes.iter().map(|h| h.bbox()).collect());
    for j in -ny..=ny {
        for i in -nx..=nx {
            let off = if o.stagger && j.rem_euclid(2) == 1 { o.pitch / 2.0 } else { 0.0 };
            let local = v2(i as f64 * o.pitch + off, j as f64 * row_h);
            let c = c0 + rot.apply_vec(local);
            let around = crate::geom::BBox { min: c, max: c }.expand(clear);
            if !bb.contains(c)
                || edges_ix.any(&around, |k| edges[k].closest(c).1 < clear)
                || holes_ix.any(&around, |k| point_in_poly(&hole_polys[k], c) || holes[k].distance(c) < clear)
                || !point_in_poly(&poly, c)
            {
                continue;
            }
            let shape = match o.kind {
                PatternKind::Circle => Contour::circle(c, r),
                PatternKind::Hexagon => Contour::polygon(c, r / (PI / 6.0).cos(), 6, o.angle.to_radians() + PI / 6.0),
                PatternKind::Square => Contour::polygon(c, r * std::f64::consts::SQRT_2, 4, o.angle.to_radians() + PI / 4.0),
                PatternKind::Diamond => Contour::polygon(c, r, 4, o.angle.to_radians()),
                PatternKind::Slot => {
                    let d = rot.apply_vec(v2(r, 0.0));
                    Contour::slot(c - d, c + d, r / 2.0)
                }
            };
            out.push(shape);
        }
    }
    out
}

/// A solid backing plate around art: every outer loop grown by `dist` with round corners, the
/// overlapping ones merged and any gaps between them filled.
pub fn outline(contours: &[Contour], dist: f64) -> Vec<Contour> {
    let nest = nesting(contours);
    let grown: Vec<Vec<Contour>> = contours
        .iter()
        .zip(&nest.depth)
        .filter(|(c, d)| c.closed && c.area().abs() > 1e-9 && **d == 0)
        .filter_map(|(c, _)| {
            let mut g = crate::geom::offset_outward(c, dist);
            if g.is_empty() {
                // The exact arc offset gave up (many tiny arcs): fall back to a polygon offset.
                g = crate::makers::grow(std::slice::from_ref(c), dist);
            }
            g.into_iter().max_by(|a, b| a.area().abs().total_cmp(&b.area().abs())).map(|g| vec![g])
        })
        .collect();
    let all = combine(&grown, BoolOp::Union);
    let nest = nesting(&all);
    all.into_iter().zip(nest.depth).filter(|(_, d)| *d == 0).map(|(c, _)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_generators_produce_closed_loops() {
        for k in generator_names() {
            let cs = generate(k, &defaults(k), V2::ZERO);
            assert!(!cs.is_empty(), "{k}");
            for c in &cs {
                assert!(c.closed && c.area().abs() > 0.0, "{k}");
            }
        }
    }

    #[test]
    fn sign_border_has_four_pieces() {
        let cs = generate("Sign", &defaults("Sign"), V2::ZERO);
        // plate + 4 border pieces + 2 mounting holes
        assert_eq!(cs.len(), 7, "{}", cs.len());
    }

    #[test]
    fn pattern_fill_respects_margin() {
        let plate = Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0));
        let hole = Contour::circle(v2(50.0, 50.0), 15.0);
        let o = PatternOpts { size: 5.0, pitch: 8.0, margin: 3.0, ..Default::default() };
        let cs = pattern_fill(&plate, std::slice::from_ref(&hole), &o);
        assert!(cs.len() > 50, "{}", cs.len());
        for c in &cs {
            let ctr = c.bbox().center();
            assert!(plate.distance(ctr) >= 3.0 + 2.5 - 1e-9);
            assert!(hole.distance(ctr) >= 3.0 + 2.5 - 1e-9 && !hole.contains(ctr));
        }
    }

    #[test]
    fn weld_overlapping_squares() {
        let a = Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0));
        let b = Contour::rect(v2(5.0, 5.0), v2(15.0, 15.0)).reversed();
        let hole = Contour::rect(v2(1.0, 1.0), v2(3.0, 3.0));
        let w = crate::region::weld(&[a, b, hole]);
        assert_eq!(w.len(), 2);
        let total: f64 = w.iter().map(|c| c.area()).sum::<f64>().abs();
        assert!((total - (175.0 - 4.0)).abs() < 1e-6, "{total}");
    }

    #[test]
    fn outline_merges_letters() {
        let a = Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0));
        let b = Contour::rect(v2(12.0, 0.0), v2(22.0, 10.0));
        let hole = Contour::circle(v2(5.0, 5.0), 2.0);
        let o = outline(&[a, b, hole], 2.0);
        assert_eq!(o.len(), 1);
        assert!(o[0].bbox().w() > 25.9);
    }

    #[test]
    fn bridges_split_ring() {
        let ring = vec![Contour::circle(V2::ZERO, 20.0), Contour::circle(V2::ZERO, 10.0)];
        let out = add_bridges(&ring, 2.0, false, false);
        // Two halves of the ring, no island left.
        assert_eq!(out.len(), 2, "{out:?}");
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;

    #[test]
    fn silly_parameters_are_limited_and_explained() {
        let mut p = defaults("Bolt circle");
        p.set("holes", 1e12);
        let cs = generate("Bolt circle", &p, V2::ZERO);
        assert_eq!(cs.len(), 360);
        p.set("holes", f64::NAN);
        assert_eq!(generate("Bolt circle", &p, V2::ZERO).len(), 8);
        let mut g = defaults("Gear");
        g.set("teeth", 1e9);
        assert!(!generate("Gear", &g, V2::ZERO).is_empty());
        // Twelve 1.25" holes on the default flange overlap: said so.
        let mut f = defaults("Flange");
        f.set("holes", 12.0);
        f.set("hole diameter", 1.25 * IN);
        assert!(param_notes("Flange", &f, Default::default()).iter().any(|n| n.contains("overlap")));
        assert!(param_notes("Flange", &defaults("Flange"), Default::default()).is_empty());
        // A chamfer bigger than the leg doesn't fold the gusset over itself.
        let mut gu = defaults("Gusset");
        gu.set("chamfer", 5.0 * IN);
        let cs = generate("Gusset", &gu, V2::ZERO);
        assert!(cs[0].area().abs() > 1.0);
        // Gusset holes clear the sloped edge by at least the web.
        let mut gu = defaults("Gusset");
        gu.set("hole diameter", 0.75 * IN);
        let cs = generate("Gusset", &gu, V2::ZERO);
        let outline = cs[0].clone();
        for h in &cs[1..] {
            let bb = h.bbox();
            assert!(outline.bbox().contains_box(&bb));
            let inter = combine(&[&[outline.clone()][..], std::slice::from_ref(h)], BoolOp::Intersect);
            let a: f64 = inter.iter().map(|c| c.area().abs()).sum();
            assert!((a - h.area().abs()).abs() < 1e-3, "hole breaks out");
        }
    }
}
