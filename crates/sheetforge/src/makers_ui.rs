//! Make-tab windows: sign maker, monogram maker, stacked-layer maker and text on a curve.
//! Each shows a live preview of the finished metal and places the result beside the drawing.

use crate::app::{App, font_combo, len_edit};
use crate::theme;
use egui::{Color32, Rect, RichText, Shape, Stroke, pos2, vec2};
use sheetforge_core::doc::Prim;
use sheetforge_core::geom::{BBox, Contour, V2, Xform, v2};
use sheetforge_core::makers::{self, MonogramOpts, SignBorder, SignOpts, SignStyle, StackOpts};
use sheetforge_core::text::{Align, TextSpec};

#[derive(Default)]
pub struct MakersState {
    pub sign_open: bool,
    pub sign: Option<SignOpts>,
    pub mono_open: bool,
    pub mono: Option<MonogramOpts>,
    pub stack_open: bool,
    pub stack: StackOpts,
    pub path_open: bool,
    pub path_text: Option<TextSpec>,
    /// Press the open window's main button on the next frame (control port).
    pub press: bool,
    /// Preview caches: what was made from which settings (one per window, so two open
    /// windows don't keep rebuilding each other's preview).
    sign_key: String,
    sign_preview: Option<Result<makers::Made, String>>,
    mono_key: String,
    mono_preview: Option<Result<makers::Made, String>>,
    stack_key: String,
    stack_preview: Option<Result<makers::Stack, String>>,
}

impl MakersState {
    /// Open one maker window and close the others: they're big and would pile up.
    pub fn one_open(&mut self, which: impl FnOnce(&mut MakersState) -> &mut bool) {
        self.sign_open = false;
        self.mono_open = false;
        self.stack_open = false;
        self.path_open = false;
        *which(self) = true;
    }
}

/// "18.00 × 6.00 in — fits your 48 × 30 sheet": the finished size in plain words.
pub fn fit_line(ui: &mut egui::Ui, cs: &[Contour], sheet_w: f64, sheet_h: f64, u: sheetforge_core::Units) {
    let bb = cs.iter().fold(BBox::EMPTY, |a, c| a.union(&c.bbox()));
    if bb.is_empty() {
        return;
    }
    let (w, h) = (bb.w(), bb.h());
    let fits = (w <= sheet_w && h <= sheet_h) || (h <= sheet_w && w <= sheet_h);
    let size = format!("{} × {} {}", u.fmt(w), u.fmt(h), u.suffix());
    let short = |v: f64| {
        let t = u.fmt(v);
        if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t }
    };
    let sheet = format!("{} × {}", short(sheet_w), short(sheet_h));
    if fits {
        ui.label(RichText::new(format!("{size} — fits your {sheet} sheet ✓")).color(theme::OK));
    } else {
        ui.label(RichText::new(format!("{size} — bigger than your {sheet} sheet: make it smaller or use a bigger sheet")).color(theme::WARN));
    }
}

/// A good default font: a real bold sans if the system has one.
fn default_family(app: &App) -> String {
    let Some(f) = &app.fonts else { return "Sans".into() };
    for want in ["DejaVu Sans", "Liberation Sans", "Noto Sans", "Arial", "Helvetica", "Ubuntu", "Cantarell"] {
        if f.families().iter().any(|x| x == want) {
            return want.into();
        }
    }
    "Sans".into()
}

fn default_serif(app: &App) -> String {
    let Some(f) = &app.fonts else { return "Serif".into() };
    for want in ["DejaVu Serif", "Liberation Serif", "Noto Serif", "Times New Roman", "Georgia"] {
        if f.families().iter().any(|x| x == want) {
            return want.into();
        }
    }
    "Serif".into()
}

