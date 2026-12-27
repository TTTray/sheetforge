//! The Sketch tab's screen, laid out like SolidCraft's: the toolbar and its lists, the browser and
//! sketch cards floating over the drawing, the pattern / move / scale windows, Parameters and the
//! Sketch Report.

use crate::app::{App, font_combo, len_edit};
use crate::canvas::{ArcBy, CircleBy, LineBy, PolyBy, RectBy, SlotBy, Tool, XBy};
use crate::icons::{self, Icon, Tint};
use crate::sc_ui as sc;
use crate::sketch_tools::{CONSTRAINTS, count};
use crate::sketch_ui::{NodeRef, SkMode};
use crate::theme;
use egui::{Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui, vec2};
use sheetforge_core::doc::Prim;
use sheetforge_core::geom::{V2, Xform, v2};
use sheetforge_core::sketch::Pattern;
use sheetforge_core::{BBox, Id};

const PALETTE_W: f32 = 248.0;
const BROWSER_W: f32 = 244.0;

/// What the sketch card shows and hides. Kept while the app is open.
pub struct SkView {
    pub constraints: bool,
    pub picked_only: bool,
    pub dims: bool,
    pub hide_units: bool,
    pub points: bool,
    pub profile: bool,
    pub construction: bool,
    pub grid: bool,
    pub palette_open: bool,
    pub browser_open: bool,
    pub params: bool,
    pub report: bool,
    /// Parameters: the new one being typed.
    new_param: (String, String, bool),
    /// Parameters: the cell being edited (name, 0 name / 1 formula) and its text.
    cell: Option<(String, u8, String)>,
}

