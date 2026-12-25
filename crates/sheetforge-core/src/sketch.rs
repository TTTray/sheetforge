//! Constraint sketches: points shared by lines, arcs and circles, held in shape by geometric
//! constraints and driving dimensions. The solving is done by SolidCraft's sketch engine (see
//! `sketch_engine`), which keeps everything satisfied while staying as close as possible to
//! where things were (so dragging feels natural).
//!
//! Sketches turn into ordinary contours for CAM, so a sketch is just another shape to cut.

use crate::geom::{Contour, V2, Vertex, v2};
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

/// Two drawn points this close are the same spot (mm).
const EXACT: f64 = 1e-6;
/// Crossings this close along a curve are one crossing (mm). Where a curve only touches another,
/// the two roots come out a hair apart, and no torch can tell.
const TOUCH: f64 = 1e-3;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SPoint {
    pub p: V2,
    #[serde(default)]
    pub fixed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Curve {
    Line { a: usize, b: usize },
    /// Counter-clockwise from `a` to `b` around centre `c`.
    Arc { c: usize, a: usize, b: usize },
    Circle { c: usize, r: f64 },
    /// Centre `c`, the end of the long (major) axis `m`, and the other half width `r`.
    Ellipse { c: usize, m: usize, r: f64 },
    /// A smooth curve through its points.
    Spline { pts: Vec<usize>, closed: bool },
}

impl Curve {
    pub fn points(&self) -> Vec<usize> {
        match *self {
            Curve::Line { a, b } => vec![a, b],
            Curve::Arc { c, a, b } => vec![c, a, b],
            Curve::Circle { c, .. } => vec![c],
            Curve::Ellipse { c, m, .. } => vec![c, m],
            Curve::Spline { ref pts, .. } => pts.clone(),
        }
    }
    /// Renumber the points it uses.
    pub(crate) fn map_points(&mut self, f: &dyn Fn(&mut usize)) {
        match self {
            Curve::Line { a, b } => {
                f(a);
                f(b);
            }
            Curve::Arc { c, a, b } => {
                f(c);
                f(a);
                f(b);
            }
            Curve::Circle { c, .. } => f(c),
            Curve::Ellipse { c, m, .. } => {
                f(c);
                f(m);
            }
            Curve::Spline { pts, .. } => pts.iter_mut().for_each(f),
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Curve::Line { .. } => "line",
            Curve::Arc { .. } => "arc",
            Curve::Circle { .. } => "circle",
            Curve::Ellipse { .. } => "ellipse",
            Curve::Spline { .. } => "spline",
        }
    }
    pub fn is_line(&self) -> bool {
        matches!(self, Curve::Line { .. })
    }
    /// Arcs and circles: one radius all round.
    pub fn is_round(&self) -> bool {
        matches!(self, Curve::Arc { .. } | Curve::Circle { .. })
    }
    /// Ellipses and splines, which are cut as a run of arcs.
    pub fn is_free(&self) -> bool {
        matches!(self, Curve::Ellipse { .. } | Curve::Spline { .. })
    }
    /// Closed all by itself.
    pub fn is_loop(&self) -> bool {
        matches!(self, Curve::Circle { .. } | Curve::Ellipse { .. } | Curve::Spline { closed: true, .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Constraint {
    Coincident(usize, usize),
    Horizontal(usize),
    Vertical(usize),
    Parallel(usize, usize),
    Perpendicular(usize, usize),
    /// Equal length (lines) or radius (arcs/circles).
    Equal(usize, usize),
    /// Tangent where two curves meet (line–arc or arc–arc sharing an end point).
    Tangent(usize, usize),
    PointOnCurve(usize, usize),
    Midpoint(usize, usize),
    /// Driving dimensions (mm / degrees).
    Distance(usize, usize, f64),
    HDistance(usize, usize, f64),
    VDistance(usize, usize, f64),
    Length(usize, f64),
    Radius(usize, f64),
    Angle(usize, usize, f64),
    /// Two points mirror each other across a line.
    Symmetric(usize, usize, usize),
    // New kinds go at the end, so older files still load.
    /// Two arcs or circles share a centre.
    Concentric(usize, usize),
    /// Two lines lie on one line.
    Collinear(usize, usize),
    /// Point, line, distance (mm).
    PointLineDistance(usize, usize, f64),
    /// Two parallel lines, a distance apart (mm).
    LineDistance(usize, usize, f64),
    /// Arc or circle.
    Diameter(usize, f64),
    /// From a line to the edge of an arc or circle, square to the line (mm).
    LineCircle(usize, usize, f64),
    /// Between the edges of two arcs or circles (mm).
    CircleCircle(usize, usize, f64),
    /// From a point to the edge of an arc or circle (mm).
    PointCircle(usize, usize, f64),
    /// Pattern copies follow what they were made from: the second point is the first turned about
    /// the third by so many degrees. The last number is the pattern's.
    PatternTurn(usize, usize, usize, f64, u32),
    /// The second point is the first moved over by this much.
    PatternMove(usize, usize, V2, u32),
    /// The second circle or ellipse is the size of the first.
    PatternSize(usize, usize, u32),
}

impl Constraint {
    pub fn label(&self) -> &'static str {
        match self {
            Constraint::Coincident(..) => "Coincident",
            Constraint::Horizontal(_) => "Horizontal",
            Constraint::Vertical(_) => "Vertical",
            Constraint::Parallel(..) => "Parallel",
            Constraint::Perpendicular(..) => "Perpendicular",
            Constraint::Equal(..) => "Equal",
            Constraint::Tangent(..) => "Tangent",
            Constraint::PointOnCurve(..) => "Point on curve",
            Constraint::Midpoint(..) => "Midpoint",
            Constraint::Distance(..) => "Distance",
            Constraint::HDistance(..) => "Horizontal distance",
            Constraint::VDistance(..) => "Vertical distance",
            Constraint::Length(..) => "Length",
            Constraint::Radius(..) => "Radius",
            Constraint::Angle(..) => "Angle",
            Constraint::Symmetric(..) => "Symmetric",
            Constraint::Concentric(..) => "Concentric",
            Constraint::Collinear(..) => "Collinear",
            Constraint::PointLineDistance(..) => "Point to line distance",
            Constraint::LineDistance(..) => "Line distance",
            Constraint::Diameter(..) => "Diameter",
            Constraint::LineCircle(..) => "Line to circle distance",
            Constraint::CircleCircle(..) => "Circle to circle distance",
            Constraint::PointCircle(..) => "Point to circle distance",
            Constraint::PatternTurn(..) => "Circular pattern",
            Constraint::PatternMove(..) | Constraint::PatternSize(..) => "Pattern",
        }
    }
    /// The dimension value (mm or degrees), if this is a dimension.
    pub fn value(&self) -> Option<f64> {
        match *self {
            Constraint::Distance(_, _, v) | Constraint::HDistance(_, _, v) | Constraint::VDistance(_, _, v) | Constraint::Length(_, v) | Constraint::Radius(_, v) | Constraint::Angle(_, _, v) | Constraint::PointLineDistance(_, _, v) | Constraint::LineDistance(_, _, v) | Constraint::Diameter(_, v) | Constraint::LineCircle(_, _, v) | Constraint::CircleCircle(_, _, v) | Constraint::PointCircle(_, _, v) => Some(v),
            _ => None,
        }
    }
    pub fn set_value(&mut self, nv: f64) {
        match self {
            Constraint::Distance(_, _, v) | Constraint::HDistance(_, _, v) | Constraint::VDistance(_, _, v) | Constraint::Length(_, v) | Constraint::Radius(_, v) | Constraint::Angle(_, _, v) | Constraint::PointLineDistance(_, _, v) | Constraint::LineDistance(_, _, v) | Constraint::Diameter(_, v) | Constraint::LineCircle(_, _, v) | Constraint::CircleCircle(_, _, v) | Constraint::PointCircle(_, _, v) => *v = nv,
            _ => {}
        }
    }
    pub fn is_angle(&self) -> bool {
        matches!(self, Constraint::Angle(..))
    }
    /// Curves this constraint refers to (for drawing glyphs).
    pub fn curves(&self) -> Vec<usize> {
        let out = std::cell::RefCell::new(vec![]);
        let mut k = *self;
        k.remap(&|_| {}, &|c| out.borrow_mut().push(*c));
        out.into_inner()
    }
    /// Points it refers to by themselves (not through a curve).
    pub fn points(&self) -> Vec<usize> {
        let out = std::cell::RefCell::new(vec![]);
        let mut k = *self;
        k.remap(&|p| out.borrow_mut().push(*p), &|_| {});
        out.into_inner()
    }
    /// Run `pt` on every point number in it and `cv` on every curve number: the one place that
    /// knows which number is which.
    pub(crate) fn remap(&mut self, pt: &dyn Fn(&mut usize), cv: &dyn Fn(&mut usize)) {
        use Constraint as K;
        match self {
            K::Coincident(a, b) | K::Distance(a, b, _) | K::HDistance(a, b, _) | K::VDistance(a, b, _) | K::PatternMove(a, b, ..) => {
                pt(a);
                pt(b);
            }
            K::PatternTurn(a, b, c, ..) => {
                pt(a);
                pt(b);
                pt(c);
            }
            K::Horizontal(c) | K::Vertical(c) | K::Length(c, _) | K::Radius(c, _) | K::Diameter(c, _) => cv(c),
            K::Parallel(a, b) | K::Perpendicular(a, b) | K::Equal(a, b) | K::Tangent(a, b) | K::Angle(a, b, _) | K::Concentric(a, b) | K::Collinear(a, b) | K::LineDistance(a, b, _) | K::LineCircle(a, b, _) | K::CircleCircle(a, b, _) | K::PatternSize(a, b, _) => {
                cv(a);
                cv(b);
            }
            K::PointOnCurve(p, c) | K::Midpoint(p, c) | K::PointLineDistance(p, c, _) | K::PointCircle(p, c, _) => {
                pt(p);
                cv(c);
            }
            K::Symmetric(p, q, c) => {
                pt(p);
                pt(q);
                cv(c);
            }
        }
    }
    /// The pattern it belongs to.
    pub fn pattern(&self) -> Option<u32> {
        match *self {
            Constraint::PatternTurn(.., id) | Constraint::PatternMove(.., id) | Constraint::PatternSize(.., id) => Some(id),
            _ => None,
        }
    }
}

/// What goes with a dimension besides its value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DimInfo {
    /// d1, d2… or a name of your own: what formulas call it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The formula it follows ("" = just a number).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub expr: String,
    /// Millimetres in the unit the formula was written in.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unit: f64,
    /// A reference dimension: it shows a size and doesn't hold it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub driven: bool,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// Copies that follow what they were made from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub id: u32,
    /// Round a point (else in rows).
    pub turn: bool,
    /// How many, the original included: round the point, or along and across.
    pub n: [usize; 2],
    /// Rows: from one to the next, along and across (mm).
    pub step: [V2; 2],
    /// Round a point: the angle they are spread over, in degrees (360 = evenly all round).
    pub total: f64,
}

/// Text in a sketch. It moves with its corner point; its outlines are cut like any other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SketchText {
    pub p: usize,
    pub spec: crate::text::TextSpec,
    /// The letters' outlines, with the corner at 0, 0.
    #[serde(default)]
    pub shape: Vec<Contour>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "SketchFile")]
pub struct Sketch {
    pub points: Vec<SPoint>,
    pub curves: Vec<Curve>,
    pub constraints: Vec<Constraint>,
    /// Curves used only as references (centre lines etc.): solved, drawn dashed, never cut.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub construction: Vec<usize>,
    /// Where each dimension's text was put, as an offset from what it measures (same order as
    /// `constraints`; missing or None = placed automatically). Only for show.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<Option<V2>>,
    /// Names, formulas and reference marks of dimensions (same order as `constraints`; missing =
    /// nothing special).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dims: Vec<DimInfo>,
    /// The sketch's own zero: a point that never moves in it, which sizes can be taken from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<usize>,
    /// Construction lines drawn as centre lines (long and short dashes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub centerlines: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<SketchText>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<Pattern>,
}

/// A sketch as it is stored, before older meanings are brought up to date.
#[derive(Deserialize)]
struct SketchFile {
    points: Vec<SPoint>,
    curves: Vec<Curve>,
    constraints: Vec<Constraint>,
    #[serde(default)]
    construction: Vec<usize>,
    #[serde(default)]
    labels: Vec<Option<V2>>,
    #[serde(default)]
    dims: Vec<DimInfo>,
    #[serde(default)]
    origin: Option<usize>,
    #[serde(default)]
    centerlines: Vec<usize>,
    #[serde(default)]
    texts: Vec<SketchText>,
    #[serde(default)]
    patterns: Vec<Pattern>,
}

impl From<SketchFile> for Sketch {
    fn from(f: SketchFile) -> Sketch {
        let mut s = Sketch { points: f.points, curves: f.curves, constraints: f.constraints, construction: f.construction, labels: f.labels, dims: f.dims, origin: f.origin, centerlines: f.centerlines, texts: f.texts, patterns: f.patterns };
        if s.indices_ok() {
            s.upgrade_angles();
        }
        s
    }
}

/// What the solver knows about each piece, for colouring the sketch.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SketchState {
    pub converged: bool,
    pub dof: usize,
    /// Per point / per curve: nothing left that can move it.
    pub point_fixed: Vec<bool>,
    pub curve_fixed: Vec<bool>,
    /// Constraint indices that fight each other (empty when solved).
    pub conflicting: Vec<usize>,
    /// Constraint indices that add nothing new.
    pub redundant: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolveReport {
    pub converged: bool,
    pub residual: f64,
    /// Remaining degrees of freedom (0 = fully constrained).
    pub dof: usize,
    pub iterations: usize,
}

impl Sketch {
    /// Every curve, constraint and construction mark points at things that exist (a damaged
    /// file can say otherwise, and the solver would index past the end).
    pub fn indices_ok(&self) -> bool {
        let np = self.points.len();
        let nc = self.curves.len();
        let pt = |i: usize| i < np;
        let cv = |i: usize| i < nc;
        self.curves.iter().all(|c| c.points().iter().all(|&i| pt(i)) && !matches!(c, Curve::Spline { pts, .. } if pts.len() < 2))
            && self.construction.iter().chain(&self.centerlines).all(|&i| cv(i))
            && self.origin.is_none_or(pt)
            && self.texts.iter().all(|t| pt(t.p))
            && self.points.iter().all(|p| p.p.x.is_finite() && p.p.y.is_finite())
            && self.constraints.iter().all(|k| k.points().into_iter().all(pt) && k.curves().into_iter().all(cv))
    }

    pub fn add_point(&mut self, p: V2) -> usize {
        self.points.push(SPoint { p, fixed: false });
        self.points.len() - 1
    }
    /// Reuse an existing point within `tol`, else add one.
    pub fn point_at(&mut self, p: V2, tol: f64) -> usize {
        self.point_apart(p, tol, self.points.len(), &[])
    }
    /// The nearest point within `tol`, else a new one. Points from index `fresh` on belong to the
    /// shape being added and only join when they are the same spot: a tolerance for closing
    /// gaps must not swallow a small shape. Points in `avoid` are the new curve's other points,
    /// which never join each other.
    fn point_apart(&mut self, p: V2, tol: f64, fresh: usize, avoid: &[usize]) -> usize {
        let near = |i: usize, q: &SPoint| !avoid.contains(&i) && q.p.near(p, if i < fresh { tol } else { tol.min(EXACT) });
        let best = self.points.iter().enumerate().filter(|(i, q)| near(*i, q)).min_by(|a, b| a.1.p.dist(p).total_cmp(&b.1.p.dist(p)));
        match best {
            Some((i, _)) => i,
            None => self.add_point(p),
        }
    }
    pub fn add_line(&mut self, a: V2, b: V2, tol: f64) -> usize {
        self.line_apart(a, b, tol, self.points.len())
    }
    pub fn add_circle(&mut self, c: V2, r: f64, tol: f64) -> usize {
        let c = self.point_at(c, tol);
        self.curves.push(Curve::Circle { c, r });
        self.curves.len() - 1
    }
    pub fn add_arc(&mut self, c: V2, a: V2, b: V2, tol: f64) -> usize {
        self.arc_apart(c, a, b, tol, self.points.len())
    }
    fn line_apart(&mut self, a: V2, b: V2, tol: f64, fresh: usize) -> usize {
        let a = self.point_apart(a, tol, fresh, &[]);
        let b = self.point_apart(b, tol, fresh, &[a]);
        self.curves.push(Curve::Line { a, b });
        self.curves.len() - 1
    }
    fn arc_apart(&mut self, c: V2, a: V2, b: V2, tol: f64, fresh: usize) -> usize {
        let a = self.point_apart(a, tol, fresh, &[]);
        let b = self.point_apart(b, tol, fresh, &[a]);
        let c = self.point_apart(c, tol, fresh, &[a, b]);
        self.curves.push(Curve::Arc { c, a, b });
        self.curves.len() - 1
    }

    /// Direction of a line from its start to its end.
    pub(crate) fn dir(&self, ci: usize) -> Option<V2> {
        match self.curves[ci] {
            Curve::Line { a, b } => Some(self.points[b].p - self.points[a].p),
            _ => None,
        }
    }

    /// Two lines where one ends at the point the other starts from. The angle a person sees
    /// there is the supplement of the angle between the lines' directions.
    pub(crate) fn head_to_tail(&self, c1: usize, c2: usize) -> bool {
        let (Curve::Line { a: a1, b: b1 }, Curve::Line { a: a2, b: b2 }) = (&self.curves[c1], &self.curves[c2]) else { return false };
        a1 != a2 && b1 != b2 && (b1 == a2 || a1 == b2)
    }

    /// The angle between two lines in degrees as an Angle dimension measures it: between the
    /// sides seen at a shared corner, else between their directions.
    pub fn angle_between(&self, c1: usize, c2: usize) -> Option<f64> {
        if c1 >= self.curves.len() || c2 >= self.curves.len() {
            return None;
        }
        let (d1, d2) = (self.dir(c1)?, self.dir(c2)?);
        let deg = d1.cross(d2).atan2(d1.dot(d2)).abs().to_degrees();
        Some(if self.head_to_tail(c1, c2) { 180.0 - deg } else { deg })
    }

    /// Angle dimensions used to be measured between the lines' directions. Where a stored value
    /// only makes sense that way, restate it as the angle seen at the corner: same shape.
    fn upgrade_angles(&mut self) {
        for i in 0..self.constraints.len() {
            let Constraint::Angle(a, b, v) = self.constraints[i] else { continue };
            if !self.head_to_tail(a, b) {
                continue;
            }
            let Some(seen) = self.angle_between(a, b) else { continue };
            let want = v.abs().rem_euclid(360.0);
            let want = if want > 180.0 { 360.0 - want } else { want };
            if (180.0 - seen - want).abs() < 0.01 && (seen - want).abs() > 0.01 {
                self.constraints[i] = Constraint::Angle(a, b, 180.0 - want);
            }
        }
    }

    /// Shared point of two curves (end/start points only).
    fn shared(&self, c1: usize, c2: usize) -> Option<usize> {
        let ((a, b), (c, d)) = (self.ends_of(c1)?, self.ends_of(c2)?);
        [a, b].into_iter().find(|p| *p == c || *p == d)
    }

    /// Solve all constraints. `drag` pulls a point toward a target (for interactive drags) as
    /// far as the constraints allow. A sketch that can't be solved is left as it was.
    pub fn solve(&mut self, drag: Option<(usize, V2)>) -> SolveReport {
        let r = crate::sketch_engine::solve(self, drag);
        self.refresh_driven();
        r
    }

    /// Degrees of freedom left (0 = fully constrained).
    pub fn dof(&self) -> usize {
        crate::sketch_engine::dof(self)
    }

    /// Degrees of freedom, what can no longer move, and which constraints are in the way.
    pub fn state(&self) -> SketchState {
        crate::sketch_engine::state(self)
    }

    /// Contours for cutting: curves chained into loops/paths through shared points.
    pub fn contours(&self) -> Vec<Contour> {
        let mut out = vec![];
        let mut used = vec![false; self.curves.len()];
        for &c in &self.construction {
            if c < used.len() {
                used[c] = true;
            }
        }
        // Circles, ellipses and closed splines are their own loops.
        for (i, c) in self.curves.iter().enumerate() {
            if c.is_loop() && !used[i] {
                out.push(match *c {
                    Curve::Circle { c, r } => Contour::circle(self.points[c].p, r),
                    _ => self.free_path(i),
                });
                used[i] = true;
            }
        }
        // Each piece is (start point, end point, its vertices without the last).
        let piece = |i: usize, rev: bool| -> (usize, usize, Vec<Vertex>) {
            let (a, b) = self.ends_of(i).unwrap_or((0, 0));
            let mut path = match self.curves[i] {
                Curve::Arc { c, .. } => {
                    let pc = self.points[c].p;
                    let mut sweep = (self.points[b].p - pc).angle() - (self.points[a].p - pc).angle();
                    while sweep <= 1e-9 {
                        sweep += TAU;
                    }
                    Contour::new(vec![Vertex { p: self.points[a].p, b: (sweep / 4.0).tan() }, Vertex { p: self.points[b].p, b: 0.0 }], false)
                }
                Curve::Spline { .. } => self.free_path(i),
                _ => Contour::line(self.points[a].p, self.points[b].p),
            };
            if rev {
                path.reverse();
            }
            path.verts.pop();
            if rev { (b, a, path.verts) } else { (a, b, path.verts) }
        };
        let ends = |i: usize| -> (usize, usize) { self.ends_of(i).unwrap_or((0, 0)) };
        // Points used by 1 or 3+ curves end chains; start from those so open paths come out whole.
        let mut degree = vec![0usize; self.points.len()];
        for (i, _) in self.curves.iter().enumerate().filter(|(i, _)| !used[*i]) {
            let (a, b) = ends(i);
            degree[a] += 1;
            degree[b] += 1;
        }
        let mut order: Vec<usize> = (0..self.curves.len()).filter(|i| !used[*i]).collect();
        order.sort_by_key(|&i| {
            let (a, b) = ends(i);
            if degree[a] != 2 || degree[b] != 2 { 0 } else { 1 }
        });
        for start in order {
            if used[start] {
                continue;
            }
            used[start] = true;
            let (a, b) = ends(start);
            let rev0 = degree[b] != 2 && degree[a] == 2;
            let (s0, mut cur, mut verts) = piece(start, rev0);
            let mut closed = false;
            loop {
                if cur == s0 {
                    closed = true;
                    break;
                }
                let next = (0..self.curves.len()).find(|&j| !used[j] && {
                    let (x, y) = ends(j);
                    x == cur || y == cur
                });
                let Some(j) = next else { break };
                used[j] = true;
                let (x, _) = ends(j);
                let (_, e, more) = piece(j, x != cur);
                verts.extend(more);
                cur = e;
            }
            if !closed {
                verts.push(Vertex { p: self.points[cur].p, b: 0.0 });
            }
            let _ = (a, b);
            let mut c = Contour::new(verts, closed);
            c.cleanup(1e-9);
            if c.verts.len() >= 2 {
                out.push(c);
            }
        }
        for t in &self.texts {
            let xf = crate::geom::Xform::translate(self.points[t.p].p);
            out.extend(t.shape.iter().map(|c| c.transformed(&xf)));
        }
        out
    }

    /// An ellipse or spline as the run of arcs that gets cut.
    pub fn free_path(&self, ci: usize) -> Contour {
        crate::sketch_engine::free_path(self, ci)
    }

    /// Turn existing contours into a sketch (each vertex becomes a point, each segment a line or
    /// arc), adding horizontal/vertical constraints to axis-aligned lines and tangency where
    /// segments meet smoothly.
    pub fn from_contours(cs: &[Contour]) -> Sketch {
        let mut s = Sketch::default();
        s.append_contours(cs, 1e-6);
        s
    }

    /// Add contours to this sketch, merging end points within `tol` with existing points.
    pub fn append_contours(&mut self, cs: &[Contour], tol: f64) {
        let s = self;
        for c in cs {
            let segs = whole_arcs(c);
            // Arcs all the way round one centre are a circle.
            if c.closed
                && let [crate::geom::Seg::Arc { c: ctr, r, sweep, .. }] = segs[..]
                && (sweep.abs() - TAU).abs() < 1e-6
            {
                s.add_circle(ctr, r, tol);
                continue;
            }
            let mut ids = vec![];
            let fresh = s.points.len();
            for &seg in &segs {
                let id = match seg {
                    crate::geom::Seg::Line { a, b } => s.line_apart(a, b, tol, fresh),
                    crate::geom::Seg::Arc { a, b, c: ctr, sweep, .. } => {
                        if sweep > 0.0 {
                            s.arc_apart(ctr, a, b, tol, fresh)
                        } else {
                            s.arc_apart(ctr, b, a, tol, fresh)
                        }
                    }
                };
                ids.push(id);
            }
            // An open path drawn back to where it began closes, if it is big enough to be one.
            if !c.closed
                && ids.len() >= 3
                && let (Some(first), Some(last)) = (c.verts.first(), c.verts.last())
                && first.p.near(last.p, tol)
                && c.segs().map(|g| match g { crate::geom::Seg::Line { a, b } => a.dist(b), crate::geom::Seg::Arc { r, sweep, .. } => r * sweep.abs() }).sum::<f64>() > 4.0 * tol
                && let (Some(a), Some(b)) = (s.point_index(fresh, first.p), s.point_index(fresh, last.p))
                && a != b
            {
                s.rejoin(a, b);
            }
            s.auto_constraints(&ids, c.closed);
            s.match_corners(&ids, &segs, c.closed);
        }
    }

    /// Rounded corners of one outline that came in with the same radius stay the same.
    fn match_corners(&mut self, ids: &[usize], segs: &[crate::geom::Seg], closed: bool) {
        use crate::geom::Seg;
        let n = segs.len();
        let line = |i: Option<usize>| i.is_some_and(|i| matches!(segs[i], Seg::Line { .. }));
        let mut firsts: Vec<(f64, usize)> = vec![];
        for (i, g) in segs.iter().enumerate() {
            let (Seg::Arc { r, sweep, .. }, id) = (g, ids[i]) else { continue };
            let before = if i > 0 { Some(i - 1) } else { closed.then(|| n - 1) };
            let after = if i + 1 < n { Some(i + 1) } else { closed.then_some(0) };
            // A half turn joins two parallel lines (a slot's end): its size follows from them.
            if sweep.abs() > std::f64::consts::PI - 0.02 || !line(before) || !line(after) {
                continue;
            }
            match firsts.iter().find(|(q, _)| (q - r).abs() < 1e-4) {
                Some(&(_, first)) => self.constraints.push(Constraint::Equal(first, id)),
                None => firsts.push((*r, id)),
            }
        }
    }

    /// A point from index `from` on at exactly `p`.
    fn point_index(&self, from: usize, p: V2) -> Option<usize> {
        (from..self.points.len()).find(|&i| self.points[i].p.near(p, EXACT))
    }

    /// Make every use of point `drop` use `keep` instead, and remove `drop`.
    fn rejoin(&mut self, keep: usize, drop: usize) {
        let swap = |i: &mut usize| {
            if *i == drop {
                *i = keep;
            }
        };
        self.swap_points(&swap);
        self.remove_point(drop);
    }

    /// Join two points into one, so curves that met there chain into one outline. A fixed point
    /// stays put. What the join makes meaningless (a distance from a point to itself) goes.
    pub fn merge_points(&mut self, p: usize, q: usize) -> Result<usize, String> {
        if p >= self.points.len() || q >= self.points.len() {
            return Err("no such point".into());
        }
        if p == q {
            return Ok(p);
        }
        let (keep, drop) = if self.points[q].fixed && !self.points[p].fixed { (q, p) } else { (p, q) };
        // The two ends of a spline can meet: that closes it.
        if let Some(c) = self.curves.iter_mut().find(|c| matches!(c, Curve::Spline { pts, closed: false } if pts.len() > 3 && pts.contains(&keep) && pts.contains(&drop)))
            && let Curve::Spline { pts, closed } = c
            && (pts.first() == Some(&keep) && pts.last() == Some(&drop) || pts.first() == Some(&drop) && pts.last() == Some(&keep))
        {
            pts.retain(|&p| p != drop);
            *closed = true;
        }
        if self.curves.iter().any(|c| c.points().contains(&keep) && c.points().contains(&drop)) {
            return Err("those two points belong to one curve: joining them would flatten it".into());
        }
        let angles = self.angle_sides();
        self.swap_points(&|i: &mut usize| {
            if *i == drop {
                *i = keep;
            }
        });
        let fits: Vec<bool> = self.constraints.iter().map(|k| match *k {
            Constraint::Coincident(a, b) | Constraint::Distance(a, b, _) | Constraint::HDistance(a, b, _) | Constraint::VDistance(a, b, _) | Constraint::Symmetric(a, b, _) | Constraint::PatternMove(a, b, ..) | Constraint::PatternTurn(a, b, ..) => a != b,
            Constraint::PointOnCurve(p, c) | Constraint::Midpoint(p, c) | Constraint::PointLineDistance(p, c, _) | Constraint::PointCircle(p, c, _) => !self.curves[c].points().contains(&p),
            _ => true,
        }).collect();
        self.keep_only(&fits);
        self.restate_angles(angles);
        self.remove_point(drop);
        Ok(if keep > drop { keep - 1 } else { keep })
    }

    /// How each Angle dimension's lines meet, to notice when an edit changes it.
    fn angle_sides(&self) -> Vec<(usize, bool)> {
        self.constraints.iter().enumerate().filter_map(|(i, k)| if let Constraint::Angle(a, b, _) = *k { Some((i, self.head_to_tail(a, b))) } else { None }).collect()
    }

    /// Lines that stopped or started meeting head to tail now show the other angle: restate the
    /// dimension so the shape stays put. Call before anything shifts constraint indices.
    fn restate_angles(&mut self, before: Vec<(usize, bool)>) {
        // Indices shift when constraints were dropped, so match the angles up in order.
        let now: Vec<usize> = self.constraints.iter().enumerate().filter(|(_, k)| k.is_angle()).map(|(i, _)| i).collect();
        if now.len() != before.len() {
            return;
        }
        for (i, (_, was)) in now.into_iter().zip(before) {
            let Constraint::Angle(a, b, v) = self.constraints[i] else { continue };
            if self.head_to_tail(a, b) != was {
                self.constraints[i] = Constraint::Angle(a, b, 180.0 - v);
            }
        }
    }

    /// A curve as plain segments (a circle is two half arcs), for intersecting.
    pub fn curve_segs(&self, ci: usize) -> Vec<crate::geom::Seg> {
        use crate::geom::Seg;
        let pt = |i: usize| self.points[i].p;
        match self.curves[ci] {
            Curve::Line { a, b } => vec![Seg::Line { a: pt(a), b: pt(b) }],
            Curve::Arc { c, a, b } => {
                let (pc, pa, pb) = (pt(c), pt(a), pt(b));
                let start = (pa - pc).angle();
                let mut sweep = (pb - pc).angle() - start;
                while sweep <= 1e-9 {
                    sweep += TAU;
                }
                vec![Seg::Arc { a: pa, b: pb, c: pc, r: pa.dist(pc), start, sweep }]
            }
            Curve::Circle { c, r } => {
                let pc = pt(c);
                vec![
                    Seg::Arc { a: pc + v2(r, 0.0), b: pc - v2(r, 0.0), c: pc, r, start: 0.0, sweep: PI },
                    Seg::Arc { a: pc - v2(r, 0.0), b: pc + v2(r, 0.0), c: pc, r, start: PI, sweep: PI },
                ]
            }
            Curve::Ellipse { .. } | Curve::Spline { .. } => self.free_path(ci).segs().collect(),
        }
    }

    /// Where `q` sits along curve `ci`, 0..1 (lines: from a; arcs: CCW from a; circles: angle / 2π).
    fn curve_param(&self, ci: usize, q: V2) -> f64 {
        let pt = |i: usize| self.points[i].p;
        match self.curves[ci] {
            Curve::Line { a, b } => {
                let d = pt(b) - pt(a);
                d.dot(q - pt(a)) / d.dot(d).max(1e-18)
            }
            Curve::Arc { c, a, b } => {
                let (pc, pa, pb) = (pt(c), pt(a), pt(b));
                let start = (pa - pc).angle();
                let mut sweep = (pb - pc).angle() - start;
                while sweep <= 1e-9 {
                    sweep += TAU;
                }
                let ang = ((q - pc).angle() - start).rem_euclid(TAU);
                if ang <= sweep + 1e-12 {
                    ang / sweep
                } else if ang - sweep < TAU - ang {
                    // Past the end: beyond 1.
                    1.0 + (ang - sweep) / sweep
                } else {
                    // Before the start: below 0.
                    -(TAU - ang) / sweep
                }
            }
            Curve::Circle { c, .. } => ((q - pt(c)).angle().rem_euclid(TAU)) / TAU,
            Curve::Ellipse { .. } | Curve::Spline { .. } => {
                let path = self.free_path(ci);
                path.closest(q).map_or(0.0, |(i, t, _)| (i as f64 + t) / path.seg_count().max(1) as f64)
            }
        }
    }

    /// Distance from `w` to curve `ci`.
    pub fn curve_distance(&self, ci: usize, w: V2) -> f64 {
        self.curve_segs(ci).iter().map(|s| s.closest(w).1).fold(f64::INFINITY, f64::min)
    }

    /// Where a curve can be cut: crossings with other curves and other curves' end points lying on
    /// it. (param, position, existing point to reuse, curve that crosses here).
    fn cut_points(&self, ci: usize) -> Vec<(f64, V2, Option<usize>, Option<usize>)> {
        let mine = self.curve_segs(ci);
        let theirs: Vec<Vec<crate::geom::Seg>> = (0..self.curves.len()).map(|c| if c == ci { vec![] } else { self.curve_segs(c) }).collect();
        let own: Vec<usize> = self.curves[ci].points();
        let mut out: Vec<(f64, V2, Option<usize>, Option<usize>)> = vec![];
        let tol = 1e-6 * self.points.iter().map(|p| p.p.x.abs().max(p.p.y.abs())).fold(1.0, f64::max);
        let same = tol.max(TOUCH);
        for oj in 0..self.curves.len() {
            if oj == ci {
                continue;
            }
            // End points of the other curve lying on this one (T-junctions, corners).
            for &pi in self.curves[oj].points().iter() {
                if matches!(self.curves[oj], Curve::Arc { c, .. } | Curve::Circle { c, .. } | Curve::Ellipse { c, .. } if c == pi) {
                    continue;
                }
                if own.contains(&pi) {
                    continue;
                }
                let q = self.points[pi].p;
                if self.curve_distance(ci, q) < tol.max(1e-6) {
                    // One cut per spot, and a real point there beats a bare crossing.
                    let cut = (self.curve_param(ci, q), q, Some(pi), None);
                    match out.iter_mut().find(|o| o.1.near(q, same)) {
                        Some(o) if o.2.is_none() => *o = cut,
                        Some(_) => {}
                        None => out.push(cut),
                    }
                }
            }
            for sa in &mine {
                for sb in &theirs[oj] {
                    for (ta, _) in crate::geom::seg_intersections(sa, sb) {
                        let q = sa.at(ta);
                        if out.iter().any(|o| o.1.near(q, same)) {
                            continue;
                        }
                        out.push((self.curve_param(ci, q), q, None, Some(oj)));
                    }
                }
            }
        }
        out
    }

    /// The piece of curve `ci` that a trim at `w` would remove, as points for a preview.
    pub fn trim_preview(&self, w: V2, tol: f64) -> Option<Vec<V2>> {
        let (ci, lo, hi) = self.trim_span(w, tol)?;
        // A circle touched in one place can't be trimmed, so there is nothing to show.
        if self.curves[ci].is_loop() && lo == hi {
            return None;
        }
        if self.curves[ci].is_free() {
            let path = self.free_path(ci);
            let n = path.seg_count() as f64;
            if lo <= 1e-7 && hi >= 1.0 - 1e-7 {
                return Some(path.flatten(0.02));
            }
            return Some(path.sub_path(lo * n, if hi <= lo { (hi + 1.0) * n } else { hi * n }).flatten(0.02));
        }
        let segs = self.curve_segs(ci);
        let mut pts = vec![];
        let n = 48;
        match self.curves[ci] {
            Curve::Circle { c, r } => {
                let pc = self.points[c].p;
                let (a0, mut a1) = (lo * TAU, hi * TAU);
                if a1 <= a0 {
                    a1 += TAU;
                }
                for k in 0..=n {
                    pts.push(pc + V2::from_angle(a0 + (a1 - a0) * k as f64 / n as f64) * r);
                }
            }
            _ => {
                let s = segs[0];
                for k in 0..=n {
                    pts.push(s.at(lo + (hi - lo) * k as f64 / n as f64));
                }
            }
        }
        Some(pts)
    }

    /// Which curve a click at `w` trims, and the removed span (lo, hi) in its parameter.
    fn trim_span(&self, w: V2, tol: f64) -> Option<(usize, f64, f64)> {
        let ci = (0..self.curves.len()).map(|i| (i, self.curve_distance(i, w))).filter(|x| x.1 <= tol).min_by(|a, b| a.1.total_cmp(&b.1))?.0;
        let tc = self.curve_param(ci, w);
        let mut ts: Vec<f64> = self.cut_points(ci).into_iter().map(|c| c.0).collect();
        ts.sort_by(|a, b| a.total_cmp(b));
        let eps = 1e-7;
        if self.curves[ci].is_loop() {
            if ts.is_empty() {
                return Some((ci, 0.0, 1.0));
            }
            let lo = ts.iter().copied().filter(|t| *t < tc).fold(f64::NAN, f64::max);
            let lo = if lo.is_nan() { *ts.last().unwrap() } else { lo };
            let hi = ts.iter().copied().find(|t| *t > tc).unwrap_or(ts[0]);
            return Some((ci, lo, hi));
        }
        let lo = ts.iter().copied().filter(|t| *t > eps && *t < tc).fold(0.0, f64::max);
        let hi = ts.iter().copied().filter(|t| *t < 1.0 - eps && *t > tc).fold(1.0, f64::min);
        Some((ci, lo, hi))
    }

    /// Trim the piece of a curve under `w`: it's cut back to the nearest crossing (or end of
    /// another curve) on either side. New ends stay attached to what crossed them.
    pub fn trim_at(&mut self, w: V2, tol: f64) -> Result<String, String> {
        let (ci, lo, hi) = self.trim_span(w, tol).ok_or("click on a sketch curve")?;
        let cuts = self.cut_points(ci);
        let eps = 1e-7;
        // The point at parameter t: reuse an existing end point there, or make one and tie it to
        // the curve that crosses it.
        let mut new_pts: Vec<usize> = vec![];
        let mut point_at = |s: &mut Sketch, t: f64| -> usize {
            let c = cuts.iter().min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())).copied();
            match c {
                Some((_, _, Some(pi), _)) => pi,
                Some((_, q, None, cutter)) => {
                    let pi = s.add_point(q);
                    if let Some(oc) = cutter {
                        s.constraints.push(Constraint::PointOnCurve(pi, oc));
                    }
                    new_pts.push(pi);
                    pi
                }
                None => unreachable!(),
            }
        };
        let old_pts = self.curves[ci].points();
        let round = self.curves[ci].is_loop();
        let full = round && cuts.len() < 2 || !round && lo <= eps && hi >= 1.0 - eps;
        let msg = if full {
            if round && cuts.len() == 1 {
                return Err(format!("{} needs two crossings to trim a piece out", if self.curves[ci].name() == "ellipse" { "an ellipse" } else { "a circle" }));
            }
            self.remove_curve(ci);
            "Removed the curve (nothing crosses it there)".to_string()
        } else if self.curves[ci].is_free() {
            self.trim_free(ci, lo, hi);
            "Trimmed. What's left of the curve is now smooth arcs".to_string()
        } else {
            // Where each tangency on this curve touches, while the curve is still whole.
            let touches: Vec<(Constraint, Option<V2>)> = self.constraints.iter().filter(|k| matches!(k, Constraint::Tangent(x, y) if *x == ci || *y == ci)).map(|&k| (k, self.touch_point(k))).collect();
            let angles = self.angle_sides();
            let mut piece2 = None;
            // Constraints that would fight the shorter curve go; H/V stay.
            let keep: Vec<bool> = self.constraints.iter().map(|k| !matches!(k, Constraint::Length(c, _) | Constraint::Equal(c, _) | Constraint::Midpoint(_, c) if *c == ci) && !matches!(k, Constraint::Equal(_, c) if *c == ci)).collect();
            self.keep_only(&keep);
            match self.curves[ci] {
                Curve::Line { a, b } => {
                    if lo <= eps {
                        let ph = point_at(self, hi);
                        self.curves[ci] = Curve::Line { a: ph, b };
                    } else if hi >= 1.0 - eps {
                        let pl = point_at(self, lo);
                        self.curves[ci] = Curve::Line { a, b: pl };
                    } else {
                        let pl = point_at(self, lo);
                        let ph = point_at(self, hi);
                        self.curves[ci] = Curve::Line { a, b: pl };
                        self.curves.push(Curve::Line { a: ph, b });
                        let n = self.curves.len() - 1;
                        piece2 = Some(n);
                        let copies: Vec<Constraint> = self
                            .constraints
                            .iter()
                            .filter_map(|k| match *k {
                                Constraint::Horizontal(c) if c == ci => Some(Constraint::Horizontal(n)),
                                Constraint::Vertical(c) if c == ci => Some(Constraint::Vertical(n)),
                                _ => None,
                            })
                            .collect();
                        self.constraints.extend(copies);
                        // Keep the two halves on one line.
                        self.constraints.push(Constraint::PointOnCurve(ph, ci));
                        self.constraints.push(Constraint::PointOnCurve(b, ci));
                        if self.construction.contains(&ci) {
                            self.construction.push(n);
                        }
                    }
                }
                Curve::Arc { c, a, b } => {
                    if lo <= eps {
                        let ph = point_at(self, hi);
                        self.curves[ci] = Curve::Arc { c, a: ph, b };
                    } else if hi >= 1.0 - eps {
                        let pl = point_at(self, lo);
                        self.curves[ci] = Curve::Arc { c, a, b: pl };
                    } else {
                        let pl = point_at(self, lo);
                        let ph = point_at(self, hi);
                        self.curves[ci] = Curve::Arc { c, a, b: pl };
                        self.curves.push(Curve::Arc { c, a: ph, b });
                        let n = self.curves.len() - 1;
                        piece2 = Some(n);
                        if self.construction.contains(&ci) {
                            self.construction.push(n);
                        }
                    }
                }
                Curve::Circle { c, .. } => {
                    // What's left runs counter-clockwise from the far cut round to the near one.
                    let ph = point_at(self, hi);
                    let pl = point_at(self, lo);
                    self.curves[ci] = Curve::Arc { c, a: ph, b: pl };
                }
                Curve::Ellipse { .. } | Curve::Spline { .. } => unreachable!("trimmed above"),
            }
            self.restate_angles(angles);
            self.keep_tangents(ci, piece2, &touches);
            "Trimmed".to_string()
        };
        // Ends that nothing uses any more go away.
        // A point only tied onto a curve goes with it; one that is dimensioned, or marks a
        // midpoint and the like, stays.
        let held = |s: &Sketch, p: usize| s.points[p].fixed || s.texts.iter().any(|t| t.p == p) || s.constraints.iter().any(|k| !matches!(k, Constraint::PointOnCurve(..)) && k.points().contains(&p));
        let mut dead: Vec<usize> = old_pts.into_iter().filter(|&p| p < self.points.len() && !self.curves.iter().any(|c| c.points().contains(&p)) && !held(self, p)).collect();
        dead.sort_unstable_by(|a, b| b.cmp(a));
        dead.dedup();
        for p in dead {
            self.remove_point(p);
        }
        self.solve(None);
        Ok(msg)
    }

    /// Where a tangency touches: the shared end, else the spot on the two curves' supports.
    fn touch_point(&self, k: Constraint) -> Option<V2> {
        let Constraint::Tangent(c1, c2) = k else { return None };
        if let Some(p) = self.shared(c1, c2) {
            return Some(self.points[p].p);
        }
        let round = |ci: usize| match self.curves[ci] {
            Curve::Circle { c, r } => Some((self.points[c].p, r)),
            Curve::Arc { c, a, .. } => Some((self.points[c].p, self.points[c].p.dist(self.points[a].p))),
            _ => None,
        };
        if self.curves[c1].is_free() || self.curves[c2].is_free() {
            return None;
        }
        match (round(c1), round(c2)) {
            (Some((a, r1)), Some((b, r2))) => {
                // From outside the spot is toward the other centre; from inside, past the smaller.
                let d = (b - a).norm();
                Some(if a.dist(b) >= r1.max(r2) || r1 >= r2 { a + d * r1 } else { a - d * r1 })
            }
            (Some((c, _)), None) | (None, Some((c, _))) => {
                let line = if round(c1).is_some() { c2 } else { c1 };
                let Curve::Line { a, .. } = self.curves[line] else { return None };
                let d = self.dir(line)?.norm();
                Some(self.points[a].p + d * d.dot(c - self.points[a].p))
            }
            (None, None) => None,
        }
    }

    /// After curve `ci` was shortened (and maybe split, the rest being `rest`), keep each
    /// tangency on whichever piece still reaches the spot where it touched.
    fn keep_tangents(&mut self, ci: usize, rest: Option<usize>, touches: &[(Constraint, Option<V2>)]) {
        for &(old, touch) in touches {
            let Some(at) = self.constraints.iter().position(|&k| k == old) else { continue };
            let Constraint::Tangent(x, y) = old else { continue };
            let other = if x == ci { y } else { x };
            let piece = touch.and_then(|t| [Some(ci), rest].into_iter().flatten().find(|&c| self.curve_distance(c, t) < TOUCH));
            match piece {
                Some(c) => self.constraints[at] = Constraint::Tangent(c, other),
                None => self.take_out(at),
            }
        }
    }

    /// Add freshly drawn contours: like `append_contours`, but lines drawn within a few degrees of
    /// level or plumb get a Horizontal/Vertical constraint (and are straightened by the solve).
    pub fn append_drawn(&mut self, cs: &[Contour], tol: f64, snap_deg: f64) -> Vec<usize> {
        let (points, before) = (self.points.len(), self.curves.len());
        self.append_contours(cs, tol);
        self.attach_new(points, before);
        let lim = snap_deg.to_radians().tan();
        for i in before..self.curves.len() {
            if let Curve::Line { a, b } = self.curves[i] {
                let has = self.constraints.iter().any(|k| matches!(k, Constraint::Horizontal(c) | Constraint::Vertical(c) if *c == i));
                if has {
                    continue;
                }
                let d = self.points[b].p - self.points[a].p;
                if d.len() < 1e-6 {
                    continue;
                }
                // Drawn between two points that were already there: leave it at their angle.
                if a < points && b < points && d.x.abs().min(d.y.abs()) > 1e-6 {
                    continue;
                }
                if d.y.abs() <= d.x.abs() * lim {
                    self.constraints.push(Constraint::Horizontal(i));
                } else if d.x.abs() <= d.y.abs() * lim {
                    self.constraints.push(Constraint::Vertical(i));
                }
            }
        }
        if self.curves.len() > before {
            self.solve(None);
        }
        (before..self.curves.len()).collect()
    }

    /// Round the corner at point `pi` where two lines meet with an arc of radius `r`. The lines are
    /// trimmed back, the arc is tangent to both and carries a radius dimension. Returns the arc.
    pub fn fillet_point(&mut self, pi: usize, r: f64) -> Result<usize, String> {
        if r <= 0.0 {
            return Err("radius must be more than zero".into());
        }
        // Reference lines ending here (left by an earlier corner) aren't part of the corner,
        // unless the corner is made of reference lines.
        let at = |construction: bool| -> Vec<usize> { (0..self.curves.len()).filter(|i| self.construction.contains(i) == construction && matches!(self.curves[*i], Curve::Line { a, b } if a == pi || b == pi)).collect() };
        let mut lines = at(false);
        if lines.is_empty() {
            lines = at(true);
        }
        let others = self.curves.iter().enumerate().filter(|(i, c)| !self.construction.contains(i) && !matches!(c, Curve::Line { .. }) && c.points().contains(&pi)).count();
        if lines.len() != 2 || others > 0 {
            return Err("pick a corner where exactly two lines meet".into());
        }
        let far = |ci: usize| match self.curves[ci] {
            Curve::Line { a, b } if a == pi => b,
            Curve::Line { a, .. } => a,
            _ => unreachable!(),
        };
        let p = self.points[pi].p;
        let (q1, q2) = (self.points[far(lines[0])].p, self.points[far(lines[1])].p);
        let (u1, u2) = ((q1 - p).norm(), (q2 - p).norm());
        let theta = u1.cross(u2).atan2(u1.dot(u2)).abs();
        if theta < 1e-3 || (PI - theta) < 1e-3 {
            return Err("the lines are straight through: nothing to round".into());
        }
        let t = r / (theta / 2.0).tan();
        if t > (q1 - p).len() - 1e-6 || t > (q2 - p).len() - 1e-6 {
            return Err("radius too big for these lines".into());
        }
        let t1 = p + u1 * t;
        let t2 = p + u2 * t;
        let bis = (u1 + u2).norm();
        let c = p + bis * (r / (theta / 2.0).sin());
        // What the person dimensioned means the sharp corner, not the shortened sides. Where
        // anything refers to the corner or to a side's size, the corner stays as a reference
        // point and the size moves to a reference line that still runs all the way to it.
        let sized = |k: &Constraint, l: usize| matches!(*k, Constraint::Length(c, _) | Constraint::Radius(c, _) | Constraint::Midpoint(_, c) if c == l) || matches!(*k, Constraint::Equal(a, b) if a == l || b == l);
        let refs: Vec<usize> = lines.iter().copied().filter(|&l| self.constraints.iter().any(|k| sized(k, l))).collect();
        let keep_corner = !refs.is_empty()
            || self.points[pi].fixed
            || self.constraints.iter().any(|k| k.points().contains(&pi))
            || self.curves.iter().enumerate().any(|(i, c)| !lines.contains(&i) && c.points().contains(&pi));
        let angles = self.angle_sides();
        let (i1, i2, ic) = (self.add_point(t1), self.add_point(t2), self.add_point(c));
        for (li, ni) in [(lines[0], i1), (lines[1], i2)] {
            let whole = self.curves[li].clone();
            if let Curve::Line { a, b } = &mut self.curves[li] {
                if *a == pi {
                    *a = ni;
                } else {
                    *b = ni;
                }
            }
            if refs.contains(&li) {
                self.curves.push(whole);
                let r = self.curves.len() - 1;
                self.construction.push(r);
                for k in &mut self.constraints {
                    *k = match *k {
                        Constraint::Length(c, v) | Constraint::Radius(c, v) if c == li => Constraint::Length(r, v),
                        Constraint::Midpoint(p, c) if c == li => Constraint::Midpoint(p, r),
                        Constraint::Equal(a, b) if a == li => Constraint::Equal(r, b),
                        Constraint::Equal(a, b) if b == li => Constraint::Equal(a, r),
                        k => k,
                    };
                }
                self.constraints.push(Constraint::PointOnCurve(ni, r));
            } else if keep_corner {
                self.constraints.push(Constraint::PointOnCurve(pi, li));
            }
        }
        self.restate_angles(angles);
        let arc = if (t1 - c).cross(t2 - c) > 0.0 { Curve::Arc { c: ic, a: i1, b: i2 } } else { Curve::Arc { c: ic, a: i2, b: i1 } };
        self.curves.push(arc);
        let ai = self.curves.len() - 1;
        self.constraints.push(Constraint::Tangent(lines[0], ai));
        self.constraints.push(Constraint::Tangent(lines[1], ai));
        self.constraints.push(Constraint::Radius(ai, r));
        if !keep_corner {
            self.remove_point(pi);
        }
        self.solve(None);
        Ok(ai)
    }

    /// Mirror curves across a line. Mirrored points are tied with Symmetric constraints (points on
    /// the line are shared), circles get Equal radius. Returns the new curves.
    pub fn mirror(&mut self, curves: &[usize], axis: usize) -> Result<Vec<usize>, String> {
        let Some(Curve::Line { a: la, b: lb }) = self.curves.get(axis).cloned() else { return Err("pick a line to mirror across".into()) };
        let (p0, p1) = (self.points[la].p, self.points[lb].p);
        let d = (p1 - p0).norm();
        if (p1 - p0).len() < 1e-9 {
            return Err("the mirror line has no length".into());
        }
        let refl = |q: V2| {
            let v = q - p0;
            let along = d * v.dot(d);
            p0 + along * 2.0 - v
        };
        let mut map: std::collections::HashMap<usize, usize> = Default::default();
        let mut out = vec![];
        let tol = 1e-6 * (p1 - p0).len().max(1.0);
        let mut mp = |s: &mut Sketch, pi: usize| -> usize {
            if let Some(&m) = map.get(&pi) {
                return m;
            }
            let q = s.points[pi].p;
            let on_axis = pi == la || pi == lb || d.cross(q - p0).abs() < tol;
            let m = if on_axis {
                pi
            } else {
                let m = s.add_point(refl(q));
                s.constraints.push(Constraint::Symmetric(pi, m, axis));
                m
            };
            map.insert(pi, m);
            m
        };
        for &ci in curves {
            if ci == axis || ci >= self.curves.len() {
                continue;
            }
            let nc = match self.curves[ci].clone() {
                Curve::Line { a, b } => Curve::Line { a: mp(self, a), b: mp(self, b) },
                // Mirroring flips the turning direction: swap the ends to stay counter-clockwise.
                Curve::Arc { c, a, b } => Curve::Arc { c: mp(self, c), a: mp(self, b), b: mp(self, a) },
                Curve::Circle { c, r } => Curve::Circle { c: mp(self, c), r },
                Curve::Ellipse { c, m, r } => Curve::Ellipse { c: mp(self, c), m: mp(self, m), r },
                Curve::Spline { pts, closed } => Curve::Spline { pts: pts.into_iter().map(|p| mp(self, p)).collect(), closed },
            };
            let sized = matches!(nc, Curve::Circle { .. } | Curve::Ellipse { .. });
            self.curves.push(nc);
            let ni = self.curves.len() - 1;
            if sized {
                self.constraints.push(Constraint::Equal(ci, ni));
            }
            if self.construction.contains(&ci) {
                self.construction.push(ni);
            }
            out.push(ni);
        }
        if out.is_empty() {
            return Err("select the curves to mirror and then the mirror line".into());
        }
        self.solve(None);
        Ok(out)
    }

    /// Offset curves by `d` (positive = outward for closed loops, left of travel for open
    /// chains). Circles stay circles around the same centre. Returns the new curves.
    pub fn offset_curves(&mut self, curves: &[usize], d: f64) -> Result<Vec<usize>, String> {
        if d.abs() < 1e-9 {
            return Err("distance must not be zero".into());
        }
        let before = self.curves.len();
        let mut rest = vec![];
        for &ci in curves {
            match self.curves.get(ci).cloned() {
                Some(Curve::Circle { c, r }) => {
                    let nr = r + d;
                    if nr <= 1e-6 {
                        return Err("the offset swallows the circle".into());
                    }
                    self.curves.push(Curve::Circle { c, r: nr });
                }
                Some(_) => rest.push(ci),
                None => {}
            }
        }
        if !rest.is_empty() {
            // Chain just the chosen curves into contours and offset those.
            let mut tmp = self.clone();
            tmp.construction = (0..tmp.curves.len()).filter(|i| !rest.contains(i)).collect();
            tmp.texts.clear();
            let mut new_cs = vec![];
            for c in tmp.contours() {
                // Closed: + is outward. Open: + is to the left of the chain's direction (as the
                // Offset button says).
                let off = if c.closed { crate::geom::offset_outward(&c, d) } else { crate::geom::offset(&c, d) };
                new_cs.extend(off);
            }
            if new_cs.is_empty() {
                return Err("nothing left after the offset (distance too big?)".into());
            }
            self.append_contours(&new_cs, 1e-6);
        }
        if self.curves.len() == before {
            return Err("select lines, arcs or circles to offset".into());
        }
        self.solve(None);
        Ok((before..self.curves.len()).collect())
    }

    /// Add obvious constraints between consecutive curves `ids` (H/V lines, smooth tangency).
    pub fn auto_constraints(&mut self, ids: &[usize], closed: bool) {
        for &i in ids {
            if let Curve::Line { a, b } = self.curves[i] {
                let d = self.points[b].p - self.points[a].p;
                if d.len() > 1e-6 {
                    if d.y.abs() < 1e-6 * d.len().max(1.0) {
                        self.constraints.push(Constraint::Horizontal(i));
                    } else if d.x.abs() < 1e-6 * d.len().max(1.0) {
                        self.constraints.push(Constraint::Vertical(i));
                    }
                }
            }
        }
        let n = ids.len();
        let pairs = if closed { n } else { n.saturating_sub(1) };
        for k in 0..pairs {
            let (c1, c2) = (ids[k], ids[(k + 1) % n]);
            let is_arc = |c: usize| matches!(self.curves[c], Curve::Arc { .. });
            if !(is_arc(c1) || is_arc(c2)) {
                continue;
            }
            if let Some(p) = self.shared(c1, c2) {
                let t1 = self.tangent_at(c1, p);
                let t2 = self.tangent_at(c2, p);
                if let (Some(t1), Some(t2)) = (t1, t2)
                    && t1.cross(t2).abs() < 1e-4
                {
                    self.constraints.push(Constraint::Tangent(c1, c2));
                }
            }
        }
    }

    fn tangent_at(&self, ci: usize, p: usize) -> Option<V2> {
        match self.curves[ci] {
            Curve::Line { a, b } => Some((self.points[b].p - self.points[a].p).norm()),
            Curve::Arc { c, .. } => Some((self.points[p].p - self.points[c].p).norm().perp()),
            Curve::Circle { .. } | Curve::Ellipse { .. } => None,
            Curve::Spline { ref pts, .. } => {
                let path = self.free_path(ci);
                let n = path.seg_count().checked_sub(1)?;
                Some(if pts.first() == Some(&p) { path.seg(0).tangent(0.0) } else { path.seg(n).tangent(1.0) }.norm())
            }
        }
    }

    /// Apply a similarity transform (positions, radii and length dimensions).
    pub fn transform(&mut self, xf: &crate::geom::Xform) {
        let s = xf.uniform_scale();
        for p in &mut self.points {
            p.p = xf.apply(p.p);
        }
        for c in &mut self.curves {
            if let Curve::Circle { r, .. } | Curve::Ellipse { r, .. } = c {
                *r *= s;
            }
        }
        let turn = |v: V2| xf.apply(v) - xf.apply(V2::ZERO);
        for t in &mut self.texts {
            t.spec.size *= s;
            let o = xf.apply(V2::ZERO);
            t.spec.rotation += turn(v2(1.0, 0.0)).angle();
            for c in &mut t.shape {
                *c = c.transformed(xf).transformed(&crate::geom::Xform::translate(o * -1.0));
            }
        }
        for p in &mut self.patterns {
            p.step = p.step.map(turn);
        }
        if s != 1.0 {
            // A size that follows a formula can't also be scaled: it goes back to being a number.
            self.dims.iter_mut().for_each(|d| d.expr.clear());
        }
        for k in &mut self.constraints {
            if let Some(v) = k.value()
                && !k.is_angle()
            {
                k.set_value(v * s);
            }
            if let Constraint::PatternMove(_, _, d, _) = k {
                *d = turn(*d);
            }
        }
        for l in self.labels.iter_mut().flatten() {
            *l = xf.apply(*l) - xf.apply(V2::ZERO);
        }
        // Horizontal / vertical are about the sheet's axes, not the shape: after a quarter turn
        // they swap, after a half turn they stay, and at any other angle they no longer hold
        // (keeping them would pull the turned sketch back crooked on the next solve).
        let d = xf.apply(crate::geom::v2(1.0, 0.0)) - xf.apply(crate::geom::V2::ZERO);
        let turns = d.y.atan2(d.x) / std::f64::consts::FRAC_PI_2;
        let q = turns.round();
        if (turns - q).abs() < 1e-6 {
            if (q as i64).rem_euclid(2) == 1 {
                for k in &mut self.constraints {
                    *k = match *k {
                        Constraint::Horizontal(c) => Constraint::Vertical(c),
                        Constraint::Vertical(c) => Constraint::Horizontal(c),
                        Constraint::HDistance(a, b, v) => Constraint::VDistance(a, b, v),
                        Constraint::VDistance(a, b, v) => Constraint::HDistance(a, b, v),
                        k => k,
                    };
                }
            }
        } else {
            let keep: Vec<bool> = self.constraints.iter().map(|k| !matches!(k, Constraint::Horizontal(_) | Constraint::Vertical(_) | Constraint::HDistance(..) | Constraint::VDistance(..))).collect();
            self.keep_only(&keep);
        }
    }

    /// Keep these constraints and drop the rest, with what goes with each (its text's place, its
    /// name and formula).
    pub fn keep_only(&mut self, keep: &[bool]) {
        fn sift<T>(v: &mut Vec<T>, keep: &[bool]) {
            let mut i = 0;
            v.retain(|_| {
                i += 1;
                keep.get(i - 1).copied().unwrap_or(true)
            });
        }
        sift(&mut self.constraints, keep);
        sift(&mut self.labels, keep);
        sift(&mut self.dims, keep);
    }

    /// Remove one constraint.
    pub fn take_out(&mut self, i: usize) {
        let keep: Vec<bool> = (0..self.constraints.len()).map(|k| k != i).collect();
        self.keep_only(&keep);
        self.prune_patterns();
    }

    /// Run `f` on every point number in the sketch.
    pub(crate) fn swap_points(&mut self, f: &dyn Fn(&mut usize)) {
        self.curves.iter_mut().for_each(|c| c.map_points(f));
        self.constraints.iter_mut().for_each(|k| k.remap(f, &|_| {}));
        self.texts.iter_mut().for_each(|t| f(&mut t.p));
        if let Some(o) = &mut self.origin {
            f(o);
        }
    }

    /// Remove a point and everything that uses it.
    pub fn remove_point(&mut self, pi: usize) {
        // A spline goes on without one of its points.
        for c in &mut self.curves {
            if let Curve::Spline { pts, closed } = c
                && pts.contains(&pi)
                && pts.len() > if *closed { 3 } else { 2 }
            {
                pts.retain(|&p| p != pi);
            }
        }
        let dead: Vec<usize> = self.curves.iter().enumerate().filter(|(_, c)| c.points().contains(&pi)).map(|(i, _)| i).collect();
        for ci in dead.into_iter().rev() {
            self.remove_curve(ci);
        }
        let keep: Vec<bool> = self.constraints.iter().map(|k| !k.points().contains(&pi)).collect();
        self.keep_only(&keep);
        self.texts.retain(|t| t.p != pi);
        if self.origin == Some(pi) {
            self.origin = None;
        }
        self.points.remove(pi);
        self.swap_points(&|i: &mut usize| {
            if *i > pi {
                *i -= 1;
            }
        });
        self.prune_patterns();
    }

    /// Remove a curve and the constraints on it (its points stay).
    pub fn remove_curve(&mut self, ci: usize) {
        let keep: Vec<bool> = self.constraints.iter().map(|k| !k.curves().contains(&ci)).collect();
        self.keep_only(&keep);
        self.curves.remove(ci);
        let fix = |c: &mut usize| {
            if *c > ci {
                *c -= 1;
            }
        };
        for list in [&mut self.construction, &mut self.centerlines] {
            list.retain(|&c| c != ci);
            list.iter_mut().for_each(fix);
        }
        self.constraints.iter_mut().for_each(|k| k.remap(&|_| {}, &fix));
        self.prune_patterns();
    }
}

