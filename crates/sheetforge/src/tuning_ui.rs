//! The Tuning window: test cuts on scrap, one step at a time, that end in a cut chart row for
//! this cutter and metal. The tests themselves are in `sheetforge_core::tune`.

use crate::app::{App, feed_edit, gcode_path, len_edit};
use crate::theme;
use egui::{Align2, Color32, FontId, RichText, Sense, Shape, Stroke, pos2, vec2};
use sheetforge_core::Units;
use sheetforge_core::cam::{CutSide, Tool};
use sheetforge_core::geom::V2;
use sheetforge_core::job::Setup;
use sheetforge_core::library::{same_material, same_thickness, thickness_name};
use sheetforge_core::tune::{self, How, Test, Tuning};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Start,
    Test(Test),
    Save,
}

impl Step {
    const ALL: [Step; 6] = [Step::Start, Step::Test(Test::Speed), Step::Test(Test::Height), Step::Test(Test::Delay), Step::Test(Test::Kerf), Step::Save];

    fn label(self) -> &'static str {
        match self {
            Step::Start => "Start",
            Step::Test(t) => t.label(),
            Step::Save => "Save",
        }
    }
    /// Short enough that all six fit on one line.
    fn tab(self) -> &'static str {
        match self {
            Step::Test(Test::Speed) => "Speed",
            Step::Test(Test::Height) => "Height",
            Step::Test(Test::Delay) => "Pierce",
            s => s.label(),
        }
    }
    fn next(self) -> Option<Step> {
        Step::ALL.iter().skip_while(|s| **s != self).nth(1).copied()
    }
}

#[derive(Default)]
pub struct TuneState {
    pub open: bool,
    pub step: Step,
    /// The tuning in progress (kept in the settings between sessions).
    pub now: Option<Tuning>,
    /// The new row's name, once the user has typed one.
    name: Option<String>,
}

/// What a click in the window asks for, done once the window is drawn.
enum Do {
    Program(Test, bool),
    SaveRow { name: String, in_drawing: bool },
    Restart,
}

/// Start from the cut chart row this drawing cuts with.
fn begin(app: &App) -> Tuning {
    let mut tool = app.doc.main_cut_op().map(|o| o.tool.clone()).unwrap_or_default();
    if !tool.has_spec() {
        (tool.material, tool.thickness) = (app.doc.sheet.material.clone(), app.doc.sheet.thickness);
    }
    Tuning::new(tool, &app.machine(), app.doc.units)
}

pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.dialogs.tune.open {
        return;
    }
    let mut tu = app.dialogs.tune.now.take().unwrap_or_else(|| begin(app));
    let mut step = app.dialogs.tune.step;
    let mut open = true;
    let mut act = None;
    let screen = ctx.content_rect().size();
    egui::Window::new("Tuning").open(&mut open).default_width(460.0_f32.min(screen.x - 30.0)).default_pos([screen.x * 0.5 - 230.0, 130.0]).show(ctx, |ui| {
        ui.horizontal_wrapped(|ui| {
            for (i, s) in Step::ALL.into_iter().enumerate() {
                let done = matches!(s, Step::Test(t) if tu.done(t));
                let text = format!("{} {}", if done { "✔".to_string() } else { (i + 1).to_string() }, s.tab());
                let text = if done && s != step { RichText::new(text).color(theme::OK) } else { RichText::new(text) };
                if ui.selectable_label(s == step, text).clicked() {
                    step = s;
                }
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().id_salt(("tune", step.label())).max_height((screen.y - 250.0).max(180.0)).show(ui, |ui| {
            match step {
                Step::Start => start_step(app, ui, &mut tu, &mut act),
                Step::Test(t) => test_step(app, ui, &mut tu, t, &mut act),
                Step::Save => save_step(app, ui, &tu, &mut act),
            }
        });
        if let Some(n) = step.next() {
            ui.separator();
            ui.horizontal(|ui| {
                let skipped = matches!(step, Step::Test(t) if !tu.done(t));
                if ui.button(format!("{}: {} ▸", if skipped { "Skip to" } else { "Next" }, n.label().to_lowercase())).clicked() {
                    step = n;
                }
            });
        }
    });
    let d = &mut app.dialogs.tune;
    d.open = open;
    d.step = step;
    d.now = Some(tu);
    match act {
        Some(Do::Program(t, dry)) => save_program(app, t, dry),
        Some(Do::SaveRow { name, in_drawing }) => save_row(app, &name, in_drawing),
        Some(Do::Restart) => {
            let fresh = begin(app);
            let d = &mut app.dialogs.tune;
            (d.now, d.step, d.name) = (Some(fresh), Step::Start, None);
        }
        None => {}
    }
}

fn dim(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).small().color(theme::TEXT_DIM));
}

