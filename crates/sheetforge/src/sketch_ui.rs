//! Sketch mode (the Sketch tab): points shared between lines, arcs and circles, held by
//! constraints (level, tangent, equal…) and dimensions. Dragging a point or line re-solves the
//! sketch. The normal draw tools add geometry to the open sketch. This file holds the state,
//! picking, dragging and edits; the ribbon, dimension drawing and side panel are in
//! `sketch_tools`. Editing the nodes of plain shapes lives in `node_edit`.

use crate::app::{App, Ribbon};
use crate::canvas::{LineBy, PolyBy, SlotBy, XBy, RectBy, Tool};
use egui::{Pos2, Rect};
use sheetforge_core::Id;
use sheetforge_core::doc::Prim;
use sheetforge_core::geom::{BBox, Seg, V2, v2};
use sheetforge_core::sketch::{Constraint, Curve, Sketch, SketchState, SolveReport};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeRef {
    /// Sketch point.
    Pt(usize),
    /// Sketch curve.
    Cv(usize),
    /// A constraint or dimension (its symbol or number on the drawing).
    Con(usize),
}

/// A sketch tool that works on what's already drawn: pick it, then click things.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkMode {
    /// The constraint's name, as in [`App::constraint_from`].
    Constrain(&'static str),
    Dimension,
    Fillet,
    Extend,
    Break,
    Offset,
    Mirror,
    Chamfer,
    /// Picking for the pattern, move or scale window.
    Form,
    /// Bring another shape's outline in as reference lines.
    Project,
    /// A circle touching this many picked lines.
    TanCircle(u8),
}

/// A dimension being made: what's typed in its box, and where it was put.
#[derive(Clone, Debug, Default)]
pub struct NewDim {
    pub text: String,
    pub typed: bool,
    pub at: Option<V2>,
    /// The box has just opened.
    pub fresh: bool,
}

#[derive(Default)]
pub struct NodeState {
    pub sel: Vec<NodeRef>,
    pub drag: Option<NodeRef>,
    pub hover: Option<NodeRef>,
    pub report: Option<SolveReport>,
    /// What can still move and what's in conflict. None = work it out again.
    pub state: Option<SketchState>,
    /// In-place dimension editor: (constraint index, text, screen position, just opened).
    pub edit_dim: Option<(usize, String, Pos2, bool)>,
    /// Fillet radius (mm; 0 = not set yet).
    pub fillet_r: f64,
    /// Offset distance (mm; 0 = follow the pointer).
    pub offset_d: f64,
    pub mode: Option<SkMode>,
    /// Mirror: what to mirror has been picked, now it's the mirror line's turn.
    pub mirror: Option<Vec<usize>>,
    /// What new lines are: 0 normal, 1 construction, 2 centre lines.
    pub line_type: u8,
    pub new_dim: Option<NewDim>,
    pub form: Option<crate::sketch_screen::ToolForm>,
    /// How far back a chamfer goes along each side (the second 0 = the same).
    pub chamfer: [f64; 2],
    /// The drawing as it was before this sketch was opened, and just after: for Cancel, and to
    /// leave no trace of only looking.
    pub before: Option<Box<(sheetforge_core::Document, sheetforge_core::Document)>>,
    /// Where each line was clicked for a tangent circle.
    pub clicks: Vec<V2>,
    /// When Esc was last pressed with nothing left to cancel.
    pub last_esc: f64,
    pub box_from: Option<Pos2>,
    /// Curve drag: where it was grabbed and where its points were.
    pub grab: Option<(V2, Vec<(usize, V2)>)>,
    /// Open this sketch when the panels are done.
    pub open_next: Option<Id>,
    /// Where the right-click menu was opened (drawing coordinates).
    pub menu_at: V2,
}

impl App {
    /// Picking and dragging in the open sketch (rather than drawing something new).
    pub fn sketch_select_mode(&self) -> bool {
        self.sketch_edit.is_some() && matches!(self.tool, Tool::Select | Tool::Points)
    }

    pub fn open_sketch(&self) -> Option<&Sketch> {
        self.sketch_edit.and_then(|id| self.sketch_of(id))
    }

    /// Drop picked points and curves that no longer exist: the sketch was trimmed, undone or
    /// replaced since they were picked.
    pub fn prune_nodes(&mut self) {
        let (pts, cvs, ks) = self.open_sketch().map_or((0, 0, 0), |s| (s.points.len(), s.curves.len(), s.constraints.len()));
        let ok = |r: &NodeRef| match *r {
            NodeRef::Pt(i) => i < pts,
            NodeRef::Cv(i) => i < cvs,
            NodeRef::Con(i) => i < ks,
        };
        self.node.sel.retain(ok);
        if self.node.drag.is_some_and(|r| !ok(&r)) {
            self.node.drag = None;
            self.node.grab = None;
        }
        if self.node.hover.is_some_and(|r| !ok(&r)) {
            self.node.hover = None;
        }
        if self.node.edit_dim.as_ref().is_some_and(|d| d.0 >= ks) {
            self.node.edit_dim = None;
        }
        if self.node.mirror.as_ref().is_some_and(|m| m.iter().any(|&c| c >= cvs)) {
            self.node.mirror = None;
        }
    }

    pub fn sketch_of(&self, id: Id) -> Option<&Sketch> {
        match self.doc.entity(id).and_then(|e| e.prim.as_ref()) {
            Some(Prim::Sketch(s)) => Some(s),
            _ => None,
        }
    }