/// A contour's pieces, with an arc that was stored in several pieces put back together.
fn whole_arcs(c: &Contour) -> Vec<crate::geom::Seg> {
    use crate::geom::Seg;
    let mut out: Vec<Seg> = vec![];
    for g in c.segs() {
        if let (Some(Seg::Arc { b, c, r, sweep, .. }), Seg::Arc { b: gb, c: gc, r: gr, sweep: gs, .. }) = (out.last_mut(), g)
            && c.near(gc, 1e-6)
            && (*r - gr).abs() < 1e-6
            && *sweep * gs > 0.0
            && (*sweep + gs).abs() <= TAU + 1e-6
        {
            *b = gb;
            *sweep += gs;
            continue;
        }
        out.push(g);
    }
    out
}

/// Parse a length typed by a person: "1.25", "3/4", "1 1/2", "1-1/2", "25mm", "2in", "1.5\"",
/// "-0.5". Plain numbers are in `default_mm_per_unit` units. Returns millimetres.
pub fn parse_length(text: &str, default_mm_per_unit: f64) -> Option<f64> {
    let t = text.trim().to_lowercase().replace(',', ".");
    if t.is_empty() {
        return None;
    }
    let (num, scale) = if let Some(x) = t.strip_suffix("mm") {
        (x.trim().to_string(), 1.0)
    } else if let Some(x) = t.strip_suffix("cm") {
        (x.trim().to_string(), 10.0)
    } else if let Some(x) = t.strip_suffix("in").or_else(|| t.strip_suffix('"')) {
        (x.trim().to_string(), 25.4)
    } else if let Some(x) = t.strip_suffix("ft").or_else(|| t.strip_suffix('\'')) {
        (x.trim().to_string(), 304.8)
    } else {
        (t.clone(), default_mm_per_unit)
    };
    let (neg, num) = match num.strip_prefix('-') {
        Some(r) => (true, r.trim().to_string()),
        None => (false, num),
    };
    let frac = |f: &str| -> Option<f64> {
        match f.split_once('/') {
            Some((a, b)) => {
                let (a, b) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
                if b == 0.0 { None } else { Some(a / b) }
            }
            None => f.trim().parse::<f64>().ok(),
        }
    };
    let v = if num.contains('/') && (num.contains(' ') || num.contains('-')) {
        let (whole, f) = num.split_once([' ', '-'])?;
        whole.trim().parse::<f64>().ok()? + frac(f)?
    } else {
        frac(&num)?
    };
    let v = v * scale;
    // "nan", "inf" and overflowing numbers parse as floats but aren't lengths.
    if !v.is_finite() {
        return None;
    }
    Some(if neg { -v } else { v })
}

