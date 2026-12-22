//! Floating windows: G-code viewer, image trace, nesting, design check, machine/post/tool
//! libraries, array, offset, bridges, part generators, log, help.

use crate::app::{App, len_edit};
use crate::theme;
use egui::RichText;
use sheetforge_core::generators::{self, Params};
use sheetforge_core::geom::{Contour, V2, Xform, v2};
use sheetforge_core::import;
use sheetforge_core::nest::{self, NestOpts};
use sheetforge_core::check::{Finding, Fix, Level};
use sheetforge_core::{Id, Units};
use std::path::{Path, PathBuf};

pub struct TraceState {
    pub halftone: bool,
    pub ht: import::HalftoneOpts,
    pub path: PathBuf,
    pub image: Option<std::sync::Arc<image::RgbaImage>>,
    pub texture: Option<egui::TextureHandle>,
    pub ro: sheetforge_core::raster::RasterOpts,
    pub result: Option<import::Imported>,
    pub error: Option<String>,
    pub dirty: bool,
    /// Background trace in progress: (receiver, started at, the options it runs with).
    pub job: Option<(std::sync::mpsc::Receiver<Result<import::Imported, String>>, web_time::Instant, sheetforge_core::raster::RasterOpts)>,
    /// Straighten mode: picking the paper's corners in a photo taken at an angle.
    pub straighten: Option<Straighten>,
    /// The picture was straightened to this paper (name, width mm): traces come out true size.
    pub straightened: Option<(String, f64)>,
    /// The photo looks like a sheet of paper on a darker background.
    pub paper_hint: bool,
}

/// Paper sizes for straightening, portrait (width, height) in mm.
pub const PAPERS: [(&str, f64, f64); 6] = [
    ("Letter (8.5 × 11)", 215.9, 279.4),
    ("Legal (8.5 × 14)", 215.9, 355.6),
    ("Tabloid (11 × 17)", 279.4, 431.8),
    ("A4", 210.0, 297.0),
    ("A3", 297.0, 420.0),
    ("Custom", 0.0, 0.0),
];

pub struct Straighten {
    /// Corners picked so far, in picture pixels.
    pub corners: Vec<V2>,
    pub paper: usize,
    pub custom: (f64, f64),
    pub drag: Option<usize>,
    pub note: Option<String>,
}

impl Straighten {
    pub fn new(img: &image::RgbaImage) -> Straighten {
        let found = sheetforge_core::raster::find_paper(img);
        Straighten {
            corners: found.map(|c| c.to_vec()).unwrap_or_default(),
            paper: 0,
            custom: (12.0 * 25.4, 12.0 * 25.4),
            drag: None,
            note: Some(if found.is_some() { "Found the paper. Drag a corner to fix it, then Straighten.".into() } else { "Click the paper's four corners.".into() }),
        }
    }
    /// The paper's (width, height) in mm, turned to match how it lies in the photo.
    pub fn paper_mm(&self, img: &image::RgbaImage) -> (f64, f64) {
        let (_, w, h) = PAPERS[self.paper];
        if w <= 0.0 {
            // Custom sizes are taken as typed.
            return self.custom;
        }
        match sheetforge_core::raster::order_corners(&self.corners) {
            // Standard paper turns to match how it lies in the photo.
            Some(c) => sheetforge_core::raster::orient_paper(&c, img.width(), img.height(), (w, h)),
            None => (w, h),
        }
    }
}

pub struct GeneratorState {
    pub kind: String,
    pub params: Params,
}

impl Default for GeneratorState {
    fn default() -> Self {
        GeneratorState { kind: "Flange".into(), params: generators::defaults("Flange") }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ArrayKind {
    Grid,
    Circular,
}

pub struct Dialogs {
    /// Part generator preview: (kind, values, shapes, notes) last built.
    pub gen_cache: Option<(String, generators::Params, Vec<Contour>, Vec<String>)>,
    pub gcode_open: bool,
    pub gcode_text: String,
    pub gcode_external: bool,
    pub log: Vec<String>,
    pub log_open: bool,
    pub trace: Option<TraceState>,
    pub nest_open: bool,
    pub nest_opts: NestOpts,
    pub nest_report: String,
    pub nest_copies: usize,
    pub nest_fill: bool,
    pub nest_sheets: usize,
    pub check_open: bool,
    pub check_results: Vec<Finding>,
    /// The toolpath generation the check results are for.
    pub check_gen: u64,
    /// Waiting on "Before you save": (dry run?, findings).
    pub preflight: Option<(bool, Vec<Finding>)>,
    pub machine_open: bool,
    pub machine_sel: usize,
    pub post_open: bool,
    pub post_sel: usize,
    pub post_text: String,
    pub post_msg: String,
    pub tools_open: bool,
    pub array_open: bool,
    pub array_kind: ArrayKind,
    pub array_cols: usize,
    pub array_rows: usize,
    pub array_dx: f64,
    pub array_dy: f64,
    pub array_count: usize,
    pub array_angle: f64,
    pub array_center: V2,
    pub array_rotate: bool,
    pub offset_open: bool,
    pub offset_dist: f64,
    pub offset_keep: bool,
    pub bridge_open: bool,
    pub bridge_width: f64,
    pub bridge_vertical: bool,
    pub generator_open: bool,
    pub generator: GeneratorState,
    pub help_open: bool,
    pub about_open: bool,
    pub corner_open: bool,
    pub corner_r: f64,
    pub simplify_tol: f64,
    pub kerf_open: bool,
    pub kerf_square: f64,
    pub kerf_hole: f64,
    pub kerf_meas_square: f64,
    pub kerf_meas_hole: f64,
    pub kerf_used: f64,
    pub gcode_gen: u64,
    /// What the shown program was posted from: (toolpath generation, machine, post).
    pub gcode_key: Option<(u64, sheetforge_core::library::Machine, Option<sheetforge_core::post::Post>)>,
    pub plate_open: bool,
    pub plate_dist: f64,
    pub plate_layer: bool,
    pub pattern_open: bool,
    pub pattern: generators::PatternOpts,
    pub script_open: bool,
    pub script_src: String,
    pub script_msg: String,
    pub script_replace: bool,
    pub script_last_group: Option<Id>,
    /// Just imported: (shapes, file name, units were guessed) — "is this the right size?".
    pub import_check: Option<(Vec<Id>, String, bool)>,
    /// "Edit hole groups" was pressed: scroll the operation editor to them once.
    pub scroll_to_groups: bool,
    /// An opened project uses a different machine than the one that was selected (that one).
    pub machine_notice: Option<String>,
    pub adjust_open: bool,
    /// The adjustments the user already acknowledged (so the popup doesn't nag).
    pub adjust_ack: Vec<(Id, String)>,
}

impl Default for Dialogs {
    fn default() -> Self {
        Dialogs {
            gcode_open: false,
            gcode_text: String::new(),
            gcode_external: false,
            log: vec![],
            log_open: false,
            trace: None,
            nest_open: false,
            nest_opts: NestOpts::default(),
            nest_report: String::new(),
            nest_copies: 1,
            nest_fill: false,
            nest_sheets: 1,
            check_open: false,
            check_results: vec![],
            check_gen: 0,
            preflight: None,
            machine_open: false,
            machine_sel: 0,
            post_open: false,
            post_sel: 0,
            post_text: String::new(),
            post_msg: String::new(),
            tools_open: false,
            array_open: false,
            array_kind: ArrayKind::Grid,
            array_cols: 3,
            array_rows: 2,
            array_dx: 0.25 * 25.4,
            array_dy: 0.25 * 25.4,
            array_count: 6,
            array_angle: 360.0,
            array_center: V2::ZERO,
            array_rotate: true,
            offset_open: false,
            offset_dist: 0.125 * 25.4,
            offset_keep: true,
            bridge_open: false,
            bridge_width: 0.1 * 25.4,
            bridge_vertical: false,
            generator_open: false,
            generator: GeneratorState::default(),
            help_open: false,
            about_open: false,
            corner_open: false,
            corner_r: 0.125 * 25.4,
            simplify_tol: 0.005 * 25.4,
            kerf_open: false,
            kerf_square: 25.4,
            kerf_hole: 12.7,
            kerf_meas_square: 25.4,
            kerf_meas_hole: 12.7,
            kerf_used: 0.0,
            gcode_gen: 0,
            gcode_key: None,
            plate_open: false,
            plate_dist: 0.375 * 25.4,
            plate_layer: true,
            pattern_open: false,
            pattern: Default::default(),
            script_open: false,
            script_src: sheetforge_core::script::EXAMPLES[0].1.to_string(),
            script_msg: String::new(),
            script_replace: true,
            script_last_group: None,
            machine_notice: None,
            import_check: None,
            scroll_to_groups: false,
            gen_cache: None,
            adjust_open: false,
            adjust_ack: vec![],
        }
    }
}

impl Dialogs {
    pub fn open_trace(&mut self, p: &Path) {
        let mut st = TraceState { halftone: false, ht: Default::default(), path: p.to_path_buf(), image: None, texture: None, ro: Default::default(), result: None, error: None, dirty: true, job: None, straighten: None, straightened: None, paper_hint: false };
        match import::load_image(p) {
            Ok(img) => {
                st.paper_hint = sheetforge_core::raster::find_paper(&img).is_some();
                st.image = Some(std::sync::Arc::new(img));
            }
            Err(e) => st.error = Some(e),
        }
        self.trace = Some(st);
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    gcode_window(app, ctx);
    trace_window(app, ctx);
    nest_window(app, ctx);
    check_window(app, ctx);
    preflight_window(app, ctx);
    machine_window(app, ctx);
    post_window(app, ctx);
    tools_window(app, ctx);
    array_window(app, ctx);
    offset_window(app, ctx);
    bridge_window(app, ctx);
    generator_window(app, ctx);
    misc_windows(app, ctx);
    corner_window(app, ctx);
    adjust_window(app, ctx);
    plate_window(app, ctx);
    pattern_window(app, ctx);
    script_window(app, ctx);
    kerf_window(app, ctx);
    app.makers_windows(ctx);
}

/// "Some cuts were adjusted" popup: lists every detail that couldn't get a normal cut.
fn adjust_window(app: &mut App, ctx: &egui::Context) {
    let Some(tp) = &app.toolpath else { return };
    // What kinds of change happened (not how many): drawing one more hole of a kind that was
    // already explained doesn't pop the list up again.
    let mut key: Vec<(Id, String)> = tp.adjusted.iter().map(|a| (0, format!("{:?}|{}", a.kind, a.group))).collect();
    key.sort();
    key.dedup();
    // It opens by itself only on the Cut (CAM) tab, where cutting is being set up; everywhere
    // else the ⚑ button in the status bar opens it. Never while sketching or on a small screen.
    if !key.is_empty() && key != app.dialogs.adjust_ack && !app.dialogs.adjust_open && app.ribbon == crate::app::Ribbon::Cam && app.sketch_edit.is_none() && !app.narrow(ctx) {
        app.dialogs.adjust_open = true;
    }
    if !app.dialogs.adjust_open || app.ribbon == crate::app::Ribbon::Simulate {
        return;
    }
    let u = app.doc.units;
    let adjusted = tp.adjusted.clone();
    let groups = tp.groups.clone();
    let holes = tp.holes.clone();
    let mut select: Option<Vec<Id>> = None;
    let mut full_size: Option<String> = None;
    let mut edit_groups = false;
    let mut close = false;
    let left = if app.show_left && !app.narrow(ctx) { 290.0 } else { 10.0 };
    egui::Window::new("Some cuts were adjusted").collapsible(true).default_width(440.0).anchor(egui::Align2::LEFT_BOTTOM, [left, -40.0]).show(ctx, |ui| {
        if adjusted.is_empty() {
            ui.label("Every hole now gets a normal cut.");
        } else {
            ui.label(RichText::new(format!("{} small detail(s) can't get a normal cut. They're boxed in pink on the drawing.", adjusted.len())).strong());
        }
        // Group by what happened.
        let mut kinds: Vec<(String, String, Vec<Id>, f64, f64, Option<f64>)> = vec![];
        for a in &adjusted {
            let what = match a.kind {
                sheetforge_core::cam::AdjustKind::Undersize => "cut as a smaller pilot hole: drill or ream to size".to_string(),
                _ => a.kind.describe(),
            };
            let cut_d = holes.iter().find(|h| h.entity == a.entity).and_then(|h| h.cut_d);
            match kinds.iter_mut().find(|x| x.0 == what && x.1 == a.group) {
                Some(x) => {
                    x.2.push(a.entity);
                    x.3 = x.3.min(a.size);
                    x.4 = x.4.max(a.size);
                }
                None => kinds.push((what, a.group.clone(), vec![a.entity], a.size, a.size, cut_d)),
            }
        }
        for (what, group, ids, lo, hi, cut_d) in &kinds {
            ui.horizontal_wrapped(|ui| {
                let size = if (hi - lo).abs() < 1e-6 { format!("Ø{} {}", u.fmt(*lo), u.suffix()) } else { format!("{}–{} {}", u.fmt(*lo), u.fmt(*hi), u.suffix()) };
                ui.label(RichText::new(format!("{} × {size}", ids.len())).strong().color(theme::WARN));
                ui.label(match cut_d {
                    Some(d) => format!("→ Ø{} {} pilot, drill or ream to size", u.fmt(*d), u.suffix()),
                    None => format!("→ {what}"),
                });
                if ui.small_button("Show").on_hover_text("Select them on the drawing").clicked() {
                    select = Some(ids.clone());
                }
                if !group.is_empty() && ui.small_button("Cut full size instead").on_hover_text(format!("Turn off the \"{group}\" group: these get a normal cut (plasma holes that small may come out rough or undersize)")).clicked() {
                    full_size = Some(group.clone());
                }
            });
        }
        if !groups.is_empty() {
            egui::CollapsingHeader::new(RichText::new("Hole size groups used").small()).show(ui, |ui| {
                for (name, action, feed, n) in &groups {
                    ui.label(RichText::new(format!("{name}: {n} hole(s) — {}{}", action.label(), if matches!(action, sheetforge_core::cam::HoleAction::Mark | sheetforge_core::cam::HoleAction::Skip) { String::new() } else { format!(", {feed:.0}% feed") })).small());
                }
            });
        }
        ui.horizontal(|ui| {
            if ui.button("OK").clicked() {
                close = true;
            }
            if ui.button("Edit hole groups").on_hover_text("Choose how each size of hole is cut (Operations tab)").clicked() {
                edit_groups = true;
                close = true;
            }
        });
    });
    if let Some(ids) = select {
        app.sel = ids;
    }
    if let Some(g) = full_size {
        app.checkpoint();
        let mut n = 0;
        for op in &mut app.doc.operations {
            for r in op.hole_rules.iter_mut().filter(|r| r.name == g) {
                r.enabled = false;
                n += 1;
            }
        }
        if n > 0 {
            app.status(format!("\"{g}\" turned off: those holes get a normal cut (Undo to bring it back)"));
        }
    }
    if edit_groups {
        app.left_tab = crate::app::LeftTab::Operations;
        app.show_left = true;
        app.selected_op = adjusted.first().map(|a| a.op).or(Some(0));
        app.dialogs.scroll_to_groups = true;
    }
    if close {
        app.dialogs.adjust_open = false;
        app.dialogs.adjust_ack = key;
    }
}

fn corner_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.corner_open;
    let u = app.doc.units;
    let mut action: Option<&str> = None;
    egui::Window::new("Corners & cleanup").open(&mut open).default_width(280.0).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("Radius / size");
            len_edit(ui, "", &mut app.dialogs.corner_r, u);
        });
        ui.horizontal(|ui| {
            if ui.button("Fillet corners").clicked() {
                action = Some("fillet");
            }
            if ui.button("Chamfer corners").clicked() {
                action = Some("chamfer");
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Tolerance");
            len_edit(ui, "", &mut app.dialogs.simplify_tol, u);
        });
        if ui.button("Simplify (re-fit arcs)").on_hover_text("Turns thousands of tiny segments from traced or downloaded art into smooth arcs — smaller G-code, smoother motion").clicked() {
            action = Some("simplify");
        }
        if app.sel.is_empty() {
            ui.label(RichText::new("Select shapes first").color(theme::WARN).small());
        }
    });
    app.dialogs.corner_open = open;
    match action {
        Some("fillet") => app.fillet_selection(app.dialogs.corner_r, false),
        Some("chamfer") => app.fillet_selection(app.dialogs.corner_r, true),
        Some("simplify") => app.simplify_selection(app.dialogs.simplify_tol),
        _ => {}
    }
}