    /// Picked points and curves.
    pub fn picked_geometry(&self) -> (Vec<usize>, Vec<usize>) {
        let pts = self.node.sel.iter().filter_map(|r| if let NodeRef::Pt(i) = r { Some(*i) } else { None }).collect();
        let cvs = self.node.sel.iter().filter_map(|r| if let NodeRef::Cv(i) = r { Some(*i) } else { None }).collect();
        (pts, cvs)
    }

    /// Run `f` on the sketch being edited, then re-solve and rebuild its contours.
    pub(crate) fn with_sketch(&mut self, drag: Option<(usize, V2)>, f: impl FnOnce(&mut Sketch)) {
        let Some(id) = self.sketch_edit else { return };
        let Some(e) = self.doc.entity_mut(id) else { return };
        let Some(Prim::Sketch(s)) = &mut e.prim else { return };
        if drag.is_some() {
            f(s);
        } else {
            f(s);
            self.node.state = None;
        }
        let r = s.solve(drag);
        e.contours = s.contours();
        let linked = s.dims.iter().any(|d| !d.expr.is_empty());
        self.node.report = Some(r);
        if drag.is_none() {
            self.doc.name_dims();
            // Other sizes may follow one that just changed.
            if (linked || !self.doc.params.is_empty())
                && let Err(e) = self.doc.update_formulas()
            {
                self.status(format!("⚠ {e}"));
            }
        }
    }

    /// What the solver knows, worked out again after a change (not on every frame of a drag).
    pub fn sketch_state(&mut self) -> SketchState {
        let Some(s) = self.sketch_edit.and_then(|id| self.sketch_of(id)) else { return SketchState::default() };
        let fits = self.node.state.as_ref().is_some_and(|t| t.point_fixed.len() == s.points.len() && t.curve_fixed.len() == s.curves.len());
        if !fits {
            // Where the part sits on the sheet isn't part of its shape (it gets moved and nested),
            // so with nothing fixed one point is taken as the place to measure from.
            let st = match s.curves.first() {
                Some(c) if s.origin.is_none() && !s.points.iter().any(|p| p.fixed) => {
                    let mut t = s.clone();
                    t.points[c.points()[0]].fixed = true;
                    t.state()
                }
                _ => s.state(),
            };
            self.node.state = Some(st);
        }
        self.node.state.clone().unwrap_or_default()
    }

    /// Where the open sketch's zero is: what the pointer's X and Y are counted from.
    pub fn sketch_zero(&self) -> V2 {
        self.open_sketch().and_then(|s| Some(s.points.get(s.origin?)?.p)).unwrap_or(V2::ZERO)
    }

    /// Leave the sketch as if it hadn't been opened: one step that Undo brings back.
    pub fn cancel_sketch(&mut self) {
        let Some(b) = self.node.before.take() else {
            self.exit_sketch();
            return;
        };
        let changed = self.doc != b.1;
        let now = self.doc.clone();
        self.sketch_edit = None;
        self.exit_sketch();
        self.sel.clear();
        self.doc = b.0;
        if changed {
            self.push_undo(now);
            self.status("Sketch cancelled: back to how it was (Undo brings it back)".into());
        }
    }

    pub fn enter_sketch(&mut self, id: Id) {
        self.ix.align_refs.clear();
        self.end_chain();
        if self.sketch_of(id).is_none() {
            return;
        }
        if self.ribbon != Ribbon::Sketch {
            self.sketch_from = self.ribbon;
            self.ribbon = Ribbon::Sketch;
        }
        self.sketch_edit = Some(id);
        // Sizes can be taken from the sketch's own zero; one without it gets it at its corner.
        let before = self.doc.clone();
        if let Some(e) = self.doc.entity_mut(id) {
            let at = e.bbox();
            if let Some(Prim::Sketch(s)) = &mut e.prim
                && s.origin.is_none()
            {
                s.add_origin(if at.is_empty() { V2::ZERO } else { at.min });
            }
        }
        self.doc.name_dims();
        self.node.before = Some(Box::new((before, self.doc.clone())));
        self.node.sel.clear();
        self.node.mode = None;
        self.node.line_type = 0;
        self.node.state = None;
        self.node.report = None;
        self.sel = vec![id];
        if self.tool != Tool::Select && !self.tool.sketches() {
            self.tool = Tool::Select;
        }
        // On a small screen the panel would cover the drawing.
        self.show_right = !self.small_screen;
        // Face it, with room round it.
        if !self.small_screen {
            self.look_at_sketch();
        }
        self.status("Sketch open. Draw it roughly, then use Dimension to type the sizes.".into());
    }

    pub fn exit_sketch(&mut self) {
        self.ix.align_refs.clear();
        self.ix.pts.clear();
        self.end_chain();
        if let Some(id) = self.sketch_edit.take() {
            self.sel = vec![id];
            // Only looked at: no trace of having been opened.
            if let Some(b) = self.node.before.take()
                && b.1 == self.doc
                && b.0.entity(id).is_some()
            {
                self.doc = b.0;
            }
            // Nothing drawn: don't leave an empty sketch lying about.
            if self.sketch_of(id).is_some_and(|s| s.curves.is_empty() && s.texts.is_empty()) {
                self.doc.remove_entities(&[id]);
                self.sel.clear();
            }
        }
        self.tool = Tool::Select;
        if self.ribbon == Ribbon::Sketch {
            self.ribbon = if self.sketch_from == Ribbon::Sketch { Ribbon::Draw } else { self.sketch_from };
            if self.ribbon == Ribbon::Modify {
                self.tool = Tool::Points;
            }
        }
        self.node = NodeState { fillet_r: self.node.fillet_r, chamfer: self.node.chamfer, ..Default::default() };
    }

