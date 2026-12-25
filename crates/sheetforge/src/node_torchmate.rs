//! Node editing that looks and works like Lincoln's Torchmate CAD: a white page with rulers, blue
//! nodes that turn red when picked (+ sharp, ▲ tangent, ● rounded), the start point's arrow, the
//! bar with a node's position, the eight tools round the pointer while the right button is held,
//! the tool strip on the left, and its keys. (After the Torchmate CAD 8 guide, chapter "Node
//! Editing"; the drawings here are our own.)

use crate::app::{App, len_edit};
use crate::canvas::Tool;
use crate::icons::{self, Icon};
use crate::node_edit::{Hit, NRef, NodeOp};
use crate::theme;
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Shape, Stroke, Ui, pos2, vec2};
use sheetforge_core::geom::{Seg, V2, Vertex, v2};
use sheetforge_core::nodes::NodeKind;

pub const NODE_BLUE: Color32 = Color32::from_rgb(0, 0, 255);
pub const NODE_RED: Color32 = Color32::from_rgb(255, 0, 0);
const RULER: f32 = 19.0;
const RULER_BG: Color32 = Color32::from_rgb(236, 233, 216);

/// The bar's settings, the rulers' zero and guide lines. Kept while the app is open.
pub struct TmView {
    /// White page and rulers (else the app's dark one).
    pub white: bool,
    /// Positions counted from the node before, not from the rulers' zero.
    pub relative: bool,
    /// Distance and angle instead of X and Y.
    pub polar: bool,
    /// An arc's size as its radius instead of how far it bulges.
    pub radius: bool,
    /// Where the rulers count from.
    pub zero: V2,
    /// Guides cross here.
    pub guides: Vec<V2>,
    /// Right button held on a node: the eight tools are round this spot.
    pub wheel: Option<Pos2>,
}

impl Default for TmView {
    fn default() -> Self {
        TmView { white: true, relative: false, polar: false, radius: false, zero: V2::ZERO, guides: vec![], wheel: None }
    }
}

/// The eight tools, where Torchmate has them: column, row, what, name.
const WHEEL: [(i32, i32, NodeOp, &str); 8] = [
    (-1, -1, NodeOp::Sharpen, "Change to Sharp Node"),
    (0, -1, NodeOp::JoinLine, "Join"),
    (1, -1, NodeOp::Smooth, "Convert to Rounded Node"),
    (-1, 0, NodeOp::Reverse, "Change Path Direction"),
    (1, 0, NodeOp::Start, "Make Selected Node the Start Point"),
    (-1, 1, NodeOp::Delete, "Delete Selected Node"),
    (0, 1, NodeOp::Break, "Break"),
    (1, 1, NodeOp::Tangent, "Convert to Tangent Node"),
];
const CELL: f32 = 30.0;

/// A node as Torchmate draws it.
pub fn node_mark(kind: NodeKind, q: Pos2, r: f32, col: Color32) -> Vec<Shape> {
    match kind {
        NodeKind::Sharp => {
            let w = r * 0.42;
            vec![Shape::rect_filled(Rect::from_center_size(q, vec2(r * 2.0, w * 2.0)), 0.0, col), Shape::rect_filled(Rect::from_center_size(q, vec2(w * 2.0, r * 2.0)), 0.0, col)]
        }
        NodeKind::Tangent => vec![Shape::convex_polygon(vec![q + vec2(0.0, -r), q + vec2(r, r * 0.8), q + vec2(-r, r * 0.8)], col, Stroke::NONE)],
        NodeKind::Rounded => vec![Shape::circle_filled(q, r * 0.92, col)],
    }
}