thread_local! {
    /// Filled-metal triangles for recent previews, by a hash of the outlines: working out
    /// which loops are holes and triangulating is too slow to redo every frame.
    static METAL: std::cell::RefCell<Vec<(u64, std::rc::Rc<Vec<(Vec<V2>, Vec<u32>)>>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn metal_meshes(cs: &[Contour]) -> std::rc::Rc<Vec<(Vec<V2>, Vec<u32>)>> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for c in cs {
        c.closed.hash(&mut h);
        for v in &c.verts {
            v.p.x.to_bits().hash(&mut h);
            v.p.y.to_bits().hash(&mut h);
            v.b.to_bits().hash(&mut h);
        }
    }
    let key = h.finish();
    if let Some(m) = METAL.with(|m| m.borrow().iter().find(|e| e.0 == key).map(|e| e.1.clone())) {
        return m;
    }
    let mut doc = sheetforge_core::Document::default();
    let l = doc.default_layer();
    doc.add_entity(l, cs.to_vec(), None);
    let built = std::rc::Rc::new(crate::canvas::build_metal(&doc));
    METAL.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() >= 8 {
            m.remove(0);
        }
        m.push((key, built.clone()));
    });
    built
}

/// Draw finished metal (filled, holes open) fitted into `rect`.
fn draw_metal_preview(p: &egui::Painter, rect: Rect, layers: &[(&[Contour], Color32, V2)]) {
    let p = &p.with_clip_rect(rect);
    p.rect_filled(rect, 6.0, Color32::from_rgb(238, 240, 243));
    let bb = layers.iter().flat_map(|(cs, _, off)| cs.iter().map(move |c| {
        let b = c.bbox();
        BBox { min: b.min + *off, max: b.max + *off }
    })).fold(BBox::EMPTY, |a, b| a.union(&b));
    if bb.is_empty() {
        return;
    }
    let inner = rect.shrink(14.0);
    let s = (inner.width() as f64 / bb.w().max(1e-6)).min(inner.height() as f64 / bb.h().max(1e-6));
    let ox = inner.center().x as f64 - bb.center().x * s;
    let oy = inner.center().y as f64 + bb.center().y * s;
    let to = |q: V2| pos2((ox + q.x * s) as f32, (oy - q.y * s) as f32);
    for (cs, col, off) in layers {
        let moved: Vec<Contour> = cs.iter().map(|c| c.transformed(&Xform::translate(*off))).collect();
        for (verts, idx) in metal_meshes(&moved).iter() {
            let mut mesh = egui::Mesh::default();
            for q in verts {
                mesh.colored_vertex(to(*q), *col);
            }
            for t in idx.chunks(3) {
                if t.len() == 3 {
                    mesh.add_triangle(t[0], t[1], t[2]);
                }
            }
            p.add(Shape::mesh(mesh));
        }
        for c in &moved {
            let mut pts: Vec<egui::Pos2> = c.flatten(0.5 / s.max(1e-6)).iter().map(|q| to(*q)).collect();
            // The closing point repeats the first: a zero-length segment makes egui draw a spike.
            pts.dedup_by(|a, b| a.distance(*b) < 0.05);
            if pts.len() > 2 && pts[0].distance(pts[pts.len() - 1]) < 0.05 {
                pts.pop();
            }
            if pts.len() < 2 {
                continue;
            }
            // Separate segments: a joined path spikes at hairpin turns (sharp letter corners).
            let st = Stroke::new(0.8, Color32::from_rgb(20, 22, 26));
            for i in 0..pts.len() {
                p.line_segment([pts[i], pts[(i + 1) % pts.len()]], st);
            }
        }
    }
    let _ = bb;
}

impl App {
    fn place_made(&mut self, cs: Vec<Contour>, name: &str) -> usize {
        self.checkpoint();
        let imp = sheetforge_core::import::Imported { layers: vec![("Cut".into(), cs)], ..Default::default() };
        let ids = sheetforge_core::edit::add_imported(&mut self.doc, imp, name, true);
        let n = ids.len();
        self.sel = ids;
        self.zoom_extents();
        n
    }

    pub fn makers_windows(&mut self, ctx: &egui::Context) {
        self.sign_window(ctx);
        self.mono_window(ctx);
        self.stack_window(ctx);
        self.path_text_window(ctx);
    }

