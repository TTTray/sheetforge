//! The Sketch tab on screen: the ribbon and its options strip, tools that work on what's drawn
//! (constraints, dimension, fillet, extend, break, offset, mirror), dimensions and constraint
//! symbols on the drawing, the right-click menu and the side panel.

use crate::app::{App, len_edit};
use crate::canvas::{ArcBy, CircleBy, RectBy, Tool};
use crate::icons::{self, Icon};
use crate::sketch_screen::FormKind;
use crate::sketch_ui::{NodeRef, SkMode, curve_mid, curve_seg, flat, label_rect};
use crate::theme;
use egui::{Color32, Pos2, Rect, RichText, Shape, Stroke, vec2};
use sheetforge_core::doc::Prim;
use sheetforge_core::geom::{V2, v2};
use sheetforge_core::sketch::{Constraint, Curve, Sketch, SketchState};
use sheetforge_core::{Id, Units};

/// "1 line", "3 lines".
pub fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// What's picked, and what the pointer is on.
const PICKED: Color32 = Color32::from_rgb(255, 196, 87);
const HOT: Color32 = Color32::from_rgb(160, 200, 255);

/// Constraint tools: key, icon, name, what to click.
pub const CONSTRAINTS: [(&str, Icon, &str, &str); 13] = [
    ("hv", Icon::ConHv, "Horizontal/Vertical", "click a line or two points: level or upright, whichever is nearer"),
    ("coincident", Icon::ConCoincident, "Coincident", "click two points to join them, or a point and a line to keep the point on it"),
    ("tangent", Icon::ConTangent, "Tangent", "click a line and an arc or circle (or two arcs) so they flow into each other"),
    ("equal", Icon::ConEqual, "Equal", "click two lines, or two arcs or circles, to make them the same size"),
    ("parallel", Icon::ConParallel, "Parallel", "click two lines"),
    ("perpendicular", Icon::ConPerp, "Perpendicular", "click two lines to make them square to each other"),
    ("horizontal", Icon::ConHorizontal, "Horizontal", "click a line to make it level, or two points to line them up side by side"),
    ("vertical", Icon::ConVertical, "Vertical", "click a line to make it upright, or two points to line them up one above the other"),
    ("fix", Icon::ConFix, "Fix/Unfix", "click a point or line to lock it where it is; click it again to free it"),
    ("midpoint", Icon::ConMidpoint, "MidPoint", "click a point and a line to keep the point in the line's middle"),
    ("concentric", Icon::ConConcentric, "Concentric", "click two arcs or circles to give them the same centre"),
    ("collinear", Icon::ConCollinear, "Collinear", "click two lines to put them on one straight line"),
    ("symmetric", Icon::ConSymmetric, "Symmetry", "click two points, lines or circles, then the line between them"),
];

fn constraint_name(key: &str) -> (Icon, &'static str, &'static str) {
    if key == "auto" {
        return (Icon::AutoConstrain, "Sketch Constrainer", "click one or two things: they get the constraint they nearly have already");
    }
    CONSTRAINTS.iter().find(|c| c.0 == key).map_or((Icon::ConFix, "Constraint", ""), |c| (c.1, c.2, c.3))
}

/// What a constraint button would do with the current picks.
enum Plan {
    Add(Vec<Constraint>),
    Merge(usize, usize),
    /// Lock these points (or free them when they're all locked).
    Fix(Vec<usize>),
}

fn plan(s: &Sketch, what: &str, pts: &[usize], cvs: &[usize]) -> Option<Plan> {
    use Constraint as K;
    let line = |c: usize| s.curves[c].is_line();
    // Nothing to hold on a spline but its points and ends.
    let spline = |c: usize| matches!(s.curves[c], Curve::Spline { .. });
    let ends_meet = |a: usize, b: usize| s.ends_of(a).zip(s.ends_of(b)).is_some_and(|((a, b), (c, d))| a == c || a == d || b == c || b == d);
    let run = |a: usize, b: usize| s.points[b].p - s.points[a].p;
    let all_lines = !cvs.is_empty() && cvs.iter().all(|&c| line(c));
    let all_round = !cvs.is_empty() && cvs.iter().all(|&c| s.curves[c].is_round());
    let ovals = !cvs.is_empty() && cvs.iter().all(|&c| matches!(s.curves[c], Curve::Ellipse { .. }));
    let one = |k: K| Some(Plan::Add(vec![k]));
    let pairs = |f: &dyn Fn(usize, usize) -> K| Some(Plan::Add(cvs[1..].iter().map(|&c| f(cvs[0], c)).collect()));
    match (what, pts, cvs) {
        ("hv", [], _) if all_lines => Some(Plan::Add(cvs.iter().map(|&c| { let d = s.ends_of(c).map_or(V2::ZERO, |(a, b)| run(a, b)); if d.x.abs() >= d.y.abs() { K::Horizontal(c) } else { K::Vertical(c) } }).collect())),
        ("hv", &[a, b], []) => one(if run(a, b).x.abs() >= run(a, b).y.abs() { K::VDistance(a, b, 0.0) } else { K::HDistance(a, b, 0.0) }),
        ("auto", _, _) => {
            // What they nearly are already: the closest fit wins.
            let dir = |c: usize| s.ends_of(c).map_or(V2::ZERO, |(a, b)| run(a, b).norm());
            let key = match (pts, cvs) {
                (&[], &[c]) if line(c) => "hv",
                (&[_, _], &[]) => if run(pts[0], pts[1]).len() < 1.0 { "coincident" } else { "hv" },
                (&[_], &[_]) => "coincident",
                (&[], &[a, b]) if line(a) && line(b) => {
                    let (cross, dot) = (dir(a).cross(dir(b)).abs(), dir(a).dot(dir(b)).abs());
                    let near = s.ends_of(b).map_or(f64::MAX, |(p, _)| s.line_off(a, s.points[p].p));
                    if cross < dot { if near < 1.0 { "collinear" } else { "parallel" } } else { "perpendicular" }
                }
                (&[], &[a, b]) if s.curves[a].is_round() && s.curves[b].is_round() => {
                    let (p, q) = (s.centre_of(a)?, s.centre_of(b)?);
                    if run(p, q).len() < s.radius_of(a)?.min(s.radius_of(b)?) * 0.5 { "concentric" } else if ends_meet(a, b) { "tangent" } else { "equal" }
                }
                (&[], &[_, _]) => "tangent",
                _ => return None,
            };
            plan(s, key, pts, cvs)
        }
        ("horizontal", [], _) if all_lines => Some(Plan::Add(cvs.iter().map(|&c| K::Horizontal(c)).collect())),
        ("vertical", [], _) if all_lines => Some(Plan::Add(cvs.iter().map(|&c| K::Vertical(c)).collect())),
        ("horizontal", &[a, b], []) => one(K::VDistance(a, b, 0.0)),
        ("vertical", &[a, b], []) => one(K::HDistance(a, b, 0.0)),
        ("coincident", &[a, b], []) => Some(Plan::Merge(a, b)),
        ("coincident", [], &[a, b]) if a != b && !spline(a) && !spline(b) => {
            // The two ends that are nearest each other.
            let ((a0, a1), (b0, b1)) = s.ends_of(a).zip(s.ends_of(b))?;
            let (p, q) = [(a0, b0), (a0, b1), (a1, b0), (a1, b1)].into_iter().min_by(|x, y| run(x.0, x.1).len().total_cmp(&run(y.0, y.1).len()))?;
            (p != q).then_some(Plan::Merge(p, q))
        }
        ("coincident", &[p], &[c]) if !s.curves[c].points().contains(&p) && !spline(c) => one(K::PointOnCurve(p, c)),
        ("midpoint", &[p], &[c]) if line(c) && !s.curves[c].points().contains(&p) => one(K::Midpoint(p, c)),
        ("concentric", &[p], &[c]) if !line(c) && !spline(c) => s.centre_of(c).filter(|&q| q != p).map(|q| Plan::Merge(q, p)),
        ("tangent", [], &[a, b]) if spline(a) || spline(b) => ends_meet(a, b).then(|| Plan::Add(vec![K::Tangent(a, b)])),
        ("tangent", [], &[a, b]) if !(line(a) && line(b)) => one(K::Tangent(a, b)),
        ("equal", [], _) if cvs.len() >= 2 && (all_lines || all_round || ovals) => pairs(&K::Equal),
        ("parallel", [], _) if cvs.len() >= 2 && all_lines => pairs(&K::Parallel),
        ("collinear", [], _) if cvs.len() >= 2 && all_lines => pairs(&K::Collinear),
        ("concentric", [], _) if cvs.len() >= 2 && all_round => pairs(&K::Concentric),
        ("perpendicular", [], &[a, b]) if all_lines => one(K::Perpendicular(a, b)),
        ("symmetric", &[a, b], &[l]) if line(l) => one(K::Symmetric(a, b, l)),
        ("symmetric", [], &[a, b, l]) if line(l) => match (s.curves[a].clone(), s.curves[b].clone()) {
            (Curve::Circle { c: p, .. }, Curve::Circle { c: q, .. }) => Some(Plan::Add(vec![K::Symmetric(p, q, l), K::Equal(a, b)])),
            (Curve::Line { a: p0, b: p1 }, Curve::Line { a: q0, b: q1 }) => {
                // Pair up the ends that are already closest to mirroring each other.
                let Curve::Line { a: x, b: y } = s.curves[l] else { return None };
                let (o, d) = (s.points[x].p, (s.points[y].p - s.points[x].p).norm());
                let mirror = |q: V2| o + d * (2.0 * (q - o).dot(d)) - (q - o);
                let m = mirror(s.points[p0].p);
                let (q0, q1) = if m.dist(s.points[q0].p) <= m.dist(s.points[q1].p) { (q0, q1) } else { (q1, q0) };
                let ks: Vec<K> = [(p0, q0), (p1, q1)].into_iter().filter(|(p, q)| p != q).map(|(p, q)| K::Symmetric(p, q, l)).collect();
                (!ks.is_empty()).then_some(Plan::Add(ks))
            }
            _ => None,
        },
        ("fix", _, _) if !pts.is_empty() || !cvs.is_empty() => {
            let mut p: Vec<usize> = pts.iter().copied().chain(cvs.iter().flat_map(|&c| s.curves[c].points())).collect();
            p.sort_unstable();
            p.dedup();
            Some(Plan::Fix(p))
        }
        _ => None,
    }
}

/// The picture for a constraint; None for a dimension with a size.
fn con_icon(k: &Constraint) -> Option<Icon> {
    Some(match k {
        Constraint::Horizontal(_) => Icon::ConHorizontal,
        Constraint::Vertical(_) => Icon::ConVertical,
        Constraint::VDistance(_, _, v) if *v == 0.0 => Icon::ConHorizontal,
        Constraint::HDistance(_, _, v) if *v == 0.0 => Icon::ConVertical,
        Constraint::Parallel(..) => Icon::ConParallel,
        Constraint::Perpendicular(..) => Icon::ConPerp,
        Constraint::Tangent(..) => Icon::ConTangent,
        Constraint::Equal(..) => Icon::ConEqual,
        Constraint::Coincident(..) | Constraint::PointOnCurve(..) => Icon::ConCoincident,
        Constraint::Midpoint(..) => Icon::ConMidpoint,
        Constraint::Symmetric(..) => Icon::ConSymmetric,
        Constraint::Concentric(..) => Icon::ConConcentric,
        Constraint::Collinear(..) => Icon::ConCollinear,
        Constraint::PatternTurn(..) => Icon::Circular,
        Constraint::PatternMove(..) | Constraint::PatternSize(..) => Icon::Rows,
        _ => return None,
    })
}

/// A dimension as drawn, in drawing coordinates.
struct DimDraw {
    lines: Vec<(V2, V2)>,
    /// Arrow tips and the way each points.
    arrows: Vec<(V2, V2)>,
    arc: Vec<V2>,
    label: V2,
}

/// Older sketches keep a circle's size as a radius; people read circles by diameter.
fn as_diameter(s: &Sketch, k: &Constraint) -> bool {
    matches!(k, Constraint::Radius(c, _) if matches!(s.curves.get(*c), Some(Curve::Circle { .. })))
}