impl Default for SkView {
    fn default() -> Self {
        SkView { constraints: true, picked_only: false, dims: true, hide_units: false, points: true, profile: true, construction: true, grid: true, palette_open: true, browser_open: true, params: false, report: false, new_param: Default::default(), cell: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormKind {
    Circular,
    Rows,
    Move,
    Scale,
}

/// A window that takes picks and numbers before it does its job. What's picked is the sketch's
/// own selection.
#[derive(Clone, Debug)]
pub struct ToolForm {
    pub kind: FormKind,
    /// The point to turn or scale about.
    pub centre: Option<usize>,
    /// The next click picks that point (else things to use).
    pub at_centre: bool,
    pub f: [String; 4],
    pub copy: bool,
    /// Changing this pattern instead of making one.
    pub edit: Option<u32>,
}

type Way = (Icon, &'static str, Tool);

fn line_ways() -> [(Icon, &'static str, LineBy); 2] {
    [(Icon::Line, "Line", LineBy::Two), (Icon::LineMid, "Midpoint Line", LineBy::Mid)]
}
fn rect_ways() -> [(Icon, &'static str, RectBy); 5] {
    [(Icon::Rect, "2-Point Rectangle", RectBy::Corners), (Icon::RectSide, "3-Point Rectangle", RectBy::Side), (Icon::RectCentre, "Center Rectangle", RectBy::Centre), (Icon::RectEdge, "Edge Center Rectangle", RectBy::EdgeCentre), (Icon::RectRound, "Rounded Rectangle", RectBy::Rounded)]
}
fn circle_ways() -> [(Icon, &'static str, CircleBy); 5] {
    [(Icon::Circle, "Center Diameter Circle", CircleBy::Centre), (Icon::Circle2, "2-Point Circle", CircleBy::TwoPoints), (Icon::Circle3, "3-Point Circle", CircleBy::ThreePoints), (Icon::CircleTan2, "2-Tangent Circle", CircleBy::Tan2), (Icon::CircleTan3, "3-Tangent Circle", CircleBy::Tan3)]
}
fn arc_ways() -> [(Icon, &'static str, ArcBy); 3] {
    [(Icon::Arc, "3-Point Arc", ArcBy::ThreePoints), (Icon::ArcCentre, "Center Point Arc", ArcBy::Centre), (Icon::ArcTangent, "Tangent Arc", ArcBy::Tangent)]
}
fn slot_ways() -> [(Icon, &'static str, SlotBy); 5] {
    [(Icon::Slot, "Center to Center Slot", SlotBy::Centres), (Icon::SlotOverall, "Overall Slot", SlotBy::Overall), (Icon::SlotCentre, "Center Point Slot", SlotBy::Centre), (Icon::SlotArc, "3-Point Arc Slot", SlotBy::Arc3), (Icon::SlotArcCentre, "Center Point Arc Slot", SlotBy::ArcCentre)]
}
fn poly_ways() -> [(Icon, &'static str, PolyBy); 3] {
    [(Icon::Polygon, "Inscribed Polygon", PolyBy::Inside), (Icon::PolyOut, "Circumscribed Polygon", PolyBy::Outside), (Icon::PolyEdge, "Edge Polygon", PolyBy::Edge)]
}
fn x_ways() -> [(Icon, &'static str, XBy); 3] {
    [(Icon::XLine, "Two-Point Construction Line", XBy::Two), (Icon::XLineH, "Horizontal Construction Line", XBy::Level), (Icon::XLineV, "Vertical Construction Line", XBy::Plumb)]
}

const FAMILIES: [(Tool, Icon, &str, &str, &str); 7] = [
    (Tool::Line, Icon::Line, "Line", "L", "Lines, one after another. Rest on the last end, or press A, for a tangent arc"),
    (Tool::Rect, Icon::Rect, "Rectangle", "R", "Click two corners, or type the width, Tab, the height, Enter"),
    (Tool::Circle, Icon::Circle, "Circle", "C", "Click the centre, then the size, or type the diameter"),
    (Tool::Arc, Icon::Arc, "Arc", "A", "Start, end, then a point it passes through"),
    (Tool::XLine, Icon::XLine, "X-Lines", "", "Long construction lines: they hold and line things up, and are never cut"),
    (Tool::Slot, Icon::Slot, "Slot", "K", "A slot between two centres"),
    (Tool::Polygon, Icon::Polygon, "Polygon", "", "Hexagon, triangle… all sides equal"),
];

impl App {
    /// The ways to draw one kind of shape, and which is in use.
    fn ways(&self, t: Tool) -> (Vec<Way>, usize) {
        fn pack<T: PartialEq + Copy>(l: &[(Icon, &'static str, T)], now: T, t: Tool) -> (Vec<Way>, usize) {
            (l.iter().map(|w| (w.0, w.1, t)).collect(), l.iter().position(|w| w.2 == now).unwrap_or(0))
        }
        let o = &self.tool_opts;
        match t {
            Tool::Line => pack(&line_ways(), o.line_by, t),
            Tool::Rect => pack(&rect_ways(), o.rect_by, t),
            Tool::Circle => pack(&circle_ways(), o.circle_by, t),
            Tool::Arc => pack(&arc_ways(), o.arc_by, t),
            Tool::Slot => pack(&slot_ways(), o.slot_by, t),
            Tool::Polygon => pack(&poly_ways(), o.poly_by, t),
            Tool::XLine => pack(&x_ways(), o.x_by, t),
            _ => (vec![], 0),
        }
    }

    /// Start drawing one way or another; that way is the one the button uses from then on.
    pub fn draw_way(&mut self, t: Tool, i: usize) {
        let o = &mut self.tool_opts;
        match t {
            Tool::Line => o.line_by = line_ways()[i].2,
            Tool::Rect => o.rect_by = rect_ways()[i].2,
            Tool::Circle => o.circle_by = circle_ways()[i].2,
            Tool::Arc => o.arc_by = arc_ways()[i].2,
            Tool::Slot => o.slot_by = slot_ways()[i].2,
            Tool::Polygon => o.poly_by = poly_ways()[i].2,
            Tool::XLine => o.x_by = x_ways()[i].2,
            _ => {}
        }
        self.start_draw(t);
    }

    /// A drawing tool on the Sketch tab, from its start.
    pub fn start_draw(&mut self, t: Tool) {
        self.ix.pts.clear();
        self.ix.inline = Default::default();
        self.end_chain();
        self.set_tool(t);
        if t == Tool::Circle && self.sketch_edit.is_some() {
            match self.tool_opts.circle_by {
                CircleBy::Tan2 => self.set_mode(SkMode::TanCircle(2)),
                CircleBy::Tan3 => self.set_mode(SkMode::TanCircle(3)),
                _ => {}
            }
        }
    }

    fn drawing(&self, t: Tool) -> bool {
        self.tool == t && self.node.mode.is_none() || t == Tool::Circle && matches!(self.node.mode, Some(SkMode::TanCircle(_)))
    }

    // ----------------------------------------------------------------------------------- toolbar

    pub fn sketch_ribbon(&mut self, ui: &mut Ui) {
        let open = self.sketch_edit.is_some();
        let mode = self.node.mode;
        if !open {
            sc::group(ui, "Sketch", false, |ui| {
                if sc::tool(ui, Icon::Pencil, Tint::Green, "New\nSketch", false, "Start an empty sketch").clicked() {
                    self.new_sketch();
                }
                ui.add_enabled_ui(!self.sel.is_empty(), |ui| {
                    if sc::tool(ui, Icon::Dimension, Tint::Green, "From\nShapes", false, "Turn the selected shapes into a sketch you can dimension").on_disabled_hover_text("Select a shape first").clicked() {
                        self.convert_selection_to_sketch();
                    }
                });
            });
        }
        let head = sc::group(ui, "Create", true, |ui| {
            for (t, _, name, key, tip) in &FAMILIES[..5] {
                let (ways, now) = self.ways(*t);
                let tip = if key.is_empty() || now > 0 { format!("{}\n{tip}", ways[now].1) } else { format!("{} ({key})\n{tip}", ways[now].1) };
                let tint = if *t == Tool::XLine { Tint::Orange } else { Tint::Green };
                let (main, more) = sc::family(ui, ways[now].0, tint, name, self.drawing(*t), &tip);
                if main.clicked() && !more.clicked() {
                    self.start_draw(*t);
                }
                egui::Popup::menu(&more).show(|ui| {
                    ui.set_min_width(230.0);
                    for (i, w) in ways.iter().enumerate() {
                        if sc::item(ui, w.0, tint, w.1, if i == 0 { key } else { "" }) {
                            self.draw_way(*t, i);
                        }
                    }
                });
            }
        });
        egui::Popup::menu(&head).show(|ui| self.create_list(ui));
        ui.add_enabled_ui(open, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let head = sc::group(ui, "Modify", true, |ui| {
                    if sc::tool(ui, Icon::Scissors, Tint::Mixed, "Trim", self.tool == Tool::Trim, "Trim (T)\nClick the piece to remove, back to where lines cross").clicked() {
                        self.set_tool(Tool::Trim);
                    }
                    if sc::tool(ui, Icon::Offset, Tint::Mixed, "Offset", mode == Some(SkMode::Offset), "Offset (O)\nCopy an outline inside or outside itself: click it, move, click").clicked() {
                        self.set_mode(SkMode::Offset);
                    }
                    if sc::tool(ui, Icon::Fillet, Tint::Green, "Fillet", mode == Some(SkMode::Fillet), "Round a corner: click it").clicked() {
                        self.set_mode(SkMode::Fillet);
                    }
                });
                egui::Popup::menu(&head).show(|ui| self.modify_list(ui));
                let form = self.node.form.as_ref().map(|f| f.kind);
                let head = sc::group(ui, "Pattern", true, |ui| {
                    if sc::tool(ui, Icon::Mirror, Tint::Green, "Mirror", mode == Some(SkMode::Mirror), "Mirrored copy that stays symmetric: pick it, Enter, then the mirror line").clicked() {
                        self.set_mode(SkMode::Mirror);
                    }
                    if sc::tool(ui, Icon::Circular, Tint::Green, "Circular", form == Some(FormKind::Circular), "Copies round a point (a bolt circle). They follow the original").clicked() {
                        self.open_form(FormKind::Circular);
                    }
                    if sc::tool(ui, Icon::Rows, Tint::Green, "Rectangular", form == Some(FormKind::Rows), "Copies in rows and columns. They follow the original").clicked() {
                        self.open_form(FormKind::Rows);
                    }
                });
                egui::Popup::menu(&head).show(|ui| {
                    ui.set_min_width(210.0);
                    if sc::item(ui, Icon::Mirror, Tint::Green, "Mirror", "") {
                        self.set_mode(SkMode::Mirror);
                    }
                    if sc::item(ui, Icon::Circular, Tint::Green, "Circular Pattern", "") {
                        self.open_form(FormKind::Circular);
                    }
                    if sc::item(ui, Icon::Rows, Tint::Green, "Rectangular Pattern", "") {
                        self.open_form(FormKind::Rows);
                    }
                });
                let touch = self.ix.touch;
                let head = sc::group(ui, "Constrain", true, |ui| {
                    if sc::tool(ui, Icon::Dimension, Tint::Green, "Dimension", mode == Some(SkMode::Dimension), "Sketch Dimension (D)\nClick what to measure, type the size, Enter").clicked() {
                        self.dimension_mode();
                    }
                    let six = [CONSTRAINTS[0], CONSTRAINTS[1], CONSTRAINTS[2], CONSTRAINTS[3], CONSTRAINTS[4], CONSTRAINTS[5]];
                    if touch {
                        // Too small for a finger: full-size buttons, and the row swipes sideways.
                        for (key, icon, name, how) in CONSTRAINTS {
                            if sc::tool(ui, icon, Tint::Red, name, mode == Some(SkMode::Constrain(key)), how).clicked() {
                                self.apply_constraint(key);
                            }
                        }
                        return;
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                        ui.add_space(4.0);
                        for row in six.chunks(3) {
                            ui.horizontal(|ui| {
                                for &(key, icon, name, how) in row {
                                    if sc::small(ui, icon, mode == Some(SkMode::Constrain(key)), &format!("{name}: {how}")).clicked() {
                                        self.apply_constraint(key);
                                    }
                                }
                            });
                        }
                    });
                });
                egui::Popup::menu(&head).show(|ui| self.constrain_list(ui));
                sc::group(ui, "Reference", false, |ui| {
                    if sc::tool(ui, Icon::Project, Tint::Green, "Project", mode == Some(SkMode::Project), "Project (P)\nClick another shape in the drawing to bring its outline in as fixed reference lines").clicked() {
                        self.set_mode(SkMode::Project);
                    }
                });
                sc::group(ui, "Inspect", false, |ui| {
                    if sc::tool(ui, Icon::Report, Tint::Blue, "Sketch\nReport", self.sk.report, "Every constraint and size in the sketch, and what is still loose").clicked() {
                        self.sk.report = !self.sk.report;
                    }
                });
            });
        });
        sc::group(ui, "Configure", false, |ui| {
            if sc::tool(ui, Icon::Fx, Tint::Plain, "Parameters", self.sk.params, "Named sizes and formulas: change one number and everything that uses it follows").clicked() {
                self.sk.params = !self.sk.params;
            }
        });
        if open {
            sc::group(ui, "Exit", false, |ui| {
                if sc::tool(ui, Icon::Check, Tint::Green, "Finish\nSketch", false, "Done: the sketch becomes shapes to cut. Double-click it later to change it.").clicked() {
                    self.exit_sketch();
                }
                if sc::tool(ui, Icon::Cross, Tint::Plain, "Cancel", false, "Leave without keeping what changed since the sketch was opened").clicked() {
                    self.cancel_sketch();
                }
            });
        }
    }

    /// Everything that draws.
    fn create_list(&mut self, ui: &mut Ui) {
        ui.set_min_width(220.0);
        for (t, icon, name, key, _) in [4, 0, 1, 2, 3, 5, 6].map(|i| FAMILIES[i]) {
            let tint = if t == Tool::XLine { Tint::Orange } else { Tint::Green };
            sc::submenu(ui, icon, tint, if t == Tool::XLine { "Construction Line" } else { name }, |ui| {
                for (i, w) in self.ways(t).0.iter().enumerate() {
                    if sc::item(ui, w.0, tint, w.1, if i == 0 { key } else { "" }) {
                        self.draw_way(t, i);
                    }
                }
            });
        }
        if sc::item(ui, Icon::Spline, Tint::Green, "Spline", "") {
            self.start_draw(Tool::Spline);
        }
        ui.separator();
        if sc::item(ui, Icon::Point, Tint::Green, "Point", "") {
            self.start_draw(Tool::Point);
        }
        if sc::item(ui, Icon::Ellipse, Tint::Green, "Ellipse", "E") {
            self.start_draw(Tool::Ellipse);
        }
        if sc::item(ui, Icon::Centerline, Tint::Orange, "Centerline", "") {
            self.node.line_type = 2;
            self.start_draw(Tool::Line);
        }
        if sc::item(ui, Icon::Text, Tint::Green, "Text", "") {
            self.start_draw(Tool::Text);
        }
    }

    fn modify_list(&mut self, ui: &mut Ui) {
        ui.set_min_width(230.0);
        if sc::item(ui, Icon::Scissors, Tint::Mixed, "Trim", "T") {
            self.set_tool(Tool::Trim);
        }
        for (m, icon, name, key) in [(SkMode::Offset, Icon::Offset, "Offset", "O"), (SkMode::Fillet, Icon::Fillet, "Fillet", ""), (SkMode::Chamfer, Icon::Chamfer, "Chamfer", ""), (SkMode::Extend, Icon::Extend, "Extend", ""), (SkMode::Break, Icon::Break, "Break", "")] {
            if sc::item(ui, icon, if matches!(m, SkMode::Fillet | SkMode::Chamfer) { Tint::Green } else { Tint::Mixed }, name, key) {
                self.set_mode(m);
            }
        }
        if sc::item(ui, Icon::Scale, Tint::Green, "Sketch Scale", "") {
            self.open_form(FormKind::Scale);
        }
        if sc::item(ui, Icon::Move, Tint::Green, "Move/Copy Sketch Entities", "M") {
            self.open_form(FormKind::Move);
        }
    }

    fn constrain_list(&mut self, ui: &mut Ui) {
        ui.set_min_width(230.0);
        if sc::item(ui, Icon::Dimension, Tint::Green, "Sketch Dimension", "D") {
            self.dimension_mode();
        }
        for (key, icon, name, _) in CONSTRAINTS {
            if sc::item(ui, icon, Tint::Red, name, match key { "horizontal" => "H", "vertical" => "V", _ => "" }) {
                self.apply_constraint(key);
            }
        }
        if sc::item(ui, Icon::AutoConstrain, Tint::Green, "Sketch Constrainer", "") {
            self.apply_constraint("auto");
        }
        if sc::item(ui, Icon::Dashed, Tint::Orange, "Normal/Construction", "X") {
            self.toggle_construction();
        }
    }

    // ----------------------------------------------------------------------------------- cards

    /// The cards over the drawing (not on a small screen, where they'd cover it).
    pub fn sketch_cards(&mut self, ctx: &egui::Context, room: Rect) {
        let place = |id: &str, at: egui::Pos2| egui::Area::new(egui::Id::NULL.with(("sk_card", id))).order(egui::Order::Middle).fixed_pos(at).constrain_to(room);
        if self.show_left {
            place("browser", room.left_top() + vec2(8.0, 8.0)).show(ctx, |ui| {
                sc::card().show(ui, |ui| {
                    ui.set_width(BROWSER_W);
                    self.browser(ui, room.height() - 90.0);
                });
            });
        }
        let mut left_of = room.right() - 8.0;
        if self.show_right {
            left_of -= PALETTE_W + 10.0;
            place("palette", egui::pos2(room.right() - PALETTE_W - 8.0, room.top() + 8.0)).show(ctx, |ui| {
                sc::card().show(ui, |ui| {
                    ui.set_width(PALETTE_W);
                    self.palette(ui, room.height() - 60.0);
                });
            });
        }
        if self.node.form.is_some() {
            place("form", egui::pos2(left_of - 264.0, room.top() + 8.0)).show(ctx, |ui| {
                sc::card().show(ui, |ui| {
                    ui.set_width(256.0);
                    self.form_card(ui);
                });
            });
        }
        self.nav_bar(ctx, room);
        // What the tool wants next.
        if self.sketch_edit.is_some() && (self.tool != Tool::Select || self.node.mode.is_some()) {
            let (name, hint) = self.sketch_hint();
            egui::Area::new(egui::Id::NULL.with("sk_hint")).order(egui::Order::Middle).pivot(Align2::RIGHT_BOTTOM).fixed_pos(egui::pos2(left_of, room.bottom() - 10.0)).show(ctx, |ui| {
                sc::card().inner_margin(10.0).show(ui, |ui| {
                    ui.set_max_width(330.0);
                    ui.horizontal(|ui| {
                        let (d, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
                        ui.painter().circle_filled(d.center(), 3.0, theme::SK_INK);
                        ui.add(egui::Label::new(RichText::new(format!("{name}: {}", self.say(&hint))).size(12.5).color(theme::TEXT)).wrap());
                    });
                });
            });
        }
    }

    /// Pan, zoom and fit, along the bottom.
    fn nav_bar(&mut self, ctx: &egui::Context, room: Rect) {
        egui::Area::new(egui::Id::NULL.with("sk_nav")).order(egui::Order::Middle).pivot(Align2::CENTER_BOTTOM).fixed_pos(room.center_bottom() - vec2(0.0, 10.0)).show(ctx, |ui| {
            sc::card().inner_margin(5.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if icons::small_button(ui, Icon::Pan, self.tool == Tool::Pan, "Pan (or drag with the middle or right button)").clicked() {
                        self.set_tool(if self.tool == Tool::Pan { Tool::Select } else { Tool::Pan });
                    }
                    if icons::small_button(ui, Icon::Fit, false, "Fit everything (F)").clicked() {
                        self.zoom_extents();
                    }
                    if icons::small_button(ui, Icon::LookAt, false, "Look at the sketch").clicked() {
                        self.look_at_sketch();
                    }
                    ui.separator();
                    if icons::small_button(ui, Icon::Array, self.sk.grid, "Show the grid").clicked() {
                        self.sk.grid = !self.sk.grid;
                    }
                    let snap = self.snap_points;
                    if icons::small_button(ui, Icon::Point, snap, "Snap to points, middles and lines").clicked() {
                        self.snap_points = !snap;
                    }
                });
            });
        });
    }

    pub fn look_at_sketch(&mut self) {
        let bb = self.sketch_edit.and_then(|id| self.doc.entity(id)).map_or(BBox::EMPTY, |e| e.bbox());
        let zero = self.sketch_zero();
        let bb = if bb.is_empty() { BBox::from_pts(zero, zero).expand(self.doc.units.scale() * if self.doc.units.scale() > 2.0 { 4.5 } else { 110.0 }) } else { bb };
        self.view.fit(bb.expand(bb.w().max(bb.h()).max(1.0) * 0.45));
    }

    /// "Sketch3": the sketches in the order they were made.
    pub fn sketch_name(&self, id: Id) -> String {
        let n = self.doc.entities.iter().filter(|e| matches!(e.prim, Some(Prim::Sketch(_)))).position(|e| e.id == id).unwrap_or(0);
        format!("Sketch{}", n + 1)
    }

    /// What's in the drawing.
    fn browser(&mut self, ui: &mut Ui, tall: f32) {
        sc::card_title(ui, "Browser", &mut self.sk.browser_open);
        if !self.sk.browser_open {
            return;
        }
        let row = |ui: &mut Ui, deep: usize, fold: Option<bool>, icon: Icon, text: &str, on: bool, eye: Option<bool>| -> (bool, bool) {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::click());
            if on {
                ui.painter().rect_filled(r, 0.0, theme::SK_SOFT);
                ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(3.0, r.height())), 0.0, theme::ACCENT);
            } else if resp.hovered() {
                ui.painter().rect_filled(r, 0.0, theme::HOVER_BG);
            }
            let x = r.left() + 10.0 + deep as f32 * 14.0;
            if let Some(open) = fold {
                let c = egui::pos2(x + 3.0, r.center().y);
                let p = if open { [vec2(-3.5, -1.8), vec2(0.0, 1.8), vec2(3.5, -1.8)] } else { [vec2(-1.8, -3.5), vec2(1.8, 0.0), vec2(-1.8, 3.5)] };
                ui.painter().add(egui::Shape::line(p.map(|d| c + d).to_vec(), Stroke::new(1.2, theme::TEXT_DIM)));
            }
            icons::tinted(ui.painter(), Rect::from_center_size(egui::pos2(x + 20.0, r.center().y), vec2(17.0, 17.0)), icon, if on { Tint::Blue } else { Tint::Plain }, true);
            let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(13.0), if on { theme::SK_INK } else { theme::TEXT });
            ui.painter().with_clip_rect(Rect::from_min_max(r.min, egui::pos2(r.right() - 26.0, r.bottom()))).galley(egui::pos2(x + 34.0, r.center().y - g.size().y / 2.0), g, theme::TEXT);
            let mut flip = false;
            if let Some(shown) = eye {
                let e = Rect::from_center_size(r.right_center() - vec2(15.0, 0.0), vec2(18.0, 18.0));
                let er = ui.interact(e, resp.id.with("eye"), Sense::click()).on_hover_text("Show or hide");
                icons::paint(ui.painter(), e, Icon::Eye, if shown { theme::TEXT } else { theme::EDGE });
                flip = er.clicked();
            }
            (resp.clicked() && !flip, flip)
        };
        let fold = |ui: &mut Ui, key: &str, start: bool| -> (egui::Id, bool) {
            let id = egui::Id::NULL.with(("sk_tree", key));
            (id, ui.data_mut(|d| *d.get_persisted_mut_or(id, start)))
        };
        let u = self.doc.units;
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(4.0);
        egui::ScrollArea::vertical().id_salt("sk_browser").max_height(tall.max(120.0)).show(ui, |ui| {
            let name = self.title();
            row(ui, 0, None, Icon::Open, name.split(" — ").next().unwrap_or("Untitled").trim_end_matches(" •"), false, None);
            let (id, open) = fold(ui, "sheet", false);
            if row(ui, 1, Some(open), Icon::Sliders, "Sheet and machine", false, None).0 {
                ui.data_mut(|d| d.insert_persisted(id, !open));
            }
            if open {
                let s = &self.doc.sheet;
                for t in [format!("{} × {} {}", u.fmt(s.w), u.fmt(s.h), u.suffix()), s.material.clone(), self.machine().name.clone()] {
                    ui.horizontal(|ui| {
                        ui.add_space(58.0);
                        ui.add(egui::Label::new(RichText::new(t).size(12.0).color(theme::TEXT_DIM)).truncate());
                    });
                }
            }
            let (id, open) = fold(ui, "layers", false);
            if row(ui, 1, Some(open), Icon::Nest, "Layers", false, None).0 {
                ui.data_mut(|d| d.insert_persisted(id, !open));
            }
            if open {
                for i in 0..self.doc.layers.len() {
                    let (n, v) = (self.doc.layers[i].name.clone(), self.doc.layers[i].visible);
                    if row(ui, 2, None, Icon::Rect, &n, false, Some(v)).1 {
                        self.checkpoint();
                        self.doc.layers[i].visible = !v;
                    }
                }
            }
            let sketches: Vec<Id> = self.doc.entities.iter().filter(|e| matches!(e.prim, Some(Prim::Sketch(_)))).map(|e| e.id).collect();
            let (id, open) = fold(ui, "sketches", true);
            if row(ui, 1, Some(open), Icon::Open, "Sketches", false, None).0 {
                ui.data_mut(|d| d.insert_persisted(id, !open));
            }
            if open {
                for s in sketches.iter().copied().take(200) {
                    let on = self.sketch_edit == Some(s);
                    let n = self.sketch_name(s);
                    if row(ui, 2, None, Icon::Pencil, &if on { format!("{n}  (editing)") } else { n }, on, None).0 && !on {
                        if self.sketch_edit.is_some() {
                            self.exit_sketch();
                        }
                        self.enter_sketch(s);
                    }
                }
            }
            let shapes: Vec<(Id, String)> = self.doc.entities.iter().filter(|e| !matches!(e.prim, Some(Prim::Sketch(_)))).take(200).map(|e| (e.id, format!("{} {}", e.prim.as_ref().map_or("Path", |p| p.name()), e.id))).collect();
            if !shapes.is_empty() {
                let (id, open) = fold(ui, "shapes", false);
                if row(ui, 1, Some(open), Icon::Polygon, "Other shapes", false, None).0 {
                    ui.data_mut(|d| d.insert_persisted(id, !open));
                }
                if open {
                    for (id, n) in shapes {
                        if row(ui, 2, None, Icon::Polyline, &n, self.sketch_edit.is_none() && self.sel.contains(&id), None).0 && self.sketch_edit.is_none() {
                            self.sel = vec![id];
                        }
                    }
                }
            }
        });
        ui.add_space(6.0);
    }

    /// The sketch card: how defined it is, the tool's options, line type, what's shown, Finish.
    fn palette(&mut self, ui: &mut Ui, tall: f32) {
        let Some(id) = self.sketch_edit else {
            let mut open = true;
            sc::card_title(ui, "Sketch", &mut open);
            egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| self.sketch_home(ui));
            return;
        };
        sc::card_title(ui, &self.sketch_name(id), &mut self.sk.palette_open);
        if !self.sk.palette_open {
            return;
        }
        let pad = egui::Margin::symmetric(12, 6);
        egui::Frame::new().inner_margin(pad).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let (text, col, why) = self.definition();
            ui.label(RichText::new(if text.is_empty() { "Nothing drawn yet".into() } else { text }).size(13.0).color(if col == theme::ERR { col } else { theme::TEXT })).on_hover_text(why);
            let st = self.sketch_state();
            let all = self.open_sketch().map_or(1, |s| s.points.iter().filter(|p| !p.fixed).count() * 2 + s.curves.iter().filter(|c| c.is_loop()).count()).max(1);
            let part = if self.open_sketch().is_none_or(|s| s.curves.is_empty()) { 0.0 } else { 1.0 - st.dof as f32 / all as f32 };
            sc::meter(ui, part, if col == theme::ERR { col } else if st.dof == 0 && part > 0.0 { theme::SK_FIXED } else { theme::ACCENT });
            egui::ScrollArea::vertical().id_salt("sk_palette").max_height((tall - 150.0).max(80.0)).show(ui, |ui| {
                self.feature_options(ui);
                let (_, cvs) = self.picked_geometry();
                let on: [bool; 3] = match self.open_sketch() {
                    Some(s) if !cvs.is_empty() => {
                        let c = |f: &dyn Fn(usize) -> bool| cvs.iter().any(|&c| f(c));
                        [c(&|c| !s.construction.contains(&c)), c(&|c| s.construction.contains(&c) && !s.centerlines.contains(&c)), c(&|c| s.centerlines.contains(&c))]
                    }
                    _ => std::array::from_fn(|i| i == self.node.line_type as usize),
                };
                let kinds = [(Icon::Line, Tint::Blue, "Normal"), (Icon::Dashed, Tint::Orange, "Construction"), (Icon::Centerline, Tint::Orange, "Centerline")];
                if let Some(i) = sc::segments(ui, "Line Type", &on, &kinds) {
                    self.set_line_type(i as u8);
                }
                let names: Vec<&str> = kinds.iter().zip(on).filter(|k| k.1).map(|k| k.0.2).collect();
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(4.0);
                        ui.label(RichText::new(names.join(", ")).size(11.0).color(theme::TEXT_DIM));
                    });
                });
                sc::check_row(ui, "Constraints", &mut self.sk.constraints, "Show the constraint symbols");
                sc::check_row(ui, "Dimensions", &mut self.sk.dims, "Show the sizes");
                sc::check_row(ui, "Hide dimension units", &mut self.sk.hide_units, "");
                sc::check_row(ui, "Points", &mut self.sk.points, "Show the points");
                sc::check_row(ui, "Snap", &mut self.snap_points, "Snap to points, middles and lines");
                let mut on = self.node.line_type == 1;
                if sc::check_row(ui, "Construction mode (X)", &mut on, "New lines are drawn for reference, and never cut") {
                    self.node.line_type = on as u8;
                }
                sc::section(ui, "more", "More", false, |ui| {
                    sc::check_row(ui, "Symbols of picked lines only", &mut self.sk.picked_only, "");
                    sc::check_row(ui, "Profile", &mut self.sk.profile, "Shade closed outlines");
                    sc::check_row(ui, "Construction Geometries", &mut self.sk.construction, "");
                    sc::check_row(ui, "Sketch Grid", &mut self.sk.grid, "");
                    sc::check_row(ui, "Snap to grid", &mut self.snap_grid, "");
                });
            });
        });
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, theme::BORDER));
        egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 9)).show(ui, |ui| {
            let w = (ui.available_width() - 7.0) / 2.0;
            ui.spacing_mut().item_spacing = vec2(7.0, 8.0);
            ui.horizontal(|ui| {
                if sc::wide(ui, w, "Cancel Sketch", false).on_hover_text("Leave without keeping what changed since the sketch was opened").clicked() {
                    self.cancel_sketch();
                }
                if sc::wide(ui, w, "Finish Sketch", true).clicked() {
                    self.exit_sketch();
                }
            });
            ui.horizontal(|ui| {
                if sc::wide(ui, w, "Look At", false).on_hover_text("Show the whole sketch").clicked() {
                    self.look_at_sketch();
                }
                if sc::wide(ui, w, "Fit Sheet", false).on_hover_text("Show the whole sheet").clicked() {
                    self.zoom_extents();
                }
            });
        });
    }

    /// Settings of the tool in hand.
    fn feature_options(&mut self, ui: &mut Ui) {
        let u = self.doc.units;
        let mode = self.node.mode;
        let tool = if matches!(mode, Some(SkMode::TanCircle(_))) { Some(Tool::Circle) } else if mode.is_none() { Some(self.tool) } else { None };
        let (ways, now) = tool.map(|t| self.ways(t)).unwrap_or_default();
        let picked_text = self.picked_text();
        let sizes = matches!(mode, Some(SkMode::Fillet | SkMode::Chamfer | SkMode::Offset));
        let pattern = match self.node.sel[..] {
            [NodeRef::Cv(c)] => self.open_sketch().and_then(|s| s.pattern_at(c)),
            _ => None,
        };
        if ways.is_empty() && !sizes && picked_text.is_none() && self.tool != Tool::Text && pattern.is_none() {
            return;
        }
        sc::section(ui, "feature", "Feature Options", true, |ui| {
            if !ways.is_empty() {
                ui.label(RichText::new(ways[now].1).size(12.5));
                let list: Vec<(Icon, Tint, &str)> = ways.iter().map(|w| (w.0, if w.2 == Tool::XLine { Tint::Orange } else { Tint::Green }, w.1)).collect();
                if let Some(i) = sc::choices(ui, now, &list) {
                    self.draw_way(ways[i].2, i);
                }
            }
            match (tool, mode) {
                (Some(Tool::Rect), _) if self.tool_opts.rect_by == RectBy::Rounded => {
                    ui.horizontal(|ui| len_edit(ui, "Corner radius", &mut self.tool_opts.round_r, u));
                    self.tool_opts.round_r = self.tool_opts.round_r.max(0.01);
                }
                (Some(Tool::Slot), _) => {
                    ui.horizontal(|ui| len_edit(ui, "Width", &mut self.tool_opts.slot_width, u));
                    self.tool_opts.slot_width = self.tool_opts.slot_width.max(0.01);
                }
                (Some(Tool::Polygon), _) => {
                    ui.horizontal(|ui| {
                        ui.label("Sides");
                        ui.add(egui::DragValue::new(&mut self.tool_opts.sides).range(3..=64));
                    });
                }
                (_, Some(SkMode::Fillet)) => {
                    ui.horizontal(|ui| len_edit(ui, "Radius", &mut self.node.fillet_r, u));
                    self.node.fillet_r = self.node.fillet_r.max(0.01);
                }
                (_, Some(SkMode::Chamfer)) => {
                    ui.horizontal(|ui| len_edit(ui, "Distance", &mut self.node.chamfer[0], u));
                    let mut two = self.node.chamfer[1] > 0.0;
                    if sc::check_row(ui, "Two distances", &mut two, "") {
                        self.node.chamfer[1] = if two { self.node.chamfer[0] } else { 0.0 };
                    }
                    if two {
                        ui.horizontal(|ui| len_edit(ui, "Second", &mut self.node.chamfer[1], u));
                        self.node.chamfer[1] = self.node.chamfer[1].max(0.01);
                    }
                    self.node.chamfer[0] = self.node.chamfer[0].max(0.01);
                }
                (_, Some(SkMode::Offset)) => {
                    ui.horizontal(|ui| len_edit(ui, "Distance", &mut self.node.offset_d, u)).response.on_hover_text("0 = follow the pointer");
                    self.node.offset_d = self.node.offset_d.max(0.0);
                }
                _ => {}
            }
            if let Some(p) = pattern
                && sc::wide(ui, 160.0, if p.turn { "Edit Circular Pattern…" } else { "Edit Pattern…" }, false).clicked()
            {
                self.edit_pattern(p);
            }
            if self.tool == Tool::Text && mode.is_none() {
                self.text_fields(ui, None);
            } else if let Some(i) = picked_text {
                self.text_fields(ui, Some(i));
            }
            ui.add_space(4.0);
        });
    }

    /// The text standing on the picked point.
    fn picked_text(&self) -> Option<usize> {
        let [NodeRef::Pt(p)] = self.node.sel[..] else { return None };
        self.open_sketch()?.texts.iter().position(|t| t.p == p)
    }

    fn text_fields(&mut self, ui: &mut Ui, i: Option<usize>) {
        self.ensure_fonts();
        let u = self.doc.units;
        let was = match i.and_then(|i| self.open_sketch().and_then(|s| s.texts.get(i))) {
            Some(t) => t.spec.clone(),
            None => self.tool_opts.text.clone(),
        };
        let mut t = was.clone();
        ui.add(egui::TextEdit::multiline(&mut t.text).desired_rows(1).desired_width(f32::INFINITY));
        ui.horizontal(|ui| len_edit(ui, "Height", &mut t.size, u));
        if let Some(f) = self.fonts.clone() {
            font_combo(ui, "sk_font", &mut t.family, &f);
        }
        let mut deg = t.rotation.to_degrees();
        ui.horizontal(|ui| {
            ui.label("Angle");
            if ui.add(egui::DragValue::new(&mut deg).suffix("°")).changed() {
                t.rotation = deg.to_radians();
            }
            ui.checkbox(&mut t.bold, "Bold");
        });
        if t == was {
            return;
        }
        t.size = t.size.max(0.5);
        match i {
            None => self.tool_opts.text = t,
            Some(i) => {
                let shape = self.text_shape(&t);
                let before = self.doc.clone();
                self.with_sketch(None, |s| {
                    s.texts[i].spec = t;
                    s.texts[i].shape = shape;
                });
                self.checkpoint_coalesce("sk_text", before);
            }
        }
    }

    // ----------------------------------------------------------------------------------- windows

    pub fn open_form(&mut self, kind: FormKind) {
        if self.sketch_edit.is_none() {
            return;
        }
        let u = self.doc.units;
        let step = if u.scale() > 2.0 { "1" } else { "25" };
        self.set_mode(SkMode::Form);
        let picked = self.node.sel.iter().any(|r| matches!(r, NodeRef::Cv(_)));
        // A lone point picked along with the curves is what to go round.
        let (pts, cvs) = self.picked_geometry();
        let centre = match pts[..] {
            [p] if !cvs.is_empty() => Some(p),
            _ => None,
        };
        if matches!(kind, FormKind::Circular | FormKind::Rows) {
            self.node.sel.retain(|r| matches!(r, NodeRef::Cv(_)));
        }
        let f = match kind {
            FormKind::Circular => ["6", "360", "", ""],
            FormKind::Rows => ["3", step, "1", step],
            FormKind::Move => ["0", "0", "0", ""],
            FormKind::Scale => ["2", "", "", ""],
        };
        self.node.form = Some(ToolForm { kind, centre, at_centre: kind == FormKind::Circular && picked && centre.is_none(), f: f.map(String::from), copy: false, edit: None });
    }

    fn edit_pattern(&mut self, p: Pattern) {
        self.open_form(if p.turn { FormKind::Circular } else { FormKind::Rows });
        let u = self.doc.units;
        let num = |v: f64| format!("{}", (v * 1e6).round() / 1e6);
        if let Some(f) = &mut self.node.form {
            f.edit = Some(p.id);
            f.at_centre = false;
            f.f = if p.turn { [p.n[0].to_string(), num(p.total), String::new(), String::new()] } else { [p.n[0].to_string(), num(u.from_mm(p.step[0].x)), p.n[1].to_string(), num(u.from_mm(p.step[1].y))] };
        }
    }

    /// The pattern the open window describes.
    pub fn form_pattern(&self) -> Result<Pattern, String> {
        let f = self.node.form.as_ref().ok_or("")?;
        let n = |i: usize| self.doc.work_out(&f.f[i], true).and_then(|v| if (1.0..=500.0).contains(&v) { Ok(v.round() as usize) } else { Err("The number of copies has to be 1 to 500".into()) });
        let d = |i: usize| self.doc.work_out(&f.f[i], false);
        let id = f.edit.unwrap_or(0);
        let p = if f.kind == FormKind::Circular {
            Pattern { id, turn: true, n: [n(0)?, 1], step: [V2::ZERO; 2], total: self.doc.work_out(&f.f[1], true)? }
        } else {
            Pattern { id, turn: false, n: [n(0)?, n(2)?], step: [v2(d(1)?, 0.0), v2(0.0, d(3)?)], total: 0.0 }
        };
        // Said here, in the window, before OK is pressed.
        match p.n[0] * p.n[1] {
            0 | 1 => Err("It takes at least 2 to make a pattern".into()),
            n if n > 500 => Err(format!("That's {n} copies: too many for one sketch (500 at most)")),
            _ => Ok(p),
        }
    }

    /// The point the open window turns or scales about. None: the middle of what's picked.
    pub fn form_about(&self) -> Option<usize> {
        let f = self.node.form.as_ref()?;
        let s = self.open_sketch()?;
        // A part drawn from the sketch's zero grows from there and stays on it.
        let zero = || s.origin.filter(|o| f.kind == FormKind::Scale && self.picked_geometry().1.iter().any(|&c| s.curves[c].points().contains(o)));
        f.centre.or_else(zero).filter(|&c| c < s.points.len())
    }

    /// The move or scale the open window describes.
    pub fn form_xform(&self) -> Result<Xform, String> {
        let f = self.node.form.as_ref().ok_or("")?;
        let s = self.open_sketch().ok_or("")?;
        let (pts, cvs) = self.picked_geometry();
        let bb = s.contours_of(&cvs).iter().fold(BBox::EMPTY, |b, c| b.union(&c.bbox()));
        let bb = pts.iter().fold(bb, |mut b, &p| {
            b.add(s.points[p].p);
            b
        });
        let mid = self.form_about().map_or(if bb.is_empty() { V2::ZERO } else { bb.center() }, |c| s.points[c].p);
        Ok(match f.kind {
            FormKind::Scale => {
                let k = self.doc.work_out(&f.f[0], true)?;
                if !(1e-3..=1e3).contains(&k) {
                    return Err("The scale has to be more than zero".into());
                }
                Xform::about(mid, Xform::scale(k, k))
            }
            _ => Xform::about(mid, Xform::rotate(self.doc.work_out(&f.f[2], true)?.to_radians())).then(&Xform::translate(v2(self.doc.work_out(&f.f[0], false)?, self.doc.work_out(&f.f[1], false)?))),
        })
    }

    fn form_card(&mut self, ui: &mut Ui) {
        let Some(mut f) = self.node.form.clone() else { return };
        let editing = f.edit.is_some();
        let (title, rows): (&str, &[&str]) = match f.kind {
            FormKind::Circular => ("Circular Pattern", &["Quantity", "Total angle °"]),
            FormKind::Rows => ("Rectangular Pattern", &["Columns", "Spacing across", "Rows", "Spacing up"]),
            FormKind::Move => ("Move/Copy", &["Distance X", "Distance Y", "Angle °"]),
            FormKind::Scale => ("Sketch Scale", &["Scale factor"]),
        };
        let mut open = true;
        sc::card_title(ui, title, &mut open);
        let (mut ok, mut cancel) = (false, !open);
        egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            let pick = |ui: &mut Ui, label: &str, text: String, on: bool| -> bool {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::hover());
                ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(13.0), theme::TEXT);
                let b = Rect::from_min_max(egui::pos2(r.left() + 108.0, r.top()), r.max);
                let resp = ui.interact(b, ui.scope_id().with(label), Sense::click());
                ui.painter().rect(b, 5.0, if on { theme::ACCENT_DIM } else { theme::PANEL_LO }, Stroke::new(1.0, if on { theme::ACCENT } else { theme::EDGE }), egui::StrokeKind::Inside);
                ui.painter().text(b.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.5), if on { Color32::WHITE } else { theme::TEXT });
                resp.clicked()
            };
            if !editing {
                let n = self.node.sel.len();
                if pick(ui, "Objects", if n == 0 { "Select".into() } else { format!("{n} selected") }, !f.at_centre) {
                    f.at_centre = false;
                }
                if f.kind != FormKind::Rows && pick(ui, if f.kind == FormKind::Circular { "Center Point" } else { "About" }, match f.centre { Some(_) => "1 selected".into(), None if f.kind == FormKind::Circular => "Select".into(), None if self.form_about().is_some() => "Sketch zero".into(), None => "Middle".into() }, f.at_centre) {
                    f.at_centre = true;
                }
            }
            for (i, label) in rows.iter().enumerate() {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(100.0, 24.0), Sense::hover());
                    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, *label, FontId::proportional(13.0), theme::TEXT);
                    let r = ui.add_sized([ui.available_width(), 24.0], egui::TextEdit::singleline(&mut f.f[i]).font(egui::TextStyle::Monospace));
                    ok |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                });
            }
            if matches!(f.kind, FormKind::Move | FormKind::Scale) {
                sc::check_row(ui, "Create Copy", &mut f.copy, "Leave the original where it is");
            }
            self.node.form = Some(f.clone());
            let err = match f.kind {
                FormKind::Circular | FormKind::Rows => self.form_pattern().err(),
                _ => self.form_xform().err(),
            };
            if let Some(e) = &err {
                ui.label(RichText::new(e).size(12.0).color(theme::WARN));
            }
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 7.0) / 2.0;
                ui.spacing_mut().item_spacing.x = 7.0;
                cancel |= sc::wide(ui, w, "Cancel", false).clicked();
                ui.add_enabled_ui(err.is_none(), |ui| ok |= sc::wide(ui, w, "OK", true).clicked());
            });
        });
        if cancel {
            self.close_form();
        } else if ok {
            self.run_form();
        }
    }

    pub fn close_form(&mut self) {
        self.node.form = None;
        self.node.sel.clear();
        if self.node.mode == Some(SkMode::Form) {
            self.node.mode = None;
        }
    }

    pub fn run_form(&mut self) {
        let Some(f) = self.node.form.clone() else { return };
        let (pts, cvs) = self.picked_geometry();
        if f.edit.is_none() && cvs.is_empty() && (pts.is_empty() || matches!(f.kind, FormKind::Circular | FormKind::Rows)) {
            self.status("Pick what to use first: click lines, or drag a box round them".into());
            return;
        }
        let done = match f.kind {
            FormKind::Circular | FormKind::Rows => {
                if f.kind == FormKind::Circular && f.centre.is_none() && f.edit.is_none() {
                    self.status("Pick the point to go round".into());
                    if let Some(f) = &mut self.node.form {
                        f.at_centre = true;
                    }
                    return;
                }
                match self.form_pattern() {
                    Ok(p) => self.sketch_change(|s| if f.edit.is_some() { s.change_pattern(p) } else { s.add_pattern(&cvs, f.centre, p) }.map(|n| format!("Pattern: {} made. They follow the original.", count(n.len(), "copy").replace("copys", "copies")))),
                    Err(e) => {
                        self.status(e);
                        return;
                    }
                }
            }
            _ => match self.form_xform() {
                Ok(xf) => self.sketch_change(|s| s.move_picked(&cvs, &pts, &xf, f.copy).map(|n| format!("{} {}", if f.copy { "Copied" } else { "Changed" }, count(n.len().max(1), "line")))),
                Err(e) => {
                    self.status(e);
                    return;
                }
            },
        };
        if done {
            self.close_form();
        }
    }

    /// Parameters: named sizes, and every dimension with its name and formula.
    pub fn params_window(&mut self, ctx: &egui::Context) {
        if !self.sk.params {
            return;
        }
        let u = self.doc.units;
        let mut open = true;
        enum Do {
            Add,
            Remove(String),
            Set(String, u8, String),
        }
        let mut act: Option<Do> = None;
        let mut rows: Vec<(Option<String>, String, String, String, bool)> = vec![];
        let show = |v: f64, plain: bool, angle: bool| if angle { format!("{}°", (v * 100.0).round() / 100.0) } else if plain { format!("{}", (v * 1e4).round() / 1e4) } else { format!("{} {}", crate::sketch_tools::trim_zeros(&u.fmt(v)), u.suffix()) };
        for p in &self.doc.params {
            rows.push((None, p.name.clone(), p.expr.clone(), show(p.value, p.number, false), false));
        }
        for e in &self.doc.entities {
            let Some(Prim::Sketch(s)) = &e.prim else { continue };
            let mut head = Some(self.sketch_name(e.id));
            for (i, k) in s.constraints.iter().enumerate() {
                let d = s.info(i);
                if let Some(v) = k.value().filter(|_| !d.name.is_empty()) {
                    let val = show(v, false, k.is_angle());
                    rows.push((head.take(), d.name.clone(), if d.expr.is_empty() { val.trim_end_matches('°').to_string() } else { d.expr.clone() }, val, d.driven));
                }
            }
        }
        egui::Window::new("Parameters").open(&mut open).default_pos(ctx.content_rect().center() - vec2(270.0, 160.0)).default_width(520.0).default_height(360.0).resizable(true).show(ctx, |ui| {
            ui.label(RichText::new("Give a size a name, then use the name anywhere a size is typed: width/2 + 1/8. Change it here and every part that uses it follows.").color(theme::TEXT_DIM));
            ui.add_space(4.0);
            let mut new = std::mem::take(&mut self.sk.new_param);
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut new.0).hint_text("name").desired_width(110.0));
                ui.label("=");
                let r = ui.add(egui::TextEdit::singleline(&mut new.1).hint_text("4 or width/2").desired_width(140.0));
                ui.checkbox(&mut new.2, "No unit").on_hover_text("A plain number, like a count or an angle, not a length");
                if ui.button("+ Add").clicked() || r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    act = Some(Do::Add);
                }
            });
            self.sk.new_param = new;
            ui.separator();
            let users = self.doc.params.len();
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("sk_params").num_columns(4).striped(true).spacing([16.0, 7.0]).show(ui, |ui| {
                    for t in ["Name", "Expression", "Value", ""] {
                        ui.label(RichText::new(t).size(11.5).color(theme::TEXT_DIM));
                    }
                    ui.end_row();
                    if users == 0 {
                        ui.label(RichText::new("No named sizes yet").color(theme::TEXT_DIM));
                        ui.end_row();
                    }
                    for (i, (head, name, expr, value, driven)) in rows.iter().enumerate() {
                        if let Some(h) = head {
                            ui.label(RichText::new(h).color(theme::SK_INK));
                            ui.end_row();
                        }
                        for (col, text, w) in [(0u8, name, 110.0), (1, expr, 180.0)] {
                            let editing = matches!(&self.sk.cell, Some((n, c, _)) if n == name && *c == col);
                            let mut t = if let (true, Some(c)) = (editing, &self.sk.cell) { c.2.clone() } else { text.clone() };
                            let r = ui.add_enabled_ui(!(*driven && col == 1), |ui| ui.add_sized([w, 24.0], egui::TextEdit::singleline(&mut t).font(egui::TextStyle::Monospace))).inner;
                            if r.changed() {
                                self.sk.cell = Some((name.clone(), col, t.clone()));
                            }
                            if r.lost_focus() && editing {
                                self.sk.cell = None;
                                if t.trim() != text {
                                    act = Some(Do::Set(name.clone(), col, t.trim().to_string()));
                                }
                            }
                        }
                        ui.label(RichText::new(if *driven { format!("({value})") } else { value.clone() }).monospace());
                        if i < users && ui.small_button("×").on_hover_text("Remove it").clicked() {
                            act = Some(Do::Remove(name.clone()));
                        }
                        ui.end_row();
                    }
                });
            });
        });
        self.sk.params = open;
        let Some(act) = act else { return };
        self.checkpoint();
        let res = match act {
            Do::Add => {
                let (n, e, plain) = self.sk.new_param.clone();
                let r = self.doc.set_param(n.trim(), &e, plain);
                if r.is_ok() {
                    self.sk.new_param = Default::default();
                }
                r
            }
            Do::Remove(n) => {
                let at = self.doc.params.iter().position(|p| p.name == n);
                match at {
                    Some(i) => {
                        let p = self.doc.params.remove(i);
                        let used = self.doc.update_formulas();
                        if used.is_err() { self.doc.params.insert(i, p); Err(format!("\"{n}\" is still used by another size")) } else { Ok(()) }
                    }
                    None => Ok(()),
                }
            }
            Do::Set(n, 0, new) => self.doc.rename_size(&n, &new),
            Do::Set(n, _, expr) => match self.doc.params.iter().find(|p| p.name == n).map(|p| p.number) {
                Some(plain) => self.doc.set_param(&n, &expr, plain),
                None => self.set_dim_by_name(&n, &expr),
            },
        };
        self.node.state = None;
        self.node.report = None;
        match res {
            Ok(()) => self.status("Sizes updated ✔".into()),
            Err(e) => {
                self.rollback();
                self.status(format!("⚠ {e}"));
            }
        }
    }

    /// Sketch Report: every constraint and size, to look over or take out.
    pub fn report_window(&mut self, ctx: &egui::Context) {
        if !self.sk.report {
            return;
        }
        if self.sketch_edit.is_none() {
            self.sk.report = false;
            return;
        }
        let mut open = true;
        egui::Window::new("Sketch Report").open(&mut open).default_pos(ctx.content_rect().center() - vec2(330.0, 230.0)).default_width(300.0).default_height(420.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| self.node_panel(ui));
        });
        self.sk.report = open;
    }
}
