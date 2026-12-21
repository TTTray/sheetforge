//! Side panels: object tree / operations (left), properties (right).

use crate::app::{App, LeftTab, feed_edit, font_combo, len_edit};
use crate::canvas::View;
use crate::theme::{self, section_label};
use egui::{RichText, Shape, Stroke};
use sheetforge_core::cam::{CutSide, LeadKind, Operation, StartMode};
use sheetforge_core::doc::Prim;
use sheetforge_core::geom::{V2, Xform, v2};
use sheetforge_core::import::GcodePreview;
use sheetforge_core::text::Align;
use sheetforge_core::{Id, Units};

pub fn left_panel(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        for (t, name, tip) in [
            (LeftTab::Objects, "Objects", "Layers and every shape in the drawing. Click a group to select it; ▸ opens it to pick single shapes."),
            (LeftTab::Operations, "Operations", "How each layer is cut: cut chart (kerf, feed, heights), leads, tabs, corner lock and hole size groups."),
            (LeftTab::Parts, "Parts", "Your saved parts library: save a selection, then insert it into any job."),
        ] {
            let sel = app.left_tab == t;
            let btn = egui::Button::new(RichText::new(name).strong().color(if sel { egui::Color32::WHITE } else { theme::TEXT }))
                .min_size(egui::vec2(78.0, 24.0))
                .corner_radius(5.0)
                .fill(if sel { theme::ACCENT_DIM } else { theme::PANEL_HI })
                .stroke(egui::Stroke::new(1.0, if sel { theme::ACCENT } else { theme::BORDER }));
            if ui.add(btn).on_hover_text(tip).clicked() {
                app.left_tab = t;
            }
        }
    });
    ui.separator();
    // Layer and operation edits here (rename, colour, cut/ref, visibility, reorder, settings)
    // get an undo step, like the properties panel. Buttons that record their own step are left
    // alone. Layers and operations are small, so this costs next to nothing per frame.
    let (layers, ops, groups) = (app.doc.layers.clone(), app.doc.operations.clone(), app.doc.groups.clone());
    let undo_before = app.undo_serial;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match app.left_tab {
        LeftTab::Objects => objects_tab(app, ui),
        LeftTab::Operations => operations_tab(app, ui),
        LeftTab::Parts => parts_tab(app, ui),
    });
    if app.undo_serial == undo_before && (app.doc.layers != layers || app.doc.operations != ops || app.doc.groups != groups) {
        let mut before = app.doc.clone();
        before.layers = layers;
        before.operations = ops;
        before.groups = groups;
        app.checkpoint_coalesce("left_panel", before);
    }
}

fn objects_tab(app: &mut App, ui: &mut egui::Ui) {
    section_label(ui, "Layers");
    let mut delete_layer: Option<Id> = None;
    let nlayers = app.doc.layers.len();
    let active = app.doc.layers.first().map(|l| l.id);
    for i in 0..nlayers {
        let l = app.doc.layers[i].clone();
        let count = app.doc.entities.iter().filter(|e| e.layer == l.id).count();
        ui.horizontal(|ui| {
            let mut col = egui::Color32::from_rgb(l.color[0], l.color[1], l.color[2]);
            if ui.color_edit_button_srgba(&mut col).on_hover_text("Layer colour on the drawing").changed() {
                app.doc.layers[i].color = [col.r(), col.g(), col.b()];
            }
            let mut vis = l.visible;
            if ui.checkbox(&mut vis, "").on_hover_text("Visible").changed() {
                app.doc.layers[i].visible = vis;
            }
            let mut name = l.name.clone();
            let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(90.0));
            if r.changed() {
                app.doc.layers[i].name = name;
            }
            ui.label(RichText::new(format!("{count}")).small().color(theme::TEXT_DIM)).on_hover_text("Shapes on this layer");
            if Some(l.id) == active {
                ui.label(RichText::new("●").color(theme::ACCENT)).on_hover_text("Active layer (new shapes go here)");
            } else if ui.small_button("◦").on_hover_text("Make active").clicked() {
                let layer = app.doc.layers.remove(i);
                app.doc.layers.insert(0, layer);
            }
            let mut locked = l.locked;
            if ui.toggle_value(&mut locked, "🔒").on_hover_text("Lock: shapes on this layer can't be selected or moved (still cut)").changed() {
                app.doc.layers[i].locked = locked;
            }
            let mut cut = l.cut;
            let (label, was) = (if l.cut { "✂" } else { "ref" }, l.cut);
            if ui.toggle_value(&mut cut, label).on_hover_text(if was { "Cut this layer (click to make it reference only: shown, not cut)" } else { "Reference only — not cut (bend lines, notes…). Click to cut it." }).changed() {
                app.doc.layers[i].cut = cut;
            }
            if nlayers > 1 && count == 0 && ui.small_button("×").on_hover_text("Delete this empty layer").clicked() {
                delete_layer = Some(l.id);
            }
        });
        if !app.sel.is_empty() && ui.small_button(format!("   Move selection → {}", l.name)).on_hover_text("Put the selected shapes on this layer").clicked() {
            app.checkpoint();
            for id in app.sel.clone() {
                if let Some(e) = app.doc.entity_mut(id) {
                    e.layer = l.id;
                }
            }
        }
    }
    if let Some(id) = delete_layer {
        app.doc.layers.retain(|l| l.id != id);
    }
    if ui.button("+ Layer").on_hover_text("New layer: use layers to cut things with different settings, or to keep reference lines that aren't cut").clicked() {
        let n = app.doc.layers.len() + 1;
        app.doc.add_layer(&format!("Layer {n}"));
    }
    ui.add_space(8.0);
    section_label(ui, &format!("Shapes ({})", app.doc.entities.len()));
    let u = app.doc.units;
    // Grouped listing: groups first, then loose.
    let mut shown_groups: Vec<Id> = vec![];
    let entities: Vec<(Id, Option<Id>, String, String)> = app
        .doc
        .entities
        .iter()
        .map(|e| {
            let bb = e.bbox();
            (e.id, e.group, e.kind_name(), if bb.is_empty() { "(empty)".to_string() } else { format!("{}×{}", u.fmt(bb.w()), u.fmt(bb.h())) })
        })
        .collect();
    let max_rows = 400;
    let mut rows = 0;
    for (k, (id, group, kind, size)) in entities.iter().enumerate() {
        if rows > max_rows {
            ui.label(RichText::new(format!("… {} more", entities.len().saturating_sub(k))).color(theme::TEXT_DIM));
            break;
        }
        if let Some(g) = group {
            if shown_groups.contains(g) {
                continue;
            }
            shown_groups.push(*g);
            let members: Vec<Id> = entities.iter().filter(|x| x.1 == Some(*g)).map(|x| x.0).collect();
            let name = app.doc.groups.iter().find(|x| x.id == *g).map(|x| x.name.clone()).unwrap_or_else(|| "Group".into());
            let all_sel = members.iter().all(|m| app.sel.contains(m));
            let some_sel = !all_sel && members.iter().any(|m| app.sel.contains(m));
            // Expand a group to pick its shapes one by one (opens by itself when one is picked).
            let open_id = egui::Id::NULL.with(("group_open", *g));
            let mut open = ui.ctx().data_mut(|d| d.get_temp::<bool>(open_id)).unwrap_or(false) || some_sel;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if ui.add(egui::Button::new(if open { "▾" } else { "▸" }).frame(false)).on_hover_text("Show the shapes in this group").clicked() {
                    open = !open;
                }
                let r = ui.selectable_label(all_sel, format!("▣ {name}  ({} shapes)", members.len())).on_hover_text(
                    "Click to select the whole group. ▸ lists its shapes so you can pick one without ungrouping. On the drawing: double-click a shape (or Alt+click) to pick it inside the group.",
                );
                if r.clicked() {
                    app.sel = members.clone();
                    app.ix.group_focus = None;
                }
            });
            ui.ctx().data_mut(|d| d.insert_temp(open_id, open));
            rows += 1;
            if open {
                for (k, m) in members.iter().enumerate() {
                    let Some((_, _, kind, size)) = entities.iter().find(|x| x.0 == *m) else { continue };
                    let sel = app.sel.contains(m);
                    ui.horizontal(|ui| {
                        ui.add_space(22.0);
                        if ui.selectable_label(sel, format!("{} {kind}  {size}", if k + 1 == members.len() { "└" } else { "├" })).clicked() {
                            app.ix.group_focus = Some(*g);
                            if ui.input(|i| i.modifiers.shift || i.modifiers.command) {
                                if sel {
                                    app.sel.retain(|x| x != m);
                                } else {
                                    app.sel.push(*m);
                                }
                            } else {
                                app.sel = vec![*m];
                            }
                        }
                    });
                    rows += 1;
                }
            }
            continue;
        }
        let sel = app.sel.contains(id);
        if ui.selectable_label(sel, format!("{kind}  {}", RichText::new(size).text())).clicked() {
            if ui.input(|i| i.modifiers.shift || i.modifiers.command) {
                if sel {
                    app.sel.retain(|x| x != id);
                } else {
                    app.sel.push(*id);
                }
            } else {
                app.sel = vec![*id];
            }
        }
        rows += 1;
    }
}