fn start_step(app: &mut App, ui: &mut egui::Ui, tu: &mut Tuning, act: &mut Option<Do>) {
    let u = app.doc.units;
    let m = app.machine();
    ui.label("A few small test cuts on scrap find the best numbers for your own cutter and metal. Your drawing isn't changed.");
    ui.add_space(4.0);
    let mut again = false;
    egui::Grid::new("tune_start").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Table");
        ui.horizontal(|ui| {
            ui.label(RichText::new(&m.name).strong());
            if ui.small_button("Change…").clicked() {
                app.dialogs.machine_open = true;
            }
        });
        ui.end_row();
        ui.label("Start from").on_hover_text("The nearest row in your cut charts. The tests spread out from its numbers.");
        egui::ComboBox::from_id_salt("tune_from").width(250.0).selected_text(&tu.tool.name).show_ui(ui, |ui| {
            for t in &app.lib.tools {
                if ui.selectable_label(tu.tool.name == t.name, &t.name).clicked() {
                    let (material, thickness) = (tu.tool.material.clone(), tu.tool.thickness);
                    tu.tool = t.clone();
                    if !t.has_spec() {
                        (tu.tool.material, tu.tool.thickness) = (material, thickness);
                    }
                    again = true;
                }
            }
        });
        ui.end_row();
        let t = &mut tu.tool;
        ui.label("Cutter");
        ui.add(egui::TextEdit::singleline(&mut t.cutter).hint_text("FlexCut 80, CUT60…").desired_width(180.0));
        ui.end_row();
        ui.label("Metal");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut t.material).hint_text("Mild steel").desired_width(110.0));
            len_edit(ui, "", &mut t.thickness, u);
            if let Some(n) = thickness_name(&t.material, t.thickness) {
                dim(ui, n);
            }
        });
        ui.end_row();
        ui.label("Amps");
        ui.add(egui::DragValue::new(&mut t.amps).range(1.0..=400.0).suffix(" A"));
        ui.end_row();
        ui.label("Pierce height");
        len_edit(ui, "", &mut t.pierce_height, u);
        ui.end_row();
        for test in Test::ALL {
            ui.label(test.label());
            let r = match test {
                Test::Speed => feed_edit(ui, &mut tu.tool.feed, u),
                Test::Height => len_edit(ui, "", &mut tu.tool.cut_height, u),
                Test::Delay => ui.add(egui::DragValue::new(&mut tu.tool.pierce_delay).range(0.0..=10.0).speed(0.01).suffix(" s")),
                Test::Kerf => len_edit(ui, "", &mut tu.tool.kerf, u),
            };
            if r.changed() {
                tu.respread(test, u, m.rapid);
            }
            ui.end_row();
        }
    });
    if again {
        *tu = Tuning { cut_free: tu.cut_free, ..Tuning::new(tu.tool.clone(), &m, u) };
        app.dialogs.tune.name = None;
    }
    dim(ui, "If your cutter's manual has a cut chart for this metal, type its numbers here. They're the best place to start.");
    if Test::ALL.into_iter().any(|t| tu.done(t)) {
        ui.add_space(4.0);
        if ui.button("Start over").on_hover_text("Forget these results and begin again from the cut chart this drawing uses").clicked() {
            *act = Some(Do::Restart);
        }
    }
}