    /// Convert the selected shapes into one constraint sketch and start editing it.
    pub fn convert_selection_to_sketch(&mut self) {
        let ents: Vec<_> = self.doc.entities.iter().filter(|e| self.sel.contains(&e.id)).cloned().collect();
        if ents.is_empty() {
            self.status("Select shapes to turn into a sketch".into());
            return;
        }
        if ents.len() == 1 && matches!(ents[0].prim, Some(Prim::Sketch(_))) {
            self.enter_sketch(ents[0].id);
            return;
        }
        let nodes: usize = ents.iter().flat_map(|e| &e.contours).map(|c| c.verts.len()).sum();
        if nodes > 400 {
            // Hundreds of loose points can't usefully be dimensioned, and every one is drawn.
            self.status(format!("That has {nodes} points, too many to work with as a sketch. Edit its nodes on the Modify tab, or simplify it first (Modify ▸ Corners)."));
            return;
        }
        let cs: Vec<_> = ents.iter().flat_map(|e| e.contours.clone()).collect();
        let mut sk = Sketch::from_contours(&cs);
        sk.solve(None);
        self.checkpoint();
        self.doc.remove_entities(&self.sel.clone());
        let contours = sk.contours();
        let id = self.doc.add_entity(ents[0].layer, contours, Some(Prim::Sketch(sk)));
        self.doc.entity_mut(id).unwrap().group = ents[0].group;
        self.nodes.sel.clear();
        self.enter_sketch(id);
        self.tool = Tool::Select;
    }

    /// An empty sketch to draw into (a drawing tool was picked with no sketch open).
    pub fn start_sketch(&mut self) {
        self.checkpoint();
        let before = self.doc.clone();
        let layer = self.active_layer();
        let mut s = Sketch::default();
        // Its zero goes in the middle of the sheet, on a round number, with room on every side.
        let step = if self.doc.units.scale() > 2.0 { 25.4 } else { 10.0 };
        let mid = v2(self.doc.sheet.w, self.doc.sheet.h) * 0.5;
        s.add_origin(v2((mid.x / step).round() * step, (mid.y / step).round() * step));
        let id = self.doc.add_entity(layer, vec![], Some(Prim::Sketch(s)));
        self.enter_sketch(id);
        if let Some(b) = &mut self.node.before {
            b.0 = before;
        }
    }

    pub fn new_sketch(&mut self) {
        self.start_sketch();
        self.set_tool(Tool::Line);
    }

    pub fn select_all_curves(&mut self) {
        let n = self.open_sketch().map_or(0, |s| s.curves.len());
        self.node.sel = (0..n).map(NodeRef::Cv).collect();
    }

