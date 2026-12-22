//! The Sketch tab on screen: the ribbon and its options strip, tools that work on what's drawn
//! (constraints, dimension, fillet, extend, break, offset, mirror), dimensions and constraint
//! symbols on the drawing, the right-click menu and the side panel.

use crate::app::{App, len_edit};
use crate::canvas::{ArcBy, CircleBy, RectBy, Tool};
use crate::icons::{self, Icon};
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

const PINK: Color32 = Color32::from_rgb(236, 112, 190);
/// A line that can still move.
const FREE: Color32 = Color32::from_rgb(104, 164, 232);
const PINNED: Color32 = Color32::from_rgb(236, 239, 244);

/// Constraint tools: key, icon, name, what to click.
pub const CONSTRAINTS: [(&str, Icon, &str, &str); 12] = [
    ("horizontal", Icon::ConHorizontal, "Horizontal", "click a line to make it level, or two points to line them up side by side (H)"),
    ("vertical", Icon::ConVertical, "Vertical", "click a line to make it plumb, or two points to line them up one above the other (V)"),
    ("coincident", Icon::ConCoincident, "Coincident", "click two points to join them, or a point and a line to keep the point on it"),
    ("tangent", Icon::ConTangent, "Tangent", "click a line and an arc or circle (or two arcs) so they flow into each other (T)"),
    ("equal", Icon::ConEqual, "Equal", "click two lines, or two arcs or circles, to make them the same size (E)"),
    ("fix", Icon::ConFix, "Fix", "click a point or line to lock it where it is; click it again to free it"),
    ("parallel", Icon::ConParallel, "Parallel", "click two lines"),
    ("perpendicular", Icon::ConPerp, "Perpendicular", "click two lines to make them square to each other"),
    ("midpoint", Icon::ConMidpoint, "Midpoint", "click a point and a line to keep the point in the line's middle"),
    ("symmetric", Icon::ConSymmetric, "Symmetric", "click two points, lines or circles, then the line between them"),
    ("concentric", Icon::ConConcentric, "Concentric", "click two arcs or circles to give them the same centre"),
    ("collinear", Icon::ConCollinear, "In line", "click two lines to put them on one straight line"),
];