fn script_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.script_open;
    let mut run = false;
    egui::Window::new("Script (generative art)").open(&mut open).default_size([560.0, 520.0]).show(ctx, |ui| {
        let d = &mut app.dialogs;
        ui.horizontal(|ui| {
            ui.label("Examples");
            egui::ComboBox::from_id_salt("script_ex").selected_text("Load…").show_ui(ui, |ui| {
                for (name, src) in sheetforge_core::script::EXAMPLES {
                    if ui.button(*name).clicked() {
                        d.script_src = src.to_string();
                    }
                }
            });
            ui.checkbox(&mut d.script_replace, "Replace last run");
            if ui.add(egui::Button::new(RichText::new("▶ Run").strong())).on_hover_text("Ctrl+Enter").clicked() {
                run = true;
            }
        });
        ui.label(
            RichText::new("circle(x,y,d) rect(x,y,w,h) rrect(x,y,w,h,r) line(x1,y1,x2,y2) polygon(x,y,r,n) star(x,y,r,n,ratio) slot(x1,y1,x2,y2,w) ellipse(x,y,rx,ry) arc(x,y,r,start°,sweep°) poly([[x,y],..],closed) text(\"..\",x,y,size) text_arc(\"..\",cx,cy,size,r) · sin cos sqrt abs pow rad deg rand() seed(n) print(..)")
                .small()
                .color(theme::TEXT_DIM),
        );
        if !d.script_msg.is_empty() {
            ui.label(RichText::new(&d.script_msg).color(if d.script_msg.starts_with("Error") { theme::ERR } else { theme::OK }));
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let r = ui.add(egui::TextEdit::multiline(&mut d.script_src).code_editor().desired_width(f32::INFINITY).desired_rows(24));
            if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command) {
                run = true;
            }
        });
    });
    app.dialogs.script_open = open;
    if run {
        app.ensure_fonts();
        let res = sheetforge_core::script::run(&app.dialogs.script_src, app.doc.units, app.fonts.as_deref());
        match res {
            Ok(out) => {
                app.checkpoint();
                if app.dialogs.script_replace
                    && let Some(g) = app.dialogs.script_last_group
                {
                    let old: Vec<Id> = app.doc.entities.iter().filter(|e| e.group == Some(g)).map(|e| e.id).collect();
                    app.doc.remove_entities(&old);
                }
                let layer = app.active_layer();
                let g = app.doc.add_group("Script");
                let mut ids = vec![];
                let n = out.contours.len();
                for c in out.contours {
                    let id = app.doc.add_entity(layer, vec![c], None);
                    app.doc.entity_mut(id).unwrap().group = Some(g);
                    ids.push(id);
                }
                app.dialogs.script_last_group = Some(g);
                app.sel = ids;
                let mut msg = format!("Made {n} shapes");
                if !out.log.is_empty() {
                    msg.push_str(&format!(" · {}", out.log.join(" | ")));
                }
                app.dialogs.script_msg = msg;
            }
            Err(e) => app.dialogs.script_msg = format!("Error: {e}"),
        }
    }
}

fn pattern_window(app: &mut App, ctx: &egui::Context) {
    use generators::PatternKind;
    let mut open = app.dialogs.pattern_open;
    if !open {
        return;
    }
    let u = app.doc.units;
    // The boundary: largest closed loop in the selection; holes: other loops inside it.
    let boundary = app
        .doc
        .entities
        .iter()
        .filter(|e| app.sel.contains(&e.id))
        .flat_map(|e| e.contours.iter())
        .filter(|c| c.closed)
        .max_by(|a, b| a.area().abs().total_cmp(&b.area().abs()))
        .cloned();
    let mut go = false;
    egui::Window::new("Pattern fill").open(&mut open).default_width(300.0).show(ctx, |ui| {
        let o = &mut app.dialogs.pattern;
        ui.label(RichText::new("Fills the selected shape with holes — speaker grilles, lightening holes, perforated art. Keeps a web from every edge and existing hole.").small().color(theme::TEXT_DIM));
        ui.horizontal_wrapped(|ui| {
            for (k, n) in [(PatternKind::Circle, "Circles"), (PatternKind::Hexagon, "Hexagons"), (PatternKind::Square, "Squares"), (PatternKind::Diamond, "Diamonds"), (PatternKind::Slot, "Slots")] {
                ui.selectable_value(&mut o.kind, k, n);
            }
        });
        egui::Grid::new("pat").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Hole size");
            len_edit(ui, "", &mut o.size, u);
            ui.end_row();
            ui.label("Spacing (c-c)");
            len_edit(ui, "", &mut o.pitch, u);
            ui.end_row();
            ui.label("Edge margin");
            len_edit(ui, "", &mut o.margin, u);
            ui.end_row();
            ui.label("Honeycomb");
            ui.checkbox(&mut o.stagger, "Offset alternate rows");
            ui.end_row();
            ui.label("Angle");
            ui.add(egui::DragValue::new(&mut o.angle).speed(1.0).suffix("°"));
            ui.end_row();
        });
        if o.pitch < o.size + 0.03 * 25.4 {
            ui.label(RichText::new("Spacing is tighter than size + a minimal web — the webs will burn away.").color(theme::WARN).small());
        }
        match &boundary {
            Some(b) => {
                let bb = b.bbox();
                let holes: Vec<Contour> = app.doc.entities.iter().flat_map(|e| e.contours.iter()).filter(|c| c.closed && *c != b && bb.contains_box(&c.bbox())).cloned().collect();
                let n = generators::pattern_fill(b, &holes, o).len();
                ui.label(format!("{n} holes will be added"));
                if ui.add_enabled(n > 0, egui::Button::new(RichText::new("Fill").strong())).clicked() {
                    go = true;
                }
            }
            None => {
                ui.label(RichText::new("Select a closed shape to fill").color(theme::WARN));
            }
        }
    });
    app.dialogs.pattern_open = open;
    if go && let Some(b) = boundary {
        let bb = b.bbox();
        let holes: Vec<Contour> = app.doc.entities.iter().flat_map(|e| e.contours.iter()).filter(|c| c.closed && **c != b && bb.contains_box(&c.bbox())).cloned().collect();
        let cs = generators::pattern_fill(&b, &holes, &app.dialogs.pattern);
        app.checkpoint();
        let layer = app.active_layer();
        let n = cs.len();
        let id = app.doc.add_entity(layer, cs, None);
        app.sel.push(id);
        app.status(format!("Added {n} pattern holes"));
    }
}

fn plate_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.plate_open;
    let u = app.doc.units;
    let mut go = false;
    egui::Window::new("Backing plate").open(&mut open).default_width(300.0).show(ctx, |ui| {
        ui.label(RichText::new("Wraps the selected art in one solid outline: letters become a connected sign, a silhouette gets a border.").small().color(theme::TEXT_DIM));
        ui.horizontal(|ui| {
            ui.label("Margin");
            len_edit(ui, "", &mut app.dialogs.plate_dist, u);
        });
        ui.checkbox(&mut app.dialogs.plate_layer, "Put the plate on its own layer");
        if ui.button("Make plate").clicked() {
            go = true;
        }
    });
    app.dialogs.plate_open = open;
    if go && !app.sel.is_empty() {
        let cs: Vec<Contour> = app.doc.entities.iter().filter(|e| app.sel.contains(&e.id)).flat_map(|e| e.contours.clone()).collect();
        let out = generators::outline(&cs, app.dialogs.plate_dist, true);
        if out.is_empty() {
            app.error("Select closed shapes first".into());
            return;
        }
        app.checkpoint();
        let layer = if app.dialogs.plate_layer { app.doc.layer_named("Plate") } else { app.active_layer() };
        let mut ids = app.sel.clone();
        for c in out {
            ids.push(app.doc.add_entity(layer, vec![c], None));
        }
        app.sel = ids;
        app.status("Backing plate added".into());
    }
}