/// The centre of the circle through three points (for 3-point arcs).
pub fn circle_centre(a: V2, b: V2, c: V2) -> Option<V2> {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, b2, c2) = (a.len2(), b.len2(), c.len2());
    Some(v2((a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d, (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_sketch() -> Sketch {
        // A sloppy quadrilateral that constraints will square up.
        let mut s = Sketch::default();
        let p = [v2(0.0, 0.0), v2(48.0, 2.0), v2(51.0, 31.0), v2(-1.0, 29.0)];
        let l: Vec<usize> = (0..4).map(|i| s.add_line(p[i], p[(i + 1) % 4], 1e-6)).collect();
        s.points[0].fixed = true;
        s.constraints.push(Constraint::Horizontal(l[0]));
        s.constraints.push(Constraint::Horizontal(l[2]));
        s.constraints.push(Constraint::Vertical(l[1]));
        s.constraints.push(Constraint::Vertical(l[3]));
        s.constraints.push(Constraint::Length(l[0], 50.0));
        s.constraints.push(Constraint::Length(l[1], 30.0));
        s
    }

    #[test]
    fn rectangle_solves_fully() {
        let mut s = rect_sketch();
        let r = s.solve(None);
        assert!(r.converged, "{r:?}");
        assert_eq!(r.dof, 0, "{r:?}");
        let cs = s.contours();
        assert_eq!(cs.len(), 1);
        assert!(cs[0].closed);
        assert!((cs[0].area().abs() - 1500.0).abs() < 1e-6, "{}", cs[0].area());
    }

    #[test]
    fn changing_a_dimension_resizes() {
        let mut s = rect_sketch();
        s.solve(None);
        let li = s.constraints.iter().position(|k| matches!(k, Constraint::Length(_, v) if (*v - 50.0).abs() < 1e-9)).unwrap();
        s.constraints[li].set_value(80.0);
        let r = s.solve(None);
        assert!(r.converged);
        assert!((s.contours()[0].bbox().w() - 80.0).abs() < 1e-6);
    }

    #[test]
    fn under_constrained_reports_dof() {
        let mut s = Sketch::default();
        s.add_line(v2(0.0, 0.0), v2(10.0, 0.0), 1e-6);
        assert_eq!(s.dof(), 4);
        s.constraints.push(Constraint::Horizontal(0));
        assert_eq!(s.dof(), 3);
    }

    #[test]
    fn tangent_line_arc() {
        // Slot outline from contours keeps tangency and stays valid when the width changes.
        let slot = Contour::slot(v2(0.0, 0.0), v2(40.0, 0.0), 5.0);
        let mut s = Sketch::from_contours(&[slot]);
        assert!(s.constraints.iter().any(|k| matches!(k, Constraint::Tangent(..))));
        let r = s.solve(None);
        assert!(r.converged, "{r:?}");
        let cs = s.contours();
        assert_eq!(cs.len(), 1);
        assert!(cs[0].closed);
        let want = 40.0 * 10.0 + std::f64::consts::PI * 25.0;
        assert!((cs[0].area().abs() - want).abs() < 1e-6, "{} vs {want}", cs[0].area());
    }

    #[test]
    fn drag_moves_free_point_only() {
        let mut s = rect_sketch();
        s.solve(None);
        // Drag corner 2 (opposite the fixed origin): with full constraints nothing can move.
        let before = s.points[2].p;
        s.solve(Some((2, before + v2(10.0, 10.0))));
        let r = s.solve(None);
        assert!(r.converged);
        assert!(s.points[2].p.near(before, 1e-4), "{:?}", s.points[2].p);
        // Remove the length dimension: now the drag stretches it.
        s.constraints.retain(|k| !matches!(k, Constraint::Length(_, v) if (*v - 50.0).abs() < 1e-9));
        s.solve(Some((2, before + v2(10.0, 0.0))));
        assert!(s.points[2].p.x > before.x + 5.0, "{:?}", s.points[2].p);
        assert!(s.solve(None).converged);
    }

    #[test]
    fn circle_radius_dimension() {
        let mut s = Sketch::default();
        let c = s.add_circle(v2(10.0, 10.0), 4.0, 1e-6);
        s.constraints.push(Constraint::Radius(c, 7.5));
        assert!(s.solve(None).converged);
        if let Curve::Circle { r, .. } = s.curves[c] {
            assert!((r - 7.5).abs() < 1e-6);
        }
    }
}

#[cfg(test)]
mod dof_tests {
    use super::*;

    #[test]
    fn parse_lengths() {
        let close = |t: &str, d: f64, want: f64| (parse_length(t, d).unwrap() - want).abs() < 1e-9;
        assert!(close("3/4", 25.4, 19.05));
        assert!(close("1 1/2", 25.4, 38.1));
        assert!(close("1-1/2", 25.4, 38.1));
        assert!(close("25mm", 25.4, 25.0));
        assert!(close("2in", 1.0, 50.8));
        assert!((parse_length("0.125", 25.4).unwrap() - 3.175).abs() < 1e-9);
        assert_eq!(parse_length("abc", 25.4), None);
    }

    #[test]
    fn construction_and_symmetry() {
        let mut s = Sketch::default();
        let axis = s.add_line(v2(10.0, -5.0), v2(10.0, 25.0), 1e-6);
        s.construction.push(axis);
        let p = s.add_point(v2(3.0, 4.0));
        let q = s.add_point(v2(18.0, 6.0));
        s.constraints.push(Constraint::Symmetric(p, q, axis));
        s.constraints.push(Constraint::Vertical(axis));
        assert!(s.solve(None).converged);
        assert!(((s.points[p].p.x + s.points[q].p.x) / 2.0 - s.points[0].p.x).abs() < 1e-6);
        assert!((s.points[p].p.y - s.points[q].p.y).abs() < 1e-6);
        assert!(s.contours().is_empty(), "construction lines are never cut");
    }
    #[test]
    fn rounded_rect_has_five_dof() {
        // Position (2) + width + height + one radius for all four corners.
        let c = Contour::rounded_rect(v2(0.0, 0.0), v2(120.0, 80.0), 15.0);
        let s = Sketch::from_contours(&[c]);
        assert_eq!(s.dof(), 5);
    }

    #[test]
    fn fillet_a_rectangle_corner() {
        let mut s = Sketch::from_contours(&[Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))]);
        let corner = s.points.iter().position(|p| p.p.near(v2(100.0, 50.0), 1e-6)).unwrap();
        let arc = s.fillet_point(corner, 10.0).unwrap();
        let r = s.solve(None);
        assert!(r.converged, "{r:?}");
        let Curve::Arc { c, a, b } = s.curves[arc] else { panic!() };
        let ctr = s.points[c].p;
        assert!(ctr.near(v2(90.0, 40.0), 1e-4), "{ctr:?}");
        for q in [s.points[a].p, s.points[b].p] {
            assert!((q.dist(ctr) - 10.0).abs() < 1e-4);
        }
        // Still one closed loop; the arc runs the short way around.
        let cs = s.contours();
        assert_eq!(cs.len(), 1);
        assert!(cs[0].closed);
        let expect = 100.0 * 50.0 - (100.0 - 25.0 * PI);
        assert!((cs[0].area().abs() - expect).abs() < 0.5, "{} vs {expect}", cs[0].area().abs());
        // Radius dimension drives it.
        let k = s.constraints.iter().position(|k| matches!(k, Constraint::Radius(..))).unwrap();
        s.constraints[k].set_value(20.0);
        assert!(s.solve(None).converged);
        let Curve::Arc { c, a, .. } = s.curves[arc] else { panic!() };
        assert!((s.points[a].p.dist(s.points[c].p) - 20.0).abs() < 1e-3);
        assert!(s.fillet_point(0, 500.0).is_err());
    }

    #[test]
    fn mirror_and_offset() {
        let mut s = Sketch::default();
        let axis = s.add_line(v2(0.0, -50.0), v2(0.0, 50.0), 1e-6);
        s.construction.push(axis);
        // A centre line normally sits still (fixed or dimensioned to the origin).
        s.points[0].fixed = true;
        s.points[1].fixed = true;
        let l1 = s.add_line(v2(0.0, 20.0), v2(30.0, 20.0), 1e-6);
        let l2 = s.add_line(v2(30.0, 20.0), v2(30.0, -20.0), 1e-6);
        let l3 = s.add_line(v2(30.0, -20.0), v2(0.0, -20.0), 1e-6);
        let circ = s.add_circle(v2(15.0, 0.0), 5.0, 1e-6);
        let new = s.mirror(&[l1, l2, l3, circ], axis).unwrap();
        assert_eq!(new.len(), 4);
        assert!(s.solve(None).converged);
        // The mirrored half closes the outline: one 60×40 loop plus two circles.
        let cs = s.contours();
        let loops: Vec<&Contour> = cs.iter().filter(|c| c.closed && c.area().abs() > 1000.0).collect();
        assert_eq!(loops.len(), 1, "{:?}", cs.iter().map(|c| c.area()).collect::<Vec<_>>());
        assert!((loops[0].area().abs() - 2400.0).abs() < 1e-3);
        // Moving a point drags its mirror image along.
        let p = s.points.iter().position(|q| q.p.near(v2(30.0, 20.0), 1e-6)).unwrap();
        s.solve(Some((p, v2(40.0, 20.0))));
        assert!(s.points.iter().any(|q| q.p.near(v2(-40.0, 20.0), 1e-3)));
        // Offset the circles out by 2: concentric circles of radius 7.
        let circles: Vec<usize> = (0..s.curves.len()).filter(|&i| matches!(s.curves[i], Curve::Circle { .. })).collect();
        let off = s.offset_curves(&circles, 2.0).unwrap();
        assert_eq!(off.len(), 2);
        for i in off {
            let Curve::Circle { r, .. } = s.curves[i] else { panic!() };
            assert!((r - 7.0).abs() < 1e-9);
        }
        // Offset the whole outline out by 5.
        let outline: Vec<usize> = (0..s.curves.len()).filter(|&i| matches!(s.curves[i], Curve::Line { .. }) && i != axis).collect();
        let n0 = s.curves.len();
        s.offset_curves(&outline, 5.0).unwrap();
        assert!(s.curves.len() > n0);
    }

    #[test]
    fn nearly_level_lines_snap() {
        let mut s = Sketch::default();
        s.append_drawn(&[Contour::polyline(&[v2(0.0, 0.0), v2(100.0, 3.0)], false)], 1e-6, 4.0);
        assert!(matches!(s.constraints[0], Constraint::Horizontal(_)));
        assert!((s.points[0].p.y - s.points[1].p.y).abs() < 1e-6);
        s.append_drawn(&[Contour::polyline(&[v2(0.0, 0.0), v2(50.0, 40.0)], false)], 1e-6, 4.0);
        assert_eq!(s.constraints.len(), 1, "a diagonal stays free");
    }

    #[test]
    fn mirror_after_fillet() {
        let i = 25.4;
        let mut s = Sketch::from_contours(&[Contour::rect(v2(1.0 * i, 1.0 * i), v2(7.0 * i, 4.0 * i))]);
        s.add_circle(v2(3.0 * i, 2.5 * i), 0.5 * i, 1e-6);
        let axis_l = s.add_line(v2(8.0 * i, 0.0), v2(8.0 * i, 5.0 * i), 1e-6);
        s.auto_constraints(&[axis_l], false);
        s.solve(None);
        s.fillet_point(3, 0.5 * i).unwrap();
        s.fillet_point(2, 0.5 * i).unwrap();
        // The fillets trimmed the top edge to 5" too: pick the axis by position, not length.
        let axis = (0..s.curves.len()).find(|&c| matches!(s.curves[c], Curve::Line { a, b } if (s.points[a].p.x - 8.0 * i).abs() < 1e-6 && (s.points[b].p.x - 8.0 * i).abs() < 1e-6)).unwrap();
        let others: Vec<usize> = (0..s.curves.len()).filter(|&c| c != axis).collect();
        s.mirror(&others, axis).unwrap();
        assert!(s.solve(None).converged);
        let bb = s.contours().iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
        assert!((bb.max.x / i - 15.0).abs() < 1e-3 && (bb.min.x / i - 1.0).abs() < 1e-3, "{bb:?}");
    }

    #[test]
    fn trim_notch_out_of_a_rectangle() {
        // 100 × 50 rectangle with a circle (r 10) across the middle of its top side.
        let mut s = Sketch::from_contours(&[Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))]);
        let circ = s.add_circle(v2(50.0, 50.0), 10.0, 1e-6);
        let _ = circ;
        // Trim the piece of the top side inside the circle, then the upper half of the circle.
        s.trim_at(v2(50.0, 50.0), 1.0).unwrap();
        s.trim_at(v2(50.0, 60.0), 1.0).unwrap();
        let r = s.solve(None);
        assert!(r.converged, "{r:?}");
        // One closed outline with a semicircular notch: area = rect - half circle.
        let cs = s.contours();
        let closed: Vec<&Contour> = cs.iter().filter(|c| c.closed).collect();
        assert_eq!(closed.len(), 1, "{:?}", cs.iter().map(|c| (c.closed, c.area())).collect::<Vec<_>>());
        let want = 100.0 * 50.0 - PI * 100.0 / 2.0;
        assert!((closed[0].area().abs() - want).abs() < 0.5, "{} vs {want}", closed[0].area().abs());
        // Nothing moved.
        assert!(s.points.iter().any(|p| p.p.near(v2(40.0, 50.0), 1e-6)));
        assert!(s.points.iter().any(|p| p.p.near(v2(60.0, 50.0), 1e-6)));
    }

    #[test]
    fn trim_line_ends_and_lone_curves() {
        // A plus sign: trim one arm back to the crossing.
        let mut s = Sketch::default();
        let h = s.add_line(v2(-50.0, 0.0), v2(50.0, 0.0), 1e-6);
        s.add_line(v2(0.0, -50.0), v2(0.0, 50.0), 1e-6);
        s.constraints.push(Constraint::Horizontal(h));
        s.trim_at(v2(30.0, 0.0), 1.0).unwrap();
        let Curve::Line { a, b } = s.curves[h] else { panic!() };
        let (pa, pb) = (s.points[a].p, s.points[b].p);
        assert!(pa.near(v2(-50.0, 0.0), 1e-6) && pb.near(v2(0.0, 0.0), 1e-6), "{pa:?} {pb:?}");
        assert!(s.solve(None).converged);
        // A line crossing nothing is removed entirely.
        let lone = s.add_line(v2(200.0, 200.0), v2(300.0, 200.0), 1e-6);
        let n = s.curves.len();
        s.trim_at(v2(250.0, 200.0), 1.0).unwrap();
        assert_eq!(s.curves.len(), n - 1);
        let _ = lone;
        // Trimming the middle of a line crossed twice splits it in two.
        let mut s = Sketch::default();
        let l = s.add_line(v2(0.0, 0.0), v2(100.0, 0.0), 1e-6);
        s.add_line(v2(30.0, -10.0), v2(30.0, 10.0), 1e-6);
        s.add_line(v2(70.0, -10.0), v2(70.0, 10.0), 1e-6);
        s.trim_at(v2(50.0, 0.0), 1.0).unwrap();
        assert_eq!(s.curves.iter().filter(|c| matches!(c, Curve::Line { .. })).count(), 4);
        let Curve::Line { b, .. } = s.curves[l] else { panic!() };
        assert!(s.points[b].p.near(v2(30.0, 0.0), 1e-6));
        assert!(s.solve(None).converged);
        let pv = s.trim_preview(v2(50.0, 0.0), 1.0);
        assert!(pv.is_none(), "the gap is empty now");
    }

    #[test]
    fn sketch_fixes_from_review() {
        // Lengths that aren't numbers are refused.
        for t in ["nan", "inf", "-inf", "1e400"] {
            assert_eq!(parse_length(t, 25.4), None, "{t}");
        }
        // A quarter turn swaps horizontal and vertical; another angle drops them.
        let mut s = Sketch::default();
        let a = s.add_point(crate::geom::v2(0.0, 0.0));
        let b = s.add_point(crate::geom::v2(10.0, 0.0));
        s.curves.push(Curve::Line { a, b });
        let l = s.curves.len() - 1;
        s.constraints.push(Constraint::Horizontal(l));
        let mut q = s.clone();
        q.transform(&crate::geom::Xform::rotate(std::f64::consts::FRAC_PI_2));
        assert_eq!(q.constraints, vec![Constraint::Vertical(l)]);
        let mut r = s.clone();
        r.transform(&crate::geom::Xform::rotate(0.3));
        assert!(r.constraints.is_empty());
        let before = r.points[b].p;
        r.solve(None);
        assert!(r.points[b].p.dist(before) < 1e-6, "the turned line stays where it was put");
        // Open chains offset to the left for a positive distance.
        let mut o = s.clone();
        o.constraints.clear();
        let new = o.offset_curves(&[l], 2.0).unwrap();
        let ys: Vec<f64> = new.iter().flat_map(|&ci| o.curves[ci].points()).map(|p| o.points[p].p.y).collect();
        assert!(ys.iter().all(|&y| (y - 2.0).abs() < 1e-6), "{ys:?}");
    }

}