/// A dimension's value as people read it (mm or degrees).
fn shown_value(s: &Sketch, k: &Constraint) -> f64 {
    k.value().unwrap_or(0.0) * if as_diameter(s, k) { 2.0 } else { 1.0 }
}

/// A size as it's written on the drawing. `k`: which constraint, for its formula and whether it's
/// only for reference (in brackets).
fn dim_text(s: &Sketch, i: Option<usize>, k: &Constraint, u: Units, units: bool) -> String {
    let v = shown_value(s, k);
    let num = |v: f64| {
        // At least the places people expect: 4.000 in, 60.00 mm.
        let (places, t) = (if u == Units::Inch { 3 } else { 2 }, trim_zeros(&u.fmt(v)).to_string());
        let have = t.split('.').nth(1).map_or(0, |d| d.len());
        let t = if have < places { format!("{:.*}", places, u.from_mm(v)) } else { t };
        if units { format!("{t} {}", u.suffix()) } else { t }
    };
    let t = match k {
        Constraint::Angle(..) => format!("{}°", trim_zeros(&format!("{v:.2}"))),
        Constraint::Diameter(..) => format!("Ø{}", num(v)),
        Constraint::Radius(..) if as_diameter(s, k) => format!("Ø{}", num(v)),
        Constraint::Radius(..) => format!("R{}", num(v)),
        _ => num(v),
    };
    let info = i.map(|i| s.info(i)).unwrap_or_default();
    if info.driven { format!("({t})") } else if !info.expr.is_empty() { format!("fx: {t}") } else { t }
}

pub fn trim_zeros(t: &str) -> &str {
    if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.') } else { t }
}

fn mid(a: V2, b: V2) -> V2 {
    (a + b) * 0.5
}

/// Where two lines' directions cross.
fn crossing(p: V2, d: V2, q: V2, e: V2) -> Option<V2> {
    let x = d.cross(e);
    (x.abs() > 1e-9).then(|| p + d * ((q - p).cross(e) / x))
}

/// The two spots a straight dimension runs between, and the direction it's measured in.
fn dim_span(s: &Sketch, k: &Constraint) -> Option<(V2, V2, V2)> {
    let pt = |i: usize| s.points[i].p;
    let foot = |p: V2, l: usize| match s.curves[l] {
        Curve::Line { a, b } => {
            let d = (pt(b) - pt(a)).norm();
            Some((pt(a) + d * (p - pt(a)).dot(d), d))
        }
        _ => None,
    };
    let along = |a: V2, b: V2| if a.dist(b) > 1e-9 { (b - a).norm() } else { v2(1.0, 0.0) };
    Some(match *k {
        Constraint::Length(c, _) => match s.curves[c] {
            Curve::Line { a, b } => (pt(a), pt(b), along(pt(a), pt(b))),
            _ => return None,
        },
        Constraint::Distance(a, b, _) => (pt(a), pt(b), along(pt(a), pt(b))),
        Constraint::HDistance(a, b, _) => (pt(a), pt(b), v2(1.0, 0.0)),
        Constraint::VDistance(a, b, _) => (pt(a), pt(b), v2(0.0, 1.0)),
        Constraint::PointLineDistance(p, l, _) => {
            let (f, d) = foot(pt(p), l)?;
            (pt(p), f, if f.dist(pt(p)) > 1e-9 { (f - pt(p)).norm() } else { d.perp() })
        }
        Constraint::LineDistance(a, b, _) => {
            let Curve::Line { a: p, b: q } = s.curves[b] else { return None };
            let m = mid(pt(p), pt(q));
            let (f, d) = foot(m, a)?;
            (m, f, if f.dist(m) > 1e-9 { (f - m).norm() } else { d.perp() })
        }
        // To the edge of a circle: square to the line, or along the line between the centres.
        Constraint::LineCircle(l, c, _) => {
            let (o, r) = (pt(s.centre_of(c)?), s.radius_of(c)?);
            let (f, d) = foot(o, l)?;
            let u = if f.dist(o) > 1e-9 { (f - o).norm() } else { d.perp() };
            (o + u * r, f, u)
        }
        Constraint::PointCircle(p, c, _) => {
            let (o, r) = (pt(s.centre_of(c)?), s.radius_of(c)?);
            let u = along(o, pt(p));
            (pt(p), o + u * r, u)
        }
        Constraint::CircleCircle(a, b, _) => {
            let ((oa, ra), (ob, rb)) = ((pt(s.centre_of(a)?), s.radius_of(a)?), (pt(s.centre_of(b)?), s.radius_of(b)?));
            let u = along(oa, ob);
            if oa.dist(ob) <= (ra - rb).abs() {
                // One inside the other: the thin side.
                let u = if ra > rb { u } else { -u };
                (oa + u * ra, ob + u * rb, u)
            } else {
                (oa + u * ra, ob - u * rb, u)
            }
        }
        _ => return None,
    })
}

/// Vertex of an angle dimension and the two directions it opens between.
fn angle_rays(s: &Sketch, a: usize, b: usize, deg: f64) -> Option<(V2, V2, V2)> {
    let ends = |c: usize| match s.curves[c] {
        Curve::Line { a, b } => Some((s.points[a].p, s.points[b].p)),
        _ => None,
    };
    let ((a0, a1), (b0, b1)) = (ends(a)?, ends(b)?);
    let v = crossing(a0, a1 - a0, b0, b1 - b0)?;
    // The lines' far halves, seen from the corner; turned round when that's the other angle.
    let away = |p: V2, q: V2| if mid(p, q).dist(v) > 1e-6 { (mid(p, q) - v).norm() } else { (q - p).norm() };
    let (ra, rb) = (away(a0, a1), away(b0, b1));
    let seen = |x: V2, y: V2| x.cross(y).atan2(x.dot(y)).abs().to_degrees();
    let rb = if (seen(ra, rb) - deg).abs() <= (seen(ra, -rb) - deg).abs() { rb } else { -rb };
    Some((v, ra, rb))
}

/// What a dimension's label position is kept relative to.
fn dim_anchor(s: &Sketch, k: &Constraint) -> V2 {
    match *k {
        Constraint::Radius(c, _) | Constraint::Diameter(c, _) => s.centre_of(c).map_or(V2::ZERO, |p| s.points[p].p),
        Constraint::Angle(a, b, v) => angle_rays(s, a, b, v).map_or(V2::ZERO, |r| r.0),
        _ => dim_span(s, k).map_or(V2::ZERO, |(p, q, _)| mid(p, q)),
    }
}

/// Where a label goes by itself: clear of the shape. `px`: one screen pixel in the drawing.
fn auto_label(s: &Sketch, k: &Constraint, px: f64) -> V2 {
    match *k {
        Constraint::Radius(c, _) | Constraint::Diameter(c, _) => {
            let r = s.radius_of(c).unwrap_or(0.0);
            if let Curve::Ellipse { c, m, .. } = s.curves[c] {
                return (s.points[m].p - s.points[c].p).norm().perp() * (r + 30.0 * px);
            }
            let dir = match curve_seg(s, &s.curves[c]) {
                Some(sg) => (sg.at(0.5) - dim_anchor(s, k)).norm(),
                None => V2::from_angle(0.7),
            };
            dir * (r + 30.0 * px)
        }
        Constraint::Angle(a, b, v) => angle_rays(s, a, b, v).map_or(V2::ZERO, |(_, x, y)| {
            let m = x + y;
            (if m.len() > 1e-6 { m.norm() } else { x.perp() }) * (46.0 * px)
        }),
        _ => {
            let Some((p, q, d)) = dim_span(s, k) else { return V2::ZERO };
            // Away from the middle of the drawing.
            let n = s.points.len().max(1) as f64;
            let c = s.points.iter().fold(V2::ZERO, |m, x| m + x.p) * (1.0 / n);
            let across = d.perp();
            let side = if (mid(p, q) - c).dot(across) < -1e-9 { -1.0 } else { 1.0 };
            let reach = (p - q).dot(across).abs() / 2.0;
            // (Further out beside an upright line, where the text itself is wide.)
            across * (side * (reach + (26.0 + 30.0 * across.x.abs()) * px))
        }
    }
}

fn dim_draw(s: &Sketch, k: &Constraint, off: V2, px: f64) -> Option<DimDraw> {
    let at = dim_anchor(s, k) + off;
    let mut out = DimDraw { lines: vec![], arrows: vec![], arc: vec![], label: at };
    match *k {
        Constraint::Radius(c, _) | Constraint::Diameter(c, _) => {
            let o = s.points[s.centre_of(c)?].p;
            let r = s.radius_of(c)?;
            let u = if off.len() > 1e-9 { off.norm() } else { v2(1.0, 0.0) };
            // An ellipse's is its short half: along that way only.
            let u = match s.curves[c] {
                Curve::Ellipse { c, m, .. } => {
                    let n = (s.points[m].p - s.points[c].p).norm().perp();
                    if n.dot(u) < 0.0 { -n } else { n }
                }
                _ => u,
            };
            let e = o + u * r;
            if matches!(k, Constraint::Diameter(..)) || as_diameter(s, k) {
                let f = o - u * r;
                if off.len() > r {
                    // From outside: point at the edge.
                    out.lines.push((at, e));
                    out.arrows.push((e, -u));
                } else {
                    out.lines.push((f, e));
                    out.arrows.extend([(e, u), (f, -u)]);
                }
            } else {
                // From the text to the edge.
                out.lines.push((at, e));
                out.arrows.push((e, if off.len() > r { -u } else { u }));
            }
        }
        Constraint::Angle(a, b, v) => {
            let (o, x, y) = angle_rays(s, a, b, v)?;
            let r = off.len().max(8.0 * px);
            let turn = x.cross(y).atan2(x.dot(y));
            out.arc = (0..=32).map(|i| o + V2::from_angle(x.angle() + turn * i as f64 / 32.0) * r).collect();
            // Reach out to the arc where a line is too short for it.
            for (c, d) in [(a, x), (b, y)] {
                if let Curve::Line { a: p, b: q } = s.curves[c] {
                    let far = [p, q].iter().map(|&i| (s.points[i].p - o).dot(d)).fold(f64::MIN, f64::max);
                    if far < r {
                        out.lines.push((o + d * far.max(0.0), o + d * (r + 4.0 * px)));
                    }
                }
            }
            let sign = turn.signum();
            out.arrows.extend([(out.arc[0], x.perp() * -sign), (out.arc[32], y.perp() * sign)]);
        }
        _ => {
            let (p, q, d) = dim_span(s, k)?;
            let n = d.perp();
            let (p1, q1) = (p + n * (at - p).dot(n), q + n * (at - q).dot(n));
            for (a, b) in [(p, p1), (q, q1)] {
                if a.dist(b) > 4.0 * px {
                    let u = (b - a).norm();
                    out.lines.push((a + u * (3.0 * px), b + u * (5.0 * px)));
                }
            }
            let (tp, tq, tl) = (p1.dot(d), q1.dot(d), at.dot(d));
            let (lo, hi) = if tp <= tq { (p1, q1) } else { (q1, p1) };
            if hi.dist(lo) > 34.0 * px {
                out.arrows.extend([(lo, -d), (hi, d)]);
            } else {
                // Too tight for arrows between: point in from outside.
                out.arrows.extend([(lo, d), (hi, -d)]);
                out.lines.extend([(lo - d * (16.0 * px), lo), (hi, hi + d * (16.0 * px))]);
            }
            out.lines.push((lo, hi));
            if tl < tp.min(tq) {
                out.lines.push((at, lo));
            } else if tl > tp.max(tq) {
                out.lines.push((hi, at));
            }
        }
    }
    Some(out)
}

impl App {
    // ----------------------------------------------------------------------------------- labels

    fn px(&self) -> f64 {
        1.0 / self.view.scale.max(1e-9)
    }

    pub fn default_label(&self, k: usize) -> V2 {
        self.open_sketch().and_then(|s| s.constraints.get(k).map(|c| auto_label(s, c, self.px()))).unwrap_or(V2::ZERO)
    }

