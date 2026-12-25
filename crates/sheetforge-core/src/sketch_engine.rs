//! The bridge to SolidCraft's sketch engine (`solidcraft-sketch`): our sketch is copied into the
//! engine's, solved there, and the positions and radii are copied back. Points and curves map
//! one to one. Constraints don't: some need two engine constraints, and some never reach the
//! engine at all, so each engine constraint remembers which of ours it came from.

use crate::geom::{Contour, V2, v2};
use crate::sketch::{Constraint, Curve, SketchState, SolveReport, Sketch};
use solidcraft_math::{Vec2, Vec2Geom};
use solidcraft_sketch as engine;
use solidcraft_sketch::{Analysis, ConstraintKind as E, CurveKind, Hold, TwoCircles};

/// The whole way round.
use std::f64::consts::TAU;

/// Residuals below this (mm) count as satisfied: the engine's own acceptance limit.
const ACCEPT: f64 = 1e-6;
/// Stages a dimension change too big for one solve is walked in.
const STEPS: usize = 8;

struct Bridge {
    eng: engine::Sketch,
    /// Per engine constraint: the index of ours it stands for.
    owner: Vec<usize>,
    /// Exact copies of an earlier constraint.
    duplicate: Vec<usize>,
    /// Dimensions with a value nothing can have (a negative length).
    bad: Vec<usize>,
}

/// Which way a spline runs at its end point `p` when something there is tangent to it: that way.
fn end_run(s: &Sketch, ci: usize, p: usize, last: bool) -> Option<V2> {
    let other = s.constraints.iter().find_map(|k| match *k {
        Constraint::Tangent(a, b) if a == ci || b == ci => Some(if a == ci { b } else { a }),
        _ => None,
    }.filter(|&o| o != ci && s.ends_of(o).is_some_and(|(a, b)| a == p || b == p)))?;
    let (a, _) = s.ends_of(other)?;
    let away = match s.curves[other] {
        Curve::Line { a: x, b: y } => (if a == p { s.points[y].p - s.points[x].p } else { s.points[x].p - s.points[y].p }).norm(),
        Curve::Arc { c, .. } => {
            let t = (s.points[p].p - s.points[c].p).norm().perp();
            if a == p { t } else { -t }
        }
        _ => return None,
    };
    // On past the end, or coming into the start.
    Some(if last { away } else { -away })
}

/// Points along the smooth curve through `p` (a cubic spline over the distances between them),
/// `p` themselves among them. `run`: the direction it must have at its ends, if any.
fn spline_points(p: &[V2], closed: bool, run: [Option<V2>; 2]) -> (Vec<V2>, [Option<V2>; 2]) {
    const STEPS: usize = 32;
    let n = p.len();
    let spans = if closed { n } else { n - 1 };
    let h: Vec<f64> = (0..spans).map(|i| p[i].dist(p[(i + 1) % n]).max(1e-9)).collect();
    let d: Vec<V2> = (0..spans).map(|i| (p[(i + 1) % n] - p[i]) * (1.0 / h[i])).collect();
    // The direction at each point, from the ones either side: settles quickly.
    let mut m: Vec<V2> = (0..n).map(|i| d[i.min(spans - 1)]).collect();
    for _ in 0..80 {
        for i in 0..n {
            m[i] = if !closed && i == 0 {
                run[0].unwrap_or((d[0] * 3.0 - m[1]) * 0.5)
            } else if !closed && i == n - 1 {
                run[1].unwrap_or((d[n - 2] * 3.0 - m[n - 2]) * 0.5)
            } else {
                let (a, b) = ((i + n - 1) % n, (i + 1) % n);
                let (ha, hb) = (h[if closed { a } else { i - 1 }], h[i]);
                ((d[i] * ha + d[if closed { a } else { i - 1 }] * hb) * 3.0 - m[a] * hb - m[b] * ha) * (0.5 / (ha + hb))
            };
        }
    }
    let mut out = Vec::with_capacity(spans * STEPS + 1);
    for i in 0..spans {
        let (a, b, ta, tb) = (p[i], p[(i + 1) % n], m[i] * h[i], m[(i + 1) % n] * h[i]);
        for k in 0..STEPS {
            let t = k as f64 / STEPS as f64;
            let (t2, t3) = (t * t, t * t * t);
            out.push(a * (2.0 * t3 - 3.0 * t2 + 1.0) + ta * (t3 - 2.0 * t2 + t) + b * (3.0 * t2 - 2.0 * t3) + tb * (t3 - t2));
        }
    }
    if !closed {
        out.push(p[n - 1]);
    }
    (out, [Some(m[0]), Some(m[n - 1])])
}