fn parts_tab(app: &mut App, ui: &mut egui::Ui) {
    section_label(ui, "Your parts library");
    let id = egui::Id::NULL.with("new_part_name");
    let mut name: String = ui.ctx().data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.add_enabled(!app.sel.is_empty(), egui::TextEdit::singleline(&mut name).hint_text("Name for selection").desired_width(130.0));
        if ui.add_enabled(!app.sel.is_empty() && !name.trim().is_empty(), egui::Button::new("Save")).clicked() {
            app.save_selection_as_part(&name);
            name.clear();
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(id, name));
    if app.sel.is_empty() {
        ui.label(RichText::new("Select shapes to save them as a reusable part.").small().color(theme::TEXT_DIM));
    }
    ui.add_space(6.0);
    let u = app.doc.units;
    let mut insert = None;
    let mut delete = None;
    for (i, p) in app.lib.parts.iter().enumerate() {
        egui::Frame::new().fill(theme::PANEL_LO).corner_radius(6).inner_margin(6).show(ui, |ui| {
            ui.horizontal(|ui| {
                // Tiny thumbnail.
                let (rect, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
                let sz = p.size();
                let sc = (36.0 / sz.x.max(sz.y).max(1e-6)) as f32;
                for c in &p.contours {
                    let pts: Vec<egui::Pos2> = c.flatten(0.5).iter().map(|q| egui::pos2(rect.min.x + 2.0 + q.x as f32 * sc, rect.max.y - 2.0 - q.y as f32 * sc)).collect();
                    ui.painter().add(Shape::line(pts, Stroke::new(1.0, theme::ACCENT)));
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(&p.name).strong());
                    ui.label(RichText::new(format!("{} × {} {}", u.fmt(sz.x), u.fmt(sz.y), u.suffix())).small().color(theme::TEXT_DIM));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").on_hover_text("Delete from library").clicked() {
                        delete = Some(i);
                    }
                    if ui.button("Insert").clicked() {
                        insert = Some(i);
                    }
                });
            });
        });
        ui.add_space(3.0);
    }
    if app.lib.parts.is_empty() {
        ui.label(RichText::new("No saved parts yet.").color(theme::TEXT_DIM));
    }
    if let Some(i) = insert {
        app.insert_part(i);
    }
    if let Some(i) = delete {
        let name = app.lib.parts[i].name.clone();
        let _ = sheetforge_core::library::delete_part(&crate::app::config_dir(), &name);
        app.lib.parts.remove(i);
    }
    remnants_section(app, ui);
}

/// Saved leftovers: pick one to cut from it.
fn remnants_section(app: &mut App, ui: &mut egui::Ui) {
    ui.add_space(10.0);
    section_label(ui, "Remnants");
    let u = app.doc.units;
    let mut use_it = None;
    let mut delete = None;
    for (i, r) in app.lib.remnants.iter().enumerate() {
        egui::Frame::new().fill(theme::PANEL_LO).corner_radius(6).inner_margin(6).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
                let sc = (36.0 / r.w.max(r.h).max(1e-6)) as f32;
                let to = |q: sheetforge_core::geom::V2| egui::pos2(rect.min.x + 2.0 + q.x as f32 * sc, rect.max.y - 2.0 - q.y as f32 * sc);
                let full = egui::Rect::from_two_pos(to(sheetforge_core::geom::V2::ZERO), to(sheetforge_core::geom::v2(r.w, r.h)));
                match &r.outline {
                    None => {
                        ui.painter().rect_filled(full, 0.0, theme::SHEET);
                    }
                    Some(c) => {
                        ui.painter().rect_stroke(full, 0.0, Stroke::new(1.0, theme::TEXT_DIM.gamma_multiply(0.4)), egui::StrokeKind::Middle);
                        let mut pts: Vec<egui::Pos2> = c.flatten(1.0).iter().map(|q| to(*q)).collect();
                        if let Some(f) = pts.first().copied() {
                            pts.push(f);
                        }
                        ui.painter().add(Shape::line(pts, Stroke::new(1.2, theme::ACCENT)));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").on_hover_text("Used up / thrown away").clicked() {
                        delete = Some(i);
                    }
                    let tip = if r.outline.is_some() { "Make this the sheet. It's the leftover around earlier parts: put that sheet back on the table where it was cut." } else { "Make this the sheet" };
                    if ui.button("Use").on_hover_text(tip).clicked() {
                        use_it = Some(i);
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.add(egui::Label::new(RichText::new(&r.name).strong()).truncate());
                        let area = u.from_mm(u.from_mm(r.area()));
                        let kind = if r.outline.is_some() { "shaped" } else { "strip" };
                        ui.add(egui::Label::new(RichText::new(format!("{:.0} sq {} · {kind} · {}", area, u.suffix(), r.date.split(' ').next().unwrap_or(""))).small().color(theme::TEXT_DIM)).truncate());
                    });
                });
            });
        });
        ui.add_space(3.0);
    }
    if app.lib.remnants.is_empty() {
        ui.label(RichText::new("No remnants yet. After nesting, Nest ▸ Keep leftover saves what's left of a sheet.").small().color(theme::TEXT_DIM));
    }
    if let Some(i) = use_it {
        app.checkpoint();
        let r = app.lib.remnants[i].clone();
        app.doc.sheet.use_remnant(&r);
        app.doc.sheet_count = 1;
        app.status(format!("Sheet is now the remnant \"{}\"", r.name));
        app.zoom_extents();
    }
    if let Some(i) = delete {
        app.lib.remnants.remove(i);
        let _ = sheetforge_core::library::save_remnants(&crate::app::config_dir(), &app.lib.remnants);
    }
}

fn operations_tab(app: &mut App, ui: &mut egui::Ui) {
    section_label(ui, "Cut operations (run top to bottom)");
    let mut swap: Option<(usize, usize)> = None;
    let mut remove: Option<usize> = None;
    let n = app.doc.operations.len();
    for i in 0..n {
        let op = &mut app.doc.operations[i];
        let sel = app.selected_op == Some(i);
        egui::Frame::new()
            .fill(if sel { theme::PANEL_HI } else { theme::PANEL_LO })
            .corner_radius(6)
            .inner_margin(6)
            .stroke(Stroke::new(1.0, if sel { theme::ACCENT_DIM } else { theme::BORDER }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut op.enabled, "");
                    let r = ui.selectable_label(sel, RichText::new(&op.name).strong());
                    if r.clicked() {
                        app.selected_op = Some(i);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").on_hover_text("Remove").clicked() {
                            remove = Some(i);
                        }
                        if i + 1 < n && ui.small_button("↓").clicked() {
                            swap = Some((i, i + 1));
                        }
                        if i > 0 && ui.small_button("↑").clicked() {
                            swap = Some((i, i - 1));
                        }
                    });
                });
                let u = app.doc.units;
                ui.label(
                    RichText::new(format!(
                        "{:?} · kerf {} · {} {} · {}A",
                        op.side,
                        u.fmt(op.tool.kerf),
                        (u.from_mm(op.tool.feed)).round(),
                        u.feed_suffix(),
                        op.tool.amps
                    ))
                    .small()
                    .color(theme::TEXT_DIM),
                );
            });
        ui.add_space(3.0);
    }
    if let Some((a, b)) = swap {
        app.doc.operations.swap(a, b);
        app.selected_op = Some(b);
    }
    if let Some(i) = remove {
        app.checkpoint();
        app.doc.operations.remove(i);
        app.selected_op = None;
    }
    ui.horizontal(|ui| {
        if ui.button("+ Cut").on_hover_text("Another cutting operation (for example different settings for one layer)").clicked() {
            app.checkpoint();
            let mut op = app.main_cut_op().unwrap_or_default();
            op.name = format!("Cut {}", app.doc.operations.len() + 1);
            app.doc.operations.push(op);
            app.selected_op = Some(app.doc.operations.len() - 1);
        }
        if ui.button("+ Etch / mark").on_hover_text("Mark lines on the metal (part numbers, bend lines) before cutting. It etches only the shapes on its own \"Etch\" layer; selected shapes are moved there.").clicked() {
            app.checkpoint();
            // Its own layer, which all-layer cut operations skip: etched, never cut out.
            let layer = app.doc.layer_named("Etch");
            if let Some(l) = app.doc.layers.iter_mut().find(|l| l.id == layer) {
                l.cut = false;
            }
            let moved = app.sel.len();
            for id in app.sel.clone() {
                if let Some(e) = app.doc.entity_mut(id) {
                    e.layer = layer;
                }
            }
            let mut op = Operation { name: "Etch".into(), side: CutSide::OnLine, layers: vec![layer], ..Default::default() };
            if let Some(t) = app.lib.tools.iter().find(|t| t.name.starts_with("Etch")) {
                op.tool = t.clone();
            }
            op.lead_in.kind = LeadKind::None;
            op.lead_out.kind = LeadKind::None;
            op.overcut = 0.0;
            app.doc.operations.insert(0, op);
            app.selected_op = Some(0);
            app.status(if moved > 0 {
                format!("Etch operation added: {moved} selected shape(s) moved to the Etch layer. Turn the cutter's amps down for etching.")
            } else {
                "Etch operation added: put the lines to mark on the Etch layer (select them, then Objects ▸ Move selection → Etch).".into()
            });
        }
    });
    ui.add_space(6.0);
    ui.label(RichText::new("Operations run top to bottom. Etching goes first, so marking happens before parts fall free.").small().color(theme::TEXT_DIM));
}