    /// Every dimension with a size: index, how it's drawn, its text.
    fn dims(&self) -> Vec<(usize, DimDraw, String)> {
        let Some(s) = self.open_sketch().filter(|_| self.sk.dims) else { return vec![] };
        let px = self.px();
        s.constraints
            .iter()
            .enumerate()
            .filter(|(_, k)| k.value().is_some() && con_icon(k).is_none())
            .filter_map(|(i, k)| {
                let off = s.labels.get(i).copied().flatten().unwrap_or_else(|| auto_label(s, k, px));
                Some((i, dim_draw(s, k, off, px)?, dim_text(s, Some(i), k, self.doc.units, !self.sk.hide_units)))
            })
            .collect()
    }

    pub fn dim_label_at(&self, screen: Pos2) -> Option<usize> {
        self.dims().iter().rev().find(|(_, d, t)| label_rect(t, self.view.w2s(d.label)).contains(screen)).map(|x| x.0)
    }

    /// The constraint symbols beside the lines they hold: (constraint, picture, centre).
    fn glyphs(&self) -> Vec<(usize, Icon, Pos2)> {
        let Some(s) = self.open_sketch().filter(|_| self.sk.constraints) else { return vec![] };
        let picked_only = self.sk.picked_only;
        let middle = s.points.iter().fold(V2::ZERO, |m, p| m + p.p) * (1.0 / s.points.len().max(1) as f64);
        let v = &self.view;
        let near = |c: usize| self.node.sel.contains(&NodeRef::Cv(c)) || self.node.hover == Some(NodeRef::Cv(c));
        let mut used: std::collections::HashMap<usize, f32> = Default::default();
        let mut axes: std::collections::HashSet<usize> = Default::default();
        let mut patterns: std::collections::HashSet<u32> = Default::default();
        let mut out: Vec<(usize, Icon, Pos2)> = vec![];
        // Where there's no room, only what's picked or pointed at shows its symbols.
        let mut place = |i: usize, icon: Icon, at: Pos2, always: bool| {
            if v.rect.contains(at) && (always || !picked_only && out.iter().all(|g| g.2.distance(at) > 15.0)) {
                out.push((i, icon, at));
            }
        };
        for (i, k) in s.constraints.iter().enumerate() {
            let Some(icon) = con_icon(k) else { continue };
            let this = self.node.sel.contains(&NodeRef::Con(i)) || self.node.hover == Some(NodeRef::Con(i));
            let by_point = |p: usize| v.w2s(s.points[p].p) + vec2(13.0, 13.0);
            match *k {
                // One symbol for a whole pattern, by its first copy.
                Constraint::PatternTurn(.., id) | Constraint::PatternMove(.., id) if !patterns.insert(id) => {}
                Constraint::PatternTurn(_, q, ..) | Constraint::PatternMove(_, q, ..) => place(i, icon, by_point(q), this),
                Constraint::PatternSize(..) => {}
                // Held on a construction line: the corners of a polygon on its circle.
                Constraint::PointOnCurve(_, c) if s.construction.contains(&c) && !this && !near(c) => {}
                Constraint::PointOnCurve(p, _) | Constraint::Midpoint(p, _) => place(i, icon, by_point(p), this),
                Constraint::HDistance(a, b, _) | Constraint::VDistance(a, b, _) | Constraint::Coincident(a, b) => place(i, icon, v.w2s(mid(s.points[a].p, s.points[b].p)), this),
                Constraint::Symmetric(_, _, l) if !axes.insert(l) => {}
                _ => {
                    for c in k.curves() {
                        let Some(cv) = s.curves.get(c) else { continue };
                        let (m, n) = curve_mid(s, cv);
                        // On the inside, clear of the sizes.
                        let n = if cv.is_line() && (m - middle).dot(n) > 0.0 { -n } else { n };
                        let n = vec2(n.x as f32, -n.y as f32);
                        let t = vec2(-n.y, n.x);
                        // Side by side along the line, centred on its middle.
                        let slot = used.entry(c).or_insert(0.0);
                        let long = curve_seg(s, cv).map_or(s.radius_of(c).unwrap_or(0.0) * 6.0, |g| g.length()) * v.scale;
                        if !this && !near(c) && long < (*slot as f64 + 1.0) * 18.0 + 24.0 {
                            continue;
                        }
                        let step = if *slot as i32 % 2 == 0 { *slot / 2.0 } else { -(*slot + 1.0) / 2.0 };
                        *slot += 1.0;
                        place(i, icon, v.w2s(m) + n * 13.0 + t * (step * 18.0), this || near(c));
                    }
                }
            }
        }
        out
    }

    pub fn glyph_at(&self, screen: Pos2) -> Option<usize> {
        self.glyphs().iter().rev().find(|g| g.2.distance(screen) <= 8.5).map(|g| g.0)
    }

    // ----------------------------------------------------------------------------------- tools

    /// Pick a tool that works on what's drawn. Things already picked are used right away.
    pub fn set_mode(&mut self, m: SkMode) {
        if self.sketch_edit.is_none() {
            return;
        }
        let sel = std::mem::take(&mut self.node.sel);
        self.set_tool(Tool::Select);
        self.node.sel = sel.into_iter().filter(|r| !matches!(r, NodeRef::Con(_))).collect();
        self.node.mode = Some(m);
        self.node.form = None;
        self.node.new_dim = None;
        match m {
            SkMode::Chamfer => {
                if self.node.chamfer[0] <= 0.0 {
                    self.node.chamfer[0] = if self.doc.units == Units::Inch { 0.25 * 25.4 } else { 5.0 };
                }
                self.node.sel.clear();
            }
            SkMode::Project | SkMode::TanCircle(_) => self.node.sel.clear(),
            SkMode::Mirror if !self.node.sel.is_empty() => self.mirror_next(),
            SkMode::Fillet => {
                if self.node.fillet_r <= 0.0 {
                    self.node.fillet_r = 0.25 * 25.4;
                }
                if self.node.sel.iter().any(|r| matches!(r, NodeRef::Pt(_))) {
                    self.sketch_op("fillet");
                    self.node.mode = None;
                } else {
                    self.node.sel.clear();
                }
            }
            SkMode::Extend | SkMode::Break => self.node.sel.clear(),
            SkMode::Offset => {
                self.node.sel.retain(|r| matches!(r, NodeRef::Cv(_)));
                self.node.offset_d = 0.0;
            }
            _ => {}
        }
    }

    /// Dimension (D): with things picked, the size follows the pointer until you click.
    pub fn dimension_mode(&mut self) {
        self.set_mode(SkMode::Dimension);
        if self.node.sel.len() > 2 {
            self.node.sel.clear();
        }
        self.begin_dimension();
    }

    /// A constraint button or key: apply it to what's picked, or wait for clicks.
    pub fn apply_constraint(&mut self, what: &'static str) {
        self.prune_nodes();
        if what == "construction" {
            self.toggle_construction();
            return;
        }
        let (pts, cvs) = self.picked_geometry();
        match self.open_sketch().and_then(|s| plan(s, what, &pts, &cvs)) {
            Some(p) => {
                self.run_plan(what, p);
                self.node.sel.clear();
            }
            None => {
                self.node.sel.clear();
                self.set_mode(SkMode::Constrain(what));
            }
        }
    }

    /// X: turn picked lines into construction and back, or set what's drawn next.
    pub fn toggle_construction(&mut self) {
        let (_, cvs) = self.picked_geometry();
        let on = match self.open_sketch() {
            // A mix becomes all construction.
            Some(s) if !cvs.is_empty() => !cvs.iter().all(|c| s.construction.contains(c)),
            _ => self.node.line_type == 0,
        };
        self.set_line_type(on as u8);
    }

    /// Normal (0), construction (1) or centre lines (2): what's picked, or what's drawn next.
    pub fn set_line_type(&mut self, kind: u8) {
        let (_, cvs) = self.picked_geometry();
        if cvs.is_empty() {
            self.node.line_type = kind;
            self.status(["New lines are cut lines", "New lines are drawn as construction: dashed, for reference, never cut", "New lines are centre lines: for reference, never cut"][kind.min(2) as usize].into());
            return;
        }
        self.checkpoint();
        self.with_sketch(None, move |s| {
            s.construction.retain(|c| !cvs.contains(c));
            s.centerlines.retain(|c| !cvs.contains(c));
            if kind > 0 {
                s.construction.extend(&cvs);
            }
            if kind == 2 {
                s.centerlines.extend(&cvs);
            }
        });
    }

    /// Apply, or say why not and leave the sketch as it was.
    fn run_plan(&mut self, what: &str, p: Plan) -> bool {
        let name = constraint_name(what).1;
        let before = self.sketch_state();
        self.checkpoint();
        let mut res: Result<(), String> = Ok(());
        let adding = matches!(p, Plan::Add(_));
        let zero = self.open_sketch().and_then(|s| s.origin);
        self.with_sketch(None, |s| match p {
            Plan::Add(ks) => s.constraints.extend(ks),
            Plan::Merge(a, b) => res = s.merge_points(a, b).map(|_| ()),
            Plan::Fix(ps) => {
                let free = ps.iter().all(|&p| s.points[p].fixed);
                for p in ps.into_iter().filter(|p| Some(*p) != zero) {
                    s.points[p].fixed = !free;
                }
            }
        });
        if let Err(e) = res {
            self.rollback();
            self.status(e);
            return false;
        }
        if self.node.report.is_some_and(|r| !r.converged) {
            self.rollback();
            self.status(format!("{name} can't hold together with the other constraints, so it wasn't added"));
            return false;
        }
        if adding && self.sketch_state().redundant.len() > before.redundant.len() {
            self.rollback();
            self.status(format!("{name}: already so because of the other constraints, nothing to add"));
            return false;
        }
        self.status(format!("{name} ✔"));
        true
    }