    fn sign_window(&mut self, ctx: &egui::Context) {
        if !self.makers.sign_open {
            return;
        }
        self.ensure_fonts();
        if self.makers.sign.is_none() {
            self.makers.sign = Some(SignOpts { family: default_family(self), ..Default::default() });
        }
        let u = self.doc.units;
        let mut open = true;
        let mut place = false;
        let (sheet_w, sheet_h) = (self.doc.sheet.w, self.doc.sheet.h);
        let fonts = self.fonts.clone();
        egui::Window::new("Sign maker").open(&mut open).default_width(640.0).show(ctx, |ui| {
            let o = self.makers.sign.as_mut().unwrap();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(270.0);
                    egui::Grid::new("signg").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                        ui.label("Line 1");
                        ui.text_edit_singleline(&mut o.line1);
                        ui.end_row();
                        ui.label("Line 2");
                        ui.add(egui::TextEdit::singleline(&mut o.line2).hint_text("optional"));
                        ui.end_row();
                        ui.label("Font");
                        ui.horizontal(|ui| {
                            if let Some(f) = &fonts {
                                font_combo(ui, "signfont", &mut o.family, f);
                            }
                            ui.checkbox(&mut o.bold, "Bold");
                        });
                        ui.end_row();
                        ui.label("Letter height");
                        len_edit(ui, "", &mut o.size, u);
                        ui.end_row();
                        ui.label("Line 2 size");
                        ui.add(egui::Slider::new(&mut o.line2_scale, 0.2..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                        ui.end_row();
                        ui.label("Style");
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut o.style, SignStyle::CutOut, "Cut out of a plate").on_hover_text("Letters cut out of a plate (letter centres held by bridges)");
                            ui.selectable_value(&mut o.style, SignStyle::Connected, "Letters only").on_hover_text("The letters are the sign, joined by rails");
                        });
                        ui.end_row();
                        ui.label("Border");
                        egui::ComboBox::from_id_salt("signborder").selected_text(format!("{:?}", o.border)).show_ui(ui, |ui| {
                            for (b, n) in [(SignBorder::None, "None"), (SignBorder::Plain, "Plain"), (SignBorder::Rounded, "Rounded"), (SignBorder::Double, "Double (inner line)")] {
                                ui.selectable_value(&mut o.border, b, n);
                            }
                        });
                        ui.end_row();
                        ui.label("Margin");
                        len_edit(ui, "", &mut o.margin, u);
                        ui.end_row();
                        ui.label("Bridge width").on_hover_text("Width of the bridges that hold letter centres (and the rails that join letters)");
                        len_edit(ui, "", &mut o.web, u);
                        ui.end_row();
                        if o.style == SignStyle::Connected {
                            ui.label("Top rail");
                            ui.checkbox(&mut o.top_rail, "Also along the top");
                            ui.end_row();
                        }
                        ui.label("Mounting holes");
                        ui.horizontal(|ui| {
                            for n in [0usize, 2, 4] {
                                ui.selectable_value(&mut o.holes, n, n.to_string());
                            }
                            if o.holes > 0 {
                                len_edit(ui, "Ø", &mut o.hole_d, u);
                            }
                        });
                        ui.end_row();
                    });
                    ui.add_space(6.0);
                    place = ui.add(egui::Button::new(RichText::new("Place on sheet").strong())).clicked();
                });
                ui.vertical(|ui| {
                    let key = format!("{o:?}");
                    if key != self.makers.sign_key
                        && let Some(f) = &fonts
                    {
                        self.makers.sign_preview = Some(makers::make_sign(f, o));
                        self.makers.sign_key = key;
                    }
                    let (rect, _) = ui.allocate_exact_size(vec2(340.0, 260.0), egui::Sense::hover());
                    match &self.makers.sign_preview {
                        Some(Ok(m)) => {
                            draw_metal_preview(ui.painter(), rect, &[(&m.contours, Color32::from_rgb(52, 56, 64), V2::ZERO)]);
                            fit_line(ui, &m.contours, sheet_w, sheet_h, u);
                            for n in &m.notes {
                                ui.label(RichText::new(format!("• {n}")).small().color(theme::TEXT_DIM));
                            }
                        }
                        Some(Err(e)) => {
                            ui.painter().rect_filled(rect, 6.0, theme::PANEL_LO);
                            ui.label(RichText::new(e).color(theme::WARN));
                        }
                        None => {}
                    }
                });
            });
        });
        place |= std::mem::take(&mut self.makers.press);
        if place && let Some(Ok(m)) = self.makers.sign_preview.clone() {
            let n = self.place_made(m.contours, "Sign");
            self.status(format!("Sign placed ({n} cut paths), all one piece"));
        }
        self.makers.sign_open = open;
    }

    fn mono_window(&mut self, ctx: &egui::Context) {
        if !self.makers.mono_open {
            return;
        }
        self.ensure_fonts();
        if self.makers.mono.is_none() {
            self.makers.mono = Some(MonogramOpts { family: default_family(self), initial_family: default_serif(self), ..Default::default() });
        }
        let u = self.doc.units;
        let mut open = true;
        let mut place = false;
        let (sheet_w, sheet_h) = (self.doc.sheet.w, self.doc.sheet.h);
        let fonts = self.fonts.clone();
        egui::Window::new("Monogram maker").open(&mut open).default_width(640.0).show(ctx, |ui| {
            let o = self.makers.mono.as_mut().unwrap();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(270.0);
                    egui::Grid::new("monog").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                        ui.label("Initial");
                        ui.add(egui::TextEdit::singleline(&mut o.initial).char_limit(1).desired_width(40.0));
                        ui.end_row();
                        ui.label("Initial font");
                        if let Some(f) = &fonts {
                            font_combo(ui, "monoinit", &mut o.initial_family, f);
                        }
                        ui.end_row();
                        ui.label("Name");
                        ui.add(egui::TextEdit::singleline(&mut o.name).hint_text("optional"));
                        ui.end_row();
                        ui.label("Under the name");
                        ui.add(egui::TextEdit::singleline(&mut o.subtitle).hint_text("e.g. EST. 2024"));
                        ui.end_row();
                        ui.label("Name font");
                        ui.horizontal(|ui| {
                            if let Some(f) = &fonts {
                                font_combo(ui, "mononame", &mut o.family, f);
                            }
                            ui.checkbox(&mut o.bold, "Bold");
                        });
                        ui.end_row();
                        ui.label("Diameter");
                        len_edit(ui, "", &mut o.diameter, u);
                        ui.end_row();
                        ui.label("Ring");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut o.ring, "");
                            if o.ring {
                                len_edit(ui, "width", &mut o.ring_w, u);
                            }
                        });
                        ui.end_row();
                        ui.label("Name height");
                        len_edit(ui, "", &mut o.name_size, u);
                        ui.end_row();
                        ui.label("Bridges");
                        len_edit(ui, "", &mut o.web, u);
                        ui.end_row();
                        ui.label("Hanging holes");
                        ui.horizontal(|ui| {
                            for n in [0usize, 1, 2] {
                                ui.selectable_value(&mut o.holes, n, n.to_string());
                            }
                            if o.holes > 0 {
                                len_edit(ui, "Ø", &mut o.hole_d, u);
                            }
                        });
                        ui.end_row();
                    });
                    ui.add_space(6.0);
                    place = ui.add(egui::Button::new(RichText::new("Place on sheet").strong())).clicked();
                });
                ui.vertical(|ui| {
                    let key = format!("{o:?}");
                    if key != self.makers.mono_key
                        && let Some(f) = &fonts
                    {
                        self.makers.mono_preview = Some(makers::make_monogram(f, o));
                        self.makers.mono_key = key;
                    }
                    let (rect, _) = ui.allocate_exact_size(vec2(320.0, 320.0), egui::Sense::hover());
                    match &self.makers.mono_preview {
                        Some(Ok(m)) => {
                            draw_metal_preview(ui.painter(), rect, &[(&m.contours, Color32::from_rgb(52, 56, 64), V2::ZERO)]);
                            fit_line(ui, &m.contours, sheet_w, sheet_h, u);
                            for n in &m.notes {
                                ui.label(RichText::new(format!("• {n}")).small().color(theme::TEXT_DIM));
                            }
                        }
                        Some(Err(e)) => {
                            ui.painter().rect_filled(rect, 6.0, theme::PANEL_LO);
                            ui.label(RichText::new(e).color(theme::WARN));
                        }
                        None => {}
                    }
                });
            });
        });
        place |= std::mem::take(&mut self.makers.press);
        if place && let Some(Ok(m)) = self.makers.mono_preview.clone() {
            let n = self.place_made(m.contours, "Monogram");
            self.status(format!("Monogram placed ({n} cut paths) — one piece, ready to cut"));
        }
        self.makers.mono_open = open;
    }

    fn stack_window(&mut self, ctx: &egui::Context) {
        if !self.makers.stack_open {
            return;
        }
        let u = self.doc.units;
        let mut open = true;
        let mut make = false;
        let art: Vec<Contour> = self.doc.entities.iter().filter(|e| self.sel.contains(&e.id)).flat_map(|e| e.contours.clone()).collect();
        egui::Window::new("Stacked layers").open(&mut open).default_width(640.0).show(ctx, |ui| {
            let o = &mut self.makers.stack;
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(270.0);
                    ui.label(RichText::new("Select the art for the top layer, then set up the layers under it.").small().color(theme::TEXT_DIM));
                    ui.add_space(4.0);
                    egui::Grid::new("stackg").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                        ui.label("Layers");
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut o.layers, 2, "2");
                            ui.selectable_value(&mut o.layers, 3, "3");
                        });
                        ui.end_row();
                        ui.label("Each layer grows");
                        len_edit(ui, "", &mut o.margin, u).on_hover_text("How far each backing layer sticks out past the one above");
                        ui.end_row();
                        ui.label("Spacer holes");
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut o.holes).range(0..=12));
                            len_edit(ui, "Ø", &mut o.hole_d, u);
                        });
                        ui.end_row();
                        ui.label("Metal round holes");
                        len_edit(ui, "", &mut o.web, u);
                        ui.end_row();
                        ui.label("Gap on the sheet");
                        len_edit(ui, "", &mut o.gap, u);
                        ui.end_row();
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new("Bolt the layers together through the spacer holes with standoffs or nuts between them for a 3D look.").small().color(theme::TEXT_DIM));
                    ui.add_space(6.0);
                    make = ui.add_enabled(!art.is_empty(), egui::Button::new(RichText::new("Make the layers").strong())).clicked();
                });
                ui.vertical(|ui| {
                    // The art itself is part of the key: moving or scaling it must rebuild the
                    // layers (an old preview would put the art back where it was).
                    let shape_hash = {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        for c in &art {
                            c.closed.hash(&mut h);
                            for v in &c.verts {
                                (v.p.x.to_bits(), v.p.y.to_bits(), v.b.to_bits()).hash(&mut h);
                            }
                        }
                        h.finish()
                    };
                    let key = format!("{o:?}{:?}{shape_hash}", self.sel);
                    if key != self.makers.stack_key {
                        self.makers.stack_preview = if art.is_empty() { None } else { Some(makers::make_stack(&art, o)) };
                        self.makers.stack_key = key;
                    }
                    let (rect, _) = ui.allocate_exact_size(vec2(340.0, 300.0), egui::Sense::hover());
                    match &self.makers.stack_preview {
                        Some(Ok(st)) => {
                            // Stacked look: back layers darker and shifted down-right.
                            let n = st.layers.len();
                            let step = {
                                let bb = st.layers[0].iter().fold(BBox::EMPTY, |a, c| a.union(&c.bbox()));
                                bb.w().max(bb.h()) * 0.035
                            };
                            let shades = [Color32::from_rgb(150, 156, 166), Color32::from_rgb(88, 94, 104), Color32::from_rgb(44, 48, 56)];
                            let mut layers: Vec<(&[Contour], Color32, V2)> = vec![];
                            for k in (0..n).rev() {
                                layers.push((&st.layers[k], shades[k.min(2)], v2(step * k as f64, -step * k as f64)));
                            }
                            draw_metal_preview(ui.painter(), rect, &layers);
                            ui.label(RichText::new(format!("{} layers · {} spacer holes", n, st.holes.len())).small());
                            for t in &st.notes {
                                ui.label(RichText::new(format!("• {t}")).small().color(theme::WARN));
                            }
                        }
                        Some(Err(e)) => {
                            ui.painter().rect_filled(rect, 6.0, theme::PANEL_LO);
                            ui.label(RichText::new(e).color(theme::WARN));
                        }
                        None => {
                            ui.painter().rect_filled(rect, 6.0, theme::PANEL_LO);
                            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Select the top-layer art", egui::FontId::proportional(13.0), theme::TEXT_DIM);
                        }
                    }
                });
            });
        });
        make |= std::mem::take(&mut self.makers.press);
        if make && let Some(Ok(st)) = self.makers.stack_preview.clone() {
            self.checkpoint();
            let ids = self.sel.clone();
            let out = sheetforge_core::edit::place_stack(&mut self.doc, &ids, st.layers, self.makers.stack.gap);
            self.sel = out.concat();
            self.makers.stack_key.clear();
            self.zoom_extents();
            self.status(format!("{} layers made with {} spacer holes — they're on layers Stack 1 (top), Stack 2…", out.len(), st.holes.len()));
        }
        self.makers.stack_open = open;
    }

    fn path_text_window(&mut self, ctx: &egui::Context) {
        if !self.makers.path_open {
            return;
        }
        self.ensure_fonts();
        let u = self.doc.units;
        let curve = self.sel.first().and_then(|id| self.doc.entity(*id)).filter(|e| !matches!(e.prim, Some(Prim::Text(_)))).and_then(|e| e.contours.iter().max_by(|a, b| a.length().total_cmp(&b.length())).cloned());
        if self.makers.path_text.is_none() {
            self.makers.path_text = Some(TextSpec { text: "TEXT ON A CURVE".into(), family: default_family(self), size: 1.0 * 25.4, align: Align::Center, ..Default::default() });
        }
        let mut open = true;
        let mut apply = false;
        let fonts = self.fonts.clone();
        egui::Window::new("Text on a curve").open(&mut open).default_width(320.0).show(ctx, |ui| {
            let t = self.makers.path_text.as_mut().unwrap();
            if curve.is_none() {
                ui.label(RichText::new("Select the curve first: a line, arc, circle, spline or any outline.").color(theme::WARN));
            }
            egui::Grid::new("ptg").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Text");
                ui.text_edit_singleline(&mut t.text);
                ui.end_row();
                ui.label("Font");
                ui.horizontal(|ui| {
                    if let Some(f) = &fonts {
                        font_combo(ui, "ptfont", &mut t.family, f);
                    }
                    ui.checkbox(&mut t.bold, "Bold");
                });
                ui.end_row();
                ui.label("Letter height");
                len_edit(ui, "", &mut t.size, u);
                ui.end_row();
                ui.label("Along");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut t.align, Align::Left, "Start");
                    ui.selectable_value(&mut t.align, Align::Center, "Middle");
                    ui.selectable_value(&mut t.align, Align::Right, "End");
                });
                ui.end_row();
                ui.label("Side");
                ui.checkbox(&mut t.path_flip, "Other side (inside / along the bottom)");
                ui.end_row();
                ui.label("Gap from curve");
                len_edit(ui, "", &mut t.path_offset, u);
                ui.end_row();
                ui.label("Shift along");
                len_edit(ui, "", &mut t.path_start, u);
                ui.end_row();
            });
            ui.label(RichText::new("Closed shapes: the text stands outside, centred on the top; tick Other side for inside, along the bottom.").small().color(theme::TEXT_DIM));
            apply = ui.add_enabled(curve.is_some(), egui::Button::new(RichText::new("Add text").strong())).clicked();
        });
        apply |= std::mem::take(&mut self.makers.press);
        if apply
            && let (Some(c), Some(f)) = (curve, &self.fonts)
        {
            let mut spec = self.makers.path_text.clone().unwrap();
            spec.path = Some(c);
            let cs = f.layout(&spec);
            if cs.is_empty() {
                self.status("No font could draw that text".into());
            } else {
                self.checkpoint();
                let layer = self.active_layer();
                let id = self.doc.add_entity(layer, cs, Some(Prim::Text(spec)));
                self.sel = vec![id];
                self.status("Text added along the curve — the curve is still there: delete it, or move it to a reference layer if it shouldn't be cut".into());
            }
        }
        self.makers.path_open = open;
    }
}