/// The parts of the document the properties panel can change, captured cheaply each frame
/// (the selection, not every shape), so big drawings don't get cloned 60× a second.
struct PanelSnap {
    sheet: sheetforge_core::doc::Sheet,
    units: Units,
    machine: String,
    layers: Vec<sheetforge_core::doc::Layer>,
    operations: Vec<Operation>,
    groups: Vec<sheetforge_core::doc::Group>,
    underlay: Option<sheetforge_core::doc::Underlay>,
    sheet_count: usize,
    selected: Vec<sheetforge_core::doc::Entity>,
}

impl PanelSnap {
    fn take(app: &App) -> PanelSnap {
        PanelSnap {
            sheet: app.doc.sheet.clone(),
            units: app.doc.units,
            machine: app.doc.machine.clone(),
            layers: app.doc.layers.clone(),
            operations: app.doc.operations.clone(),
            groups: app.doc.groups.clone(),
            underlay: app.doc.underlay.clone(),
            sheet_count: app.doc.sheet_count,
            selected: {
                let sel = sheetforge_core::doc::IdSet::new(&app.sel);
                app.doc.entities.iter().filter(|e| sel.has(e.id)).cloned().collect()
            },
        }
    }
    fn changed(&self, app: &App) -> bool {
        self.sheet != app.doc.sheet
            || self.units != app.doc.units
            || self.machine != app.doc.machine
            || self.layers != app.doc.layers
            || self.operations != app.doc.operations
            || self.groups != app.doc.groups
            || self.underlay != app.doc.underlay
            || self.sheet_count != app.doc.sheet_count
            || {
                // Same selected shapes, unchanged: one pass with an id index, not one search each.
                let sel = sheetforge_core::doc::IdSet::new(&app.sel);
                let now: Vec<&sheetforge_core::doc::Entity> = app.doc.entities.iter().filter(|e| sel.has(e.id)).collect();
                now.len() != self.selected.len() || now.iter().zip(&self.selected).any(|(a, b)| *a != b)
            }
    }
    /// Rebuild the document as it was before this frame's edits.
    fn restore_into(self, mut doc: sheetforge_core::Document) -> sheetforge_core::Document {
        doc.sheet = self.sheet;
        doc.units = self.units;
        doc.machine = self.machine;
        doc.layers = self.layers;
        doc.operations = self.operations;
        doc.groups = self.groups;
        doc.underlay = self.underlay;
        doc.sheet_count = self.sheet_count;
        let ids: Vec<Id> = self.selected.iter().map(|e| e.id).collect();
        // Selected entities go back to their old state (and anything the panel removed returns).
        doc.entities.retain(|e| !ids.contains(&e.id));
        doc.entities.extend(self.selected);
        doc
    }
}

pub fn right_panel(app: &mut App, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if app.sketch_edit.is_some() || app.ribbon == crate::app::Ribbon::Sketch {
            app.node_panel(ui);
            return;
        }
        if app.node_mode() {
            app.node_edit_panel(ui);
            return;
        }
        let snap = PanelSnap::take(app);
        let n_before = app.doc.entities.len();
        let undo_before = app.undo_serial;
        let key = if app.left_tab == LeftTab::Operations
            && let Some(i) = app.selected_op
            && i < app.doc.operations.len()
        {
            operation_editor(app, ui, i);
            format!("op{i}")
        } else {
            if app.sel.is_empty() {
                document_props(app, ui);
            } else {
                selection_props(app, ui);
            }
            "props".to_string()
        };
        // Buttons in the panel (delete, duplicate…) checkpoint themselves and change the count.
        // So do group/ungroup and the like: one undo step per change, not two.
        if app.doc.entities.len() == n_before && app.undo_serial == undo_before && snap.changed(app) {
            let before = snap.restore_into(app.doc.clone());
            app.checkpoint_coalesce(&key, before);
        }
    });
}

