//! Node editing (the Modify tab): click a shape and its nodes appear, drag or box-select them,
//! right-click a node or a piece of line for everything that can be done to it, and "Find
//! problems" to track down little loops, specks, spikes and gaps.

use crate::sketch_tools::count;
use crate::app::{App, len_edit};
use crate::canvas::{SnapKind, Tool};
use crate::node_torchmate::{NODE_BLUE, NODE_RED, node_mark};
use crate::theme;
use egui::{Color32, Pos2, Rect, RichText, Shape, Stroke, vec2};
use sheetforge_core::doc::Prim;
use sheetforge_core::geom::{BBox, Seg, V2, v2};
use sheetforge_core::nodes::{self, Problem, ProblemKind, ProblemLimits};
use sheetforge_core::{Contour, Id};
use std::collections::BTreeMap;

/// A node, or the segment that starts at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NRef {
    pub ent: Id,
    pub c: usize,
    pub i: usize,
    pub seg: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Node(NRef),
    /// The round handle in the middle of a segment.
    Bend(NRef),
    Seg(NRef),
}

enum Drag {
    /// Where the pointer grabbed, the grabbed node's own position, and every moving node's start.
    Move { from: V2, grab: Option<V2>, start: Vec<(Id, usize, usize, V2)> },
    Bend(NRef),
}

#[derive(Default)]
pub struct NodeEdit {
    pub sel: Vec<NRef>,
    hover: Option<Hit>,
    drag: Option<Drag>,
    box_from: Option<Pos2>,
    /// Where the right-click menu was opened (drawing coordinates).
    pub menu_at: V2,
    /// Fillet radius (mm; 0 = not set yet).
    pub radius: f64,
    /// Results of Find problems; None = not looking.
    pub problems: Option<Vec<Problem>>,
    /// The drawing changed since `problems` was worked out.
    pub stale: bool,
    pub only_selected: bool,
    pub current: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeOp {
    Delete,
    Insert,
    Break,
    Smooth,
    Sharpen,
    Line,
    Arc,
    Merge,
    JoinMeet,
    JoinLine,
    StretchLine,
    StretchArc,
    LevelH,
    LevelV,
    Fillet,
    Chamfer,
    SelectPath,
    SelectAll,
    /// One side straight, the other leaving it smoothly.
    Tangent,
    /// The path (and its cut) starts here.
    Start,
    /// The path runs the other way.
    Reverse,
    /// All of the path's nodes on one circle.
    Circle,
}

impl NodeOp {
    pub fn from_name(s: &str) -> Option<NodeOp> {
        use NodeOp::*;
        Some(match s {
            "delete" => Delete,
            "insert" => Insert,
            "break" => Break,
            "smooth" => Smooth,
            "sharpen" => Sharpen,
            "line" => Line,
            "arc" => Arc,
            "merge" => Merge,
            "join" => JoinMeet,
            "join_line" => JoinLine,
            "stretch_line" => StretchLine,
            "stretch_arc" => StretchArc,
            "level_h" => LevelH,
            "level_v" => LevelV,
            "fillet" => Fillet,
            "chamfer" => Chamfer,
            "select_path" => SelectPath,
            "select_all" => SelectAll,
            "tangent" => Tangent,
            "start" => Start,
            "reverse" => Reverse,
            "circle" => Circle,
            _ => return None,
        })
    }
}

impl NodeEdit {
    /// Forget everything that points into the drawing by position.
    pub fn reset(&mut self) {
        self.sel.clear();
        self.hover = None;
        self.drag = None;
        self.box_from = None;
        self.stale = true;
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    /// Is this one of the nodes being dragged right now? (Snapping skips those.)
    pub fn moving(&self, ent: Id, c: usize, i: usize) -> bool {
        match &self.drag {
            Some(Drag::Move { start, .. }) => start.iter().any(|s| (s.0, s.1, s.2) == (ent, c, i)),
            Some(Drag::Bend(r)) => r.ent == ent && r.c == c,
            None => false,
        }
    }
}

impl App {
    /// Editing nodes of plain shapes (not a sketch).
    pub fn node_mode(&self) -> bool {
        self.tool == Tool::Points && self.sketch_edit.is_none()
    }

    fn path_of(&self, r: NRef) -> Option<&Contour> {
        self.doc.entity(r.ent)?.contours.get(r.c)
    }

    /// Drop picked nodes that no longer exist.
    pub fn prune_node_sel(&mut self) {
        let mut sel = std::mem::take(&mut self.nodes.sel);
        sel.retain(|r| self.sel.contains(&r.ent) && self.path_of(*r).is_some_and(|c| r.i < if r.seg { c.seg_count() } else { c.verts.len() }));
        self.nodes.sel = sel;
    }

    /// Picked nodes and segments per path.
    fn picked(&self) -> BTreeMap<(Id, usize), (Vec<usize>, Vec<usize>)> {
        let mut m: BTreeMap<(Id, usize), (Vec<usize>, Vec<usize>)> = BTreeMap::new();
        for r in &self.nodes.sel {
            let e = m.entry((r.ent, r.c)).or_default();
            if r.seg { e.1.push(r.i) } else { e.0.push(r.i) }
        }
        m
    }

    /// Every node a move takes along: picked nodes plus both ends of picked segments.
    fn moving_nodes(&self) -> Vec<(Id, usize, usize, V2)> {
        let mut out: Vec<(Id, usize, usize, V2)> = vec![];
        let mut seen = std::collections::HashSet::new();
        for r in &self.nodes.sel {
            let Some(c) = self.path_of(*r) else { continue };
            let n = c.verts.len();
            for i in if r.seg { vec![r.i, (r.i + 1) % n] } else { vec![r.i] } {
                if seen.insert((r.ent, r.c, i)) {
                    out.push((r.ent, r.c, i, c.verts[i].p));
                }
            }
        }
        out
    }

    /// Sketches keep their constraints, so their nodes are edited in the Sketch tab.
    fn sketch_in_sel(&self) -> Option<Id> {
        self.sel.iter().copied().find(|id| self.sketch_of(*id).is_some())
    }

    fn blocked_by_sketch(&mut self) -> bool {
        let hit = self.nodes.sel.iter().any(|r| self.sketch_of(r.ent).is_some());
        if hit {
            self.status("This shape is a sketch: edit it on the Sketch tab, or use \"Turn into a plain path\" in the side panel first".into());
        }
        hit
    }

    // ------------------------------------------------------------------------------------ hits

    /// Is the bend handle of this segment worth showing (long enough on screen)?
    fn bend_shown(&self, s: &Seg) -> bool {
        // (With a mouse the line itself bends when it's dragged.)
        self.ix.touch && s.length() * self.view.scale > 34.0
    }

