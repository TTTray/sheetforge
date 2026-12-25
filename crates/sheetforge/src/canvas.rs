//! The 2D drawing canvas: view transform, rendering of sheet / shapes / toolpaths / simulation,
//! selection, snapping and the drawing tools.

use crate::app::App;
use crate::theme;
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};
use sheetforge_core::cam::CutKind;
use sheetforge_core::doc::Prim;
use sheetforge_core::sketch::Curve;
use sheetforge_core::geom::{BBox, Contour, Seg, V2, Xform, v2};
use sheetforge_core::Id;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub center: V2,
    /// Pixels per mm.
    pub scale: f64,
    pub rect: Rect,
}

impl Default for View {
    fn default() -> Self {
        View { center: v2(300.0, 300.0), scale: 1.0, rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)) }
    }
}

impl View {
    pub fn w2s(&self, p: V2) -> Pos2 {
        let c = self.rect.center();
        pos2(c.x + ((p.x - self.center.x) * self.scale) as f32, c.y - ((p.y - self.center.y) * self.scale) as f32)
    }
    pub fn s2w(&self, p: Pos2) -> V2 {
        let c = self.rect.center();
        v2(self.center.x + (p.x - c.x) as f64 / self.scale, self.center.y - (p.y - c.y) as f64 / self.scale)
    }
    pub fn fit(&mut self, bb: BBox) {
        if bb.is_empty() {
            return;
        }
        let w = bb.w().max(1.0);
        let h = bb.h().max(1.0);
        let sx = (self.rect.width() as f64 - 60.0).max(50.0) / w;
        let sy = (self.rect.height() as f64 - 60.0).max(50.0) / h;
        self.scale = sx.min(sy).clamp(0.005, 2000.0);
        self.center = bb.center();
    }
    pub fn visible(&self) -> BBox {
        BBox::from_pts(self.s2w(self.rect.left_bottom()), self.s2w(self.rect.right_top()))
    }
    pub fn zoom_at(&mut self, screen: Pos2, factor: f64) {
        let before = self.s2w(screen);
        self.scale = (self.scale * factor).clamp(0.005, 5000.0);
        let after = self.s2w(screen);
        self.center += before - after;
    }
}