fn document_props(app: &mut App, ui: &mut egui::Ui) {
    let u = app.doc.units;
    let sheet_before = (app.doc.sheet.material.clone(), app.doc.sheet.thickness);
    ui.heading("Sheet & machine");
    ui.add_space(4.0);
    egui::Grid::new("docprops").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Machine").on_hover_text("Your table's profile: bed size, Z/THC/IHS, rapids and the 3D twin. Edit it in Cut (CAM) ▸ Machine.");
        let cur = app.doc.machine.clone();
        egui::ComboBox::from_id_salt("machine").width(170.0).selected_text(&cur).show_ui(ui, |ui| {
            for m in &app.lib.machines {
                ui.selectable_value(&mut app.doc.machine, m.name.clone(), &m.name);
            }
        });
        ui.end_row();
        ui.label("Post").on_hover_text("The G-code dialect for your controller (FireControl, LinuxCNC, GRBL…). Edit in Cut (CAM) ▸ Posts.");
        let m = app.machine();
        ui.label(RichText::new(&m.post).color(theme::TEXT_DIM));
        ui.end_row();
        ui.label("Sheet W").on_hover_text("Width of the sheet you're cutting from. The 2×2', 4×4'… buttons below set common sizes.");
        len_edit(ui, "", &mut app.doc.sheet.w, u);
        ui.end_row();
        ui.label("Sheet H").on_hover_text("Height (depth) of the sheet.");
        len_edit(ui, "", &mut app.doc.sheet.h, u);
        ui.end_row();
        ui.label("Material").on_hover_text("What the sheet is made of. Picks the matching cut chart entry (speed, amps, kerf) and the weight estimate.");
        egui::ComboBox::from_id_salt("material").selected_text(&app.doc.sheet.material).show_ui(ui, |ui| {
            for m in ["Mild steel", "Stainless", "Aluminum", "Brass", "Copper", "Galvanized"] {
                ui.selectable_value(&mut app.doc.sheet.material, m.to_string(), m);
            }
        });
        ui.end_row();
        ui.label("Thickness").on_hover_text("Sheet thickness. The 16 ga, 14 ga… buttons set common gauges. The cut chart follows it.");
        ui.horizontal(|ui| {
            len_edit(ui, "", &mut app.doc.sheet.thickness, u);
            if let Some(n) = sheetforge_core::library::thickness_name(&app.doc.sheet.material, app.doc.sheet.thickness) {
                ui.label(RichText::new(n).color(theme::TEXT_DIM));
            }
        });
        ui.end_row();
        ui.label("Sheets").on_hover_text("How many sheets this job uses. Nesting overflows onto sheet 2, 3…, and each sheet gets its own G-code file.");
        ui.horizontal(|ui| {
            let mut n = app.doc.sheet_count.max(1);
            if ui.add(egui::DragValue::new(&mut n).range(1..=50)).on_hover_text("Sheets in this job, side by side. Each one gets its own G-code file. Nesting fills them in order.").changed() {
                app.doc.sheet_count = n;
            }
            if n > 1 && ui.small_button("Drop empty").on_hover_text("Remove empty sheets from the end").clicked() {
                while app.doc.sheet_count > 1 && sheetforge_core::nest::parts_on_sheet(&app.doc, app.doc.sheet_count - 1).is_empty() {
                    app.doc.sheet_count -= 1;
                }
            }
        });
        ui.end_row();
    });
    if app.doc.sheet.outline.is_some() {
        ui.horizontal(|ui| {
            ui.label(RichText::new("✂ Shaped remnant").color(theme::ACCENT));
            if ui.small_button("Use the whole sheet").clicked() {
                app.doc.sheet.outline = None;
            }
        });
    }
    ui.horizontal(|ui| {
        for (name, w, h) in [("2×2'", 24.0, 24.0), ("4×4'", 48.0, 48.0), ("4×8'", 48.0, 96.0), ("Bed", 0.0, 0.0)] {
            if ui.small_button(name).clicked() {
                if w == 0.0 {
                    let m = app.machine();
                    app.doc.sheet.w = m.bed_w;
                    app.doc.sheet.h = m.bed_h;
                } else {
                    app.doc.sheet.w = w * 25.4;
                    app.doc.sheet.h = h * 25.4;
                }
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        let mat = app.doc.sheet.material.clone();
        let g = |n: u32| sheetforge_core::library::gauge_in(&mat, n).unwrap_or(0.0);
        for (name, t) in [("16 ga", g(16)), ("14 ga", g(14)), ("11 ga", g(11)), ("3/16", 0.1875), ("1/4", 0.25), ("3/8", 0.375)] {
            let on = (app.doc.sheet.thickness - t * 25.4).abs() < 0.01;
            if ui.selectable_label(on, RichText::new(name).small()).on_hover_text(format!("{t:.4} in ({:.2} mm)", t * 25.4)).clicked() {
                app.doc.sheet.thickness = t * 25.4;
            }
        }
    });
    // The sheet changed: bring the cut chart along (only operations still on an unmodified
    // chart entry, so tuned settings are never overwritten).
    if (app.doc.sheet.material.clone(), app.doc.sheet.thickness) != sheet_before {
        follow_sheet(app);
    }
    chart_mismatch_note(app, ui);
    if let Some(mut ul) = app.doc.underlay.clone() {
        ui.add_space(8.0);
        section_label(ui, "Reference image");
        ui.label(RichText::new(std::path::Path::new(&ul.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).small().color(theme::TEXT_DIM));
        egui::Grid::new("underlay").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Show");
            ui.checkbox(&mut ul.visible, "");
            ui.end_row();
            ui.label("Width");
            len_edit(ui, "", &mut ul.width, u);
            ui.end_row();
            ui.label("X / Y");
            ui.horizontal(|ui| {
                len_edit(ui, "", &mut ul.pos.x, u);
                len_edit(ui, "", &mut ul.pos.y, u);
            });
            ui.end_row();
            ui.label("Opacity").on_hover_text("How see-through the reference picture is.");
            ui.add(egui::Slider::new(&mut ul.opacity, 0.05..=1.0));
            ui.end_row();
        });
        let mut remove = false;
        ui.horizontal(|ui| {
            if ui.button("Trace it…").on_hover_text("Open the image-to-paths tools on this picture").clicked() {
                app.dialogs.open_trace(std::path::Path::new(&ul.path));
            }
            remove = ui.button("Remove").clicked();
        });
        ui.label(RichText::new("Trace by hand with Line, Spline or a sketch; the picture is never cut or exported.").small().color(theme::TEXT_DIM));
        app.doc.underlay = if remove { None } else { Some(ul) };
    }
    // Weight & cost estimate.
    let area_mm2: f64 = app.doc.entities.iter().flat_map(|e| e.contours.iter()).filter(|c| c.closed).map(|c| c.area()).sum::<f64>().abs();
    let density = match app.doc.sheet.material.as_str() {
        "Aluminum" => 2.70,
        "Brass" => 8.5,
        "Copper" => 8.96,
        "Stainless" => 8.0,
        _ => 7.85,
    }; // g/cm³
    ui.add_space(8.0);
    section_label(ui, "Job summary");
    let sheet_kg = app.doc.sheet.w * app.doc.sheet.h * app.doc.sheet.thickness * 1e-3 * density / 1000.0;
    ui.label(format!("Sheet weight ≈ {:.1} lb ({:.1} kg)", sheet_kg * 2.2046, sheet_kg));
    let _ = area_mm2;
    if let Some(tp) = &app.toolpath {
        let m = app.machine();
        let st = tp.stats(&app.doc, m.rapid, m.touch_off_time());
        ui.label(format!("{} cuts · {} pierces", tp.cuts.len(), st.pierces));
        ui.label(format!("Cut length {} {} · rapids {} {}", u.fmt(st.cut_length), u.suffix(), u.fmt(st.rapid_length), u.suffix()));
        ui.label(format!("Estimated time {}", sheetforge_core::util::fmt_duration(st.seconds)));
        let sets = st.pierces as f64 / 300.0;
        ui.label(RichText::new(format!("Consumables: ≈ {:.0}% of a tip/electrode set (~300 pierces each)", sets * 100.0)).small().color(theme::TEXT_DIM));
        for w in &tp.warnings {
            ui.label(RichText::new(format!("⚠ {w}")).color(theme::WARN).small());
        }
        for n in &tp.notes {
            ui.label(RichText::new(format!("✓ {n}")).color(theme::ACCENT).small());
        }
        if app.doc.sheet_count > 1 {
            let per = tp.split_sheets(&app.doc);
            let counts: Vec<String> = per.iter().enumerate().map(|(k, t)| format!("sheet {}: {} cuts", k + 1, t.cuts.len())).collect();
            ui.label(RichText::new(format!("{} sheets, one program each · {}", per.len(), counts.join(" · "))).small().color(theme::TEXT_DIM));
        }
    }
    ui.add_space(8.0);
    section_label(ui, "Getting started");
    ui.label(RichText::new("1. Import a DXF/SVG/image, draw, or Make a part\n2. Pick the material and thickness above (it picks the cut chart)\n3. Cut (CAM) ▸ Nest, Check, Preview cut\n4. Save .nc and load it in FireControl\n5. Set the amps it says on your cutter; test on scrap").color(theme::TEXT_DIM));
}

/// Switch every cutting operation still on a stock cut-chart entry to the entry for the
/// sheet's material and thickness (same cutter). Says what it did.
pub fn follow_sheet(app: &mut App) {
    let (mat, th) = (app.doc.sheet.material.clone(), app.doc.sheet.thickness);
    let mut switched: Option<sheetforge_core::cam::Tool> = None;
    for i in 0..app.doc.operations.len() {
        let op = &app.doc.operations[i];
        if op.side == sheetforge_core::cam::CutSide::OnLine || !app.lib.tools.iter().any(|t| *t == op.tool) {
            continue;
        }
        if let Some(t) = sheetforge_core::library::tool_for_sheet(&app.lib.tools, &op.tool.name, &mat, th)
            && t.name != op.tool.name
        {
            app.doc.operations[i].tool = t.clone();
            switched = Some(t.clone());
        }
    }
    if let Some(t) = switched {
        let u = app.doc.units;
        app.status(format!("Cut chart → {} ({:.0} A, {:.0} {}, kerf {} {}) — set the cutter to {:.0} A", t.name, t.amps, u.from_mm(t.feed), u.feed_suffix(), u.fmt(t.kerf), u.suffix(), t.amps));
    }
}

/// A warning under the sheet settings when an operation's cut chart is for another sheet.
fn chart_mismatch_note(app: &mut App, ui: &mut egui::Ui) {
    let found: Vec<_> = (0..app.doc.operations.len()).filter_map(|i| sheetforge_core::check::chart_mismatch(&app.doc, i, &app.lib.tools)).collect();
    for f in found {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("⚠ {}", f.msg)).small().color(theme::WARN));
            if let Some(fix) = &f.fix {
                let sheetforge_core::check::Fix::UseChart { tool, .. } = fix;
                if ui.small_button(format!("Use {tool}")).clicked() {
                    crate::dialogs::apply_fix(app, fix);
                }
            }
        });
    }
}