    /// Hook for the draw tools: while a sketch is open, new shapes go into it.
    pub fn add_to_sketch(&mut self, contours: &[sheetforge_core::Contour]) -> bool {
        if self.sketch_edit.is_none() {
            return false;
        }
        self.checkpoint();
        let tol = (3.0 / self.view.scale).max(1e-6);
        let cs = contours.to_vec();
        let dims = self.ix.pending_dims.take();
        let tangent_to = self.ix.pending_tangent.take();
        let mut placed: Vec<usize> = vec![];
        let placed_ref = &mut placed;
        let tool = self.tool;
        let rect_by = self.tool_opts.rect_by;
        let (line_by, slot_by, poly_by) = (self.tool_opts.line_by, self.tool_opts.slot_by, self.tool_opts.poly_by);
        let line_type = self.node.line_type;
        let slot_w = self.tool_opts.slot_width;
        let sides = self.tool_opts.sides;
        let middle = self.ix.pending_middle.take();
        // The formula typed for each size, if it was one.
        let exprs = std::mem::take(&mut self.ix.pending_exprs);
        let unit = self.doc.units.scale();
        // Lines drawn within 3° of level/plumb get H/V constraints; typed values become dimensions.
        self.with_sketch(None, move |s| {
            let new = s.append_drawn(&cs, tol, 3.0);
            *placed_ref = new.clone();
            if line_type > 0 {
                s.construction.extend(&new);
            }
            if line_type == 2 {
                s.centerlines.extend(&new);
            }
            let sized_from = s.constraints.len();
            if let (Some(prev), Some(&first)) = (tangent_to, new.first())
                && prev < s.curves.len()
            {
                s.constraints.push(Constraint::Tangent(prev, first));
            }
            match tool {
                Tool::Slot if matches!(slot_by, SlotBy::Arc3 | SlotBy::ArcCentre) => {
                    // The two long arcs go round one centre, and the ends are alike.
                    let mut arcs: Vec<usize> = new.iter().copied().filter(|&c| matches!(s.curves[c], Curve::Arc { .. })).collect();
                    arcs.sort_by(|a, b| s.radius_of(*b).unwrap_or(0.0).total_cmp(&s.radius_of(*a).unwrap_or(0.0)));
                    if let [big, small, e1, e2] = arcs[..] {
                        s.constraints.extend([Constraint::Concentric(big, small), Constraint::Equal(e1, e2)]);
                    }
                }
                Tool::Line if line_by == LineBy::Mid => {
                    if let (Some(m), Some(&l)) = (middle, new.first()) {
                        let p = s.point_at(m, 1e-6);
                        s.constraints.push(Constraint::Midpoint(p, l));
                    }
                }
                Tool::Slot => {
                    // Both ends the same size, the sides the slot's width apart, and a centre line.
                    let arcs: Vec<usize> = new.iter().copied().filter(|&c| matches!(s.curves[c], Curve::Arc { .. })).collect();
                    let sides: Vec<usize> = new.iter().copied().filter(|&c| matches!(s.curves[c], Curve::Line { .. })).collect();
                    if let ([a, b], [l, m]) = (&arcs[..], &sides[..]) {
                        let (Some(ca), Some(cb)) = (s.centre_of(*a), s.centre_of(*b)) else { return };
                        s.constraints.push(Constraint::Equal(*a, *b));
                        s.constraints.push(Constraint::LineDistance(*l, *m, slot_w));
                        s.curves.push(Curve::Line { a: ca, b: cb });
                        s.construction.push(s.curves.len() - 1);
                    }
                }
                Tool::Polygon if new.len() >= 3 => {
                    // Equal sides with their corners on a construction circle: it stays regular.
                    let corners: Vec<usize> = new.iter().filter_map(|&c| if let Curve::Line { a, .. } = s.curves[c] { Some(a) } else { None }).collect();
                    let keep: Vec<bool> = s.constraints.iter().map(|k| !matches!(k, Constraint::Horizontal(c) | Constraint::Vertical(c) if new.contains(c))).collect();
                    s.keep_only(&keep);
                    let mid = corners.iter().fold(V2::ZERO, |m, &p| m + s.points[p].p) * (1.0 / corners.len() as f64);
                    let r = corners.first().map_or(1.0, |&p| s.points[p].p.dist(mid));
                    let c = s.add_point(mid);
                    s.curves.push(Curve::Circle { c, r });
                    let ring = s.curves.len() - 1;
                    s.construction.push(ring);
                    for &p in &corners {
                        s.constraints.push(Constraint::PointOnCurve(p, ring));
                    }
                    for w in new.windows(2).take(new.len() - 2 + 1) {
                        s.constraints.push(Constraint::Equal(w[0], w[1]));
                    }
                }
                Tool::Rect if rect_by == RectBy::Centre && new.len() == 4 => s.add_rect_centre(&new),
                Tool::Rect if rect_by == RectBy::EdgeCentre && new.len() == 4 => {
                    if let Some(m) = middle
                        && let Some(&l) = new.iter().find(|&&l| s.curve_distance(l, m) < 1e-6)
                    {
                        let p = s.point_at(m, 1e-6);
                        s.constraints.push(Constraint::Midpoint(p, l));
                    }
                }
                Tool::Rect if new.len() == 4 && !s.constraints.iter().any(|k| matches!(k, Constraint::Horizontal(c) | Constraint::Vertical(c) if new.contains(c))) => {
                    // At an angle: nothing says it's square yet.
                    s.constraints.extend([Constraint::Perpendicular(new[0], new[1]), Constraint::Parallel(new[0], new[2]), Constraint::Parallel(new[1], new[3])]);
                }
                _ => {}
            }
            let Some((tool, v)) = dims else { return };
            let made = |s: &mut Sketch| {
                // In the order they were typed: the formula goes with its size.
                let mut from = sized_from;
                for (i, e) in exprs.iter().enumerate() {
                    let (Some(e), Some(v)) = (e, v.get(i).copied().flatten()) else { continue };
                    if let Some(k) = (from..s.constraints.len()).find(|&k| s.constraints[k].value() == Some(v)) {
                        let d = s.info_mut(k);
                        (d.expr, d.unit) = (e.clone(), unit);
                        from = k + 1;
                    }
                }
            };
            match tool {
                Tool::Line => {
                    if let (Some(l), Some(&c)) = (v[0], new.first()) {
                        s.constraints.push(Constraint::Length(c, l));
                    }
                }
                Tool::Rect if new.len() == 8 => {
                    // Rounded: the sizes run from side to side.
                    let lines: Vec<usize> = new.iter().copied().filter(|&c| s.curves[c].is_line()).collect();
                    let level = |s: &Sketch, c: usize| s.constraints.contains(&Constraint::Horizontal(c));
                    let (h, u): (Vec<usize>, Vec<usize>) = lines.iter().partition(|&&c| level(s, c));
                    for (v, l) in [(v[0], u), (v[1], h)] {
                        if let (Some(v), [a, b]) = (v, &l[..]) {
                            s.constraints.push(Constraint::LineDistance(*a, *b, v));
                        }
                    }
                }
                Tool::Rect if new.len() == 4 => {
                    if let Some(w) = v[0] {
                        s.constraints.push(Constraint::Length(new[0], w));
                    }
                    if let Some(h) = v[1] {
                        s.constraints.push(Constraint::Length(new[1], h));
                    }
                }
                // The centre line, and the circle the corners sit on, were added last.
                Tool::Polygon if poly_by == PolyBy::Edge => {
                    if let (Some(l), Some(&c)) = (v[0], new.first()) {
                        s.constraints.push(Constraint::Length(c, l));
                    }
                }
                Tool::Slot | Tool::Polygon if !matches!(slot_by, SlotBy::Arc3 | SlotBy::ArcCentre) || tool == Tool::Polygon => {
                    if let (Some(l), Some(c)) = (v[0], s.curves.len().checked_sub(1).filter(|c| s.construction.contains(c))) {
                        s.constraints.push(match tool {
                            Tool::Slot => Constraint::Length(c, match slot_by { SlotBy::Overall => (l - slot_w).max(1e-3), SlotBy::Centre => l * 2.0, _ => l }),
                            _ if poly_by == PolyBy::Outside => Constraint::Diameter(c, l * 2.0 / (std::f64::consts::PI / sides as f64).cos()),
                            _ => Constraint::Diameter(c, l * 2.0),
                        });
                    }
                }
                Tool::Arc => {
                    if let (Some(r), Some(&c)) = (v[0], new.first()) {
                        s.constraints.push(Constraint::Radius(c, r));
                    }
                }
                Tool::Circle => {
                    if let Some(d) = v[0] {
                        for &c in &new {
                            if matches!(s.curves[c], Curve::Circle { .. }) {
                                s.constraints.push(Constraint::Diameter(c, d));
                            }
                        }
                    }
                }
                _ => {}
            }
            made(s);
        });
        if matches!(self.tool, Tool::Line | Tool::Arc) {
            self.ix.chain_last = placed.last().copied();
        }
        true
    }