    pub fn node_hit_at(&self, screen: Pos2) -> Option<Hit> {
        let v = &self.view;
        let w = v.s2w(screen);
        let k = if self.ix.touch { 2.0 } else { 1.0 };
        let (rn, rb, rs) = (8.0 * k / v.scale, 7.0 * k / v.scale, 6.0 * k / v.scale);
        let mut node: Option<(f64, NRef)> = None;
        let mut bend: Option<(f64, NRef)> = None;
        let mut seg: Option<(f64, NRef)> = None;
        for id in &self.sel {
            let Some(e) = self.doc.entity(*id) else { continue };
            for (ci, c) in e.contours.iter().enumerate() {
                if !c.bbox().expand(rn).contains(w) {
                    continue;
                }
                for (i, vt) in c.verts.iter().enumerate() {
                    let d = vt.p.dist(w);
                    if d <= rn && node.is_none_or(|b| d < b.0) {
                        node = Some((d, NRef { ent: *id, c: ci, i, seg: false }));
                    }
                }
                for i in 0..c.seg_count() {
                    let s = c.seg(i);
                    let r = NRef { ent: *id, c: ci, i, seg: true };
                    if self.bend_shown(&s) {
                        let d = s.at(0.5).dist(w);
                        if d <= rb && bend.is_none_or(|b| d < b.0) {
                            bend = Some((d, r));
                        }
                    }
                    let d = s.closest(w).1;
                    if d <= rs && seg.is_none_or(|b| d < b.0) {
                        seg = Some((d, r));
                    }
                }
            }
        }
        node.map(|x| Hit::Node(x.1)).or(bend.map(|x| Hit::Bend(x.1))).or(seg.map(|x| Hit::Seg(x.1)))
    }

    fn pick_node(&mut self, r: NRef, add: bool) {
        if !add {
            self.nodes.sel = vec![r];
        } else if let Some(i) = self.nodes.sel.iter().position(|x| *x == r) {
            self.nodes.sel.remove(i);
        } else {
            self.nodes.sel.push(r);
        }
    }

    // ----------------------------------------------------------------------------------- input

    pub fn node_edit_input(&mut self, ui: &egui::Ui, resp: &egui::Response, pointer: Option<Pos2>) {
        self.prune_node_sel();
        let mods = ui.input(|i| i.modifiers);
        let add = mods.shift || mods.command;
        self.nodes.hover = pointer.filter(|_| self.nodes.drag.is_none()).and_then(|p| self.node_hit_at(p));

        if resp.secondary_clicked()
            && let Some(p) = pointer
        {
            self.nodes.menu_at = self.view.s2w(p);
            let mut hit = self.node_hit_at(p);
            if hit.is_none()
                && let Some(id) = self.pick(p, self.tol())
                && !self.sel.contains(&id)
            {
                // A shape that isn't open yet: open it, and take the bit under the pointer.
                self.sel = vec![id];
                self.nodes.sel.clear();
                hit = self.node_hit_at(p);
            }
            if let Some(Hit::Node(r) | Hit::Bend(r) | Hit::Seg(r)) = hit
                && !self.nodes.sel.contains(&r)
            {
                self.nodes.sel = vec![r];
            }
        }
        if self.node_wheel(ui, pointer) {
            return;
        }
        resp.context_menu(|ui| self.node_menu(ui));
        if matches!(self.nodes.drag, Some(Drag::Bend(_))) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if matches!(self.nodes.hover, Some(Hit::Seg(_) | Hit::Bend(_))) && self.nodes.drag.is_none() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }

        if resp.drag_started_by(egui::PointerButton::Primary)
            && !self.ix.touch_pan
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            match self.node_hit_at(origin) {
                // Pulling a line bends it (Shift moves it).
                Some(Hit::Bend(r) | Hit::Seg(r)) if !add => {
                    self.nodes.sel = vec![r];
                    if !self.blocked_by_sketch() {
                        self.checkpoint();
                        self.nodes.drag = Some(Drag::Bend(r));
                    }
                }
                Some(Hit::Node(r) | Hit::Seg(r) | Hit::Bend(r)) if !add || r.seg || self.nodes.sel.contains(&r) => {
                    if !self.nodes.sel.contains(&r) {
                        self.nodes.sel = vec![r];
                    }
                    if !self.blocked_by_sketch() {
                        let grab = if r.seg { None } else { self.path_of(r).map(|c| c.verts[r.i].p) };
                        self.checkpoint();
                        self.nodes.drag = Some(Drag::Move { from: self.view.s2w(origin), grab, start: self.moving_nodes() });
                    }
                }
                _ => self.nodes.box_from = Some(origin),
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary) && self.nodes.drag.is_some() {
            self.node_drag_to();
        }
        if resp.drag_stopped() {
            if let Some(Drag::Move { start, .. }) = self.nodes.drag.take() {
                self.join_dropped_end(&start);
                self.nodes.stale = true;
            }
            if let (Some(a), Some(b)) = (self.nodes.box_from.take(), pointer) {
                self.box_nodes(a, b, add);
            }
        }
        if resp.double_clicked()
            && let Some(p) = pointer
        {
            if let Some(Hit::Seg(r) | Hit::Bend(r)) = self.node_hit_at(p) {
                self.nodes.sel = vec![r];
                self.nodes.menu_at = self.view.s2w(p);
                self.node_op(NodeOp::Insert);
            }
            return;
        }
        if resp.clicked_by(egui::PointerButton::Primary)
            && let Some(p) = pointer
        {
            match self.node_hit_at(p) {
                Some(Hit::Node(r) | Hit::Bend(r) | Hit::Seg(r)) => self.pick_node(r, add),
                None => match self.pick(p, self.tol()) {
                    Some(id) if add => {
                        if !self.sel.contains(&id) {
                            self.sel.push(id);
                        }
                    }
                    Some(id) => {
                        self.nodes.sel.clear();
                        if !self.sel.contains(&id) {
                            self.sel = vec![id];
                        }
                    }
                    None if !add => {
                        // First click clears the picked nodes, the next one puts the shape away.
                        if self.nodes.sel.is_empty() {
                            self.sel.clear();
                        }
                        self.nodes.sel.clear();
                    }
                    None => {}
                },
            }
        }
        if !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) {
                if self.nodes.sel.is_empty() { self.delete_selection() } else { self.node_op(NodeOp::Delete) }
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                if !self.nodes.sel.is_empty() {
                    self.nodes.sel.clear();
                } else if !self.sel.is_empty() {
                    self.sel.clear();
                } else if self.nodes.problems.is_some() {
                    self.nodes.problems = None;
                } else {
                    self.set_tool(Tool::Select);
                }
            }
        }
    }

    fn node_drag_to(&mut self) {
        let cur = self.ix.cursor;
        let snap = self.ix.snap.filter(|s| s.1 != SnapKind::Grid).map(|s| s.0);
        let grid = |p: V2| if self.snap_grid && self.grid_size > 0.0 { v2((p.x / self.grid_size).round() * self.grid_size, (p.y / self.grid_size).round() * self.grid_size) } else { p };
        let straight = self.ctx_shift;
        let scale = self.view.scale;
        match &self.nodes.drag {
            Some(Drag::Bend(r)) => {
                let r = *r;
                let to = snap.unwrap_or(cur);
                if let Some(e) = self.doc.entity_mut(r.ent)
                    && let Some(c) = e.contours.get_mut(r.c)
                {
                    e.prim = None;
                    let n = c.verts.len();
                    let (a, b) = (c.verts[r.i].p, c.verts[(r.i + 1) % n].p);
                    c.verts[r.i].b = crate::sketch_ui::bulge_through(a, b, to, scale);
                }
            }
            Some(Drag::Move { from, grab, start }) => {
                let mut d = match grab {
                    Some(g) => snap.unwrap_or_else(|| grid(cur)) - *g,
                    None => grid(cur - *from),
                };
                if straight {
                    // Shift: straight across or straight up.
                    if d.x.abs() > d.y.abs() { d.y = 0.0 } else { d.x = 0.0 }
                }
                for (id, c, i, p) in start.clone() {
                    if let Some(e) = self.doc.entity_mut(id)
                        && let Some(c) = e.contours.get_mut(c)
                    {
                        e.prim = None;
                        c.verts[i].p = p + d;
                    }
                }
            }
            None => {}
        }
    }

    /// Dropping an open end right on another open end joins the two paths.
    fn join_dropped_end(&mut self, moved: &[(Id, usize, usize, V2)]) {
        let [(id, ci, i, was)] = *moved else { return };
        let Some(c) = self.doc.entity(id).and_then(|e| e.contours.get(ci)) else { return };
        if !c.is_end(i) || c.verts[i].p.near(was, 1e-9) {
            return;
        }
        let me = (id, ci, i > 0);
        if let Some(o) = self.nearest_end(me, 1e-6) {
            let n = self.doc.entities.len();
            if nodes::join_ends(&mut self.doc, me, o, 1e-3) {
                self.sel.retain(|id| self.doc.entity(*id).is_some());
                self.nodes.sel.clear();
                self.status(if (o.0, o.1) == (me.0, me.1) { "Path closed".into() } else if self.doc.entities.len() < n { "Joined into one path".into() } else { "Ends joined".to_string() });
            }
        }
    }

    /// The closest other open end within `within`, among the shapes you can see.
    fn nearest_end(&self, me: (Id, usize, bool), within: f64) -> Option<(Id, usize, bool)> {
        let c = self.doc.entity(me.0)?.contours.get(me.1)?;
        let p = if me.2 { c.end() } else { c.start() };
        let mut best: Option<(f64, (Id, usize, bool))> = None;
        for e in &self.doc.entities {
            if self.doc.layer(e.layer).is_none_or(|l| !l.visible || l.locked) || matches!(e.prim, Some(Prim::Sketch(_))) {
                continue;
            }
            for (ci, c) in e.contours.iter().enumerate().filter(|(_, c)| !c.closed && c.verts.len() >= 2) {
                for (last, q) in [(false, c.start()), (true, c.end())] {
                    let d = q.dist(p);
                    if (e.id, ci, last) != me && d <= within && best.is_none_or(|b| d < b.0) {
                        best = Some((d, (e.id, ci, last)));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Box-select: every node inside, whichever shapes they belong to.
    fn box_nodes(&mut self, a: Pos2, b: Pos2, add: bool) {
        let bb = BBox::from_pts(self.view.s2w(a), self.view.s2w(b));
        if !add {
            self.nodes.sel.clear();
        }
        let grab = |app: &App, ids: &[Id]| -> Vec<NRef> {
            let mut out = vec![];
            for id in ids {
                let Some(e) = app.doc.entity(*id) else { continue };
                for (ci, c) in e.contours.iter().enumerate() {
                    for (i, v) in c.verts.iter().enumerate() {
                        if bb.contains(v.p) {
                            out.push(NRef { ent: *id, c: ci, i, seg: false });
                        }
                    }
                }
            }
            out
        };
        // Every shape with nodes in the box opens, so ends of different paths can be joined.
        let all: Vec<Id> = self.doc.entities.iter().filter(|e| self.doc.layer(e.layer).is_some_and(|l| l.visible && !l.locked)).filter(|e| e.bbox().intersects(&bb)).map(|e| e.id).collect();
        let got = grab(self, &all);
        if !add && !got.is_empty() {
            self.sel.clear();
        }
        for r in &got {
            if !self.sel.contains(&r.ent) {
                self.sel.push(r.ent);
            }
        }
        for r in got {
            if !self.nodes.sel.contains(&r) {
                self.nodes.sel.push(r);
            }
        }
        let n = self.nodes.sel.len();
        self.status(if n == 0 { "No nodes in that box".into() } else { format!("{} selected: right-click for what you can do with them", count(n, "node")) });
    }

    // -------------------------------------------------------------------------------- the edits

    /// Rebuild each path that has something picked on it. `f` gets the path, its picked nodes
    /// and segments, and gives back what replaces it (None = leave it). Returns paths changed.
    fn rework(&mut self, mut f: impl FnMut(&Contour, &[usize], &[usize]) -> Option<Vec<Contour>>) -> usize {
        let before = self.doc.clone();
        let mut changed = 0;
        let mut recount = false;
        let picked = self.picked();
        for ((id, ci), (nodes, segs)) in picked.iter().rev() {
            let Some(e) = self.doc.entity_mut(*id) else { continue };
            let Some(c) = e.contours.get(*ci) else { continue };
            let Some(new) = f(c, nodes, segs) else { continue };
            if new.len() == 1 && new[0] == *c {
                continue;
            }
            recount |= new.len() != 1 || new[0].verts.len() != c.verts.len();
            e.prim = None;
            e.contours.splice(*ci..=*ci, new);
            changed += 1;
        }
        if changed > 0 {
            let gone: Vec<Id> = picked.keys().map(|k| k.0).filter(|id| self.doc.entity(*id).is_some_and(|e| e.contours.is_empty())).collect();
            self.doc.remove_entities(&gone);
            self.sel.retain(|id| self.doc.entity(*id).is_some());
            self.push_undo(before);
            if recount {
                self.nodes.sel.clear();
            }
        }
        changed
    }

    pub fn node_op(&mut self, op: NodeOp) {
        self.prune_node_sel();
        self.nodes.drag = None;
        if op == NodeOp::SelectAll || op == NodeOp::SelectPath {
            let paths: Vec<(Id, usize)> = if op == NodeOp::SelectPath { self.picked().keys().copied().collect() } else { self.sel.iter().filter_map(|id| self.doc.entity(*id)).flat_map(|e| (0..e.contours.len()).map(|c| (e.id, c))).collect() };
            self.nodes.sel = paths.into_iter().flat_map(|(ent, c)| (0..self.doc.entity(ent).map_or(0, |e| e.contours[c].verts.len())).map(move |i| NRef { ent, c, i, seg: false })).collect();
            return;
        }
        if self.nodes.sel.is_empty() {
            self.status("Pick a node or a piece of line first (click it, or drag a box round some)".into());
            return;
        }
        if self.blocked_by_sketch() {
            return;
        }
        // A picked segment counts as both its ends where an edit works on nodes.
        let with_ends = |c: &Contour, nodes: &[usize], segs: &[usize]| -> Vec<usize> {
            let mut v = nodes.to_vec();
            v.extend(segs.iter().flat_map(|&s| [s, (s + 1) % c.verts.len()]));
            v.sort_unstable();
            v.dedup();
            v
        };
        let n_sel = self.nodes.sel.len();
        let r = self.nodes.radius;
        let at = self.nodes.menu_at;
        let near_px = 10.0 / self.view.scale;
        let msg = match op {
            NodeOp::Delete => {
                let n = self.rework(|c, nodes, segs| {
                    // Segments first: each opens the path; then the nodes go by position.
                    let mut parts = vec![c.clone()];
                    let gone: Vec<V2> = nodes.iter().map(|&i| c.verts[i].p).collect();
                    let cuts: Vec<Seg> = segs.iter().map(|&s| c.seg(s)).collect();
                    for cut in cuts {
                        let Some(k) = parts.iter().position(|p| p.segs().any(|s| s.start().near(cut.start(), 1e-12) && s.end().near(cut.end(), 1e-12))) else { continue };
                        let p = parts.remove(k);
                        let si = p.segs().position(|s| s.start().near(cut.start(), 1e-12) && s.end().near(cut.end(), 1e-12)).unwrap_or(0);
                        parts.extend(p.delete_segment(si));
                    }
                    let whole = segs.is_empty();
                    let mut out = vec![];
                    for mut p in parts {
                        let idx: Vec<usize> = if whole { nodes.to_vec() } else { (0..p.verts.len()).filter(|&i| gone.iter().any(|g| g.near(p.verts[i].p, 1e-12))).collect() };
                        if p.delete_nodes(&idx) {
                            out.push(p);
                        }
                    }
                    Some(out)
                });
                if n > 0 { format!("Deleted {}", count(n_sel, "item")) } else { String::new() }
            }
            NodeOp::Insert => {
                let mut made = 0;
                self.rework(|c, nodes, segs| {
                    let mut segs = segs.to_vec();
                    // Two or more picked nodes: add one in the middle of each piece between them.
                    segs.extend((0..c.seg_count()).filter(|&s| nodes.contains(&s) && nodes.contains(&((s + 1) % c.verts.len()))));
                    segs.sort_unstable();
                    segs.dedup();
                    let mut c = c.clone();
                    for &s in segs.iter().rev() {
                        let (t, d) = c.seg(s).closest(at);
                        let t = if segs.len() == 1 && d < near_px && t > 0.02 && t < 0.98 { t } else { 0.5 };
                        c.insert_node(s, t);
                        made += 1;
                    }
                    Some(vec![c])
                });
                if made > 0 { format!("Added {}", count(made, "node")) } else { "Pick a piece of line (or two nodes next to each other) to add a node".into() }
            }
            NodeOp::Break => {
                let n = self.rework(|c, nodes, segs| {
                    if nodes.is_empty() {
                        // A segment: break it in the middle of the click.
                        let s = *segs.first()?;
                        let mut c = c.clone();
                        let (t, d) = c.seg(s).closest(at);
                        let i = c.insert_node(s, if d < near_px && t > 0.02 && t < 0.98 { t } else { 0.5 });
                        return Some(c.break_at(i));
                    }
                    let spots: Vec<V2> = nodes.iter().map(|&i| c.verts[i].p).collect();
                    let mut parts = vec![c.clone()];
                    for q in spots {
                        parts = parts
                            .into_iter()
                            .flat_map(|p| match (0..p.verts.len()).find(|&i| p.verts[i].p.near(q, 1e-12) && !p.is_end(i)) {
                                Some(i) => p.break_at(i),
                                None => vec![p],
                            })
                            .collect();
                    }
                    Some(parts)
                });
                if n > 0 { "Path cut open there: drag the ends apart, or delete a piece".into() } else { "That's already an open end".into() }
            }
            NodeOp::Smooth | NodeOp::Sharpen => {
                let n = self.rework(|c, nodes, segs| {
                    let mut c2 = c.clone();
                    let v = with_ends(c, nodes, segs);
                    if op == NodeOp::Smooth { c2.smooth_nodes(&v) } else { c2.sharpen_nodes(&v) }
                    Some(vec![c2])
                });
                if n == 0 { "Nothing to change there".into() } else if op == NodeOp::Smooth { "Smoothed".to_string() } else { "Made straight".into() }
            }
            NodeOp::Line | NodeOp::Arc => {
                let n = self.rework(|c, nodes, segs| {
                    let mut c2 = c.clone();
                    let m = c.verts.len();
                    let mut s: Vec<usize> = segs.to_vec();
                    s.extend((0..c.seg_count()).filter(|&s| nodes.contains(&s) && nodes.contains(&((s + 1) % m))));
                    for i in s {
                        let b = &mut c2.verts[i].b;
                        if op == NodeOp::Line {
                            *b = 0.0;
                        } else if *b == 0.0 {
                            *b = -0.25;
                        }
                    }
                    Some(vec![c2])
                });
                if n == 0 { "Pick a piece of line (or two nodes next to each other)".into() } else if op == NodeOp::Line { "Now straight".to_string() } else { "Now an arc: drag its round handle to bend it".into() }
            }
            NodeOp::Merge => {
                let n = self.rework(|c, nodes, segs| {
                    let mut c2 = c.clone();
                    c2.merge_nodes(&with_ends(c, nodes, segs)).then_some(vec![c2])
                });
                if n > 0 { "Merged into one node".into() } else { "Pick nodes that are next to each other on the same path. For two open ends use Join.".into() }
            }
            NodeOp::StretchLine | NodeOp::StretchArc => {
                let n = self.rework(|c, nodes, segs| {
                    let mut c2 = c.clone();
                    c2.replace_stretch(&with_ends(c, nodes, segs), op == NodeOp::StretchArc).then_some(vec![c2])
                });
                if n > 0 { "Replaced that stretch".into() } else { "Pick the first and last node of the stretch to replace".into() }
            }
            NodeOp::LevelH | NodeOp::LevelV => {
                let mv = self.moving_nodes();
                if mv.len() < 2 {
                    "Pick two or more nodes to line up".into()
                } else {
                    let mean = mv.iter().fold(V2::ZERO, |s, m| s + m.3) * (1.0 / mv.len() as f64);
                    self.checkpoint();
                    for (id, c, i, _) in &mv {
                        if let Some(e) = self.doc.entity_mut(*id) {
                            e.prim = None;
                            let p = &mut e.contours[*c].verts[*i].p;
                            if op == NodeOp::LevelH { p.y = mean.y } else { p.x = mean.x }
                        }
                    }
                    format!("Lined up {} nodes", mv.len())
                }
            }
            NodeOp::Fillet | NodeOp::Chamfer => {
                let n = self.rework(|c, nodes, _| {
                    let mut c2 = c.clone();
                    let mut v = nodes.to_vec();
                    v.sort_unstable();
                    for &i in v.iter().rev() {
                        c2 = sheetforge_core::curves::fillet_vertex(&c2, i, r, op == NodeOp::Chamfer);
                    }
                    Some(vec![c2])
                });
                if n > 0 { "Corner done".into() } else { "That only works on a corner between two straight lines, and the size has to fit".into() }
            }
            NodeOp::Tangent => {
                let n = self.rework(|c, nodes, segs| {
                    let mut c = c.clone();
                    c.tangent_nodes(&with_ends(&c, nodes, segs));
                    Some(vec![c])
                });
                if n > 0 { "Tangent: straight on one side, smooth on the other".into() } else { "That node has a line on one side only".into() }
            }
            NodeOp::Circle => {
                let n = self.rework(|c, _, _| {
                    let mut c = c.clone();
                    c.circle_nodes();
                    Some(vec![c])
                });
                if n > 0 { "Made a circle".into() } else { "Only a closed path can be made into a circle".into() }
            }
            NodeOp::Reverse => {
                self.rework(|c, _, _| Some(vec![c.reversed()]));
                self.nodes.sel.clear();
                "The path runs the other way".into()
            }
            NodeOp::Start => {
                let Some(r) = self.nodes.sel.iter().find(|r| !r.seg).copied() else {
                    self.status("Pick the node to start from".into());
                    return;
                };
                self.nodes.sel = vec![r];
                let p = self.path_of(r).map_or(V2::ZERO, |c| c.verts[r.i].p);
                self.rework(|c, _, _| {
                    let mut c = c.clone();
                    if c.closed {
                        c.verts.rotate_left(r.i);
                    } else if r.i + 1 == c.verts.len() {
                        c.reverse();
                    }
                    Some(vec![c])
                });
                // The cut starts there too.
                if let Some(e) = self.doc.entity_mut(r.ent) {
                    let c = e.contours[r.c].clone();
                    e.start_hints.retain(|h| c.distance(*h) > 0.5);
                    if c.verts[0].p.near(p, 1e-9) {
                        e.start_hints.push(p);
                    }
                }
                self.nodes.sel = vec![NRef { i: 0, ..r }];
                if self.node_pos(self.nodes.sel[0]).is_some_and(|q| q.near(p, 1e-9)) { "The path, and its cut, start at this node".into() } else { "An open path starts at one of its ends".into() }
            }
            NodeOp::JoinMeet | NodeOp::JoinLine => self.join_picked(op == NodeOp::JoinLine),
            NodeOp::SelectAll | NodeOp::SelectPath => String::new(),
        };
        self.nodes.stale = true;
        if !msg.is_empty() {
            self.status(msg);
        }
    }

    /// Arrow keys move the picked nodes.
    pub fn nudge_nodes(&mut self, d: V2) {
        if self.blocked_by_sketch() {
            return;
        }
        let before = self.doc.clone();
        for (id, c, i, p) in self.moving_nodes() {
            if let Some(e) = self.doc.entity_mut(id) {
                e.prim = None;
                e.contours[c].verts[i].p = p + d;
            }
        }
        self.checkpoint_coalesce("nudge_nodes", before);
        self.nodes.stale = true;
    }

    /// The open ends among the picked nodes.
    fn picked_ends(&self) -> Vec<(Id, usize, bool)> {
        self.nodes.sel.iter().filter(|r| !r.seg && self.path_of(**r).is_some_and(|c| c.is_end(r.i))).map(|r| (r.ent, r.c, r.i > 0)).collect()
    }

    fn join_picked(&mut self, line: bool) -> String {
        let ends = self.picked_ends();
        let (a, b) = match ends[..] {
            [a, b] => (a, b),
            [a] => match self.nearest_end(a, f64::INFINITY) {
                Some(b) => (a, b),
                None => return "There's no other open end to join to".into(),
            },
            [] => return "Pick the un-joined ends to join (Break makes some)".into(),
            _ => return "Pick just two open ends".into(),
        };
        let before = self.doc.clone();
        if !nodes::join_ends(&mut self.doc, a, b, if line { 1e-6 } else { f64::INFINITY }) {
            return "Those two can't be joined".into();
        }
        self.push_undo(before);
        self.sel.retain(|id| self.doc.entity(*id).is_some());
        self.nodes.sel.clear();
        if (a.0, a.1) == (b.0, b.1) { "Path closed".into() } else { "Joined into one path".into() }
    }

    // ---------------------------------------------------------------------------------- menu

    /// Right-click menu: what can be done to the picked nodes or segment.
    fn node_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(190.0);
        let mut run: Option<NodeOp> = None;
        // A problem right here comes first.
        let near = 14.0 / self.view.scale;
        let here = self.nodes.problems.as_ref().and_then(|ps| ps.iter().find(|p| p.at.dist(self.nodes.menu_at) < near.max(p.size * 0.6)).copied());
        if let Some(p) = here {
            ui.label(RichText::new(format!("⚠ {}", p.kind.label())).color(theme::ORANGE));
            if ui.button(RichText::new(p.kind.fix_label()).strong()).clicked() {
                self.fix_one(&p);
                ui.close();
                return;
            }
            ui.separator();
        }
        let nodes: Vec<NRef> = self.nodes.sel.iter().copied().filter(|r| !r.seg).collect();
        let segs = self.nodes.sel.len() - nodes.len();
        let ends = self.picked_ends().len();
        let mut item = |ui: &mut egui::Ui, label: &str, tip: &str, op: NodeOp| {
            if ui.button(label).on_hover_text(tip).clicked() {
                run = Some(op);
                ui.close();
            }
        };
        if nodes.len() == 1 && segs == 0 {
            ui.label(RichText::new(self.describe(nodes[0])).small().color(theme::TEXT_DIM));
            item(ui, "Delete node    Del", "Take the node out; its neighbours join up", NodeOp::Delete);
            if ends == 1 {
                item(ui, "Join to nearest end", "Bring this open end and the closest other one together", NodeOp::JoinMeet);
                item(ui, "Join with a line", "Draw a straight line to the closest other open end", NodeOp::JoinLine);
            } else {
                item(ui, "Break path here", "Cut the path open at this node", NodeOp::Break);
                ui.separator();
                item(ui, "Smooth", "Turn the corner into a flowing curve", NodeOp::Smooth);
                item(ui, "Sharp corner", "Straight lines either side of this node", NodeOp::Sharpen);
                let u = self.doc.units;
                let r = u.fmt(self.nodes.radius);
                item(ui, &format!("Round corner  R {r}"), "Set the size in the side panel", NodeOp::Fillet);
                item(ui, &format!("Chamfer  {r}"), "Set the size in the side panel", NodeOp::Chamfer);
            }
        } else if nodes.len() > 1 {
            ui.label(RichText::new(format!("{} nodes", nodes.len())).small().color(theme::TEXT_DIM));
            item(ui, "Delete nodes    Del", "Take these nodes out; what's left joins up", NodeOp::Delete);
            if ends == 2 {
                item(ui, "Join ends", "Bring the two open ends together", NodeOp::JoinMeet);
                item(ui, "Join ends with a line", "Draw a straight line between the two open ends", NodeOp::JoinLine);
            }
            item(ui, "Merge into one", "Neighbouring nodes become one node in the middle", NodeOp::Merge);
            item(ui, "Break path at each", "Cut the path open at every picked node", NodeOp::Break);
            ui.separator();
            item(ui, "Replace with one line", "One straight line from the first picked node to the last", NodeOp::StretchLine);
            item(ui, "Replace with one arc", "One arc from the first picked node to the last", NodeOp::StretchArc);
            item(ui, "Smooth", "A flowing curve through these nodes", NodeOp::Smooth);
            item(ui, "Sharp corners", "Straight lines either side of each node", NodeOp::Sharpen);
            item(ui, "Add nodes between", "A new node in the middle of each piece", NodeOp::Insert);
            ui.separator();
            item(ui, "Line up level", "Put them all at the same height", NodeOp::LevelH);
            item(ui, "Line up plumb", "Put them all in one upright line", NodeOp::LevelV);
        } else if segs > 0 {
            let first = self.nodes.sel[0];
            ui.label(RichText::new(if segs == 1 { self.describe(first) } else { format!("{segs} segments") }).small().color(theme::TEXT_DIM));
            item(ui, "Add a node here", "Double-clicking the line does this too", NodeOp::Insert);
            item(ui, "Delete this piece    Del", "Take the piece out and leave a gap", NodeOp::Delete);
            item(ui, "Break path here", "Cut the path open where you clicked", NodeOp::Break);
            ui.separator();
            item(ui, "Make straight", "Turn it into a line", NodeOp::Line);
            item(ui, "Make an arc", "Turn it into an arc you can bend", NodeOp::Arc);
            item(ui, "Collapse to a node", "Pull its two ends together into one node", NodeOp::Merge);
        }
        if !self.nodes.sel.is_empty() {
            ui.separator();
            item(ui, "Select the whole path", "All the nodes on this path", NodeOp::SelectPath);
        }
        if !self.sel.is_empty() {
            item(ui, "Select all nodes", "Every node of the shapes that are open (Ctrl+A)", NodeOp::SelectAll);
        }
        if let Some(op) = run {
            self.node_op(op);
            return;
        }
        if !self.sel.is_empty() {
            ui.separator();
        }
        if ui.button("Find problems").on_hover_text("Little loops, specks, spikes, doubled nodes and gaps").clicked() {
            self.start_problems();
            ui.close();
        }
        if !self.sel.is_empty() {
            if ui.button("Turn into a sketch").on_hover_text("Edit it with dimensions and constraints on the Sketch tab").clicked() {
                self.convert_selection_to_sketch();
                ui.close();
            }
            if ui.button("Delete the whole shape").clicked() {
                self.nodes.sel.clear();
                self.delete_selection();
                ui.close();
            }
        }
        if ui.button("Zoom to fit").clicked() {
            self.zoom_extents();
            ui.close();
        }
    }

    /// From a shape's right-click menu: open its nodes with the bit that was clicked picked.
    pub fn edit_nodes_here(&mut self) {
        let at = self.view.w2s(self.nodes.menu_at);
        if let Some(id) = self.pick(at, self.tol()) {
            // One shape, even inside a group: a whole group's nodes at once is a mess.
            self.sel = vec![id];
        }
        self.set_tool(Tool::Points);
        if let Some(Hit::Node(r) | Hit::Bend(r) | Hit::Seg(r)) = self.node_hit_at(at) {
            self.nodes.sel = vec![r];
        }
    }

    /// One line about a node or segment.
    fn describe(&self, r: NRef) -> String {
        let u = self.doc.units;
        let Some(c) = self.path_of(r) else { return String::new() };
        if r.seg {
            return match c.seg(r.i) {
                s @ Seg::Line { .. } => format!("Line · {} {}", u.fmt(s.length()), u.suffix()),
                s @ Seg::Arc { r, sweep, .. } => format!("Arc · R {} · {:.0}° · {} {} long", u.fmt(r), sweep.to_degrees().abs(), u.fmt(s.length()), u.suffix()),
            };
        }
        let p = c.verts[r.i].p;
        let kind = if c.is_end(r.i) {
            "Open end".to_string()
        } else if let (Some(a), true) = (c.prev_index(r.i), c.verts.len() > 2) {
            let (t0, t1) = (c.seg(a).tangent(1.0), c.seg(r.i).tangent(0.0));
            let turn = t0.cross(t1).atan2(t0.dot(t1)).to_degrees().abs();
            if turn < 0.5 { match c.node_kind(r.i) { sheetforge_core::nodes::NodeKind::Rounded => "Rounded node".into(), sheetforge_core::nodes::NodeKind::Tangent => "Tangent node".into(), _ => "Node".into() } } else { format!("Sharp node, {:.0}°", 180.0 - turn) }
        } else {
            "Node".into()
        };
        format!("{kind} · X {}  Y {}", u.fmt(p.x), u.fmt(p.y))
    }

    // -------------------------------------------------------------------------------- problems

    pub fn problem_limits(&self) -> ProblemLimits {
        ProblemLimits::default()
    }

    pub fn start_problems(&mut self) {
        if self.sketch_edit.is_some() {
            self.exit_sketch();
        }
        self.set_tool(Tool::Points);
        self.nodes.problems = Some(vec![]);
        self.nodes.current = None;
        self.refresh_problems();
        self.show_right = true;
        let n = self.nodes.problems.as_ref().map_or(0, |p| p.len());
        self.status(if n == 0 { "No problems found".into() } else { format!("{} found: ringed on the drawing and listed on the right", count(n, "problem")) });
    }

    pub fn refresh_problems(&mut self) {
        let scope = (self.nodes.only_selected && !self.sel.is_empty()).then(|| self.sel.clone());
        let mut ps = nodes::find_problems(&self.doc, scope.as_deref(), &self.problem_limits());
        ps.sort_by_key(|p| (p.kind as u8, p.entity, p.contour));
        self.nodes.problems = Some(ps);
        self.nodes.stale = false;
    }

    fn fix_one(&mut self, p: &Problem) {
        let before = self.doc.clone();
        if nodes::fix_problem(&mut self.doc, p) {
            self.push_undo(before);
            self.nodes.sel.clear();
            self.sel.retain(|id| self.doc.entity(*id).is_some());
            self.status(format!("{}: fixed", p.kind.label()));
        }
        self.nodes.stale = true;
    }

    fn fix_many(&mut self, kind: Option<ProblemKind>) {
        let scope = (self.nodes.only_selected && !self.sel.is_empty()).then(|| self.sel.clone());
        let before = self.doc.clone();
        let lim = self.problem_limits();
        let n = nodes::fix_all(&mut self.doc, scope.as_deref(), &lim, kind);
        if n > 0 {
            self.push_undo(before);
            self.nodes.sel.clear();
            self.sel.retain(|id| self.doc.entity(*id).is_some());
        }
        self.nodes.current = None;
        self.refresh_problems();
        let left = self.nodes.problems.as_ref().map_or(0, |p| p.len());
        self.status(if left == 0 { format!("Fixed {}. Ctrl+Z undoes it.", count(n, "problem")) } else { format!("Fixed {n}. {left} left to look at yourself.") });
    }

    /// Zoom in on a problem and pick the nodes involved.
    fn show_problem(&mut self, k: usize) {
        let Some(p) = self.nodes.problems.as_ref().and_then(|ps| ps.get(k)).copied() else { return };
        self.nodes.current = Some(k);
        self.sel = vec![p.entity];
        self.nodes.sel.clear();
        if let Some(c) = self.doc.entity(p.entity).and_then(|e| e.contours.get(p.contour)) {
            let n = c.verts.len();
            let mut take: Vec<usize> = match p.kind {
                ProblemKind::Loop | ProblemKind::Doubled | ProblemKind::Tiny => ((p.span.0 - 1e-9).ceil() as usize..=(p.span.1 + 1e-9).floor() as usize).map(|i| i % n).collect(),
                ProblemKind::Spike => vec![(p.span.0 as usize + 1) % n],
                ProblemKind::Gap if p.other.is_none() => vec![0, n - 1],
                ProblemKind::Gap => vec![if p.span.0 > 0.5 { n - 1 } else { 0 }],
                _ => vec![],
            };
            take.sort_unstable();
            take.dedup();
            self.nodes.sel = take.into_iter().map(|i| NRef { ent: p.entity, c: p.contour, i, seg: false }).collect();
        }
        let span = (p.size * 6.0).max(0.5);
        let r = self.view.rect;
        self.view.scale = (r.width().min(r.height()) as f64 / span).min(2000.0);
        self.view.center = p.at;
    }

    // --------------------------------------------------------------------------------- drawing

    pub fn draw_node_edit(&self, p: &egui::Painter) {
        let v = &self.view;
        let vis = v.visible().expand(12.0 / v.scale);
        let picked: std::collections::HashSet<NRef> = self.nodes.sel.iter().copied().collect();
        let white = self.white_page();
        // (Pure blue can't be seen on the dark page.)
        let (blue, red) = if white { (NODE_BLUE, NODE_RED) } else { (Color32::from_rgb(96, 150, 255), Color32::from_rgb(255, 80, 70)) };
        let line_of = |s: &Seg| -> Vec<Pos2> {
            let mut pts = vec![v.w2s(s.start())];
            let mut tmp = vec![];
            s.flatten_into((0.5 / v.scale).max(1e-5), &mut tmp);
            pts.extend(tmp.into_iter().map(|q| v.w2s(q)));
            pts
        };
        let hov = match self.nodes.hover {
            Some(Hit::Node(r) | Hit::Bend(r) | Hit::Seg(r)) => Some(r),
            None => None,
        };
        let mut shapes: Vec<Shape> = vec![];
        for id in &self.sel {
            let Some(e) = self.doc.entity(*id) else { continue };
            for (ci, c) in e.contours.iter().enumerate() {
                if !c.bbox().intersects(&vis) {
                    continue;
                }
                // Dense art: dots until you zoom in, so the shape stays readable.
                let px = c.length() * v.scale / c.seg_count().max(1) as f64;
                let small = px < 9.0;
                for i in 0..c.seg_count() {
                    let r = NRef { ent: *id, c: ci, i, seg: true };
                    let (s, on, h) = (c.seg(i), picked.contains(&r), hov == Some(r));
                    if on || h {
                        shapes.push(Shape::line(line_of(&s), Stroke::new(if on { 2.6 } else { 2.0 }, if on { red } else { blue })));
                    }
                    if self.bend_shown(&s) && vis.contains(s.at(0.5)) {
                        let m = v.w2s(s.at(0.5));
                        shapes.push(Shape::circle_filled(m, if h { 4.5 } else { 3.0 }, if on { red } else { theme::PANEL_HI }));
                        shapes.push(Shape::circle_stroke(m, if h { 4.5 } else { 3.0 }, Stroke::new(1.0, theme::TEXT_DIM)));
                    }
                }
                for (i, vt) in c.verts.iter().enumerate() {
                    if !vis.contains(vt.p) {
                        continue;
                    }
                    let r = NRef { ent: *id, c: ci, i, seg: false };
                    let (on, h) = (picked.contains(&r), hov == Some(r));
                    let q = v.w2s(vt.p);
                    if small && !on && !h {
                        if px > 2.0 {
                            shapes.push(Shape::circle_filled(q, 1.6, blue));
                        }
                    } else {
                        shapes.extend(node_mark(c.node_kind(i), q, if h { 6.5 } else { 4.8 }, if on { red } else { blue }));
                    }
                    if c.is_end(i) {
                        shapes.push(Shape::circle_stroke(q, 8.0, Stroke::new(1.2, theme::ORANGE)));
                    }
                }
                if !small || c.seg_count() < 40 {
                    shapes.extend(self.start_arrow(c));
                }
            }
        }
        if let Some(ps) = &self.nodes.problems {
            for (k, b) in ps.iter().enumerate() {
                if !vis.contains(b.at) {
                    continue;
                }
                let cur = self.nodes.current == Some(k);
                let col = if b.kind == ProblemKind::Crossing { theme::WARN } else { theme::ERR };
                if b.kind == ProblemKind::Loop
                    && let Some(c) = self.doc.entity(b.entity).and_then(|e| e.contours.get(b.contour))
                {
                    for s in c.sub_path(b.span.0, b.span.1).segs() {
                        shapes.push(Shape::line(line_of(&s), Stroke::new(2.5, col)));
                    }
                }
                let rad = ((b.size * v.scale * 0.7) as f32).clamp(9.0, 60.0);
                shapes.push(Shape::circle_filled(v.w2s(b.at), rad, col.gamma_multiply(if cur { 0.25 } else { 0.12 })));
                shapes.push(Shape::circle_stroke(v.w2s(b.at), rad, Stroke::new(if cur { 2.5 } else { 1.5 }, col)));
            }
        }
        p.extend(shapes);
        if let (Some(a), Some(b)) = (self.nodes.box_from, self.ix.last_pointer) {
            let r = Rect::from_two_pos(a, b);
            p.rect_filled(r, 0.0, blue.gamma_multiply(0.08));
            p.rect_stroke(r, 0.0, Stroke::new(1.0, blue), egui::StrokeKind::Middle);
        }
        // What's under the pointer.
        if let (Some(r), Some(q), false) = (hov, self.ix.last_pointer, self.nodes.dragging()) {
            let g = p.layout_no_wrap(self.describe(r), egui::FontId::proportional(11.5), theme::TEXT);
            let rect = Rect::from_min_size(q + vec2(14.0, 16.0), g.size() + vec2(10.0, 6.0));
            p.rect_filled(rect, 4.0, theme::PANEL_LO.gamma_multiply(0.92));
            p.galley(rect.min + vec2(5.0, 3.0), g, theme::TEXT);
        }
    }

    // ----------------------------------------------------------------------------------- panel

    pub fn node_edit_panel(&mut self, ui: &mut egui::Ui) {
        self.prune_node_sel();
        if self.nodes.radius <= 0.0 {
            self.nodes.radius = 0.25 * 25.4;
        }
        let u = self.doc.units;
        // While stepping through problems they stay on top, so the buttons don't move about.
        let checking = self.nodes.problems.is_some();
        if checking {
            crate::theme::section_label(ui, "Problems");
            self.problems_panel(ui, u);
            ui.add_space(10.0);
        }
        crate::theme::section_label(ui, "Nodes");
        if self.sel.is_empty() {
            ui.label(
                RichText::new(self.say("Click a shape and its nodes appear, or drag a box round part of the drawing.\n\n• + is a sharp node, ▲ tangent, ● rounded; red ones are picked\n• Hold the right button on a node for the eight tools\n• Right-click a node or a piece of line for everything you can do to it\n• Drag a node to move it; drag a line to bend it into an arc\n• Double-click a line to add a node, Del takes one out\n• Shift adds to what's picked\n• Drop an open end on another open end to join them"))
                    .color(theme::TEXT_DIM),
            );
        } else {
            let n: usize = self.sel.iter().filter_map(|id| self.doc.entity(*id)).flat_map(|e| e.contours.iter().map(|c| c.verts.len())).sum();
            let open: usize = self.sel.iter().filter_map(|id| self.doc.entity(*id)).flat_map(|e| e.contours.iter().filter(|c| !c.closed)).count();
            ui.label(RichText::new(format!("{} · {n} nodes{}", count(self.sel.len(), "shape"), if open > 0 { format!(" · {}", count(open, "open path")) } else { String::new() })).color(theme::TEXT_DIM));
            if let Some(id) = self.sketch_in_sel() {
                ui.label(RichText::new("This shape is a sketch, held by its constraints and dimensions.").color(theme::WARN));
                ui.horizontal(|ui| {
                    if ui.button("Open in Sketch").clicked() {
                        self.enter_sketch(id);
                    }
                    if ui.button("Turn into a plain path").on_hover_text("Drops the constraints and dimensions so its nodes can be edited freely").clicked() {
                        self.checkpoint();
                        if let Some(e) = self.doc.entity_mut(id) {
                            e.prim = None;
                        }
                    }
                });
            }
            self.picked_panel(ui, u);
        }
        if !checking {
            ui.add_space(10.0);
            crate::theme::section_label(ui, "Problems");
            self.problems_panel(ui, u);
        }
    }

    fn picked_panel(&mut self, ui: &mut egui::Ui, u: sheetforge_core::Units) {
        let mut run: Option<NodeOp> = None;
        if let [r] = self.nodes.sel[..] {
            ui.label(RichText::new(self.describe(r)).color(theme::ACCENT));
            let locked = self.sketch_of(r.ent).is_some();
            if let Some(c) = self.path_of(r).cloned() {
                ui.add_enabled_ui(!locked, |ui| {
                    if !r.seg {
                        let p = c.verts[r.i].p;
                        let mut q = p;
                        ui.horizontal(|ui| {
                            len_edit(ui, "X", &mut q.x, u);
                            len_edit(ui, "Y", &mut q.y, u);
                        });
                        if q != p {
                            let before = self.doc.clone();
                            if let Some(e) = self.doc.entity_mut(r.ent) {
                                e.prim = None;
                                e.contours[r.c].verts[r.i].p = q;
                            }
                            self.checkpoint_coalesce("nodexy", before);
                            self.nodes.stale = true;
                        }
                    } else if c.verts[r.i].b != 0.0 {
                        let mut sweep = (4.0 * c.verts[r.i].b.atan()).to_degrees();
                        ui.horizontal(|ui| {
                            ui.label("Bend");
                            if ui.add(egui::DragValue::new(&mut sweep).speed(1.0).range(-359.0..=359.0).suffix("°")).changed() {
                                let before = self.doc.clone();
                                if let Some(e) = self.doc.entity_mut(r.ent) {
                                    e.prim = None;
                                    e.contours[r.c].verts[r.i].b = (sweep.to_radians() / 4.0).tan();
                                }
                                self.checkpoint_coalesce("sweep", before);
                                self.nodes.stale = true;
                            }
                        });
                    }
                });
            }
        } else if self.nodes.sel.is_empty() {
            ui.label(RichText::new(self.say("Click a node or a piece of line, or drag a box round some.")).color(theme::TEXT_DIM));
        } else {
            ui.label(RichText::new(format!("{} picked", self.nodes.sel.len())).color(theme::ACCENT));
        }
        ui.add_space(4.0);
        ui.add_enabled_ui(!self.nodes.sel.is_empty(), |ui| {
            let w = (ui.available_width() - 12.0) / 3.0;
            let rows: [[(&str, &str, NodeOp); 3]; 4] = [
                [("Delete", "Take the picked nodes or pieces out (Del)", NodeOp::Delete), ("Add node", "Add a node to the picked piece (or double-click a line)", NodeOp::Insert), ("Break", "Cut the path open here", NodeOp::Break)],
                [("Join ends", "Bring two open ends together", NodeOp::JoinMeet), ("Join w/ line", "Draw a line between two open ends", NodeOp::JoinLine), ("Merge", "Make neighbouring nodes into one", NodeOp::Merge)],
                [("Straight", "Turn the picked piece into a line", NodeOp::Line), ("Arc", "Turn the picked piece into an arc", NodeOp::Arc), ("Smooth", "A flowing curve through the picked nodes", NodeOp::Smooth)],
                [("One line", "Replace everything between the first and last picked node with one line", NodeOp::StretchLine), ("One arc", "Replace everything between the first and last picked node with one arc", NodeOp::StretchArc), ("Sharp", "Straight lines either side of the picked nodes", NodeOp::Sharpen)],
            ];
            for row in rows {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (label, tip, op) in row {
                        if ui.add_sized([w, 26.0], egui::Button::new(label)).on_hover_text(tip).clicked() {
                            run = Some(op);
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                len_edit(ui, "Corner R", &mut self.nodes.radius, u);
                if ui.button("Round").on_hover_text("Round the picked corners").clicked() {
                    run = Some(NodeOp::Fillet);
                }
                if ui.button("Chamfer").on_hover_text("Cut the picked corners off").clicked() {
                    run = Some(NodeOp::Chamfer);
                }
            });
        });
        if let Some(op) = run {
            self.node_op(op);
        }
    }

    fn problems_panel(&mut self, ui: &mut egui::Ui, u: sheetforge_core::Units) {
        if self.nodes.problems.is_none() {
            ui.label(RichText::new("Looks for little loops, specks, spikes, doubled nodes and small gaps that make a bad cut.").color(theme::TEXT_DIM));
            if ui.add_sized([ui.available_width(), 30.0], egui::Button::new(RichText::new("Find problems").strong())).clicked() {
                self.start_problems();
            }
            return;
        }
        if self.nodes.stale && !self.nodes.dragging() {
            self.refresh_problems();
        }
        let ps = self.nodes.problems.clone().unwrap_or_default();
        if ui.checkbox(&mut self.nodes.only_selected, "Only in the selected shapes").changed() {
            self.nodes.stale = true;
            self.nodes.current = None;
        }
        if ps.is_empty() {
            ui.label(RichText::new("✔ No problems found").color(theme::OK));
            if ui.button("Done").clicked() {
                self.nodes.problems = None;
            }
            return;
        }
        let auto = ps.iter().filter(|p| p.kind.auto()).count();
        ui.horizontal(|ui| {
            if auto > 0 && ui.button(RichText::new(format!("Fix all {auto}")).strong()).on_hover_text("Fix everything that's safe to fix without looking. Text is left alone, and one Ctrl+Z puts it all back.").clicked() {
                self.fix_many(None);
            }
            let n = ps.len();
            let cur = self.nodes.current;
            if ui.button("◀").on_hover_text("Previous problem").clicked() {
                self.show_problem(cur.map_or(n - 1, |c| (c + n - 1) % n));
            }
            if ui.button("Next ▶").on_hover_text("Zoom to the next problem").clicked() {
                self.show_problem(cur.map_or(0, |c| (c + 1) % n));
            }
            if ui.button("Done").clicked() {
                self.nodes.problems = None;
            }
        });
        if self.nodes.problems.is_none() {
            return;
        }
        let mut show = None;
        let mut fix = None;
        let mut fix_kind = None;
        egui::ScrollArea::vertical().id_salt("problem_list").max_height(320.0).show(ui, |ui| {
            let mut k = 0;
            while k < ps.len() {
                let kind = ps[k].kind;
                let n = ps[k..].iter().take_while(|p| p.kind == kind).count();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} ({n})", kind.label())).strong().color(if kind.auto() { theme::ORANGE } else { theme::WARN }));
                    if kind.auto() && n > 1 && ui.small_button("Fix these").clicked() {
                        fix_kind = Some(kind);
                    }
                });
                if kind == ProblemKind::Crossing {
                    ui.label(RichText::new("Big enough that it may be on purpose. Splitting makes two shapes that meet there.").small().color(theme::TEXT_DIM));
                }
                // Long lists: enough to work through; fixing brings up the rest.
                for (j, p) in ps[k..k + n].iter().enumerate().take(60) {
                    ui.horizontal(|ui| {
                        let txt = format!("X {}  Y {}   {} {}", u.fmt(p.at.x), u.fmt(p.at.y), u.fmt(p.size), u.suffix());
                        if ui.selectable_label(self.nodes.current == Some(k + j), txt).on_hover_text("Zoom to it").clicked() {
                            show = Some(k + j);
                        }
                        if ui.small_button(kind.fix_label()).clicked() {
                            fix = Some(*p);
                        }
                    });
                }
                if n > 60 {
                    ui.label(RichText::new(format!("… and {} more", n - 60)).small().color(theme::TEXT_DIM));
                }
                k += n;
            }
        });
        if let Some(k) = show {
            self.show_problem(k);
        }
        if let Some(p) = fix {
            self.fix_one(&p);
        }
        if let Some(k) = fix_kind {
            self.fix_many(Some(k));
        }
    }
}
