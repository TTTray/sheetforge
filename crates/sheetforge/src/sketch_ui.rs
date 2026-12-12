//! Point editing and sketch mode.
//!
//! * **Points tool** (N): click any shape to show its nodes. Drag nodes, drag the round
//!   mid-segment handles to bend a segment into an arc (drag back to straighten it), double-click
//!   a segment to add a node, Delete removes selected nodes. Exact X/Y in the side panel.
//! * **Sketch mode**: shapes converted to a sketch keep their points shared between lines and
//!   arcs and are held by constraints (horizontal, tangent, equal…) and dimensions. Dragging a
//!   point re-solves the sketch. All the normal draw tools add geometry to the open sketch.

use crate::app::{App, len_edit};
use crate::canvas::Tool;
use crate::theme;
use egui::{Color32, Pos2, Rect, RichText, Shape, Stroke, pos2, vec2};
use sheetforge_core::Id;
use sheetforge_core::doc::Prim;
use sheetforge_core::geom::{Seg, V2, Vertex, v2};
use sheetforge_core::sketch::{Constraint, Curve, SolveReport, Sketch};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NodeRef {
    /// Plain path vertex (contour, vertex).
    Vert(usize, usize),
    /// Plain path segment mid handle (contour, segment).
    Mid(usize, usize),
    /// Sketch point.
    Pt(usize),
    /// Sketch curve.
    Cv(usize),
}

#[derive(Default)]
pub struct NodeState {
    pub target: Option<Id>,
    pub sel: Vec<NodeRef>,
    pub drag: Option<NodeRef>,
    pub hover: Option<NodeRef>,
    pub report: Option<SolveReport>,
    /// In-place dimension editor: (constraint index, text, screen position, just opened).
    pub edit_dim: Option<(usize, String, Pos2, bool)>,
    /// Fillet radius and offset distance for the sketch tools (mm; 0 = not set yet).
    pub fillet_r: f64,
    pub offset_d: f64,
}

/// Where each constraint's label goes: (constraint index, text, centre, is a dimension).
pub fn constraint_labels(s: &Sketch, v: &crate::canvas::View, u: sheetforge_core::Units) -> Vec<(usize, String, Pos2, bool)> {
    let mut out = vec![];
    let mut stack: std::collections::HashMap<usize, f32> = Default::default();
    // Symmetry pairs on one mirror line share a single "Sym ×n" tag.
    let mut sym_count: std::collections::HashMap<usize, usize> = Default::default();
    for k in &s.constraints {
        if let Constraint::Symmetric(_, _, l) = *k {
            *sym_count.entry(l).or_insert(0) += 1;
        }
    }
    let mut sym_done: std::collections::HashSet<usize> = Default::default();
    for (ki, k) in s.constraints.iter().enumerate() {
        if let Constraint::Symmetric(_, _, l) = *k
            && !sym_done.insert(l)
        {
            continue;
        }
        let (text, curve) = match *k {
            Constraint::Horizontal(c) => ("H".to_string(), c),
            Constraint::Vertical(c) => ("V".to_string(), c),
            Constraint::Parallel(a, _) => ("∥".to_string(), a),
            Constraint::Perpendicular(a, _) => ("⊥".to_string(), a),
            Constraint::Equal(a, _) => ("=".to_string(), a),
            Constraint::Tangent(a, _) => ("T".to_string(), a),
            Constraint::Symmetric(_, _, l) => (if sym_count[&l] > 1 { format!("Sym ×{}", sym_count[&l]) } else { "Sym".to_string() }, l),
            Constraint::Length(c, val) => (u.fmt(val), c),
            Constraint::Radius(c, val) => (if matches!(s.curves.get(c), Some(Curve::Circle { .. })) { format!("Ø{}", u.fmt(val * 2.0)) } else { format!("R{}", u.fmt(val)) }, c),
            Constraint::Angle(a, _, deg) => (format!("{deg:.1}°"), a),
            Constraint::Distance(a, b, val) | Constraint::HDistance(a, b, val) | Constraint::VDistance(a, b, val) => {
                let (pa, pb) = (s.points[a].p, s.points[b].p);
                out.push((ki, u.fmt(val), v.w2s(pa.lerp(pb, 0.5)) + vec2(0.0, -10.0), true));
                continue;
            }
            _ => continue,
        };
        let Some(c) = s.curves.get(curve) else { continue };
        let (mid, normal) = curve_mid(s, c);
        let off = stack.entry(curve).or_insert(0.0);
        let pos = v.w2s(mid) + vec2(normal.x as f32, -normal.y as f32) * (12.0 + *off);
        *off += 13.0;
        out.push((ki, text, pos, k.value().is_some()));
    }
    out
}

fn label_rect(text: &str, pos: Pos2) -> Rect {
    Rect::from_center_size(pos, vec2(text.chars().count() as f32 * 7.0 + 8.0, 16.0))
}

const PINK: Color32 = Color32::from_rgb(236, 112, 190);

impl App {
    pub fn node_mode(&self) -> bool {
        self.tool == Tool::Points || (self.sketch_edit.is_some() && self.tool == Tool::Select)
    }

    fn node_target(&self) -> Option<Id> {
        self.sketch_edit.or(self.node.target)
    }

    /// Drop picked points and segments that no longer exist: the shape was simplified,
    /// trimmed, undone or replaced since they were picked.
    pub fn prune_nodes(&mut self) {
        let (verts, pts, cvs, ks): (Vec<usize>, usize, usize, usize) = match self.node_target().and_then(|id| self.doc.entity(id)) {
            Some(e) => {
                let v = e.contours.iter().map(|c| c.verts.len()).collect();
                match &e.prim {
                    Some(Prim::Sketch(s)) => (v, s.points.len(), s.curves.len(), s.constraints.len()),
                    _ => (v, 0, 0, 0),
                }
            }
            None => (vec![], 0, 0, 0),
        };
        let ok = |r: &NodeRef| match *r {
            NodeRef::Vert(c, v) | NodeRef::Mid(c, v) => verts.get(c).is_some_and(|&n| v < n),
            NodeRef::Pt(i) => i < pts,
            NodeRef::Cv(i) => i < cvs,
        };
        self.node.sel.retain(ok);
        if self.node.drag.is_some_and(|r| !ok(&r)) {
            self.node.drag = None;
        }
        if self.node.hover.is_some_and(|r| !ok(&r)) {
            self.node.hover = None;
        }
        if self.node.edit_dim.as_ref().is_some_and(|d| d.0 >= ks) {
            self.node.edit_dim = None;
        }
    }