    /// Put something that isn't lines and arcs into the sketch: points, splines, ellipses, long
    /// construction lines. `f` returns the new curves.
    fn put(&mut self, f: impl FnOnce(&mut Sketch, f64) -> Vec<usize>) {
        self.checkpoint();
        let tol = (3.0 / self.view.scale).max(1e-6);
        let line_type = self.node.line_type;
        self.with_sketch(None, |s| {
            let (points, curves) = (s.points.len(), s.curves.len());
            let new = f(s, tol);
            if line_type > 0 {
                let more: Vec<usize> = new.iter().copied().filter(|c| !s.construction.contains(c)).collect();
                s.construction.extend(more);
            }
            if line_type == 2 {
                s.centerlines.extend(&new);
            }
            if !new.is_empty() {
                s.attach_new(points, curves);
            }
        });
    }

    /// The tools that place something other than lines and arcs. True: it was one of them.
    pub fn commit_free(&mut self, cur: V2) -> bool {
        let pts = self.ix.pts.clone();
        let vals = self.inline_values();
        match (self.tool, &pts[..]) {
            (Tool::Ellipse, &[c, m]) => {
                let d = (m - c).norm();
                let r = vals[0].unwrap_or(d.cross(cur - c).abs()).max(0.01);
                let major = self.ix.typed.first().copied().flatten();
                self.put(|s, tol| {
                    let c = s.point_at(c, tol);
                    let m = s.add_point(m);
                    s.curves.push(Curve::Ellipse { c, m, r });
                    let new = s.curves.len() - 1;
                    s.constraints.extend(major.map(|v| Constraint::Distance(c, m, v)));
                    s.constraints.extend(vals[0].map(|v| Constraint::Radius(new, v)));
                    vec![new]
                });
            }
            (Tool::XLine, _) => {
                let long = (self.doc.sheet.w + self.doc.sheet.h) * 1.5;
                let by = self.tool_opts.x_by;
                let (at, dir) = match (by, &pts[..]) {
                    (XBy::Level, _) => (cur, v2(1.0, 0.0)),
                    (XBy::Plumb, _) => (cur, v2(0.0, 1.0)),
                    (XBy::Two, &[a]) if !a.near(cur, 1e-6) => (a, (cur - a).norm()),
                    _ => return false,
                };
                let to = (by == XBy::Two).then_some(cur);
                self.put(|s, tol| {
                    // The points it was drawn through, so it stays on them.
                    let on: Vec<usize> = std::iter::once(at).chain(to).map(|p| s.point_at(p, tol)).collect();
                    let l = s.add_line(at - dir * long, at + dir * long, 0.0);
                    s.construction.push(l);
                    s.constraints.extend(on.into_iter().map(|p| Constraint::PointOnCurve(p, l)));
                    match by {
                        XBy::Level => s.constraints.push(Constraint::Horizontal(l)),
                        XBy::Plumb => s.constraints.push(Constraint::Vertical(l)),
                        XBy::Two => {}
                    }
                    vec![l]
                });
            }
            (Tool::Point, _) => {
                self.put(|s, tol| {
                    let n = s.points.len();
                    let p = s.point_at(cur, tol);
                    if p == n {
                        let on: Vec<usize> = (0..s.curves.len()).filter(|&c| !matches!(s.curves[c], Curve::Spline { .. }) && s.curve_distance(c, cur) < 1e-6).take(2).collect();
                        s.constraints.extend(on.into_iter().map(|c| Constraint::PointOnCurve(p, c)));
                    }
                    vec![]
                });
            }
            _ => return false,
        }
        self.ix.pts.clear();
        self.ix.inline = Default::default();
        self.ix.inline_focus = 0;
        self.end_chain();
        true
    }

    /// A spline through the clicked points.
    pub fn put_spline(&mut self, pts: &[V2], closed: bool) {
        self.put(|s, tol| {
            let mut ids: Vec<usize> = vec![];
            for &p in pts {
                let i = s.point_at(p, tol);
                if !ids.contains(&i) {
                    ids.push(i);
                }
            }
            if ids.len() < 2 {
                return vec![];
            }
            let closed = closed && ids.len() > 2;
            s.curves.push(Curve::Spline { pts: ids, closed });
            vec![s.curves.len() - 1]
        });
    }

    pub fn text_shape(&self, t: &sheetforge_core::text::TextSpec) -> Vec<sheetforge_core::Contour> {
        let mut t = t.clone();
        t.pos = V2::ZERO;
        Prim::Text(t).build(self.fonts.as_deref())
    }