/// An ellipse or spline as arcs, close enough (0.005 mm) that no torch can tell.
pub(crate) fn free_path(s: &Sketch, ci: usize) -> Contour {
    let mut on: Vec<V2> = vec![];
    let mut ends = [None, None];
    let (line, closed) = match s.curves[ci] {
        Curve::Ellipse { c, m, r } => {
            let (o, d) = (s.points[c].p, s.points[m].p - s.points[c].p);
            let across = d.norm().perp() * r;
            let n = 160;
            on.extend([o + d, o + across, o - d, o - across]);
            ((0..n).map(|i| TAU * i as f64 / n as f64).map(|a| o + d * a.cos() + across * a.sin()).collect::<Vec<V2>>(), true)
        }
        Curve::Spline { ref pts, closed } => {
            let closed = closed && pts.len() > 2;
            on.extend(pts.iter().map(|&i| s.points[i].p));
            let line;
            (line, ends) = spline_points(&on, closed, [end_run(s, ci, pts[0], false), end_run(s, ci, pts[pts.len() - 1], true)]);
            (line, closed)
        }
        _ => return Contour::new(vec![], false),
    };
    if line.len() < 3 {
        return Contour::polyline(&line, false);
    }
    crate::curves::smooth_arcs(&line, closed, &on, ends, 0.005)
}

/// Which constraints the sketch meets as it stands.
pub(crate) fn holds(s: &Sketch) -> Vec<bool> {
    let b = build(s);
    let mut out = vec![true; s.constraints.len()];
    for (i, &k) in b.owner.iter().enumerate() {
        if engine::constraint_residual(&b.eng, i).is_some_and(|r| r.abs() > 1e-5) {
            out[k] = false;
        }
    }
    out
}

fn to_vec(p: V2) -> Vec2 {
    Vec2::new(p.x, p.y)
}

fn point(id: usize, p: V2, fixed: bool) -> engine::SPoint {
    engine::SPoint { id: format!("p{id}"), pos: to_vec(p), fixed, link: None, exprs: None, construction: false }
}

fn curve(id: usize, kind: CurveKind, construction: bool) -> engine::Curve {
    engine::Curve { id: format!("c{id}"), kind, construction, reversed: false, link: None, centerline: false, fixed: false, infinite: false, spline_handle_of: None, spline_control_polygon_of: None, cut_from: None }
}