fn constraint_name(key: &str) -> (Icon, &'static str, &'static str) {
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
    let line = |c: usize| matches!(s.curves[c], Curve::Line { .. });
    let all_lines = !cvs.is_empty() && cvs.iter().all(|&c| line(c));
    let all_round = !cvs.is_empty() && cvs.iter().all(|&c| !line(c));
    let one = |k: K| Some(Plan::Add(vec![k]));
    let pairs = |f: &dyn Fn(usize, usize) -> K| Some(Plan::Add(cvs[1..].iter().map(|&c| f(cvs[0], c)).collect()));
    match (what, pts, cvs) {
        ("horizontal", [], _) if all_lines => Some(Plan::Add(cvs.iter().map(|&c| K::Horizontal(c)).collect())),
        ("vertical", [], _) if all_lines => Some(Plan::Add(cvs.iter().map(|&c| K::Vertical(c)).collect())),
        ("horizontal", &[a, b], []) => one(K::VDistance(a, b, 0.0)),
        ("vertical", &[a, b], []) => one(K::HDistance(a, b, 0.0)),
        ("coincident", &[a, b], []) => Some(Plan::Merge(a, b)),
        ("coincident", &[p], &[c]) if !s.curves[c].points().contains(&p) => one(K::PointOnCurve(p, c)),
        ("midpoint", &[p], &[c]) if line(c) && !s.curves[c].points().contains(&p) => one(K::Midpoint(p, c)),
        ("concentric", &[p], &[c]) if !line(c) => s.centre_of(c).filter(|&q| q != p).map(|q| Plan::Merge(q, p)),
        ("tangent", [], &[a, b]) if !(line(a) && line(b)) => one(K::Tangent(a, b)),
        ("equal", [], _) if cvs.len() >= 2 && (all_lines || all_round) => pairs(&K::Equal),
        ("parallel", [], _) if cvs.len() >= 2 && all_lines => pairs(&K::Parallel),
        ("collinear", [], _) if cvs.len() >= 2 && all_lines => pairs(&K::Collinear),
        ("concentric", [], _) if cvs.len() >= 2 && all_round => pairs(&K::Concentric),
        ("perpendicular", [], &[a, b]) if all_lines => one(K::Perpendicular(a, b)),
        ("symmetric", &[a, b], &[l]) if line(l) => one(K::Symmetric(a, b, l)),
        ("symmetric", [], &[a, b, l]) if line(l) => match (s.curves[a], s.curves[b]) {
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

fn dim_text(s: &Sketch, k: &Constraint, u: Units) -> String {
    let v = shown_value(s, k);
    match k {
        Constraint::Angle(..) => format!("{}°", trim_zeros(&format!("{v:.2}"))),
        Constraint::Diameter(..) => format!("Ø{}", trim_zeros(&u.fmt(v))),
        Constraint::Radius(..) if as_diameter(s, k) => format!("Ø{}", trim_zeros(&u.fmt(v))),
        Constraint::Radius(..) => format!("R{}", trim_zeros(&u.fmt(v))),
        _ => trim_zeros(&u.fmt(v)).to_string(),
    }
}

fn trim_zeros(t: &str) -> &str {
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
            across * (side * (reach + 26.0 * px))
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
        let Some(s) = self.open_sketch() else { return vec![] };
        let px = self.px();
        s.constraints
            .iter()
            .enumerate()
            .filter(|(_, k)| k.value().is_some() && con_icon(k).is_none())
            .filter_map(|(i, k)| {
                let off = s.labels.get(i).copied().flatten().unwrap_or_else(|| auto_label(s, k, px));
                Some((i, dim_draw(s, k, off, px)?, dim_text(s, k, self.doc.units)))
            })
            .collect()
    }

    pub fn dim_label_at(&self, screen: Pos2) -> Option<usize> {
        self.dims().iter().rev().find(|(_, d, t)| label_rect(t, self.view.w2s(d.label)).contains(screen)).map(|x| x.0)
    }

    /// The constraint symbols beside the lines they hold: (constraint, picture, centre).
    fn glyphs(&self) -> Vec<(usize, Icon, Pos2)> {
        let Some(s) = self.open_sketch().filter(|_| !self.node.hide_constraints) else { return vec![] };
        let v = &self.view;
        let near = |c: usize| self.node.sel.contains(&NodeRef::Cv(c)) || self.node.hover == Some(NodeRef::Cv(c));
        let mut used: std::collections::HashMap<usize, f32> = Default::default();
        let mut axes: std::collections::HashSet<usize> = Default::default();
        let mut out: Vec<(usize, Icon, Pos2)> = vec![];
        // Where there's no room, only what's picked or pointed at shows its symbols.
        let mut place = |i: usize, icon: Icon, at: Pos2, always: bool| {
            if v.rect.contains(at) && (always || out.iter().all(|g| g.2.distance(at) > 15.0)) {
                out.push((i, icon, at));
            }
        };
        for (i, k) in s.constraints.iter().enumerate() {
            let Some(icon) = con_icon(k) else { continue };
            let this = self.node.sel.contains(&NodeRef::Con(i)) || self.node.hover == Some(NodeRef::Con(i));
            let by_point = |p: usize| v.w2s(s.points[p].p) + vec2(13.0, 13.0);
            match *k {
                // Held on a construction line: the corners of a polygon on its circle.
                Constraint::PointOnCurve(_, c) if s.construction.contains(&c) && !this && !near(c) => {}
                Constraint::PointOnCurve(p, _) | Constraint::Midpoint(p, _) => place(i, icon, by_point(p), this),
                Constraint::HDistance(a, b, _) | Constraint::VDistance(a, b, _) | Constraint::Coincident(a, b) => place(i, icon, v.w2s(mid(s.points[a].p, s.points[b].p)), this),
                Constraint::Symmetric(_, _, l) if !axes.insert(l) => {}
                _ => {
                    for c in k.curves() {
                        let Some(cv) = s.curves.get(c) else { continue };
                        let (m, n) = curve_mid(s, cv);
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
        match m {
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

    pub fn toggle_construction(&mut self) {
        let (_, cvs) = self.picked_geometry();
        if cvs.is_empty() {
            self.node.draw_construction = !self.node.draw_construction;
            self.status(if self.node.draw_construction { "New lines are drawn as construction: dashed, for reference, never cut".into() } else { "New lines are cut lines again".into() });
            return;
        }
        self.checkpoint();
        self.with_sketch(None, move |s| {
            // A mix becomes all construction.
            let on = !cvs.iter().all(|c| s.construction.contains(c));
            s.construction.retain(|c| !cvs.contains(c));
            if on {
                s.construction.extend(cvs);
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
        self.with_sketch(None, |s| match p {
            Plan::Add(ks) => s.constraints.extend(ks),
            Plan::Merge(a, b) => res = s.merge_points(a, b).map(|_| ()),
            Plan::Fix(ps) => {
                let free = ps.iter().all(|&p| s.points[p].fixed);
                for p in ps {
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
            SkMode::Dimension => self.dimension_click(hit, w),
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
                Some(NodeRef::Cv(c)) => self.sketch_change(|s| s.break_curve(c, w).map(|_| "Broken in two".into())),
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
    fn sketch_change(&mut self, f: impl FnOnce(&mut Sketch) -> Result<String, String>) {
        self.checkpoint();
        let mut res = Err(String::new());
        self.with_sketch(None, |s| res = f(s));
        if res.is_ok() && self.node.report.is_some_and(|r| !r.converged) {
            res = Err("That doesn't fit with the constraints on it".into());
        }
        match res {
            Ok(m) => self.status(m),
            Err(e) => {
                self.rollback();
                self.status(e);
            }
        }
        self.node.hover = None;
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

    fn dimension_click(&mut self, hit: Option<NodeRef>, w: V2) {
        let n = self.node.sel.len();
        if n < 2
            && let Some(h) = hit
            && !self.node.sel.contains(&h)
        {
            self.node.sel.push(h);
            let (pts, cvs) = self.picked_geometry();
            if n == 1
                && let Some(Err(e)) = self.open_sketch().map(|s| s.dimension_for(&pts, &cvs, w))
            {
                self.status(e);
                self.node.sel = vec![h];
            }
            return;
        }
        let (pts, cvs) = self.picked_geometry();
        if n == 0 {
            self.status("Dimension: click a line, a circle or arc, or two things to measure between".into());
            return;
        }
        match self.open_sketch().map(|s| s.dimension_for(&pts, &cvs, w)) {
            Some(Ok(k)) => self.place_dimension(k, Some(w)),
            Some(Err(_)) if n == 1 => self.status("Dimension: now click the second point or line".into()),
            Some(Err(e)) => self.status(e),
            None => {}
        }
    }

    /// Add a dimension with its text at `at`, and open it for typing.
    fn place_dimension(&mut self, k: Constraint, at: Option<V2>) {
        let before = self.sketch_state();
        self.checkpoint();
        self.with_sketch(None, |s| s.constraints.push(k));
        let clash = self.node.report.is_some_and(|r| !r.converged);
        if clash || self.sketch_state().redundant.len() > before.redundant.len() {
            self.rollback();
            self.status("That size already follows from the other dimensions and constraints".into());
            self.node.sel.clear();
            return;
        }
        self.node.sel.clear();
        let Some(id) = self.sketch_edit else { return };
        let Some(Prim::Sketch(s)) = self.doc.entity_mut(id).and_then(|e| e.prim.as_mut()) else { return };
        let ki = s.constraints.len() - 1;
        if let Some(w) = at {
            s.labels.resize(ki + 1, None);
            s.labels[ki] = Some(w - dim_anchor(s, &k));
        }
        self.open_dim_editor(ki);
    }

    pub fn open_dim_editor(&mut self, ki: usize) {
        let Some(s) = self.open_sketch() else { return };
        let Some(k) = s.constraints.get(ki).copied().filter(|k| k.value().is_some()) else { return };
        let v = shown_value(s, &k);
        let text = if k.is_angle() { trim_zeros(&format!("{v:.2}")).to_string() } else { trim_zeros(&self.doc.units.fmt(v)).to_string() };
        let pos = self.dims().into_iter().find(|d| d.0 == ki).map_or(self.view.rect.center(), |d| self.view.w2s(d.1.label));
        self.node.edit_dim = Some((ki, text, pos, true));
        self.status("Type the size and press Enter. Fractions (3/8) and units (10mm) work.".into());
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
            if !s.points.iter().any(|p| p.fixed)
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

    /// The box for typing a dimension, on the drawing.
    pub fn dim_editor(&mut self, ui: &mut egui::Ui) {
        let Some((ki, mut text, pos, first)) = self.node.edit_dim.take() else { return };
        let mut done: Option<bool> = None; // Some(true) = apply, Some(false) = cancel
        egui::Area::new(egui::Id::NULL.with("dim_editor")).fixed_pos(pos - vec2(48.0, 13.0)).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(theme::PANEL_HI).stroke(Stroke::new(1.5, theme::ACCENT)).corner_radius(4).inner_margin(3).show(ui, |ui| {
                let mut out = egui::TextEdit::singleline(&mut text).desired_width(88.0).font(egui::TextStyle::Monospace).show(ui);
                if first {
                    // Everything picked, so typing replaces it.
                    out.response.request_focus();
                    let end = egui::text::CCursor::new(text.chars().count());
                    out.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
                    out.state.store(ui.ctx(), out.response.id);
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    done = Some(false);
                } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) || (out.response.lost_focus() && !first) {
                    done = Some(true);
                }
            });
        });
        match done {
            None => self.node.edit_dim = Some((ki, text, pos, false)),
            Some(false) => {}
            Some(true) => {
                let angle = self.open_sketch().and_then(|s| s.constraints.get(ki)).is_some_and(|k| k.is_angle());
                let t = text.trim().trim_start_matches(['Ø', 'R', 'r']);
                let val = if angle { t.trim_end_matches('°').trim().parse::<f64>().ok() } else { sheetforge_core::sketch::parse_length(t, self.doc.units.scale()) };
                match val.filter(|v| v.is_finite() && *v > 0.0) {
                    Some(v) => {
                        if !self.set_dimension(ki, v, None) {
                            // Still open, to try another.
                            self.node.edit_dim = Some((ki, text, pos, true));
                        } else {
                            self.status("Size set ✔".into());
                        }
                    }
                    None => self.status(format!("Couldn't read \"{text}\". Try 2.5, 3/4, 1 1/2 or 25mm.")),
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
        for (verts, idx) in crate::makers_ui::metal_meshes(&e.contours).iter() {
            let mut mesh = egui::Mesh::default();
            for q in verts {
                mesh.colored_vertex(v.w2s(*q), theme::ACCENT.gamma_multiply(0.10));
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
            let pts = line(c);
            let col = if clash(i) { theme::ERR } else if pinned(i) { PINNED } else { FREE };
            let (w, col) = if sel(r) {
                (3.0, PINK)
            } else if hov(r) || held.contains(&i) {
                (2.8, theme::WARN)
            } else {
                (1.8, col)
            };
            if s.construction.contains(&i) {
                p.add(Shape::dashed_line(&pts, Stroke::new(if w > 2.0 { 2.2 } else { 1.2 }, if w > 2.0 { col } else { col.gamma_multiply(0.75) }), 7.0, 4.0));
            } else {
                p.add(Shape::line(pts, Stroke::new(w, col)));
            }
        }
        // Dimensions.
        for (ki, d, text) in self.dims() {
            let on = sel(NodeRef::Con(ki));
            let col = if state.is_some_and(|t| t.conflicting.contains(&ki)) {
                theme::ERR
            } else if on {
                PINK
            } else if hov(NodeRef::Con(ki)) {
                theme::WARN
            } else {
                theme::ACCENT
            };
            self.paint_dim(p, &d, if self.node.edit_dim.as_ref().is_some_and(|e| e.0 == ki) { "" } else { &text }, col);
        }
        // Constraint symbols.
        for (ki, icon, at) in self.glyphs() {
            let r = Rect::from_center_size(at, vec2(18.0, 18.0));
            let (on, h) = (sel(NodeRef::Con(ki)), hov(NodeRef::Con(ki)));
            p.rect_filled(r, 3.0, if on { PINK.gamma_multiply(0.5) } else { theme::PANEL.gamma_multiply(0.85) });
            icons::paint(p, r.shrink(1.5), icon, if on || h { Color32::WHITE } else { theme::OK });
        }
        // Points.
        for (i, pt) in s.points.iter().enumerate() {
            let r = NodeRef::Pt(i);
            let q = v.w2s(pt.p);
            let col = if sel(r) {
                PINK
            } else if hov(r) {
                theme::WARN
            } else if pt.fixed {
                theme::ORANGE
            } else if state.is_some_and(|t| t.point_fixed.get(i).copied().unwrap_or(false)) {
                PINNED
            } else {
                FREE
            };
            let big = sel(r) || hov(r);
            p.circle_filled(q, if big { 4.5 } else { 3.2 }, if big || pt.fixed { col } else { theme::CANVAS });
            p.circle_stroke(q, if big { 4.5 } else { 3.2 }, Stroke::new(1.4, col));
        }
        self.draw_mode_preview(p, s);
    }

    fn paint_dim(&self, p: &egui::Painter, d: &DimDraw, text: &str, col: Color32) {
        let v = &self.view;
        let st = Stroke::new(1.0, col.gamma_multiply(0.8));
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
        let galley = p.layout_no_wrap(text.to_string(), egui::FontId::proportional(13.0), col);
        let r = Rect::from_center_size(v.w2s(d.label), galley.size() + vec2(8.0, 2.0));
        p.rect_filled(r, 3.0, theme::CANVAS);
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
        let show = Stroke::new(2.0, theme::WARN);
        let (pts, cvs) = self.picked_geometry();
        match mode {
            SkMode::Dimension => {
                if let Ok(k) = s.dimension_for(&pts, &cvs, w)
                    && let Some(d) = dim_draw(s, &k, w - dim_anchor(s, &k), self.px())
                {
                    self.paint_dim(p, &d, &dim_text(s, &k, self.doc.units), theme::WARN);
                }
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
                p.circle_stroke(v.w2s(o), 7.0, Stroke::new(1.5, if fits { theme::WARN } else { theme::ERR }));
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
                    p.text(at + vec2(14.0, -8.0), egui::Align2::LEFT_BOTTOM, self.doc.units.fmt(d.abs()), egui::FontId::proportional(13.0), theme::WARN);
                }
            }
            SkMode::Constrain(_) | SkMode::Mirror => {
                let icon = match mode {
                    SkMode::Constrain(k) => constraint_name(k).0,
                    _ => Icon::Mirror,
                };
                icons::paint(p, Rect::from_center_size(at + vec2(18.0, 18.0), vec2(17.0, 17.0)), icon, theme::WARN);
                for &c in self.node.mirror.iter().flatten() {
                    if let Some(c) = s.curves.get(c) {
                        p.add(Shape::line(flat(s, c, 0.6 * self.px()).into_iter().map(|q| v.w2s(q)).collect(), Stroke::new(3.0, PINK)));
                    }
                }
            }
        }
    }

    // ----------------------------------------------------------------------------------- ribbon

    pub fn sketch_ribbon(&mut self, ui: &mut egui::Ui) {
        let sep = |ui: &mut egui::Ui| {
            ui.add_space(3.0);
            ui.separator();
            ui.add_space(3.0);
        };
        let open = self.sketch_edit.is_some();
        let narrow = self.narrow(ui.ctx());
        if open {
            if narrow {
                self.finish_button(ui);
                sep(ui);
            }
        } else {
            if icons::big_button(ui, Icon::Pencil, "New sketch", false, "Start an empty sketch").clicked() {
                self.new_sketch();
            }
            if ui.add_enabled_ui(!self.sel.is_empty(), |ui| icons::big_button(ui, Icon::Dimension, "From shapes", false, "Turn the selected shapes into a sketch you can dimension")).inner.on_disabled_hover_text("Select a shape first").clicked() {
                self.convert_selection_to_sketch();
            }
            sep(ui);
        }
        let mode = self.node.mode;
        for (t, i, l, tip) in [
            (Tool::Select, Icon::Select, "Select", "Pick, drag and box-select (Esc)"),
            (Tool::Line, Icon::Line, "Line", "Lines, one after another. Rest on the last end, or press A, for a tangent arc (L)"),
            (Tool::Arc, Icon::Arc, "Arc", "Through three points, round a centre, or tangent to a line's end (A)"),
            (Tool::Circle, Icon::Circle, "Circle", "From its centre, across it, or through three points (C)"),
            (Tool::Rect, Icon::Rect, "Rect", "Corner to corner, from the centre, or at an angle (R)"),
            (Tool::Slot, Icon::Slot, "Slot", "Slot between two centres (K)"),
            (Tool::Polygon, Icon::Polygon, "Polygon", "Hexagon, triangle… all sides equal (G)"),
            (Tool::Spline, Icon::Spline, "Spline", "A smooth curve through the points you click"),
        ] {
            if icons::big_button(ui, i, l, self.tool == t && mode.is_none(), tip).clicked() {
                self.set_tool(t);
            }
        }
        sep(ui);
        ui.add_enabled_ui(open, |ui| {
            if icons::big_button(ui, Icon::Dimension, "Dimension", mode == Some(SkMode::Dimension), "Click a line, circle or two things, click where the size goes, then type it (D)").clicked() {
                self.dimension_mode();
            }
            // Two rows of little icons are too small for a finger, and a finger can't hover for their
            // names: on a touch screen they're full-size buttons, and the row swipes sideways.
            if self.ix.touch {
                for &(key, icon, name, how) in &CONSTRAINTS {
                    if icons::big_button(ui, icon, name, mode == Some(SkMode::Constrain(key)), how).clicked() {
                        self.apply_constraint(key);
                    }
                }
            } else {
            ui.allocate_ui_with_layout(vec2(167.0, 50.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing = vec2(1.0, 1.0);
                for row in CONSTRAINTS.chunks(6) {
                    ui.allocate_ui_with_layout(vec2(167.0, 24.0), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                        for &(key, icon, name, how) in row {
                            if icons::small_button(ui, icon, mode == Some(SkMode::Constrain(key)), &format!("{name}: {how}")).clicked() {
                                self.apply_constraint(key);
                            }
                        }
                    });
                }
            });
            }
            sep(ui);
            for (m, i, l, tip) in [
                (SkMode::Fillet, Icon::Fillet, "Fillet", "Round a corner: click it"),
                (SkMode::Extend, Icon::Extend, "Extend", "Lengthen a line or arc until it meets the next one: click near its end"),
                (SkMode::Break, Icon::Break, "Break", "Split a line in two where you click"),
                (SkMode::Offset, Icon::Offset, "Offset", "Copy an outline inside or outside itself: click it, move, click (O)"),
                (SkMode::Mirror, Icon::Mirror, "Mirror", "Mirrored copy that stays symmetric"),
            ] {
                if m == SkMode::Extend && icons::big_button(ui, Icon::Scissors, "Trim", self.tool == Tool::Trim, "Click the piece to remove, back to where lines cross (T)").clicked() {
                    self.set_tool(Tool::Trim);
                }
                if icons::big_button(ui, i, l, mode == Some(m), tip).clicked() {
                    self.set_mode(m);
                }
            }
            if icons::big_button(ui, Icon::Dashed, "Construction", self.node.draw_construction, "Dashed reference lines: they hold other lines but are never cut. Turns picked lines over, or sets what you draw next (X)").clicked() {
                self.toggle_construction();
            }
        });
        if open && !narrow {
            sep(ui);
            self.finish_button(ui);
        }
    }

    fn finish_button(&mut self, ui: &mut egui::Ui) {
        if icons::primary_button(ui, Icon::Check, "Finish sketch", "Done: the sketch becomes shapes to cut. Double-click it later to change it.").clicked() {
            self.exit_sketch();
        }
    }

    /// How well defined the sketch is: text, colour, longer explanation.
    fn definition(&mut self) -> (String, Color32, &'static str) {
        if self.open_sketch().is_none_or(|s| s.curves.is_empty()) {
            return (String::new(), theme::TEXT_DIM, "");
        }
        let st: SketchState = self.sketch_state();
        if !st.converged || !st.conflicting.is_empty() {
            ("Constraints clash".into(), theme::ERR, "The red dimensions or constraints can't all be true. Delete or change one.")
        } else if st.dof == 0 {
            ("Fully defined ✔".into(), theme::OK, "Every size is pinned down. Nothing changes shape unless you change a dimension.")
        } else {
            (format!("{} left to pin down", st.dof), theme::WARN, "How many sizes, angles or positions are still loose. Blue lines can still move: drag one to see how. It's fine to finish like this.")
        }
    }

    /// The strip under the ribbon while a sketch is open: the tool, its settings, what to click.
    pub fn sketch_strip(&mut self, ui: &mut egui::Ui) {
        let u = self.doc.units;
        ui.horizontal(|ui| {
            let (name, hint) = self.sketch_hint();
            let hint = self.say(&hint);
            ui.label(RichText::new(name).strong().color(theme::ACCENT));
            ui.separator();
            match self.node.mode {
                Some(SkMode::Fillet) => {
                    len_edit(ui, "Radius", &mut self.node.fillet_r, u);
                    self.node.fillet_r = self.node.fillet_r.max(0.01);
                    ui.separator();
                }
                Some(SkMode::Offset) => {
                    len_edit(ui, "Distance", &mut self.node.offset_d, u);
                    self.node.offset_d = self.node.offset_d.max(0.0);
                    ui.label(RichText::new("0 = follow the pointer").small().color(theme::TEXT_DIM));
                    ui.separator();
                }
                Some(SkMode::Mirror) if self.node.mirror.is_none() && !self.node.sel.is_empty() => {
                    if ui.button(RichText::new("Next: mirror line").strong()).clicked() {
                        self.mirror_next();
                    }
                    ui.separator();
                }
                Some(_) => {}
                None if self.tool != Tool::Select => {
                    if self.tool_kinds(ui) {
                        ui.separator();
                    }
                }
                None => {}
            }
            let (def, col, why) = self.definition();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(def).strong().color(col)).on_hover_text(why);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(hint).color(theme::TEXT)).truncate());
                });
            });
        });
    }

    /// Which way a shape is drawn, and settings that go with it. True if it showed any.
    pub fn tool_kinds(&mut self, ui: &mut egui::Ui) -> bool {
        let u = self.doc.units;
        let was = (self.tool_opts.rect_by, self.tool_opts.circle_by, self.tool_opts.arc_by);
        let o = &mut self.tool_opts;
        match self.tool {
            Tool::Rect => {
                ui.selectable_value(&mut o.rect_by, RectBy::Corners, "Corners");
                ui.selectable_value(&mut o.rect_by, RectBy::Centre, "From centre");
                ui.selectable_value(&mut o.rect_by, RectBy::Side, "At an angle").on_hover_text("Click one side's two ends, then how deep");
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
                0 => t("Dimension", "Click a line, a circle or arc, or the first of two things"),
                1 if self.node.sel.iter().any(|r| matches!(r, NodeRef::Pt(_))) => t("Dimension", "Now click the second point or line"),
                _ => t("Dimension", "Move to where the size should go and click (or click a second thing first)"),
            },
            Some(SkMode::Fillet) => t("Fillet", "Click a corner to round it"),
            Some(SkMode::Extend) => t("Extend", "Click near the end of a line or arc to run it on to the next one"),
            Some(SkMode::Break) => t("Break", "Click where to split the line"),
            Some(SkMode::Offset) if picked == 0 => t("Offset", "Click the outline to copy"),
            Some(SkMode::Offset) => t("Offset", "Move inside or outside and click"),
            Some(SkMode::Mirror) if self.node.mirror.is_some() => t("Mirror", "Click the line to mirror across"),
            Some(SkMode::Mirror) => t("Mirror", "Click what to mirror, or drag a box round it, then press Enter"),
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
        let fits: Vec<(&'static str, Icon, &'static str)> = if pts.is_empty() && cvs.is_empty() { vec![] } else { CONSTRAINTS.iter().filter(|c| c.0 != "fix" && plan(s, c.0, &pts, &cvs).is_some()).map(|c| (c.0, c.1, c.2)).collect() };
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
            if item(ui, "Finish sketch") {
                self.exit_sketch();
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
            if corner && item(ui, "Round this corner") {
                self.set_mode(SkMode::Fillet);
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
                if item(ui, if dashed { "Make it a cut line    X" } else { "Make it construction    X" }) {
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
    fn sketch_home(&mut self, ui: &mut egui::Ui) {
        theme::section_label(ui, "Sketch");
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
        let list: Vec<(Id, String)> = self.doc.entities.iter().filter(|e| matches!(e.prim, Some(Prim::Sketch(_)))).map(|e| (e.id, format!("Sketch {} · {} × {} {}", e.id, u.fmt(e.bbox().w().max(0.0)), u.fmt(e.bbox().h().max(0.0)), u.suffix()))).collect();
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
        let Some((cons, shown)) = self.open_sketch().map(|s| (s.constraints.clone(), s.constraints.iter().map(|k| (shown_value(s, k), dim_text(s, k, u))).collect::<Vec<_>>())) else { return };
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
                    ui.label(RichText::new(name).color(if clash.contains(&i) { theme::ERR } else { theme::TEXT }));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").on_hover_text("Delete this dimension").clicked() {
                            remove = Some(i);
                        }
                        let mut v = shown[i].0;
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
                                icons::paint(ui.painter(), ir, icon, if clash.contains(&i) { theme::ERR } else { theme::OK });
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
        let mut on = !self.node.hide_constraints;
        if ui.checkbox(&mut on, "Show constraint symbols").changed() {
            self.node.hide_constraints = !on;
        }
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
        if ui.add_sized([w, 28.0], egui::Button::new(RichText::new("✔ Finish sketch").strong())).clicked() {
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