fn test_step(app: &mut App, ui: &mut egui::Ui, tu: &mut Tuning, t: Test, act: &mut Option<Do>) {
    let u = app.doc.units;
    let m = app.machine();
    let how = Setup::of(&app.doc, &app.lib).and_then(|s| tune::how(t, s.machine, s.post));
    if let Err(e) = &how {
        ui.label(RichText::new(e).color(theme::WARN));
        ui.add_space(4.0);
        ui.label(format!("{} stays at {}, from the cut chart.", t.label(), t.show(t.value(&tu.tool), u)));
        return;
    }
    // The lines and their values.
    if let Some(l) = tu.ladder_mut(t) {
        ui.horizontal_wrapped(|ui| {
            let edit = |ui: &mut egui::Ui, v: &mut f64| match t {
                Test::Speed => feed_edit(ui, v, u),
                Test::Height => len_edit(ui, "", v, u),
                _ => ui.add(egui::DragValue::new(v).range(0.0..=10.0).speed(0.01).suffix(" s")),
            };
            let was = *l;
            ui.label("Lines");
            ui.add(egui::DragValue::new(&mut l.count).range(2..=tune::MAX_LINES).speed(0.05));
            ui.label("from");
            edit(ui, &mut l.first);
            ui.label("to");
            edit(ui, &mut l.last);
            if *l != was {
                l.picked = None;
            }
        });
        coupon_picture(ui, tu, t, u);
        picked_line(ui, tu, t, u, m.rapid);
    } else {
        kerf_picture(ui, tu, u);
    }
    if t != Test::Kerf {
        ui.checkbox(&mut tu.cut_free, "Cut the coupon out, so you can turn it over");
    }

    // The program.
    match tu.job(t, &app.lib, &app.doc.machine, u) {
        Ok(job) => {
            ui.horizontal_wrapped(|ui| {
                let save = egui::Button::new(RichText::new(app.save_label()).strong()).fill(theme::ACCENT_DIM);
                if ui.add(save).on_hover_text("Save this test's program for your table").clicked() {
                    *act = Some(Do::Program(t, false));
                }
                if ui.button("Dry run").on_hover_text("The same moves with the torch off. Run this first on a table you haven't used before.").clicked() {
                    *act = Some(Do::Program(t, true));
                }
                let n = job.toolpath.cuts.len();
                let s = job.seconds(&m);
                let time = if s < 100.0 { format!("{s:.0} seconds") } else { format!("{:.0} minutes", s / 60.0) };
                dim(ui, format!("{n} pierces, about {time}{}", if job.how == How::Stops { " plus the stops" } else { "" }));
            });
        }
        Err(e) => {
            ui.label(RichText::new(e).color(theme::WARN));
        }
    }

    theme::section_label(ui, "At the table");
    for (i, s) in tu.steps(t, &app.lib, &app.doc.machine, u).iter().enumerate() {
        ui.horizontal_top(|ui| {
            ui.label(RichText::new(format!("{}.", i + 1)).color(theme::TEXT_DIM));
            ui.add(egui::Label::new(s).wrap());
        });
    }
    theme::section_label(ui, if t == Test::Kerf { "Measure" } else { "Turn it over and look" });
    for (i, (what, looks)) in t.signs().into_iter().enumerate() {
        ui.horizontal_top(|ui| {
            let c = if t == Test::Kerf { theme::TEXT } else { [theme::WARN, theme::OK, theme::ERR][i] };
            ui.scope(|ui| {
                ui.set_min_width(68.0);
                ui.label(RichText::new(what).color(c));
            });
            ui.add(egui::Label::new(looks).wrap());
        });
    }
    if t == Test::Kerf {
        ui.add_space(4.0);
        kerf_result(ui, tu, u);
    }
}

/// Which line was best: how to choose, or the one that was chosen.
fn picked_line(ui: &mut egui::Ui, tu: &mut Tuning, t: Test, u: Units, fastest: f64) {
    let picked = tu.ladder(t).and_then(|l| l.picked);
    match picked {
        None => {
            let so_far = if tu.done(t) { format!("{} so far. ", t.show(t.value(&tu.tool), u)) } else { String::new() };
            ui.label(RichText::new(format!("{so_far}After cutting it, click the best line in the picture. {}", t.choose())).color(theme::ACCENT));
        }
        Some(i) => {
            let v = t.value(&tu.tool);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("✔ Line {}: {}", i + 1, t.show(v, u))).strong().color(theme::OK));
                if let Some(l) = tu.ladder(t).and_then(|l| l.closer(t, u, fastest))
                    && ui.button(format!("Closer look around {}", t.short(v, u))).on_hover_text("Another coupon with smaller steps round the line you picked").clicked()
                    && let Some(x) = tu.ladder_mut(t)
                {
                    *x = l;
                }
            });
        }
    }
}