    /// A click with one of the click-to-apply tools.
    pub fn mode_click(&mut self, p: Pos2) {
        let Some(mode) = self.node.mode else { return };
        let hit = self.geometry_hit(p);
        let w = self.view.s2w(p);
        match mode {
            SkMode::Constrain(what) => {
                let Some(h) = hit else {
                    self.node.sel.clear();
                    return;
                };
                if let Some(i) = self.node.sel.iter().position(|x| *x == h) {
                    self.node.sel.remove(i);
                    return;
                }
                self.node.sel.push(h);
                let (pts, cvs) = self.picked_geometry();
                if let Some(pl) = self.open_sketch().and_then(|s| plan(s, what, &pts, &cvs)) {
                    self.run_plan(what, pl);
                    self.node.sel.clear();
                } else if self.node.sel.len() >= if what == "symmetric" { 3 } else { 2 } {
                    let (_, name, how) = constraint_name(what);
                    self.status(format!("{name}: {how}"));
                    self.node.sel = vec![h];
                }
            }
            SkMode::Dimension => match self.dim_label_at(p).filter(|_| self.node.sel.is_empty()) {
                Some(k) => self.open_dim_editor(k),
                None => self.dimension_click(hit, w),
            },
            SkMode::Chamfer => match self.corner_at(p) {
                Some(c) => {
                    let [a, b] = self.node.chamfer;
                    self.sketch_change(|s| s.chamfer_point(c, a, if b > 0.0 { b } else { a }).map(|_| "Corner cut off".into()).map_err(|e| format!("Chamfer: {e}")));
                }
                None => self.status("Chamfer: click a corner where two lines meet".into()),
            },
            SkMode::Form => self.form_click(hit),
            SkMode::Project => self.project_click(p),
            SkMode::TanCircle(n) => {
                let Some(NodeRef::Cv(c)) = hit.filter(|h| !self.node.sel.contains(h)) else { return };
                if self.open_sketch().is_some_and(|s| s.curves[c].is_free()) {
                    self.status("Pick lines, arcs or circles for it to touch".into());
                    return;
                }
                self.node.sel.push(NodeRef::Cv(c));
                self.node.clicks.push(w);
                if self.node.sel.len() >= n as usize {
                    let (_, cvs) = self.picked_geometry();
                    let at = std::mem::take(&mut self.node.clicks);
                    self.sketch_change(|s| s.tangent_circle(&cvs, &at).map(|_| "Circle added: it stays touching them".into()));
                    self.node.sel.clear();
                }
            }
            SkMode::Fillet => match self.corner_at(p) {
                Some(c) => {
                    self.node.sel = vec![NodeRef::Pt(c)];
                    self.sketch_op("fillet");
                    self.node.sel.clear();
                }
                None => self.status("Fillet: click a corner where two lines meet".into()),
            },
            SkMode::Extend => {
                let tol = 10.0 * self.px();
                self.sketch_change(|s| s.extend_at(w, tol));
            }
            SkMode::Break => match hit {
                Some(NodeRef::Cv(c)) => {
                    self.sketch_change(|s| s.break_curve(c, w).map(|_| "Broken in two".into()));
                }
                _ => self.status("Break: click along a line, arc or circle".into()),
            },
            SkMode::Offset => {
                let (_, cvs) = self.picked_geometry();
                if cvs.is_empty() {
                    if let Some(NodeRef::Cv(c)) = hit {
                        self.node.sel = self.open_sketch().map(|s| s.chain(c).into_iter().map(NodeRef::Cv).collect()).unwrap_or_default();
                    } else {
                        self.status("Offset: click the outline to copy".into());
                    }
                } else if let Some(d) = self.offset_distance(w) {
                    self.sketch_change(|s| s.offset_curves(&cvs, d).map(|n| format!("Offset: {} added", count(n.len(), "line"))));
                    self.node.sel.clear();
                    self.node.mode = None;
                }
            }
            SkMode::Mirror => match (self.node.mirror.clone(), hit) {
                (None, Some(h @ NodeRef::Cv(_))) => {
                    if let Some(i) = self.node.sel.iter().position(|x| *x == h) {
                        self.node.sel.remove(i);
                    } else {
                        self.node.sel.push(h);
                    }
                }
                (Some(what), Some(NodeRef::Cv(axis))) => {
                    if what.contains(&axis) {
                        self.status("Mirror: the mirror line can't be one of the things being mirrored".into());
                        return;
                    }
                    self.sketch_change(|s| s.mirror(&what, axis).map(|n| format!("Mirrored {}. The copy follows when you edit.", count(n.len(), "line"))));
                    self.node.mirror = None;
                    self.node.mode = None;
                    self.node.sel.clear();
                }
                (None, _) => self.status("Mirror: click what to mirror (or drag a box round it), then press Enter".into()),
                (Some(_), _) => self.status("Mirror: now click the line to mirror across".into()),
            },
        }
    }

    /// Mirror: what's picked is what gets mirrored; next comes the line.
    pub fn mirror_next(&mut self) {
        let (_, cvs) = self.picked_geometry();
        if cvs.is_empty() {
            self.status("Mirror: click what to mirror first".into());
            return;
        }
        self.node.mirror = Some(cvs);
        self.status("Now click the line to mirror across".into());
    }

    /// Change the sketch as one undo step; on an error nothing changes.
    pub fn sketch_change(&mut self, f: impl FnOnce(&mut Sketch) -> Result<String, String>) -> bool {
        self.checkpoint();
        let mut res = Err(String::new());
        self.with_sketch(None, |s| res = f(s));
        if res.is_ok() && self.node.report.is_some_and(|r| !r.converged) {
            res = Err("That doesn't fit with the constraints on it".into());
        }
        let ok = res.is_ok();
        match res {
            Ok(m) => self.status(m),
            Err(e) => {
                self.rollback();
                self.node.state = None;
                self.status(e);
            }
        }
        self.node.hover = None;
        ok
    }

    /// Picks for the pattern, move and scale windows.
    fn form_click(&mut self, hit: Option<NodeRef>) {
        let Some(f) = &mut self.node.form else { return };
        match hit {
            Some(NodeRef::Pt(p)) if f.at_centre => {
                f.centre = Some(p);
                f.at_centre = false;
            }
            // A circle's edge means its centre.
            Some(NodeRef::Cv(c)) if f.at_centre => {
                let Some(o) = self.open_sketch().and_then(|s| s.centre_of(c)) else { return };
                if let Some(f) = &mut self.node.form {
                    f.centre = Some(o);
                    f.at_centre = false;
                }
            }
            Some(h) if f.edit.is_none() => {
                if let Some(i) = self.node.sel.iter().position(|x| *x == h) {
                    self.node.sel.remove(i);
                } else {
                    self.node.sel.push(h);
                }
            }
            _ => {}
        }
    }