/// The engine constraints that say what `k` says. None: it doesn't apply (wrong kind of curve,
/// or the two things are already one), so the sketch solves as if it weren't there.
/// `Err`: the value is impossible.
fn translate(s: &Sketch, k: Constraint) -> Result<Vec<E>, ()> {
    let line = |c: usize| matches!(s.curves[c], Curve::Line { .. });
    let round = |c: usize| s.curves[c].is_round();
    let curved = |c: usize| !line(c);
    let spline = |c: usize| matches!(s.curves[c], Curve::Spline { .. });
    let alike = |a: usize, b: usize| line(a) && line(b) || round(a) && round(b) || matches!((&s.curves[a], &s.curves[b]), (Curve::Ellipse { .. }, Curve::Ellipse { .. }));
    let ring = |c: usize| Some((s.points[s.centre_of(c)?].p, s.radius_of(c)?));
    let size = |v: f64| if v.is_finite() && v >= 0.0 { Ok(v) } else { Err(()) };
    let lines = |a: usize, b: usize| a != b && line(a) && line(b);
    let one = |e: E| Ok(vec![e]);
    let none = || Ok(vec![]);
    match k {
        // The UI merges the points themselves, which leaves nothing to hold.
        Constraint::Coincident(p, q) if p != q => one(E::Coincident { p, q }),
        Constraint::Horizontal(l) if line(l) => one(E::Horizontal { l }),
        Constraint::Vertical(l) if line(l) => one(E::Vertical { l }),
        Constraint::Parallel(a, b) if lines(a, b) => one(E::Parallel { a, b }),
        Constraint::Perpendicular(a, b) if lines(a, b) => one(E::Perpendicular { a, b }),
        Constraint::Collinear(a, b) if lines(a, b) => one(E::Collinear { a, b }),
        Constraint::Equal(a, b) if a != b && alike(a, b) => one(E::Equal { a, b }),
        // (A spline bends itself to meet what it's tangent to: see `end_run`.)
        Constraint::Tangent(a, b) if spline(a) || spline(b) => none(),
        Constraint::PointOnCurve(_, c) if spline(c) => none(),
        Constraint::Tangent(a, b) if a != b && (curved(a) || curved(b)) => one(E::Tangent { a, b }),
        Constraint::Concentric(a, b) if a != b && round(a) && round(b) => one(E::Concentric { a, b }),
        Constraint::PointOnCurve(p, c) if !s.curves[c].points().contains(&p) => one(E::PointOnCurve { p, c }),
        Constraint::Midpoint(p, l) if line(l) && !s.curves[l].points().contains(&p) => one(E::Midpoint { p, l }),
        Constraint::Symmetric(p, q, l) if p != q && line(l) => one(E::Symmetric { p, q, l }),
        Constraint::Distance(p, q, v) if p != q => one(E::Distance { p, q, value: size(v)? }),
        Constraint::HDistance(p, q, v) if p != q => one(E::DistanceX { p, q, value: size(v)? }),
        Constraint::VDistance(p, q, v) if p != q => one(E::DistanceY { p, q, value: size(v)? }),
        Constraint::Length(c, v) if line(c) => one(E::Length { l: c, value: size(v)? }),
        // On an arc or circle a length has always meant the radius.
        Constraint::Length(c, v) if round(c) => one(E::Radius { c, value: size(v)? }),
        Constraint::Radius(c, v) if line(c) => one(E::Length { l: c, value: size(v)? }),
        Constraint::Radius(c, v) if !matches!(s.curves[c], Curve::Spline { .. }) => one(E::Radius { c, value: size(v)? }),
        Constraint::LineCircle(l, c, v) if line(l) && round(c) => {
            let Some((o, r)) = ring(c) else { return none() };
            one(E::LineCircleDistance { l, c, value: size(v)?, inside: s.line_off(l, o) < r - 1e-9, far: false })
        }
        Constraint::PointCircle(p, c, v) if round(c) && !s.curves[c].points().contains(&p) => {
            let Some((o, r)) = ring(c) else { return none() };
            one(E::PointCircleDistance { p, c, value: size(v)?, inside: o.dist(s.points[p].p) < r - 1e-9, far: false, axis: Default::default() })
        }
        Constraint::CircleCircle(a, b, v) if a != b && round(a) && round(b) => {
            let Some(((oa, ra), (ob, rb))) = ring(a).zip(ring(b)) else { return none() };
            let d = oa.dist(ob);
            let circles = if d >= ra + rb - 1e-9 { TwoCircles::Apart } else if d <= (ra - rb).abs() { TwoCircles::Nested } else { TwoCircles::Crossing };
            one(E::CircleCircleDistance { a, b, value: size(v)?, circles, axis: Default::default() })
        }
        Constraint::PatternTurn(p, q, c, deg, _) if p != q && p != c => one(E::PatternPoint { p, q, center: Some(c), angle: deg.to_radians(), offset: Vec2::ZERO, directions: [None, None] }),
        Constraint::PatternMove(p, q, d, _) if p != q => one(E::PatternPoint { p, q, center: None, angle: 0.0, offset: to_vec(d), directions: [None, None] }),
        Constraint::PatternSize(a, b, _) if a != b && alike(a, b) && !line(a) => one(E::PatternRadius { a, b }),
        Constraint::Diameter(c, v) if round(c) => one(E::Diameter { c, value: size(v)? }),
        Constraint::PointLineDistance(p, l, v) if line(l) && !s.curves[l].points().contains(&p) => one(E::PointLineDistance { p, l, value: size(v)? }),
        Constraint::LineDistance(a, b, v) if lines(a, b) => {
            let value = size(v)?;
            let Curve::Line { a: p, .. } = s.curves[b] else { return none() };
            let mut out = vec![E::Parallel { a, b }];
            // Lines that share the measured end can only be that far apart by coming off it.
            if !s.curves[a].points().contains(&p) {
                out.push(E::PointLineDistance { p, l: a, value });
            }
            Ok(out)
        }
        Constraint::Angle(a, b, deg) if lines(a, b) => {
            if !deg.is_finite() {
                return Err(());
            }
            let Some((d1, d2)) = s.dir(a).zip(s.dir(b)) else { return none() };
            // Between two lines the angle is 0 to 180: 270 means 90, 200 means 160.
            let want = deg.abs().rem_euclid(360.0);
            let want = if want > 180.0 { 360.0 - want } else { want };
            // Head to tail lines show the supplement of the angle between their directions.
            let want = if s.head_to_tail(a, b) { 180.0 - want } else { want };
            // Keep the side the lines are on now.
            let sign = if d1.cross(d2) < 0.0 { -1.0 } else { 1.0 };
            one(E::Angle { a, b, value: sign * want.to_radians(), flip: false })
        }
        _ => none(),
    }
}