/// The coupon as it's cut, with each line's value. Click a line to pick it.
fn coupon_picture(ui: &mut egui::Ui, tu: &mut Tuning, t: Test, u: Units) {
    let c = tu.coupon(t, u);
    let (size, Some(l)) = (c.size(), tu.ladder(t).copied()) else { return };
    let values = l.values(t, u);
    let w = ui.available_width().min(520.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 176.0), Sense::click());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 5.0, theme::CANVAS);
    // Stretched to fill the width: it's to read, not to scale.
    let area = rect.shrink2(vec2(8.0, 8.0));
    let at = |q: V2| pos2(area.left() + (q.x / size.x) as f32 * area.width(), area.bottom() - (q.y / size.y) as f32 * area.height());
    let outline: Vec<_> = c.outline.iter().map(|q| at(*q)).collect();
    p.add(Shape::convex_polygon(outline, theme::SHEET, if tu.cut_free { Stroke::new(1.5, theme::CUT_OUTER) } else { Stroke::NONE }));
    let col = if c.lines.len() > 1 { (at(c.lines[1].0).x - at(c.lines[0].0).x) / 2.0 } else { area.width() / 2.0 };
    let over = resp.hover_pos().and_then(|h| c.lines.iter().position(|q| (at(q.0).x - h.x).abs() <= col));
    for (i, (a, b)) in c.lines.iter().enumerate() {
        let (a, b) = (at(*a) - vec2(0.0, 12.0), at(*b) + vec2(0.0, 10.0));
        let (color, width) = if l.picked == Some(i) {
            (theme::OK, 4.0)
        } else if over == Some(i) {
            (theme::HOVER, 3.0)
        } else {
            (theme::CUT_OPEN, 2.0)
        };
        p.line_segment([a, b], Stroke::new(width, color));
        p.circle_filled(a, 3.0, theme::PIERCE);
        let text = |at, anchor, s: String, size: f32, c: Color32| {
            p.text(at, anchor, s, FontId::proportional(size), c);
        };
        text(b - vec2(0.0, 1.0), Align2::CENTER_BOTTOM, (i + 1).to_string(), 11.0, theme::TEXT_DIM);
        text(a + vec2(0.0, 5.0), Align2::CENTER_TOP, t.short(values[i], u), 12.0, if l.picked == Some(i) { theme::OK } else { theme::TEXT });
    }
    if let Some(i) = over {
        if resp.clicked() {
            tu.pick(t, i, u);
        }
        resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Line {}: {}. Click if this one is the best.", i + 1, t.show(values[i], u)));
    }
    dim(ui, "Line 1 is on the tall side, even when the coupon is upside down.");
}

fn kerf_picture(ui: &mut egui::Ui, tu: &Tuning, u: Units) {
    let k = &tu.kerf;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(520.0), 170.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 5.0, theme::CANVAS);
    let mid = rect.center() - vec2(0.0, 9.0);
    let half = 66.0;
    let r = egui::Rect::from_center_size(mid, vec2(2.0 * half, 2.0 * half));
    p.rect(r, 0.0, theme::SHEET, Stroke::new(1.5, theme::CUT_OUTER), egui::StrokeKind::Middle);
    let radius = half * (k.hole / k.square) as f32;
    p.circle(mid, radius, theme::CANVAS, Stroke::new(1.5, theme::CUT_HOLE));
    // Where the caliper goes.
    let dim_line = |a: egui::Pos2, b: egui::Pos2| {
        p.line_segment([a, b], Stroke::new(1.0, theme::ACCENT));
        for (q, s) in [(a, 1.0), (b, -1.0)] {
            p.line_segment([q, q + vec2(5.0 * s, -3.0)], Stroke::new(1.0, theme::ACCENT));
            p.line_segment([q, q + vec2(5.0 * s, 3.0)], Stroke::new(1.0, theme::ACCENT));
        }
    };
    dim_line(mid - vec2(radius, 0.0), mid + vec2(radius, 0.0));
    let y = r.bottom() + 8.0;
    dim_line(pos2(r.left(), y), pos2(r.right(), y));
    let font = FontId::proportional(12.0);
    p.text(mid - vec2(0.0, 3.0), Align2::CENTER_BOTTOM, Test::Kerf.show(k.hole, u), font.clone(), theme::TEXT);
    p.text(pos2(r.right() + 8.0, y), Align2::LEFT_CENTER, Test::Kerf.show(k.square, u), font, theme::TEXT);
}