fn kerf_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.kerf_open;
    let u = app.doc.units;
    let mut place = false;
    let mut apply: Option<f64> = None;
    // The operation that cuts the parts out (not an etch).
    let target = app.doc.operations.iter().position(|o| o.enabled && o.side != sheetforge_core::cam::CutSide::OnLine).or(if app.doc.operations.is_empty() { None } else { Some(0) });
    let target_name = target.map(|i| app.doc.operations[i].name.clone()).unwrap_or_default();
    egui::Window::new("Kerf wizard").open(&mut open).default_width(340.0).show(ctx, |ui| {
        let d = &mut app.dialogs;
        let cur_kerf = target.map(|i| app.doc.operations[i].tool.kerf).unwrap_or(1.5);
        if d.kerf_used == 0.0 {
            d.kerf_used = cur_kerf;
        }
        ui.label(RichText::new("1. Place the test coupon and cut it with your normal settings.").strong());
        egui::Grid::new("kw1").num_columns(2).show(ui, |ui| {
            ui.label("Square");
            len_edit(ui, "", &mut d.kerf_square, u);
            ui.end_row();
            ui.label("Hole");
            len_edit(ui, "", &mut d.kerf_hole, u);
            ui.end_row();
        });
        if ui.button("Place test coupon").clicked() {
            place = true;
        }
        ui.add_space(6.0);
        ui.label(RichText::new("2. Measure the cut part with calipers.").strong());
        egui::Grid::new("kw2").num_columns(2).show(ui, |ui| {
            ui.label("Kerf used for the cut");
            len_edit(ui, "", &mut d.kerf_used, u);
            ui.end_row();
            ui.label("Measured square");
            len_edit(ui, "", &mut d.kerf_meas_square, u);
            ui.end_row();
            ui.label("Measured hole");
            len_edit(ui, "", &mut d.kerf_meas_hole, u);
            ui.end_row();
        });
        // Outer grows by (used - actual); hole shrinks by (used - actual).
        let from_outer = d.kerf_used - (d.kerf_meas_square - d.kerf_square);
        let from_hole = d.kerf_used - (d.kerf_hole - d.kerf_meas_hole);
        let k = ((from_outer + from_hole) / 2.0).max(0.0);
        ui.add_space(6.0);
        ui.label(RichText::new(format!("3. Real kerf ≈ {} {}", u.fmt(k), u.suffix())).strong().color(theme::ACCENT));
        ui.label(RichText::new(format!("(outside says {}, hole says {})", u.fmt(from_outer), u.fmt(from_hole))).small().color(theme::TEXT_DIM));
        // Readings way off the test part are a units mix-up or a typo, not a kerf.
        let off = |meas: f64, want: f64| want > 0.0 && ((meas - want) / want).abs() > 0.2;
        let silly = off(d.kerf_meas_square, d.kerf_square) || off(d.kerf_meas_hole, d.kerf_hole) || !(0.25..=5.0).contains(&k);
        if silly {
            ui.label(RichText::new(format!("Those readings are far off the {} {} test part (or give an impossible kerf). Measured in the other units ({})?", u.fmt(d.kerf_square), u.suffix(), if u == Units::Inch { "mm" } else { "inches" })).small().color(theme::ERR));
        } else if (from_outer - from_hole).abs() > 0.01 * 25.4 {
            ui.label(RichText::new("The two disagree a lot: check for bevel/taper (cut height, speed) before trusting this number.").small().color(theme::WARN));
        }
        if target.is_some() && ui.add_enabled(!silly, egui::Button::new(format!("Use this kerf for \"{target_name}\""))).clicked() {
            apply = Some(k);
        }
    });
    app.dialogs.kerf_open = open;
    if place {
        let mut p = Params(vec![]);
        p.set("square", app.dialogs.kerf_square);
        p.set("hole diameter", app.dialogs.kerf_hole);
        p.set("count", 1.0);
        let cs = generators::generate("Kerf test", &p, v2(0.5 * 25.4, 0.5 * 25.4));
        app.checkpoint();
        let layer = app.active_layer();
        let g = app.doc.add_group("Kerf test");
        let mut ids = vec![];
        for c in cs {
            let id = app.doc.add_entity(layer, vec![c], None);
            app.doc.entity_mut(id).unwrap().group = Some(g);
            ids.push(id);
        }
        app.sel = ids;
        app.dialogs.kerf_meas_square = app.dialogs.kerf_square;
        app.dialogs.kerf_meas_hole = app.dialogs.kerf_hole;
    }
    if let Some(k) = apply
        && let Some(i) = target
    {
        app.checkpoint();
        let op = &mut app.doc.operations[i];
        op.tool.kerf = k;
        app.dialogs.kerf_used = k;
        app.status_msg = (format!("Kerf set to {} {}", u.fmt(k), u.suffix()), app.time);
    }
}

fn gcode_window(app: &mut App, ctx: &egui::Context) {
    // Keep the posted program in sync with the drawing, the machine and its post (safe Z,
    // probing, an edited template all change the program without changing the toolpath).
    if app.dialogs.gcode_open && !app.dialogs.gcode_external {
        app.refresh_toolpath();
        let m = app.machine();
        let key = (app.tp_gen, m.clone(), app.post_for(&m).cloned());
        if app.dialogs.gcode_key.as_ref() != Some(&key) || app.dialogs.gcode_gen == 0 {
            app.dialogs.gcode_gen = app.tp_gen.max(1);
            app.dialogs.gcode_text = match app.post_gcode() {
                Ok(g) => g,
                Err(e) => format!("(no program: {e})"),
            };
            app.dialogs.gcode_key = Some(key);
        }
    }
    let mut open = app.dialogs.gcode_open;
    egui::Window::new(if app.dialogs.gcode_external { "G-code preview (external file)" } else { "G-code" })
        .open(&mut open)
        .default_size([520.0, 560.0])
        .show(ctx, |ui| {
            let text = &app.dialogs.gcode_text;
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} lines · {:.1} KB", text.lines().count(), text.len() as f64 / 1024.0)).color(theme::TEXT_DIM));
                if !app.dialogs.gcode_external {
                    let m = app.machine();
                    ui.label(RichText::new(format!("post: {}", m.post)).color(theme::TEXT_DIM));
                }
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(text.clone());
                }
            });
            if !app.dialogs.gcode_external {
                ui.horizontal(|ui| {
                    if ui.button("Save G-code file…").clicked() {
                        app.save_gcode_dialog();
                    }
                    if ui.button("Save dry run…").on_hover_text("Same program with the torch and THC disabled — prove out motion and probing safely").clicked() {
                        app.save_dry_run_dialog();
                    }
                });
            }
            ui.separator();
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                let mut t = app.dialogs.gcode_text.as_str();
                ui.add(egui::TextEdit::multiline(&mut t).code_editor().desired_width(f32::INFINITY));
            });
        });
    app.dialogs.gcode_open = open;
}