fn constraint(id: String, kind: E) -> engine::Constraint {
    engine::Constraint { id, kind, param: None, driven: false, driven_param: None, text: None, tolerance: None, role: Default::default(), count: None }
}

fn build(s: &Sketch) -> Bridge {
    let mut eng = engine::Sketch::new();
    eng.points = s.points.iter().enumerate().map(|(i, p)| point(i, p.p, p.fixed)).collect::<Vec<_>>().into();
    eng.curves = s
        .curves
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let kind = match *c {
                Curve::Line { a, b } => CurveKind::Line { a, b },
                Curve::Arc { c, a, b } => CurveKind::Arc { c, a, b },
                Curve::Circle { c, r } => CurveKind::Circle { c, r },
                Curve::Ellipse { c, m, r } => CurveKind::Ellipse { c, m, r },
                // Only its points matter to the solver (the curve follows them), but every curve
                // needs its place in the list.
                Curve::Spline { ref pts, closed } => CurveKind::Line { a: pts[0], b: pts[if closed { 1 } else { pts.len() - 1 }] },
            };
            curve(i, kind, s.construction.contains(&i))
        })
        .collect::<Vec<_>>()
        .into();
    let mut out = Bridge { eng, owner: vec![], duplicate: vec![], bad: vec![] };
    let mut seen = std::collections::HashSet::new();
    for (i, &k) in s.constraints.iter().enumerate() {
        if s.is_driven(i) {
            continue;
        }
        if !seen.insert(format!("{k:?}")) {
            out.duplicate.push(i);
            continue;
        }
        match translate(s, k) {
            Ok(kinds) => {
                for kind in kinds {
                    let id = format!("k{}", out.owner.len());
                    out.eng.constraints.push(constraint(id, kind));
                    out.owner.push(i);
                }
            }
            Err(()) => out.bad.push(i),
        }
    }
    out
}