    pub fn sketch_of(&self, id: Id) -> Option<&Sketch> {
        match self.doc.entity(id).and_then(|e| e.prim.as_ref()) {
            Some(Prim::Sketch(s)) => Some(s),
            _ => None,
        }
    }

    /// Run `f` on the sketch being edited, then re-solve and rebuild its contours.
    pub(crate) fn with_sketch(&mut self, drag: Option<(usize, V2)>, f: impl FnOnce(&mut Sketch)) {
        let Some(id) = self.node_target() else { return };
        let Some(e) = self.doc.entity_mut(id) else { return };
        let Some(Prim::Sketch(s)) = &mut e.prim else { return };
        f(s);
        let r = s.solve(drag);
        e.contours = s.contours();
        self.node.report = Some(r);
    }

    pub fn enter_sketch(&mut self, id: Id) {
        self.ix.align_refs.clear();
        self.end_chain();
        if self.sketch_of(id).is_none() {
            return;
        }
        self.sketch_edit = Some(id);
        self.node.target = Some(id);
        self.node.sel.clear();
        self.sel = vec![id];
        if !matches!(self.tool, Tool::Select | Tool::Line | Tool::Polyline | Tool::Rect | Tool::Circle | Tool::Arc | Tool::Slot) {
            self.tool = Tool::Select;
        }
        let r = self.sketch_of(id).map(|s| SolveReport { converged: true, residual: 0.0, dof: s.dof(), iterations: 0 });
        self.node.report = r;
        self.status("Editing sketch — select points/curves and add constraints; Esc or Finish when done".into());
    }

    pub fn exit_sketch(&mut self) {
        self.ix.align_refs.clear();
        self.end_chain();
        if let Some(id) = self.sketch_edit.take() {
            self.sel = vec![id];
        }
        self.node.sel.clear();
        self.node.drag = None;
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
        let cs: Vec<_> = ents.iter().flat_map(|e| e.contours.clone()).collect();
        let mut sk = Sketch::from_contours(&cs);
        sk.solve(None);
        self.checkpoint();
        self.doc.remove_entities(&self.sel.clone());
        let contours = sk.contours();
        let id = self.doc.add_entity(ents[0].layer, contours, Some(Prim::Sketch(sk)));
        self.doc.entity_mut(id).unwrap().group = ents[0].group;
        self.enter_sketch(id);
    }