fn trace_window(app: &mut App, ctx: &egui::Context) {
    use sheetforge_core::raster::{TraceMode, TraceQuality};
    let Some(st) = &mut app.dialogs.trace else { return };
    let mut open = true;
    let mut add: Option<import::Imported> = None;
    let mut underlay = false;
    let u = app.doc.units;
    // Collect a finished background trace.
    if let Some((rx, _, ro)) = &st.job
        && let Ok(r) = rx.try_recv()
    {
        match r {
            Ok(imp) => {
                st.result = Some(imp);
                st.error = None;
            }
            Err(e) => st.error = Some(e),
        }
        st.dirty = st.ro != *ro;
        st.job = None;
    }
    if st.job.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    egui::Window::new("Image to paths").open(&mut open).default_size([640.0, 560.0]).show(ctx, |ui| {
        ui.label(RichText::new(st.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).small().color(theme::TEXT_DIM));
        if let Some(e) = &st.error {
            ui.label(RichText::new(e).color(theme::ERR));
        }
        let Some(img) = st.image.clone() else { return };
        if st.texture.is_none() {
            let size = [img.width() as usize, img.height() as usize];
            let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
            st.texture = Some(ui.ctx().load_texture("trace", ci, egui::TextureOptions::LINEAR));
        }
        // Mode picker.
        ui.horizontal_wrapped(|ui| {
            let modes = [
                (Some(TraceMode::Outline), "Outline", "Filled shapes (what plasma cuts out)"),
                (Some(TraceMode::Posterize), "Posterize", "Several darkness levels, one layer each — stacked multi-layer art"),
                (Some(TraceMode::Centerline), "Centerline", "Single lines down the middle of strokes — etching line art"),
                (Some(TraceMode::Edges), "Edges", "Outlines of what's in a photo (edge detection)"),
                (None, "Halftone", "Round holes sized by darkness — photos"),
            ];
            for (m, label, tip) in modes {
                let sel = match m {
                    Some(m) => !st.halftone && st.ro.mode == m,
                    None => st.halftone,
                };
                if ui.selectable_label(sel, label).on_hover_text(tip).clicked() && !sel {
                    match m {
                        Some(m) => {
                            st.halftone = false;
                            st.ro.mode = m;
                            if m == TraceMode::Centerline || m == TraceMode::Edges {
                                st.ro.smooth = st.ro.smooth.max(0.15);
                            }
                        }
                        None => st.halftone = true,
                    }
                    st.result = None;
                    st.dirty = true;
                }
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(250.0);
                let mut changed = false;
                if st.halftone {
                    let o = &mut st.ht;
                    egui::Grid::new("ht").num_columns(2).show(ui, |ui| {
                        ui.label("Width");
                        changed |= len_edit(ui, "", &mut o.width_mm, u).changed();
                        ui.end_row();
                        ui.label("Spacing");
                        changed |= len_edit(ui, "", &mut o.pitch, u).changed();
                        ui.end_row();
                        ui.label("Max hole");
                        changed |= len_edit(ui, "", &mut o.max_d, u).changed();
                        ui.end_row();
                        ui.label("Min hole");
                        changed |= len_edit(ui, "", &mut o.min_d, u).changed();
                        ui.end_row();
                        ui.label("Contrast");
                        changed |= ui.add(egui::Slider::new(&mut o.gamma, 0.3..=3.0)).changed();
                        ui.end_row();
                        ui.label("Border");
                        changed |= len_edit(ui, "", &mut o.border, u).changed();
                        ui.end_row();
                    });
                    changed |= ui.checkbox(&mut o.invert, "Invert (light = holes)").changed();
                    changed |= ui.checkbox(&mut o.stagger, "Honeycomb rows").changed();
                    if o.max_d > o.pitch - 0.03 * 25.4 {
                        ui.label(RichText::new("Max hole leaves almost no web between dots.").color(theme::WARN).small());
                    }
                    if changed || st.result.is_none() {
                        st.result = Some(import::halftone(&img, &st.ht));
                        st.dirty = false;
                    }
                } else {
                    let o = &mut st.ro;
                    ui.horizontal(|ui| {
                        ui.label("Quality");
                        for (q, n, tip) in [
                            (TraceQuality::Fast, "Fast", "As is — quick look"),
                            (TraceQuality::Fine, "Fine", "2× upscale + smoothing (slower, smoother)"),
                            (TraceQuality::Max, "Max", "3× upscale + more smoothing (slowest, smoothest curves)"),
                        ] {
                            changed |= ui.selectable_value(&mut o.quality, q, n).on_hover_text(tip).changed();
                        }
                    });
                    egui::Grid::new("tr").num_columns(2).show(ui, |ui| {
                        if o.mode == TraceMode::Edges {
                            ui.label("Edge sensitivity");
                            changed |= ui.add(egui::Slider::new(&mut o.edge, 1..=100)).changed();
                            ui.end_row();
                        } else if o.mode == TraceMode::Posterize {
                            ui.label("Levels");
                            changed |= ui.add(egui::Slider::new(&mut o.levels, 2..=6)).changed();
                            ui.end_row();
                        } else {
                            ui.label("Threshold");
                            changed |= ui.add(egui::Slider::new(&mut o.threshold, 1..=254)).changed();
                            ui.end_row();
                        }
                        ui.label("Ignore specks under");
                        changed |= ui.add(egui::Slider::new(&mut o.speckle, 1..=100).suffix(" px")).changed();
                        ui.end_row();
                        if matches!(o.mode, TraceMode::Outline | TraceMode::Posterize) {
                            ui.label("Corner smoothness");
                            changed |= ui.add(egui::Slider::new(&mut o.corner, 10..=180).suffix("°")).changed();
                            ui.end_row();
                        }
                        ui.label("Path smoothing");
                        changed |= len_edit(ui, "", &mut o.smooth, u).on_hover_text("Re-fit tolerance: bigger = smoother paths and shorter G-code").changed();
                        ui.end_row();
                        if o.fit_width {
                            ui.label("Artwork width").on_hover_text("Width of the traced shapes themselves, not the whole picture");
                        } else {
                            ui.label("Picture width").on_hover_text("Width of the whole (straightened) picture: the paper. Shapes keep their true size.");
                        }
                        changed |= len_edit(ui, "", &mut o.width_mm, u).changed();
                        ui.end_row();
                    });
                    if o.mode == TraceMode::Outline {
                        changed |= ui.checkbox(&mut o.adaptive, "Adaptive (uneven lighting)").changed();
                        changed |= ui
                            .checkbox(&mut o.main_only, "Main piece only")
                            .on_hover_text("Keep the biggest piece and its holes. Drops background specks (wall texture, shadows) and islands that would fall out when cut. Best for photos of finished metal art.")
                            .changed();
                    }
                    changed |= ui.checkbox(&mut o.invert, "Invert (light parts are metal)").changed();
                    let size = st.result.as_ref().map(|r| r.layers.iter().flat_map(|l| l.1.iter()).fold(sheetforge_core::geom::BBox::EMPTY, |b, c| b.union(&c.bbox())));
                    match size {
                        Some(bb) if !bb.is_empty() => {
                            ui.label(RichText::new(format!("Comes out {} × {} {}", u.fmt(bb.w()), u.fmt(bb.h()), u.suffix())).color(theme::TEXT_DIM));
                        }
                        _ => {}
                    }
                    if changed {
                        st.dirty = true;
                    }
                    // Fast quality re-traces as you move sliders; Fine/Max wait for the button.
                    let auto = o.quality == TraceQuality::Fast && st.dirty;
                    let busy = st.job.is_some();
                    ui.horizontal(|ui| {
                        let go = ui.add_enabled(!busy, egui::Button::new(RichText::new(if st.result.is_none() { "Trace" } else { "Re-trace" }).strong())).clicked();
                        if (go || auto || st.result.is_none()) && !busy && (st.dirty || go) {
                            let (tx, rx) = std::sync::mpsc::channel();
                            let ro = st.ro;
                            let im = img.clone();
                            let c = ui.ctx().clone();
                            crate::files::spawn(move || {
                                let _ = tx.send(sheetforge_core::raster::trace(&im, &ro));
                                c.request_repaint();
                            });
                            st.job = Some((rx, web_time::Instant::now(), ro));
                            st.dirty = false;
                        }
                        if let Some((_, t0, _)) = &st.job {
                            ui.spinner();
                            ui.label(format!("Tracing… {:.1}s", t0.elapsed().as_secs_f32()));
                        }
                    });
                    if st.dirty && st.result.is_some() && st.job.is_none() {
                        ui.label(RichText::new("Settings changed — press Re-trace").color(theme::WARN).small());
                    }
                }
                if let Some(r) = &st.result {
                    let n = r.count();
                    let layers = r.layers.len();
                    ui.label(format!("{n} paths{}", if layers > 1 { format!(" on {layers} layers") } else { String::new() }));
                    for w in r.warnings.iter().skip(1) {
                        ui.label(RichText::new(w).small().color(theme::WARN));
                    }
                    if ui.add_enabled(st.job.is_none(), egui::Button::new(RichText::new("Add to drawing").strong())).clicked() {
                        add = st.result.take();
                    }
                }
                ui.separator();
                if ui.button("Use as reference image").on_hover_text("Put the picture behind the drawing (no tracing) and trace it by hand with Line, Spline or Sketch").clicked() {
                    underlay = true;
                }
            });
            ui.vertical(|ui| {
                if st.straighten.is_some() {
                    straighten_ui(ui, st, &img, u);
                    return;
                }
                let avail = egui::vec2(340.0, 340.0);
                let (rect, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
                ui.painter().rect_filled(rect, 4.0, egui::Color32::WHITE);
                let aspect = img.height() as f32 / img.width() as f32;
                let (w, h) = if aspect > 1.0 { (rect.height() / aspect, rect.height()) } else { (rect.width(), rect.width() * aspect) };
                let r = egui::Rect::from_center_size(rect.center(), egui::vec2(w, h));
                if let Some(tex) = &st.texture {
                    ui.painter().image(tex.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::from_white_alpha(70));
                }
                if let Some(res) = &st.result {
                    // Traced paths are scaled to the artwork; the picture's size in mm comes back with them.
                    let wmm = res.image_mm.map(|s| s.x).unwrap_or(if st.halftone { st.ht.width_mm } else { st.ro.width_mm });
                    let full_h = res.image_mm.map(|s| s.y).unwrap_or(wmm * aspect as f64);
                    let sx = w as f64 / wmm;
                    let colors = [theme::ORANGE, theme::BLUE, theme::OK, theme::PURPLE, theme::WARN, theme::ERR];
                    for (li, (_, cs)) in res.layers.iter().enumerate() {
                        for c in cs {
                            let pts: Vec<egui::Pos2> = c.flatten(0.3).iter().map(|p| egui::pos2(r.min.x + (p.x * sx) as f32, r.min.y + ((full_h - p.y) * sx) as f32)).collect();
                            ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(1.2, colors[li % colors.len()])));
                        }
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button("Straighten photo…").on_hover_text("Drawing photographed on a sheet of paper at an angle? Pick the paper's corners to flatten it, and it traces at true size").clicked() {
                        st.straighten = Some(Straighten::new(&img));
                    }
                    if let Some((name, _)) = &st.straightened {
                        ui.label(RichText::new(format!("Straightened to {name}: true size")).small().color(theme::OK));
                    } else if st.paper_hint {
                        ui.label(RichText::new("Looks like a photo of paper: straighten it to trace at true size").small().color(theme::WARN));
                    }
                });
            });
        });
    });
    if underlay {
        let wmm = app.dialogs.trace.as_ref().map(|t| if t.halftone { t.ht.width_mm } else { t.ro.width_mm }).unwrap_or(300.0);
        let path = app.dialogs.trace.as_ref().map(|t| t.path.display().to_string()).unwrap_or_default();
        app.checkpoint();
        app.underlay_failed = None;
        app.doc.underlay = Some(sheetforge_core::doc::Underlay { path, pos: v2(12.7, 12.7), width: wmm, opacity: 0.5, visible: true });
        app.dialogs.trace = None;
        app.status("Reference image placed — trace over it with Line, Spline or a sketch (set it up under Sheet & machine)".into());
        app.zoom_extents();
        return;
    }
    if let Some(imp) = add {
        let name = app.dialogs.trace.as_ref().and_then(|t| t.path.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let n = app.add_imported(imp, &name, true);
        app.status(format!("Added {n} traced paths"));
        app.dialogs.trace = None;
        return;
    }
    if !open {
        app.dialogs.trace = None;
    }
}

/// Corner picking for a photo of a drawing on paper, then the flattening warp.
fn straighten_ui(ui: &mut egui::Ui, st: &mut TraceState, img: &std::sync::Arc<image::RgbaImage>, u: sheetforge_core::Units) {
    use sheetforge_core::raster;
    let Some(sg) = &mut st.straighten else { return };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(340.0, 340.0), egui::Sense::click_and_drag());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, egui::Color32::from_gray(30));
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let k = (rect.width() / iw).min(rect.height() / ih);
    let r = egui::Rect::from_center_size(rect.center(), egui::vec2(iw * k, ih * k));
    if let Some(tex) = &st.texture {
        p.image(tex.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
    }
    let to_s = |q: V2| egui::pos2(r.min.x + q.x as f32 * k, r.min.y + q.y as f32 * k);
    let to_i = |q: egui::Pos2| v2(((q.x - r.min.x) / k).clamp(0.0, iw) as f64, ((q.y - r.min.y) / k).clamp(0.0, ih) as f64);
    // Pick / drag corners.
    if let Some(m) = resp.interact_pointer_pos() {
        if resp.drag_started() || resp.clicked() {
            let near = sg.corners.iter().enumerate().map(|(i, c)| (i, to_s(*c).distance(m))).filter(|(_, d)| *d < 14.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i);
            sg.drag = near;
            if near.is_none() && sg.corners.len() < 4 && resp.clicked() {
                sg.corners.push(to_i(m));
            }
        }
        if let Some(i) = sg.drag
            && resp.dragged()
        {
            sg.corners[i] = to_i(m);
        }
    }
    if resp.drag_stopped() {
        sg.drag = None;
    }
    // Draw the quad.
    let ordered = raster::order_corners(&sg.corners);
    if let Some(q) = ordered {
        let pts: Vec<egui::Pos2> = q.iter().map(|c| to_s(*c)).collect();
        p.add(egui::Shape::convex_polygon(pts.clone(), egui::Color32::from_rgba_unmultiplied(136, 192, 208, 40), egui::Stroke::NONE));
        for i in 0..4 {
            p.line_segment([pts[i], pts[(i + 1) % 4]], egui::Stroke::new(2.0, theme::ACCENT));
        }
    }
    for (i, c) in sg.corners.iter().enumerate() {
        let s = to_s(*c);
        p.circle(s, 7.0, egui::Color32::from_rgba_unmultiplied(0, 0, 0, 120), egui::Stroke::new(2.0, if sg.drag == Some(i) { theme::WARN } else { theme::ACCENT }));
        p.circle_filled(s, 2.0, theme::ACCENT);
    }
    if let Some(n) = &sg.note {
        ui.label(RichText::new(n).small().color(theme::TEXT_DIM));
    }
    let mut apply = false;
    let mut cancel = false;
    egui::Grid::new("straighten").num_columns(2).show(ui, |ui| {
        ui.label("Paper");
        egui::ComboBox::from_id_salt("paper").selected_text(PAPERS[sg.paper].0).show_ui(ui, |ui| {
            for (i, (name, _, _)) in PAPERS.iter().enumerate() {
                ui.selectable_value(&mut sg.paper, i, *name);
            }
        });
        ui.end_row();
        if PAPERS[sg.paper].1 <= 0.0 {
            ui.label("Size");
            ui.horizontal(|ui| {
                len_edit(ui, "W", &mut sg.custom.0, u);
                len_edit(ui, "H", &mut sg.custom.1, u);
            });
            ui.end_row();
        }
    });
    ui.horizontal(|ui| {
        if ui.button("Find paper").on_hover_text("Look for the biggest bright sheet in the photo").clicked() {
            match raster::find_paper(img) {
                Some(c) => {
                    sg.corners = c.to_vec();
                    sg.note = Some("Found the paper. Drag a corner to fix it, then Straighten.".into());
                }
                None => sg.note = Some("Couldn't see a sheet of paper — click its four corners.".into()),
            }
        }
        if ui.button("Clear").clicked() {
            sg.corners.clear();
            sg.note = Some("Click the paper's four corners.".into());
        }
        apply = ui.add_enabled(ordered.is_some(), egui::Button::new(RichText::new("Straighten").strong())).clicked();
        cancel = ui.button("Cancel").clicked();
    });
    if cancel {
        st.straighten = None;
        return;
    }
    if apply && let Some(q) = ordered {
        let (pw, ph) = sg.paper_mm(img);
        let (ow, oh) = raster::straightened_size(&q, (pw, ph));
        match raster::warp_perspective(img, q, ow, oh) {
            Ok(flat) => {
                let name = if PAPERS[sg.paper].1 > 0.0 { PAPERS[sg.paper].0.split(" (").next().unwrap_or("paper").to_string() } else { format!("{} × {}", u.fmt(pw), u.fmt(ph)) };
                // Keep a copy, so "Use as reference image" shows the flat picture too.
                let dir = crate::app::config_dir().join("straightened");
                let stem = st.path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "photo".into());
                let out = dir.join(format!("{}-straightened.png", stem.trim_end_matches("-straightened")));
                if crate::files::WEB {
                    // No disk in a browser: keep it in memory under that name instead.
                    let mut png = std::io::Cursor::new(Vec::new());
                    if flat.write_to(&mut png, image::ImageFormat::Png).is_ok() {
                        let p = std::path::PathBuf::from("/upload").join(out.file_name().unwrap_or_default());
                        sheetforge_core::util::put_file(&p, png.into_inner());
                        st.path = p;
                    }
                } else if std::fs::create_dir_all(&dir).is_ok() && flat.save(&out).is_ok() {
                    st.path = out;
                }
                st.image = Some(std::sync::Arc::new(flat));
                st.texture = None;
                st.result = None;
                st.dirty = true;
                st.ro.fit_width = false;
                st.ro.width_mm = pw;
                st.ht.width_mm = pw;
                st.straightened = Some((name, pw));
                st.paper_hint = false;
                st.straighten = None;
            }
            Err(e) => sg.note = Some(e),
        }
    }
}