    pub fn put_text(&mut self, at: V2) {
        let spec = self.tool_opts.text.clone();
        let shape = self.text_shape(&spec);
        if shape.is_empty() {
            self.status("Fonts are still loading. Try again in a second.".into());
            return;
        }
        self.put(|s, tol| {
            s.add_text(at, spec, shape, tol);
            vec![]
        });
        let p = self.open_sketch().and_then(|s| s.texts.last().map(|t| t.p));
        self.set_tool(Tool::Select);
        self.node.sel = p.map(NodeRef::Pt).into_iter().collect();
        self.status("Text placed. Change it in the sketch card; drag its corner point to move it.".into());
    }

    // ----------------------------------------------------------------------------------- hits

    /// The point or curve under the pointer (points win).
    pub fn geometry_hit(&self, screen: Pos2) -> Option<NodeRef> {
        let s = self.open_sketch()?;
        let v = &self.view;
        let k = if self.ix.touch { 2.0 } else { 1.0 };
        let near = s.points.iter().enumerate().map(|(i, p)| (v.w2s(p.p).distance(screen), i)).filter(|x| x.0 <= 8.0 * k).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, i)) = near {
            return Some(NodeRef::Pt(i));
        }
        let w = v.s2w(screen);
        let best = s.curves.iter().enumerate().map(|(i, c)| (curve_distance(s, c, w) * v.scale, i)).filter(|x| x.0 <= 6.0 * k as f64).min_by(|a, b| a.0.total_cmp(&b.0));
        best.map(|(_, i)| NodeRef::Cv(i))
    }

    /// Anything that can be picked: a dimension's number, geometry, a constraint's symbol.
    pub fn node_hit(&self, screen: Pos2) -> Option<NodeRef> {
        if let Some(ki) = self.dim_label_at(screen) {
            return Some(NodeRef::Con(ki));
        }
        self.geometry_hit(screen).or_else(|| self.glyph_at(screen).map(NodeRef::Con))
    }

    // ----------------------------------------------------------------------------------- input

    fn pick_in_sketch(&mut self, h: NodeRef, add: bool) {
        if !add {
            self.node.sel = vec![h];
        } else if let Some(i) = self.node.sel.iter().position(|x| *x == h) {
            self.node.sel.remove(i);
        } else {
            self.node.sel.push(h);
        }
    }

    pub fn node_input(&mut self, ui: &egui::Ui, resp: &egui::Response, pointer: Option<Pos2>) {
        self.prune_nodes();
        let mods = ui.input(|i| i.modifiers);
        let add = mods.shift || mods.command;
        if self.node.drag.is_none() {
            self.node.hover = pointer.and_then(|p| if self.node.mode.is_some() { self.geometry_hit(p) } else { self.node_hit(p) });
            // With Dimension on and nothing picked, a size can be clicked to change it.
            if self.node.mode == Some(SkMode::Dimension)
                && self.node.sel.is_empty()
                && let Some(k) = pointer.and_then(|p| self.dim_label_at(p))
            {
                self.node.hover = Some(NodeRef::Con(k));
            }
        }

        // Right-click: finish the current step, or a menu for what's under the pointer.
        if resp.secondary_clicked()
            && let Some(p) = pointer
        {
            self.node.menu_at = self.view.s2w(p);
            if self.node.mode.is_none()
                && let Some(h) = self.node_hit(p)
                && !self.node.sel.contains(&h)
            {
                self.node.sel = vec![h];
            }
        }
        if self.node.mode.is_some() {
            // Right-click ends the tool.
            if resp.secondary_clicked() {
                self.node.mode = None;
                self.node.mirror = None;
                self.node.form = None;
                self.node.new_dim = None;
                self.node.sel.clear();
            }
        } else {
            resp.context_menu(|ui| self.sketch_menu(ui));
        }

        if resp.drag_started_by(egui::PointerButton::Primary)
            && !self.ix.touch_pan
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            let hit = if self.node.mode.is_some() { None } else { self.node_hit(origin) };
            match hit {
                Some(h) => {
                    self.checkpoint();
                    self.node.drag = Some(h);
                    let from = self.view.s2w(origin);
                    let start = match (h, self.open_sketch()) {
                        (NodeRef::Cv(c), Some(s)) => s.curves[c].points().into_iter().map(|p| (p, s.points[p].p)).collect(),
                        (NodeRef::Con(k), Some(s)) => vec![(k, s.labels.get(k).copied().flatten().unwrap_or_else(|| self.default_label(k)))],
                        _ => vec![],
                    };
                    self.node.grab = Some((from, start));
                    if !self.node.sel.contains(&h) {
                        self.node.sel = vec![h];
                    }
                }
                None => self.node.box_from = Some(origin),
            }
        }
        if let Some(h) = self.node.drag
            && resp.dragged_by(egui::PointerButton::Primary)
        {
            let target = self.ix.snap.filter(|s| s.1 != crate::canvas::SnapKind::Grid).map(|s| s.0).unwrap_or_else(|| {
                let c = self.ix.cursor;
                if self.snap_grid && self.grid_size > 0.0 {
                    let g = self.grid_size;
                    v2((c.x / g).round() * g, (c.y / g).round() * g)
                } else {
                    c
                }
            });
            self.sketch_drag(h, target);
        }
        if resp.drag_stopped() {
            if let Some(h) = self.node.drag.take()
                && !matches!(h, NodeRef::Con(_))
            {
                self.with_sketch(None, |_| {});
                if let NodeRef::Pt(p) = h {
                    self.join_dropped(p);
                }
            }
            self.node.grab = None;
            if let (Some(a), Some(b)) = (self.node.box_from.take(), pointer) {
                match self.node.mode {
                    None => self.box_in_sketch(a, b, add),
                    Some(SkMode::Mirror) if self.node.mirror.is_none() => self.box_in_sketch(a, b, true),
                    Some(SkMode::Form) => self.box_in_sketch(a, b, true),
                    _ => {}
                }
            }
        }
        if resp.double_clicked()
            && let Some(p) = pointer
            && self.node.mode.is_none()
        {
            if let Some(ki) = self.dim_label_at(p) {
                self.open_dim_editor(ki);
            } else if let Some(NodeRef::Cv(c)) = self.geometry_hit(p) {
                // The whole outline it belongs to.
                self.node.sel = self.open_sketch().map(|s| s.chain(c).into_iter().map(NodeRef::Cv).collect()).unwrap_or_default();
            }
            return;
        }
        if resp.clicked_by(egui::PointerButton::Primary)
            && let Some(p) = pointer
        {
            if self.node.mode.is_some() {
                self.mode_click(p);
            } else {
                match self.node_hit(p) {
                    Some(h) => self.pick_in_sketch(h, add),
                    None if !add => self.node.sel.clear(),
                    None => {}
                }
            }
        }
        if !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) && !self.node.sel.is_empty() {
                self.node_delete();
            }
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) && self.node.mode == Some(SkMode::Mirror) {
                self.mirror_next();
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                // One step back at a time; the sketch itself stays open until Finish.
                if self.node.form.is_some() {
                    self.close_form();
                } else if !self.node.sel.is_empty() || self.node.mirror.is_some() {
                    self.node.sel.clear();
                    self.node.mirror = None;
                    self.node.new_dim = None;
                    self.node.last_esc = self.time;
                } else if self.node.mode.take().is_some() || self.time - self.node.last_esc > 0.6 {
                    self.node.last_esc = self.time;
                } else {
                    // Twice, quickly: done.
                    self.exit_sketch();
                }
            }
        }
    }

    fn box_in_sketch(&mut self, a: Pos2, b: Pos2, add: bool) {
        let bb = BBox::from_pts(self.view.s2w(a), self.view.s2w(b));
        // Left to right: only what's wholly inside. Right to left: anything it touches.
        let touch = b.x < a.x;
        let Some(s) = self.open_sketch() else { return };
        let mut got: Vec<NodeRef> = vec![];
        for (i, c) in s.curves.iter().enumerate() {
            let pts = flat(s, c, 1.0 / self.view.scale);
            let inside = if touch { pts.iter().any(|p| bb.contains(*p)) || pts.windows(2).any(|w| crosses(&bb, w[0], w[1])) } else { pts.iter().all(|p| bb.contains(*p)) };
            if inside {
                got.push(NodeRef::Cv(i));
            }
        }
        // A box round just a corner picks the corner.
        if got.is_empty() {
            got = s.points.iter().enumerate().filter(|(_, p)| bb.contains(p.p)).map(|(i, _)| NodeRef::Pt(i)).collect();
        }
        if !add {
            self.node.sel.clear();
        }
        for g in got {
            if !self.node.sel.contains(&g) {
                self.node.sel.push(g);
            }
        }
    }

    fn sketch_drag(&mut self, h: NodeRef, target: V2) {
        match h {
            NodeRef::Pt(pi) => self.with_sketch(Some((pi, target)), |_| {}),
            NodeRef::Con(k) => {
                // Move the dimension's text.
                let Some((from, start)) = self.node.grab.clone() else { return };
                let cur = self.ix.cursor;
                let Some(id) = self.sketch_edit else { return };
                if let Some(Prim::Sketch(s)) = self.doc.entity_mut(id).and_then(|e| e.prim.as_mut()) {
                    let n = s.constraints.len();
                    s.labels.resize(n, None);
                    if let (Some(l), Some(o)) = (s.labels.get_mut(k), start.first()) {
                        *l = Some(o.1 + (cur - from));
                    }
                }
            }
            NodeRef::Cv(ci) => {
                let Some((from, start)) = self.node.grab.clone() else { return };
                let Some(s) = self.open_sketch() else { return };
                if let Curve::Circle { c, .. } = s.curves[ci] {
                    // A circle's edge changes its size, unless a dimension holds it.
                    let r = target.dist(s.points[c].p);
                    let sized = s.constraints.iter().any(|k| matches!(k, Constraint::Radius(x, _) | Constraint::Diameter(x, _) if *x == ci));
                    if !sized && r > 1e-3 {
                        self.with_sketch(None, |s| {
                            if let Curve::Circle { r: rr, .. } = &mut s.curves[ci] {
                                *rr = r;
                            }
                        });
                    }
                    return;
                }
                let d = target - from;
                let Some(&(lead, was)) = start.last() else { return };
                self.with_sketch(Some((lead, was + d)), |s| {
                    for (p, q) in &start {
                        if !s.points[*p].fixed {
                            s.points[*p].p = *q + d;
                        }
                    }
                });
            }
        }
    }

    pub fn node_delete(&mut self) {
        if self.sketch_edit.is_none() {
            return;
        }
        // A drag in progress points at what's about to be removed.
        self.node.drag = None;
        self.checkpoint();
        let (mut pts, mut cvs) = self.picked_geometry();
        let mut cons: Vec<usize> = self.node.sel.iter().filter_map(|r| if let NodeRef::Con(i) = r { Some(*i) } else { None }).collect();
        pts.sort_unstable();
        cvs.sort_unstable();
        cons.sort_unstable();
        self.with_sketch(None, move |s| {
            for k in cons.into_iter().rev() {
                if k < s.constraints.len() {
                    s.take_out(k);
                }
            }
            // Points that only these curves used go with them.
            let used = |s: &Sketch, p: usize| s.texts.iter().any(|t| t.p == p) || s.curves.iter().any(|c| c.points().contains(&p));
            let was: Vec<usize> = cvs.iter().filter(|&&c| c < s.curves.len()).flat_map(|&c| s.curves[c].points()).collect();
            for ci in cvs.into_iter().rev() {
                if ci < s.curves.len() {
                    s.remove_curve(ci);
                }
            }
            pts.extend(was.into_iter().filter(|&p| !used(s, p)));
            pts.sort_unstable();
            pts.dedup();
            for pi in pts.into_iter().rev() {
                if pi < s.points.len() && s.origin != Some(pi) {
                    s.remove_point(pi);
                }
            }
        });
        self.node.sel.clear();
    }
}