fn selection_props(app: &mut App, ui: &mut egui::Ui) {
    let u = app.doc.units;
    let n = app.sel.len();
    let bb = app.doc.bbox_of(&app.sel);
    ui.heading(if n == 1 { app.doc.entity(app.sel[0]).map(|e| e.kind_name()).unwrap_or_default() } else { format!("{n} objects") });
    ui.add_space(4.0);
    section_label(ui, "Position & size");
    let mut x = bb.min.x;
    let mut y = bb.min.y;
    let mut w = bb.w();
    let mut h = bb.h();
    let lock = ui.ctx().data_mut(|d| *d.get_temp_mut_or_insert_with(egui::Id::NULL.with("lock_aspect"), || true));
    let mut lock_v = lock;
    let mut xf: Option<Xform> = None;
    egui::Grid::new("selxf").num_columns(4).spacing([6.0, 6.0]).show(ui, |ui| {
        ui.label("X");
        if len_edit(ui, "", &mut x, u).changed() {
            xf = Some(Xform::translate(v2(x - bb.min.x, 0.0)));
        }
        ui.label("Y");
        if len_edit(ui, "", &mut y, u).changed() {
            xf = Some(Xform::translate(v2(0.0, y - bb.min.y)));
        }
        ui.end_row();
        ui.label("W");
        if len_edit(ui, "", &mut w, u).changed() && bb.w() > 1e-9 && w >= 1.27 {
            let sx = w / bb.w();
            let sy = if lock_v { sx } else { 1.0 };
            xf = Some(Xform::about(bb.min, Xform::scale(sx, sy)));
        }
        ui.label("H");
        if len_edit(ui, "", &mut h, u).changed() && bb.h() > 1e-9 && h >= 1.27 {
            let sy = h / bb.h();
            let sx = if lock_v { sy } else { 1.0 };
            xf = Some(Xform::about(bb.min, Xform::scale(sx, sy)));
        }
        ui.end_row();
    });
    if ui.checkbox(&mut lock_v, "Lock aspect ratio").changed() {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("lock_aspect"), lock_v));
    }
    ui.horizontal(|ui| {
        ui.label("Rotate").on_hover_text("Turn the selection by this many degrees about its centre (⟲ counter-clockwise, ⟳ clockwise). Or drag the round knob above the selection.");
        let mut ang: f64 = ui.ctx().data_mut(|d| *d.get_temp_mut_or_insert_with(egui::Id::NULL.with("rot_amt"), || 15.0));
        if ui.add(egui::DragValue::new(&mut ang).speed(1.0).suffix("°")).changed() {
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("rot_amt"), ang));
        }
        if ui.button("⟲").on_hover_text("Rotate CCW").clicked() {
            xf = Some(Xform::about(bb.center(), Xform::rotate(ang.to_radians())));
        }
        if ui.button("⟳").on_hover_text("Rotate CW").clicked() {
            xf = Some(Xform::about(bb.center(), Xform::rotate(-ang.to_radians())));
        }
    });
    ui.horizontal(|ui| {
        ui.label("Scale").on_hover_text("Grow or shrink the selection by a percentage about its centre. Or type a new W or H above.");
        let mut pct: f64 = ui.ctx().data_mut(|d| *d.get_temp_mut_or_insert_with(egui::Id::NULL.with("scale_amt"), || 100.0));
        if ui.add(egui::DragValue::new(&mut pct).speed(1.0).range(0.1..=10000.0).suffix(" %")).changed() {
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("scale_amt"), pct));
        }
        if ui.button("Apply").clicked() {
            let s = pct / 100.0;
            xf = Some(Xform::about(bb.center(), Xform::scale(s, s)));
        }
    });
    if let Some(xf) = xf {
        let ids = app.sel.clone();
        app.doc.transform_entities(&ids, &xf, app.fonts.as_deref());
    }

    // Parametric editing.
    if n == 1 {
        let id = app.sel[0];
        let fonts = app.fonts.clone();
        if let Some(e) = app.doc.entity_mut(id)
            && let Some(prim) = e.prim.clone()
        {
            ui.add_space(6.0);
            section_label(ui, "Shape");
            let mut p = prim.clone();
            if matches!(p, Prim::Sketch(_)) {
                if ui.button(RichText::new("Edit sketch").strong()).on_hover_text("Or double-click it on the drawing").clicked() {
                    app.node.open_next = Some(id);
                }
            } else {
                prim_editor(ui, &mut p, u, fonts.as_deref());
            }
            if p != prim {
                let cs = p.build(fonts.as_deref());
                if !cs.is_empty() {
                    e.contours = cs;
                    e.prim = Some(p);
                }
            }
        }
    }
    ui.add_space(6.0);
    section_label(ui, "Info");
    let (mut closed, mut open, mut verts) = (0, 0, 0);
    let mut outlines = vec![];
    let mut perim = 0.0;
    for e in app.doc.entities.iter().filter(|e| app.sel.contains(&e.id)) {
        for c in &e.contours {
            if c.closed {
                closed += 1;
                outlines.push(c);
            } else {
                open += 1;
            }
            verts += c.verts.len();
            perim += c.length();
        }
    }
    ui.label(format!("{closed} closed, {open} open paths · {verts} vertices"));
    ui.label(format!("Cut length {} {}", u.fmt(perim), u.suffix()));
    if closed > 0 {
        let a = sheetforge_core::geom::net_area(&outlines) / u.scale() / u.scale();
        ui.label(format!("Net area {:.3} {}²", a, u.suffix()));
    }
    if open > 0 {
        ui.label(RichText::new("Open paths are cut on the line. Modify ▸ Combine ▸ Join open paths closes gaps.").small().color(theme::WARN));
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if ui.button("Duplicate").clicked() {
            app.duplicate_selection();
        }
        if ui.button("Delete").clicked() {
            app.delete_selection();
        }
        if ui.button("Group").clicked() {
            app.group_selection();
        }
        if ui.button("Ungroup").clicked() {
            app.ungroup_selection();
        }
        if ui.button("Explode").clicked() {
            app.explode_selection();
        }
    });
    lead_editor(app, ui);
}

/// Per-shape lead-in and start point, for the selection.
fn lead_editor(app: &mut App, ui: &mut egui::Ui) {
    use sheetforge_core::cam::{Lead, LeadKind};
    if app.sel.is_empty() {
        return;
    }
    let u = app.doc.units;
    let op_lead = app.doc.operations.first().map(|o| o.lead_in).unwrap_or(Lead::arc(0.15 * 25.4));
    let first = app.sel.iter().find_map(|id| app.doc.entity(*id)).map(|e| e.lead_in);
    let Some(cur) = first else { return };
    let mixed = app.sel.iter().filter_map(|id| app.doc.entity(*id)).any(|e| e.lead_in != cur);
    ui.add_space(8.0);
    section_label(ui, "Lead-in & start");
    let mut choice = match cur {
        None => 0,
        Some(l) => match l.kind {
            LeadKind::Arc => 1,
            LeadKind::Line => 2,
            LeadKind::None => 3,
        },
    };
    let before = choice;
    let mut len = cur.map(|l| l.length).unwrap_or(op_lead.length);
    let mut changed = false;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("leadsel").width(110.0).selected_text(if mixed { "Mixed" } else { ["From operation", "Arc", "Line", "None (pierce on line)"][choice] }).show_ui(ui, |ui| {
            for (i, n) in ["From operation", "Arc", "Line", "None (pierce on line)"].iter().enumerate() {
                ui.selectable_value(&mut choice, i, *n);
            }
        });
        if choice == 1 || choice == 2 {
            changed |= len_edit(ui, "", &mut len, u).on_hover_text("Arc radius or line length").changed();
        }
    });
    if choice != before || changed {
        let new = match choice {
            0 => None,
            1 => Some(Lead { kind: LeadKind::Arc, length: len, angle: 90.0 }),
            2 => Some(Lead { kind: LeadKind::Line, length: len, angle: if op_lead.kind == LeadKind::Line { op_lead.angle } else { 90.0 } }),
            _ => Some(Lead { kind: LeadKind::None, length: 0.0, angle: 0.0 }),
        };
        // Dragging the length changes it every frame: one undo step for the whole drag.
        app.checkpoint_coalesce("lead_in", app.doc.clone());
        let ids = app.sel.clone();
        for id in ids {
            if let Some(e) = app.doc.entity_mut(id) {
                e.lead_in = new;
            }
        }
        app.show_toolpath = true;
    }
    let hints: usize = app.sel.iter().filter_map(|id| app.doc.entity(*id)).map(|e| e.start_hints.len()).sum();
    ui.horizontal(|ui| {
        if ui.button("Pick start point").on_hover_text("Click where the cut should start on each shape (right-click clears)").clicked() {
            app.set_tool(crate::canvas::Tool::StartPoint);
            app.show_toolpath = true;
        }
        if hints > 0 && ui.button("Auto start").on_hover_text("Forget picked start points").clicked() {
            app.checkpoint();
            let ids = app.sel.clone();
            for id in ids {
                if let Some(e) = app.doc.entity_mut(id) {
                    e.start_hints.clear();
                }
            }
        }
    });
    ui.label(RichText::new("Leads still never cross into the part or a neighbour: if one doesn't fit, it's shortened.").small().color(theme::TEXT_DIM));
}

fn angle_edit(ui: &mut egui::Ui, label: &str, rad: &mut f64) {
    ui.label(label);
    let mut d = rad.to_degrees();
    if ui.add(egui::DragValue::new(&mut d).speed(1.0).suffix("°")).changed() {
        *rad = d.to_radians();
    }
}