fn nest_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.nest_open;
    let u = app.doc.units;
    egui::Window::new("Nest parts").open(&mut open).default_width(300.0).show(ctx, |ui| {
        // What to nest and how many, first.
        let what = if app.sel.is_empty() { "everything on the drawing".to_string() } else { format!("the {} selected shape(s)", app.sel.len()) };
        ui.label(RichText::new(format!("Nests {what}. Each outline and everything inside it moves as one part.")).small().color(theme::TEXT_DIM));
        egui::Grid::new("nestqty").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("How many").on_hover_text("Total copies of the selection, including the one you drew");
            ui.horizontal(|ui| {
                ui.add_enabled(!app.dialogs.nest_fill, egui::DragValue::new(&mut app.dialogs.nest_copies).range(1..=500).suffix(" in total"));
                ui.checkbox(&mut app.dialogs.nest_fill, "As many as fit");
            });
            ui.end_row();
            ui.label("Sheets");
            ui.add_enabled(!app.dialogs.nest_fill, egui::DragValue::new(&mut app.dialogs.nest_sheets).range(1..=50).prefix("up to ")).on_hover_text("What doesn't fit goes onto the next sheet. Each sheet gets its own G-code file.");
            ui.end_row();
        });
        ui.add_space(4.0);
        let o = &mut app.dialogs.nest_opts;
        egui::CollapsingHeader::new("Spacing, rotation, accuracy").default_open(false).show(ui, |ui| {
        egui::Grid::new("nest").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Part spacing").on_hover_text("Metal left between parts (on top of the kerf)");
            len_edit(ui, "", &mut o.spacing, u);
            ui.end_row();
            ui.label("Sheet margin");
            len_edit(ui, "", &mut o.margin, u);
            ui.end_row();
            ui.label("Rotations");
            egui::ComboBox::from_id_salt("rot").selected_text(if o.rotation_step <= 0.0 { "None".to_string() } else { format!("every {}°", o.rotation_step) }).show_ui(ui, |ui| {
                ui.selectable_value(&mut o.rotation_step, 0.0, "None");
                ui.selectable_value(&mut o.rotation_step, 180.0, "0/180°");
                ui.selectable_value(&mut o.rotation_step, 90.0, "every 90°");
                ui.selectable_value(&mut o.rotation_step, 45.0, "every 45°");
                ui.selectable_value(&mut o.rotation_step, 15.0, "every 15° (slow)");
            });
            ui.end_row();
            ui.label("Accuracy");
            let mut cell = o.cell;
            egui::ComboBox::from_id_salt("cell").selected_text(if cell <= 0.0 { "Auto".into() } else { format!("{} {}", u.fmt(cell), u.suffix()) }).show_ui(ui, |ui| {
                ui.selectable_value(&mut cell, 0.0, "Auto");
                ui.selectable_value(&mut cell, 0.05 * 25.4, "Fine");
                ui.selectable_value(&mut cell, 0.1 * 25.4, "Medium");
                ui.selectable_value(&mut cell, 0.25 * 25.4, "Coarse (fast)");
            });
            o.cell = cell;
            ui.end_row();
            ui.label("Holes");
            ui.checkbox(&mut o.fill_holes, "Place small parts inside holes");
            ui.end_row();
            ui.label("Pack toward");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut o.gravity, nest::Gravity::Left, "Left").on_hover_text("Leftover is a clean strip on the right");
                ui.selectable_value(&mut o.gravity, nest::Gravity::Bottom, "Bottom").on_hover_text("Leftover is a clean strip along the top");
            });
            ui.end_row();
            ui.label("Effort");
            ui.checkbox(&mut o.thorough, "Try several part orders, keep the best");
            ui.end_row();
        });
        ui.label(RichText::new("Shapes you didn't select stay put and are nested around.").small().color(theme::TEXT_DIM));
        });
        let label = if app.dialogs.nest_fill {
            "Fill the sheet".to_string()
        } else if app.dialogs.nest_copies > 1 {
            format!("Nest {} copies", app.dialogs.nest_copies)
        } else {
            "Nest now".to_string()
        };
        if ui.add(egui::Button::new(RichText::new(label).strong())).clicked() {
            let ids: Vec<Id> = if app.sel.is_empty() { app.doc.entities.iter().map(|e| e.id).collect() } else { app.sel.clone() };
            let kerf = app.main_cut_op().map(|o| o.tool.kerf).unwrap_or(1.5);
            let t = web_time::Instant::now();
            app.checkpoint();
            let opts = app.dialogs.nest_opts;
            if app.dialogs.nest_sheets > 1 && !app.dialogs.nest_fill {
                let (r, all) = nest::nest_copies_sheets(&mut app.doc, &ids, kerf, &opts, app.dialogs.nest_copies, app.dialogs.nest_sheets);
                app.sel = if r.unplaced.is_empty() { all } else { r.unplaced.concat() };
                app.dialogs.nest_report = format!("{} · {:.2}s", r.summary(), t.elapsed().as_secs_f64());
            } else {
                let (res, all) = if app.dialogs.nest_copies > 1 || app.dialogs.nest_fill {
                    nest::nest_copies(&mut app.doc, &ids, kerf, &opts, app.dialogs.nest_copies, app.dialogs.nest_fill)
                } else {
                    let r = nest::nest(&app.doc, &ids, kerf, &opts);
                    for (ents, xf) in &r.placed {
                        app.doc.transform_entities(ents, xf, app.fonts.as_deref());
                    }
                    // What didn't fit goes beside the sheet, not on top of placed parts.
                    nest::park_unplaced(&mut app.doc, &r.unplaced);
                    (r, ids.clone())
                };
                app.sel = all;
                app.dialogs.nest_report = if res.unplaced.is_empty() {
                    format!("Placed {} part(s) · {:.0}% of the sheet used · {:.2}s", res.placed.len(), res.utilisation * 100.0, t.elapsed().as_secs_f64())
                } else {
                    format!(
                        "Placed {} part(s) · {:.0}% of the sheet used. {} didn't fit: they're below the sheet and selected. Delete them, or add a sheet and nest again (they can't be cut where they are).",
                        res.placed.len(),
                        res.utilisation * 100.0,
                        res.unplaced.len()
                    )
                };
                if !res.unplaced.is_empty() {
                    app.sel = res.unplaced.concat();
                }
            }
            // The copies exist now: pressing Nest again re-nests them, it doesn't multiply them.
            app.dialogs.nest_copies = 1;
            app.dialogs.nest_fill = false;
            let s = app.dialogs.nest_report.clone();
            app.status(s);
            app.zoom_extents();
        }
        if !app.dialogs.nest_report.is_empty() {
            ui.add(egui::Label::new(&app.dialogs.nest_report).wrap());
        }
        ui.separator();
        ui.label(RichText::new("Keep leftover").strong());
        ui.label(RichText::new("Saves what's left of a sheet to Parts ▸ Remnants so a later job can use it.").small().color(theme::TEXT_DIM));
        let n = app.doc.sheet_count.max(1);
        let id = egui::Id::NULL.with("remnant_sheet");
        let mut k: usize = ui.ctx().data_mut(|d| d.get_temp(id)).unwrap_or(0).min(n - 1);
        ui.horizontal(|ui| {
            if n > 1 {
                egui::ComboBox::from_id_salt("rsheet").width(80.0).selected_text(format!("Sheet {}", k + 1)).show_ui(ui, |ui| {
                    for i in 0..n {
                        ui.selectable_value(&mut k, i, format!("Sheet {}", i + 1));
                    }
                });
            }
            if ui.button("Strip").on_hover_text("The biggest clean rectangle on the right or top. Cut it off and put it on the rack.").clicked() {
                app.save_leftover(k, true);
            }
            if ui.button("Hug the parts").on_hover_text("A stepped outline around what was cut: keeps more metal. Put the sheet back on the table in the same spot to use it.").clicked() {
                app.save_leftover(k, false);
            }
        });
        ui.ctx().data_mut(|d| d.insert_temp(id, k));
    });
    app.dialogs.nest_open = open;
}

/// Look for problems that ruin plasma cuts.
/// The job check (shared with the API and the check before saving G-code), on a fresh toolpath.
pub fn design_check(app: &mut App) -> Vec<Finding> {
    app.refresh_toolpath();
    let tp = app.toolpath.clone().unwrap_or_default();
    let m = app.machine();
    let mut out = sheetforge_core::check::job_check(&app.doc, &tp, Some(&m), &app.lib.tools);
    if !app.lib.machines.iter().any(|x| x.name == app.doc.machine) {
        out.insert(0, Finding { level: Level::Warn, msg: format!("This job's machine \"{}\" isn't in your machine list: using \"{}\" and its post.", app.doc.machine, m.name), ids: vec![], fix: None });
    } else if !app.lib.posts.iter().any(|p| p.name == m.post) {
        out.insert(0, Finding { level: Level::Warn, msg: format!("The post \"{}\" for {} is missing: the first post in the list would be used.", m.post, m.name), ids: vec![], fix: None });
    }
    app.dialogs.check_gen = app.tp_gen;
    out
}

/// One row of check results: icon, text, Show me, and a fix button when there is one.
/// Returns (shapes to show, fix to apply).
fn finding_row(ui: &mut egui::Ui, f: &Finding) -> (Option<Vec<Id>>, Option<Fix>) {
    let (mut show, mut fix) = (None, None);
    ui.horizontal_wrapped(|ui| {
        let (icon, col) = match f.level {
            Level::Block => ("✖", theme::ERR),
            Level::Warn => ("⚠", theme::WARN),
            Level::Info => ("ℹ", theme::TEXT_DIM),
        };
        ui.label(RichText::new(icon).color(col).strong());
        ui.label(RichText::new(&f.msg).color(if f.level == Level::Info { theme::TEXT_DIM } else { theme::TEXT }));
        if !f.ids.is_empty() && ui.small_button("Show me").on_hover_text("Select these shapes").clicked() {
            show = Some(f.ids.clone());
        }
        if let Some(Fix::UseChart { tool, .. }) = &f.fix
            && ui.small_button(format!("Use {tool}")).on_hover_text("Switch the operation to this cut chart entry (amps, speed, kerf, heights)").clicked()
        {
            fix = f.fix.clone();
        }
    });
    (show, fix)
}

/// Apply a one-click fix from the checks.
pub fn apply_fix(app: &mut App, fix: &Fix) {
    match fix {
        Fix::UseChart { op, tool } => {
            if let Some(t) = app.lib.tools.iter().find(|t| &t.name == tool).cloned()
                && *op < app.doc.operations.len()
            {
                app.checkpoint();
                app.doc.operations[*op].tool = t.clone();
                app.status(format!("Cut chart → {} ({:.0} A, {:.0} {})", t.name, t.amps, app.doc.units.from_mm(t.feed), app.doc.units.feed_suffix()));
            }
        }
    }
}