fn kerf_result(ui: &mut egui::Ui, tu: &mut Tuning, u: Units) {
    egui::Grid::new("tune_kerf").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        let k = &mut tu.kerf;
        let was = *k;
        ui.label("Square measures");
        len_edit(ui, "", &mut k.measured_square, u);
        ui.end_row();
        ui.label("Hole measures");
        len_edit(ui, "", &mut k.measured_hole, u);
        ui.end_row();
        ui.label("Program allowed for").on_hover_text("The kerf that was in the program you cut. Filled in when you save it.");
        len_edit(ui, "", &mut k.cut_with, u);
        ui.end_row();
        if *k != was {
            k.used = false;
        }
    });
    let r = tu.kerf.reading(u);
    if tu.kerf.used {
        ui.label(RichText::new(format!("✔ Kerf: {}", Test::Kerf.show(tu.tool.kerf, u))).strong().color(theme::OK));
    } else if !tu.kerf.measured() {
        dim(ui, "Type in what your calipers say.");
        // It can also come out exactly right.
        if ui.small_button("They're exactly right").on_hover_text("The square and the hole came out the size they should be, so the kerf is right as it is").clicked() {
            tu.use_kerf(u);
        }
    } else if let Some(w) = &r.wrong {
        ui.label(RichText::new(w).color(theme::ERR));
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("Your kerf is {}", Test::Kerf.show(r.kerf, u))).strong().color(theme::ACCENT));
            if ui.button("Use it").clicked() {
                tu.use_kerf(u);
            }
        });
        dim(ui, format!("The square says {}, the hole says {}.", Test::Kerf.show(r.from_square, u), Test::Kerf.show(r.from_hole, u)));
    }
    if r.wrong.is_none()
        && let Some(c) = r.caution
    {
        ui.label(RichText::new(c).small().color(theme::WARN));
    }
}

fn save_step(app: &mut App, ui: &mut egui::Ui, tu: &Tuning, act: &mut Option<Do>) {
    let u = app.doc.units;
    let t = &tu.tool;
    egui::Grid::new("tune_sum").num_columns(3).striped(true).spacing([14.0, 6.0]).show(ui, |ui| {
        for test in Test::ALL {
            ui.label(test.label());
            ui.label(RichText::new(test.show(test.value(t), u)).strong());
            if tu.done(test) {
                ui.label(RichText::new("✔ from your test cut").color(theme::OK));
            } else {
                ui.label(RichText::new("not tested").color(theme::TEXT_DIM));
            }
            ui.end_row();
        }
        ui.label("Pierce height");
        ui.label(RichText::new(Test::Height.show(t.pierce_height, u)).strong());
        ui.label("");
        ui.end_row();
    });
    ui.add_space(6.0);
    let given = tu.row_name(u);
    let mut name = app.dialogs.tune.name.clone().unwrap_or_else(|| given.clone());
    ui.label("Name in your cut charts");
    if ui.add(egui::TextEdit::singleline(&mut name).desired_width(320.0)).changed() {
        app.dialogs.tune.name = (name != given).then(|| name.clone());
    }
    if app.lib.tools.iter().any(|x| x.name == name.trim()) {
        dim(ui, "There's already a row with this name. Saving replaces it.");
    }
    let sheet = &app.doc.sheet;
    let fits = !t.has_spec() || (same_material(&t.material, &sheet.material) && same_thickness(t.thickness, sheet.thickness));
    let any = Test::ALL.into_iter().any(|x| tu.done(x));
    ui.horizontal_wrapped(|ui| {
        let ready = any && !name.trim().is_empty();
        if ui.add_enabled(ready && fits, egui::Button::new(RichText::new("Save and use in this drawing").strong())).clicked() {
            *act = Some(Do::SaveRow { name: name.clone(), in_drawing: true });
        }
        if ui.add_enabled(ready, egui::Button::new("Just save")).clicked() {
            *act = Some(Do::SaveRow { name: name.clone(), in_drawing: false });
        }
    });
    if !any {
        dim(ui, "Nothing tested yet: do at least one test first.");
    } else if !fits {
        dim(ui, "This drawing's sheet is another metal or thickness, so the row can't be used in it.");
    }
    if app.post().is_some_and(|p| p.controller_z) {
        ui.add_space(4.0);
        ui.label(RichText::new("Your table keeps the heights and the pierce delay itself, so type those on its screen when you cut this metal. The speed and kerf are in every program.").color(theme::WARN));
    }
}