/// One of the eight tools' pictures.
fn tool_mark(p: &egui::Painter, op: NodeOp, c: Pos2) {
    let s = Stroke::new(1.8, NODE_BLUE);
    let red = Stroke::new(2.0, NODE_RED);
    let head = |p: &egui::Painter, at: Pos2, d: egui::Vec2, col: Color32| {
        let n = vec2(-d.y, d.x);
        p.add(Shape::convex_polygon(vec![at + d * 5.0, at + n * 4.0, at - n * 4.0], col, Stroke::NONE));
    };
    match op {
        NodeOp::Sharpen => p.extend(node_mark(NodeKind::Sharp, c, 8.0, NODE_BLUE)),
        NodeOp::Smooth => p.extend(node_mark(NodeKind::Rounded, c, 8.0, NODE_BLUE)),
        NodeOp::Tangent => p.extend(node_mark(NodeKind::Tangent, c, 8.5, NODE_BLUE)),
        NodeOp::JoinLine | NodeOp::Break => {
            // A box whose corner closes (join) or comes apart (break).
            p.add(Shape::line(vec![c + vec2(-1.0, -5.0), c + vec2(7.0, -5.0), c + vec2(7.0, 8.0), c + vec2(-6.0, 8.0), c + vec2(-6.0, 1.0)], s));
            let (a, b) = (c + vec2(-6.0, 0.0), c + vec2(-1.0, -5.0));
            if op == NodeOp::JoinLine {
                p.line_segment([a, b], red);
                head(p, b, vec2(0.7, -0.7), NODE_RED);
            } else {
                head(p, a - vec2(1.0, 0.0), vec2(-1.0, 0.0), NODE_RED);
                head(p, b - vec2(0.0, 1.0), vec2(0.0, -1.0), NODE_RED);
            }
        }
        NodeOp::Reverse => {
            for r in [8.0, 3.6] {
                p.add(Shape::line((0..=20).map(|i| c + egui::Vec2::angled(-2.6 + i as f32 / 20.0 * 5.2) * r).collect(), s));
            }
            head(p, c + egui::Vec2::angled(2.6) * 8.0, vec2(-0.3, -1.0), NODE_RED);
        }
        NodeOp::Start => {
            p.line_segment([c + vec2(-7.0, 7.0), c + vec2(6.0, -6.0)], s);
            p.circle_filled(c + vec2(-7.0, 7.0), 3.4, NODE_RED);
            head(p, c + vec2(4.5, -4.5), vec2(0.75, -0.75), NODE_BLUE);
        }
        NodeOp::Delete => icons::paint(p, Rect::from_center_size(c, vec2(23.0, 23.0)), Icon::Trash, NODE_BLUE),
        _ => {}
    }
}

impl App {
    /// Node editing on Torchmate's white page.
    pub fn white_page(&self) -> bool {
        self.node_mode() && self.tm.white
    }

    // ------------------------------------------------------------------------------- right button

    /// Right button held on a node: the tools appear round it; let go over one to use it.
    /// (A plain right-click still opens the full list.) True while it's up.
    pub fn node_wheel(&mut self, ui: &Ui, pointer: Option<Pos2>) -> bool {
        let (pressed, down, shift) = ui.input(|i| (i.pointer.button_pressed(egui::PointerButton::Secondary), i.pointer.button_down(egui::PointerButton::Secondary), i.modifiers.shift));
        if pressed
            && let Some(p) = pointer
            && let Some(Hit::Node(r)) = self.node_hit_at(p)
        {
            if shift {
                // Shift: a pair of guide lines through it, or take them away again.
                if let Some(q) = self.node_pos(r) {
                    match self.tm.guides.iter().position(|g| g.near(q, 1e-6)) {
                        Some(i) => drop(self.tm.guides.remove(i)),
                        None => self.tm.guides.push(q),
                    }
                }
                return false;
            }
            if !self.nodes.sel.contains(&r) {
                self.nodes.sel = vec![r];
            }
            self.tm.wheel = Some(p);
        }
        let Some(c) = self.tm.wheel else { return false };
        if down {
            return true;
        }
        self.tm.wheel = None;
        if let Some(op) = pointer.and_then(|p| Self::wheel_at(c, p)) {
            self.node_op(op);
            return true;
        }
        false
    }