#[cfg(test)]
mod engine_tests {
    use super::*;
    use crate::geom::Contour;

    fn rect() -> Sketch {
        Sketch::from_contours(&[Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))])
    }
    fn corner(s: &Sketch, p: V2) -> usize {
        s.points.iter().position(|q| q.p.near(p, 1e-6)).unwrap()
    }

    #[test]
    fn state_reports_what_can_still_move() {
        let mut s = rect();
        let o = corner(&s, V2::ZERO);
        s.points[o].fixed = true;
        let st = s.state();
        assert!(st.converged && st.dof == 2, "{st:?}");
        assert!(st.point_fixed[o]);
        assert_eq!(st.point_fixed.iter().filter(|f| **f).count(), 1);
        s.constraints.push(Constraint::Length(0, 100.0));
        s.constraints.push(Constraint::Length(1, 50.0));
        let st = s.state();
        assert!(st.converged && st.dof == 0, "{st:?}");
        assert!(st.point_fixed.iter().all(|f| *f) && st.curve_fixed.iter().all(|f| *f), "{st:?}");
        assert!(st.conflicting.is_empty() && st.redundant.is_empty(), "{st:?}");
    }

    #[test]
    fn redundant_and_conflicting_dimensions() {
        let mut s = rect();
        s.constraints.push(Constraint::Length(0, 100.0));
        let n = s.constraints.len();
        // Says nothing new: the top is already as long as the bottom.
        s.constraints.push(Constraint::Length(2, 100.0));
        // An exact copy, and a coincidence of a point with itself.
        s.constraints.push(Constraint::Length(0, 100.0));
        s.constraints.push(Constraint::Coincident(0, 0));
        assert!(s.solve(None).converged);
        let st = s.state();
        assert!(st.converged && st.conflicting.is_empty(), "{st:?}");
        assert_eq!(st.redundant, vec![n, n + 1], "{st:?}");
        s.constraints.push(Constraint::Length(2, 80.0));
        let before = s.clone();
        assert!(!s.solve(None).converged);
        assert_eq!(s, before, "a failed solve leaves the geometry alone");
        let st = s.state();
        assert!(!st.converged && !st.conflicting.is_empty(), "{st:?}");
        s.constraints.pop();
        s.constraints.push(Constraint::Length(1, -5.0));
        assert!(!s.solve(None).converged);
        assert!(s.state().conflicting.contains(&(s.constraints.len() - 1)));
    }

    #[test]
    fn level_and_plumb_at_once_is_a_conflict() {
        let mut s = Sketch::default();
        s.add_line(v2(0.0, 0.0), v2(10.0, 3.0), 1e-6);
        s.constraints.extend([Constraint::Horizontal(0), Constraint::Vertical(0)]);
        let before = s.clone();
        assert!(!s.solve(None).converged);
        assert_eq!(s, before);
        assert_eq!(s.state().conflicting, vec![0, 1]);
    }

    #[test]
    fn new_constraint_kinds() {
        let mut s = Sketch::default();
        let a = s.add_circle(v2(0.0, 0.0), 10.0, 1e-6);
        let b = s.add_circle(v2(30.0, 4.0), 5.0, 1e-6);
        let l = s.add_line(v2(0.0, 40.0), v2(50.0, 41.0), 1e-6);
        let m = s.add_line(v2(60.0, 45.0), v2(90.0, 47.0), 1e-6);
        let q = s.add_point(v2(10.0, 60.0));
        s.constraints.extend([Constraint::Concentric(a, b), Constraint::Diameter(b, 8.0), Constraint::Horizontal(l), Constraint::Collinear(l, m), Constraint::PointLineDistance(q, l, 25.0)]);
        assert!(s.solve(None).converged);
        let centre = |s: &Sketch, i: usize| s.points[s.curves[i].points()[0]].p;
        assert!(centre(&s, a).near(centre(&s, b), 1e-6));
        let Curve::Circle { r, .. } = s.curves[b] else { panic!() };
        assert!((r - 4.0).abs() < 1e-6);
        let y = s.points[s.curves[l].points()[0]].p.y;
        assert!(s.curves[m].points().iter().all(|&p| (s.points[p].p.y - y).abs() < 1e-6));
        assert!(((s.points[q].p.y - y).abs() - 25.0).abs() < 1e-6);
        // Two parallel lines a set distance apart.
        let n = s.add_line(v2(0.0, 80.0), v2(40.0, 83.0), 1e-6);
        s.constraints.push(Constraint::LineDistance(l, n, 12.0));
        assert!(s.solve(None).converged);
        let y = s.points[s.curves[l].points()[0]].p.y;
        assert!(s.curves[n].points().iter().all(|&p| ((s.points[p].p.y - y).abs() - 12.0).abs() < 1e-6), "{:?}", s.points);
        assert!(s.state().redundant.is_empty());
        s.transform(&crate::geom::Xform::scale(2.0, 2.0));
        assert!(s.constraints.contains(&Constraint::Diameter(b, 16.0)) && s.constraints.contains(&Constraint::LineDistance(l, n, 24.0)));
        assert!(s.solve(None).converged);
        s.remove_curve(a);
        assert!(s.indices_ok() && s.solve(None).converged);
    }

    #[test]
    fn drag_goes_as_far_as_allowed() {
        // A point held on a level line slides along it toward the cursor.
        let mut s = Sketch::default();
        let l = s.add_line(v2(0.0, 0.0), v2(100.0, 0.0), 1e-6);
        s.points[0].fixed = true;
        s.points[1].fixed = true;
        let q = s.add_point(v2(20.0, 0.0));
        s.constraints.push(Constraint::PointOnCurve(q, l));
        let r = s.solve(Some((q, v2(60.0, 30.0))));
        assert!(r.converged && r.dof == 1, "{r:?}");
        assert!(s.points[q].p.near(v2(60.0, 0.0), 1e-3), "{:?}", s.points[q].p);
    }

    #[test]
    fn huge_sketch_stays_quick() {
        // A traced outline: 1500 vertices, plain and as a staircase full of level and plumb sides.
        let n = 1500;
        let wavy: Vec<V2> = (0..n).map(|i| {
            let a = i as f64 / n as f64 * TAU;
            V2::from_angle(a) * (500.0 + 20.0 * (a * 40.0).sin())
        }).collect();
        let mut stairs = vec![V2::ZERO];
        for i in 0..749 {
            let (x, y) = (5.0 * i as f64, 5.0 * i as f64);
            stairs.extend([v2(x + 5.0, y), v2(x + 5.0, y + 5.0)]);
        }
        stairs.push(v2(0.0, 5.0 * 749.0));
        for pts in [wavy, stairs] {
            let t = std::time::Instant::now();
            let mut s = Sketch::from_contours(&[Contour::polyline(&pts, true)]);
            assert!(s.solve(None).converged);
            assert_eq!(s.dof(), 2 * pts.len() - s.constraints.len());
            assert!(s.state().converged);
            let to = s.points[7].p + v2(0.7, 0.9);
            assert!(s.solve(Some((7, to))).converged);
            if !cfg!(debug_assertions) {
                assert!(t.elapsed().as_secs_f64() < 2.0, "{:?}", t.elapsed());
            }
        }
    }
}