fn check_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.check_open;
    if !open {
        return;
    }
    // Keep it current while it's open: re-check whenever the drawing's toolpath changes.
    app.refresh_toolpath();
    if app.dialogs.check_gen != app.tp_gen || app.dialogs.check_results.is_empty() {
        app.dialogs.check_results = design_check(app);
    }
    let mut select: Option<Vec<Id>> = None;
    let mut fix: Option<Fix> = None;
    let results = app.dialogs.check_results.clone();
    egui::Window::new("Design check").open(&mut open).default_width(420.0).show(ctx, |ui| {
        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            for f in &results {
                let (s, x) = finding_row(ui, f);
                if s.is_some() {
                    select = s;
                }
                if x.is_some() {
                    fix = x;
                }
            }
            if !results.iter().any(|f| f.level >= Level::Warn) {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("✔").color(theme::OK).strong());
                    ui.label("No problems found in the drawing. Still run a dry run or test on scrap before the real sheet.");
                });
            }
        });
        ui.label(RichText::new("Updates by itself as you edit.").small().color(theme::TEXT_DIM));
    });
    if let Some(f) = fix {
        apply_fix(app, &f);
    }
    if let Some(s) = select {
        app.sel = s;
        app.left_tab = crate::app::LeftTab::Objects;
    }
    app.dialogs.check_open = open;
}

/// "Before you save": the checks that stand between the drawing and a G-code file.
fn preflight_window(app: &mut App, ctx: &egui::Context) {
    let Some((dry, _)) = app.dialogs.preflight.as_ref().map(|p| (p.0, ())) else { return };
    // Fixes made from here re-check at once.
    app.refresh_toolpath();
    if app.dialogs.check_gen != app.tp_gen {
        let f = design_check(app);
        if let Some(p) = &mut app.dialogs.preflight {
            p.1 = f;
        }
    }
    let findings = app.dialogs.preflight.as_ref().map(|p| p.1.clone()).unwrap_or_default();
    let blocked = findings.iter().any(|f| f.level == Level::Block);
    let worries = findings.iter().any(|f| f.level >= Level::Warn);
    let (mut save, mut cancel) = (false, false);
    let mut select: Option<Vec<Id>> = None;
    let mut fix: Option<Fix> = None;
    egui::Modal::new(egui::Id::NULL.with("preflight")).show(ctx, |ui| {
        ui.set_max_width(520.0);
        ui.label(RichText::new(if blocked { "Fix this before cutting" } else if worries { "Before you save the G-code" } else { "Ready to save" }).size(17.0).strong());
        ui.add_space(4.0);
        ui.label(RichText::new(if blocked {
            "This program would be unsafe to run. Fix the red items (Show me selects the shapes):"
        } else if worries {
            "These look like mistakes. Check them, or save anyway if they're on purpose:"
        } else {
            "No problems left."
        }).color(theme::TEXT_DIM));
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for f in findings.iter().filter(|f| f.level >= Level::Warn) {
                let (s, x) = finding_row(ui, f);
                if s.is_some() {
                    select = s;
                }
                if x.is_some() {
                    fix = x;
                }
            }
            let info = findings.iter().filter(|f| f.level == Level::Info).count();
            if info > 0 {
                egui::CollapsingHeader::new(RichText::new(format!("{info} note(s)")).small()).show(ui, |ui| {
                    for f in findings.iter().filter(|f| f.level == Level::Info) {
                        let (s, _) = finding_row(ui, f);
                        if s.is_some() {
                    select = s;
                }
                    }
                });
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if !blocked {
                let label = if worries { "Save anyway" } else { "Save G-code" };
                if ui.button(RichText::new(label).strong()).clicked() {
                    save = true;
                }
            }
            if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            }
        });
        ui.label(RichText::new("Always test a new program on scrap first.").small().color(theme::TEXT_DIM));
    });
    if let Some(f) = fix {
        apply_fix(app, &f);
    }
    if let Some(s) = select {
        app.sel = s;
        app.left_tab = crate::app::LeftTab::Objects;
        app.dialogs.preflight = None;
        app.zoom_to_selection();
        return;
    }
    if cancel {
        app.dialogs.preflight = None;
    }
    if save {
        app.dialogs.preflight = None;
        app.save_gcode_now(dry);
    }
}

fn machine_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.machine_open;
    if !open {
        return;
    }
    let posts: Vec<String> = app.lib.posts.iter().map(|p| p.name.clone()).collect();
    // The job's machine, to follow it if it's renamed here.
    let job_name = app.doc.machine.clone();
    let job_idx = app.lib.machines.iter().position(|m| m.name == job_name);
    let n_before = app.lib.machines.len();
    egui::Window::new("Machines").open(&mut open).default_width(420.0).show(ctx, |ui| {
        let d = &mut app.dialogs;
        if d.machine_sel >= app.lib.machines.len() {
            d.machine_sel = 0;
        }
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("msel").width(260.0).selected_text(app.lib.machines.get(d.machine_sel).map(|m| m.name.clone()).unwrap_or_default()).show_ui(ui, |ui| {
                for (i, m) in app.lib.machines.iter().enumerate() {
                    ui.selectable_value(&mut d.machine_sel, i, &m.name);
                }
            });
            if ui.button("Duplicate").clicked() {
                let mut m = app.lib.machines[d.machine_sel].clone();
                m.name = format!("{} (copy)", m.name);
                app.lib.machines.push(m);
                d.machine_sel = app.lib.machines.len() - 1;
            }
            if app.lib.machines.len() > 1 {
                // Two clicks: the first one asks.
                let ask = egui::Id::NULL.with("machine_del_ask");
                let asking = ui.ctx().data(|m| m.get_temp::<usize>(ask)) == Some(d.machine_sel);
                if asking {
                    if ui.button(RichText::new("Really delete?").color(theme::WARN)).on_hover_text("This removes the machine from your list. It can't be undone.").clicked() {
                        app.lib.machines.remove(d.machine_sel);
                        d.machine_sel = 0;
                        ui.ctx().data_mut(|m| m.remove::<usize>(ask));
                    }
                } else if ui.button("Delete").clicked() {
                    ui.ctx().data_mut(|m| m.insert_temp(ask, d.machine_sel));
                }
            }
        });
        let Some(m) = app.lib.machines.get_mut(d.machine_sel) else { return };
        let u = m.units;
        egui::Grid::new("mach").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut m.name);
            ui.end_row();
            ui.label("Post-processor");
            egui::ComboBox::from_id_salt("mpost").width(220.0).selected_text(&m.post).show_ui(ui, |ui| {
                for p in &posts {
                    ui.selectable_value(&mut m.post, p.clone(), p);
                }
            });
            ui.end_row();
            ui.label("G-code units");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut m.units, Units::Inch, "inch");
                ui.selectable_value(&mut m.units, Units::Mm, "mm");
            });
            ui.end_row();
            ui.label("Cutting area X");
            len_edit(ui, "", &mut m.bed_w, u);
            ui.end_row();
            ui.label("Cutting area Y");
            len_edit(ui, "", &mut m.bed_h, u);
            ui.end_row();
            ui.label("Rapid speed");
            crate::app::feed_edit(ui, &mut m.rapid, u);
            ui.end_row();
            ui.label("Has Z / THC");
            ui.horizontal(|ui| {
                ui.checkbox(&mut m.has_z, "Z axis");
                ui.checkbox(&mut m.has_thc, "THC");
            });
            ui.end_row();
            ui.label("Safe Z");
            len_edit(ui, "", &mut m.safe_z, u);
            ui.end_row();
            ui.label("Probe: fast down");
            ui.horizontal(|ui| {
                len_edit(ui, "", &mut m.probe_fast_dist, u);
                crate::app::feed_edit(ui, &mut m.probe_fast_feed, u);
            });
            ui.end_row();
            ui.label("Probe: slow up");
            ui.horizontal(|ui| {
                len_edit(ui, "", &mut m.probe_slow_dist, u);
                crate::app::feed_edit(ui, &mut m.probe_slow_feed, u);
            });
            ui.end_row();
            ui.label("Switch offset");
            len_edit(ui, "", &mut m.switch_offset, u);
            ui.end_row();
            ui.label("IHS time (est.)");
            ui.add(egui::DragValue::new(&mut m.ihs_time).speed(0.1).suffix(" s"));
            ui.end_row();
        });
        ui.add_space(6.0);
        egui::CollapsingHeader::new(RichText::new("Digital twin (Simulate tab)").strong()).default_open(true).show(ui, |ui| {
            use sheetforge_core::library::{FrameStyle, TableModel, TorchHolder, TorchModel};
            let model = m.table_model();
            let (detailed, pro) = (model.is_some(), model == Some(TableModel::CrossFirePro));
            let t = &mut m.twin;
            if detailed {
                ui.checkbox(&mut t.detailed, "Detailed CrossFire PRO model").on_hover_text("Off: simple shapes with your own colours, sizes and slat spacing");
            }
            egui::Grid::new(("twincfg", detailed && t.detailed)).num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Table");
                egui::ComboBox::from_id_salt("twframe").width(250.0).selected_text(t.frame.label()).show_ui(ui, |ui| {
                    for f in FrameStyle::ALL {
                        ui.selectable_value(&mut t.frame, f, f.label());
                    }
                });
                ui.end_row();
                if detailed && t.detailed {
                    ui.label("Torch");
                    crate::twin::torch_menu(ui, "twtorch", 250.0, t);
                    ui.end_row();
                    ui.label("Extras");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut t.cable_tube, "Cable tube");
                        if pro {
                            ui.checkbox(&mut t.laptop_stand, "Laptop stand");
                        }
                        ui.checkbox(&mut t.water_tray, "Water");
                    });
                    ui.end_row();
                    return;
                }
                ui.label("Colours");
                ui.horizontal(|ui| {
                    ui.color_edit_button_srgb(&mut t.frame_color).on_hover_text("Frame");
                    ui.label(RichText::new("frame").small().color(theme::TEXT_DIM));
                    ui.color_edit_button_srgb(&mut t.gantry_color).on_hover_text("Gantry");
                    ui.label(RichText::new("gantry").small().color(theme::TEXT_DIM));
                });
                ui.end_row();
                ui.label("Torch holder");
                egui::ComboBox::from_id_salt("twholder").width(250.0).selected_text(t.holder.label()).show_ui(ui, |ui| {
                    for h in TorchHolder::ALL {
                        ui.selectable_value(&mut t.holder, h, h.label());
                    }
                });
                ui.end_row();
                ui.label("Torch");
                crate::twin::torch_menu(ui, "twtorch", 250.0, t);
                ui.end_row();
                ui.label("Torch size");
                ui.horizontal(|ui| {
                    let before = (t.torch_len, t.torch_dia, t.nozzle_len);
                    len_edit(ui, "L", &mut t.torch_len, u).on_hover_text("Body length");
                    len_edit(ui, "Ø", &mut t.torch_dia, u).on_hover_text("Body diameter");
                    len_edit(ui, "tip", &mut t.nozzle_len, u).on_hover_text("Nozzle and shield length");
                    if (t.torch_len, t.torch_dia, t.nozzle_len) != before {
                        t.torch = TorchModel::Custom;
                    }
                });
                ui.end_row();
                ui.label("Slats");
                ui.horizontal(|ui| {
                    len_edit(ui, "every", &mut t.slat_pitch, u);
                    ui.checkbox(&mut t.water_tray, "Water tray");
                });
                ui.end_row();
            });
            let note = if detailed && t.detailed {
                "For watching the program run, not for measuring your machine. The cutting area above picks the PRO or the PRO MAX."
            } else {
                "Shapes are approximate, for watching the program run. Sizes come from the cutting area above."
            };
            ui.label(RichText::new(note).small().color(theme::TEXT_DIM));
        });
        let name = m.name.clone();
        let (mut use_it, mut save) = (false, false);
        ui.horizontal(|ui| {
            use_it = ui.button("Use for this job").clicked();
            save = ui.button("Save library").clicked();
        });
        if use_it {
            app.doc.machine = name;
        }
        if save {
            d.post_msg = match app.lib.save() {
                Ok(_) => "Saved".into(),
                Err(e) => e,
            };
        }
        if !d.post_msg.is_empty() {
            ui.label(RichText::new(&d.post_msg).small().color(theme::TEXT_DIM));
        }
    });
    // The job's machine was renamed: keep the job on it (not silently on the first machine).
    if let Some(i) = job_idx {
        if app.lib.machines.len() == n_before {
            if let Some(m) = app.lib.machines.get(i)
                && m.name != job_name
                && app.doc.machine == job_name
            {
                app.doc.machine = m.name.clone();
            }
        } else if !app.lib.machines.iter().any(|m| m.name == app.doc.machine) {
            let first = app.machine().name;
            app.doc.machine = first.clone();
            app.status(format!("The job's machine was deleted: now using {first}"));
        }
    }
    app.dialogs.machine_open = open;
}