fn crosses(bb: &BBox, a: V2, b: V2) -> bool {
    let c = [bb.min, v2(bb.max.x, bb.min.y), bb.max, v2(bb.min.x, bb.max.y)];
    let s = Seg::Line { a, b };
    (0..4).any(|i| !sheetforge_core::geom::seg_intersections(&s, &Seg::Line { a: c[i], b: c[(i + 1) % 4] }).is_empty())
}

/// An ellipse or spline of the sketch as arcs.
fn free(s: &Sketch, c: &Curve) -> Option<sheetforge_core::Contour> {
    s.curves.iter().position(|x| std::ptr::eq(x, c)).filter(|_| c.is_free()).map(|i| s.free_path(i))
}

/// A curve as points in drawing coordinates.
pub(crate) fn flat(s: &Sketch, c: &Curve, tol: f64) -> Vec<V2> {
    if let Some(f) = free(s, c) {
        let mut pts = f.flatten(tol.max(1e-4));
        if f.closed && let Some(&a) = pts.first() {
            pts.push(a);
        }
        return pts;
    }
    match *c {
        Curve::Circle { c, r } => (0..=72).map(|i| s.points[c].p + V2::from_angle(i as f64 / 72.0 * std::f64::consts::TAU) * r).collect(),
        _ => {
            let Some(sg) = curve_seg(s, c) else { return vec![] };
            let mut pts = vec![sg.start()];
            sg.flatten_into(tol.max(1e-4), &mut pts);
            pts
        }
    }
}