    pub fn new_sketch(&mut self) {
        self.checkpoint();
        let layer = self.active_layer();
        let id = self.doc.add_entity(layer, vec![], Some(Prim::Sketch(Sketch::default())));
        self.enter_sketch(id);
        self.set_tool(Tool::Line);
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
        // Lines drawn within 3° of level/plumb get H/V constraints; typed values become dimensions.
        self.with_sketch(None, move |s| {
            let new = s.append_drawn(&cs, tol, 3.0);
            *placed_ref = new.clone();
            if let (Some(prev), Some(&first)) = (tangent_to, new.first())
                && prev < s.curves.len()
            {
                s.constraints.push(Constraint::Tangent(prev, first));
            }
            let Some((tool, v)) = dims else { return };
            match tool {
                Tool::Line => {
                    if let (Some(l), Some(&c)) = (v[0], new.first()) {
                        s.constraints.push(Constraint::Length(c, l));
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
                Tool::Circle => {
                    if let Some(d) = v[0] {
                        for &c in &new {
                            if matches!(s.curves[c], Curve::Circle { .. }) {
                                s.constraints.push(Constraint::Radius(c, d / 2.0));
                            }
                        }
                    }
                }
                _ => {}
            }
        });
        if self.tool == Tool::Line {
            self.ix.chain_last = placed.last().copied();
        }
        true
    }

    // ----------------------------------------------------------------------------------- hits

    pub fn node_hit(&self, screen: Pos2) -> Option<NodeRef> {
        let id = self.node_target()?;
        let e = self.doc.entity(id)?;
        let v = &self.view;
        let near = |p: V2, px: f32| v.w2s(p).distance(screen) <= px;
        if let Some(Prim::Sketch(s)) = &e.prim {
            // Points first (on top), then curves.
            let mut best: Option<(f32, NodeRef)> = None;
            for (i, p) in s.points.iter().enumerate() {
                let d = v.w2s(p.p).distance(screen);
                if d <= 8.0 && best.is_none_or(|b| d < b.0) {
                    best = Some((d, NodeRef::Pt(i)));
                }
            }
            if best.is_some() {
                return best.map(|b| b.1);
            }
            let w = v.s2w(screen);
            for (i, c) in s.curves.iter().enumerate() {
                let d = curve_distance(s, c, w) * v.scale;
                if d <= 6.0 && best.is_none_or(|b| (d as f32) < b.0) {
                    best = Some((d as f32, NodeRef::Cv(i)));
                }
            }
            return best.map(|b| b.1);
        }
        for (ci, c) in e.contours.iter().enumerate() {
            for (vi, vt) in c.verts.iter().enumerate() {
                if near(vt.p, 8.0) {
                    return Some(NodeRef::Vert(ci, vi));
                }
            }
        }
        for (ci, c) in e.contours.iter().enumerate() {
            for si in 0..c.seg_count() {
                if near(c.seg(si).at(0.5), 7.0) {
                    return Some(NodeRef::Mid(ci, si));
                }
            }
        }
        None
    }

    // ----------------------------------------------------------------------------------- input

    pub fn node_input(&mut self, ui: &egui::Ui, resp: &egui::Response, pointer: Option<Pos2>) {
        self.prune_nodes();
        let mods = ui.input(|i| i.modifiers);
        self.node.hover = pointer.and_then(|p| self.node_hit(p));
        let sketch = self.node_target().and_then(|id| self.sketch_of(id)).is_some();

        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
            && let Some(h) = self.node_hit(origin)
            && !matches!(h, NodeRef::Cv(_))
        {
            self.checkpoint();
            self.node.drag = Some(h);
            if !self.node.sel.contains(&h) {
                self.node.sel = vec![h];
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
            self.node_move(h, target);
        }
        if resp.drag_stopped() {
            if self.node.drag.take().is_some() && sketch {
                self.with_sketch(None, |_| {});
            }
        }
        if resp.double_clicked()
            && let Some(p) = pointer
        {
            if let Some(id) = self.sketch_edit
                && let Some(s) = self.sketch_of(id)
            {
                let u = self.doc.units;
                let hit = constraint_labels(s, &self.view, u).into_iter().find(|(_, t, c, dim)| *dim && label_rect(t, *c).contains(p));
                if let Some((ki, _, c, _)) = hit {
                    let k = s.constraints[ki];
                    let val = k.value().unwrap_or(0.0);
                    let circle = matches!(k, Constraint::Radius(ci, _) if matches!(s.curves.get(ci), Some(Curve::Circle { .. })));
                    let text = if k.is_angle() { format!("{val:.2}") } else { u.fmt(if circle { val * 2.0 } else { val }) };
                    self.node.edit_dim = Some((ki, text, c, true));
                    return;
                }
            }
            self.node_insert(p);
            return;
        }
        if resp.clicked_by(egui::PointerButton::Primary)
            && let Some(p) = pointer
        {
            match self.node_hit(p) {
                Some(h) => {
                    if mods.shift || mods.command {
                        if let Some(i) = self.node.sel.iter().position(|x| *x == h) {
                            self.node.sel.remove(i);
                        } else {
                            self.node.sel.push(h);
                        }
                    } else {
                        self.node.sel = vec![h];
                    }
                }
                None => {
                    if self.sketch_edit.is_some() {
                        if !mods.shift {
                            self.node.sel.clear();
                        }
                    } else {
                        // Pick another shape to edit.
                        let hit = self.pick(p, self.tol());
                        self.node.target = hit;
                        self.node.sel.clear();
                        self.sel = hit.into_iter().collect();
                    }
                }
            }
        }
        if !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) && !self.node.sel.is_empty() {
                self.node_delete();
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                if !self.node.sel.is_empty() {
                    self.node.sel.clear();
                } else if self.sketch_edit.is_some() {
                    self.exit_sketch();
                } else {
                    self.set_tool(Tool::Select);
                }
            }
        }
    }

    fn node_move(&mut self, h: NodeRef, target: V2) {
        let Some(id) = self.node_target() else { return };
        match h {
            NodeRef::Pt(pi) => {
                self.with_sketch(Some((pi, target)), |_| {});
            }
            NodeRef::Vert(ci, vi) => {
                if let Some(e) = self.doc.entity_mut(id)
                    && let Some(c) = e.contours.get_mut(ci)
                {
                    e.prim = None;
                    c.verts[vi].p = target;
                }
            }
            NodeRef::Mid(ci, si) => {
                if let Some(e) = self.doc.entity_mut(id)
                    && let Some(c) = e.contours.get_mut(ci)
                {
                    e.prim = None;
                    let n = c.verts.len();
                    let a = c.verts[si].p;
                    let b = c.verts[(si + 1) % n].p;
                    c.verts[si].b = bulge_through(a, b, target, self.view.scale);
                }
            }
            NodeRef::Cv(_) => {}
        }
    }

    fn node_insert(&mut self, screen: Pos2) {
        let Some(id) = self.node_target() else { return };
        let w = self.view.s2w(screen);
        if self.sketch_of(id).is_some() {
            // Split the nearest line in two at the click.
            let Some(s) = self.sketch_of(id) else { return };
            let best = s
                .curves
                .iter()
                .enumerate()
                .filter(|(_, c)| matches!(c, Curve::Line { .. }))
                .map(|(i, c)| (i, curve_distance(s, c, w)))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((ci, d)) = best
                && d * self.view.scale < 8.0
            {
                self.checkpoint();
                self.with_sketch(None, |s| {
                    if let Curve::Line { a, b } = s.curves[ci] {
                        let pa = s.points[a].p;
                        let pb = s.points[b].p;
                        let t = ((w - pa).dot(pb - pa) / (pb - pa).len2().max(1e-12)).clamp(0.05, 0.95);
                        let m = s.add_point(pa.lerp(pb, t));
                        s.constraints.retain(|k| !k.curves().contains(&ci));
                        s.curves[ci] = Curve::Line { a, b: m };
                        s.curves.push(Curve::Line { a: m, b });
                    }
                });
            }
            return;
        }
        let Some(e) = self.doc.entity(id) else { return };
        let mut best: Option<(usize, usize, f64, f64)> = None;
        for (ci, c) in e.contours.iter().enumerate() {
            if let Some((si, t, d)) = c.closest(w)
                && best.is_none_or(|b| d < b.3)
            {
                best = Some((ci, si, t, d));
            }
        }
        let Some((ci, si, t, d)) = best else { return };
        if d * self.view.scale > 8.0 {
            return;
        }
        self.checkpoint();
        let e = self.doc.entity_mut(id).unwrap();
        e.prim = None;
        let c = &mut e.contours[ci];
        let seg = c.seg(si);
        let (b1, b2) = seg.split_bulges(t);
        c.verts[si].b = b1;
        c.verts.insert(si + 1, Vertex { p: seg.at(t), b: b2 });
        self.node.sel = vec![NodeRef::Vert(ci, si + 1)];
        self.status("Point added".into());
    }

    pub fn node_delete(&mut self) {
        let Some(id) = self.node_target() else { return };
        // A drag in progress points at what's about to be removed.
        self.node.drag = None;
        self.checkpoint();
        if self.sketch_of(id).is_some() {
            let mut pts: Vec<usize> = self.node.sel.iter().filter_map(|r| if let NodeRef::Pt(i) = r { Some(*i) } else { None }).collect();
            let mut cvs: Vec<usize> = self.node.sel.iter().filter_map(|r| if let NodeRef::Cv(i) = r { Some(*i) } else { None }).collect();
            pts.sort_unstable();
            cvs.sort_unstable();
            self.with_sketch(None, move |s| {
                for ci in cvs.into_iter().rev() {
                    if ci < s.curves.len() {
                        s.remove_curve(ci);
                    }
                }
                for pi in pts.into_iter().rev() {
                    if pi < s.points.len() {
                        s.remove_point(pi);
                    }
                }
            });
        } else {
            let mut verts: Vec<(usize, usize)> = self.node.sel.iter().filter_map(|r| if let NodeRef::Vert(c, v) = r { Some((*c, *v)) } else { None }).collect();
            verts.sort_unstable();
            if let Some(e) = self.doc.entity_mut(id) {
                e.prim = None;
                for (ci, vi) in verts.into_iter().rev() {
                    let Some(c) = e.contours.get_mut(ci) else { continue };
                    if c.verts.len() <= 2 {
                        continue;
                    }
                    let n = c.verts.len();
                    let prev = (vi + n - 1) % n;
                    c.verts[prev].b = 0.0;
                    c.verts.remove(vi);
                }
            }
        }
        self.node.sel.clear();
    }

    // ----------------------------------------------------------------------------------- constraints

    /// Fillet / mirror / offset on the current selection.
    pub fn sketch_op(&mut self, what: &str) {
        let Some(id) = self.sketch_edit else { return };
        if self.sketch_of(id).is_none() {
            return;
        }
        let pts: Vec<usize> = self.node.sel.iter().filter_map(|r| if let NodeRef::Pt(i) = r { Some(*i) } else { None }).collect();
        let cvs: Vec<usize> = self.node.sel.iter().filter_map(|r| if let NodeRef::Cv(i) = r { Some(*i) } else { None }).collect();
        let (r, d) = (self.node.fillet_r, self.node.offset_d);
        self.checkpoint();
        let mut result: Result<String, String> = Err(String::new());
        match what {
            "fillet" => {
                if pts.is_empty() {
                    result = Err("Fillet: select corner points (where two lines meet)".into());
                } else {
                    // Highest index first so removing a corner point doesn't shift the others.
                    let mut pts = pts.clone();
                    pts.sort_unstable_by(|a, b| b.cmp(a));
                    self.with_sketch(None, |s| {
                        let mut n = 0;
                        let mut err = None;
                        for p in pts {
                            match s.fillet_point(p, r) {
                                Ok(_) => n += 1,
                                Err(e) => err = Some(e),
                            }
                        }
                        result = if n > 0 { Ok(format!("Rounded {n} corner(s)")) } else { Err(format!("Fillet: {}", err.unwrap_or_default())) };
                    });
                }
            }
            "mirror" => {
                if cvs.len() < 2 {
                    result = Err("Mirror: select the curves, then the mirror line last".into());
                } else {
                    let axis = *cvs.last().unwrap();
                    let rest = cvs[..cvs.len() - 1].to_vec();
                    self.with_sketch(None, |s| {
                        result = s.mirror(&rest, axis).map(|n| format!("Mirrored {} curve(s) — the copies follow the originals", n.len())).map_err(|e| format!("Mirror: {e}"));
                    });
                }
            }
            _ => {
                if cvs.is_empty() {
                    result = Err("Offset: select lines, arcs or circles".into());
                } else {
                    self.with_sketch(None, |s| {
                        result = s.offset_curves(&cvs, d).map(|n| format!("Offset {} new curve(s)", n.len())).map_err(|e| format!("Offset: {e}"));
                    });
                }
            }
        }
        match result {
            Ok(m) => {
                self.node.sel.clear();
                self.status(m);
            }
            Err(e) => {
                self.rollback();
                self.status(e);
            }
        }
    }

    /// Add a dimension for the selection and start typing its value right away (D).
    pub fn dimension_and_edit(&mut self) {
        let Some(id) = self.sketch_edit else { return };
        let before = self.sketch_of(id).map(|s| s.constraints.len()).unwrap_or(0);
        self.apply_constraint("dimension");
        let Some(s) = self.sketch_of(id) else { return };
        if s.constraints.len() <= before {
            return;
        }
        let ki = s.constraints.len() - 1;
        let u = self.doc.units;
        let k = s.constraints[ki];
        let val = k.value().unwrap_or(0.0);
        let circle = matches!(k, Constraint::Radius(ci, _) if matches!(s.curves.get(ci), Some(Curve::Circle { .. })));
        let text = if k.is_angle() { format!("{val:.2}") } else { u.fmt(if circle { val * 2.0 } else { val }) };
        let pos = constraint_labels(s, &self.view, u).into_iter().find(|l| l.0 == ki).map(|l| l.2).unwrap_or(self.view.rect.center());
        self.node.edit_dim = Some((ki, text, pos, true));
        self.status("Type the value and press Enter".into());
    }

    pub fn apply_constraint(&mut self, what: &str) {
        self.prune_nodes();
        let Some(id) = self.sketch_edit else { return };
        let Some(s) = self.sketch_of(id) else { return };
        let pts: Vec<usize> = self.node.sel.iter().filter_map(|r| if let NodeRef::Pt(i) = r { Some(*i) } else { None }).collect();
        let cvs: Vec<usize> = self.node.sel.iter().filter_map(|r| if let NodeRef::Cv(i) = r { Some(*i) } else { None }).collect();
        let lines: Vec<usize> = cvs.iter().copied().filter(|&c| matches!(s.curves[c], Curve::Line { .. })).collect();
        let round: Vec<usize> = cvs.iter().copied().filter(|&c| !matches!(s.curves[c], Curve::Line { .. })).collect();
        let mut add: Vec<Constraint> = vec![];
        let mut merge: Option<(usize, usize)> = None;
        let mut toggle_fix = false;
        let mut msg: Option<String> = None;
        match what {
            "horizontal" | "vertical" => {
                for &l in &lines {
                    add.push(if what == "horizontal" { Constraint::Horizontal(l) } else { Constraint::Vertical(l) });
                }
                if lines.is_empty() && pts.len() == 2 {
                    add.push(if what == "horizontal" { Constraint::VDistance(pts[0], pts[1], 0.0) } else { Constraint::HDistance(pts[0], pts[1], 0.0) });
                }
            }
            "parallel" | "perpendicular" if lines.len() == 2 => add.push(if what == "parallel" { Constraint::Parallel(lines[0], lines[1]) } else { Constraint::Perpendicular(lines[0], lines[1]) }),
            "equal" if cvs.len() == 2 => add.push(Constraint::Equal(cvs[0], cvs[1])),
            "tangent" if cvs.len() == 2 => add.push(Constraint::Tangent(cvs[0], cvs[1])),
            "coincident" => {
                if pts.len() == 2 {
                    merge = Some((pts[0], pts[1]));
                } else if pts.len() == 1 && cvs.len() == 1 {
                    add.push(Constraint::PointOnCurve(pts[0], cvs[0]));
                }
            }
            "midpoint" if pts.len() == 1 && lines.len() == 1 => add.push(Constraint::Midpoint(pts[0], lines[0])),
            "fix" => toggle_fix = !pts.is_empty(),
            "symmetric" if pts.len() == 2 && lines.len() == 1 => add.push(Constraint::Symmetric(pts[0], pts[1], lines[0])),
            "construction" if !cvs.is_empty() => {
                let cvs2 = cvs.clone();
                self.checkpoint();
                self.with_sketch(None, move |s| {
                    for c in cvs2 {
                        if let Some(i) = s.construction.iter().position(|&x| x == c) {
                            s.construction.remove(i);
                        } else {
                            s.construction.push(c);
                        }
                    }
                });
                return;
            }
            "dimension" => {
                if lines.len() == 2 {
                    let d1 = line_dir(s, lines[0]);
                    let d2 = line_dir(s, lines[1]);
                    add.push(Constraint::Angle(lines[0], lines[1], d1.cross(d2).atan2(d1.dot(d2)).abs().to_degrees()));
                } else if lines.len() == 1 && pts.is_empty() {
                    add.push(Constraint::Length(lines[0], line_dir(s, lines[0]).len()));
                } else if round.len() == 1 {
                    let r = match s.curves[round[0]] {
                        Curve::Circle { r, .. } => r,
                        Curve::Arc { c, a, .. } => s.points[a].p.dist(s.points[c].p),
                        _ => 0.0,
                    };
                    add.push(Constraint::Radius(round[0], r));
                } else if pts.len() == 2 {
                    add.push(Constraint::Distance(pts[0], pts[1], s.points[pts[0]].p.dist(s.points[pts[1]].p)));
                }
            }
            _ => {}
        }
        if add.is_empty() && merge.is_none() && !toggle_fix {
            msg = Some(match what {
                "horizontal" | "vertical" => "Select line(s), or two points".into(),
                "parallel" | "perpendicular" => "Select two lines".into(),
                "equal" => "Select two lines, or two arcs/circles".into(),
                "tangent" => "Select a line and an arc/circle, or two arcs".into(),
                "coincident" => "Select two points, or a point and a curve".into(),
                "midpoint" => "Select a point and a line".into(),
                "symmetric" => "Select two points and the line to mirror across".into(),
                "construction" => "Select curves to make them construction geometry".into(),
                "fix" => "Select points to fix in place".into(),
                _ => "Dimension: select a line (length), circle/arc (radius), two points (distance) or two lines (angle)".into(),
            });
        }
        if let Some(m) = msg {
            self.status(m);
            return;
        }
        self.checkpoint();
        let sel_pts = pts.clone();
        self.with_sketch(None, move |s| {
            if let Some((keep, drop)) = merge {
                // Replace `drop` with `keep` everywhere, then remove it.
                for c in &mut s.curves {
                    match c {
                        Curve::Line { a, b } => {
                            for x in [a, b] {
                                if *x == drop {
                                    *x = keep;
                                }
                            }
                        }
                        Curve::Arc { c, a, b } => {
                            for x in [c, a, b] {
                                if *x == drop {
                                    *x = keep;
                                }
                            }
                        }
                        Curve::Circle { c, .. } => {
                            if *c == drop {
                                *c = keep;
                            }
                        }
                    }
                }
                s.constraints.push(Constraint::Coincident(keep, drop));
            }
            if toggle_fix {
                let all_fixed = sel_pts.iter().all(|&p| s.points[p].fixed);
                for &p in &sel_pts {
                    s.points[p].fixed = !all_fixed;
                }
            }
            s.constraints.extend(add);
        });
        if let Some(r) = self.node.report
            && !r.converged
        {
            self.rollback();
            self.status("That constraint conflicts with the others — not added".into());
            return;
        }
        if what == "dimension" {
            self.status("Dimension added — set its value in the side panel".into());
        }
    }

    // ----------------------------------------------------------------------------------- drawing

    pub fn draw_nodes(&self, p: &egui::Painter) {
        let Some(id) = self.node_target() else { return };
        let Some(e) = self.doc.entity(id) else { return };
        let v = &self.view;
        let sel = |r: NodeRef| self.node.sel.contains(&r);
        let hov = |r: NodeRef| self.node.hover == Some(r);
        if let Some(Prim::Sketch(s)) = &e.prim {
            // Closed profiles shaded (what will be cut out as a part).
            for (verts, idx) in crate::makers_ui::metal_meshes(&e.contours).iter() {
                let mut mesh = egui::Mesh::default();
                for q in verts {
                    mesh.colored_vertex(v.w2s(*q), theme::ACCENT.gamma_multiply(0.10));
                }
                for t in idx.chunks(3) {
                    if t.len() == 3 {
                        mesh.add_triangle(t[0], t[1], t[2]);
                    }
                }
                p.add(Shape::mesh(mesh));
            }
            // Curves: white once nothing can move (fully constrained), blue while free.
            let full = self.node.report.is_some_and(|r| r.converged && r.dof == 0);
            let col = if full { egui::Color32::WHITE } else { theme::BLUE };
            for (i, c) in s.curves.iter().enumerate() {
                if !s.construction.contains(&i) {
                    p.add(Shape::line(curve_points(s, c, v), Stroke::new(1.6, col)));
                }
            }
            // Curves (highlight selection / hover).
            for (i, c) in s.curves.iter().enumerate() {
                let r = NodeRef::Cv(i);
                if sel(r) || hov(r) {
                    let pts = curve_points(s, c, v);
                    p.add(Shape::line(pts, Stroke::new(if sel(r) { 3.0 } else { 2.0 }, if sel(r) { PINK } else { theme::HOVER })));
                }
            }
            // Construction curves: dashed.
            for &ci in &s.construction {
                if let Some(c) = s.curves.get(ci) {
                    let pts = curve_points(s, c, v);
                    p.add(Shape::dashed_line(&pts, Stroke::new(1.2, theme::TEXT_DIM), 6.0, 4.0));
                }
            }
            // Dimension guide lines between points.
            for k in &s.constraints {
                if let Constraint::Distance(a, b, _) | Constraint::HDistance(a, b, _) | Constraint::VDistance(a, b, _) = *k {
                    p.line_segment([v.w2s(s.points[a].p), v.w2s(s.points[b].p)], Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.5)));
                }
            }
            // Constraint glyphs and dimension values (double-click a value to edit it).
            for (ki, text, pos, dim) in constraint_labels(s, v, self.doc.units) {
                if self.node.edit_dim.as_ref().is_some_and(|e| e.0 == ki) {
                    continue;
                }
                let font = egui::FontId::proportional(if dim { 11.5 } else { 10.5 });
                let galley = p.layout_no_wrap(text, font, if dim { theme::ACCENT } else { theme::OK });
                let r = Rect::from_center_size(pos, galley.size() + vec2(6.0, 2.0));
                p.rect_filled(r, 3.0, theme::PANEL.gamma_multiply(0.9));
                if dim {
                    p.rect_stroke(r, 3.0, Stroke::new(1.0, theme::ACCENT_DIM), egui::StrokeKind::Middle);
                }
                p.galley(r.min + vec2(3.0, 1.0), galley, theme::TEXT);
            }
            for (i, pt) in s.points.iter().enumerate() {
                let r = NodeRef::Pt(i);
                let q = v.w2s(pt.p);
                let rect = Rect::from_center_size(q, vec2(7.0, 7.0));
                let fill = if pt.fixed { theme::ORANGE } else if sel(r) { PINK } else { theme::PANEL };
                p.rect_filled(rect, 1.0, fill);
                p.rect_stroke(rect, 1.0, Stroke::new(if hov(r) { 2.0 } else { 1.2 }, if sel(r) { PINK } else { theme::ACCENT }), egui::StrokeKind::Middle);
            }
            return;
        }
        for (ci, c) in e.contours.iter().enumerate() {
            for si in 0..c.seg_count() {
                let r = NodeRef::Mid(ci, si);
                let m = v.w2s(c.seg(si).at(0.5));
                p.circle_filled(m, if hov(r) { 4.5 } else { 3.5 }, if sel(r) { PINK } else { theme::PANEL_HI });
                p.circle_stroke(m, if hov(r) { 4.5 } else { 3.5 }, Stroke::new(1.0, theme::TEXT_DIM));
            }
            for (vi, vt) in c.verts.iter().enumerate() {
                let r = NodeRef::Vert(ci, vi);
                let q = v.w2s(vt.p);
                let rect = Rect::from_center_size(q, vec2(8.0, 8.0));
                p.rect_filled(rect, 1.0, if sel(r) { PINK } else { theme::PANEL });
                p.rect_stroke(rect, 1.0, Stroke::new(if hov(r) { 2.0 } else { 1.3 }, if sel(r) { PINK } else { theme::ACCENT }), egui::StrokeKind::Middle);
            }
        }
    }

    // ----------------------------------------------------------------------------------- panels

    /// The in-place editor for a dimension value (opened by double-clicking it).
    pub fn dim_editor(&mut self, ui: &mut egui::Ui) {
        let Some((ki, mut text, pos, first)) = self.node.edit_dim.take() else { return };
        let mut done: Option<bool> = None; // Some(true) = apply, Some(false) = cancel
        egui::Area::new(egui::Id::NULL.with("dim_editor")).fixed_pos(pos - vec2(45.0, 11.0)).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(theme::PANEL_HI).stroke(Stroke::new(1.0, theme::ACCENT)).corner_radius(4).inner_margin(3).show(ui, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(90.0).font(egui::TextStyle::Monospace));
                if first {
                    r.request_focus();
                }
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    done = Some(true);
                } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) || (r.lost_focus() && !first) {
                    done = Some(r.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) && !first);
                }
            });
        });
        match done {
            None => self.node.edit_dim = Some((ki, text, pos, false)),
            Some(false) => {}
            Some(true) => {
                let Some(id) = self.sketch_edit else { return };
                let Some(k) = self.sketch_of(id).and_then(|s| s.constraints.get(ki).copied()) else { return };
                let circle = matches!(k, Constraint::Radius(ci, _) if matches!(self.sketch_of(id).and_then(|s| s.curves.get(ci)), Some(Curve::Circle { .. })));
                let val = if k.is_angle() { text.trim().trim_end_matches('°').parse::<f64>().ok() } else { sheetforge_core::sketch::parse_length(&text, self.doc.units.scale()).map(|v| if circle { v / 2.0 } else { v }) };
                match val {
                    Some(v) => {
                        let before = self.doc.clone();
                        self.with_sketch(None, |s| s.constraints[ki].set_value(v));
                        if self.node.report.is_some_and(|r| !r.converged) {
                            self.doc = before;
                            self.status("That value can't be reached with the other constraints".into());
                        } else {
                            self.push_undo(before);
                        }
                    }
                    None => self.status(format!("Couldn't read \"{text}\" — try 2.5, 3/4, 1 1/2, 25mm")),
                }
            }
        }
    }

    pub fn sketch_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("SKETCH").strong().color(theme::ACCENT));
            // Finish first, so it never wraps onto a row of its own.
            if ui.button(RichText::new("✔ Finish").strong()).on_hover_text("Finish sketch (Esc)").clicked() {
                self.exit_sketch();
            }
            if let Some(r) = self.node.report {
                let (txt, col) = if !r.converged {
                    ("Conflicting constraints".to_string(), theme::ERR)
                } else if r.dof == 0 {
                    ("Fully constrained ✔".to_string(), theme::OK)
                } else {
                    (format!("{} degree(s) of freedom", r.dof), theme::WARN)
                };
                ui.label(RichText::new(txt).color(col));
            }
            ui.separator();
            for (key, label, tip) in [
                ("horizontal", "H", "Horizontal: lines, or two points level"),
                ("vertical", "V", "Vertical: lines, or two points aligned"),
                ("parallel", "∥", "Parallel: two lines"),
                ("perpendicular", "⊥", "Perpendicular: two lines"),
                ("tangent", "T", "Tangent: line + arc/circle, or two arcs"),
                ("equal", "=", "Equal length or radius"),
                ("coincident", "⦿", "Coincident: merge two points, or put a point on a curve"),
                ("midpoint", "Mid", "Midpoint: point + line"),
                ("symmetric", "Sym", "Symmetric: two points mirrored across a line"),
                ("construction", "Constr", "Toggle construction (reference) geometry — solved and shown dashed, never cut"),
                ("fix", "Fix", "Lock selected points in place (toggle)"),
                ("dimension", "Dim", "Dimension: line length, radius, point distance, or angle between lines"),
            ] {
                if ui.button(RichText::new(label).strong()).on_hover_text(tip).clicked() {
                    self.apply_constraint(key);
                }
            }
            ui.separator();
            let u = self.doc.units;
            if self.node.fillet_r <= 0.0 {
                self.node.fillet_r = 0.25 * 25.4;
            }
            if self.node.offset_d == 0.0 {
                self.node.offset_d = 0.25 * 25.4;
            }
            if ui.button(RichText::new("Fillet").strong()).on_hover_text("Round the selected corner point(s) — tangent arcs with a radius dimension").clicked() {
                self.sketch_op("fillet");
            }
            crate::app::len_edit(ui, "r", &mut self.node.fillet_r, u);
            if ui.button(RichText::new("Mirror").strong()).on_hover_text("Mirror the selected curves across the line you selected last. The copy stays symmetric when you edit.").clicked() {
                self.sketch_op("mirror");
            }
            if ui.button(RichText::new("Offset").strong()).on_hover_text("Offset the selected curves (+ outward / left, − inward). Circles stay concentric.").clicked() {
                self.sketch_op("offset");
            }
            crate::app::len_edit(ui, "", &mut self.node.offset_d, u);
            ui.separator();
            for (t, n) in [(Tool::Select, "Select"), (Tool::Line, "Line"), (Tool::Polyline, "Polyline"), (Tool::Rect, "Rect"), (Tool::Circle, "Circle"), (Tool::Arc, "Arc"), (Tool::Trim, "Trim")] {
                if ui.selectable_label(self.tool == t, n).clicked() {
                    self.set_tool(t);
                }
            }
        });
    }

    /// Side panel while point-editing or sketching.
    pub fn node_panel(&mut self, ui: &mut egui::Ui) {
        self.prune_nodes();
        let Some(id) = self.node_target() else {
            ui.heading("Points");
            ui.label(RichText::new("Click a shape to show its points.\n\n• Drag a square to move a point\n• Drag a round handle to bend a segment into an arc (drag back to straighten)\n• Double-click a segment to add a point\n• Delete removes selected points\n• Convert to sketch for constraints & dimensions").color(theme::TEXT_DIM));
            return;
        };
        let u = self.doc.units;
        if self.sketch_of(id).is_some() {
            ui.heading("Sketch");
            if let Some(r) = self.node.report {
                ui.label(if r.dof == 0 { RichText::new("Fully constrained").color(theme::OK) } else { RichText::new(format!("{} degree(s) of freedom left", r.dof)).color(theme::WARN) });
            }
            // Selected point coordinates.
            if let Some(NodeRef::Pt(pi)) = self.node.sel.first().copied() {
                let p = self.sketch_of(id).map(|s| s.points[pi].p).unwrap_or_default();
                let mut q = p;
                ui.horizontal(|ui| {
                    ui.label("Point");
                    len_edit(ui, "X", &mut q.x, u);
                    len_edit(ui, "Y", &mut q.y, u);
                });
                if q != p {
                    self.checkpoint_coalesce("sketch_pt", self.doc.clone());
                    self.with_sketch(Some((pi, q)), |_| {});
                    self.with_sketch(None, |_| {});
                }
            }
            ui.add_space(6.0);
            crate::theme::section_label(ui, "Constraints & dimensions");
            let cons = self.sketch_of(id).map(|s| s.constraints.clone()).unwrap_or_default();
            let mut remove = None;
            let mut set: Option<(usize, f64)> = None;
            // Dimensions first (they're what you edit), then geometric constraints.
            let mut order: Vec<usize> = (0..cons.len()).collect();
            order.sort_by_key(|&i| if cons[i].value().is_some() { 0 } else { 1 });
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for i in order {
                    let k = &cons[i];
                    ui.horizontal(|ui| {
                        ui.label(k.label());
                        if let Some(val) = k.value() {
                            if k.is_angle() {
                                let mut d = val;
                                if ui.add(egui::DragValue::new(&mut d).speed(0.5).suffix("°")).changed() {
                                    set = Some((i, d));
                                }
                            } else {
                                let is_circle_r = matches!(k, Constraint::Radius(c, _) if matches!(self.sketch_of(id).and_then(|s| s.curves.get(*c)), Some(Curve::Circle { .. })));
                                let mut shown = if is_circle_r { val * 2.0 } else { val };
                                if is_circle_r {
                                    ui.label("Ø");
                                }
                                if len_edit(ui, "", &mut shown, u).changed() {
                                    set = Some((i, if is_circle_r { shown / 2.0 } else { shown }));
                                }
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("×").clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                }
            });
            // Info on the selected curve.
            if let Some(NodeRef::Cv(ci)) = self.node.sel.first().copied()
                && let Some(s) = self.sketch_of(id)
                && let Some(c) = s.curves.get(ci)
            {
                let txt = match *c {
                    Curve::Line { a, b } => format!("Line, length {} {}", u.fmt(s.points[a].p.dist(s.points[b].p)), u.suffix()),
                    Curve::Arc { c, a, .. } => format!("Arc, radius {} {}", u.fmt(s.points[a].p.dist(s.points[c].p)), u.suffix()),
                    Curve::Circle { r, .. } => format!("Circle, Ø {} {}", u.fmt(r * 2.0), u.suffix()),
                };
                ui.label(RichText::new(txt).color(theme::ACCENT));
                if ui.button("Dimension it").clicked() {
                    self.apply_constraint("dimension");
                }
            }
            if let Some((i, val)) = set {
                let before = self.doc.clone();
                self.with_sketch(None, |s| s.constraints[i].set_value(val));
                if self.node.report.is_some_and(|r| !r.converged) {
                    self.doc = before;
                    self.status("That value can't be reached with the other constraints".into());
                } else {
                    self.checkpoint_coalesce(&format!("dim{i}"), before);
                }
            }
            if let Some(i) = remove {
                self.checkpoint();
                self.with_sketch(None, |s| {
                    s.constraints.remove(i);
                });
            }
            ui.add_space(6.0);
            ui.label(RichText::new("Click points/curves (Shift adds), then a constraint button. Drag points to try the sketch: it stays solved.").small().color(theme::TEXT_DIM));
            if ui.button("Finish sketch").clicked() {
                self.exit_sketch();
            }
            return;
        }
        ui.heading("Points");
        let Some(e) = self.doc.entity(id).cloned() else { return };
        let n: usize = e.contours.iter().map(|c| c.verts.len()).sum();
        ui.label(RichText::new(format!("{n} points in {} path(s)", e.contours.len())).color(theme::TEXT_DIM));
        match self.node.sel.first().copied() {
            Some(NodeRef::Vert(ci, vi)) => {
                let p = e.contours[ci].verts[vi].p;
                let mut q = p;
                ui.horizontal(|ui| {
                    len_edit(ui, "X", &mut q.x, u);
                    len_edit(ui, "Y", &mut q.y, u);
                });
                if q != p {
                    let before = self.doc.clone();
                    if let Some(e) = self.doc.entity_mut(id) {
                        e.prim = None;
                        e.contours[ci].verts[vi].p = q;
                    }
                    self.checkpoint_coalesce("nodexy", before);
                }
                ui.horizontal(|ui| {
                    let rid = egui::Id::NULL.with("corner_r");
                    let mut r: f64 = ui.ctx().data_mut(|d| *d.get_temp_mut_or_insert_with(rid, || 0.25 * 25.4));
                    len_edit(ui, "R", &mut r, u);
                    ui.ctx().data_mut(|d| d.insert_temp(rid, r));
                    for (label, chamfer) in [("Fillet", false), ("Chamfer", true)] {
                        if ui.button(label).on_hover_text("Round off / cut off this corner").clicked() {
                            self.checkpoint();
                            if let Some(e) = self.doc.entity_mut(id) {
                                e.prim = None;
                                e.contours[ci] = sheetforge_core::curves::fillet_vertex(&e.contours[ci], vi, r, chamfer);
                            }
                            self.node.sel.clear();
                        }
                    }
                });
                if ui.button("Delete point").clicked() {
                    self.node_delete();
                }
            }
            Some(NodeRef::Mid(ci, si)) => {
                let b = e.contours[ci].verts[si].b;
                ui.horizontal(|ui| {
                    if ui.selectable_label(b == 0.0, "Straight").clicked() && b != 0.0 {
                        self.checkpoint();
                        if let Some(e) = self.doc.entity_mut(id) {
                            e.prim = None;
                            e.contours[ci].verts[si].b = 0.0;
                        }
                    }
                    if ui.selectable_label(b != 0.0, "Arc").clicked() && b == 0.0 {
                        self.checkpoint();
                        if let Some(e) = self.doc.entity_mut(id) {
                            e.prim = None;
                            e.contours[ci].verts[si].b = 0.25;
                        }
                    }
                });
                if b != 0.0 {
                    let mut sweep = (4.0 * b.atan()).to_degrees();
                    if ui.add(egui::DragValue::new(&mut sweep).speed(1.0).range(-359.0..=359.0).suffix("° sweep")).changed() {
                        let before = self.doc.clone();
                        if let Some(e) = self.doc.entity_mut(id) {
                            e.contours[ci].verts[si].b = (sweep.to_radians() / 4.0).tan();
                        }
                        self.checkpoint_coalesce("sweep", before);
                    }
                }
            }
            _ => {
                ui.label(RichText::new("Click a point or a round segment handle.").color(theme::TEXT_DIM));
            }
        }
        ui.add_space(8.0);
        if ui.button("Convert to sketch (constraints)").clicked() {
            self.sel = vec![id];
            self.convert_selection_to_sketch();
        }
    }
}

fn line_dir(s: &Sketch, ci: usize) -> V2 {
    match s.curves[ci] {
        Curve::Line { a, b } => s.points[b].p - s.points[a].p,
        _ => V2::ZERO,
    }
}

fn curve_seg(s: &Sketch, c: &Curve) -> Option<Seg> {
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
        Curve::Circle { .. } => None,
    }
}