fn post_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.post_open;
    egui::Window::new("Post-processors").open(&mut open).default_size([620.0, 600.0]).show(ctx, |ui| {
        let d = &mut app.dialogs;
        if d.post_sel >= app.lib.posts.len() {
            d.post_sel = 0;
        }
        ui.horizontal(|ui| {
            let prev = d.post_sel;
            egui::ComboBox::from_id_salt("psel").width(260.0).selected_text(app.lib.posts.get(d.post_sel).map(|p| p.name.clone()).unwrap_or_default()).show_ui(ui, |ui| {
                for (i, p) in app.lib.posts.iter().enumerate() {
                    ui.selectable_value(&mut d.post_sel, i, &p.name);
                }
            });
            if prev != d.post_sel || d.post_text.is_empty() {
                d.post_text = app.lib.posts.get(d.post_sel).map(|p| p.to_toml()).unwrap_or_default();
            }
            if ui.button("Apply").clicked() {
                match sheetforge_core::post::Post::from_toml(&d.post_text) {
                    Ok(p) => {
                        let path = app.lib.save_post(&p);
                        if let Some(slot) = app.lib.posts.iter_mut().find(|x| x.name == p.name) {
                            *slot = p;
                        } else {
                            app.lib.posts.push(p);
                        }
                        d.post_msg = match path {
                            Ok(p) => format!("Saved to {}", p.display()),
                            Err(e) => format!("Applied (not saved: {e})"),
                        };
                    }
                    Err(e) => d.post_msg = format!("Error: {e}"),
                }
            }
            // A saved copy of a built-in post replaces it: offer the original back.
            let cur = app.lib.posts.get(d.post_sel).cloned();
            if let Some(cur) = cur
                && let Some(orig) = sheetforge_core::post::builtin_posts().into_iter().find(|b| b.name == cur.name)
                && orig != cur
                && ui.button("Restore built-in").on_hover_text("Put back the post that comes with SheetForge (your edited copy is removed)").clicked()
            {
                let fname: String = cur.name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
                let _ = std::fs::remove_file(crate::app::config_dir().join("posts").join(format!("{fname}.toml")));
                d.post_text = orig.to_toml();
                if let Some(slot) = app.lib.posts.get_mut(d.post_sel) {
                    *slot = orig;
                }
                d.post_msg = "Built-in post restored".into();
            }
        });
        ui.label(RichText::new("Templates: {x} {y} {i} {j} {F} {pierce_height} {cut_height} {pierce_delay} {plunge_rate} {safe_z} {program_speed}… · {?ihs}…{/ihs} keeps text when a flag is on · change `name` to save as a new post").small().color(theme::TEXT_DIM));
        if !d.post_msg.is_empty() {
            ui.label(RichText::new(&d.post_msg).color(if d.post_msg.starts_with("Error") { theme::ERR } else { theme::OK }));
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(&mut d.post_text).code_editor().desired_width(f32::INFINITY).desired_rows(30));
        });
    });
    app.dialogs.post_open = open;
}

fn tools_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.tools_open;
    let u = app.doc.units;
    egui::Window::new("Cut chart library").open(&mut open).default_size([640.0, 420.0]).show(ctx, |ui| {
        ui.label(RichText::new("Starting points for the PrimeWeld CUT60 and generic 45 A cutters. Tune them on scrap, then Save library. Names like \"CUT60 · Mild steel 14 ga\" let SheetForge match the sheet you pick.").small().color(theme::TEXT_DIM));
        let mut remove = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("tools").striped(true).num_columns(8).spacing([8.0, 4.0]).show(ui, |ui| {
                for h in ["Name", "Amps", "Kerf", "Feed", "Pierce H", "Delay", "Cut H", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (i, t) in app.lib.tools.iter_mut().enumerate() {
                    ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(240.0)).on_hover_text(t.name.clone());
                    ui.add(egui::DragValue::new(&mut t.amps).suffix("A"));
                    len_edit(ui, "", &mut t.kerf, u);
                    crate::app::feed_edit(ui, &mut t.feed, u);
                    len_edit(ui, "", &mut t.pierce_height, u);
                    ui.add(egui::DragValue::new(&mut t.pierce_delay).speed(0.01).suffix("s"));
                    len_edit(ui, "", &mut t.cut_height, u);
                    if ui.small_button("×").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(i) = remove {
            app.lib.tools.remove(i);
        }
        ui.horizontal(|ui| {
            if ui.button("Save library").clicked() {
                app.status_msg = (
                    match app.lib.save() {
                        Ok(_) => "Cut chart saved".into(),
                        Err(e) => format!("⚠ Couldn't save the cut chart: {e}"),
                    },
                    app.time,
                );
            }
            // Two clicks: this throws away every entry you've added or tuned.
            let ask = egui::Id::NULL.with("chart_reset_ask");
            if ui.ctx().data(|m| m.get_temp::<bool>(ask)).unwrap_or(false) {
                if ui.button(RichText::new("Really reset? Your own entries are lost").color(theme::WARN)).clicked() {
                    app.lib.tools = sheetforge_core::library::builtin_tools();
                    ui.ctx().data_mut(|m| m.remove::<bool>(ask));
                }
                if ui.button("Keep mine").clicked() {
                    ui.ctx().data_mut(|m| m.remove::<bool>(ask));
                }
            } else if ui.button("Reset to defaults").clicked() {
                ui.ctx().data_mut(|m| m.insert_temp(ask, true));
            }
        });
    });
    app.dialogs.tools_open = open;
}

fn array_window(app: &mut App, ctx: &egui::Context) {
    let main_kerf = app.main_cut_op().map(|o| o.tool.kerf).unwrap_or(1.5);
    let mut open = app.dialogs.array_open;
    let u = app.doc.units;
    let mut apply = false;
    let mut common_line = false;
    egui::Window::new("Array").open(&mut open).default_width(300.0).show(ctx, |ui| {
        let d = &mut app.dialogs;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut d.array_kind, ArrayKind::Grid, "Grid");
            ui.selectable_value(&mut d.array_kind, ArrayKind::Circular, "Circular");
        });
        egui::Grid::new("arr").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| match d.array_kind {
            ArrayKind::Grid => {
                ui.label("Columns");
                ui.add(egui::DragValue::new(&mut d.array_cols).range(1..=200));
                ui.end_row();
                ui.label("Rows");
                ui.add(egui::DragValue::new(&mut d.array_rows).range(1..=200));
                ui.end_row();
                ui.label("Gap X");
                len_edit(ui, "", &mut d.array_dx, u);
                ui.end_row();
                ui.label("Gap Y");
                len_edit(ui, "", &mut d.array_dy, u);
                ui.end_row();
            }
            ArrayKind::Circular => {
                ui.label("Count");
                ui.add(egui::DragValue::new(&mut d.array_count).range(2..=360));
                ui.end_row();
                ui.label("Total angle");
                ui.add(egui::DragValue::new(&mut d.array_angle).range(1.0..=360.0).suffix("°"));
                ui.end_row();
                ui.label("Centre X/Y");
                ui.horizontal(|ui| {
                    len_edit(ui, "", &mut d.array_center.x, u);
                    len_edit(ui, "", &mut d.array_center.y, u);
                });
                ui.end_row();
                ui.label("Rotate copies");
                ui.checkbox(&mut d.array_rotate, "");
                ui.end_row();
            }
        });
        if d.array_kind == ArrayKind::Grid {
            let kerf = main_kerf;
            if ui
                .small_button("Common-line (gap = kerf)")
                .on_hover_text("Butt the parts together one kerf apart and turn on common-line cutting, so each shared edge is cut once")
                .clicked()
            {
                d.array_dx = kerf;
                d.array_dy = kerf;
                common_line = true;
            }
        }
        if d.array_kind == ArrayKind::Circular && ui.small_button("Centre = sheet centre").clicked() {
            d.array_center = v2(app.doc.sheet.w / 2.0, app.doc.sheet.h / 2.0);
        }
        if ui.button("Create copies").clicked() {
            apply = true;
        }
    });
    app.dialogs.array_open = open;
    if common_line {
        app.checkpoint();
        for op in &mut app.doc.operations {
            if op.tabs == 0 {
                op.common_line = true;
            }
        }
    }
    if apply && !app.sel.is_empty() {
        let d = &app.dialogs;
        let bb = app.doc.bbox_of(&app.sel);
        let src = app.sel.clone();
        let mut xfs = vec![];
        match d.array_kind {
            ArrayKind::Grid => {
                for r in 0..d.array_rows {
                    for c in 0..d.array_cols {
                        if r == 0 && c == 0 {
                            continue;
                        }
                        xfs.push(Xform::translate(v2(c as f64 * (bb.w() + d.array_dx), r as f64 * (bb.h() + d.array_dy))));
                    }
                }
            }
            ArrayKind::Circular => {
                let n = d.array_count;
                let full = (d.array_angle - 360.0).abs() < 1e-6;
                let step = d.array_angle.to_radians() / if full { n as f64 } else { (n - 1).max(1) as f64 };
                for k in 1..n {
                    let a = step * k as f64;
                    let xf = if d.array_rotate {
                        Xform::about(d.array_center, Xform::rotate(a))
                    } else {
                        let c = bb.center();
                        let nc = d.array_center + (c - d.array_center).rot(a);
                        Xform::translate(nc - c)
                    };
                    xfs.push(xf);
                }
            }
        }
        app.checkpoint();
        let mut all = src.clone();
        for xf in xfs {
            let ids = app.doc.duplicate(&src, V2::ZERO);
            app.doc.transform_entities(&ids, &xf, app.fonts.as_deref());
            all.extend(ids);
        }
        app.sel = all;
    }
}

fn offset_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.offset_open;
    let u = app.doc.units;
    let mut go = false;
    egui::Window::new("Offset").open(&mut open).default_width(260.0).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("Distance");
            len_edit(ui, "", &mut app.dialogs.offset_dist, u);
        });
        ui.label(RichText::new("Positive grows shapes, negative shrinks them. Arcs stay arcs.").small().color(theme::TEXT_DIM));
        ui.checkbox(&mut app.dialogs.offset_keep, "Keep originals");
        if ui.button("Offset selection").clicked() {
            go = true;
        }
    });
    app.dialogs.offset_open = open;
    if go {
        let (d, k) = (app.dialogs.offset_dist, app.dialogs.offset_keep);
        app.offset_selection(d, k);
    }
}