    /// Project: the outline of another shape comes in as construction lines that stay put.
    fn project_click(&mut self, p: Pos2) {
        let w = self.view.s2w(p);
        let tol = self.tol() as f64 / self.view.scale;
        let me = self.sketch_edit;
        let near = self.doc.entities.iter().filter(|e| Some(e.id) != me && self.doc.layer(e.layer).is_some_and(|l| l.visible)).flat_map(|e| &e.contours).map(|c| (c.distance(w), c)).filter(|x| x.0 <= tol).min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, c)) = near else {
            self.status("Project: click the outline of another shape in the drawing".into());
            return;
        };
        if c.verts.len() > 200 {
            self.status(format!("That outline has {} points: too many to bring into a sketch", c.verts.len()));
            return;
        }
        let c = c.clone();
        self.sketch_change(|s| {
            let (np, nc) = (s.points.len(), s.curves.len());
            s.append_contours(&[c], 1e-6);
            let keep: Vec<bool> = s.constraints.iter().map(|k| k.curves().iter().all(|&c| c < nc)).collect();
            s.keep_only(&keep);
            s.construction.extend(nc..s.curves.len());
            for p in &mut s.points[np..] {
                p.fixed = true;
            }
            Ok("Projected: these lines are for reference and stay where they are".into())
        });
    }

    /// Drop a dragged point onto another one: they become one.
    pub fn join_dropped(&mut self, p: usize) {
        let Some(s) = self.open_sketch() else { return };
        let tol = 1e-4_f64.max(0.5 * self.px());
        let at = s.points[p].p;
        let Some(q) = (0..s.points.len()).find(|&q| q != p && s.points[q].p.near(at, tol)) else { return };
        if s.curves.iter().any(|c| c.points().contains(&p) && c.points().contains(&q)) {
            return;
        }
        // Part of the same drag: one undo step.
        self.with_sketch(None, |s| {
            let _ = s.merge_points(q, p);
        });
        self.node.sel.clear();
        self.status("Joined".into());
    }

    /// Fillet: the corner meant by pointing at it, or at a line near it.
    fn corner_at(&self, p: Pos2) -> Option<usize> {
        self.open_sketch()?;
        let s = self.open_sketch()?;
        let two = |q: usize| {
            let on: Vec<&Curve> = s.curves.iter().filter(|c| c.points().contains(&q)).collect();
            on.len() == 2 && on.iter().all(|c| matches!(c, Curve::Line { .. }))
        };
        match self.geometry_hit(p)? {
            NodeRef::Pt(q) => two(q).then_some(q),
            NodeRef::Cv(c) => {
                let w = self.view.s2w(p);
                s.curves[c].points().into_iter().filter(|&q| two(q)).min_by(|&a, &b| s.points[a].p.dist(w).total_cmp(&s.points[b].p.dist(w)))
            }
            NodeRef::Con(_) => None,
        }
    }

    /// The offset the pointer asks for: its side, and its distance unless one was typed.
    fn offset_distance(&self, w: V2) -> Option<f64> {
        let (_, cvs) = self.picked_geometry();
        let d = self.open_sketch()?.offset_to(&cvs, w)?;
        let d = if self.node.offset_d > 0.0 {
            self.node.offset_d * d.signum()
        } else if self.snap_grid && self.grid_size > 0.0 {
            let g = self.grid_size / 2.0;
            (d / g).round() * g
        } else {
            d
        };
        (d.abs() > 1e-6).then_some(d)
    }

    /// Fillet / mirror / offset on the current picks.
    pub fn sketch_op(&mut self, what: &str) {
        if self.sketch_edit.is_none() {
            return;
        }
        let (mut pts, cvs) = self.picked_geometry();
        let (r, d) = (self.node.fillet_r, self.node.offset_d);
        match what {
            "fillet" if pts.is_empty() => self.status("Fillet: pick corner points where two lines meet".into()),
            "fillet" => {
                // Highest first, so taking a corner out doesn't renumber the others.
                pts.sort_unstable_by(|a, b| b.cmp(a));
                self.sketch_change(|s| {
                    let mut n = 0;
                    let mut err = String::new();
                    for p in pts {
                        match s.fillet_point(p, r) {
                            Ok(_) => n += 1,
                            Err(e) => err = e,
                        }
                    }
                    if n > 0 { Ok(format!("Rounded {}", count(n, "corner"))) } else { Err(format!("Fillet: {err}")) }
                });
                self.node.sel.clear();
            }
            "mirror" if cvs.len() < 2 => self.status("Mirror: pick the lines, then the mirror line last".into()),
            "mirror" => {
                let (axis, rest) = (cvs[cvs.len() - 1], cvs[..cvs.len() - 1].to_vec());
                self.sketch_change(|s| s.mirror(&rest, axis).map(|n| format!("Mirrored {}. The copy follows when you edit.", count(n.len(), "line"))).map_err(|e| format!("Mirror: {e}")));
                self.node.sel.clear();
            }
            _ if cvs.is_empty() => self.status("Offset: pick lines, arcs or circles".into()),
            _ => {
                self.sketch_change(|s| s.offset_curves(&cvs, d).map(|n| format!("Offset: {} added", count(n.len(), "line"))).map_err(|e| format!("Offset: {e}")));
                self.node.sel.clear();
            }
        }
    }

    // ----------------------------------------------------------------------------------- dimensions

    /// With enough picked for a size, its box opens at the pointer.
    fn begin_dimension(&mut self) {
        let (pts, cvs) = self.picked_geometry();
        let at = self.ix.cursor;
        self.node.new_dim = match self.open_sketch().map(|s| s.dimension_for(&pts, &cvs, at)) {
            Some(Ok(_)) => Some(crate::sketch_ui::NewDim { fresh: true, ..Default::default() }),
            _ => None,
        };
    }

    fn dimension_click(&mut self, hit: Option<NodeRef>, w: V2) {
        let n = self.node.sel.len();
        let typed = self.node.new_dim.as_ref().is_some_and(|d| d.typed);
        if n < 2
            && !typed
            && let Some(h) = hit
            && !self.node.sel.contains(&h)
        {
            self.node.sel.push(h);
            let (pts, cvs) = self.picked_geometry();
            if n == 1
                && let Some(Err(e)) = self.open_sketch().map(|s| s.dimension_for(&pts, &cvs, w))
            {
                self.status(e);
                self.node.sel.pop();
                return;
            }
            self.begin_dimension();
            return;
        }
        match &mut self.node.new_dim {
            // Put the text here; the box stays open for the size.
            Some(d) => {
                d.at = Some(w);
                // The click took the keyboard: typing still replaces the number that's there.
                d.fresh = !d.typed;
            }
            None if n == 0 => self.status("Dimension: click a line, a circle or arc, or two things to measure between".into()),
            None => self.status("Dimension: now click the second point or line".into()),
        }
    }

    /// Read a size as typed: (mm or degrees, the formula if it was one). `name = 4` also makes
    /// the named size.
    fn read_size(&mut self, text: &str, angle: bool) -> Result<(f64, String), String> {
        let t = text.trim().trim_start_matches(['Ø', '#']).trim_end_matches('°').trim();
        if let Some((name, expr)) = t.split_once('=') {
            let name = name.trim().trim_start_matches('#').trim().to_string();
            self.doc.set_param(&name, expr.trim(), angle)?;
            let v = self.doc.work_out(&name, angle)?;
            return Ok((v, name));
        }
        // (R1.5 is a radius; a name can start with R too.)
        let t = if t.len() > 1 && t.starts_with(['R', 'r']) && t[1..].starts_with(|c: char| c.is_ascii_digit() || c == '.') { &t[1..] } else { t };
        let plain = if angle { t.parse::<f64>().ok() } else { sheetforge_core::sketch::parse_length(t, self.doc.units.scale()) };
        let (v, expr) = match plain {
            Some(v) => (v, String::new()),
            None => (self.doc.work_out(t, angle)?, t.to_string()),
        };
        if v > 0.0 && v.is_finite() { Ok((v, expr)) } else { Err("a size has to be more than zero".into()) }
    }

    /// Make the dimension that's picked, with what's typed in its box.
    fn finish_dimension(&mut self) {
        let Some(d) = self.node.new_dim.clone() else { return };
        let at = d.at.unwrap_or(self.ix.cursor);
        let (pts, cvs) = self.picked_geometry();
        let Some(Ok(k)) = self.open_sketch().map(|s| s.dimension_for(&pts, &cvs, at)) else { return };
        if self.place_dimension(k, at, d.typed.then_some(d.text.as_str())) {
            self.node.new_dim = None;
            self.node.sel.clear();
        } else if let Some(d) = &mut self.node.new_dim {
            d.fresh = true;
        }
    }

    /// Add a dimension with its text at `at`. One that says nothing new goes in for reference,
    /// in brackets. False: what was typed can't be used, and nothing changed.
    fn place_dimension(&mut self, k: Constraint, at: V2, typed: Option<&str>) -> bool {
        let before = self.sketch_state();
        self.checkpoint();
        let size = match typed.map(|t| self.read_size(t, k.is_angle())) {
            Some(Err(e)) => {
                self.rollback();
                self.status(format!("⚠ {e}"));
                return false;
            }
            Some(Ok(v)) => Some(v),
            None => None,
        };
        let first = self.open_sketch().is_some_and(|s| !s.is_pinned() && !s.constraints.iter().enumerate().any(|(i, k)| !s.is_driven(i) && !k.is_angle() && k.value().is_some_and(|v| v != 0.0)));
        self.with_sketch(None, |s| s.constraints.push(k));
        let clash = self.node.report.is_some_and(|r| !r.converged);
        let spare = clash || self.sketch_state().redundant.len() > before.redundant.len();
        let ki = self.open_sketch().map_or(0, |s| s.constraints.len() - 1);
        self.with_sketch(None, |s| {
            s.info_mut(ki).driven = spare;
            s.labels.resize(ki + 1, None);
            s.labels[ki] = Some(at - dim_anchor(s, &k));
        });
        if spare {
            self.status("That size already follows from the others, so it's shown in brackets for reference".into());
            return true;
        }
        if let Some((v, expr)) = size {
            // The first size of all sets the scale: the shape stays as it was drawn.
            let now = k.value().unwrap_or(v);
            if first && !k.is_angle() && now > 1e-9 && (v / now - 1.0).abs() > 1e-9 {
                self.with_sketch(None, |s| s.scale_drawn(&k, v / now));
            }
            if !self.set_dimension(ki, v, None) {
                self.rollback();
                self.node.state = None;
                return false;
            }
            // One step to undo: the dimension and its size.
            self.undo.pop();
            self.set_formula(ki, expr);
        }
        self.status("Size set ✔".into());
        true
    }

    fn set_formula(&mut self, ki: usize, expr: String) {
        let unit = self.doc.units.scale();
        self.with_sketch(None, |s| {
            let d = s.info_mut(ki);
            d.unit = if expr.is_empty() { 0.0 } else { unit };
            d.expr = expr;
        });
    }

    /// Change a dimension to what was typed: a number, a formula, or `name = number`.
    fn retype_dimension(&mut self, ki: usize, text: &str) -> Result<(), String> {
        let k = self.open_sketch().and_then(|s| s.constraints.get(ki)).copied().ok_or("that size isn't there any more")?;
        if self.open_sketch().is_some_and(|s| s.is_driven(ki)) {
            return Err("this size follows from the others (that's why it's in brackets): change one of those".into());
        }
        let before = self.doc.clone();
        let (v, expr) = self.read_size(text, k.is_angle())?;
        // Older sketches keep a circle's size as a radius.
        self.with_sketch(None, |s| {
            if as_diameter(s, &k)
                && let Constraint::Radius(c, r) = k
            {
                s.constraints[ki] = Constraint::Diameter(c, r * 2.0);
            }
            s.info_mut(ki).expr.clear();
        });
        let steps = self.undo.len();
        if !self.set_dimension(ki, v, None) {
            self.doc = before;
            self.node.state = None;
            self.node.report = None;
            return Err("the shape can't take that size with its other constraints".into());
        }
        self.undo.truncate(steps);
        self.set_formula(ki, expr);
        if let Err(e) = self.doc.update_formulas() {
            self.doc = before;
            self.node.state = None;
            return Err(e);
        }
        self.push_undo(before);
        Ok(())
    }

    /// From the Parameters window: a dimension of any sketch, by name.
    pub fn set_dim_by_name(&mut self, name: &str, text: &str) -> Result<(), String> {
        let found = self.doc.entities.iter().find_map(|e| match &e.prim {
            Some(Prim::Sketch(s)) => s.dims.iter().position(|d| d.name == name).map(|k| (e.id, k)),
            _ => None,
        });
        let (id, k) = found.ok_or("that size isn't there any more")?;
        let was = self.sketch_edit.replace(id);
        let steps = self.undo.len();
        let r = self.retype_dimension(k, text);
        self.undo.truncate(steps);
        self.sketch_edit = was;
        r
    }

    pub fn open_dim_editor(&mut self, ki: usize) {
        let Some(s) = self.open_sketch() else { return };
        let Some(k) = s.constraints.get(ki).copied().filter(|k| k.value().is_some()) else { return };
        if s.is_driven(ki) {
            self.status("This size follows from the others (that's why it's in brackets)".into());
            return;
        }
        let v = shown_value(s, &k);
        let expr = s.info(ki).expr;
        let text = if !expr.is_empty() { expr } else if k.is_angle() { trim_zeros(&format!("{v:.2}")).to_string() } else { trim_zeros(&self.doc.units.fmt(v)).to_string() };
        let pos = self.dims().into_iter().find(|d| d.0 == ki).map_or(self.view.rect.center(), |d| self.view.w2s(d.1.label));
        self.node.edit_dim = Some((ki, text, pos, true));
        self.status("Type the size and press Enter. Fractions (3/8), units (10mm) and formulas (width/2) work.".into());
    }

    /// Set a dimension to a value as people read it. False: it can't be reached.
    fn set_dimension(&mut self, ki: usize, shown: f64, key: Option<String>) -> bool {
        let Some(s) = self.open_sketch() else { return false };
        let Some(k) = s.constraints.get(ki) else { return false };
        let v = if as_diameter(s, k) { shown / 2.0 } else { shown };
        let before = self.doc.clone();
        self.with_sketch(None, |s| {
            s.constraints[ki].set_value(v);
            // Nothing holds the part in place: keep its lower left corner where it is, so it
            // doesn't creep across the sheet as sizes change.
            if !s.is_pinned()
                && !s.origin.is_some_and(|o| s.constraints.iter().any(|k| k.points().contains(&o)) || s.curves.iter().any(|c| c.points().contains(&o)))
                && let Some(i) = s.curves.iter().flat_map(|c| c.points()).min_by(|&a, &b| (s.points[a].p.x + s.points[a].p.y).total_cmp(&(s.points[b].p.x + s.points[b].p.y)))
            {
                s.points[i].fixed = true;
                s.solve(None);
                s.points[i].fixed = false;
            }
        });
        if self.node.report.is_some_and(|r| !r.converged) {
            self.doc = before;
            self.node.state = None;
            self.node.report = None;
            self.status("The shape can't take that size with its other constraints".into());
            return false;
        }
        match key {
            Some(k) => self.checkpoint_coalesce(&k, before),
            None => self.push_undo(before),
        }
        true
    }

    /// The box for typing a dimension, on the drawing: a new one's, or the one being changed.
    pub fn dim_editor(&mut self, ui: &mut egui::Ui) {
        // `solid`: it takes clicks. One that follows the pointer lets them through to the drawing.
        let field = |ui: &mut egui::Ui, text: &mut String, pos: Pos2, pick: bool, solid: bool| -> (egui::Response, bool, bool) {
            egui::Area::new(egui::Id::NULL.with("dim_editor")).interactable(solid).fixed_pos(pos).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
                egui::Frame::new().fill(theme::PANEL_LO).stroke(Stroke::new(1.5, theme::ACCENT)).corner_radius(4).inner_margin(3).show(ui, |ui| {
                    let mut out = egui::TextEdit::singleline(text).desired_width(96.0).font(egui::TextStyle::Monospace).frame(egui::Frame::NONE).show(ui);
                    if pick {
                        // Everything picked, so typing replaces it.
                        out.response.request_focus();
                        let end = egui::text::CCursor::new(text.chars().count());
                        out.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
                        out.state.store(ui.ctx(), out.response.id);
                    }
                    let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                    (out.response.response.clone(), enter, esc)
                }).inner
            }).inner
        };
        if self.node.edit_dim.is_none()
            && let Some(mut d) = self.node.new_dim.take()
        {
            let (pts, cvs) = self.picked_geometry();
            let at = d.at.unwrap_or(self.ix.cursor);
            let Some((k, now)) = self.open_sketch().and_then(|s| s.dimension_for(&pts, &cvs, at).ok().map(|k| (k, shown_value(s, &k)))) else { return };
            // Until something is typed it shows what's there now.
            let measured = if k.is_angle() { trim_zeros(&format!("{now:.2}")).to_string() } else { trim_zeros(&self.doc.units.fmt(now)).to_string() };
            let follow = !d.typed && d.text != measured;
            if follow {
                d.text = measured;
            }
            // Beside the pointer, not under it: the next click is for the drawing.
            let pos = self.view.w2s(at) + if d.at.is_some() { vec2(-52.0, -13.0) } else { vec2(16.0, 14.0) };
            let (r, enter, esc) = field(ui, &mut d.text, pos, d.fresh || follow, d.at.is_some());
            d.typed |= r.changed();
            d.fresh = false;
            if !r.has_focus() && !enter {
                r.request_focus();
            }
            self.node.new_dim = Some(d);
            if esc {
                self.node.new_dim = None;
                self.node.sel.clear();
            } else if enter {
                self.finish_dimension();
            }
            return;
        }
        let Some((ki, mut text, pos, first)) = self.node.edit_dim.take() else { return };
        let (r, enter, esc) = field(ui, &mut text, pos - vec2(48.0, 13.0), first, true);
        if esc {
            return;
        }
        if !(enter || r.lost_focus() && !first) {
            self.node.edit_dim = Some((ki, text, pos, false));
            return;
        }
        match self.retype_dimension(ki, &text) {
            Ok(()) => self.status("Size set ✔".into()),
            Err(e) => {
                self.status(format!("⚠ {e}"));
                // Still open, to try another.
                if enter {
                    self.node.edit_dim = Some((ki, text, pos, true));
                }
            }
        }
    }

    // ----------------------------------------------------------------------------------- drawing

    pub fn draw_nodes(&self, p: &egui::Painter) {
        let Some(e) = self.sketch_edit.and_then(|id| self.doc.entity(id)) else { return };
        let Some(Prim::Sketch(s)) = &e.prim else { return };
        let v = &self.view;
        let px = self.px();
        let sel = |r: NodeRef| self.node.sel.contains(&r);
        let hov = |r: NodeRef| self.node.hover == Some(r);
        // Closed outlines shaded: what comes out as a part.
        let shade = Color32::from_rgba_unmultiplied(120, 150, 200, 40);
        for (verts, idx) in crate::makers_ui::metal_meshes(&e.contours).iter().filter(|_| self.sk.profile) {
            let mut mesh = egui::Mesh::default();
            for q in verts {
                mesh.colored_vertex(v.w2s(*q), shade);
            }
            for t in idx.chunks_exact(3) {
                mesh.add_triangle(t[0], t[1], t[2]);
            }
            p.add(Shape::mesh(mesh));
        }
        let state = self.node.state.as_ref();
        let pinned = |i: usize| state.is_some_and(|t| t.curve_fixed.get(i).copied().unwrap_or(false));
        let clash = |i: usize| state.is_some_and(|t| t.conflicting.iter().any(|&k| s.constraints.get(k).is_some_and(|k| k.curves().contains(&i))));
        // What a picked or pointed-at constraint holds lights up with it.
        let mut held: Vec<usize> = vec![];
        for r in self.node.sel.iter().chain(&self.node.hover) {
            if let NodeRef::Con(k) = r
                && let Some(k) = s.constraints.get(*k)
            {
                held.extend(k.curves());
            }
        }
        let line = |c: &Curve| -> Vec<Pos2> { flat(s, c, 0.6 * px).into_iter().map(|q| v.w2s(q)).collect() };
        for (i, c) in s.curves.iter().enumerate() {
            let r = NodeRef::Cv(i);
            let dashed = s.construction.contains(&i);
            if dashed && !self.sk.construction {
                continue;
            }
            let pts = line(c);
            let col = if clash(i) { theme::ERR } else if dashed { theme::SK_CONSTRUCTION } else if pinned(i) { theme::SK_FIXED } else { theme::SK_FREE };
            let (w, col) = if sel(r) {
                (2.8, PICKED)
            } else if hov(r) || held.contains(&i) {
                (2.8, HOT)
            } else {
                (1.8, col)
            };
            if s.centerlines.contains(&i) {
                p.extend(Shape::dashed_line_with_offset(&pts, Stroke::new(f32::min(w, 2.2) - 0.4, col), &[14.0, 3.0], &[4.0, 4.0], 0.0));
            } else if dashed {
                p.add(Shape::dashed_line(&pts, Stroke::new(f32::min(w, 2.2) - 0.4, col), 7.0, 4.0));
            } else {
                p.add(Shape::line(pts, Stroke::new(w, col)));
            }
        }
        for t in &s.texts {
            let on = [NodeRef::Pt(t.p)].iter().any(|r| sel(*r) || hov(*r));
            for c in &t.shape {
                let mut pts: Vec<Pos2> = c.flatten(0.6 * px).into_iter().map(|q| v.w2s(s.points[t.p].p + q)).collect();
                if c.closed && let Some(&f) = pts.first() {
                    pts.push(f);
                }
                p.add(Shape::line(pts, Stroke::new(1.5, if on { PICKED } else { theme::SK_FIXED })));
            }
        }
        // Dimensions.
        for (ki, d, text) in self.dims() {
            let on = sel(NodeRef::Con(ki));
            let col = if state.is_some_and(|t| t.conflicting.contains(&ki)) {
                theme::ERR
            } else if on {
                PICKED
            } else if hov(NodeRef::Con(ki)) {
                HOT
            } else if s.is_driven(ki) {
                theme::SK_DRIVEN
            } else {
                theme::SK_DIM
            };
            self.paint_dim(p, &d, if self.node.edit_dim.as_ref().is_some_and(|e| e.0 == ki) { "" } else { &text }, col);
        }
        // Constraint symbols.
        for (ki, icon, at) in self.glyphs() {
            let r = Rect::from_center_size(at, vec2(16.0, 16.0));
            let (on, h) = (sel(NodeRef::Con(ki)), hov(NodeRef::Con(ki)));
            let bad = state.is_some_and(|t| t.conflicting.contains(&ki));
            let col = if bad { theme::ERR } else if on { PICKED } else if h { HOT } else { theme::SK_GLYPH };
            p.rect(r, 3.0, theme::SK_GLYPH_BG, Stroke::new(1.0, col), egui::StrokeKind::Inside);
            icons::paint(p, r.shrink(1.0), icon, col);
        }
        // Points.
        for (i, pt) in s.points.iter().enumerate() {
            let r = NodeRef::Pt(i);
            let q = v.w2s(pt.p);
            if s.origin == Some(i) {
                // The sketch's zero, with a bit of each axis.
                p.line_segment([q, q + vec2(26.0, 0.0)], Stroke::new(1.2, Color32::from_rgb(200, 70, 70)));
                p.line_segment([q, q - vec2(0.0, 26.0)], Stroke::new(1.2, Color32::from_rgb(80, 170, 90)));
                p.circle_filled(q, if hov(r) || sel(r) { 5.0 } else { 3.8 }, if sel(r) { PICKED } else if hov(r) { HOT } else { Color32::from_rgb(214, 215, 218) });
                continue;
            }
            let big = sel(r) || hov(r);
            if !self.sk.points && !big {
                continue;
            }
            let held = pt.fixed || state.is_some_and(|t| t.point_fixed.get(i).copied().unwrap_or(false));
            let col = if sel(r) { PICKED } else if hov(r) { HOT } else if held { theme::SK_FIXED } else { theme::SK_FREE };
            let w = if big { 9.0 } else { 5.0 };
            p.rect_filled(Rect::from_center_size(q, vec2(w, w)), 0.5, col);
            if pt.fixed {
                p.rect_stroke(Rect::from_center_size(q, vec2(w + 4.0, w + 4.0)), 0.5, Stroke::new(1.0, theme::SK_GLYPH), egui::StrokeKind::Middle);
            }
        }
        self.draw_mode_preview(p, s);
    }

    fn paint_dim(&self, p: &egui::Painter, d: &DimDraw, text: &str, col: Color32) {
        let v = &self.view;
        let st = Stroke::new(1.0, col.gamma_multiply(0.85));
        for (a, b) in &d.lines {
            p.line_segment([v.w2s(*a), v.w2s(*b)], st);
        }
        if !d.arc.is_empty() {
            p.add(Shape::line(d.arc.iter().map(|q| v.w2s(*q)).collect(), st));
        }
        for (tip, dir) in &d.arrows {
            let t = v.w2s(*tip);
            let u = vec2(dir.x as f32, -dir.y as f32).normalized();
            let n = vec2(-u.y, u.x);
            p.add(Shape::convex_polygon(vec![t, t - u * 9.0 + n * 3.0, t - u * 9.0 - n * 3.0], col, Stroke::NONE));
        }
        if text.is_empty() {
            return;
        }
        let galley = p.layout_no_wrap(text.to_string(), egui::FontId::monospace(12.5), col);
        let r = Rect::from_center_size(v.w2s(d.label), galley.size() + vec2(8.0, 2.0));
        p.rect_filled(r, 2.0, theme::CANVAS.gamma_multiply(0.92));
        p.galley(r.min + vec2(4.0, 1.0), galley, col);
    }

    /// What the next click of a click-to-apply tool would do.
    fn draw_mode_preview(&self, p: &egui::Painter, s: &Sketch) {
        let Some(mode) = self.node.mode else { return };
        let v = &self.view;
        let w = self.ix.cursor;
        let at = v.w2s(w);
        if !v.rect.contains(at) || self.node.edit_dim.is_some() {
            return;
        }
        let show = Stroke::new(2.0, theme::SK_INK);
        let (pts, cvs) = self.picked_geometry();
        match mode {
            SkMode::Dimension => {
                let at = self.node.new_dim.as_ref().and_then(|d| d.at).unwrap_or(w);
                if let Ok(k) = s.dimension_for(&pts, &cvs, at)
                    && let Some(d) = dim_draw(s, &k, at - dim_anchor(s, &k), self.px())
                {
                    self.paint_dim(p, &d, "", theme::SK_DIM);
                }
            }
            SkMode::Form => {
                let Some(f) = &self.node.form else { return };
                if let Some(q) = self.form_about().and_then(|c| s.points.get(c)) {
                    p.circle_stroke(v.w2s(q.p), 7.0, Stroke::new(1.5, PICKED));
                }
                let lines: Vec<sheetforge_core::Contour> = match f.kind {
                    _ if cvs.is_empty() && f.edit.is_none() => vec![],
                    crate::sketch_screen::FormKind::Circular | crate::sketch_screen::FormKind::Rows => {
                        let Ok(pat) = self.form_pattern() else { return };
                        let centre = f.centre.and_then(|c| s.points.get(c)).map(|q| q.p);
                        if pat.turn && centre.is_none() || f.edit.is_some() { vec![] } else { s.pattern_preview(&cvs, centre, &pat) }
                    }
                    _ => {
                        let Ok(xf) = self.form_xform() else { return };
                        s.contours_of(&cvs).iter().map(|c| c.transformed(&xf)).collect()
                    }
                };
                for c in lines {
                    let mut pts: Vec<Pos2> = c.flatten(0.6 * self.px()).into_iter().map(|q| v.w2s(q)).collect();
                    if c.closed && let Some(&f) = pts.first() {
                        pts.push(f);
                    }
                    p.add(Shape::line(pts, Stroke::new(1.5, theme::SK_INK)));
                }
            }
            SkMode::Project | SkMode::TanCircle(_) => {}
            SkMode::Chamfer => {
                let Some(c) = self.corner_at(at) else { return };
                let o = s.points[c].p;
                let far: Vec<V2> = s.curves.iter().enumerate().filter(|(i, _)| !s.construction.contains(i)).filter_map(|(_, k)| match *k { Curve::Line { a, b } if a == c => Some(s.points[b].p), Curve::Line { a, b } if b == c => Some(s.points[a].p), _ => None }).collect();
                let [q1, q2] = far[..] else { return };
                let [d1, d2] = self.node.chamfer;
                let d2 = if d2 > 0.0 { d2 } else { d1 };
                if d1 < o.dist(q1) && d2 < o.dist(q2) {
                    p.line_segment([v.w2s(o + (q1 - o).norm() * d1), v.w2s(o + (q2 - o).norm() * d2)], show);
                }
                p.circle_stroke(v.w2s(o), 7.0, Stroke::new(1.5, theme::SK_INK));
            }
            SkMode::Fillet => {
                let Some(c) = self.corner_at(at) else { return };
                let o = s.points[c].p;
                let far: Vec<V2> = s.curves.iter().filter_map(|k| if let Curve::Line { a, b } = *k { if a == c { Some(s.points[b].p) } else if b == c { Some(s.points[a].p) } else { None } } else { None }).collect();
                let [q1, q2] = far[..] else { return };
                let (u1, u2) = ((q1 - o).norm(), (q2 - o).norm());
                let half = u1.cross(u2).atan2(u1.dot(u2)).abs() / 2.0;
                let r = self.node.fillet_r;
                let t = r / half.tan();
                let fits = half > 1e-3 && t < o.dist(q1) && t < o.dist(q2);
                if fits {
                    let ctr = o + (u1 + u2).norm() * (r / half.sin());
                    let (a, b) = (o + u1 * t, o + u2 * t);
                    if let Some((c, r, start, sweep)) = sheetforge_core::sketch_ops::arc_through(a, b, ctr + (o - ctr).norm() * r) {
                        p.add(Shape::line((0..=24).map(|i| v.w2s(c + V2::from_angle(start + sweep * i as f64 / 24.0) * r)).collect(), show));
                    }
                }
                p.circle_stroke(v.w2s(o), 7.0, Stroke::new(1.5, if fits { theme::SK_INK } else { theme::ERR }));
            }
            SkMode::Extend => {
                if let Some(pts) = s.extend_preview(w, 10.0 * self.px()) {
                    p.add(Shape::line(pts.into_iter().map(|q| v.w2s(q)).collect(), show));
                }
            }
            SkMode::Break => {
                if let Some(NodeRef::Cv(c)) = self.geometry_hit(at)
                    && let Some((q, _)) = s.curve_segs(c).iter().map(|g| { let (t, d) = g.closest(w); (g.at(t), d) }).min_by(|a, b| a.1.total_cmp(&b.1))
                {
                    let q = v.w2s(q);
                    p.line_segment([q - vec2(6.0, 6.0), q + vec2(6.0, 6.0)], show);
                    p.line_segment([q - vec2(6.0, -6.0), q + vec2(6.0, -6.0)], show);
                }
            }
            SkMode::Offset => {
                if !cvs.is_empty()
                    && let Some(d) = self.offset_distance(w)
                {
                    for c in s.offset_preview(&cvs, d) {
                        let mut pts: Vec<Pos2> = c.flatten(0.6 * self.px()).into_iter().map(|q| v.w2s(q)).collect();
                        if c.closed && let Some(&f) = pts.first() {
                            pts.push(f);
                        }
                        p.add(Shape::line(pts, show));
                    }
                    p.text(at + vec2(14.0, -8.0), egui::Align2::LEFT_BOTTOM, self.doc.units.fmt(d.abs()), egui::FontId::monospace(12.5), theme::SK_INK);
                }
            }
            SkMode::Constrain(_) | SkMode::Mirror => {
                let icon = match mode {
                    SkMode::Constrain(k) => constraint_name(k).0,
                    _ => Icon::Mirror,
                };
                icons::paint(p, Rect::from_center_size(at + vec2(18.0, 18.0), vec2(17.0, 17.0)), icon, theme::SK_GLYPH);
                for &c in self.node.mirror.iter().flatten() {
                    if let Some(c) = s.curves.get(c) {
                        p.add(Shape::line(flat(s, c, 0.6 * self.px()).into_iter().map(|q| v.w2s(q)).collect(), Stroke::new(3.0, PICKED)));
                    }
                }
            }
        }
    }

    /// How well defined the sketch is: text, colour, longer explanation.
    pub fn definition(&mut self) -> (String, Color32, &'static str) {
        if self.open_sketch().is_none_or(|s| s.curves.is_empty() && s.texts.is_empty()) {
            return (String::new(), theme::TEXT_DIM, "");
        }
        let st: SketchState = self.sketch_state();
        if !st.converged || !st.conflicting.is_empty() {
            ("Constraints clash".into(), theme::ERR, "The red dimensions or constraints can't all be true. Delete or change one.")
        } else if st.dof == 0 {
            ("Fully constrained".into(), theme::OK, "Every size is pinned down. Nothing changes shape unless you change a dimension.")
        } else {
            (format!("{} degree{} of freedom left", st.dof, if st.dof == 1 { "" } else { "s" }), theme::WARN, "How many sizes, angles or positions are still loose. Blue lines can still move: drag one to see how. It's fine to finish like this.")
        }
    }

    /// The strip under the toolbar on a small screen: the tool, its settings, what to click.
    pub fn sketch_strip(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (name, hint) = self.sketch_hint();
            let hint = self.say(&hint);
            ui.label(RichText::new(name).strong().color(theme::SK_INK));
            ui.separator();
            if self.node.mode == Some(SkMode::Mirror) && self.node.mirror.is_none() && !self.node.sel.is_empty() {
                if ui.button(RichText::new("Next: mirror line").strong()).clicked() {
                    self.mirror_next();
                }
                ui.separator();
            } else if self.node.mode.is_none() && self.tool != Tool::Select && self.tool_kinds(ui) {
                ui.separator();
            }
            ui.add(egui::Label::new(RichText::new(hint).color(theme::TEXT)).truncate());
        });
    }

    /// Which way a shape is drawn, and settings that go with it. True if it showed any.
    pub fn tool_kinds(&mut self, ui: &mut egui::Ui) -> bool {
        let u = self.doc.units;
        let was = (self.tool_opts.rect_by, self.tool_opts.circle_by, self.tool_opts.arc_by);
        let in_sketch = self.sketch_edit.is_some();
        let o = &mut self.tool_opts;
        if matches!(o.circle_by, CircleBy::Tan2 | CircleBy::Tan3) && !in_sketch {
            o.circle_by = CircleBy::Centre;
        }
        match self.tool {
            Tool::Rect => {
                ui.selectable_value(&mut o.rect_by, RectBy::Corners, "Corners");
                ui.selectable_value(&mut o.rect_by, RectBy::Centre, "From centre");
                ui.selectable_value(&mut o.rect_by, RectBy::Side, "At an angle").on_hover_text("Click one side's two ends, then how deep");
                // (The other ways are on the Sketch tab.)
                if matches!(o.rect_by, RectBy::EdgeCentre | RectBy::Rounded) && !in_sketch {
                    o.rect_by = RectBy::Corners;
                }
            }
            Tool::Circle => {
                ui.selectable_value(&mut o.circle_by, CircleBy::Centre, "Centre");
                ui.selectable_value(&mut o.circle_by, CircleBy::TwoPoints, "2 points").on_hover_text("Click straight across it");
                ui.selectable_value(&mut o.circle_by, CircleBy::ThreePoints, "3 points");
            }
            Tool::Arc => {
                ui.selectable_value(&mut o.arc_by, ArcBy::ThreePoints, "3 points").on_hover_text("Start, end, then a point it passes through");
                ui.selectable_value(&mut o.arc_by, ArcBy::Centre, "Centre").on_hover_text("Centre, start, then end (counter-clockwise)");
                ui.selectable_value(&mut o.arc_by, ArcBy::Tangent, "Tangent").on_hover_text("Carries on smoothly from the end of a line or arc");
            }
            Tool::Slot => {
                len_edit(ui, "Width", &mut o.slot_width, u);
                o.slot_width = o.slot_width.max(0.01);
            }
            Tool::Polygon => {
                ui.label("Sides");
                ui.add(egui::DragValue::new(&mut o.sides).range(3..=64));
            }
            _ => return false,
        }
        if was != (self.tool_opts.rect_by, self.tool_opts.circle_by, self.tool_opts.arc_by) {
            // Start over: the clicks so far meant something else.
            self.ix.pts.clear();
            self.ix.inline = Default::default();
            self.end_chain();
        }
        true
    }

    /// The current tool's name and what to do next.
    pub fn sketch_hint(&self) -> (String, String) {
        let picked = self.node.sel.len();
        let t = |a: &str, b: &str| (a.to_string(), b.to_string());
        match self.node.mode {
            Some(SkMode::Constrain(k)) => {
                let (_, name, how) = constraint_name(k);
                if picked > 0 { (name.to_string(), format!("{picked} picked, {how}")) } else { (name.to_string(), format!("{}{}", how[..1].to_uppercase(), &how[1..])) }
            }
            Some(SkMode::Dimension) => match picked {
                0 => t("Dimension", "Click a line, a circle or arc, or the first of two things. Click a size to change it"),
                1 if self.node.sel.iter().any(|r| matches!(r, NodeRef::Pt(_))) => t("Dimension", "Now click the second point or line"),
                _ => t("Dimension", "Type the size and press Enter. Click a second thing to measure to it, or an empty spot to put the size there"),
            },
            Some(SkMode::Fillet) => t("Fillet", "Click a corner to round it"),
            Some(SkMode::Extend) => t("Extend", "Click near the end of a line or arc to run it on to the next one"),
            Some(SkMode::Break) => t("Break", "Click where to split the line"),
            Some(SkMode::Offset) if picked == 0 => t("Offset", "Click the outline to copy"),
            Some(SkMode::Offset) => t("Offset", "Move inside or outside and click"),
            Some(SkMode::Mirror) if self.node.mirror.is_some() => t("Mirror", "Click the line to mirror across"),
            Some(SkMode::Mirror) => t("Mirror", "Click what to mirror, or drag a box round it, then press Enter"),
            Some(SkMode::Chamfer) => t("Chamfer", "Click a corner to cut it off"),
            Some(SkMode::Project) => t("Project", "Click the outline of another shape to bring it in as reference lines"),
            Some(SkMode::TanCircle(n)) => (format!("{n}-Tangent Circle"), format!("Click {n} lines, arcs or circles for it to touch ({picked} picked)")),
            Some(SkMode::Form) => match &self.node.form {
                Some(f) if f.at_centre => match f.kind {
                    crate::sketch_screen::FormKind::Scale => t("Scale", "Click the point to scale from: it stays where it is"),
                    crate::sketch_screen::FormKind::Move => t("Move", "Click the point to turn about"),
                    _ => t("Pattern", "Click the point to go round"),
                },
                Some(f) if f.edit.is_some() => t("Pattern", "Change the numbers, then OK"),
                _ => t("Pick", "Click what to use, or drag a box round it, then set the numbers and press OK"),
            },
            None if self.tool == Tool::Select => match picked {
                0 => t("Select", "Click or box-select · drag to move · double-click a size to change it · right-click for more"),
                n => (format!("{n} picked"), "Shift+click adds · pick a constraint, or D for a dimension · Del removes".into()),
            },
            None => (self.tool.label().to_string(), self.tool_hint()),
        }
    }

    // ----------------------------------------------------------------------------------- menu

    pub fn sketch_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(190.0);
        let (pts, cvs) = self.picked_geometry();
        let cons: Vec<usize> = self.node.sel.iter().filter_map(|r| if let NodeRef::Con(k) = r { Some(*k) } else { None }).collect();
        let n = self.node.sel.len();
        let Some(s) = self.open_sketch() else { return };
        // Constraints these picks can take.
        let fits: Vec<(&'static str, Icon, &'static str)> = if pts.is_empty() && cvs.is_empty() { vec![] } else { CONSTRAINTS.iter().filter(|c| c.0 != "fix" && c.0 != "hv" && plan(s, c.0, &pts, &cvs).is_some()).map(|c| (c.0, c.1, c.2)).collect() };
        let sized = s.dimension_for(&pts, &cvs, self.node.menu_at).is_ok();
        let corner = matches!(pts[..], [p] if s.curves.iter().filter(|c| c.points().contains(&p)).count() == 2);
        let fixed = !pts.is_empty() && pts.iter().all(|&p| s.points[p].fixed);
        let dashed = !cvs.is_empty() && cvs.iter().all(|c| s.construction.contains(c));
        let has_size = matches!(cons[..], [k] if s.constraints.get(k).is_some_and(|k| k.value().is_some() && con_icon(k).is_none()));
        let at = self.node.menu_at;
        let mut close = false;
        let mut item = |ui: &mut egui::Ui, label: &str| {
            let c = ui.button(label).clicked();
            close |= c;
            c
        };
        if n == 0 {
            for (t, l) in [(Tool::Line, "Line    L"), (Tool::Circle, "Circle    C"), (Tool::Rect, "Rectangle    R"), (Tool::Arc, "Arc    A")] {
                if item(ui, l) {
                    self.set_tool(t);
                }
            }
            ui.separator();
            if item(ui, "Dimension    D") {
                self.dimension_mode();
            }
            if item(ui, "Trim    T") {
                self.set_tool(Tool::Trim);
            }
            if item(ui, "Select everything    Ctrl+A") {
                self.select_all_curves();
            }
            ui.separator();
            if item(ui, "Finish Sketch") {
                self.exit_sketch();
            }
            if item(ui, "Cancel Sketch") {
                self.cancel_sketch();
            }
        } else {
            if has_size && item(ui, "Change size…") {
                self.open_dim_editor(cons[0]);
            }
            if sized && item(ui, "Dimension    D") {
                self.dimension_mode();
            }
            if !fits.is_empty() {
                ui.separator();
                for (key, _, name) in fits {
                    if item(ui, name) {
                        self.apply_constraint(key);
                    }
                }
            }
            if !pts.is_empty() || !cvs.is_empty() {
                ui.separator();
            }
            if corner && item(ui, "Fillet this corner") {
                self.set_mode(SkMode::Fillet);
            }
            if corner && item(ui, "Chamfer…") {
                self.set_mode(SkMode::Chamfer);
            }
            if !pts.is_empty() && item(ui, if fixed { "Free this point" } else { "Fix in place" }) {
                self.apply_constraint("fix");
            }
            if let [c] = cvs[..] {
                if item(ui, "Break here") {
                    self.sketch_change(|s| s.break_curve(c, at).map(|_| "Broken in two".into()));
                    self.node.sel.clear();
                }
                if item(ui, "Pick the whole outline") {
                    self.node.sel = self.open_sketch().map(|s| s.chain(c).into_iter().map(NodeRef::Cv).collect()).unwrap_or_default();
                }
            }
            if !cvs.is_empty() {
                if item(ui, "Offset…    O") {
                    self.set_mode(SkMode::Offset);
                }
                if item(ui, "Mirror…") {
                    self.set_mode(SkMode::Mirror);
                }
                if item(ui, "Circular Pattern…") {
                    self.open_form(FormKind::Circular);
                }
                if item(ui, "Rectangular Pattern…") {
                    self.open_form(FormKind::Rows);
                }
                if item(ui, "Move/Copy…    M") {
                    self.open_form(FormKind::Move);
                }
                if item(ui, if dashed { "Normal line    X" } else { "Construction line    X" }) {
                    self.toggle_construction();
                }
            }
            ui.separator();
            if item(ui, "Delete    Del") {
                self.node_delete();
            }
        }
        if close {
            ui.close();
        }
    }

    // ----------------------------------------------------------------------------------- panel

    /// The side panel on the Sketch tab with nothing open.
    pub fn sketch_home(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new(self.say("Draw the shape roughly, then pin it down: click Dimension and type the sizes, and add constraints (level, tangent, equal…). Blue lines can still move; white ones are pinned.")).color(theme::TEXT_DIM));
        ui.add_space(6.0);
        let w = ui.available_width();
        if ui.add_sized([w, 30.0], egui::Button::new(RichText::new("New sketch").strong())).clicked() {
            self.new_sketch();
        }
        if ui.add_enabled_ui(!self.sel.is_empty(), |ui| ui.add_sized([w, 28.0], egui::Button::new("Turn the selected shapes into a sketch"))).inner.on_disabled_hover_text("Select a shape first").clicked() {
            self.convert_selection_to_sketch();
        }
        let u = self.doc.units;
        let list: Vec<(Id, String)> = self.doc.entities.iter().filter(|e| matches!(e.prim, Some(Prim::Sketch(_)))).map(|e| (e.id, format!("{} · {} × {} {}", self.sketch_name(e.id), u.fmt(e.bbox().w().max(0.0)), u.fmt(e.bbox().h().max(0.0)), u.suffix()))).collect();
        if !list.is_empty() {
            ui.add_space(8.0);
            theme::section_label(ui, "Sketches in this drawing");
            for (id, name) in list {
                if ui.selectable_label(self.sel.contains(&id), name).on_hover_text("Open it").clicked() {
                    self.enter_sketch(id);
                }
            }
        }
    }

    /// Side panel on the Sketch tab.
    pub fn node_panel(&mut self, ui: &mut egui::Ui) {
        self.prune_nodes();
        if self.open_sketch().is_none() {
            self.sketch_home(ui);
            return;
        }
        let u = self.doc.units;
        let (def, col, why) = self.definition();
        theme::section_label(ui, "Sketch");
        if def.is_empty() {
            ui.label(RichText::new(self.say("Nothing drawn yet. Pick Line, Circle or Rect above and click on the sheet.")).color(theme::TEXT_DIM));
        } else {
            ui.label(RichText::new(def).strong().color(col)).on_hover_text(why);
            ui.label(RichText::new(why).small().color(theme::TEXT_DIM));
        }
        self.selection_info(ui, u);
        let Some((cons, shown, infos)) = self.open_sketch().map(|s| (s.constraints.clone(), s.constraints.iter().map(|k| (shown_value(s, k), dim_text(s, None, k, u, true))).collect::<Vec<_>>(), (0..s.constraints.len()).map(|i| s.info(i)).collect::<Vec<_>>())) else { return };
        let clash = self.sketch_state().conflicting;
        let mut remove = None;
        let mut set: Option<(usize, f64)> = None;
        let mut hover = None;
        let mut pick = None;
        let dims: Vec<usize> = (0..cons.len()).filter(|&i| con_icon(&cons[i]).is_none()).collect();
        let rest: Vec<usize> = (0..cons.len()).filter(|&i| con_icon(&cons[i]).is_some()).collect();
        if !dims.is_empty() {
            ui.add_space(8.0);
            theme::section_label(ui, "Dimensions");
            for i in dims {
                let k = &cons[i];
                let r = ui.horizontal(|ui| {
                    let name = match k {
                        Constraint::PointLineDistance(..) | Constraint::LineDistance(..) => "Distance",
                        Constraint::HDistance(..) => "Across",
                        Constraint::VDistance(..) => "Up",
                        Constraint::Radius(..) if shown[i].1.starts_with('Ø') => "Diameter",
                        k => k.label(),
                    };
                    ui.label(RichText::new(format!("{}  {name}", infos[i].name)).color(if clash.contains(&i) { theme::ERR } else { theme::TEXT }));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").on_hover_text("Delete this dimension").clicked() {
                            remove = Some(i);
                        }
                        let mut v = shown[i].0;
                        if infos[i].driven || !infos[i].expr.is_empty() {
                            // For reference, or following a formula: changed elsewhere.
                            ui.label(RichText::new(if infos[i].driven { format!("({})", shown[i].1) } else { shown[i].1.clone() }).color(theme::TEXT_DIM)).on_hover_text(if infos[i].driven { "Follows from the other sizes".to_string() } else { format!("= {}", infos[i].expr) });
                            return;
                        }
                        if k.is_angle() {
                            if ui.add(egui::DragValue::new(&mut v).speed(0.5).range(0.1..=360.0).suffix("°")).changed() {
                                set = Some((i, v));
                            }
                        } else if len_edit(ui, "", &mut v, u).changed() && v > 0.0 {
                            set = Some((i, v));
                        }
                        if shown[i].1.starts_with('Ø') {
                            ui.label("Ø");
                        }
                    });
                });
                if r.response.contains_pointer() {
                    hover = Some(NodeRef::Con(i));
                }
            }
        }
        if !rest.is_empty() {
            ui.add_space(8.0);
            egui::CollapsingHeader::new(RichText::new(format!("Constraints ({})", rest.len())).strong()).default_open(rest.len() <= 12).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for i in rest {
                        let r = ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(vec2(19.0, 19.0), egui::Sense::hover());
                            if let Some(icon) = con_icon(&cons[i]) {
                                icons::paint(ui.painter(), ir, icon, if clash.contains(&i) { theme::ERR } else { theme::SK_GLYPH });
                            }
                            let name = match cons[i] {
                                Constraint::HDistance(..) => "In line, one above the other",
                                Constraint::VDistance(..) => "In line, side by side",
                                k => k.label(),
                            };
                            if ui.selectable_label(self.node.sel.contains(&NodeRef::Con(i)), name).clicked() {
                                pick = Some(i);
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("×").on_hover_text("Delete this constraint").clicked() {
                                    remove = Some(i);
                                }
                            });
                        });
                        if r.response.contains_pointer() {
                            hover = Some(NodeRef::Con(i));
                        }
                    }
                });
            });
        }
        ui.add_space(8.0);
        ui.checkbox(&mut self.sk.constraints, "Show constraint symbols");
        if let Some(h) = hover {
            self.node.hover = Some(h);
        }
        if let Some(i) = pick {
            self.node.sel = vec![NodeRef::Con(i)];
        }
        if let Some((i, v)) = set {
            self.set_dimension(i, v, Some(format!("dim{i}")));
        }
        if let Some(i) = remove {
            self.node.sel = vec![NodeRef::Con(i)];
            self.node_delete();
        }
        ui.add_space(8.0);
        let w = ui.available_width();
        if ui.add_sized([w, 28.0], egui::Button::new(RichText::new("✔ Finish Sketch").strong())).clicked() {
            self.exit_sketch();
        }
    }

    /// What's picked, with its numbers.
    fn selection_info(&mut self, ui: &mut egui::Ui, u: Units) {
        let [r] = self.node.sel[..] else { return };
        let Some(s) = self.open_sketch() else { return };
        ui.add_space(8.0);
        match r {
            NodeRef::Pt(i) => {
                let was = s.points[i].p;
                let fixed = s.points[i].fixed;
                let mut q = was;
                theme::section_label(ui, "Point");
                ui.horizontal(|ui| {
                    len_edit(ui, "X", &mut q.x, u);
                    len_edit(ui, "Y", &mut q.y, u);
                });
                let mut lock = fixed;
                if ui.checkbox(&mut lock, "Fixed in place").changed() {
                    self.checkpoint();
                    self.with_sketch(None, |s| s.points[i].fixed = lock);
                }
                if q != was && !fixed {
                    self.checkpoint_coalesce("sketch_pt", self.doc.clone());
                    self.with_sketch(Some((i, q)), |_| {});
                    self.with_sketch(None, |_| {});
                }
            }
            NodeRef::Cv(c) => {
                let len = curve_seg(s, &s.curves[c]).map_or(0.0, |g| g.length());
                let round = s.radius_of(c).unwrap_or(0.0);
                let (name, text) = match s.curves[c] {
                    Curve::Line { .. } => ("Line", format!("{} {} long", u.fmt(len), u.suffix())),
                    Curve::Arc { .. } => ("Arc", format!("Radius {} · {} {} long", u.fmt(round), u.fmt(len), u.suffix())),
                    Curve::Circle { .. } => ("Circle", format!("Ø {} {}", u.fmt(round * 2.0), u.suffix())),
                    Curve::Ellipse { c, m, r } => ("Ellipse", format!("{} × {} {}", u.fmt(s.points[c].p.dist(s.points[m].p) * 2.0), u.fmt(r * 2.0), u.suffix())),
                    Curve::Spline { ref pts, .. } => ("Spline", format!("{} points", pts.len())),
                };
                theme::section_label(ui, name);
                ui.label(text);
                let mut dashed = s.construction.contains(&c);
                if ui.checkbox(&mut dashed, "Construction (never cut)").changed() {
                    self.toggle_construction();
                }
            }
            NodeRef::Con(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corner() -> Sketch {
        let mut s = Sketch::default();
        s.add_line(v2(0.0, 0.0), v2(40.0, 0.0), 1e-6);
        s.add_line(v2(0.0, 0.0), v2(0.0, 30.0), 1e-6);
        s.add_circle(v2(60.0, 60.0), 10.0, 1e-6);
        s
    }

    #[test]
    fn dimension_lines_sit_where_the_label_is() {
        let s = corner();
        // Label 12 below the bottom line: the dimension line runs level at that height.
        let k = Constraint::Length(0, 40.0);
        let d = dim_draw(&s, &k, v2(0.0, -12.0), 0.1).unwrap();
        assert!(d.lines.iter().any(|(a, b)| a.near(v2(0.0, -12.0), 1e-9) && b.near(v2(40.0, -12.0), 1e-9)), "{:?}", d.lines);
        assert_eq!(d.arrows.len(), 2);
        // The angle opens between the two lines.
        let (o, x, y) = angle_rays(&s, 0, 1, 90.0).unwrap();
        assert!(o.near(V2::ZERO, 1e-9) && x.near(v2(1.0, 0.0), 1e-9) && y.near(v2(0.0, 1.0), 1e-9));
        // A label by itself keeps clear of the shape: below the bottom line.
        assert!(auto_label(&s, &k, 0.1).y < 0.0);
        // Diameter: both arrow tips on the circle.
        let d = dim_draw(&s, &Constraint::Diameter(2, 20.0), v2(4.0, 0.0), 0.1).unwrap();
        assert_eq!(d.arrows.len(), 2);
        assert!(d.arrows.iter().all(|a| (a.0.dist(v2(60.0, 60.0)) - 10.0).abs() < 1e-9));
    }

    #[test]
    fn picks_fit_the_right_constraints() {
        let s = corner();
        assert!(matches!(plan(&s, "horizontal", &[], &[0]), Some(Plan::Add(k)) if k == [Constraint::Horizontal(0)]));
        assert!(matches!(plan(&s, "tangent", &[], &[0, 2]), Some(Plan::Add(_))));
        assert!(plan(&s, "tangent", &[], &[0, 1]).is_none());
        assert!(plan(&s, "equal", &[], &[0, 2]).is_none());
        assert!(matches!(plan(&s, "coincident", &[1, 2], &[]), Some(Plan::Merge(1, 2))));
        assert!(matches!(plan(&s, "fix", &[], &[0]), Some(Plan::Fix(p)) if p == [0, 1]));
    }
}