    fn wheel_at(c: Pos2, p: Pos2) -> Option<NodeOp> {
        let d = (p - c) / CELL;
        let (x, y) = (d.x.round() as i32, d.y.round() as i32);
        // Past the edge still means the one in that direction.
        let (x, y) = if x.abs().max(y.abs()) > 3 { return None } else { (x.clamp(-1, 1), y.clamp(-1, 1)) };
        WHEEL.iter().find(|w| (w.0, w.1) == (x, y)).map(|w| w.2)
    }

    pub fn draw_wheel(&self, p: &egui::Painter, pointer: Option<Pos2>) {
        let Some(c) = self.tm.wheel else { return };
        let all = Rect::from_center_size(c, vec2(CELL, CELL) * 3.0).expand(3.0);
        let on = pointer.and_then(|q| Self::wheel_at(c, q));
        for (x, y, op, name) in WHEEL {
            let at = c + vec2(x as f32, y as f32) * CELL;
            let r = Rect::from_center_size(at, vec2(CELL - 2.0, CELL - 2.0));
            let hot = on == Some(op);
            p.rect(r, 2.0, if hot { Color32::from_rgb(255, 236, 170) } else { Color32::WHITE }, Stroke::new(1.0, if hot { NODE_RED } else { Color32::from_rgb(150, 150, 150) }), egui::StrokeKind::Inside);
            tool_mark(p, op, at);
            if hot {
                let g = p.layout_no_wrap(name.into(), FontId::proportional(12.5), Color32::BLACK);
                let b = Rect::from_center_size(all.center_bottom() + vec2(0.0, 14.0), g.size() + vec2(12.0, 6.0));
                p.rect(b, 3.0, Color32::from_rgb(255, 255, 225), Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Inside);
                p.galley(b.min + vec2(6.0, 3.0), g, Color32::BLACK);
            }
        }
    }

    // ------------------------------------------------------------------------------- page

    /// Rulers along the top and left, and the guides.
    pub fn draw_rulers(&self, p: &egui::Painter) {
        let (v, u) = (&self.view, self.doc.units);
        let r = v.rect;
        for g in &self.tm.guides {
            let q = v.w2s(*g);
            let st = Stroke::new(1.0, Color32::from_rgb(0, 160, 200));
            p.add(Shape::dashed_line(&[pos2(q.x, r.top()), pos2(q.x, r.bottom())], st, 6.0, 4.0));
            p.add(Shape::dashed_line(&[pos2(r.left(), q.y), pos2(r.right(), q.y)], st, 6.0, 4.0));
        }
        let (top, left) = (Rect::from_min_size(r.min, vec2(r.width(), RULER)), Rect::from_min_size(r.min, vec2(RULER, r.height())));
        let step = crate::canvas::nice_step(46.0 / v.scale / u.scale());
        let zero = self.tm.zero;
        let ink = Stroke::new(1.0, Color32::from_rgb(90, 90, 90));
        let num = |x: f64| format!("{}", (x * 1e4).round() / 1e4);
        p.rect_filled(top, 0.0, RULER_BG);
        p.rect_filled(left, 0.0, RULER_BG);
        let vis = v.visible();
        let from = |lo: f64, z: f64| ((lo - z) / u.scale() / step * 5.0).floor() as i64;
        for i in from(vis.min.x, zero.x)..=from(vis.max.x, zero.x) + 1 {
            let x = v.w2s(v2(zero.x + i as f64 * step / 5.0 * u.scale(), 0.0)).x;
            let big = i.rem_euclid(5) == 0;
            p.line_segment([pos2(x, top.bottom()), pos2(x, top.bottom() - if big { 9.0 } else { 4.0 })], ink);
            if big && x > left.right() {
                p.text(pos2(x + 2.0, top.top() + 1.0), Align2::LEFT_TOP, num(i as f64 / 5.0 * step), FontId::proportional(9.5), NODE_BLUE);
            }
        }
        for i in from(vis.min.y, zero.y)..=from(vis.max.y, zero.y) + 1 {
            let y = v.w2s(v2(0.0, zero.y + i as f64 * step / 5.0 * u.scale())).y;
            let big = i.rem_euclid(5) == 0;
            p.line_segment([pos2(left.right(), y), pos2(left.right() - if big { 9.0 } else { 4.0 }, y)], ink);
            if big && y > top.bottom() {
                p.text(pos2(left.left() + 1.0, y - 1.0), Align2::LEFT_BOTTOM, num(i as f64 / 5.0 * step), FontId::proportional(9.5), NODE_BLUE);
            }
        }
        // Where the pointer is.
        if let Some(q) = self.ix.last_pointer.filter(|q| r.contains(*q)) {
            let st = Stroke::new(1.0, NODE_RED);
            p.line_segment([pos2(q.x, top.top()), pos2(q.x, top.bottom())], st);
            p.line_segment([pos2(left.left(), q.y), pos2(left.right(), q.y)], st);
        }
        p.rect_filled(Rect::from_min_size(r.min, vec2(RULER, RULER)), 0.0, RULER_BG);
    }