pub(crate) fn curve_seg(s: &Sketch, c: &Curve) -> Option<Seg> {
    match *c {
        Curve::Line { a, b } => Some(Seg::Line { a: s.points[a].p, b: s.points[b].p }),
        Curve::Arc { c, a, b } => {
            let pc = s.points[c].p;
            let (pa, pb) = (s.points[a].p, s.points[b].p);
            let start = (pa - pc).angle();
            let mut sweep = (pb - pc).angle() - start;
            while sweep <= 1e-9 {
                sweep += std::f64::consts::TAU;
            }
            Some(Seg::Arc { a: pa, b: pb, c: pc, r: pa.dist(pc), start, sweep })
        }
        _ => None,
    }
}

pub(crate) fn curve_distance(s: &Sketch, c: &Curve, w: V2) -> f64 {
    match *c {
        Curve::Circle { c, r } => ((w - s.points[c].p).len() - r).abs(),
        Curve::Ellipse { .. } | Curve::Spline { .. } => free(s, c).map_or(f64::INFINITY, |f| f.distance(w)),
        _ => curve_seg(s, c).map(|sg| sg.closest(w).1).unwrap_or(f64::INFINITY),
    }
}

/// Middle of a curve and the direction square to it there.
pub(crate) fn curve_mid(s: &Sketch, c: &Curve) -> (V2, V2) {
    match (c, curve_seg(s, c)) {
        (_, Some(sg)) => (sg.at(0.5), sg.tangent(0.5).norm().perp()),
        (&Curve::Circle { c, r }, _) => (s.points[c].p + v2(0.0, r), v2(0.0, 1.0)),
        (Curve::Ellipse { .. } | Curve::Spline { .. }, _) => free(s, c).filter(|f| f.seg_count() > 0).map_or((V2::ZERO, v2(0.0, 1.0)), |f| {
            let g = f.seg(f.seg_count() / 2);
            (g.at(0.5), g.tangent(0.5).norm().perp())
        }),
        _ => (V2::ZERO, v2(0.0, 1.0)),
    }
}

/// Bulge of the arc from `a` to `b` whose middle passes near `m` (straight when close to the chord).
pub(crate) fn bulge_through(a: V2, b: V2, m: V2, scale: f64) -> f64 {
    let d = b - a;
    let half = d.len() / 2.0;
    if half < 1e-9 {
        return 0.0;
    }
    let h = d.cross(m - a) / d.len(); // signed: positive = left of the chord
    if (h * scale).abs() < 4.0 {
        return 0.0;
    }
    // Positive bulge (CCW) puts the arc on the right of the chord.
    (-h / half).clamp(-20.0, 20.0)
}

/// A label's box on screen.
pub(crate) fn label_rect(text: &str, pos: Pos2) -> Rect {
    Rect::from_center_size(pos, egui::vec2(text.chars().count() as f32 * 7.0 + 10.0, 18.0))
}