/// Save one test's program.
fn save_program(app: &mut App, t: Test, dry: bool) {
    let u = app.doc.units;
    let Some(tu) = app.dialogs.tune.now.clone() else { return };
    let ext = app.post().map_or("nc".to_string(), |p| p.extension.clone());
    // "speed-test-3-16in", so the right test goes on the right scrap.
    let thick = thickness_name(&tu.tool.material, tu.tool.thickness).unwrap_or_else(|| Test::Height.show(tu.tool.thickness, u));
    let thick: String = thick.replace('"', "in").chars().filter(|c| *c != ' ').map(|c| if c.is_alphanumeric() || c == '.' { c } else { '-' }).collect();
    let stem = format!("{}-{thick}{}", t.slug(), if dry { "-DRYRUN" } else { "" });
    let program = tu.job(t, &app.lib, &app.doc.machine, u).and_then(|j| j.program(&app.lib, &stem, dry));
    match program {
        Err(e) => app.error(e),
        Ok(g) => {
            let Some(path) = gcode_path(&format!("Save the {} test", t.label().to_lowercase()), &stem, &ext) else { return };
            match crate::files::write(&path, &g) {
                Err(e) => app.error(format!("couldn't write {}: {e}", path.display())),
                Ok(()) => {
                    if t == Test::Kerf
                        && !dry
                        && let Some(tu) = &mut app.dialogs.tune.now
                    {
                        tu.kerf_was_cut();
                    }
                    app.status(format!("{} · cut it on scrap, with the cutter at {:.0} A", crate::files::shown(&path), tu.tool.amps));
                }
            }
        }
    }
}

/// Put the finished row in the cut charts, and in this drawing's operations if asked.
fn save_row(app: &mut App, name: &str, in_drawing: bool) {
    let Some(tu) = &app.dialogs.tune.now else { return };
    let row = tu.row(name);
    app.lib.tools.retain(|x| x.name != row.name);
    app.lib.tools.push(row.clone());
    let mut said = format!("\"{}\" is in your cut charts now", row.name);
    if in_drawing {
        app.checkpoint();
        let n = use_row(&mut app.doc, &row);
        if n > 0 {
            said += ", and this drawing uses it";
        } else {
            app.rollback();
        }
    }
    app.status(said);
}

/// Give the row to the operation that cuts the parts out, and to any other that used the same row
/// as that one. Returns how many.
fn use_row(doc: &mut sheetforge_core::Document, row: &Tool) -> usize {
    let cuts = |o: &sheetforge_core::cam::Operation| o.side != CutSide::OnLine;
    let Some(main) = doc.operations.iter().find(|o| o.enabled && cuts(o)).or(doc.operations.iter().find(|o| cuts(o))).map(|o| o.tool.name.clone()) else { return 0 };
    let mut n = 0;
    for o in doc.operations.iter_mut().filter(|o| cuts(o) && o.tool.name == main) {
        // How this drawing drives the torch stays as it was; the numbers change.
        let (thc, ihs) = (o.tool.thc, o.tool.ihs);
        o.tool = Tool { thc, ihs, ..row.clone() };
        n += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheetforge_core::cam::Operation;

    #[test]
    fn the_new_row_goes_to_the_cuts_that_used_the_old_one() {
        let mut doc = sheetforge_core::Document::default();
        let op = |name: &str, side: CutSide| Operation { side, tool: Tool { name: name.into(), thc: false, ..Default::default() }, ..Default::default() };
        doc.operations = vec![op("etch", CutSide::OnLine), op("a", CutSide::Auto), op("b", CutSide::Auto), op("a", CutSide::Inside)];
        let row = Tool { name: "tuned".into(), feed: 1234.0, thc: true, ..Default::default() };
        assert_eq!(use_row(&mut doc, &row), 2);
        assert_eq!(doc.operations.iter().map(|o| o.tool.name.as_str()).collect::<Vec<_>>(), ["etch", "tuned", "b", "tuned"]);
        assert!(doc.operations[1].tool.feed == 1234.0 && !doc.operations[1].tool.thc);
        assert_eq!(use_row(&mut sheetforge_core::Document { operations: vec![op("etch", CutSide::OnLine)], ..Default::default() }, &row), 0);
    }

    #[test]
    fn the_steps_lead_from_start_to_save() {
        let mut s = Step::Start;
        let mut n = 1;
        while let Some(x) = s.next() {
            s = x;
            n += 1;
        }
        assert_eq!((s, n), (Step::Save, 6));
    }
}