    /// The arrow that leaves a path's start point, the way the path runs.
    pub fn start_arrow(&self, c: &sheetforge_core::Contour) -> Vec<Shape> {
        if c.seg_count() == 0 {
            return vec![];
        }
        let s = c.seg(0);
        let t = s.tangent(0.0).norm();
        let d = vec2(t.x as f32, -t.y as f32);
        let q = self.view.w2s(s.start());
        let n = vec2(-d.y, d.x);
        let long = ((s.length() * self.view.scale) as f32 * 0.6).clamp(8.0, 24.0);
        let tip = q + d * long;
        let mut out = Shape::dashed_line(&[q, tip], Stroke::new(2.0, Color32::from_rgb(230, 190, 0)), 2.5, 2.0);
        out.push(Shape::line(vec![tip - d * 5.0 + n * 3.5, tip, tip - d * 5.0 - n * 3.5], Stroke::new(1.4, NODE_BLUE)));
        out
    }

    // ------------------------------------------------------------------------------- bar

    pub(crate) fn node_pos(&self, r: NRef) -> Option<V2> {
        self.doc.entity(r.ent)?.contours.get(r.c)?.verts.get(r.i).map(|v| v.p)
    }

    /// The bar over the drawing: where the picked node is, how its line bends, and the tools.
    pub fn node_bar(&mut self, ui: &mut Ui) {
        let u = self.doc.units;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let at = self.ix.cursor - self.tm.zero;
            let n = self.nodes.sel.iter().filter(|r| !r.seg).count();
            ui.label(RichText::new(format!("Nodes: {n}  ({}, {}) {}", u.fmt(at.x), u.fmt(at.y), u.suffix())).monospace().size(11.5).color(theme::TEXT_DIM));
            ui.separator();
            let one = match self.nodes.sel[..] {
                [r] if !r.seg => Some(r),
                _ => None,
            };
            self.position_fields(ui, one);
            ui.separator();
            for (on, i, tip) in [(!self.tm.relative, 0, "Absolute: from the rulers' zero"), (self.tm.relative, 1, "Relative: from the node before")] {
                if ui.selectable_label(on, ["Abs", "Rel"][i]).on_hover_text(tip).clicked() {
                    self.tm.relative = i == 1;
                }
            }
            for (on, i, tip) in [(!self.tm.polar, 0, "Across and up"), (self.tm.polar, 1, "Distance and angle (0° is to the right, 90° is up)")] {
                if ui.selectable_label(on, ["X Y", "Polar"][i]).on_hover_text(tip).clicked() {
                    self.tm.polar = i == 1;
                }
            }
            ui.separator();
            self.bend_field(ui);
            ui.separator();
            ui.add_enabled_ui(!self.nodes.sel.is_empty(), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (op, key) in [(NodeOp::Sharpen, "C"), (NodeOp::Tangent, "C"), (NodeOp::Smooth, "C"), (NodeOp::JoinLine, "J"), (NodeOp::Break, "B"), (NodeOp::Reverse, ""), (NodeOp::Start, "T"), (NodeOp::Delete, "R")] {
                    let name = WHEEL.iter().find(|w| w.2 == op).map_or("", |w| w.3);
                    let (r, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), egui::Sense::click());
                    let on = ui.is_enabled();
                    ui.painter().rect(r, 2.0, if !on { Color32::from_gray(150) } else if resp.hovered() { Color32::from_rgb(255, 236, 170) } else { Color32::from_rgb(244, 243, 238) }, Stroke::NONE, egui::StrokeKind::Inside);
                    tool_mark(ui.painter(), op, r.center());
                    if !on {
                        ui.painter().rect_filled(r, 2.0, Color32::from_rgba_unmultiplied(47, 52, 62, 170));
                    }
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, name));
                    if resp.on_hover_text(if key.is_empty() { name.to_string() } else { format!("{name} ({key})") }).clicked() {
                        self.node_op(op);
                    }
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new("Apply").color(Color32::WHITE)).fill(theme::PRIMARY)).on_hover_text("Done with the nodes: back to picking whole shapes").clicked() {
                    self.nodes.sel.clear();
                    self.sel.clear();
                    self.set_tool(Tool::Select);
                }
                ui.checkbox(&mut self.tm.white, "White page").on_hover_text("Torchmate's white page with rulers, or the dark one");
                ui.add(egui::Label::new(RichText::new(self.say("Hold the right mouse button on a node for tools")).size(12.0).color(theme::TEXT_DIM)).truncate());
            });
        });
    }

    fn position_fields(&mut self, ui: &mut Ui, r: Option<NRef>) {
        let u = self.doc.units;
        let Some((r, p)) = r.and_then(|r| Some((r, self.node_pos(r)?))) else {
            let names = if self.tm.polar { ["Distance", "Angle"] } else { ["X", "Y"] };
            ui.add_enabled_ui(false, |ui| {
                for n in names {
                    let mut z = 0.0;
                    ui.label(n);
                    ui.add(egui::DragValue::new(&mut z));
                }
            });
            return;
        };
        let locked = self.sketch_of(r.ent).is_some();
        let before = self.doc.entity(r.ent).and_then(|e| e.contours.get(r.c)).and_then(|c| c.prev_index(r.i).map(|i| c.verts[i].p));
        let from = if self.tm.relative { before.unwrap_or(self.tm.zero) } else { self.tm.zero };
        let d = p - from;
        let mut to = p;
        ui.add_enabled_ui(!locked, |ui| {
            if self.tm.polar {
                let (mut len, mut deg) = (d.len(), d.angle().to_degrees());
                let a = len_edit(ui, "Distance", &mut len, u).changed();
                ui.label("Angle");
                let b = ui.add(egui::DragValue::new(&mut deg).speed(0.5).max_decimals(3).suffix("°")).changed();
                if a || b {
                    to = from + V2::from_angle(deg.to_radians()) * len;
                }
            } else {
                let mut q = d;
                len_edit(ui, "X", &mut q.x, u);
                len_edit(ui, "Y", &mut q.y, u);
                if q != d {
                    to = from + q;
                }
            }
        });
        if to != p {
            let was = self.doc.clone();
            if let Some(e) = self.doc.entity_mut(r.ent) {
                e.prim = None;
                e.contours[r.c].verts[r.i].p = to;
            }
            self.checkpoint_coalesce("nodexy", was);
            self.nodes.stale = true;
        }
    }

    /// How the line after the picked node (or the picked line) bends.
    fn bend_field(&mut self, ui: &mut Ui) {
        let u = self.doc.units;
        let seg = match self.nodes.sel[..] {
            [r] => self.doc.entity(r.ent).and_then(|e| e.contours.get(r.c)).filter(|c| r.i < c.seg_count()).map(|c| (r, c.seg(r.i))),
            _ => None,
        };
        if ui.selectable_label(!self.tm.radius, "Arc Bulge").on_hover_text("How far the middle of the arc is from a straight line").clicked() {
            self.tm.radius = false;
        }
        if ui.selectable_label(self.tm.radius, "Arc Radius").on_hover_text("The arc's radius").clicked() {
            self.tm.radius = true;
        }
        let Some((r, s)) = seg else {
            ui.add_enabled_ui(false, |ui| ui.add(egui::DragValue::new(&mut 0.0)));
            return;
        };
        let (b, chord) = (s.bulge(), s.start().dist(s.end()));
        let mut v = match s {
            Seg::Line { .. } => 0.0,
            Seg::Arc { r, .. } if self.tm.radius => r * b.signum(),
            Seg::Arc { .. } => b * chord / 2.0,
        };
        let locked = self.sketch_of(r.ent).is_some();
        let changed = ui.add_enabled_ui(!locked, |ui| len_edit(ui, "", &mut v, u).on_hover_text("0 = straight. Minus bends it the other way.").changed()).inner;
        if !changed || chord < 1e-9 {
            return;
        }
        let new = if v.abs() < 1e-9 {
            0.0
        } else if self.tm.radius {
            // The flatter of the two arcs with that radius; no smaller than a half circle.
            let q = (chord / 2.0 / v.abs().max(chord / 2.0)).min(1.0);
            (q.asin() / 2.0).tan() * v.signum()
        } else {
            v * 2.0 / chord
        };
        let was = self.doc.clone();
        if let Some(e) = self.doc.entity_mut(r.ent) {
            e.prim = None;
            e.contours[r.c].verts[r.i].b = new;
        }
        self.checkpoint_coalesce("nodebulge", was);
        self.nodes.stale = true;
    }

    // ------------------------------------------------------------------------------- strip

    /// The tools down the left side, in Torchmate's order.
    pub fn tool_strip(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let mut hit = None;
            for (i, (icon, name, on)) in [
                (Icon::Select, "Select Tool: pick, move, scale and turn whole shapes (V)", self.tool == Tool::Select),
                (Icon::Scissors, "Cut Tool: trim lines back to where they cross (X)", self.tool == Tool::Trim),
                (Icon::Measure, "Measurement Tool: click two points", self.tool == Tool::Measure),
                (Icon::Text, "Text Tool", self.tool == Tool::Text),
                (Icon::Fit, "Zoom: fit everything (F)", false),
                (Icon::Union, "Weld Tool: join the picked shapes into one outline", false),
                (Icon::Polygon, "Shape Tools: draw something new (the Draw tab)", false),
                (Icon::Nodes, "Node Edit Tool: click a shape to see its nodes (N)", self.tool == Tool::Points),
                (Icon::Image, "Scan Tool: trace a picture into cut paths", false),
            ]
            .into_iter()
            .enumerate()
            {
                let (r, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::click());
                let (fill, edge) = if on { (theme::ACCENT_DIM, theme::ACCENT) } else if resp.hovered() { (theme::HOVER_BG, theme::EDGE) } else { (Color32::TRANSPARENT, Color32::TRANSPARENT) };
                ui.painter().rect(r, 4.0, fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
                icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(25.0, 25.0)), icon, if on { Color32::WHITE } else { theme::TEXT });
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
                if resp.on_hover_text(name).clicked() {
                    hit = Some(i);
                }
            }
            match hit {
                Some(0) => self.set_tool(Tool::Select),
                Some(1) => self.set_tool(Tool::Trim),
                Some(2) => self.set_tool(Tool::Measure),
                Some(3) => self.set_tool(Tool::Text),
                Some(4) => self.zoom_extents(),
                Some(5) if self.sel.len() >= 2 => self.weld_selection(),
                Some(5) => self.status("Weld: pick two or more shapes first".into()),
                Some(6) => self.set_tool(Tool::Rect),
                Some(7) => self.set_tool(Tool::Points),
                Some(8) => self.pick_file(crate::files::Pick::Trace, &[("Images", crate::files::IMAGES)]),
                _ => {}
            }
        });
    }

    // ------------------------------------------------------------------------------- keys

    /// Torchmate's node editing keys. True: it was one of them.
    pub fn node_keys(&mut self, ctx: &egui::Context) -> bool {
        use egui::Key;
        if self.sel.is_empty() {
            return false;
        }
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k) && i.modifiers.is_none());
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, Key::F3)) {
            let was = std::mem::take(&mut self.nodes.sel);
            self.node_op(NodeOp::SelectAll);
            self.nodes.sel.retain(|r| !was.contains(r));
            return true;
        }
        if pressed(Key::F3) {
            self.node_op(NodeOp::SelectAll);
            return true;
        }
        let at = self.ix.cursor;
        if pressed(Key::A) {
            self.node_here(at);
            return true;
        }
        if pressed(Key::K) {
            let near = self.sel.iter().filter_map(|id| self.doc.entity(*id)).flat_map(|e| e.contours.iter().enumerate().flat_map(move |(c, k)| k.verts.iter().enumerate().map(move |(i, v)| (v.p.dist(at), NRef { ent: e.id, c, i, seg: false })))).min_by(|a, b| a.0.total_cmp(&b.0));
            self.nodes.sel = near.map(|n| n.1).into_iter().collect();
            return true;
        }
        if self.nodes.sel.is_empty() {
            return false;
        }
        for (k, op) in [(Key::R, NodeOp::Delete), (Key::J, NodeOp::JoinLine), (Key::B, NodeOp::Break), (Key::T, NodeOp::Start), (Key::O, NodeOp::Circle)] {
            if pressed(k) {
                self.node_op(op);
                return true;
            }
        }
        if pressed(Key::D) {
            self.nodes.sel.clear();
            return true;
        }
        if pressed(Key::C) {
            // Sharp, tangent, rounded, and round again.
            let kind = self.nodes.sel.iter().find(|r| !r.seg).and_then(|r| Some(self.doc.entity(r.ent)?.contours.get(r.c)?.node_kind(r.i)));
            let next = match kind {
                Some(NodeKind::Sharp) => NodeOp::Tangent,
                Some(NodeKind::Tangent) => NodeOp::Smooth,
                _ => NodeOp::Sharpen,
            };
            self.node_op(next);
            return true;
        }
        if pressed(Key::U) {
            let mut v = std::mem::take(&mut self.nodes.sel);
            v.sort_by_key(|r| (r.ent, r.c, r.i));
            self.nodes.sel = v.into_iter().step_by(2).collect();
            self.status(format!("Every other node: {} picked", self.nodes.sel.len()));
            return true;
        }
        let first = self.nodes.sel.iter().find(|r| !r.seg).copied();
        if pressed(Key::L)
            && let Some(p) = first.and_then(|r| self.node_pos(r))
        {
            // Again on the same node puts the zero back.
            self.tm.zero = if self.tm.zero.near(p, 1e-9) { V2::ZERO } else { p };
            self.status("The rulers count from that node (L again puts them back)".into());
            return true;
        }
        if pressed(Key::G)
            && let Some(p) = first.and_then(|r| self.node_pos(r))
        {
            let d = p - self.tm.zero;
            let g = d.x.abs().max(d.y.abs());
            if g > 1e-6 {
                self.grid_size = g;
                self.status(format!("Grid set to {} {}", self.doc.units.fmt(g), self.doc.units.suffix()));
            }
            return true;
        }
        for (k, x, y) in [(Key::S, true, true), (Key::H, false, true), (Key::V, true, false)] {
            if pressed(k) {
                self.nodes_to_grid(x, y);
                return true;
            }
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Tab))
            && let Some(r) = first
            && let Some(c) = self.doc.entity(r.ent).and_then(|e| e.contours.get(r.c))
        {
            if let Some(i) = c.next_index(r.i) {
                self.nodes.sel = vec![NRef { i, ..r }];
            }
            return true;
        }
        false
    }

    /// The picked nodes go to the nearest grid line.
    fn nodes_to_grid(&mut self, x: bool, y: bool) {
        let (g, z) = (self.grid_size, self.tm.zero);
        if g <= 0.0 {
            return;
        }
        let to = |v: f64, z: f64| ((v - z) / g).round() * g + z;
        let before = self.doc.clone();
        for r in self.nodes.sel.clone() {
            if r.seg || self.sketch_of(r.ent).is_some() {
                continue;
            }
            if let Some(e) = self.doc.entity_mut(r.ent) {
                e.prim = None;
                let p = &mut e.contours[r.c].verts[r.i].p;
                *p = v2(if x { to(p.x, z.x) } else { p.x }, if y { to(p.y, z.y) } else { p.y });
            }
        }
        self.checkpoint_coalesce("nodegrid", before);
        self.nodes.stale = true;
    }

    /// A new node at the pointer: on from the picked open end, else into the nearest line.
    fn node_here(&mut self, at: V2) {
        if self.sel.iter().any(|id| self.sketch_of(*id).is_some()) {
            self.status("That's a sketch: open it on the Sketch tab, or turn it into a plain path first".into());
            return;
        }
        let end = match self.nodes.sel[..] {
            [r] if !r.seg => self.doc.entity(r.ent).and_then(|e| e.contours.get(r.c)).filter(|c| c.is_end(r.i)).map(|_| r),
            _ => None,
        };
        let near = || {
            self.sel
                .iter()
                .filter_map(|id| self.doc.entity(*id))
                .flat_map(|e| e.contours.iter().enumerate().filter_map(move |(c, k)| k.closest(at).map(|(i, _, d)| (d, NRef { ent: e.id, c, i, seg: true }))))
                .min_by(|a, b| a.0.total_cmp(&b.0))
        };
        let Some(r) = end.or_else(|| near().map(|n| n.1)) else { return };
        self.checkpoint();
        let Some(e) = self.doc.entity_mut(r.ent) else { return };
        e.prim = None;
        let c = &mut e.contours[r.c];
        let new = if !r.seg {
            let i = if r.i == 0 { 0 } else { c.verts.len() };
            c.verts.insert(i, Vertex { p: at, b: 0.0 });
            i
        } else {
            c.verts[r.i].b = 0.0;
            c.verts.insert(r.i + 1, Vertex { p: at, b: 0.0 });
            r.i + 1
        };
        self.nodes.sel = vec![NRef { i: new, seg: false, ..r }];
        self.nodes.stale = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wheel_picks_the_tool_in_that_direction() {
        let c = pos2(100.0, 100.0);
        assert_eq!(App::wheel_at(c, c + vec2(3.0, -4.0)), None);
        assert_eq!(App::wheel_at(c, c + vec2(-30.0, -28.0)), Some(NodeOp::Sharpen));
        assert_eq!(App::wheel_at(c, c + vec2(2.0, 33.0)), Some(NodeOp::Break));
        assert_eq!(App::wheel_at(c, c + vec2(70.0, 0.0)), Some(NodeOp::Start));
        assert_eq!(App::wheel_at(c, c + vec2(300.0, 0.0)), None);
    }
}