/// How a rectangle is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RectBy {
    #[default]
    Corners,
    Centre,
    /// One side's two ends, then how deep: at any angle.
    Side,
    /// The middle of one side, then a corner across from it.
    EdgeCentre,
    /// Two corners, with round ones.
    Rounded,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineBy {
    #[default]
    Two,
    /// Its middle, then an end.
    Mid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SlotBy {
    #[default]
    Centres,
    /// The two far ends.
    Overall,
    /// The middle, then one end's centre.
    Centre,
    /// Along an arc: start, end, and a point it passes through.
    Arc3,
    /// Along an arc round a centre.
    ArcCentre,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PolyBy {
    /// Corners on a circle.
    #[default]
    Inside,
    /// Sides touching a circle.
    Outside,
    /// One side's two ends.
    Edge,
}

/// Long construction lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum XBy {
    #[default]
    Two,
    Level,
    Plumb,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CircleBy {
    #[default]
    Centre,
    TwoPoints,
    ThreePoints,
    /// Touching picked lines or circles (in a sketch).
    Tan2,
    Tan3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArcBy {
    #[default]
    ThreePoints,
    Centre,
    /// Carries on from the end of a line or arc.
    Tangent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pan,
    Line,
    Polyline,
    Rect,
    Circle,
    Arc,
    Polygon,
    Star,
    Slot,
    Ellipse,
    Text,
    Measure,
    StartPoint,
    Points,
    Trim,
    Spline,
    /// A point by itself (in a sketch).
    Point,
    /// A long construction line (in a sketch).
    XLine,
}

impl Tool {
    /// Tools that put geometry into a sketch.
    pub fn sketches(self) -> bool {
        matches!(self, Tool::Line | Tool::Polyline | Tool::Rect | Tool::Circle | Tool::Arc | Tool::Slot | Tool::Polygon | Tool::Ellipse | Tool::Star | Tool::Spline | Tool::Point | Tool::XLine)
    }
    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Pan => "Pan",
            Tool::Line => "Line",
            Tool::Polyline => "Polyline",
            Tool::Rect => "Rectangle",
            Tool::Circle => "Circle",
            Tool::Arc => "Arc",
            Tool::Polygon => "Polygon",
            Tool::Star => "Star",
            Tool::Slot => "Slot",
            Tool::Ellipse => "Ellipse",
            Tool::Text => "Text",
            Tool::Measure => "Measure",
            Tool::StartPoint => "Start point",
            Tool::Points => "Nodes",
            Tool::Trim => "Trim",
            Tool::Spline => "Spline",
            Tool::Point => "Point",
            Tool::XLine => "Construction Line",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Tool::Select => "Click to select · Shift/Ctrl add · drag box (→ window, ← crossing) · drag shapes to move",
            Tool::Pan => "Drag to pan · scroll to zoom",
            Tool::Line => "Click start, click end · Shift = 15° steps · Esc to cancel",
            Tool::Polyline => "Click points · click the first point to close · Enter / double-click / right-click to finish",
            Tool::Rect => "Click two corners (or set W/H in the tool bar and click once)",
            Tool::Circle => "Click centre, then radius (or set Ø in the tool bar)",
            Tool::Arc => "Click centre, start point, then end point (counter-clockwise)",
            Tool::Polygon => "Click centre, then a corner",
            Tool::Star => "Click centre, then an outer point",
            Tool::Slot => "Click the two end centres (width in the tool bar)",
            Tool::Ellipse => "Click centre, then a corner of its bounding box",
            Tool::Text => "Click to place text, then edit it in Properties",
            Tool::Measure => "Click two points to measure",
            Tool::StartPoint => "Click on a shape's edge to start (pierce) its cut there · right-click a shape to clear",
            Tool::Points => "Click a shape to see its nodes · drag to move · round handles bend · right-click for more",
            Tool::Trim => "Click the piece of a line/arc to remove — it's cut back to where other shapes cross it",
            Tool::Point => "Click to place a point",
            Tool::XLine => "Click where it goes",
            Tool::Spline => "Click points for the curve to run through · click the first point to close · Enter / double-click / right-click to finish",
        }
    }
}

/// Selection transform handles: 0..8 = corners/edges going round from bottom-left, Rotate = knob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Scale(u8),
    Rotate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapKind {
    Grid,
    End,
    Mid,
    Center,
    /// Somewhere along a sketch line.
    On,
    /// Lined up level or plumb with a recent end/mid/centre point (dotted guide).
    Align,
}

#[derive(Default)]
pub struct Interaction {
    pub pts: Vec<V2>,
    pub drag_move: Option<(V2, V2)>,
    /// Active handle drag: (handle, bbox at start, current transform).
    pub handle: Option<(Handle, BBox, Xform)>,
    pub box_start: Option<Pos2>,
    pub measure: Option<(V2, V2)>,
    pub hover: Option<Id>,
    pub snap: Option<(V2, SnapKind)>,
    pub cursor: V2,
    /// Value boxes that follow the cursor while placing a shape (SolidCraft-style): typed text.
    pub inline: [String; 2],
    pub inline_focus: usize,
    /// Typed values of the shape just placed, turned into dimensions when it goes into a sketch.
    pub pending_dims: Option<(Tool, [Option<f64>; 2])>,
    /// The same sizes as formulas, where they were typed as one.
    pub pending_exprs: Vec<Option<String>>,
    /// The middle point a line or rectangle was drawn from.
    pub pending_middle: Option<V2>,
    /// The last two end/mid/centre points the cursor snapped to: alignment guides come from them.
    pub align_refs: Vec<V2>,
    /// Line chain in a sketch: the last curve placed, and whether the next piece is a tangent arc.
    pub chain_last: Option<usize>,
    pub tangent_arc: bool,
    pub chain_len: usize,
    /// Rest gesture: (armed after moving away, time the cursor came back to the chain end).
    pub dwell: (bool, Option<f64>),
    /// A tangent arc from a plain shape's end: which way that end runs.
    pub start_dir: Option<V2>,
    /// Sizes typed for earlier clicks of the shape being drawn.
    pub typed: Vec<Option<f64>>,
    /// The new piece should be tangent to this curve.
    pub pending_tangent: Option<usize>,
    /// Working inside this group: clicks pick single shapes in it instead of the whole group.
    pub group_focus: Option<Id>,
    /// A touch screen has been used: bigger pick and snap distances for fingers.
    pub touch: bool,
    /// Two fingers are (or were, until all lift) on the canvas: pinch zoom and pan only.
    pub touch_gesture: bool,
    /// One finger dragging on empty canvas pans the view (touch, Select tool).
    pub touch_pan: bool,
    /// Touch: one-finger drags on empty canvas draw a selection box instead of panning.
    pub touch_box: bool,
    /// Last place the pointer or finger was seen over the canvas.
    pub last_pointer: Option<Pos2>,
}

/// A slot along an arc, `w` wide.
fn arc_slot(c: V2, r: f64, start: f64, sweep: f64, w: f64) -> Option<Contour> {
    let (big, small) = (r + w / 2.0, r - w / 2.0);
    if small <= 1e-3 || sweep.abs() < 1e-3 || sweep.abs() > 2.0 * PI - 1e-3 {
        return None;
    }
    let (start, sweep) = if sweep < 0.0 { (start + sweep, -sweep) } else { (start, sweep) };
    let at = |a: f64, r: f64| c + V2::from_angle(a) * r;
    let (b, half) = ((sweep / 4.0).tan(), 1.0);
    let v = |p: V2, b: f64| sheetforge_core::geom::Vertex { p, b };
    Some(Contour::new(vec![v(at(start, big), b), v(at(start + sweep, big), half), v(at(start + sweep, small), -b), v(at(start, small), half)], true))
}

/// An arc leaving `a` along direction `t` and ending at `b` (None if `b` is straight ahead).
pub fn tangent_arc(a: V2, t: V2, b: V2) -> Option<Prim> {
    let n = t.perp();
    let ab = a - b;
    let den = 2.0 * n.dot(ab);
    if den.abs() < 1e-9 || a.dist(b) < 1e-9 {
        return None;
    }
    let k = -ab.dot(ab) / den;
    let c = a + n * k;
    let r = k.abs();
    let start = (a - c).angle();
    let mut sweep = (b - c).angle() - start;
    if k > 0.0 {
        // Centre on the left: turning left, counter-clockwise.
        while sweep <= 0.0 {
            sweep += 2.0 * PI;
        }
    } else {
        while sweep >= 0.0 {
            sweep -= 2.0 * PI;
        }
    }
    Some(Prim::Arc { c, r, start, sweep })
}

/// Triangulated "finished metal" preview: world-space triangles per part region.
pub struct MetalCache {
    pub source: Vec<sheetforge_core::doc::Shared<sheetforge_core::doc::Entity>>,
    /// Layers too: hiding one hides its parts from the preview.
    pub layers: Vec<sheetforge_core::doc::Layer>,
    pub meshes: Vec<(Vec<V2>, Vec<u32>)>,
}

pub fn build_metal(doc: &sheetforge_core::Document) -> Vec<(Vec<V2>, Vec<u32>)> {
    use sheetforge_core::geom::point_in_poly;
    let mut loops: Vec<(Vec<V2>, BBox, f64)> = vec![];
    for e in &doc.entities {
        if !doc.layer(e.layer).is_some_and(|l| l.visible) {
            continue;
        }
        for c in &e.contours {
            if c.closed && c.area().abs() > 1e-6 {
                let mut pts = c.flatten(0.15);
                pts.pop();
                loops.push((pts, c.bbox(), c.area().abs()));
            }
        }
    }
    if loops.len() > 6000 {
        return vec![];
    }
    loops.sort_by(|a, b| b.2.total_cmp(&a.2));
    let n = loops.len();
    let mut parent: Vec<Option<usize>> = vec![None; n];
    let mut depth = vec![0usize; n];
    for i in 0..n {
        let probe = loops[i].0[0];
        for j in (0..i).rev() {
            if loops[j].1.contains_box(&loops[i].1) && point_in_poly(&loops[j].0, probe) {
                parent[i] = Some(j);
                depth[i] = depth[j] + 1;
                break;
            }
        }
    }
    let mut out = vec![];
    for i in 0..n {
        if !depth[i].is_multiple_of(2) {
            continue;
        }
        let mut verts: Vec<V2> = loops[i].0.clone();
        let mut holes: Vec<usize> = vec![];
        for k in 0..n {
            if parent[k] == Some(i) {
                holes.push(verts.len());
                verts.extend(loops[k].0.iter().copied());
            }
        }
        let flat: Vec<f64> = verts.iter().flat_map(|p| [p.x, p.y]).collect();
        if let Ok(tris) = earcutr::earcut(&flat, &holes, 2) {
            out.push((verts, tris.into_iter().map(|t| t as u32).collect()));
        }
    }
    out
}

pub struct SimPlan {
    pub steps: Vec<SimStep>,
    pub total: f64,
}

pub struct SimStep {
    pub t0: f64,
    pub dur: f64,
    pub seg: Option<Seg>,
    pub from: V2,
    pub to: V2,
    pub cutting: bool,
    pub cut: usize,
}

impl SimPlan {
    /// The same times as `Toolpath::stats`, laid out along the path.
    pub fn build(doc: &sheetforge_core::Document, tp: &sheetforge_core::cam::Toolpath, m: &sheetforge_core::library::Machine) -> SimPlan {
        let mut steps = vec![];
        let mut t = 0.0;
        let mut pos = V2::ZERO;
        let mut step = |t: &mut f64, dur: f64, seg: Option<Seg>, from: V2, to: V2, cut: usize| {
            let cutting = seg.is_some();
            steps.push(SimStep { t0: *t, dur, seg, from, to, cutting, cut });
            *t += dur;
        };
        for (ci, cut) in tp.cuts.iter().enumerate() {
            step(&mut t, pos.dist(cut.pierce) / m.rapid.max(1.0) * 60.0, None, pos, cut.pierce, ci);
            let op = doc.operations.get(cut.op);
            step(&mut t, op.map_or(0.0, |o| cut.wait(o, m.touch_off_time())), None, cut.pierce, cut.pierce, ci);
            for s in cut.segs() {
                step(&mut t, s.length() / cut.feed.max(1.0) * 60.0, Some(s), s.start(), s.end(), ci);
            }
            pos = cut.end();
            step(&mut t, op.map_or(0.0, |o| o.tool.end_delay), None, pos, pos, ci);
        }
        SimPlan { steps, total: t }
    }
    /// Torch position, current cut index and whether it's firing at time t.
    pub fn at(&self, t: f64) -> (V2, usize, bool) {
        let idx = self.steps.partition_point(|s| s.t0 + s.dur < t).min(self.steps.len().saturating_sub(1));
        let Some(s) = self.steps.get(idx) else { return (V2::ZERO, 0, false) };
        let f = if s.dur > 0.0 { ((t - s.t0) / s.dur).clamp(0.0, 1.0) } else { 1.0 };
        let p = match &s.seg {
            Some(seg) => seg.at(f),
            None => s.from.lerp(s.to, f),
        };
        let firing = s.cutting || (s.seg.is_none() && s.from.near(s.to, 1e-9) && f > 0.5);
        (p, s.cut, firing)
    }
}

fn contour_screen(view: &View, c: &Contour, xf: Option<&Xform>) -> Vec<Pos2> {
    let tol = (0.6 / view.scale).max(1e-4);
    let pts = c.flatten(tol);
    match xf {
        Some(x) => pts.into_iter().map(|p| view.w2s(x.apply(p))).collect(),
        None => pts.into_iter().map(|p| view.w2s(p)).collect(),
    }
}

fn p_dashed(shapes: &mut Vec<Shape>, pts: &[Pos2], st: Stroke) {
    shapes.extend(Shape::dashed_line(pts, st, 6.0, 4.0));
}

fn seg_screen(view: &View, s: &Seg, out: &mut Vec<Pos2>) {
    let tol = (0.6 / view.scale).max(1e-4);
    if out.is_empty() {
        out.push(view.w2s(s.start()));
    }
    let mut pts = vec![];
    s.flatten_into(tol, &mut pts);
    out.extend(pts.into_iter().map(|p| view.w2s(p)));
}

/// A tip written for mouse and keyboard, in words for a finger: taps, and no keys to press.
fn touch_words(tip: &str) -> String {
    let mut t = tip.to_string();
    // Typing straight onto the drawing needs a keyboard (the boxes above the drawing don't).
    if let Some(i) = t.find(", or type ") {
        t.truncate(i);
    }
    // A shortcut key at the end: "click two lines (E)".
    if let [.., b' ', b'(', b'A'..=b'Z', b')'] = t.as_bytes() {
        t.truncate(t.len() - 4);
    }
    for (mouse, touch) in [
        (" · Shift = 15° steps · Esc to cancel", ""),
        (" · type a length · A for a tangent arc · right-click or Esc ends", " · press and hold to end"),
        (" · A for a straight line", ""),
        ("Enter / double-click / right-click to finish", "press and hold to finish"),
        (", then press Enter", ", then press Next"),
        ("Shift+click adds · pick a constraint, or D for a dimension · Del removes", "Pick a constraint or Dimension · Delete removes"),
        (" to add a node, Del takes one out\n• Shift adds to what's picked", " to add a node, Delete takes one out\n• Box picks several at once"),
        ("Right-click", "Press and hold"),
        ("Double-click", "Double-tap"),
        ("double-click", "double-tap"),
        ("right-click", "press and hold"),
        ("Click", "Tap"),
        ("click", "tap"),
    ] {
        t = t.replace(mouse, touch);
    }
    t
}

pub fn nice_step(min_world: f64) -> f64 {
    let p = 10f64.powf(min_world.log10().floor());
    for m in [1.0, 2.0, 5.0, 10.0] {
        if p * m >= min_world {
            return p * m;
        }
    }
    p * 10.0
}

impl App {
    pub fn canvas_ui(&mut self, ui: &mut egui::Ui) {
        if let Some(id) = self.node.open_next.take() {
            self.enter_sketch(id);
        }
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = resp.rect;
        if self.view.rect != rect {
            self.view.rect = rect;
            if !self.first_fit {
                // (The sheet, or the drawing SheetForge was started with.)
                self.zoom_extents();
                self.first_fit = self.layout_checked;
            }
        }
        let view = self.view;
        painter.rect_filled(rect, 0.0, if self.white_page() { Color32::WHITE } else { theme::CANVAS });
        self.draw_grid(&painter);
        self.draw_sheet(&painter);
        self.draw_underlay(ui, &painter);

        // ---------------------------------------------------------------- input
        // A lifted finger leaves no hover position in the very frame its tap lands: use where it
        // last was, so taps (select, place a point) still know where they happened.
        // (Not where a card or window lies over the drawing.)
        let hover = ui.input(|i| i.pointer.hover_pos()).filter(|p| resp.is_pointer_button_down_on() || ui.ctx().layer_id_at(*p).is_none_or(|l| l == ui.layer_id()));
        let lifted = resp.clicked() || resp.secondary_clicked() || resp.drag_stopped();
        // (On a slow device a whole tap can land in one frame, so the tap itself says where it was.)
        let pointer = hover.or(if lifted { resp.interact_pointer_pos().or(self.ix.last_pointer) } else { None });
        if pointer.is_some() {
            self.ix.last_pointer = pointer;
        }
        let hovering = pointer.is_some_and(|p| rect.contains(p));
        if let Some(p) = pointer {
            self.ix.cursor = view.s2w(p);
        }
        // Touch: two fingers pinch-zoom and pan; whatever one finger had started is dropped.
        let (multi, touching, has_touch) = ui.input(|i| (i.multi_touch(), i.any_touches(), i.has_touch_screen()));
        self.ix.touch |= has_touch;
        if let Some(mt) = multi.filter(|m| rect.contains(m.center_pos) || self.ix.touch_gesture) {
            self.ix.touch_gesture = true;
            self.ix.drag_move = None;
            self.ix.handle = None;
            self.ix.box_start = None;
            self.ix.touch_pan = false;
            if mt.zoom_delta != 1.0 {
                self.view.zoom_at(mt.center_pos, mt.zoom_delta as f64);
            }
            let d = mt.translation_delta;
            self.view.center -= v2(d.x as f64 / self.view.scale, -d.y as f64 / self.view.scale);
        } else if !touching {
            self.ix.touch_gesture = false;
        }
        let gesture = self.ix.touch_gesture;
        if touching {
            // A finger held still sends no events; keep looking so press-and-hold opens the menu.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        // Touch, Select tool: a drag pans unless it starts on a handle or an already-selected
        // shape (so a stray finger can't move a part: tap it first, then drag it).
        if resp.drag_started_by(egui::PointerButton::Primary)
            && touching
            && !gesture
            && !self.ix.touch_box
            && let Some(o) = ui.input(|i| i.pointer.press_origin())
            && if self.node_mode() {
                self.node_hit_at(o).is_none()
            } else if self.sketch_select_mode() {
                self.node_hit(o).is_none()
            } else {
                self.tool == Tool::Select && self.handle_at(o).is_none() && self.pick(o, self.tol()).is_none_or(|id| !self.sel.contains(&id))
            }
        {
            self.ix.touch_pan = true;
        }
        if !resp.dragged() && !resp.drag_stopped() {
            self.ix.touch_pan = false;
        }
        if hovering && multi.is_none() && !gesture {
            let (scroll, zoom, mods) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers));
            if let Some(p) = pointer {
                if zoom != 1.0 {
                    self.view.zoom_at(p, zoom as f64);
                } else if scroll.y != 0.0 && !mods.shift {
                    self.view.zoom_at(p, (scroll.y as f64 * 0.0025).exp());
                } else if scroll.x != 0.0 || (mods.shift && scroll.y != 0.0) {
                    let d = if mods.shift { vec2(scroll.y, 0.0) } else { scroll };
                    self.view.center -= v2(d.x as f64 / self.view.scale, -d.y as f64 / self.view.scale);
                }
            }
        }
        let panning = gesture
            || (self.ix.touch_pan && resp.dragged())
            || resp.dragged_by(egui::PointerButton::Middle)
            || (resp.dragged_by(egui::PointerButton::Secondary) && self.tm.wheel.is_none())
            || (self.tool == Tool::Pan && resp.dragged_by(egui::PointerButton::Primary))
            || (ui.input(|i| i.key_down(egui::Key::Space)) && resp.dragged_by(egui::PointerButton::Primary));
        if panning && !gesture {
            let d = resp.drag_delta();
            self.view.center -= v2(d.x as f64 / self.view.scale, -d.y as f64 / self.view.scale);
        }
        let view = self.view;

        // Snapping for drawing tools.
        let picking = self.sketch_edit.is_some() && matches!(self.tool, Tool::Trim);
        let drawing = !picking && !matches!(self.tool, Tool::Select | Tool::Pan) && (!self.node_mode() || self.nodes.dragging());
        let sketch_drag = matches!(self.node.drag, Some(crate::sketch_ui::NodeRef::Pt(_)));
        self.ix.snap = None;
        if let Some(p) = pointer.filter(|_| hovering && !panning)
            && (drawing || sketch_drag || self.ix.drag_move.is_some()) {
                self.ix.snap = self.find_snap(p);
                self.align(p);
            }
        let snapped = self.ix.snap.map(|s| s.0).unwrap_or(self.ix.cursor);

        // Hover pick.
        self.ix.hover = None;
        if hovering && !panning && self.ix.box_start.is_none() && self.ix.drag_move.is_none() && self.ix.handle.is_none()
            && let Some(p) = pointer {
                self.ix.hover = self.pick(p, self.tol());
            }

        if self.tool == Tool::Select && self.sketch_edit.is_none() {
            if resp.secondary_clicked()
                && let Some(p) = pointer
            {
                self.nodes.menu_at = self.view.s2w(p);
            }
            if resp.secondary_clicked()
                && let Some(p) = pointer
                && let Some(id) = self.pick(p, self.tol())
                && !self.sel.contains(&id)
            {
                let alt = resp.ctx.input(|i| i.modifiers.alt);
                self.sel = self.pick_ids(id, alt);
            }
            resp.context_menu(|ui| self.context_menu(ui));
        }
        if self.tool == Tool::Select
            && let Some(p) = pointer
            && let Some((h, _)) = self.ix.handle.map(|h| (h.0, ())).or_else(|| self.handle_at(p).map(|x| (x.0, ())))
        {
            let icon = match h {
                Handle::Rotate => egui::CursorIcon::Alias,
                Handle::Scale(0 | 4) => egui::CursorIcon::ResizeNeSw,
                Handle::Scale(2 | 6) => egui::CursorIcon::ResizeNwSe,
                Handle::Scale(1 | 5) => egui::CursorIcon::ResizeVertical,
                Handle::Scale(_) => egui::CursorIcon::ResizeHorizontal,
            };
            ui.ctx().set_cursor_icon(icon);
        }
        if !panning {
            if self.node_mode() {
                self.node_edit_input(ui, &resp, pointer);
            } else if self.sketch_select_mode() {
                self.node_input(ui, &resp, pointer);
            } else {
                match self.tool {
                    Tool::Select => self.select_input(&resp, pointer),
                    Tool::Pan => {}
                    _ => self.draw_input(ui, &resp, snapped),
                }
            }
        }

        // ---------------------------------------------------------------- render
        let moving = self.ix.drag_move.map(|(a, b)| Xform::translate(b - a)).or(self.ix.handle.map(|h| h.2));
        if self.show_metal {
            self.draw_metal(&painter);
        }
        self.draw_entities(&painter, moving.as_ref());
        // Working inside a group: a dashed box round the whole group, with its name.
        if let Some(g) = self.ix.group_focus {
            let bb = self.doc.entities.iter().filter(|e| e.group == Some(g)).fold(BBox::EMPTY, |b, e| b.union(&e.bbox()));
            // Nothing in the group selected any more (deleted, deselected, undo…): we've left it.
            let still_in = self.sel.iter().any(|id| self.doc.entity(*id).is_some_and(|e| e.group == Some(g)));
            if bb.is_empty() || !still_in {
                self.ix.group_focus = None;
            } else {
                let r = Rect::from_two_pos(self.view.w2s(bb.min), self.view.w2s(bb.max)).expand(10.0);
                let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                painter.add(Shape::dashed_line(&pts, Stroke::new(1.2, theme::PURPLE), 7.0, 4.0));
                let name = self.doc.groups.iter().find(|x| x.id == g).map(|x| x.name.clone()).unwrap_or_else(|| "Group".into());
                painter.text(r.left_top() + vec2(0.0, -4.0), egui::Align2::LEFT_BOTTOM, format!("Inside {name} · {}", if self.ix.touch { "tap outside to leave" } else { "Esc to leave" }), egui::FontId::proportional(11.0), theme::PURPLE);
            }
        }
        if self.show_toolpath && self.sketch_edit.is_none() && !self.node_mode() {
            self.draw_toolpath(&painter);
        }
        if self.show_holes && self.sketch_edit.is_none() && !self.node_mode() {
            self.draw_hole_preview(&painter);
        }
        if self.node_mode() {
            self.draw_node_edit(&painter);
            if self.tm.white {
                self.draw_rulers(&painter);
            }
            self.draw_wheel(&painter, pointer);
        }
        if self.sketch_edit.is_some() {
            if self.node.drag.is_none() {
                self.sketch_state();
            }
            self.draw_nodes(&painter);
            self.dim_editor(ui);
        }
        self.draw_preview(&painter, snapped);
        if let Some(start) = self.ix.box_start.or(self.node.box_from)
            && let Some(p) = pointer
        {
            let r = Rect::from_two_pos(start, p);
            let crossing = p.x < start.x;
            let col = if crossing { theme::OK } else { theme::ACCENT };
            painter.rect_filled(r, 0.0, col.gamma_multiply(0.08));
            if crossing {
                let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                painter.add(Shape::dashed_line(&pts, Stroke::new(1.0, col), 5.0, 3.0));
            } else {
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, col), egui::StrokeKind::Middle);
            }
        }
        if self.show_toolpath || self.tool == Tool::StartPoint {
            for e in &self.doc.entities {
                for h in &e.start_hints {
                    let q = view.w2s(*h);
                    painter.add(Shape::convex_polygon(vec![q + vec2(0.0, -7.0), q + vec2(5.0, 0.0), q + vec2(0.0, 7.0), q + vec2(-5.0, 0.0)], theme::OK.gamma_multiply(0.85), Stroke::NONE));
                }
            }
        }
        if let Some((kind_pos, kind)) = self.ix.snap {
            let s = view.w2s(kind_pos);
            let st = Stroke::new(1.5, if self.sketch_edit.is_some() { theme::SK_INK } else { theme::WARN });
            match kind {
                SnapKind::End => {
                    painter.rect_stroke(Rect::from_center_size(s, vec2(10.0, 10.0)), 0.0, st, egui::StrokeKind::Middle);
                }
                SnapKind::Mid => {
                    painter.add(Shape::closed_line(vec![s + vec2(0.0, -6.0), s + vec2(6.0, 5.0), s + vec2(-6.0, 5.0)], st));
                }
                SnapKind::Center => {
                    painter.circle_stroke(s, 5.5, st);
                    painter.line_segment([s - vec2(3.0, 0.0), s + vec2(3.0, 0.0)], st);
                    painter.line_segment([s - vec2(0.0, 3.0), s + vec2(0.0, 3.0)], st);
                }
                SnapKind::Grid => {
                    painter.circle_filled(s, 2.5, theme::WARN);
                }
                SnapKind::On => {
                    painter.line_segment([s - vec2(5.0, 5.0), s + vec2(5.0, 5.0)], st);
                    painter.line_segment([s - vec2(5.0, -5.0), s + vec2(5.0, -5.0)], st);
                }
                SnapKind::Align => {
                    // Dotted guides back to the point(s) it lines up with.
                    for r in &self.ix.align_refs {
                        let rs = view.w2s(*r);
                        if (r.x - kind_pos.x).abs() < 1e-9 || (r.y - kind_pos.y).abs() < 1e-9 {
                            painter.add(Shape::dashed_line(&[rs, s], Stroke::new(1.0, theme::WARN.gamma_multiply(0.8)), 2.0, 4.0));
                            painter.circle_stroke(rs, 3.5, Stroke::new(1.0, theme::WARN));
                        }
                    }
                    painter.circle_filled(s, 2.5, theme::WARN);
                }
            }
        }
        // Crosshair for drawing tools.
        if drawing
            && hovering
            && let Some(_p) = pointer
        {
            let s = view.w2s(snapped);
            if self.sketch_edit.is_some() {
                painter.circle_stroke(s, 6.0, Stroke::new(1.5, theme::SK_INK));
            } else {
                let st = Stroke::new(1.0, theme::TEXT_DIM.gamma_multiply(0.6));
                painter.line_segment([pos2(rect.left(), s.y), pos2(rect.right(), s.y)], st);
                painter.line_segment([pos2(s.x, rect.top()), pos2(s.x, rect.bottom())], st);
            }
            let at = snapped - self.sketch_zero();
            let u = self.doc.units;
            let left = s.x + 130.0 > rect.right();
            painter.text(
                s + vec2(if left { -12.0 } else { 12.0 }, 12.0),
                if left { egui::Align2::RIGHT_TOP } else { egui::Align2::LEFT_TOP },
                format!("{} {}, {} {}", u.fmt(at.x), u.suffix(), u.fmt(at.y), u.suffix()),
                egui::FontId::monospace(11.0),
                theme::TEXT_DIM,
            );
        }
        // Hint line, where the strip above doesn't say it.
        if !self.hint_in_strip {
        painter.text(
            // (Clear of the rulers on the white page.)
            rect.left_top() + if self.white_page() { vec2(26.0, 24.0) } else { vec2(10.0, 8.0) },
            egui::Align2::LEFT_TOP,
            self.tool_hint(),
            egui::FontId::proportional(11.5),
            if self.white_page() { Color32::from_gray(90) } else { theme::TEXT_DIM },
        );
        }
        if self.sim.playing {
            ui.ctx().request_repaint_after(crate::app::ANIM_FRAME);
        }
    }

    fn context_menu(&mut self, ui: &mut egui::Ui) {
        let has = !self.sel.is_empty();
        if !has {
            if ui.button("Paste").clicked() {
                self.paste();
                ui.close();
            }
            if ui.button("Select all").clicked() {
                self.select_all();
                ui.close();
            }
            if ui.button("Zoom to fit").clicked() {
                self.zoom_extents();
                ui.close();
            }
            return;
        }
        ui.label(egui::RichText::new(format!("{} selected", self.sel.len())).small().color(theme::TEXT_DIM));
        // Straight to the nodes, with the bit under the pointer already picked.
        if ui.button(egui::RichText::new("Edit nodes here").strong()).on_hover_text("Show this shape's nodes to move, delete, join or bend them (Modify tab)").clicked() {
            self.edit_nodes_here();
            ui.close();
        }
        if ui.button("Open in Sketch").on_hover_text("Edit it with dimensions and constraints").clicked() {
            self.convert_selection_to_sketch();
            ui.close();
        }
        ui.separator();
        let items: [(&str, fn(&mut App)); 13] = [
            ("Duplicate", |a| a.duplicate_selection()),
            ("Copy", |a| a.copy()),
            ("Delete", |a| a.delete_selection()),
            ("Rotate 90° CCW", |a| a.rotate_selection(90.0)),
            ("Rotate 90° CW", |a| a.rotate_selection(-90.0)),
            ("Mirror left/right", |a| a.mirror_selection(true)),
            ("Mirror top/bottom", |a| a.mirror_selection(false)),
            ("Move to sheet corner", |a| a.align_selection("origin")),
            ("Center on sheet", |a| a.align_selection("center")),
            ("Group", |a| a.group_selection()),
            ("Ungroup", |a| a.ungroup_selection()),
            ("Weld overlaps", |a| a.weld_selection()),
            ("Explode", |a| a.explode_selection()),
        ];
        for (i, (label, f)) in items.iter().enumerate() {
            if i == 3 || i == 7 || i == 9 {
                ui.separator();
            }
            if ui.button(*label).clicked() {
                f(self);
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Array…").clicked() {
            self.dialogs.array_open = true;
            ui.close();
        }
        if ui.button("Offset…").clicked() {
            self.dialogs.offset_open = true;
            ui.close();
        }
        if ui.button("Fillet / simplify…").clicked() {
            self.dialogs.corner_open = true;
            ui.close();
        }
        if ui.button("Stencil bridges…").clicked() {
            self.dialogs.bridge_open = true;
            ui.close();
        }
    }

    fn zoom_sheet(&mut self) {
        let n = self.doc.sheet_count.max(1) - 1;
        let mut bb = BBox::from_pts(V2::ZERO, self.doc.sheet_origin(n) + v2(self.doc.sheet.w, self.doc.sheet.h));
        bb = bb.union(&self.doc.bbox());
        self.view.fit(bb);
    }

    /// Frame the selected shapes together with the sheet (so "Show me" puts them in context).
    pub fn zoom_to_selection(&mut self) {
        let sel = self.doc.bbox_of(&self.sel);
        if sel.is_empty() {
            return;
        }
        let n = self.doc.sheet_count.max(1) - 1;
        let bb = sel.union(&BBox::from_pts(V2::ZERO, self.doc.sheet_origin(n) + v2(self.doc.sheet.w, self.doc.sheet.h)));
        self.view.fit(bb.expand(bb.w().max(bb.h()) * 0.04));
    }

    pub fn zoom_extents(&mut self) {
        let mut bb = self.doc.bbox();
        if self.doc.sheet_count > 1 && !bb.is_empty() {
            // Show every sheet of a multi-sheet job.
            let n = self.doc.sheet_count - 1;
            bb = bb.union(&BBox::from_pts(V2::ZERO, self.doc.sheet_origin(n) + v2(self.doc.sheet.w, self.doc.sheet.h)));
        }
        if bb.is_empty() {
            self.zoom_sheet();
        } else {
            self.view.fit(bb.expand(bb.w().max(bb.h()) * 0.04));
        }
    }

    fn draw_grid(&self, p: &egui::Painter) {
        let v = &self.view;
        let units = self.doc.units.scale();
        let minor = nice_step(14.0 / v.scale / units) * units;
        let major = minor * if (minor / units).log10().fract().abs() < 1e-6 || (minor / units * 10.0).round() == 10.0 { 10.0 } else { 5.0 };
        let vis = v.visible();
        let zero = self.sketch_zero();
        if self.sketch_edit.is_some() && !self.sk.grid {
            return;
        }
        let draw = |step: f64, col: Color32| {
            if step * v.scale < 6.0 {
                return;
            }
            let x0 = ((vis.min.x - zero.x) / step).floor() as i64;
            let x1 = ((vis.max.x - zero.x) / step).ceil() as i64;
            for i in x0..=x1 {
                let x = v.w2s(v2(zero.x + i as f64 * step, 0.0)).x;
                p.line_segment([pos2(x, v.rect.top()), pos2(x, v.rect.bottom())], Stroke::new(1.0, col));
            }
            let y0 = ((vis.min.y - zero.y) / step).floor() as i64;
            let y1 = ((vis.max.y - zero.y) / step).ceil() as i64;
            for i in y0..=y1 {
                let y = v.w2s(v2(0.0, zero.y + i as f64 * step)).y;
                p.line_segment([pos2(v.rect.left(), y), pos2(v.rect.right(), y)], Stroke::new(1.0, col));
            }
        };
        let white = self.white_page();
        draw(minor, if white { Color32::from_gray(228) } else { theme::GRID_MINOR });
        draw(major, if white { Color32::from_gray(198) } else { theme::GRID_MAJOR });
        if self.sketch_edit.is_some() {
            return;
        }
        // Axes.
        let o = v.w2s(V2::ZERO);
        p.line_segment([o, o + vec2(40.0, 0.0)], Stroke::new(2.0, theme::ERR));
        p.line_segment([o, o + vec2(0.0, -40.0)], Stroke::new(2.0, theme::OK));
        p.circle_filled(o, 3.0, theme::TEXT);
    }

    fn draw_underlay(&mut self, ui: &egui::Ui, p: &egui::Painter) {
        let Some(u) = self.doc.underlay.clone() else { return };
        if !u.visible {
            return;
        }
        // Load once per picture; a missing or broken file is tried once, not every frame.
        if self.underlay_tex.as_ref().is_none_or(|t| t.0 != u.path) && self.underlay_failed.as_deref() != Some(u.path.as_str()) {
            self.underlay_tex = None;
            match sheetforge_core::util::read_file(std::path::Path::new(&u.path)).map_err(|e| e.to_string()).and_then(|b| image::load_from_memory(&b).map_err(|e| e.to_string())) {
                Ok(img) => {
                    let img = img.to_rgba8();
                    let size = [img.width() as usize, img.height() as usize];
                    let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                    let tex = ui.ctx().load_texture("underlay", ci, egui::TextureOptions::LINEAR);
                    self.underlay_tex = Some((u.path.clone(), tex, size));
                    self.underlay_failed = None;
                }
                Err(e) => {
                    self.status(format!("Couldn't load the reference picture {}: {e}", u.path));
                    self.underlay_failed = Some(u.path.clone());
                }
            }
        }
        let Some((_, tex, size)) = &self.underlay_tex else { return };
        let h = u.width * size[1] as f64 / size[0].max(1) as f64;
        let r = Rect::from_two_pos(self.view.w2s(u.pos), self.view.w2s(u.pos + v2(u.width, h)));
        let alpha = (u.opacity.clamp(0.05, 1.0) * 255.0) as u8;
        p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_white_alpha(alpha));
        p.rect_stroke(r, 0.0, Stroke::new(1.0, theme::BLUE.gamma_multiply(0.5)), egui::StrokeKind::Middle);
    }

    fn draw_sheet(&self, p: &egui::Painter) {
        let v = &self.view;
        let m = self.machine();
        if self.white_page() {
            for k in 0..self.doc.sheet_count.max(1) {
                let o = self.doc.sheet_origin(k);
                p.rect_stroke(Rect::from_two_pos(v.w2s(o), v.w2s(o + v2(self.doc.sheet.w, self.doc.sheet.h))), 0.0, Stroke::new(1.6, Color32::from_gray(40)), egui::StrokeKind::Middle);
            }
            return;
        }
        if self.sketch_edit.is_some() {
            // Sketching: a clear page, with just the sheet's edge to keep to.
            let u = self.doc.units;
            let r = Rect::from_two_pos(v.w2s(V2::ZERO), v.w2s(v2(self.doc.sheet.w, self.doc.sheet.h)));
            let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            p.add(Shape::dashed_line(&pts, Stroke::new(1.0, theme::SHEET_EDGE.gamma_multiply(0.55)), 6.0, 5.0));
            p.text(r.left_bottom() + vec2(2.0, 4.0), egui::Align2::LEFT_TOP, format!("Sheet {} × {} {}", crate::sketch_tools::trim_zeros(&u.fmt(self.doc.sheet.w)), crate::sketch_tools::trim_zeros(&u.fmt(self.doc.sheet.h)), u.suffix()), egui::FontId::proportional(11.0), theme::TEXT_DIM.gamma_multiply(0.8));
            return;
        }
        let bed = Rect::from_two_pos(v.w2s(V2::ZERO), v.w2s(v2(m.bed_w, m.bed_h)));
        let pts = [bed.left_top(), bed.right_top(), bed.right_bottom(), bed.left_bottom(), bed.left_top()];
        p.add(Shape::dashed_line(&pts, Stroke::new(1.0, theme::BLUE.gamma_multiply(0.6)), 8.0, 6.0));
        p.text(bed.left_top() + vec2(4.0, 4.0), egui::Align2::LEFT_TOP, &m.name, egui::FontId::proportional(11.0), theme::BLUE.gamma_multiply(0.8));
        let u = self.doc.units;
        let n = self.doc.sheet_count.max(1);
        // Remnant outline, triangulated once per frame (cheap: a handful of points).
        let fill = self.doc.sheet.outline.as_ref().map(|c| {
            let pts = c.flatten(0.5);
            let flat: Vec<f64> = pts.iter().flat_map(|q| [q.x, q.y]).collect();
            let tris = earcutr::earcut(&flat, &[], 2).unwrap_or_default();
            (pts, tris)
        });
        for k in 0..n {
            let o = self.doc.sheet_origin(k);
            let sheet = Rect::from_two_pos(v.w2s(o), v.w2s(o + v2(self.doc.sheet.w, self.doc.sheet.h)));
            match &fill {
                None => {
                    p.rect_filled(sheet, 0.0, theme::SHEET);
                    p.rect_stroke(sheet, 0.0, Stroke::new(1.0, theme::SHEET_EDGE), egui::StrokeKind::Middle);
                }
                Some((pts, tris)) => {
                    // The used-up part of the sheet stays faint; the usable remnant is solid.
                    p.rect_filled(sheet, 0.0, theme::SHEET.gamma_multiply(0.35));
                    let mut mesh = egui::Mesh::default();
                    for q in pts {
                        mesh.colored_vertex(v.w2s(o + *q), theme::SHEET);
                    }
                    for t in tris.chunks(3) {
                        if t.len() == 3 {
                            mesh.add_triangle(t[0] as u32, t[1] as u32, t[2] as u32);
                        }
                    }
                    p.add(Shape::mesh(mesh));
                    let mut line: Vec<Pos2> = pts.iter().map(|q| v.w2s(o + *q)).collect();
                    if let Some(f) = line.first().copied() {
                        line.push(f);
                    }
                    p.add(Shape::line(line, Stroke::new(1.2, theme::SHEET_EDGE)));
                }
            }
            let label = if n > 1 { format!("Sheet {}  ·  ", k + 1) } else { String::new() };
            let remnant = if fill.is_some() { "  ·  remnant" } else { "" };
            p.text(
                sheet.left_bottom() + vec2(0.0, 4.0),
                egui::Align2::LEFT_TOP,
                format!("{label}{} × {} {}  ·  {}{remnant}", u.fmt(self.doc.sheet.w), u.fmt(self.doc.sheet.h), u.suffix(), self.doc.sheet.material),
                egui::FontId::proportional(11.0),
                theme::TEXT_DIM,
            );
        }
    }

    fn draw_metal(&mut self, p: &egui::Painter) {
        let stale = self.metal.as_ref().is_none_or(|m| m.source != self.doc.entities || m.layers != self.doc.layers);
        if stale {
            let meshes = build_metal(&self.doc);
            self.metal = Some(MetalCache { source: self.doc.entities.clone(), layers: self.doc.layers.clone(), meshes });
        }
        let Some(m) = &self.metal else { return };
        let v = &self.view;
        let vis = v.visible();
        for (verts, idx) in &m.meshes {
            let mut mesh = egui::Mesh::default();
            let mut bb = BBox::EMPTY;
            for q in verts {
                bb.add(*q);
            }
            if !bb.intersects(&vis) {
                continue;
            }
            let h = bb.h().max(1e-6);
            for q in verts {
                // Brushed-steel shading: lighter toward the top of each part.
                let t = ((q.y - bb.min.y) / h) as f32;
                let g = (120.0 + 60.0 * t) as u8;
                mesh.colored_vertex(v.w2s(*q), Color32::from_rgb(g.saturating_sub(8), g, g.saturating_add(10)));
            }
            mesh.indices = idx.clone();
            p.add(Shape::mesh(mesh));
        }
    }

    fn draw_entities(&self, p: &egui::Painter, moving: Option<&Xform>) {
        let v = &self.view;
        let vis = v.visible();
        let problems = self.show_problems;
        let mut shapes: Vec<Shape> = Vec::with_capacity(self.doc.entities.len());
        let mut sel_shapes: Vec<Shape> = vec![];
        let sel = sheetforge_core::doc::IdSet::new(&self.sel);
        for e in &self.doc.entities {
            let Some(layer) = self.doc.layer(e.layer) else { continue };
            if !layer.visible {
                continue;
            }
            // The open sketch draws itself; the rest steps back.
            if self.sketch_edit == Some(e.id) {
                continue;
            }
            let selected = sel.has(e.id);
            let bb = e.bbox();
            let xf = if selected { moving } else { None };
            if xf.is_none() && !bb.intersects(&vis) {
                continue;
            }
            let hovered = self.ix.hover == Some(e.id);
            let base = theme::layer_color(layer.color);
            for c in &e.contours {
                let pts = contour_screen(v, c, xf);
                if pts.len() < 2 {
                    continue;
                }
                let col = if self.white_page() {
                    // Black lines; a layer's own colour only where it isn't cut.
                    if hovered && !selected { Color32::from_rgb(0, 110, 200) } else { Color32::BLACK }
                } else if self.sketch_edit.is_some() {
                    base.gamma_multiply(if hovered && self.node.mode == Some(crate::sketch_ui::SkMode::Project) { 1.0 } else { 0.4 })
                } else if selected {
                    theme::SELECT
                } else if hovered {
                    theme::HOVER
                } else if problems && !c.closed {
                    theme::WARN
                } else {
                    base
                };
                let w = if self.white_page() { if hovered && !selected { 1.8 } else { 1.0 } } else if selected || hovered { 2.0 } else { 1.3 };
                if !layer.cut && !selected {
                    // Reference layer: dashed, never cut.
                    p_dashed(&mut shapes, &pts, Stroke::new(1.0, col.gamma_multiply(0.7)));
                    continue;
                }
                if selected && !self.white_page() {
                    sel_shapes.push(Shape::line(pts.clone(), Stroke::new(5.0, theme::SELECT.gamma_multiply(0.18))));
                }
                if !c.closed && problems {
                    shapes.push(Shape::line(pts.clone(), Stroke::new(w, col)));
                    for q in [pts[0], *pts.last().unwrap()] {
                        shapes.push(Shape::circle_stroke(q, 3.0, Stroke::new(1.0, theme::WARN)));
                    }
                } else {
                    shapes.push(Shape::line(pts, Stroke::new(w, col)));
                }
            }
        }
        p.extend(sel_shapes);
        p.extend(shapes);
        // Selection bounding box with size label (not while editing points/sketches).
        if !self.sel.is_empty() && !self.node_mode() && self.sketch_edit.is_none() {
            let mut bb = self.doc.bbox_of(&self.sel);
            if let Some(x) = moving {
                let mut nb = BBox::EMPTY;
                for c in [bb.min, bb.max, v2(bb.min.x, bb.max.y), v2(bb.max.x, bb.min.y)] {
                    nb.add(x.apply(c));
                }
                bb = nb;
            }
            if !bb.is_empty() && self.tool == Tool::Select {
                for (h, pos) in self.handle_positions(&bb) {
                    match h {
                        Handle::Rotate => {
                            let top = v.w2s(v2(bb.center().x, bb.max.y)) - vec2(0.0, 4.0);
                            p.line_segment([top, pos], Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.6)));
                            p.circle_filled(pos, 5.0, theme::PANEL);
                            p.circle_stroke(pos, 5.0, Stroke::new(1.5, theme::ACCENT));
                        }
                        Handle::Scale(_) => {
                            let r = Rect::from_center_size(pos, vec2(8.0, 8.0));
                            p.rect_filled(r, 1.0, theme::PANEL);
                            p.rect_stroke(r, 1.0, Stroke::new(1.5, theme::ACCENT), egui::StrokeKind::Middle);
                        }
                    }
                }
            }
            if !bb.is_empty() {
                let r = Rect::from_two_pos(v.w2s(bb.min), v.w2s(bb.max)).expand(4.0);
                let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                p.add(Shape::dashed_line(&pts, Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.7)), 4.0, 3.0));
                let u = self.doc.units;
                p.text(
                    r.center_bottom() + vec2(0.0, 8.0),
                    egui::Align2::CENTER_TOP,
                    format!("{} × {} {}", u.fmt(bb.w()), u.fmt(bb.h()), u.suffix()),
                    egui::FontId::proportional(11.0),
                    theme::ACCENT,
                );
            }
        }
    }

    /// Hole preview: a coloured ring and a size label on every hole that a size group handles.
    fn draw_hole_preview(&self, p: &egui::Painter) {
        use sheetforge_core::cam::HoleAction;
        let Some(tp) = &self.toolpath else { return };
        let v = &self.view;
        let u = self.doc.units;
        let f = |mm: f64| { let t = u.fmt(mm); if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t } };
        for h in &tp.holes {
            let col = match h.action {
                HoleAction::Undersize => theme::ORANGE,
                HoleAction::Mark => Color32::from_rgb(236, 112, 190),
                HoleAction::Skip => theme::ERR,
                HoleAction::BestEffort | HoleAction::OnLine => theme::WARN,
                HoleAction::Normal => theme::BLUE,
            };
            let c = v.w2s(h.at);
            let r = ((h.size * 0.5) * v.scale) as f32 + 5.0;
            p.circle_stroke(c, r.max(7.0), Stroke::new(2.0, col));
            if let Some(d) = h.cut_d {
                // The pilot that will actually be cut.
                p.circle_filled(c, ((d * 0.5) * v.scale).max(1.5) as f32, col.gamma_multiply(0.6));
            }
            let what = match (h.action, h.cut_d) {
                (HoleAction::Undersize, Some(d)) if d < h.size - 1e-6 => format!("Ø{} → {}", f(h.size), f(d)),
                (HoleAction::Mark, _) => format!("Ø{} mark", f(h.size)),
                (HoleAction::Skip, _) => format!("Ø{} skip", f(h.size)),
                (a, _) => format!("{}{} {}", if h.round { "Ø" } else { "▢" }, f(h.size), if a == HoleAction::Normal { "" } else { a.label() }),
            };
            if v.scale > 1.5 {
                let font = egui::FontId::proportional(11.0);
                let galley = p.layout_no_wrap(what, font, col);
                // Centred under the ring so a row of holes doesn't overlap.
                let pos = c + vec2(-galley.size().x * 0.5, r.max(7.0) + 3.0);
                p.rect_filled(Rect::from_min_size(pos - vec2(2.0, 1.0), galley.size() + vec2(4.0, 2.0)), 3.0, theme::PANEL.gamma_multiply(0.9));
                p.galley(pos, galley, col);
            }
        }
    }

    fn draw_toolpath(&self, p: &egui::Painter) {
        let Some(tp) = &self.toolpath else { return };
        let v = &self.view;
        let sim_t = if self.sim.active { Some(self.sim.t) } else { None };
        let (sim_pos, sim_cut, firing) = match (sim_t, &self.sim_plan) {
            (Some(t), Some(plan)) => {
                let (pp, c, f) = plan.at(t);
                (Some(pp), c, f)
            }
            _ => (None, usize::MAX, false),
        };
        let mut prev = V2::ZERO;
        for (ci, cut) in tp.cuts.iter().enumerate() {
            let done = sim_t.is_some() && ci < sim_cut;
            let future = sim_t.is_some() && ci > sim_cut;
            // Rapid.
            if self.show_rapids && !future {
                let a = v.w2s(prev);
                let b = v.w2s(cut.pierce);
                p.add(Shape::dashed_line(&[a, b], Stroke::new(1.0, theme::RAPID), 4.0, 4.0));
            }
            let segs = cut.segs();
            let col = match cut.kind {
                CutKind::Outer => theme::CUT_OUTER,
                CutKind::Hole => theme::CUT_HOLE,
                CutKind::Open => theme::CUT_OPEN,
            };
            let alpha = if future { 0.25 } else { 1.0 };
            let draw_range = |range: std::ops::Range<usize>, c: Color32, w: f32| {
                let mut pts = vec![];
                for s in &segs[range] {
                    seg_screen(v, s, &mut pts);
                }
                if pts.len() > 1 {
                    p.add(Shape::line(pts, Stroke::new(w, c.gamma_multiply(alpha))));
                }
            };
            draw_range(0..cut.profile_start, theme::LEAD, 1.3);
            draw_range(cut.profile_start..cut.profile_end, if done { col.gamma_multiply(0.55) } else { col }, 1.6);
            draw_range(cut.profile_end..segs.len(), theme::LEAD, 1.3);
            // Pierce marker.
            let ps = v.w2s(cut.pierce);
            if cut.mark {
                let st = Stroke::new(1.5, theme::PURPLE.gamma_multiply(alpha));
                p.line_segment([ps - vec2(5.0, 5.0), ps + vec2(5.0, 5.0)], st);
                p.line_segment([ps - vec2(5.0, -5.0), ps + vec2(5.0, -5.0)], st);
            }
            p.circle_stroke(ps, 3.5, Stroke::new(1.2, theme::PIERCE.gamma_multiply(alpha)));
            // Direction arrow on the longest profile segment.
            if !future
                && let Some(s) = segs[cut.profile_start..cut.profile_end].iter().max_by(|a, b| a.length().total_cmp(&b.length()))
                && s.length() * v.scale > 30.0
            {
                let m = v.w2s(s.at(0.5));
                let t = s.tangent(0.5);
                let d = vec2(t.x as f32, -t.y as f32);
                let n = d.rot90();
                let st = Stroke::new(1.5, col.gamma_multiply(alpha));
                p.line_segment([m, m - d * 7.0 + n * 4.0], st);
                p.line_segment([m, m - d * 7.0 - n * 4.0], st);
            }
            if self.show_order && !future {
                p.text(ps + vec2(5.0, -5.0), egui::Align2::LEFT_BOTTOM, format!("{}", ci + 1), egui::FontId::proportional(10.0), theme::TEXT_DIM);
            }
            prev = cut.end();
        }
        // Adjusted details: pink rings so they're easy to find.
        for a in &tp.adjusted {
            let r = if a.bbox.is_empty() { Rect::from_center_size(v.w2s(a.at), vec2(10.0, 10.0)) } else { Rect::from_two_pos(v.w2s(a.bbox.min), v.w2s(a.bbox.max)) };
            let r = r.expand(6.0);
            let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            p.add(Shape::dashed_line(&pts, Stroke::new(1.5, Color32::from_rgb(236, 112, 190)), 4.0, 3.0));
        }
        // Simulation: burnt path on the current cut up to the torch, and the torch itself.
        if let (Some(t), Some(plan), Some(pos)) = (sim_t, &self.sim_plan, sim_pos) {
            let mut pts = vec![];
            for st in plan.steps.iter().filter(|s| s.cut == sim_cut && s.cutting && s.t0 <= t) {
                if let Some(seg) = &st.seg {
                    let f = ((t - st.t0) / st.dur.max(1e-9)).clamp(0.0, 1.0);
                    let partial = match *seg {
                        Seg::Line { a, b } => Seg::Line { a, b: a.lerp(b, f) },
                        Seg::Arc { a, c, r, start, sweep, .. } => {
                            Seg::Arc { a, b: c + V2::from_angle(start + sweep * f) * r, c, r, start, sweep: sweep * f }
                        }
                    };
                    seg_screen(v, &partial, &mut pts);
                }
            }
            if pts.len() > 1 {
                p.add(Shape::line(pts, Stroke::new(2.5, Color32::from_rgb(255, 196, 120))));
            }
            let s = v.w2s(pos);
            if firing {
                let tt = p.ctx().input(|i| i.time) as f32;
                let flick = 1.0 + 0.15 * (tt * 40.0).sin();
                p.circle_filled(s, 14.0 * flick, Color32::from_rgba_unmultiplied(255, 140, 40, 40));
                p.circle_filled(s, 8.0 * flick, Color32::from_rgba_unmultiplied(255, 180, 90, 90));
                p.circle_filled(s, 4.0, Color32::from_rgb(255, 245, 220));
            } else {
                p.circle_stroke(s, 7.0, Stroke::new(1.5, theme::ACCENT));
                p.circle_filled(s, 2.0, theme::ACCENT);
            }
        }
    }

    fn draw_preview(&self, p: &egui::Painter, cur: V2) {
        let v = &self.view;
        if self.tool == Tool::Trim {
            if let Some(id) = self.sketch_edit {
                // In a sketch: the piece of sketch curve that would go.
                let raw = p.ctx().input(|i| i.pointer.hover_pos()).map(|h| v.s2w(h)).unwrap_or(cur);
                if let Some(pts) = self.sketch_of(id).and_then(|s| s.trim_preview(raw, 8.0 / v.scale)) {
                    let pts: Vec<Pos2> = pts.iter().map(|q| v.w2s(*q)).collect();
                    p.add(Shape::line(pts, Stroke::new(4.0, Color32::from_rgb(236, 112, 190))));
                }
            } else if let Some(c) = self.trim_preview_at(v.w2s(cur)) {
                let pts = contour_screen(v, &c, None);
                p.add(Shape::line(pts, Stroke::new(4.0, Color32::from_rgb(236, 112, 190))));
            }
        }
        let st = if self.sketch_edit.is_some() { Stroke::new(1.8, if self.node.line_type > 0 { theme::SK_CONSTRUCTION } else { theme::SK_FREE }) } else { Stroke::new(1.5, theme::ACCENT) };
        if let Some((a, b)) = self.ix.measure {
            let (sa, sb) = (v.w2s(a), v.w2s(b));
            p.line_segment([sa, sb], Stroke::new(1.5, theme::WARN));
            let u = self.doc.units;
            let d = b - a;
            p.text(
                sa.lerp(sb, 0.5) + vec2(8.0, -8.0),
                egui::Align2::LEFT_BOTTOM,
                format!("{} {}  (Δx {}, Δy {}, {:.1}°)", u.fmt(d.len()), u.suffix(), u.fmt(d.x), u.fmt(d.y), d.angle().to_degrees()),
                egui::FontId::proportional(12.0),
                theme::WARN,
            );
        }
        if self.ix.pts.is_empty() {
            return;
        }
        if let Some(prim) = self.preview_prim(cur) {
            for c in prim.build(self.fonts.as_deref()) {
                let pts = contour_screen(v, &c, None);
                p.add(Shape::line(pts, st));
            }
            let u = self.doc.units;
            let label = match &prim {
                Prim::Line { a, b } => format!("{} {}  {:.1}°", u.fmt(a.dist(*b)), u.suffix(), (*b - *a).angle().to_degrees()),
                Prim::Rect { a, b, .. } => format!("{} × {}", u.fmt((b.x - a.x).abs()), u.fmt((b.y - a.y).abs())),
                Prim::Circle { r, .. } => format!("Ø {}", u.fmt(r * 2.0)),
                Prim::Polygon { r, .. } | Prim::Star { r_out: r, .. } => format!("R {}", u.fmt(*r)),
                Prim::Slot { a, b, .. } => format!("L {}", u.fmt(a.dist(*b))),
                Prim::Ellipse { rx, ry, .. } => format!("{} × {}", u.fmt(rx * 2.0), u.fmt(ry * 2.0)),
                Prim::Arc { r, sweep, .. } => format!("{}R {}  {:.1}°", if self.ix.tangent_arc { "Tangent arc · " } else { "" }, u.fmt(*r), sweep.to_degrees().abs()),
                Prim::Text(_) | Prim::Sketch(_) => String::new(),
            };
            if self.inline_fields().is_empty() {
                p.text(v.w2s(cur) + vec2(14.0, -14.0), egui::Align2::LEFT_BOTTOM, label, egui::FontId::proportional(12.0), theme::ACCENT);
            }
        }
        if let Some(c) = self.preview_raw(cur) {
            p.add(Shape::line(contour_screen(v, &c, None), st));
        }
        self.draw_inline(p, cur);
        let steps = self.clicks_first() == 2;
        if steps || matches!(self.tool, Tool::Polyline | Tool::Spline) {
            let mut pts: Vec<Pos2> = self.ix.pts.iter().map(|p| v.w2s(*p)).collect();
            if self.tool == Tool::Polyline {
                pts.push(v.w2s(cur));
                p.add(Shape::line(pts.clone(), st));
            } else if steps && self.ix.pts.len() == 1 && self.tool != Tool::Rect {
                p.add(Shape::dashed_line(&[pts[0], v.w2s(cur)], Stroke::new(1.0, theme::ACCENT), 4.0, 3.0));
            }
            for q in pts {
                p.circle_filled(q, 2.5, theme::ACCENT);
            }
        }
    }

    /// Clicks a tool takes before the one that finishes the shape.
    fn clicks_first(&self) -> usize {
        let o = &self.tool_opts;
        match self.tool {
            Tool::Rect if o.rect_by == RectBy::Side => 2,
            Tool::Ellipse if self.sketch_edit.is_some() => 2,
            Tool::Slot if matches!(o.slot_by, SlotBy::Arc3 | SlotBy::ArcCentre) => 2,
            Tool::Circle if o.circle_by == CircleBy::ThreePoints => 2,
            Tool::Arc if o.arc_by != ArcBy::Tangent => 2,
            _ => 1,
        }
    }

    /// The second point of a line, side or slot: at the cursor unless a length or angle was typed.
    fn typed_end(&self, a: V2, cur: V2) -> V2 {
        let iv = self.inline_values();
        let d = cur - a;
        let dir = match iv[1] {
            Some(deg) => V2::from_angle(deg.to_radians()),
            None if d.len() > 1e-9 => d.norm(),
            None => v2(1.0, 0.0),
        };
        let exact = self.tool_opts.exact_a;
        match iv[0].or((self.tool == Tool::Line && exact > 0.0).then_some(exact)) {
            Some(l) => a + dir * l,
            None if iv[1].is_some() => a + dir * d.dot(dir).max(0.0),
            None => cur,
        }
    }

    /// Shapes that aren't one of the plain primitives: a rectangle at an angle, a spline.
    pub fn preview_raw(&self, cur: V2) -> Option<Contour> {
        let pts = &self.ix.pts;
        match self.tool {
            Tool::Rect if self.tool_opts.rect_by == RectBy::Side && pts.len() == 2 => {
                let (a, b) = (pts[0], pts[1]);
                let m = match self.inline_values()[0] {
                    Some(h) => {
                        let n = (b - a).norm().perp();
                        a + n * if n.dot(cur - a) < 0.0 { -h } else { h }
                    }
                    None => cur,
                };
                sheetforge_core::sketch_ops::rect_from_side(a, b, m)
            }
            Tool::Ellipse if self.sketch_edit.is_some() && !pts.is_empty() => {
                let mut s = sheetforge_core::sketch::Sketch::default();
                let c = s.add_point(pts[0]);
                let end = *pts.get(1).unwrap_or(&self.typed_end(pts[0], cur));
                if end.near(pts[0], 1e-6) {
                    return None;
                }
                let m = s.add_point(end);
                if pts.len() < 2 {
                    return Some(Contour::line(pts[0], end));
                }
                let r = self.inline_values()[0].unwrap_or((end - pts[0]).norm().cross(cur - pts[0]).abs()).max(0.01);
                s.curves.push(Curve::Ellipse { c, m, r });
                Some(s.free_path(0))
            }
            Tool::XLine if self.tool_opts.x_by == XBy::Two && pts.len() == 1 && !pts[0].near(cur, 1e-6) => {
                let d = (cur - pts[0]).norm() * ((self.doc.sheet.w + self.doc.sheet.h) * 1.5);
                Some(Contour::line(pts[0] - d, pts[0] + d))
            }
            Tool::Slot if matches!(self.tool_opts.slot_by, SlotBy::Arc3 | SlotBy::ArcCentre) && pts.len() == 2 => {
                let (c, r, start, sweep) = if self.tool_opts.slot_by == SlotBy::Arc3 {
                    sheetforge_core::sketch_ops::arc_through(pts[0], pts[1], cur).filter(|x| x.1 < 1e6)?
                } else {
                    let (c, a) = (pts[0], pts[1]);
                    let start = (a - c).angle();
                    (c, a.dist(c), start, ((cur - c).angle() - start).rem_euclid(2.0 * PI))
                };
                arc_slot(c, r, start, sweep, self.tool_opts.slot_width)
            }
            Tool::Spline if !pts.is_empty() && self.sketch_edit.is_some() => {
                let mut p = pts.clone();
                let closing = p.len() >= 3 && p[0].dist(cur) * self.view.scale < 8.0;
                if !closing && p.last().is_some_and(|l| l.dist(cur) > 1e-6) {
                    p.push(cur);
                }
                if p.len() < 2 {
                    return None;
                }
                let mut s = sheetforge_core::sketch::Sketch::default();
                let ids = p.iter().map(|q| s.add_point(*q)).collect();
                s.curves.push(Curve::Spline { pts: ids, closed: closing });
                Some(s.free_path(0))
            }
            Tool::Spline if !pts.is_empty() => {
                let mut p = pts.clone();
                let closing = p.len() >= 3 && p[0].dist(cur) * self.view.scale < 8.0;
                if !closing && p.last().is_some_and(|l| l.dist(cur) > 1e-6) {
                    p.push(cur);
                }
                (p.len() >= 2).then(|| sheetforge_core::sketch_ops::smooth_through(&p, closing))
            }
            _ => None,
        }
    }

    /// The primitive the current tool would create with the given cursor position.
    pub fn preview_prim(&self, cur: V2) -> Option<Prim> {
        use sheetforge_core::sketch_ops::arc_through;
        let pts = &self.ix.pts;
        let a = *pts.first()?;
        let o = &self.tool_opts;
        let cur = self.constrain(a, cur);
        let clicks_two = self.clicks_first() == 2;
        Some(match self.tool {
            Tool::Ellipse if clicks_two => return None,
            Tool::Line if self.ix.tangent_arc => {
                let t = self.chain_dir()?;
                tangent_arc(a, t, cur).unwrap_or(Prim::Line { a, b: cur })
            }
            Tool::Line if o.line_by == LineBy::Mid => {
                // From the middle: half the typed length each way.
                let b = self.typed_end(a, cur);
                let b = if self.inline_values()[0].is_some() { a.lerp(b, 0.5) } else { b };
                Prim::Line { a: a * 2.0 - b, b }
            }
            Tool::Line => Prim::Line { a, b: self.typed_end(a, cur) },
            Tool::Rect if o.rect_by == RectBy::Side => {
                if pts.len() > 1 {
                    return None;
                }
                Prim::Line { a, b: self.typed_end(a, cur) }
            }
            Tool::Rect => {
                let iv = self.inline_values();
                let half = if o.rect_by == RectBy::Centre { v2(0.5, 0.5) } else if o.rect_by == RectBy::EdgeCentre { v2(0.5, 1.0) } else { v2(1.0, 1.0) };
                let mut b = cur;
                let (w, h) = (iv[0].unwrap_or(o.exact_a), iv[1].unwrap_or(o.exact_b));
                if w > 0.0 {
                    b.x = a.x + w * half.x * if cur.x < a.x { -1.0 } else { 1.0 };
                }
                if h > 0.0 {
                    b.y = a.y + h * half.y * if cur.y < a.y { -1.0 } else { 1.0 };
                }
                // Corner rounding is a Draw setting; in a sketch it's the Fillet tool's job.
                let radius = if o.rect_by == RectBy::Rounded { o.round_r } else if self.sketch_edit.is_some() { 0.0 } else { o.corner_radius };
                if o.rect_by == RectBy::Centre {
                    let d = v2((b.x - a.x).abs(), (b.y - a.y).abs());
                    Prim::Rect { a: a - d, b: a + d, radius }
                } else if o.rect_by == RectBy::EdgeCentre {
                    let w = (b.x - a.x).abs();
                    Prim::Rect { a: v2(a.x - w, a.y.min(b.y)), b: v2(a.x + w, a.y.max(b.y)), radius }
                } else {
                    Prim::Rect { a: a.min(b), b: a.max(b), radius }
                }
            }
            Tool::Circle => {
                let dia = self.inline_values()[0].or((o.exact_a > 0.0).then_some(o.exact_a));
                let (c, r) = match o.circle_by {
                    CircleBy::Centre | CircleBy::Tan2 | CircleBy::Tan3 => (a, dia.map_or(a.dist(cur), |d| d / 2.0)),
                    CircleBy::TwoPoints => {
                        let d = cur - a;
                        let d = if d.len() > 1e-9 { d.norm() * dia.unwrap_or(d.len()) } else { d };
                        (a + d * 0.5, d.len() / 2.0)
                    }
                    CircleBy::ThreePoints => {
                        let (c, r, _, _) = arc_through(a, *pts.get(1)?, cur)?;
                        (c, r)
                    }
                };
                if !(1e-6..1e7).contains(&r) {
                    return None;
                }
                Prim::Circle { c, r }
            }
            Tool::Polygon => {
                let r = self.inline_values()[0].unwrap_or(if o.exact_a > 0.0 { o.exact_a } else { a.dist(cur) });
                if r < 1e-6 {
                    return None;
                }
                let step = PI / o.sides as f64;
                match o.poly_by {
                    PolyBy::Inside => Prim::Polygon { c: a, r, sides: o.sides, rot: (cur - a).angle() },
                    PolyBy::Outside => Prim::Polygon { c: a, r: r / step.cos(), sides: o.sides, rot: (cur - a).angle() + step },
                    PolyBy::Edge => {
                        let b = self.typed_end(a, cur);
                        let d = b - a;
                        if d.len() < 1e-6 {
                            return None;
                        }
                        let c = (a + b) * 0.5 + d.norm().perp() * (d.len() / 2.0 / step.tan());
                        Prim::Polygon { c, r: d.len() / 2.0 / step.sin(), sides: o.sides, rot: (a - c).angle() }
                    }
                }
            }
            Tool::Star => {
                let r = if o.exact_a > 0.0 { o.exact_a } else { a.dist(cur) };
                Prim::Star { c: a, r_out: r, r_in: r * o.star_ratio, points: o.star_points, rot: (cur - a).angle() }
            }
            Tool::Slot => {
                let b = self.typed_end(a, cur);
                if a.dist(b) < 1e-6 || clicks_two {
                    return None;
                }
                let r = o.slot_width / 2.0;
                match o.slot_by {
                    SlotBy::Overall => {
                        let d = (b - a).norm() * r;
                        if a.dist(b) <= r * 2.0 + 1e-6 {
                            return None;
                        }
                        Prim::Slot { a: a + d, b: b - d, r }
                    }
                    SlotBy::Centre => Prim::Slot { a: a * 2.0 - b, b, r },
                    _ => Prim::Slot { a, b, r },
                }
            }
            Tool::Ellipse => {
                let d = cur - a;
                Prim::Ellipse { c: a, rx: d.x.abs().max(1e-3), ry: d.y.abs().max(1e-3), rot: 0.0 }
            }
            Tool::Arc => match o.arc_by {
                ArcBy::Tangent => tangent_arc(a, self.chain_dir()?, cur)?,
                ArcBy::ThreePoints => {
                    let b = *pts.get(1)?;
                    let half = a.dist(b) / 2.0;
                    let m = (a + b) * 0.5;
                    let n = (b - a).norm().perp();
                    let side = if n.dot(cur - m) < 0.0 { -1.0 } else { 1.0 };
                    let through = match self.inline_values()[0].filter(|r| *r >= half) {
                        // A typed radius: the pointer still picks the side, and the long way round
                        // when it's far out.
                        Some(r) => {
                            let s = (r * r - half * half).max(0.0).sqrt();
                            m + n * (side * if n.dot(cur - m).abs() > half { r + s } else { r - s })
                        }
                        None => cur,
                    };
                    let (c, r, start, sweep) = arc_through(a, b, through).filter(|x| x.1 < 1e6)?;
                    Prim::Arc { c, r, start, sweep }
                }
                ArcBy::Centre => {
                    let b = *pts.get(1)?;
                    let start = (b - a).angle();
                    let mut sweep = (cur - a).angle() - start;
                    while sweep <= 0.0 {
                        sweep += 2.0 * PI;
                    }
                    Prim::Arc { c: a, r: a.dist(b), start, sweep }
                }
            },
            _ => return None,
        })
    }

    /// What to do next with the current drawing tool.
    /// What to do next with the current tool, in mouse or touch words.
    pub fn tool_hint(&self) -> String {
        if !self.ix.touch {
            return self.mouse_hint();
        }
        match self.tool {
            Tool::Select if self.ix.touch_box => "Drag a box to select · tap a shape to pick it · pinch to zoom".into(),
            Tool::Select => "Tap to pick · drag a picked shape to move it · drag empty space to pan · pinch to zoom · hold for more".into(),
            Tool::Pan => "Drag to pan · pinch to zoom".into(),
            Tool::Points if self.ix.touch_box => "Drag a box to pick nodes · tap a shape to see its nodes · press and hold for more".into(),
            _ => touch_words(&self.mouse_hint()),
        }
    }

    /// Help text written for a mouse, in touch words when a finger is used.
    pub fn say(&self, tip: &str) -> String {
        if self.ix.touch { touch_words(tip) } else { tip.to_string() }
    }

    fn mouse_hint(&self) -> String {
        let o = &self.tool_opts;
        let n = self.ix.pts.len();
        let pick = |steps: [&str; 3]| steps[n.min(2)].to_string();
        match self.tool {
            Tool::Line if self.sketch_edit.is_some() && o.line_by == LineBy::Mid => pick(["Click the middle of the line", "Click one end, or type the length", ""]),
            Tool::Ellipse if self.sketch_edit.is_some() => pick(["Click the centre", "Click the end of the long axis", "Click how wide it is the other way"]),
            Tool::XLine => match o.x_by {
                XBy::Two => pick(["Click a point it goes through", "Click a second point", ""]),
                XBy::Level => "Click where the level line goes".into(),
                XBy::Plumb => "Click where the upright line goes".into(),
            },
            Tool::Line if self.sketch_edit.is_some() => match n {
                0 => "Click where the line starts".into(),
                _ if self.ix.tangent_arc => "Tangent arc: click where it ends · A for a straight line".into(),
                _ => "Click the next point · type a length · A for a tangent arc · right-click or Esc ends".into(),
            },
            Tool::Arc => match o.arc_by {
                ArcBy::ThreePoints => pick(["Click where the arc starts", "Click where it ends", "Click a point it passes through, or type the radius"]),
                ArcBy::Centre => pick(["Click the arc's centre", "Click where it starts", "Click where it ends (counter-clockwise)"]),
                ArcBy::Tangent => pick(["Click the end of a line or arc to carry on from", "Click where the arc ends", ""]),
            },
            Tool::Circle => match o.circle_by {
                CircleBy::Centre => pick(["Click the centre", "Click for the size, or type the diameter and press Enter", ""]),
                CircleBy::TwoPoints => pick(["Click one side of the circle", "Click straight across, or type the diameter", ""]),
                CircleBy::ThreePoints => pick(["Click a first point on the circle", "Click a second point", "Click a third point"]),
                CircleBy::Tan2 | CircleBy::Tan3 => "Click the lines it touches".into(),
            },
            Tool::Rect => match o.rect_by {
                RectBy::EdgeCentre => pick(["Click the middle of one side", "Click a corner across from it, or type width, Tab, height, Enter", ""]),
                RectBy::Corners | RectBy::Rounded => pick(["Click a corner", "Click the opposite corner, or type width, Tab, height, Enter", ""]),
                RectBy::Centre => pick(["Click the middle", "Click a corner, or type width, Tab, height, Enter", ""]),
                RectBy::Side => pick(["Click one end of a side", "Click its other end, or type the length", "Click how deep it goes, or type it"]),
            },
            Tool::Slot => match o.slot_by {
                SlotBy::Centres => pick(["Click the centre of one end", "Click the centre of the other end, or type the length", ""]),
                SlotBy::Overall => pick(["Click one far end", "Click the other far end, or type the whole length", ""]),
                SlotBy::Centre => pick(["Click the middle of the slot", "Click the centre of one end", ""]),
                SlotBy::Arc3 => pick(["Click where the slot starts", "Click where it ends", "Click a point it passes through"]),
                SlotBy::ArcCentre => pick(["Click the arc's centre", "Click where the slot starts", "Click where it ends (counter-clockwise)"]),
            },
            Tool::Polygon => match o.poly_by {
                PolyBy::Inside => pick(["Click the middle", "Click a corner, or type the radius", ""]),
                PolyBy::Outside => pick(["Click the middle", "Click the middle of a side, or type the distance", ""]),
                PolyBy::Edge => pick(["Click one end of a side", "Click its other end, or type the length", ""]),
            },
            t => t.hint().into(),
        }
    }

    fn constrain(&self, a: V2, b: V2) -> V2 {
        let shift = self.ctx_shift;
        if !shift {
            return b;
        }
        let d = b - a;
        if matches!(self.tool, Tool::Rect | Tool::Ellipse) {
            let m = d.x.abs().max(d.y.abs());
            return a + v2(m * d.x.signum(), m * d.y.signum());
        }
        let step = 15f64.to_radians();
        let ang = (d.angle() / step).round() * step;
        a + V2::from_angle(ang) * d.len()
    }

    /// Remember real snap points, and line the cursor up level/plumb with the last two of them
    /// when it isn't on a snap point itself.
    fn align(&mut self, screen: Pos2) {
        match self.ix.snap {
            Some((q, SnapKind::End | SnapKind::Mid | SnapKind::Center)) => {
                if !self.ix.align_refs.iter().any(|r| r.near(q, 1e-9)) {
                    self.ix.align_refs.push(q);
                    if self.ix.align_refs.len() > 2 {
                        self.ix.align_refs.remove(0);
                    }
                }
            }
            snap => {
                if !self.snap_points || self.ix.align_refs.is_empty() {
                    return;
                }
                let v = &self.view;
                let raw = v.s2w(screen);
                let base = snap.map(|s| s.0).unwrap_or(raw);
                let px = 7.0 / v.scale;
                let mut q = base;
                let mut hit = false;
                // Nearest reference in x and in y (they can come from different points).
                if let Some(r) = self.ix.align_refs.iter().filter(|r| (r.x - raw.x).abs() < px).min_by(|a, b| (a.x - raw.x).abs().total_cmp(&(b.x - raw.x).abs())) {
                    q.x = r.x;
                    hit = true;
                }
                if let Some(r) = self.ix.align_refs.iter().filter(|r| (r.y - raw.y).abs() < px).min_by(|a, b| (a.y - raw.y).abs().total_cmp(&(b.y - raw.y).abs())) {
                    q.y = r.y;
                    hit = true;
                }
                if hit {
                    self.ix.snap = Some((q, SnapKind::Align));
                }
            }
        }
    }

    fn find_snap(&self, screen: Pos2) -> Option<(V2, SnapKind)> {
        let v = &self.view;
        let w = v.s2w(screen);
        let radius_px = if self.ix.touch { 20.0f32 } else { 10.0 };
        let tol = radius_px as f64 / v.scale;
        if self.snap_points {
            let mut best: Option<(V2, SnapKind, f64)> = None;
            let consider = |p: V2, k: SnapKind, best: &mut Option<(V2, SnapKind, f64)>| {
                let d = p.dist(w);
                if d <= tol && best.is_none_or(|b| d < b.2) {
                    *best = Some((p, k, d));
                }
            };
            let dragging = self.nodes.dragging();
            for e in &self.doc.entities {
                if self.ix.drag_move.is_some() && self.sel.contains(&e.id) {
                    continue;
                }
                if self.sketch_edit == Some(e.id) || !e.bbox().expand(tol).contains(w) {
                    continue;
                }
                for (ci, c) in e.contours.iter().enumerate() {
                    let n = c.verts.len();
                    // Nodes being dragged don't snap to themselves or the lines they carry.
                    let moving = |i: usize| dragging && self.nodes.moving(e.id, ci, i % n);
                    if !c.closed && !moving(n.saturating_sub(1)) && let Some(l) = c.verts.last() {
                        consider(l.p, SnapKind::End, &mut best);
                    }
                    for (si, s) in c.segs().enumerate() {
                        if moving(si) || moving(si + 1) {
                            if !moving(si) {
                                consider(s.start(), SnapKind::End, &mut best);
                            }
                            continue;
                        }
                        consider(s.start(), SnapKind::End, &mut best);
                        consider(s.at(0.5), SnapKind::Mid, &mut best);
                        if let Seg::Arc { c, .. } = s {
                            consider(c, SnapKind::Center, &mut best);
                        }
                    }
                }
                if let Some(Prim::Circle { c, .. } | Prim::Polygon { c, .. } | Prim::Star { c, .. } | Prim::Ellipse { c, .. }) = &e.prim {
                    consider(*c, SnapKind::Center, &mut best);
                }
            }
            for p in &self.ix.pts {
                consider(*p, SnapKind::End, &mut best);
            }
            if self.node_mode() {
                for g in &self.tm.guides {
                    consider(*g, SnapKind::End, &mut best);
                    // On one of its two lines.
                    for (on, off) in [(v2(g.x, w.y), (g.x - w.x).abs()), (v2(w.x, g.y), (g.y - w.y).abs())] {
                        if off <= tol * 0.6 {
                            consider(on, SnapKind::On, &mut best);
                        }
                    }
                }
            }
            // The open sketch: its points, middles, and anywhere along its lines.
            let mut along: Option<(V2, f64)> = None;
            if let Some(s) = self.open_sketch() {
                let held = match self.node.drag {
                    Some(crate::sketch_ui::NodeRef::Pt(p)) => Some(p),
                    _ => None,
                };
                for (i, p) in s.points.iter().enumerate() {
                    if held != Some(i) {
                        consider(p.p, SnapKind::End, &mut best);
                    }
                }
                for (ci, c) in s.curves.iter().enumerate() {
                    if held.is_some_and(|h| c.points().contains(&h)) {
                        continue;
                    }
                    for (n, g) in s.curve_segs(ci).iter().enumerate() {
                        if !matches!(c, Curve::Circle { .. }) {
                            consider(g.at(0.5), SnapKind::Mid, &mut best);
                        } else if n == 0 {
                            // Round a circle: right, top, left, bottom.
                            for k in 0..4 {
                                if let Seg::Arc { c, r, .. } = *g {
                                    consider(c + V2::from_angle(k as f64 * PI / 2.0) * r, SnapKind::On, &mut best);
                                }
                            }
                        }
                        let (t, d) = g.closest(w);
                        if d <= tol * 0.7 && along.is_none_or(|a| d < a.1) {
                            along = Some((g.at(t), d));
                        }
                    }
                }
            }
            // Sheet corners, edge midpoints and centre.
            let (sw, sh) = (self.doc.sheet.w, self.doc.sheet.h);
            for (x, y, k) in (0..self.doc.sheet_count.max(1)).flat_map(|n| {
                let o = self.doc.sheet_origin(n).x;
                [
                    (o, 0.0, SnapKind::End),
                    (o + sw, 0.0, SnapKind::End),
                    (o + sw, sh, SnapKind::End),
                    (o, sh, SnapKind::End),
                    (o + sw / 2.0, 0.0, SnapKind::Mid),
                    (o + sw, sh / 2.0, SnapKind::Mid),
                    (o + sw / 2.0, sh, SnapKind::Mid),
                    (o, sh / 2.0, SnapKind::Mid),
                    (o + sw / 2.0, sh / 2.0, SnapKind::Center),
                ]
            }) {
                consider(v2(x, y), k, &mut best);
            }
            if let Some((p, k, _)) = best {
                return Some((p, k));
            }
            if let Some((p, _)) = along {
                return Some((p, SnapKind::On));
            }
        }
        if self.snap_grid {
            let g = self.grid_size;
            if g > 0.0 {
                let o = self.sketch_zero();
                return Some((o + v2(((w.x - o.x) / g).round() * g, ((w.y - o.y) / g).round() * g), SnapKind::Grid));
            }
        }
        None
    }

    pub fn pick(&self, screen: Pos2, px: f32) -> Option<Id> {
        let w = self.view.s2w(screen);
        let tol = px as f64 / self.view.scale;
        let mut best: Option<(Id, f64)> = None;
        for e in &self.doc.entities {
            let Some(l) = self.doc.layer(e.layer) else { continue };
            if !l.visible || l.locked {
                continue;
            }
            if !e.bbox().expand(tol).contains(w) {
                continue;
            }
            let d = e.distance(w);
            if d <= tol && best.is_none_or(|b| d < b.1) {
                best = Some((e.id, d));
            }
        }
        // Click inside a closed shape (e.g. a big plate) selects it when nothing is close.
        if best.is_none() {
            let mut inside: Option<(Id, f64)> = None;
            for e in &self.doc.entities {
                let Some(l) = self.doc.layer(e.layer) else { continue };
                if !l.visible || l.locked || !e.bbox().contains(w) {
                    continue;
                }
                for c in &e.contours {
                    if c.closed && c.contains(w) {
                        let a = c.area().abs();
                        if inside.is_none_or(|b| a < b.1) {
                            inside = Some((e.id, a));
                        }
                    }
                }
            }
            return inside.map(|x| x.0);
        }
        best.map(|b| b.0)
    }

    /// How close (screen px) a click or tap must be to a shape or handle: bigger for fingers.
    pub fn tol(&self) -> f32 {
        if self.ix.touch { 18.0 } else { 7.0 }
    }

    /// What a click on shape `id` selects: the whole group, or just the shape when Alt is held
    /// or we're working inside its group. Clicking outside the focused group leaves it.
    fn pick_ids(&mut self, id: Id, alt: bool) -> Vec<Id> {
        let g = self.doc.entity(id).and_then(|e| e.group);
        if g.is_some() && g == self.ix.group_focus {
            return vec![id];
        }
        self.ix.group_focus = None;
        if alt && g.is_some() {
            self.ix.group_focus = g;
            return vec![id];
        }
        self.doc.expand_groups(&[id])
    }

    fn select_input(&mut self, resp: &egui::Response, pointer: Option<Pos2>) {
        let mods = resp.ctx.input(|i| i.modifiers);
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = resp.ctx.input(|i| i.pointer.press_origin())
            && let Some((h, bb)) = self.handle_at(origin)
        {
            self.ix.handle = Some((h, bb, Xform::IDENTITY));
            self.ix.box_start = None;
        } else if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = resp.ctx.input(|i| i.pointer.press_origin())
        {
            let hit = self.pick(origin, self.tol());
            match hit {
                Some(id) if self.sel.contains(&id) || !mods.shift => {
                    if !self.sel.contains(&id) {
                        self.sel = self.pick_ids(id, mods.alt);
                    }
                    let w = self.view.s2w(origin);
                    self.ix.drag_move = Some((w, w));
                }
                _ => {
                    self.ix.box_start = Some(origin);
                }
            }
        }
        if let Some((a, _)) = self.ix.drag_move
            && resp.dragged_by(egui::PointerButton::Primary)
        {
            let target = self.ix.snap.filter(|s| s.1 != SnapKind::Grid).map(|s| s.0).unwrap_or_else(|| {
                let c = self.ix.cursor;
                if self.snap_grid && self.grid_size > 0.0 {
                    let d = c - a;
                    let g = self.grid_size;
                    a + v2((d.x / g).round() * g, (d.y / g).round() * g)
                } else {
                    c
                }
            });
            let target = if mods.shift { self.constrain_axis(a, target) } else { target };
            self.ix.drag_move = Some((a, target));
        }
        if let Some((h, bb, _)) = self.ix.handle
            && resp.dragged_by(egui::PointerButton::Primary)
            && let Some(origin) = resp.ctx.input(|i| i.pointer.press_origin())
        {
            let start = self.view.s2w(origin);
            let xf = self.handle_xform(h, &bb, start, self.ix.cursor);
            self.ix.handle = Some((h, bb, xf));
        }
        if resp.drag_stopped()
            && let Some((h, _, xf)) = self.ix.handle.take()
        {
            let ids = self.sel.clone();
            self.checkpoint();
            self.doc.transform_entities(&ids, &xf, self.fonts.as_deref());
            self.status(if h == Handle::Rotate { "Rotated".into() } else { "Scaled".into() });
        }
        if resp.drag_stopped() {
            if let Some((a, b)) = self.ix.drag_move.take()
                && !a.near(b, 1e-9)
            {
                let ids = self.sel.clone();
                self.checkpoint();
                self.doc.transform_entities(&ids, &Xform::translate(b - a), self.fonts.as_deref());
                self.status(format!("Moved {} object(s)", ids.len()));
            }
            if let (Some(start), Some(end)) = (self.ix.box_start.take(), pointer) {
                let r = Rect::from_two_pos(start, end);
                let crossing = end.x < start.x;
                let bb = BBox::from_pts(self.view.s2w(r.left_bottom()), self.view.s2w(r.right_top()));
                let hits: Vec<Id> = self
                    .doc
                    .entities
                    .iter()
                    .filter(|e| self.doc.layer(e.layer).is_some_and(|l| l.visible && !l.locked))
                    .filter(|e| {
                        let eb = e.bbox();
                        if crossing {
                            eb.intersects(&bb) && e.contours.iter().any(|c| c.flatten(0.5).iter().any(|p| bb.contains(*p)) || c.contains(bb.center()))
                        } else {
                            bb.contains_box(&eb)
                        }
                    })
                    .map(|e| e.id)
                    .collect();
                // Inside a group (or with Alt) a box picks single shapes.
                let focus = self.ix.group_focus;
                let hits = if mods.alt || (focus.is_some() && hits.iter().all(|h| self.doc.entity(*h).and_then(|e| e.group) == focus)) {
                    hits
                } else {
                    self.ix.group_focus = None;
                    self.doc.expand_groups(&hits)
                };
                if mods.shift || mods.command {
                    for h in hits {
                        if !self.sel.contains(&h) {
                            self.sel.push(h);
                        }
                    }
                } else {
                    self.sel = hits;
                }
            }
        }
        if resp.clicked_by(egui::PointerButton::Primary)
            && let Some(p) = pointer
        {
            match self.pick(p, self.tol()) {
                Some(id) => {
                    let ids = self.pick_ids(id, mods.alt);
                    if mods.shift || mods.command {
                        if self.sel.contains(&id) {
                            self.sel.retain(|x| !ids.contains(x));
                        } else {
                            self.sel.extend(ids);
                        }
                    } else {
                        self.sel = ids;
                    }
                }
                None => {
                    if !mods.shift && !mods.command {
                        self.sel.clear();
                        self.ix.group_focus = None;
                    }
                }
            }
        }
        if resp.double_clicked()
            && let Some(p) = pointer
            && let Some(id) = self.pick(p, self.tol())
        {
            if self.sketch_of(id).is_some() {
                self.enter_sketch(id);
            } else if let Some(g) = self.doc.entity(id).and_then(|e| e.group)
                && self.ix.group_focus != Some(g)
            {
                // Double-click into a group: pick its shapes one at a time, without ungrouping.
                self.ix.group_focus = Some(g);
                self.sel = vec![id];
                let name = self.doc.groups.iter().find(|x| x.id == g).map(|x| x.name.clone()).unwrap_or_else(|| "group".into());
                self.status(format!("Inside \"{name}\": click its shapes one at a time (Shift adds). Click outside it or press Esc to go back to the whole group."));
            } else {
                self.right_tab_focus = true;
            }
        }
    }

    /// Screen positions of the selection handles for a world bbox.
    pub fn handle_positions(&self, bb: &BBox) -> Vec<(Handle, Pos2)> {
        let v = &self.view;
        let r = Rect::from_two_pos(v.w2s(bb.min), v.w2s(bb.max)).expand(4.0);
        let mut out = vec![
            (Handle::Scale(0), r.left_bottom()),
            (Handle::Scale(1), r.center_bottom()),
            (Handle::Scale(2), r.right_bottom()),
            (Handle::Scale(3), r.right_center()),
            (Handle::Scale(4), r.right_top()),
            (Handle::Scale(5), r.center_top()),
            (Handle::Scale(6), r.left_top()),
            (Handle::Scale(7), r.left_center()),
        ];
        out.push((Handle::Rotate, r.center_top() - vec2(0.0, 26.0)));
        out
    }

    fn handle_at(&self, p: Pos2) -> Option<(Handle, BBox)> {
        if self.sel.is_empty() {
            return None;
        }
        let bb = self.doc.bbox_of(&self.sel);
        if bb.is_empty() {
            return None;
        }
        self.handle_positions(&bb).into_iter().find(|(_, q)| q.distance(p) <= self.tol()).map(|(h, _)| (h, bb))
    }

    /// Transform for dragging handle `h` of `bb` to world point `cur`.
    fn handle_xform(&self, h: Handle, bb: &BBox, start: V2, cur: V2) -> Xform {
        match h {
            Handle::Rotate => {
                let c = bb.center();
                let mut a = (cur - c).angle() - (start - c).angle();
                if self.ctx_shift {
                    let step = 15f64.to_radians();
                    a = (a / step).round() * step;
                }
                Xform::about(c, Xform::rotate(a))
            }
            Handle::Scale(i) => {
                // Anchor = the opposite handle.
                let pick = |k: u8| match k % 8 {
                    0 => bb.min,
                    1 => v2(bb.center().x, bb.min.y),
                    2 => v2(bb.max.x, bb.min.y),
                    3 => v2(bb.max.x, bb.center().y),
                    4 => bb.max,
                    5 => v2(bb.center().x, bb.max.y),
                    6 => v2(bb.min.x, bb.max.y),
                    _ => v2(bb.min.x, bb.center().y),
                };
                let anchor = pick(i + 4);
                let from = pick(i);
                let corner = i % 2 == 0;
                let sx = if (from.x - anchor.x).abs() > 1e-9 { (cur.x - anchor.x) / (from.x - anchor.x) } else { 1.0 };
                let sy = if (from.y - anchor.y).abs() > 1e-9 { (cur.y - anchor.y) / (from.y - anchor.y) } else { 1.0 };
                let (sx, sy) = if corner {
                    if self.ctx_shift { (sx, sy) } else {
                        let s = if sx.abs() > sy.abs() { sx } else { sy };
                        (s, s)
                    }
                } else if i == 1 || i == 5 {
                    (1.0, sy)
                } else {
                    (sx, 1.0)
                };
                // Never smaller than 0.05" and never turned inside out by dragging past the
                // opposite side (Mirror does that on purpose).
                const MIN_SIZE: f64 = 1.27;
                let sx = sx.max((MIN_SIZE / bb.w().max(1e-9)).min(1.0));
                let sy = sy.max((MIN_SIZE / bb.h().max(1e-9)).min(1.0));
                let (sx, sy) = if corner && !self.ctx_shift { let s = sx.max(sy); (s, s) } else { (sx, sy) };
                Xform::about(anchor, Xform::scale(sx, sy))
            }
        }
    }

    fn constrain_axis(&self, a: V2, b: V2) -> V2 {
        let d = b - a;
        if d.x.abs() > d.y.abs() { v2(b.x, a.y) } else { v2(a.x, b.y) }
    }

    fn draw_input(&mut self, ui: &egui::Ui, resp: &egui::Response, cur: V2) {
        // Rest on the line chain's end for a moment to switch line ⇄ tangent arc (SolidCraft).
        if self.tool == Tool::Line
            && self.sketch_edit.is_some()
            && self.ix.pts.len() == 1
            && self.ix.chain_last.is_some()
            && let Some(hp) = ui.input(|i| i.pointer.hover_pos())
        {
            let end = self.view.w2s(self.ix.pts[0]);
            let d = hp.distance(end);
            let now = ui.input(|i| i.time);
            if d > 20.0 {
                self.ix.dwell = (true, None);
            } else if d < 8.0 && self.ix.dwell.0 {
                match self.ix.dwell.1 {
                    None => self.ix.dwell.1 = Some(now),
                    Some(t0) if now - t0 > 0.35 => {
                        self.toggle_tangent_arc();
                        self.ix.dwell = (false, None);
                    }
                    Some(_) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(60)),
                }
            }
        }
        let finish_keys = ui.input(|i| i.key_pressed(egui::Key::Enter));
        // Press and hold does it on a touch screen, but only where it finishes or clears something:
        // a finger resting to aim a corner mustn't throw the shape away.
        let right = resp.clicked_by(egui::PointerButton::Secondary) || (resp.long_touched() && matches!(self.tool, Tool::Line | Tool::Polyline | Tool::Spline | Tool::StartPoint));
        let dbl = resp.double_clicked();
        let clicked = resp.clicked_by(egui::PointerButton::Primary);
        let cur_c = if let Some(a) = self.ix.pts.first() { self.constrain(*a, cur) } else { cur };
        match self.tool {
            Tool::Trim => {
                if clicked
                    && let Some(p) = ui.input(|i| i.pointer.hover_pos()).or(self.ix.last_pointer)
                {
                    if self.sketch_edit.is_some() {
                        let w = self.view.s2w(p);
                        let tol = 8.0 / self.view.scale;
                        self.checkpoint();
                        let mut res = Err(String::new());
                        self.with_sketch(None, |s| res = s.trim_at(w, tol));
                        // Trimming renumbers points and curves: picked ones are stale.
                        self.node.sel.clear();
                        self.node.drag = None;
                        self.node.hover = None;
                        match res {
                            Ok(m) => self.status(m),
                            Err(e) => {
                                self.rollback();
                                self.status(e);
                            }
                        }
                    } else {
                        self.trim_at(p);
                    }
                }
            }
            Tool::StartPoint => {
                let pointer = ui.input(|i| i.pointer.hover_pos()).or(self.ix.last_pointer);
                if (clicked || right)
                    && let Some(p) = pointer
                    && let Some(id) = self.pick(p, self.tol().max(9.0))
                {
                    let w = self.view.s2w(p);
                    self.checkpoint();
                    if let Some(e) = self.doc.entity_mut(id) {
                        if right {
                            e.start_hints.clear();
                        } else {
                            // One hint per contour: replace a hint on the same contour.
                            let ci = e.contours.iter().enumerate().map(|(i, c)| (i, c.distance(w))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
                            if let Some(ci) = ci {
                                let c = e.contours[ci].clone();
                                e.start_hints.retain(|h| c.distance(*h) > 6.0);
                                if let Some((sg, t, _)) = c.closest(w) {
                                    e.start_hints.push(c.seg(sg).at(t));
                                }
                            }
                        }
                    }
                    self.show_toolpath = true;
                }
            }
            Tool::Measure => {
                if clicked {
                    if self.ix.pts.is_empty() {
                        self.ix.pts.push(cur);
                        self.ix.measure = None;
                    } else {
                        let a = self.ix.pts[0];
                        self.ix.measure = Some((a, cur_c));
                        self.ix.pts.clear();
                    }
                } else if let Some(&a) = self.ix.pts.first() {
                    self.ix.measure = Some((a, cur_c));
                }
            }
            Tool::Polyline | Tool::Spline => {
                let shape = |pts: &[V2], closed: bool, t: Tool| if t == Tool::Spline { sheetforge_core::sketch_ops::smooth_through(pts, closed) } else { Contour::polyline(pts, closed) };
                let tool = self.tool;
                if clicked {
                    if self.ix.pts.len() >= 3 && self.ix.pts[0].dist(cur) * self.view.scale < 8.0 {
                        let pts = std::mem::take(&mut self.ix.pts);
                        if tool == Tool::Spline && self.sketch_edit.is_some() {
                            self.put_spline(&pts, true);
                        } else {
                            self.add_shape(vec![shape(&pts, true, tool)], None);
                        }
                    } else if !dbl {
                        let p = if let Some(last) = self.ix.pts.last() { self.constrain_from(*last, cur) } else { cur };
                        if self.ix.pts.last().is_none_or(|l| !l.near(p, 1e-9)) {
                            self.ix.pts.push(p);
                        }
                    }
                }
                if (dbl || right || finish_keys) && self.ix.pts.len() >= 2 {
                    let pts = std::mem::take(&mut self.ix.pts);
                    if tool == Tool::Spline && self.sketch_edit.is_some() {
                        self.put_spline(&pts, false);
                    } else {
                        self.add_shape(vec![shape(&pts, false, tool)], None);
                    }
                }
            }
            Tool::Text => {
                if clicked && self.sketch_edit.is_some() {
                    self.ensure_fonts();
                    self.put_text(cur);
                } else if clicked {
                    self.ensure_fonts();
                    let mut spec = self.tool_opts.text.clone();
                    spec.pos = cur;
                    let prim = Prim::Text(spec);
                    let cs = prim.build(self.fonts.as_deref());
                    if cs.is_empty() {
                        self.status("Fonts are still loading — try again in a second".into());
                    } else {
                        self.add_shape(cs, Some(prim));
                    }
                }
            }
            _ => {
                if clicked {
                    if self.ix.pts.is_empty() && (self.tool == Tool::Point || self.tool == Tool::XLine && self.tool_opts.x_by != XBy::Two) {
                        self.commit_free(cur);
                    } else if self.ix.pts.is_empty() {
                        if self.tool == Tool::Arc && self.tool_opts.arc_by == ArcBy::Tangent && !self.start_tangent(cur) {
                            self.status("Tangent arc: start on the end of a line or arc".into());
                            return;
                        }
                        self.ix.pts.push(cur);
                        // With exact sizes set, one click places the shape.
                        let o = &self.tool_opts;
                        let one_click = match self.tool {
                            Tool::Circle => o.exact_a > 0.0 && o.circle_by == CircleBy::Centre,
                            Tool::Polygon | Tool::Star => o.exact_a > 0.0,
                            Tool::Rect => o.exact_a > 0.0 && o.exact_b > 0.0 && o.rect_by != RectBy::Side,
                            _ => false,
                        };
                        if one_click
                            && let Some(prim) = self.preview_prim(cur + v2(1.0, 1.0))
                        {
                            self.place_prim(prim);
                        }
                    } else {
                        self.commit(cur);
                    }
                }
            }
        }
        if right && !matches!(self.tool, Tool::Polyline | Tool::Spline) {
            self.ix.pts.clear();
            self.end_chain();
        }
    }

    /// Nearest plain contour to a screen point: (entity, contour index).
    fn contour_at(&self, screen: Pos2) -> Option<(Id, usize)> {
        let w = self.view.s2w(screen);
        let tol = 8.0 / self.view.scale;
        let mut best: Option<(Id, usize, f64)> = None;
        for e in &self.doc.entities {
            if !self.doc.layer(e.layer).is_some_and(|l| l.visible && !l.locked) || matches!(e.prim, Some(Prim::Sketch(_))) {
                continue;
            }
            if !e.bbox().expand(tol).contains(w) {
                continue;
            }
            for (ci, c) in e.contours.iter().enumerate() {
                let d = c.distance(w);
                if d <= tol && best.is_none_or(|b| d < b.2) {
                    best = Some((e.id, ci, d));
                }
            }
        }
        best.map(|b| (b.0, b.1))
    }

    fn trim_cutters(&self, id: Id, ci: usize) -> Vec<Contour> {
        let target = &self.doc.entity(id).unwrap().contours[ci];
        let bb = target.bbox().expand(1e-3);
        self.doc
            .entities
            .iter()
            .filter(|e| self.doc.layer(e.layer).is_some_and(|l| l.visible))
            .flat_map(|e| e.contours.iter().enumerate().filter(move |(k, _)| !(e.id == id && *k == ci)).map(|(_, c)| c))
            .filter(|c| c.bbox().intersects(&bb))
            .cloned()
            .collect()
    }

    pub fn trim_preview_at(&self, screen: Pos2) -> Option<Contour> {
        let (id, ci) = self.contour_at(screen)?;
        let cutters = self.trim_cutters(id, ci);
        let refs: Vec<&Contour> = cutters.iter().collect();
        let c = &self.doc.entity(id)?.contours[ci];
        sheetforge_core::geom::trim_preview(c, &refs, self.view.s2w(screen))
    }

    fn trim_at(&mut self, screen: Pos2) {
        let Some((id, ci)) = self.contour_at(screen) else {
            self.status("Nothing to trim there".into());
            return;
        };
        let cutters = self.trim_cutters(id, ci);
        let refs: Vec<&Contour> = cutters.iter().collect();
        let c = self.doc.entity(id).unwrap().contours[ci].clone();
        let Some(rest) = sheetforge_core::geom::trim_contour(&c, &refs, self.view.s2w(screen)) else { return };
        self.checkpoint();
        let e = self.doc.entity_mut(id).unwrap();
        e.prim = None;
        e.contours.remove(ci);
        let n = rest.len();
        for (k, r) in rest.into_iter().enumerate() {
            e.contours.insert(ci + k, r);
        }
        if e.contours.is_empty() {
            self.doc.remove_entities(&[id]);
            self.sel.retain(|x| *x != id);
        }
        self.status(if n == 0 { "Removed".into() } else { format!("Trimmed ({n} piece(s) left)") });
    }

    fn constrain_from(&self, a: V2, b: V2) -> V2 {
        if !self.ctx_shift {
            return b;
        }
        let d = b - a;
        let step = 15f64.to_radians();
        let ang = (d.angle() / step).round() * step;
        a + V2::from_angle(ang) * d.len()
    }

    /// Take the next point of the shape being drawn, or finish it.
    fn commit(&mut self, cur: V2) {
        let (n, need) = (self.ix.pts.len(), self.clicks_first());
        if n < need {
            let a = self.ix.pts[0];
            let cur = self.constrain(a, cur);
            let q = if matches!(self.tool, Tool::Rect | Tool::Ellipse) { self.typed_end(a, cur) } else { cur };
            if q.near(a, 1e-6) {
                return;
            }
            // An arc round a centre: the typed radius sets where it starts.
            let radius = self.inline_values()[0].filter(|_| self.tool == Tool::Arc);
            let q = radius.map_or(q, |r| a + (q - a).norm() * r);
            self.ix.typed.push(self.inline_values()[0]);
            self.ix.pts.push(q);
            self.ix.inline = Default::default();
            self.ix.inline_focus = 0;
        } else if self.sketch_edit.is_some() && self.commit_free(cur) {
        } else if let Some(c) = self.preview_raw(cur) {
            let depth = self.inline_values()[0];
            self.ix.pending_dims = Some((self.tool, [self.ix.typed.first().copied().flatten(), depth]));
            self.add_shape(vec![c], None);
            self.ix.pending_dims = None;
            self.ix.inline = Default::default();
            self.ix.inline_focus = 0;
            self.end_chain();
        } else if let Some(prim) = self.preview_prim(cur) {
            self.place_prim(prim);
        }
    }

    /// Start a tangent arc at `at`: find the line or arc that ends there.
    fn start_tangent(&mut self, at: V2) -> bool {
        if let Some(s) = self.open_sketch() {
            let hit = (0..s.curves.len()).rev().find(|&c| match s.curves[c] {
                Curve::Line { a, b } | Curve::Arc { a, b, .. } => s.points[a].p.near(at, 1e-6) || s.points[b].p.near(at, 1e-6),
                _ => false,
            });
            self.ix.chain_last = hit;
            return hit.is_some();
        }
        let dir = self.doc.entities.iter().flat_map(|e| &e.contours).filter(|c| !c.closed && c.verts.len() >= 2).find_map(|c| {
            let last = c.verts.len() - 1;
            if c.verts[0].p.near(at, 1e-6) {
                Some(-c.seg(0).tangent(0.0).norm())
            } else if c.verts[last].p.near(at, 1e-6) {
                Some(c.seg(last - 1).tangent(1.0).norm())
            } else {
                None
            }
        });
        self.ix.start_dir = dir;
        dir.is_some()
    }

    /// The value boxes the current tool shows for its next point.
    pub fn inline_fields(&self) -> &'static [&'static str] {
        let o = &self.tool_opts;
        match (self.tool, self.ix.pts.len()) {
            (Tool::Line, 1) if self.ix.tangent_arc => &[],
            (Tool::Slot, 1) if matches!(o.slot_by, SlotBy::Arc3 | SlotBy::ArcCentre) => &[],
            (Tool::Line | Tool::Slot, 1) => &["Length", "Angle °"],
            (Tool::Rect, 1) if o.rect_by == RectBy::Side => &["Length", "Angle °"],
            (Tool::Rect, 1) => &["Width", "Height"],
            (Tool::Rect, 2) => &["Depth"],
            (Tool::Ellipse, 1) if self.sketch_edit.is_some() => &["Major radius", "Angle °"],
            (Tool::Ellipse, 2) => &["Minor radius"],
            (Tool::Slot, 2) => &[],
            (Tool::Polygon, 1) if o.poly_by == PolyBy::Edge => &["Length", "Angle °"],
            (Tool::Circle, 1) if o.circle_by != CircleBy::ThreePoints => &["Diameter"],
            (Tool::Polygon, 1) => &["Radius"],
            (Tool::Arc, 1) if o.arc_by == ArcBy::Centre => &["Radius"],
            (Tool::Arc, 2) if o.arc_by == ArcBy::ThreePoints => &["Radius"],
            _ => &[],
        }
    }

    /// Typed values (mm; angles in degrees). None = follow the cursor.
    pub fn inline_values(&self) -> [Option<f64>; 2] {
        let fields = self.inline_fields();
        let u = self.doc.units;
        let mut out = [None, None];
        for (i, slot) in out.iter_mut().enumerate().take(fields.len().min(2)) {
            let t = self.ix.inline[i].trim();
            if t.is_empty() {
                continue;
            }
            *slot = if fields[i].starts_with("Angle") {
                let t = t.trim_end_matches('°').trim();
                t.parse::<f64>().ok().or_else(|| self.doc.work_out(t, true).ok())
            } else {
                // A number, or a formula with the drawing's named sizes in it.
                sheetforge_core::sketch::parse_length(t, u.scale()).or_else(|| self.doc.work_out(t, false).ok()).filter(|v| *v > 1e-9)
            };
        }
        out
    }

    /// Place a previewed shape, remembering typed values so a sketch can dimension them.
    pub fn place_prim(&mut self, prim: Prim) {
        let tool = self.tool;
        let vals = self.inline_values();
        self.ix.pending_dims = Some((tool, vals));
        let plain = |t: &str| t.trim().is_empty() || sheetforge_core::sketch::parse_length(t, 1.0).is_some();
        self.ix.pending_exprs = self.ix.inline.iter().map(|t| (!plain(t)).then(|| t.trim().trim_start_matches('#').to_string())).collect();
        self.ix.pending_middle = match tool {
            Tool::Line if self.tool_opts.line_by == LineBy::Mid => self.ix.pts.first().copied(),
            Tool::Rect if self.tool_opts.rect_by == RectBy::EdgeCentre => self.ix.pts.first().copied(),
            _ => None,
        };
        let end = match prim {
            Prim::Line { b, .. } => Some(b),
            Prim::Arc { c, r, start, sweep } if tool == Tool::Line => Some(c + V2::from_angle(start + sweep) * r),
            _ => None,
        };
        if matches!(tool, Tool::Line | Tool::Arc) && self.sketch_edit.is_some() && self.ix.pts.len() == 1 {
            // Joined to the previous piece: an arc is tangent to it.
            self.ix.pending_tangent = if matches!(prim, Prim::Arc { .. }) { self.ix.chain_last } else { None };
        }
        let cs = prim.build(None);
        self.add_shape(cs, Some(prim));
        self.ix.inline = Default::default();
        self.ix.inline_focus = 0;
        self.ix.pending_dims = None;
        // In a sketch, Line keeps going from where the last one ended (right-click or Esc ends).
        if tool == Tool::Line
            && self.tool_opts.line_by == LineBy::Two
            && self.sketch_edit.is_some()
            && let Some(b) = end
        {
            // Continue from where the solver actually put the end (H/V and tangency can nudge it),
            // so the next piece shares that point.
            let solved = self.sketch_edit.and_then(|id| self.sketch_of(id)).and_then(|s| {
                let ci = self.ix.chain_last?;
                s.curves.get(ci)?.points().into_iter().filter(|&p| !matches!(s.curves[ci], Curve::Arc { c, .. } if c == p)).map(|p| s.points[p].p).min_by(|x, y| x.dist(b).total_cmp(&y.dist(b)))
            });
            let b = solved.unwrap_or(b);
            // Closed an outline (or ran into another line's end): that chain is done.
            let last = self.ix.chain_last;
            let met = self.open_sketch().is_some_and(|s| s.curves.iter().enumerate().any(|(i, c)| Some(i) != last && !matches!(c, Curve::Circle { .. }) && c.points().iter().any(|&p| s.points[p].p.near(b, 1e-6) && last.and_then(|l| s.curves.get(l)).is_some_and(|l| l.points().contains(&p)) && s.centre_of(i) != Some(p))));
            if met && self.ix.chain_len > 0 {
                self.end_chain();
                return;
            }
            self.ix.chain_len += 1;
            self.ix.pts = vec![b];
            // The rest gesture needs the pointer to leave the new end first.
            self.ix.dwell = (false, None);
        } else {
            self.end_chain();
        }
    }

    /// Stop a line chain (right-click, Esc, tool change).
    pub fn end_chain(&mut self) {
        self.ix.chain_last = None;
        self.ix.tangent_arc = false;
        self.ix.dwell = (false, None);
        self.ix.pending_tangent = None;
        self.ix.start_dir = None;
        self.ix.chain_len = 0;
        self.ix.typed.clear();
    }

    /// Direction of travel at the end of the line chain (for a tangent arc).
    pub fn chain_dir(&self) -> Option<V2> {
        if self.ix.start_dir.is_some() {
            return self.ix.start_dir;
        }
        let id = self.sketch_edit?;
        let s = self.sketch_of(id)?;
        let ci = self.ix.chain_last?;
        let end = *self.ix.pts.first()?;
        let pt = |i: usize| s.points[i].p;
        match *s.curves.get(ci)? {
            Curve::Line { a, b } => {
                let (pa, pb) = (pt(a), pt(b));
                let d = if pb.dist(end) < pa.dist(end) { pb - pa } else { pa - pb };
                (d.len() > 1e-9).then(|| d.norm())
            }
            Curve::Arc { c, a, b } => {
                let (pc, pa, pb) = (pt(c), pt(a), pt(b));
                // Counter-clockwise arc: leaving b goes CCW; leaving a means it was drawn the other way.
                Some(if pb.dist(end) <= pa.dist(end) { (pb - pc).norm().perp() } else { -(pa - pc).norm().perp() })
            }
            _ => None,
        }
    }

    /// Toggle line / tangent arc in a sketch line chain.
    pub fn toggle_tangent_arc(&mut self) {
        if self.tool == Tool::Line && self.sketch_edit.is_some() && self.ix.pts.len() == 1 && self.chain_dir().is_some() {
            self.ix.tangent_arc = !self.ix.tangent_arc;
            self.ix.inline = Default::default();
            self.status(if self.ix.tangent_arc { "Tangent arc: click where it ends (A or rest on the end point for lines)".into() } else { "Line".into() });
        }
    }

    /// Keyboard for the value boxes. Returns true if it used the keys.
    pub fn inline_keys(&mut self, ctx: &egui::Context) -> bool {
        use egui::{Event, Key};
        let n = self.inline_fields().len();
        if n == 0 {
            return false;
        }
        let events = ctx.input(|i| i.events.clone());
        let mut used = false;
        let mut place = false;
        for ev in events {
            let f = self.ix.inline_focus.min(n - 1);
            match ev {
                Event::Text(t) => {
                    // A value starts with a digit, '.' or '-'; after that anything goes (1-1/2, 25mm).
                    let starts = t.chars().next().is_some_and(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '(' | '#'));
                    if !self.ix.inline[f].is_empty() || starts {
                        self.ix.inline[f].push_str(&t);
                        used = true;
                    }
                }
                Event::Key { key, pressed: true, modifiers, .. } => match key {
                    Key::Tab => {
                        self.ix.inline_focus = if modifiers.shift { (f + n - 1) % n } else { (f + 1) % n };
                        used = true;
                    }
                    // While drawing with value boxes, Backspace/Delete edit the boxes: never let
                    // them fall through and delete the shape drawn before (or the whole sketch).
                    Key::Backspace | Key::Delete => {
                        self.ix.inline[f].pop();
                        used = true;
                    }
                    Key::Enter if self.ix.inline.iter().any(|t| !t.is_empty()) => {
                        place = true;
                        used = true;
                    }
                    Key::Escape if self.ix.inline.iter().any(|t| !t.is_empty()) => {
                        self.ix.inline = Default::default();
                        self.ix.inline_focus = 0;
                        used = true;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        if used {
            // Tab is ours here: don't let egui move keyboard focus into a toolbar field.
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            // Don't let these keys also switch tools or nudge the selection.
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Text(_) | Event::Key { .. })));
        }
        if place {
            let cur = self.ix.snap.map_or(self.ix.cursor, |s| s.0);
            self.commit(cur);
        }
        used
    }

    /// Draw the value boxes beside the cursor.
    fn draw_inline(&self, p: &egui::Painter, cur: V2) {
        let fields = self.inline_fields();
        if fields.is_empty() {
            return;
        }
        let u = self.doc.units;
        // Live values shown greyed until something is typed.
        let live: [String; 2] = match self.preview_prim(cur) {
            Some(Prim::Line { a, b }) => [u.fmt(a.dist(b)), format!("{:.1}", (b - a).angle().to_degrees())],
            Some(Prim::Rect { a, b, .. }) => [u.fmt((b.x - a.x).abs()), u.fmt((b.y - a.y).abs())],
            Some(Prim::Circle { r, .. }) => [u.fmt(r * 2.0), String::new()],
            Some(Prim::Slot { a, b, .. }) => [u.fmt(a.dist(b)), format!("{:.1}", (b - a).angle().to_degrees())],
            Some(Prim::Polygon { r, .. } | Prim::Arc { r, .. }) => [u.fmt(r), String::new()],
            _ => match self.ix.pts[..] {
                [a] => [u.fmt(a.dist(cur)), String::new()],
                [a, b] => [u.fmt((b - a).norm().cross(cur - a).abs()), String::new()],
                _ => Default::default(),
            },
        };
        // Below the cursor's coordinate readout.
        let at = self.view.w2s(cur);
        let mut pos = at + vec2(16.0, 36.0);
        // Near the right or bottom edge they go to the other side of the pointer.
        let room = p.clip_rect();
        let wide = if self.ix.inline.iter().all(|t| t.is_empty()) { 190.0 } else { 130.0 };
        if pos.x + wide > room.right() {
            pos.x = (at.x - 16.0 - wide).max(room.left() + 6.0);
        }
        if pos.y + 23.0 * fields.len() as f32 + 16.0 > room.bottom() {
            pos.y = at.y - 23.0 * fields.len() as f32 - 30.0;
        }
        for (i, name) in fields.iter().enumerate() {
            let typed = &self.ix.inline[i];
            let focus = i == self.ix.inline_focus.min(fields.len() - 1);
            let (text, col) = if typed.is_empty() { (live[i].clone(), theme::TEXT_DIM) } else { (typed.clone(), theme::TEXT) };
            let font = egui::FontId::proportional(12.0);
            let lab = p.layout_no_wrap(format!("{name} "), egui::FontId::proportional(10.5), theme::TEXT_DIM);
            let val = p.layout_no_wrap(text, font, col);
            let w = (val.size().x + 10.0).max(58.0);
            let r = Rect::from_min_size(pos + vec2(lab.size().x, 0.0), vec2(w, 19.0));
            p.galley(pos + vec2(0.0, 3.0), lab, theme::TEXT_DIM);
            p.rect_filled(r, 3.0, theme::PANEL);
            p.rect_stroke(r, 3.0, Stroke::new(if focus { 1.5 } else { 1.0 }, if focus { theme::ACCENT } else { theme::ACCENT_DIM }), egui::StrokeKind::Middle);
            p.galley(r.min + vec2(5.0, 2.0), val, col);
            if focus && !typed.is_empty() {
                let x = r.min.x + 5.0 + p.layout_no_wrap(typed.clone(), egui::FontId::proportional(12.0), col).size().x + 1.0;
                p.line_segment([pos2(x, r.min.y + 3.0), pos2(x, r.max.y - 3.0)], Stroke::new(1.0, theme::TEXT));
            }
            pos.y += 23.0;
        }
        if !self.ix.touch && self.ix.inline.iter().all(|t| t.is_empty()) {
            p.text(pos + vec2(0.0, 2.0), egui::Align2::LEFT_TOP, "type a value · Tab next · Enter place", egui::FontId::proportional(10.0), theme::TEXT_DIM);
        }
    }

    fn add_shape(&mut self, contours: Vec<Contour>, prim: Option<Prim>) {
        self.ix.pts.clear();
        if contours.is_empty() {
            return;
        }
        if self.add_to_sketch(&contours) {
            return;
        }
        self.checkpoint();
        let layer = self.active_layer();
        let id = self.doc.add_entity(layer, contours, prim);
        self.sel = vec![id];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_tips_have_no_mouse_or_keys() {
        use Tool::*;
        let mut tips: Vec<String> = [Line, Polyline, Rect, Circle, Arc, Polygon, Star, Slot, Ellipse, Text, Measure, StartPoint, Points, Trim, Spline].iter().map(|t| t.hint().to_string()).collect();
        tips.extend(crate::sketch_tools::CONSTRAINTS.iter().map(|c| c.3.to_string()));
        tips.extend(
            [
                "Click the next point · type a length · A for a tangent arc · right-click or Esc ends",
                "Tangent arc: click where it ends · A for a straight line",
                "Click the opposite corner, or type width, Tab, height, Enter",
                "Click for the size, or type the diameter and press Enter",
                "Click what to mirror, or drag a box round it, then press Enter",
                "• Right-click a node for more\n• Double-click a line to add a node, Del takes one out\n• Shift adds to what's picked\n• Drop",
                "Click or box-select · drag to move · double-click a size to change it · right-click for more",
                "Shift+click adds · pick a constraint, or D for a dimension · Del removes",
            ]
            .map(String::from),
        );
        for tip in tips {
            let t = touch_words(&tip);
            assert!(!t.is_empty() && !["lick", "Shift", "Esc", "Enter", "type ", "Del ", "Tab,"].iter().any(|w| t.contains(w)), "{tip:?} became {t:?}");
        }
        assert_eq!(touch_words("click two lines (E)"), "tap two lines");
        assert_eq!(touch_words("Click start, click end · Shift = 15° steps · Esc to cancel"), "Tap start, tap end");
    }

    #[test]
    fn tangent_arc_turns_the_right_way() {
        // Heading +x from the origin: ending up-right is a left (CCW) quarter turn about (0, 10).
        let Some(Prim::Arc { c, r, sweep, .. }) = tangent_arc(V2::ZERO, v2(1.0, 0.0), v2(10.0, 10.0)) else { panic!() };
        assert!(c.near(v2(0.0, 10.0), 1e-9) && (r - 10.0).abs() < 1e-9 && (sweep - PI / 2.0).abs() < 1e-9);
        // Ending down-right is a right (CW) quarter turn about (0, -10).
        let Some(Prim::Arc { c, sweep, .. }) = tangent_arc(V2::ZERO, v2(1.0, 0.0), v2(10.0, -10.0)) else { panic!() };
        assert!(c.near(v2(0.0, -10.0), 1e-9) && (sweep + PI / 2.0).abs() < 1e-9);
        // Straight ahead: no arc.
        assert!(tangent_arc(V2::ZERO, v2(1.0, 0.0), v2(10.0, 0.0)).is_none());
        // The arc starts exactly where the chain ended, heading the same way.
        let Some(Prim::Arc { c, r, start, sweep }) = tangent_arc(v2(5.0, 5.0), v2(0.0, 1.0), v2(-3.0, 9.0)) else { panic!() };
        let p0 = c + V2::from_angle(start) * r;
        assert!(p0.near(v2(5.0, 5.0), 1e-9));
        let dir = V2::from_angle(start).perp() * sweep.signum();
        assert!(dir.near(v2(0.0, 1.0), 1e-9), "{dir:?}");
        let p1 = c + V2::from_angle(start + sweep) * r;
        assert!(p1.near(v2(-3.0, 9.0), 1e-9));
    }

    /// "Preview cut" and the time estimate can't disagree about how long the job takes.
    #[test]
    fn the_preview_takes_as_long_as_the_estimate() {
        let mut doc = sheetforge_core::Document::default();
        let l = doc.default_layer();
        doc.add_entity(l, vec![Contour::rect(v2(50.0, 50.0), v2(250.0, 150.0)), Contour::circle(v2(100.0, 100.0), 20.0), Contour::circle(v2(200.0, 100.0), 0.4)], None);
        let mut op = sheetforge_core::cam::Operation { tabs: 3, ..Default::default() };
        op.tool.end_delay = 0.3;
        doc.operations.push(op);
        let tp = sheetforge_core::cam::generate(&doc);
        assert!(tp.cuts.iter().any(|c| c.mark), "a drill mark is in it too");
        let m = &sheetforge_core::library::builtin_machines()[0];
        let plan = SimPlan::build(&doc, &tp, m);
        assert!((plan.total - tp.stats(&doc, m.rapid, m.touch_off_time()).seconds).abs() < 1e-6);
    }
}