fn curve_distance(s: &Sketch, c: &Curve, w: V2) -> f64 {
    match *c {
        Curve::Circle { c, r } => ((w - s.points[c].p).len() - r).abs(),
        _ => curve_seg(s, c).map(|sg| sg.closest(w).1).unwrap_or(f64::INFINITY),
    }
}

fn curve_mid(s: &Sketch, c: &Curve) -> (V2, V2) {
    match *c {
        Curve::Circle { c, r } => (s.points[c].p + v2(0.0, r), v2(0.0, 1.0)),
        _ => {
            let sg = curve_seg(s, c).unwrap();
            let t = sg.tangent(0.5);
            (sg.at(0.5), t.perp())
        }
    }
}

fn curve_points(s: &Sketch, c: &Curve, v: &crate::canvas::View) -> Vec<Pos2> {
    let tol = (0.6 / v.scale).max(1e-4);
    let mut pts = vec![];
    match *c {
        Curve::Circle { c, r } => {
            let ctr = s.points[c].p;
            for i in 0..=64 {
                pts.push(v.w2s(ctr + V2::from_angle(i as f64 / 64.0 * std::f64::consts::TAU) * r));
            }
        }
        _ => {
            if let Some(sg) = curve_seg(s, c) {
                pts.push(v.w2s(sg.start()));
                let mut tmp = vec![];
                sg.flatten_into(tol, &mut tmp);
                pts.extend(tmp.into_iter().map(|q| v.w2s(q)));
            }
        }
    }
    pts
}

/// Bulge of the arc from `a` to `b` whose middle passes near `m` (straight when close to the chord).
fn bulge_through(a: V2, b: V2, m: V2, scale: f64) -> f64 {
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

#[allow(dead_code)]
fn _unused(_: Pos2) -> Pos2 {
    pos2(0.0, 0.0)
}