fn point_edit(ui: &mut egui::Ui, label: &str, p: &mut V2, u: Units) {
    ui.label(label);
    ui.horizontal(|ui| {
        len_edit(ui, "", &mut p.x, u);
        len_edit(ui, "", &mut p.y, u);
    });
}

fn prim_editor(ui: &mut egui::Ui, p: &mut Prim, u: Units, fonts: Option<&sheetforge_core::text::FontLib>) {
    // The grid remembers its column widths, so each kind of shape gets its own.
    egui::Grid::new(("prim", std::mem::discriminant(&*p))).num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
        match p {
            Prim::Sketch(_) => {}
            Prim::Line { a, b } => {
                point_edit(ui, "Start", a, u);
                ui.end_row();
                point_edit(ui, "End", b, u);
                ui.end_row();
            }
            Prim::Rect { a, b, radius } => {
                point_edit(ui, "Corner", a, u);
                ui.end_row();
                let mut w = b.x - a.x;
                let mut h = b.y - a.y;
                ui.label("Width");
                if len_edit(ui, "", &mut w, u).changed() {
                    b.x = a.x + w.max(0.001);
                }
                ui.end_row();
                ui.label("Height");
                if len_edit(ui, "", &mut h, u).changed() {
                    b.y = a.y + h.max(0.001);
                }
                ui.end_row();
                ui.label("Corner radius");
                len_edit(ui, "", radius, u);
                ui.end_row();
            }
            Prim::Circle { c, r } => {
                point_edit(ui, "Centre", c, u);
                ui.end_row();
                let mut d = *r * 2.0;
                ui.label("Diameter");
                if len_edit(ui, "", &mut d, u).changed() {
                    *r = (d / 2.0).max(0.001);
                }
                ui.end_row();
            }
            Prim::Arc { c, r, start, sweep } => {
                point_edit(ui, "Centre", c, u);
                ui.end_row();
                ui.label("Radius");
                len_edit(ui, "", r, u);
                ui.end_row();
                angle_edit(ui, "Start", start);
                ui.end_row();
                angle_edit(ui, "Sweep", sweep);
                ui.end_row();
            }
            Prim::Polygon { c, r, sides, rot } => {
                point_edit(ui, "Centre", c, u);
                ui.end_row();
                ui.label("Radius");
                len_edit(ui, "", r, u);
                ui.end_row();
                ui.label("Sides");
                ui.add(egui::DragValue::new(sides).range(3..=128));
                ui.end_row();
                angle_edit(ui, "Rotation", rot);
                ui.end_row();
            }
            Prim::Star { c, r_out, r_in, points, rot } => {
                point_edit(ui, "Centre", c, u);
                ui.end_row();
                ui.label("Outer R");
                len_edit(ui, "", r_out, u);
                ui.end_row();
                ui.label("Inner R");
                len_edit(ui, "", r_in, u);
                ui.end_row();
                ui.label("Points");
                ui.add(egui::DragValue::new(points).range(2..=128));
                ui.end_row();
                angle_edit(ui, "Rotation", rot);
                ui.end_row();
            }
            Prim::Slot { a, b, r } => {
                point_edit(ui, "End A", a, u);
                ui.end_row();
                point_edit(ui, "End B", b, u);
                ui.end_row();
                let mut w = *r * 2.0;
                ui.label("Width");
                if len_edit(ui, "", &mut w, u).changed() {
                    *r = (w / 2.0).max(0.001);
                }
                ui.end_row();
            }
            Prim::Ellipse { c, rx, ry, rot } => {
                point_edit(ui, "Centre", c, u);
                ui.end_row();
                ui.label("Radius X");
                len_edit(ui, "", rx, u);
                ui.end_row();
                ui.label("Radius Y");
                len_edit(ui, "", ry, u);
                ui.end_row();
                angle_edit(ui, "Rotation", rot);
                ui.end_row();
            }
            Prim::Text(t) => {
                ui.label("Text");
                ui.add(egui::TextEdit::multiline(&mut t.text).desired_rows(2).desired_width(170.0));
                ui.end_row();
                ui.label("Font");
                if let Some(f) = fonts {
                    font_combo(ui, "prim_font", &mut t.family, f);
                } else {
                    ui.label("loading…");
                }
                ui.end_row();
                ui.label("Cap height");
                len_edit(ui, "", &mut t.size, u);
                ui.end_row();
                ui.label("Style");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut t.bold, "Bold");
                    ui.checkbox(&mut t.italic, "Italic");
                });
                ui.end_row();
                ui.label("Spacing");
                len_edit(ui, "", &mut t.spacing, u);
                ui.end_row();
                ui.label("Line spacing");
                ui.add(egui::DragValue::new(&mut t.line_spacing).speed(0.01).range(0.5..=3.0));
                ui.end_row();
                ui.label("Align");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut t.align, Align::Left, "Left");
                    ui.selectable_value(&mut t.align, Align::Center, "Center");
                    ui.selectable_value(&mut t.align, Align::Right, "Right");
                });
                ui.end_row();
                ui.label("Bend on arc");
                ui.horizontal(|ui| {
                    let mut on = t.arc_radius != 0.0;
                    if ui.checkbox(&mut on, "").changed() {
                        t.arc_radius = if on { t.size * 4.0 } else { 0.0 };
                    }
                    if on {
                        len_edit(ui, "R", &mut t.arc_radius, u).on_hover_text("Negative radius puts the text under the arc");
                    }
                });
                ui.end_row();
                point_edit(ui, if t.arc_radius != 0.0 { "Arc centre" } else { "Position" }, &mut t.pos, u);
                ui.end_row();
                angle_edit(ui, "Rotation", &mut t.rotation);
                ui.end_row();
            }
        }
    });
}