fn bridge_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.bridge_open;
    let u = app.doc.units;
    let mut go = false;
    egui::Window::new("Stencil bridges").open(&mut open).default_width(300.0).show(ctx, |ui| {
        ui.label(RichText::new("Keeps the middles of letters like O, A, B, D (and any island) attached by leaving thin bridges of metal.").small().color(theme::TEXT_DIM));
        ui.horizontal(|ui| {
            ui.label("Bridge width");
            len_edit(ui, "", &mut app.dialogs.bridge_width, u);
        });
        ui.checkbox(&mut app.dialogs.bridge_vertical, "Vertical bridges");
        if ui.button("Add bridges to selection").clicked() {
            go = true;
        }
    });
    app.dialogs.bridge_open = open;
    if go {
        let ents: Vec<sheetforge_core::doc::Entity> = app.doc.entities.iter().filter(|e| app.sel.contains(&e.id)).cloned().collect();
        if ents.is_empty() {
            return;
        }
        let contours: Vec<Contour> = ents.iter().flat_map(|e| e.contours.clone()).collect();
        if contours.is_empty() {
            return;
        }
        // Are the selected shapes inside a plate (cut-outs at odd depth) or free-standing?
        let others: Vec<&Contour> = app.doc.entities.iter().filter(|e| !app.sel.contains(&e.id)).flat_map(|e| e.contours.iter()).filter(|c| c.closed).collect();
        let probe = contours[0].start();
        let inside_plate = others.iter().any(|c| c.bbox().contains(probe) && c.contains(probe));
        let out = generators::add_bridges(&contours, app.dialogs.bridge_width, app.dialogs.bridge_vertical, false);
        let _ = inside_plate;
        app.checkpoint();
        let layer = ents[0].layer;
        let group = ents[0].group;
        app.doc.remove_entities(&app.sel.clone());
        let id = app.doc.add_entity(layer, out, None);
        app.doc.entity_mut(id).unwrap().group = group;
        app.sel = vec![id];
        app.status("Bridges added".into());
    }
}

fn generator_window(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.generator_open;
    let u = app.doc.units;
    let mut place = false;
    egui::Window::new("Make a part").open(&mut open).default_width(320.0).show(ctx, |ui| {
        let cache = &mut app.dialogs.gen_cache;
        let g = &mut app.dialogs.generator;
        ui.horizontal_wrapped(|ui| {
            for k in generators::generator_names() {
                let (label, tip) = match *k {
                    "Flange" => ("Flange", "Round plate with a bore and a ring of bolt holes"),
                    "Gusset" => ("Gusset", "Triangle brace for a corner, with mounting holes"),
                    "Bracket" => ("Plate + holes", "Rectangle with a hole (or slot) in each corner"),
                    "Gear" => ("Gear", "Spur gear (module, teeth, pressure angle)"),
                    "Sprocket" => ("Sprocket", "Roller-chain sprocket"),
                    "Sign" => ("Sign blank", "Rounded sign plate with a border band and mounting holes"),
                    "Mandala" => ("Mandala", "Decorative round pattern"),
                    "Bolt circle" => ("Bolt circle", "Just a ring of holes, to add to another part"),
                    "Kerf test" => ("Kerf test", "Square with a hole to measure your real kerf"),
                    k => (k, ""),
                };
                if ui.selectable_label(g.kind == *k, label).on_hover_text(tip).clicked() {
                    g.kind = k.to_string();
                }
            }
        });
        if !g.params.0.iter().any(|_| true) || generators::defaults(&g.kind).0.iter().map(|x| &x.0).ne(g.params.0.iter().map(|x| &x.0)) {
            g.params = generators::defaults(&g.kind);
        }
        ui.separator();
        egui::Grid::new("gen").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            for (name, val) in g.params.0.iter_mut() {
                let mut label = name.clone();
                if let Some(f) = label.get_mut(0..1) {
                    f.make_ascii_uppercase();
                }
                ui.label(label);
                if generators::is_length(name) {
                    len_edit(ui, "", val, u);
                } else {
                    // Counts are whole numbers in a sane range; angles and module are decimals.
                    let (lo, hi, whole, suffix) = match name.as_str() {
                        "holes" => (0.0, 360.0, true, ""),
                        "teeth" => (3.0, 500.0, true, ""),
                        "petals" => (3.0, 120.0, true, ""),
                        "rings" => (1.0, 40.0, true, ""),
                        "count" | "rows" | "cols" => (1.0, 100.0, true, ""),
                        "symmetry" => (1.0, 64.0, true, ""),
                        "pressure angle" => (10.0, 35.0, false, "°"),
                        "start angle" => (-360.0, 360.0, false, "°"),
                        _ => (0.1, 100.0, false, ""),
                    };
                    let dv = egui::DragValue::new(val).range(lo..=hi).suffix(suffix);
                    ui.add(if whole { dv.speed(0.1).fixed_decimals(0) } else { dv.speed(0.1) });
                }
                ui.end_row();
            }
        });
        // Live preview (rebuilt only when a value changes).
        if cache.as_ref().is_none_or(|c| c.0 != g.kind || c.1 != g.params) {
            *cache = Some((g.kind.clone(), g.params.clone(), generators::generate(&g.kind, &g.params, V2::ZERO), generators::param_notes(&g.kind, &g.params)));
        }
        let Some((_, _, cs, notes)) = cache.as_ref() else { return };
        let cs = cs.clone();
        for n in notes {
            ui.label(RichText::new(format!("⚠ {n}")).small().color(theme::WARN));
        }
        let (rect, _) = ui.allocate_exact_size(egui::vec2(280.0, 200.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 4.0, theme::CANVAS);
        let bb = cs.iter().fold(sheetforge_core::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
        if !bb.is_empty() {
            let s = ((rect.width() - 20.0) as f64 / bb.w().max(1e-3)).min((rect.height() - 20.0) as f64 / bb.h().max(1e-3));
            let c = rect.center();
            for con in &cs {
                let pts: Vec<egui::Pos2> = con.flatten(0.2).iter().map(|p| egui::pos2(c.x + ((p.x - bb.center().x) * s) as f32, c.y - ((p.y - bb.center().y) * s) as f32)).collect();
                ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(1.2, theme::ACCENT)));
            }
            ui.label(RichText::new(format!("{} × {} {} · {} loops", u.fmt(bb.w()), u.fmt(bb.h()), u.suffix(), cs.len())).color(theme::TEXT_DIM));
        }
        if ui.add(egui::Button::new(RichText::new("Place on sheet").strong())).clicked() {
            place = true;
        }
        if ui.small_button("Reset values").clicked() {
            g.params = generators::defaults(&g.kind);
        }
    });
    app.dialogs.generator_open = open;
    if place {
        let g = &app.dialogs.generator;
        // Beside what's already on the sheet, never on top of it.
        let cs0 = generators::generate(&g.kind, &g.params, V2::ZERO);
        let bb = cs0.iter().fold(sheetforge_core::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
        let at = sheetforge_core::api::placement_for(&app.doc, bb.size());
        let cs: Vec<_> = cs0.iter().map(|c| c.transformed(&Xform::translate(at - bb.min))).collect();
        let name = g.kind.clone();
        app.checkpoint();
        let layer = app.active_layer();
        let group = app.doc.add_group(&name);
        let mut ids = vec![];
        for c in cs {
            let id = app.doc.add_entity(layer, vec![c], None);
            app.doc.entity_mut(id).unwrap().group = Some(group);
            ids.push(id);
        }
        app.sel = ids;
        app.status(format!("Placed {name}"));
    }
}

fn misc_windows(app: &mut App, ctx: &egui::Context) {
    let mut open = app.dialogs.log_open;
    egui::Window::new("Log").open(&mut open).default_size([420.0, 260.0]).show(ctx, |ui| {
        egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
            for l in &app.dialogs.log {
                ui.label(l);
            }
        });
        if ui.button("Clear").clicked() {
            app.dialogs.log.clear();
        }
    });
    app.dialogs.log_open = open;

    let mut open = app.dialogs.help_open;
    egui::Window::new("Keyboard shortcuts").open(&mut open).show(ctx, |ui| {
        egui::Grid::new("keys").striped(true).show(ui, |ui| {
            for (k, d) in [
                ("V / H", "Select / Pan"),
                ("L P R C A", "Line, Polyline, Rectangle, Circle, Arc"),
                ("G S K E T M", "Polygon, Star, Slot, Ellipse, Text, Measure"),
                ("Shift (drawing)", "Constrain to 15° / square"),
                ("Scroll / middle-drag", "Zoom / pan"),
                ("F", "Zoom to fit"),
                ("Ctrl+Z / Ctrl+Y", "Undo / redo"),
                ("Ctrl+C / V / X / D", "Copy / paste / cut / duplicate"),
                ("Ctrl+R", "Rotate 90°"),
                ("Arrows (+Shift)", "Nudge by grid (×10)"),
                ("Del", "Delete"),
                ("Ctrl+G", "Post G-code"),
                ("Space", "Play/pause simulation"),
                ("Esc", "Cancel / back to select"),
            ] {
                ui.label(RichText::new(k).monospace().color(theme::ACCENT));
                ui.label(d);
                ui.end_row();
            }
        });
    });
    app.dialogs.help_open = open;

    let mut open = app.dialogs.about_open;
    egui::Window::new("About SheetForge").open(&mut open).show(ctx, |ui| {
        ui.heading("SheetForge");
        ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
        ui.label("Free, open-source 2D CAD/CAM for CNC plasma tables.");
        ui.label("Built in Rust with egui, cavalier_contours, dxf-rs, usvg, vtracer, ttf-parser.");
        ui.label(RichText::new("Always test new programs on scrap first.").color(theme::WARN));
    });
    app.dialogs.about_open = open;

    // Just imported something whose size looks off: one click fixes the units.
    if let Some((ids, name, guessed)) = app.dialogs.import_check.clone() {
        let u = app.doc.units;
        let bb = app.doc.bbox_of(&ids);
        let mut close = bb.is_empty();
        let mut scale: Option<f64> = None;
        egui::Window::new("Is this the right size?").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_TOP, [0.0, 120.0]).show(ctx, |ui| {
            ui.label(RichText::new(format!("{name} came in at {} × {} {}.", u.fmt(bb.w()), u.fmt(bb.h()), u.suffix())).strong());
            if guessed {
                ui.label("The file doesn't say what units it was drawn in, so this is a guess.");
            } else if bb.w() > app.doc.sheet.w || bb.h() > app.doc.sheet.h {
                ui.label("That's bigger than your sheet.");
            } else {
                ui.label("That's very small.");
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button(RichText::new("Size is right").strong()).clicked() {
                    close = true;
                }
                // Only the fix that changes something: a guess was made in the drawing's units,
                // so offer the other one; otherwise shrink what's huge, grow what's tiny.
                let huge = bb.w() > app.doc.sheet.w || bb.h() > app.doc.sheet.h;
                let shrink = if guessed { u == Units::Inch } else { huge };
                if shrink {
                    let mm = bb.size() * (1.0 / 25.4);
                    if ui.button(format!("It was drawn in mm: make it {} × {} {}", u.fmt(mm.x), u.fmt(mm.y), u.suffix())).clicked() {
                        scale = Some(1.0 / 25.4);
                    }
                } else {
                    let inch = bb.size() * 25.4;
                    if ui.button(format!("It was drawn in inches: make it {} × {} {}", u.fmt(inch.x), u.fmt(inch.y), u.suffix())).clicked() {
                        scale = Some(25.4);
                    }
                }
            });
            ui.label(RichText::new("Not sure? Measure one hole or edge you know with Measure (Draw tab).").small().color(theme::TEXT_DIM));
        });
        if let Some(k) = scale {
            app.rescale_import(&ids, k);
            close = true;
        }
        if close {
            app.dialogs.import_check = None;
        }
    }

    // An opened project was set up for another machine: say so, offer to switch back.
    if let Some(mine) = app.dialogs.machine_notice.clone() {
        let theirs = app.doc.machine.clone();
        let mut close = false;
        egui::Window::new("Different machine").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_TOP, [0.0, 120.0]).show(ctx, |ui| {
            ui.label(format!("This project is set up for \"{theirs}\"."));
            ui.label(format!("You were using \"{mine}\". The machine decides the G-code (post), the bed size and the torch height moves."));
            ui.horizontal(|ui| {
                if ui.button(RichText::new(format!("Use {mine}")).strong()).clicked() {
                    app.checkpoint();
                    app.doc.machine = mine.clone();
                    app.status(format!("Machine: {mine}"));
                    close = true;
                }
                if ui.button(format!("Keep {theirs}")).clicked() {
                    close = true;
                }
            });
        });
        if close {
            app.dialogs.machine_notice = None;
        }
    }
}