#[cfg(test)]
mod bug_tests {
    use super::*;
    use crate::geom::{BBox, Contour};

    fn bbox(s: &Sketch) -> BBox {
        s.contours().iter().fold(BBox::EMPTY, |b, c| b.union(&c.bbox()))
    }
    fn corner(s: &Sketch, p: V2) -> usize {
        s.points.iter().position(|q| q.p.near(p, 1e-6)).unwrap()
    }
    fn closed_loops(s: &Sketch) -> usize {
        s.contours().iter().filter(|c| c.closed).count()
    }

    #[test]
    fn k2_fillet_keeps_dimensioned_size() {
        let mut s = Sketch::from_contours(&[Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))]);
        let o = corner(&s, V2::ZERO);
        s.points[o].fixed = true;
        s.constraints.push(Constraint::Length(0, 100.0));
        s.constraints.push(Constraint::Length(1, 50.0));
        for p in [v2(100.0, 50.0), v2(100.0, 0.0), v2(0.0, 50.0), v2(0.0, 0.0)] {
            let at = corner(&s, p);
            s.fillet_point(at, 8.0).unwrap();
            assert!(s.solve(None).converged);
            let b = bbox(&s);
            assert!((b.w() - 100.0).abs() < 1e-6 && (b.h() - 50.0).abs() < 1e-6, "{p:?} {b:?}");
        }
        assert_eq!(closed_loops(&s), 1);
        assert_eq!(s.state().dof, 0, "{:?}", s.state());
        // The dimensions still drive the overall size.
        let k = s.constraints.iter().position(|k| matches!(k, Constraint::Length(_, v) if *v == 100.0)).unwrap();
        s.constraints[k].set_value(140.0);
        assert!(s.solve(None).converged);
        assert!((bbox(&s).w() - 140.0).abs() < 1e-6, "{:?}", bbox(&s));
        // A point dimension across the part means the sharp corners too.
        let mut s = Sketch::from_contours(&[Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))]);
        let (a, b) = (corner(&s, V2::ZERO), corner(&s, v2(100.0, 0.0)));
        s.constraints.push(Constraint::HDistance(a, b, 100.0));
        s.fillet_point(b, 10.0).unwrap();
        assert!(s.solve(None).converged && (bbox(&s).w() - 100.0).abs() < 1e-6, "{:?}", bbox(&s));
        assert!(s.constraints.iter().any(|k| matches!(k, Constraint::HDistance(..))));
    }

    #[test]
    fn k11_angle_is_the_one_seen_at_the_corner() {
        let h = 100.0 * 3f64.sqrt() / 2.0;
        let mut s = Sketch::from_contours(&[Contour::polyline(&[v2(0.0, 0.0), v2(100.0, 0.0), v2(50.0, h)], true)]);
        assert!((s.angle_between(0, 1).unwrap() - 60.0).abs() < 1e-9);
        let before = s.points.clone();
        s.constraints.push(Constraint::Angle(0, 1, 60.0));
        assert!(s.solve(None).converged);
        assert!(s.points.iter().zip(&before).all(|(a, b)| a.p.near(b.p, 1e-6)), "it already is 60");
        for want in [90.0, 30.0, 150.0] {
            s.constraints.last_mut().unwrap().set_value(want);
            let r = s.solve(None);
            assert!(r.converged, "{want} {r:?} {:?} {:?}", s.points, s.state());
            assert!((s.angle_between(0, 1).unwrap() - want).abs() < 1e-6, "{want} {:?}", s.angle_between(0, 1));
        }
        // An older file measured between the directions (120 here): same shape, restated.
        let mut old = Sketch::from_contours(&[Contour::polyline(&[v2(0.0, 0.0), v2(100.0, 0.0), v2(50.0, h)], true)]);
        old.constraints.push(Constraint::Angle(0, 1, 120.0));
        let text = serde_json::to_string(&old).unwrap();
        let mut back: Sketch = serde_json::from_str(&text).unwrap();
        let Some(&Constraint::Angle(0, 1, v)) = back.constraints.last() else { panic!() };
        assert!((v - 60.0).abs() < 1e-9, "{v}");
        assert!(back.solve(None).converged);
        assert!(back.points.iter().zip(&old.points).all(|(a, b)| a.p.near(b.p, 1e-6)));
        // Rounding the corner leaves the shape alone.
        let at = corner(&back, v2(100.0, 0.0));
        back.fillet_point(at, 5.0).unwrap();
        assert!(back.solve(None).converged);
        assert!((bbox(&back).min.x).abs() < 1e-6 && (bbox(&back).max.y - h).abs() < 6.0);
        assert!(back.constraints.contains(&Constraint::Angle(0, 1, 120.0)), "{:?}", back.constraints);
    }

    #[test]
    fn k12_trim_circle_touched_once() {
        // Two lines meeting on the circle, and a line that only grazes it.
        for lines in [vec![(v2(10.0, 0.0), v2(20.0, 5.0)), (v2(10.0, 0.0), v2(20.0, -5.0))], vec![(v2(-20.0, 10.0), v2(20.0, 10.0))]] {
            let mut s = Sketch::default();
            s.add_circle(V2::ZERO, 10.0, 1e-6);
            for (a, b) in lines {
                s.add_line(a, b, 1e-6);
            }
            let before = s.clone();
            assert!(s.trim_at(v2(-10.0, 0.0), 0.5).is_err());
            assert_eq!(s, before);
            assert!(s.trim_preview(v2(-10.0, 0.0), 0.5).is_none());
        }
    }

    #[test]
    fn k14_small_shapes_survive_a_wide_merge_tolerance() {
        let mut s = Sketch::default();
        let a = s.add_arc(V2::ZERO, v2(0.3, 0.0), v2(0.0, 0.3), 1.0);
        let pts = s.curves[a].points();
        assert!(pts[0] != pts[1] && pts[1] != pts[2] && pts[0] != pts[2], "{pts:?}");
        let mut s = Sketch::default();
        s.append_drawn(&[Contour::rect(v2(0.0, 0.0), v2(0.5, 0.5))], 1.0, 4.0);
        assert_eq!(s.points.len(), 4);
        assert_eq!(closed_loops(&s), 1);
        assert!((s.contours()[0].area().abs() - 0.25).abs() < 1e-9);
        // A new shape still snaps onto what was there.
        s.append_contours(&[Contour::polyline(&[v2(0.6, 0.5), v2(20.0, 20.0)], false)], 0.2);
        assert_eq!(s.points.len(), 5);
    }

    #[test]
    fn k15_trim_keeps_tangency_and_drops_loose_points() {
        // A level line resting on two circles, cut in the middle: each half keeps its circle.
        let mut s = Sketch::default();
        let l = s.add_line(v2(0.0, 0.0), v2(100.0, 0.0), 1e-6);
        let c1 = s.add_circle(v2(20.0, 5.0), 5.0, 1e-6);
        let c2 = s.add_circle(v2(80.0, 5.0), 5.0, 1e-6);
        s.add_line(v2(40.0, -10.0), v2(40.0, 10.0), 1e-6);
        s.add_line(v2(60.0, -10.0), v2(60.0, 10.0), 1e-6);
        s.constraints.extend([Constraint::Tangent(l, c1), Constraint::Tangent(l, c2)]);
        s.trim_at(v2(50.0, 0.0), 1.0).unwrap();
        let rest = s.curves.len() - 1;
        assert!(s.constraints.contains(&Constraint::Tangent(l, c1)), "{:?}", s.constraints);
        assert!(s.constraints.contains(&Constraint::Tangent(rest, c2)), "{:?}", s.constraints);
        assert!(s.solve(None).converged);
        // Cutting away the end a tangency was on drops it, and no loose point stays behind.
        s.trim_at(v2(10.0, 0.0), 1.0).unwrap();
        let used = |s: &Sketch, p: usize| s.curves.iter().any(|c| c.points().contains(&p)) || s.constraints.iter().any(|k| k.points().contains(&p));
        assert!((0..s.points.len()).all(|p| used(&s, p)), "{:?}", s.points);
    }
}