fn operation_editor(app: &mut App, ui: &mut egui::Ui, i: usize) {
    let u = app.doc.units;
    let layers: Vec<(Id, String)> = app.doc.layers.iter().map(|l| (l.id, l.name.clone())).collect();
    let tools = app.lib.tools.clone();
    let mismatch = sheetforge_core::check::chart_mismatch(&app.doc, i, &tools);
    let op = &mut app.doc.operations[i];
    ui.heading("Operation");
    ui.add_space(4.0);
    egui::Grid::new("op").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Name").on_hover_text("A name for this operation, shown in the job sheet and as a comment in the G-code.");
        ui.text_edit_singleline(&mut op.name);
        ui.end_row();
        ui.label("Layers").on_hover_text("Which drawing layers this operation cuts. One operation per layer lets you cut etch lines before outlines, or use different settings.");
        ui.vertical(|ui| {
            let mut all = op.layers.is_empty();
            if ui.checkbox(&mut all, "All layers").changed() && all {
                op.layers.clear();
            }
            if !all || !op.layers.is_empty() {
                for (id, name) in &layers {
                    let mut on = op.layers.contains(id);
                    if ui.checkbox(&mut on, name).changed() {
                        if on {
                            op.layers.push(*id);
                        } else {
                            op.layers.retain(|x| x != id);
                        }
                    }
                }
            } else if ui.small_button("Pick layers…").clicked()
                && let Some((id, _)) = layers.first()
            {
                op.layers.push(*id);
            }
        });
        ui.end_row();
        ui.label("Cut side").on_hover_text("Which side of the line the torch runs on. Auto cuts outside part outlines and inside holes, so parts come out the drawn size.");
        egui::ComboBox::from_id_salt("side").selected_text(match op.side {
            CutSide::Auto => "Auto (outside parts, inside holes)",
            CutSide::Outside => "Outside",
            CutSide::Inside => "Inside",
            CutSide::OnLine => "On the line",
        }).width(200.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut op.side, CutSide::Auto, "Auto (outside parts, inside holes)");
            ui.selectable_value(&mut op.side, CutSide::Outside, "Outside");
            ui.selectable_value(&mut op.side, CutSide::Inside, "Inside");
            ui.selectable_value(&mut op.side, CutSide::OnLine, "On the line (etch / no kerf)");
        });
        ui.end_row();
    });
    ui.add_space(6.0);
    section_label(ui, "Cut chart");
    egui::ComboBox::from_id_salt("preset").width(260.0).selected_text(&op.tool.name).show_ui(ui, |ui| {
        for t in &tools {
            if ui.selectable_label(op.tool.name == t.name, &t.name).clicked() {
                op.tool = t.clone();
            }
        }
    });
    if let Some(f) = &mismatch {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("⚠ {}", f.msg)).small().color(theme::WARN));
            if let Some(sheetforge_core::check::Fix::UseChart { tool, .. }) = &f.fix
                && ui.small_button(format!("Use {tool}")).clicked()
                && let Some(t) = tools.iter().find(|t| &t.name == tool)
            {
                op.tool = t.clone();
            }
        });
    }
    egui::Grid::new("tool").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        let t = &mut op.tool;
        ui.label("Amps").on_hover_text("Cutter amperage from the cut chart. A note for you and the G-code; set the real amps on the plasma cutter.");
        ui.add(egui::DragValue::new(&mut t.amps).range(0.0..=400.0).suffix(" A"));
        ui.end_row();
        ui.label("Kerf width").on_hover_text("Width of the slot the arc cuts. The torch runs half a kerf off the line so parts come out true size. Measure it with Cut (CAM) ▸ Kerf wizard.");
        len_edit(ui, "", &mut t.kerf, u);
        ui.end_row();
        ui.label("Feed rate").on_hover_text("Cutting speed. Too fast: bevel and dross on the bottom that's hard to chip; too slow: wide kerf and slag balls.");
        feed_edit(ui, &mut t.feed, u);
        ui.end_row();
        ui.label("THC").on_hover_text("Torch height control: the controller holds cut height from arc voltage (H1 on, H0 off in FireControl).");
        ui.checkbox(&mut t.thc, "Torch height control (H1/H0)");
        ui.end_row();
        ui.label("IHS").on_hover_text("Initial height sense: touch the plate before each pierce so the pierce height is right even on warped sheet.");
        ui.checkbox(&mut t.ihs, "Touch off before each pierce");
        ui.end_row();
        ui.label("Pierce height").on_hover_text("Torch height while piercing. Higher than cut height so molten metal blowing back doesn't hit the nozzle.");
        len_edit(ui, "", &mut t.pierce_height, u);
        ui.end_row();
        ui.label("Pierce delay").on_hover_text("How long the torch waits at pierce height after firing, so the arc gets through before moving.");
        ui.add(egui::DragValue::new(&mut t.pierce_delay).range(0.0..=10.0).speed(0.01).suffix(" s"));
        ui.end_row();
        ui.label("Cut height").on_hover_text("Torch height while cutting. The cut chart value for your consumables and amps.");
        len_edit(ui, "", &mut t.cut_height, u);
        ui.end_row();
        ui.label("Plunge rate").on_hover_text("How fast Z moves down to cut height after the pierce.");
        feed_edit(ui, &mut t.plunge_rate, u);
        ui.end_row();
        ui.label("End delay").on_hover_text("Pause after the torch goes off at the end of a cut, before moving.");
        ui.add(egui::DragValue::new(&mut t.end_delay).range(0.0..=10.0).speed(0.01).suffix(" s"));
        ui.end_row();
    });
    if !op.tool.notes.is_empty() {
        ui.label(RichText::new(&op.tool.notes).small().color(theme::TEXT_DIM));
    }
    if ui.small_button("Save as new cut chart entry").on_hover_text("Keep these settings in your cut chart library, to pick again for other jobs").clicked() {
        let mut t = op.tool.clone();
        if !t.name.ends_with("(custom)") {
            t.name = format!("{} (custom)", t.name);
        }
        op.tool.name = t.name.clone();
        app.lib.tools.retain(|x| x.name != t.name);
        app.lib.tools.push(t.clone());
        let msg = match app.lib.save() {
            Ok(_) => format!("Saved \"{}\" to the cut chart", t.name),
            Err(e) => format!("⚠ Couldn't save the cut chart: {e}"),
        };
        app.status(msg);
        return;
    }
    ui.add_space(6.0);
    section_label(ui, "Leads");
    egui::Grid::new("leads").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        for (name, lead) in [("Lead-in", &mut op.lead_in), ("Lead-out", &mut op.lead_out)] {
            ui.label(name).on_hover_text(if name == "Lead-in" {
                "The approach from the pierce to the outline. The pierce makes a messy blob, so it's made in the scrap and the torch arcs or runs onto the line from there. Leads always stay in the scrap and never cross another part."
            } else {
                "How the torch leaves the outline at the end of the cut. Often None or short; a long lead-out can nick the part as it drops."
            });
            ui.horizontal(|ui| {
                ui.selectable_value(&mut lead.kind, LeadKind::None, "None");
                ui.selectable_value(&mut lead.kind, LeadKind::Line, "Line");
                ui.selectable_value(&mut lead.kind, LeadKind::Arc, "Arc");
            });
            ui.end_row();
            if lead.kind != LeadKind::None {
                ui.label(if lead.kind == LeadKind::Arc { "  radius" } else { "  length" });
                len_edit(ui, "", &mut lead.length, u);
                ui.end_row();
                ui.label(if lead.kind == LeadKind::Arc { "  sweep" } else { "  angle" });
                ui.add(egui::DragValue::new(&mut lead.angle).range(5.0..=180.0).suffix("°"));
                ui.end_row();
            }
        }
        ui.label("Overcut").on_hover_text("Keep cutting a little past the start point so the end of the cut fully meets the beginning (no nub).");
        len_edit(ui, "", &mut op.overcut, u);
        ui.end_row();
        ui.label("Start point").on_hover_text("Where each cut begins. Corners hide the lead-in mark best; Longest edge keeps it on a straight side.");
        egui::ComboBox::from_id_salt("start").selected_text(format!("{:?}", op.start)).show_ui(ui, |ui| {
            ui.selectable_value(&mut op.start, StartMode::Auto, "Auto (corner, else nearest)");
            ui.selectable_value(&mut op.start, StartMode::Corner, "Corner");
            ui.selectable_value(&mut op.start, StartMode::Nearest, "Nearest");
            ui.selectable_value(&mut op.start, StartMode::LongestEdge, "Longest edge");
        });
        ui.end_row();
        ui.label("Direction").on_hover_text("Which way the torch goes round. Most torches swirl clockwise, so the good edge is on the right of travel; reverse it for a CCW-swirl torch.");
        ui.checkbox(&mut op.reverse, "Reverse (CCW-swirl torch)");
        ui.end_row();
        ui.label("Cut order").on_hover_text("Holes are always cut before the part around them. This picks the order of parts: least travel, nearest next, or in rows.");
        egui::ComboBox::from_id_salt("order").selected_text(format!("{:?}", op.order)).show_ui(ui, |ui| {
            use sheetforge_core::cam::CutOrder;
            ui.selectable_value(&mut op.order, CutOrder::Optimized, "Optimized (least travel)");
            ui.selectable_value(&mut op.order, CutOrder::Nearest, "Nearest next");
            ui.selectable_value(&mut op.order, CutOrder::LeftToRight, "Left to right");
            ui.selectable_value(&mut op.order, CutOrder::BottomToTop, "Bottom to top");
        });
        ui.end_row();
        ui.label("Tabs").on_hover_text("Micro-joints: tiny uncut bridges so small parts don't tip into the slats. Snap them off after.");
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(&mut op.tabs).range(0..=24)).on_hover_text("Micro-joints per part: small uncut bridges that stop parts tipping into the slats");
            if op.tabs > 0 {
                len_edit(ui, "wide", &mut op.tab_width, u);
            }
        });
        ui.end_row();
        if op.tabs > 0 {
            ui.label("Tabs only on");
            ui.horizontal(|ui| {
                let mut only_small = op.tab_max_size > 0.0;
                if ui.checkbox(&mut only_small, "parts under").on_hover_text("Big parts can't tip into the slats; only small ones need holding").changed() {
                    op.tab_max_size = if only_small { 6.0 * 25.4 } else { 0.0 };
                }
                if only_small {
                    len_edit(ui, "", &mut op.tab_max_size, u);
                }
            });
            ui.end_row();
        }
        ui.label("Corner lock");
        ui.add_enabled(op.tool.thc, egui::Checkbox::new(&mut op.corner_lock, "THC off through corners"))
            .on_hover_text("The machine slows in sharp corners and tight arcs; arc voltage rises and THC would dive the torch. This locks the height there (H0) and turns THC back on after (H1).");
        ui.end_row();
        if op.corner_lock && op.tool.thc {
            ui.label("");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut op.corner_lock_angle).range(5.0..=150.0).suffix("°")).on_hover_text("Corners turning more than this");
                ui.label("±");
                len_edit(ui, "", &mut op.corner_lock_dist, u).on_hover_text("Distance before and after the corner");
                ui.label("arcs <");
                len_edit(ui, "r", &mut op.corner_lock_radius, u).on_hover_text("Arcs tighter than this are locked all the way");
            });
            ui.end_row();
        }
        ui.label("Common-line");
        ui.add_enabled(op.tabs == 0, egui::Checkbox::new(&mut op.common_line, "Cut shared edges once"))
            .on_hover_text("Parts placed exactly one kerf apart share a cut line. It's cut once; the rest of each part starts in that kerf (fewer pierces, less cutting). Array ▸ Common-line sets the gap for you.");
        ui.end_row();
    });
    ui.add_space(6.0);
    section_label(ui, "Hole size groups");
    if std::mem::take(&mut app.dialogs.scroll_to_groups) {
        ui.scroll_to_cursor(Some(egui::Align::TOP));
    }
    ui.label(RichText::new("Each hole uses the first group it fits (smallest limit first). Nothing is skipped silently: holes too small for full kerf comp are cut best-effort and listed.").small().color(theme::TEXT_DIM));
    {
        use sheetforge_core::cam::{HoleAction, HoleRule, SizeUnit};
        let kerf = op.tool.kerf;
        let thick = app.doc.sheet.thickness;
        let mut remove = None;
        let mut swap: Option<(usize, usize)> = None;
        let n = op.hole_rules.len();
        for (i, r) in op.hole_rules.iter_mut().enumerate() {
            egui::Frame::new().fill(theme::PANEL_LO).corner_radius(6).inner_margin(6).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut r.enabled, "");
                    ui.add(egui::TextEdit::singleline(&mut r.name).desired_width(150.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").clicked() {
                            remove = Some(i);
                        }
                        if i + 1 < n && ui.small_button("↓").clicked() {
                            swap = Some((i, i + 1));
                        }
                    });
                });
                ui.add_enabled_ui(r.enabled, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("under");
                        match r.unit {
                            SizeUnit::Length => {
                                len_edit(ui, "", &mut r.limit, u);
                            }
                            _ => {
                                ui.add(egui::DragValue::new(&mut r.limit).speed(0.05).range(0.0..=100.0).suffix(" ×"));
                            }
                        }
                        let prev = r.unit;
                        egui::ComboBox::from_id_salt(("unit", i)).width(90.0).selected_text(match r.unit {
                            SizeUnit::Length => u.suffix(),
                            SizeUnit::Kerf => "kerf",
                            SizeUnit::Thickness => "thickness",
                        }).show_ui(ui, |ui| {
                            ui.selectable_value(&mut r.unit, SizeUnit::Length, u.suffix());
                            ui.selectable_value(&mut r.unit, SizeUnit::Kerf, "× kerf");
                            ui.selectable_value(&mut r.unit, SizeUnit::Thickness, "× thickness");
                        });
                        if prev != r.unit {
                            // Keep the same real size when switching what it's measured in.
                            let mm = HoleRule { unit: prev, ..r.clone() }.limit_mm(kerf, thick);
                            r.limit = match r.unit {
                                SizeUnit::Length => mm,
                                SizeUnit::Kerf => mm / kerf.max(1e-6),
                                SizeUnit::Thickness => mm / thick.max(0.1),
                            };
                        }
                        if r.unit != SizeUnit::Length {
                            ui.label(RichText::new(format!("= {} {}", u.fmt(r.limit_mm(kerf, thick)), u.suffix())).small().color(theme::TEXT_DIM));
                        }
                    });
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt(("act", i)).width(110.0).selected_text(r.action.label()).show_ui(ui, |ui| {
                            for a in [HoleAction::Normal, HoleAction::Undersize, HoleAction::BestEffort, HoleAction::OnLine, HoleAction::Mark, HoleAction::Skip] {
                                ui.selectable_value(&mut r.action, a, a.label()).on_hover_text(match a {
                                    HoleAction::Undersize => "Round holes: cut a smaller pilot at the same centre, then drill or ream to size",
                                    HoleAction::BestEffort => "Reduce kerf compensation as far as needed so it still cuts",
                                    HoleAction::OnLine => "Cut on the drawn line (about one kerf oversize)",
                                    HoleAction::Mark => "Just fire at the centre: a dimple/pierce to drill from",
                                    HoleAction::Skip => "Don't cut (listed in the report)",
                                    _ => "Full kerf compensation and leads",
                                });
                            }
                        });
                        if r.action == HoleAction::Undersize {
                            r.circles_only = true;
                            ui.label("cut Ø");
                            len_edit(ui, "", &mut r.undersize_d, u);
                        }
                        if matches!(r.action, HoleAction::Normal | HoleAction::BestEffort | HoleAction::OnLine | HoleAction::Undersize) {
                            ui.add(egui::DragValue::new(&mut r.feed_pct).range(5.0..=100.0).suffix(" % feed"));
                        }
                    });
                    ui.add_enabled(r.action != HoleAction::Undersize, egui::Checkbox::new(&mut r.circles_only, "Round holes only"))
                        .on_hover_text("Only circles use this group; slots, squares and other shapes fall through to the next group");
                    if matches!(r.action, HoleAction::Normal | HoleAction::BestEffort | HoleAction::OnLine | HoleAction::Undersize) {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut r.thc_off, "THC off");
                            ui.checkbox(&mut r.center_pierce, "Centre pierce");
                            ui.checkbox(&mut r.lead_out, "Lead-out");
                        });
                    }
                });
            });
            ui.add_space(2.0);
        }
        if let Some((a, b)) = swap {
            op.hole_rules.swap(a, b);
        }
        if let Some(i) = remove {
            op.hole_rules.remove(i);
        }
        ui.horizontal(|ui| {
            if ui.button("+ Group").clicked() {
                op.hole_rules.push(HoleRule {
                    name: format!("Group {}", op.hole_rules.len() + 1),
                    enabled: true,
                    limit: 0.5 * 25.4,
                    unit: SizeUnit::Length,
                    action: HoleAction::Normal,
                    feed_pct: 70.0,
                    thc_off: true,
                    center_pierce: true,
                    lead_out: false,
                    circles_only: false,
                    undersize_d: 0.125 * 25.4,
                });
            }
            if ui.button("Reset to defaults").clicked() {
                op.hole_rules = sheetforge_core::cam::default_hole_rules();
            }
        });
        ui.add_space(6.0);
        section_label(ui, "Drill marks");
        ui.label(
            RichText::new("A drill mark doesn't cut the hole. The torch probes, fires for a moment at the hole's centre and goes off, leaving a dimple to start a drill bit in. Used for holes too small to cut (the \"Smaller than the kerf\" group), or pick Drill mark for any group.")
                .small()
                .color(theme::TEXT_DIM),
        );
        egui::Grid::new("marks").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Torch on for").on_hover_text("How long the arc stays on. Longer = a bigger, deeper dimple; too long and it pierces through.");
            ui.add(egui::DragValue::new(&mut op.hole.mark_delay).speed(0.01).range(0.0..=2.0).suffix(" s"))
                .on_hover_text("0.05–0.15 s dimples thin sheet; try 0.2–0.4 s on 3/16\" and up. Test on scrap.");
            ui.end_row();
            ui.label("Mark height").on_hover_text("Torch height while marking. Closer = a smaller, sharper dimple.");
            ui.horizontal(|ui| {
                let mut own = op.hole.mark_height > 0.0;
                if ui.checkbox(&mut own, "").on_hover_text("Off: use the cut chart's pierce height").changed() {
                    op.hole.mark_height = if own { op.tool.cut_height.max(0.5) } else { 0.0 };
                }
                if own {
                    len_edit(ui, "", &mut op.hole.mark_height, u);
                } else {
                    ui.label(RichText::new(format!("pierce height ({} {})", u.fmt(op.tool.pierce_height), u.suffix())).small().color(theme::TEXT_DIM));
                }
            });
            ui.end_row();
        });
    }
    let t = op.tool.thc;
    let ihs = op.tool.ihs;
    let m = app.machine();
    if t && !m.has_thc {
        ui.label(RichText::new("⚠ THC is on but this machine profile has no THC.").color(theme::WARN));
    }
    if ihs && !m.has_z {
        ui.label(RichText::new("⚠ IHS is on but this machine has no Z axis.").color(theme::WARN));
    }
}

pub fn draw_gcode_preview(view: &View, p: &egui::Painter, g: &GcodePreview) {
    for (rapid, pts) in &g.paths {
        let sp: Vec<egui::Pos2> = pts.iter().map(|q| view.w2s(*q)).collect();
        if *rapid {
            for w in sp.windows(2) {
                p.add(Shape::dashed_line(&[w[0], w[1]], Stroke::new(1.0, theme::RAPID), 4.0, 4.0));
            }
        } else {
            p.add(Shape::line(sp, Stroke::new(1.5, theme::PURPLE)));
        }
    }
    for q in &g.pierces {
        p.circle_stroke(view.w2s(*q), 3.0, Stroke::new(1.0, theme::PIERCE));
    }
}