impl Bridge {
    /// Our constraint indices for the engine's ids.
    fn ours(&self, ids: &[String]) -> Vec<usize> {
        let mut out: Vec<usize> = ids.iter().filter_map(|id| id.strip_prefix('k')?.parse::<usize>().ok()).filter_map(|n| self.owner.get(n).copied()).collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Copy solved positions and circle radii back.
fn write_back(s: &mut Sketch, eng: &engine::Sketch) {
    for (p, q) in s.points.iter_mut().zip(eng.points.iter()) {
        p.p = v2(q.pos.x, q.pos.y);
    }
    for (c, d) in s.curves.iter_mut().zip(eng.curves.iter()) {
        if let (Curve::Circle { r, .. }, CurveKind::Circle { r: nr, .. }) | (Curve::Ellipse { r, .. }, CurveKind::Ellipse { r: nr, .. }) = (c, &d.kind) {
            *r = *nr;
        }
    }
}

/// With no constraints the only thing to hold is each arc's two ends on one circle.
fn arcs_consistent(s: &Sketch) -> bool {
    s.curves.iter().all(|c| match *c {
        Curve::Arc { c, a, b } => (s.points[a].p.dist(s.points[c].p) - s.points[b].p.dist(s.points[c].p)).abs() < ACCEPT,
        _ => true,
    })
}

/// Which points can still move, when there are no constraints at all: every one that isn't fixed.
fn free_dof(s: &Sketch) -> usize {
    let free = s.points.iter().filter(|p| !p.fixed).count();
    let circles = s.curves.iter().filter(|c| matches!(c, Curve::Circle { .. } | Curve::Ellipse { .. })).count();
    let arcs = s.curves.iter().filter(|c| matches!(c, Curve::Arc { .. }) && c.points().iter().any(|&p| !s.points[p].fixed)).count();
    (2 * free + circles).saturating_sub(arcs)
}

/// Solve a copy of `eng` and return it with the engine's report.
fn run(eng: &engine::Sketch, hold: &Hold, reference: Option<&[Vec2]>, analysis: Analysis) -> (engine::Sketch, engine::SolveReport) {
    let mut copy = eng.clone();
    let report = engine::solve_with(&mut copy, hold, reference, analysis, None);
    (copy, report)
}

/// Solve, and when a dimension was changed too far to get there in one jump, walk the values
/// from what the drawing measures now to what is asked.
fn settle(eng: &engine::Sketch, analysis: Analysis) -> (engine::Sketch, engine::SolveReport) {
    if let Some(turned) = turn_angles(eng, analysis) {
        return turned;
    }
    let first = run(eng, &Hold::default(), None, analysis);
    if first.1.ok() || first.1.oversized.is_some() {
        return first;
    }
    let now: Vec<Option<(f64, f64)>> = eng.constraints.iter().map(|c| Some((engine::measure_dimension(eng, &c.kind)?, c.kind.value()?))).collect();
    let mut walk = eng.clone();
    for step in 1..=STEPS {
        let t = step as f64 / STEPS as f64;
        for (c, v) in walk.constraints.iter_mut().zip(&now) {
            if let Some((from, to)) = *v {
                set_value(&mut c.kind, from + (to - from) * t);
            }
        }
        let next = run(&walk, &Hold::default(), None, if step == STEPS { analysis } else { Analysis::StatusOnly });
        if !next.1.ok() {
            return first;
        }
        if step == STEPS {
            return next;
        }
        walk.points = next.0.points;
        walk.curves = next.0.curves;
    }
    first
}

/// An angle that is about to change turns its lines: left to itself the least movement can be to
/// shrink one of them almost away, so first try with their lengths kept.
fn turn_angles(eng: &engine::Sketch, analysis: Analysis) -> Option<(engine::Sketch, engine::SolveReport)> {
    let mut lines: Vec<usize> = (0..eng.constraints.len())
        .filter(|&i| engine::constraint_residual(eng, i).is_some_and(|r| r.abs() > ACCEPT))
        .filter_map(|i| if let E::Angle { a, b, .. } = eng.constraints[i].kind { Some([a, b]) } else { None })
        .flatten()
        .collect();
    lines.sort_unstable();
    lines.dedup();
    if lines.is_empty() {
        return None;
    }
    let mut kept = eng.clone();
    for l in lines {
        let CurveKind::Line { a, b } = eng.curves.get(l)?.kind else { continue };
        let value = eng.points.get(a)?.pos.dist(eng.points.get(b)?.pos);
        // Not one of ours, so it takes an id no constraint of ours can have.
        kept.constraints.push(constraint(format!("keep{l}"), E::Length { l, value }));
    }
    let (solved, report) = run(&kept, &Hold::default(), None, Analysis::StatusOnly);
    if !report.ok() {
        return None;
    }
    // Solve again as the sketch really is, from there, for a true report.
    let mut from = eng.clone();
    from.points = solved.points;
    from.curves = solved.curves;
    let done = run(&from, &Hold::default(), None, analysis);
    done.1.ok().then_some(done)
}

fn set_value(k: &mut E, v: f64) {
    match k {
        E::Distance { value, .. }
        | E::DistanceX { value, .. }
        | E::DistanceY { value, .. }
        | E::PointLineDistance { value, .. }
        | E::LineCircleDistance { value, .. }
        | E::PointCircleDistance { value, .. }
        | E::CircleCircleDistance { value, .. }
        | E::Length { value, .. }
        | E::Radius { value, .. }
        | E::Diameter { value, .. }
        | E::Angle { value, .. } => *value = v,
        _ => {}
    }
}

/// Too big for the engine to iterate on: it may still be satisfied as it stands.
fn satisfied(eng: &engine::Sketch) -> bool {
    (0..eng.constraints.len()).all(|i| engine::constraint_residual(eng, i).is_none_or(|r| r.abs() < ACCEPT))
}

/// Lines a solve squeezed down to nothing to meet its constraints (level and plumb at once,
/// say). The equations hold, but the line is gone, so it counts as a conflict.
fn squeezed(before: &Sketch, after: &engine::Sketch) -> Vec<usize> {
    let gone = |c: &Curve| match *c {
        Curve::Line { a, b } => {
            let was = before.points[a].p.dist(before.points[b].p);
            let is = after.points.get(a).zip(after.points.get(b)).map(|(p, q)| p.pos.dist(q.pos));
            was > 1e-4 && is.is_some_and(|d| d < 1e-4)
        }
        _ => false,
    };
    before.curves.iter().enumerate().filter(|(_, c)| gone(c)).map(|(i, _)| i).collect()
}

/// Whether the engine's answer is one to keep.
fn good(s: &Sketch, b: &Bridge, solved: &engine::Sketch, r: &engine::SolveReport) -> bool {
    b.bad.is_empty() && (r.ok() && squeezed(s, solved).is_empty() || r.oversized.is_some() && satisfied(&b.eng) && arcs_consistent(s))
}

fn failed(dof: usize) -> SolveReport {
    SolveReport { converged: false, residual: f64::MAX, dof, iterations: 0 }
}

pub(crate) fn solve(s: &mut Sketch, drag: Option<(usize, V2)>) -> SolveReport {
    if !s.indices_ok() {
        return failed(0);
    }
    if let Some((p, t)) = drag
        && p < s.points.len()
        && !s.points[p].fixed
        && t.x.is_finite()
        && t.y.is_finite()
    {
        return pull(s, p, t);
    }
    if s.constraints.is_empty() && arcs_consistent(s) {
        return SolveReport { converged: true, residual: 0.0, dof: free_dof(s), iterations: 0 };
    }
    let b = build(s);
    let (solved, r) = settle(&b.eng, Analysis::Freedom);
    let converged = good(s, &b, &solved, &r);
    if converged && r.ok() {
        write_back(s, &solved);
    }
    SolveReport { converged, residual: if converged { 0.0 } else { r.max_residual }, dof: r.dof, iterations: r.iterations }
}

/// Drag point `p` toward `t`. The constraints stay satisfied and everything else moves as little
/// as it can; a point that can't reach the target goes as near as it is allowed.
fn pull(s: &mut Sketch, p: usize, t: V2) -> SolveReport {
    let b = build(s);
    let from = s.points[p].p;
    let reference: Vec<Vec2> = b.eng.points.iter().map(|q| q.pos).collect();
    let hold = Hold { points: vec![p], radii: vec![] };
    let held = |at: V2| -> Option<engine::Sketch> {
        let mut eng = b.eng.clone();
        eng.points.get_mut(p)?.pos = to_vec(at);
        let r = engine::solve_with(&mut eng, &hold, Some(&reference), Analysis::StatusOnly, None);
        (r.ok() && squeezed(s, &eng).is_empty()).then_some(eng)
    };
    let mut found = held(t);
    if found.is_none() {
        // The target itself is out of reach: walk the point as far toward it as the
        // constraints let it go.
        let (mut base, r) = run(&b.eng, &Hold::default(), None, Analysis::StatusOnly);
        if r.ok() {
            let size = s.points.iter().map(|q| q.p.dist(from)).fold(0.0, f64::max);
            let step = from.dist(t).min(size * 0.25).max(0.1);
            let mut walked = base.clone();
            if engine::move_point_towards(&mut walked, p, to_vec(t), step, None, |_, after| squeezed(s, after).is_empty()) {
                base = walked;
            } else if let Some(partial) = [0.5, 0.25, 0.1].iter().find_map(|&f| held(from.lerp(t, f))) {
                base = partial;
            }
            found = Some(base);
        }
    }
    let Some(eng) = found else {
        let (_, r) = run(&b.eng, &Hold::default(), None, Analysis::Freedom);
        return failed(r.dof);
    };
    write_back(s, &eng);
    let (_, r) = run(&eng, &Hold::default(), None, Analysis::Freedom);
    SolveReport { converged: r.ok() && b.bad.is_empty(), residual: r.max_residual, dof: r.dof, iterations: r.iterations }
}

pub(crate) fn dof(s: &Sketch) -> usize {
    if !s.indices_ok() {
        return 0;
    }
    if s.constraints.is_empty() && arcs_consistent(s) {
        return free_dof(s);
    }
    let b = build(s);
    run(&b.eng, &Hold::default(), None, Analysis::Freedom).1.dof
}

pub(crate) fn state(s: &Sketch) -> SketchState {
    if !s.indices_ok() {
        return SketchState { point_fixed: vec![false; s.points.len()], curve_fixed: vec![false; s.curves.len()], ..Default::default() };
    }
    if s.constraints.is_empty() && arcs_consistent(s) {
        let point_fixed: Vec<bool> = s.points.iter().map(|p| p.fixed).collect();
        let curve_fixed = s.curves.iter().map(|c| !matches!(c, Curve::Circle { .. } | Curve::Ellipse { .. }) && c.points().iter().all(|&p| point_fixed[p])).collect();
        return SketchState { converged: true, dof: free_dof(s), point_fixed, curve_fixed, conflicting: vec![], redundant: vec![] };
    }
    let b = build(s);
    let (solved, r) = settle(&b.eng, Analysis::Full);
    let converged = good(s, &b, &solved, &r);
    let mut conflicting = b.bad.clone();
    if !converged {
        conflicting.extend(b.ours(&r.failing));
        let lost = squeezed(s, &solved);
        conflicting.extend((0..s.constraints.len()).filter(|&i| s.constraints[i].curves().iter().any(|c| lost.contains(c))));
    }
    conflicting.sort_unstable();
    conflicting.dedup();
    // One of ours is redundant only when every engine constraint standing for it is.
    let spare: std::collections::HashSet<&str> = r.redundant.iter().map(String::as_str).collect();
    let mut adds = vec![false; s.constraints.len()];
    let mut is_spare = vec![false; s.constraints.len()];
    for (c, &i) in b.eng.constraints.iter().zip(&b.owner) {
        if spare.contains(c.id.as_str()) {
            is_spare[i] = true;
        } else {
            adds[i] = true;
        }
    }
    let mut redundant: Vec<usize> = (0..s.constraints.len()).filter(|&i| is_spare[i] && !adds[i]).chain(b.duplicate.iter().copied()).collect();
    redundant.retain(|i| !conflicting.contains(i));
    redundant.sort_unstable();
    let fit = |mut v: Vec<bool>, n: usize| {
        v.resize(n, false);
        v
    };
    let point_fixed = fit(r.point_determined, s.points.len());
    let mut curve_fixed = fit(r.curve_determined, s.curves.len());
    for (f, c) in curve_fixed.iter_mut().zip(&s.curves) {
        if matches!(c, Curve::Spline { .. }) {
            *f = c.points().iter().all(|&p| point_fixed[p]);
        }
    }
    SketchState { converged, dof: r.dof, point_fixed, curve_fixed, conflicting, redundant }
}
