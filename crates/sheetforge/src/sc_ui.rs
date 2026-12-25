//! Toolbar groups, buttons, cards and rows for the ribbon and the Sketch tab, laid out the way
//! SolidCraft's are (its interface code is MIT OR Apache-2.0; the icons are our own drawings).

use crate::icons::{self, Icon, Tint};
use crate::theme;
use egui::{Align2, Color32, FontId, Rect, Response, Sense, Stroke, Ui, pos2, vec2};

pub const BUTTON_H: f32 = 58.0;
const LABEL_H: f32 = 18.0;
/// The whole tool row: buttons, and the group's name under them.
pub const ROW_H: f32 = BUTTON_H + LABEL_H;

fn chevron(p: &egui::Painter, c: egui::Pos2, col: Color32) {
    p.add(egui::Shape::line(vec![c + vec2(-3.0, -1.5), c + vec2(0.0, 1.5), c + vec2(3.0, -1.5)], Stroke::new(1.2, col)));
}

/// A named group of tools. With `menu`, clicking the name opens the full list: use the returned
/// response for it.
pub fn group(ui: &mut Ui, name: &str, menu: bool, body: impl FnOnce(&mut Ui)) -> Response {
    let resp = ui
        .vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let row = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    ui.set_min_height(BUTTON_H);
                    body(ui);
                })
                .response
                .rect;
            let (r, resp) = ui.allocate_exact_size(vec2(row.width().max(36.0), LABEL_H), if menu { Sense::click() } else { Sense::hover() });
            let open = menu && egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            let hot = menu && (resp.hovered() || open);
            if hot {
                ui.painter().rect_filled(r, 3.0, if open { theme::SK_SOFT } else { theme::HOVER_BG });
            }
            let col = if open { theme::SK_INK } else { theme::TEXT_DIM };
            let g = ui.painter().layout_no_wrap(name.to_string(), FontId::proportional(11.5), col);
            let w = g.size().x + if menu { 11.0 } else { 0.0 };
            let at = pos2(r.center().x - w / 2.0, r.center().y - g.size().y / 2.0);
            let gw = g.size().x;
            ui.painter().with_clip_rect(r).galley(at, g, col);
            if menu {
                chevron(ui.painter(), pos2(at.x + gw + 7.0, r.center().y), col);
            }
            resp
        })
        .inner;
    let (s, _) = ui.allocate_exact_size(vec2(9.0, ROW_H), Sense::hover());
    ui.painter().line_segment([pos2(s.center().x, s.top() + 2.0), pos2(s.center().x, s.bottom() - 2.0)], Stroke::new(1.0, theme::BORDER));
    resp
}

fn width_of(ui: &Ui, label: &str) -> f32 {
    label.split('\n').map(|l| ui.painter().layout_no_wrap(l.to_string(), FontId::proportional(12.0), Color32::WHITE).size().x).fold(0.0, f32::max)
}

/// The background of a tool button that is on or pointed at.
fn plate(ui: &Ui, r: Rect, on: bool, hover: bool, tint: Tint) {
    if on {
        let (fill, edge) = if tint == Tint::Plain { (theme::ACCENT_DIM, theme::ACCENT) } else { (theme::SK_SOFT, theme::SK_LINE) };
        ui.painter().rect(r, 4.0, fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    } else if hover {
        ui.painter().rect_filled(r, 4.0, theme::HOVER_BG);
    }
}

/// Icon over a label (which may be two lines).
pub fn tool(ui: &mut Ui, icon: Icon, tint: Tint, label: &str, on: bool, tip: &str) -> Response {
    let w = (width_of(ui, label) + 10.0).clamp(50.0, 104.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, BUTTON_H), Sense::click());
    plate(ui, r, on, resp.hovered(), tint);
    icons::tinted(ui.painter(), Rect::from_center_size(pos2(r.center().x, r.top() + 17.0), vec2(26.0, 26.0)), icon, tint, ui.is_enabled());
    let col = if ui.is_enabled() { theme::TEXT } else { theme::TEXT_DIM.gamma_multiply(0.6) };
    let lines: Vec<&str> = label.split('\n').collect();
    let y0 = r.top() + if lines.len() > 1 { 37.0 } else { 42.0 };
    for (i, l) in lines.iter().enumerate() {
        ui.painter().text(pos2(r.center().x, y0 + 13.0 * i as f32), Align2::CENTER_CENTER, l, FontId::proportional(12.0), col);
    }
    named(&resp, ui, label);
    resp.on_hover_text(tip)
}

/// A tool with other ways to draw it: the button, and its little arrow for the list.
pub fn family(ui: &mut Ui, icon: Icon, tint: Tint, label: &str, on: bool, tip: &str) -> (Response, Response) {
    let w = (width_of(ui, label) + 22.0).clamp(56.0, 104.0);
    let (r, _) = ui.allocate_exact_size(vec2(w, BUTTON_H), Sense::hover());
    let split = r.right() - 16.0;
    let arrow_r = Rect::from_min_max(pos2(split, r.top() + 32.0), r.max);
    let main_r = Rect::from_min_max(r.min, pos2(r.right(), r.bottom()));
    let main = ui.interact(main_r, ui.scope_id().with(("fam", label)), Sense::click());
    let arrow = ui.interact(arrow_r, ui.scope_id().with(("fam_more", label)), Sense::click());
    plate(ui, r, on, main.hovered() || arrow.hovered(), tint);
    if arrow.hovered() {
        ui.painter().rect_filled(arrow_r.shrink(1.0), 3.0, theme::BORDER);
    }
    icons::tinted(ui.painter(), Rect::from_center_size(pos2(r.center().x, r.top() + 17.0), vec2(26.0, 26.0)), icon, tint, ui.is_enabled());
    ui.painter().text(pos2(r.center().x - 5.0, r.top() + 42.0), Align2::CENTER_CENTER, label, FontId::proportional(12.0), theme::TEXT);
    chevron(ui.painter(), arrow_r.center() - vec2(0.0, 3.0), theme::TEXT_DIM);
    named(&main, ui, label);
    (main.on_hover_text(tip), arrow.on_hover_text(format!("More ways to draw: {}", label.to_lowercase())))
}

fn named(r: &Response, ui: &Ui, label: &str) {
    let on = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, label.replace('\n', " ")));
}

/// One of the small boxed constraint buttons.
pub fn small(ui: &mut Ui, icon: Icon, on: bool, tip: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(25.0, 21.0), Sense::click());
    let edge = if on { theme::SK_LINE } else if resp.hovered() { theme::TEXT_DIM } else { theme::EDGE };
    ui.painter().rect(r.shrink(0.5), 4.0, if on { theme::SK_SOFT } else if resp.hovered() { theme::HOVER_BG } else { Color32::TRANSPARENT }, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    icons::tinted(ui.painter(), Rect::from_center_size(r.center(), vec2(17.0, 17.0)), icon, Tint::Red, ui.is_enabled());
    resp.on_hover_text(tip)
}

/// A row of a drop-down list: icon, name, key.
pub fn item(ui: &mut Ui, icon: Icon, tint: Tint, label: &str, key: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().clamp(210.0, ui.min_rect().width().max(236.0)), 28.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 4.0, theme::HOVER_BG);
    }
    icons::tinted(ui.painter(), Rect::from_center_size(r.left_center() + vec2(17.0, 0.0), vec2(18.0, 18.0)), icon, tint, ui.is_enabled());
    let col = if ui.is_enabled() { theme::TEXT } else { theme::TEXT_DIM };
    ui.painter().text(r.left_center() + vec2(36.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(13.0), col);
    ui.painter().text(r.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, key, FontId::monospace(11.0), theme::TEXT_DIM);
    named(&resp, ui, label);
    if resp.clicked() {
        ui.close();
    }
    resp.clicked()
}

/// A row that opens another list.
pub fn submenu(ui: &mut Ui, icon: Icon, tint: Tint, label: &str, body: impl FnOnce(&mut Ui)) {
    let r = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = vec2(36.0, 6.0);
            let v = &mut ui.visuals_mut().widgets;
            v.inactive.weak_bg_fill = Color32::TRANSPARENT;
            v.open.weak_bg_fill = theme::HOVER_BG;
            v.hovered.weak_bg_fill = theme::HOVER_BG;
            v.hovered.bg_stroke = Stroke::NONE;
            ui.menu_button(label, |ui| {
                ui.set_min_width(210.0);
                body(ui);
            })
        })
        .inner
        .response
        .rect;
    icons::tinted(ui.painter(), Rect::from_center_size(r.left_center() + vec2(17.0, 0.0), vec2(18.0, 18.0)), icon, tint, true);
}

/// The frame of a card floating over the drawing.
pub fn card() -> egui::Frame {
    egui::Frame::new().fill(theme::PANEL.gamma_multiply(0.97)).stroke(Stroke::new(1.0, theme::BORDER)).corner_radius(8.0)
}

/// A card's title row; the arrow at its right folds it. Returns true when it was clicked.
pub fn card_title(ui: &mut Ui, title: &str, open: &mut bool) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    for x in 0..2 {
        for y in 0..3 {
            ui.painter().circle_filled(pos2(r.left() + 13.0 + x as f32 * 4.5, r.center().y - 4.5 + y as f32 * 4.5), 1.1, theme::TEXT_DIM);
        }
    }
    ui.painter().text(r.left_center() + vec2(28.0, 0.0), Align2::LEFT_CENTER, title, FontId::proportional(13.5), theme::TEXT);
    let c = r.right_center() - vec2(16.0, 0.0);
    let s = if *open { -1.0 } else { 1.0 };
    ui.painter().add(egui::Shape::line(vec![c + vec2(-4.0, -2.0 * s), c + vec2(0.0, 2.0 * s), c + vec2(4.0, -2.0 * s)], Stroke::new(1.4, theme::TEXT)));
    if *open {
        ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, theme::BORDER));
    }
    if resp.clicked() {
        *open = !*open;
    }
}

/// Name on the left, tick box on the right.
pub fn check_row(ui: &mut Ui, label: &str, on: &mut bool, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(13.0), theme::TEXT);
    let b = Rect::from_center_size(r.right_center() - vec2(8.0, 0.0), vec2(14.0, 14.0));
    if *on {
        ui.painter().rect_filled(b, 3.5, theme::ACCENT);
        ui.painter().add(egui::Shape::line(vec![b.min + vec2(3.2, 7.2), b.min + vec2(6.0, 10.2), b.min + vec2(11.0, 4.2)], Stroke::new(1.8, Color32::WHITE)));
    } else {
        ui.painter().rect(b, 3.5, theme::PANEL_LO, Stroke::new(1.0, if resp.hovered() { theme::TEXT_DIM } else { theme::EDGE }), egui::StrokeKind::Inside);
    }
    let (now, live) = (*on, ui.is_enabled());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, live, now, label));
    let hit = resp.clicked();
    if hit {
        *on = !*on;
    }
    if !tip.is_empty() {
        resp.on_hover_text(tip);
    }
    hit
}

/// A heading with a fold arrow and a line, like FEATURE OPTIONS.
pub fn section(ui: &mut Ui, id: &str, title: &str, start_open: bool, body: impl FnOnce(&mut Ui)) {
    let key = egui::Id::NULL.with(("sc_section", id));
    let mut open = ui.data_mut(|d| *d.get_persisted_mut_or(key, start_open));
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    let c = r.left_center() + vec2(5.0, 0.0);
    let pts = if open { vec![c + vec2(-3.5, -1.8), c + vec2(0.0, 1.8), c + vec2(3.5, -1.8)] } else { vec![c + vec2(-1.8, -3.5), c + vec2(1.8, 0.0), c + vec2(-1.8, 3.5)] };
    ui.painter().add(egui::Shape::line(pts, Stroke::new(1.2, theme::TEXT_DIM)));
    let t = ui.painter().text(r.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, title.to_uppercase(), FontId::proportional(11.5), theme::TEXT_DIM);
    ui.painter().hline(t.right() + 8.0..=r.right(), r.center().y, Stroke::new(1.0, theme::BORDER));
    if resp.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_persisted(key, open));
    }
    if open {
        body(ui);
    }
}

/// Choices side by side as icons. Returns the one clicked.
pub fn choices(ui: &mut Ui, now: usize, list: &[(Icon, Tint, &str)]) -> Option<usize> {
    let mut hit = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for (i, (icon, tint, name)) in list.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(36.0, 34.0), Sense::click());
            let on = i == now;
            ui.painter().rect(r.shrink(0.5), 6.0, if on { theme::SK_SOFT } else if resp.hovered() { theme::HOVER_BG } else { theme::PANEL_LO }, Stroke::new(if on { 1.5 } else { 1.0 }, if on { theme::SK_LINE } else { theme::EDGE }), egui::StrokeKind::Inside);
            icons::tinted(ui.painter(), Rect::from_center_size(r.center(), vec2(22.0, 22.0)), *icon, *tint, true);
            named(&resp, ui, name);
            if resp.on_hover_text(*name).clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

/// Name on the left, icons joined into one control on the right.
pub fn segments(ui: &mut Ui, label: &str, on: &[bool], list: &[(Icon, Tint, &str)]) -> Option<usize> {
    let mut hit = None;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(13.0), theme::TEXT);
    let w = 36.0;
    let all = Rect::from_min_max(pos2(r.right() - w * list.len() as f32, r.top() + 2.0), pos2(r.right(), r.bottom() - 2.0));
    ui.painter().rect_filled(all, 5.0, theme::PANEL_LO);
    for (i, (icon, tint, name)) in list.iter().enumerate() {
        let b = Rect::from_min_size(all.min + vec2(w * i as f32, 0.0), vec2(w, all.height()));
        let resp = ui.interact(b, ui.scope_id().with((label, i)), Sense::click());
        if on.get(i).copied().unwrap_or(false) {
            ui.painter().rect_filled(b, 5.0, theme::ACCENT_DIM);
        } else if resp.hovered() {
            ui.painter().rect_filled(b, 5.0, theme::HOVER_BG);
        }
        if i > 0 {
            ui.painter().vline(b.left(), b.y_range(), Stroke::new(1.0, theme::EDGE));
        }
        icons::tinted(ui.painter(), Rect::from_center_size(b.center(), vec2(18.0, 18.0)), *icon, *tint, true);
        named(&resp, ui, name);
        if resp.on_hover_text(*name).clicked() {
            hit = Some(i);
        }
    }
    ui.painter().rect_stroke(all, 5.0, Stroke::new(1.0, theme::EDGE), egui::StrokeKind::Inside);
    hit
}

/// A button as wide as asked: filled for the main one.
pub fn wide(ui: &mut Ui, w: f32, label: &str, main: bool) -> Response {
    let b = egui::Button::new(egui::RichText::new(label).size(13.0).color(if main { Color32::WHITE } else { theme::TEXT }))
        .fill(if main { theme::PRIMARY } else { theme::PANEL_LO })
        .stroke(Stroke::new(1.0, if main { theme::PRIMARY } else { theme::EDGE }))
        .corner_radius(6.0);
    ui.add_sized([w, 28.0], b)
}

/// How far along something is.
pub fn meter(ui: &mut Ui, part: f32, col: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
    let bar = Rect::from_center_size(r.center(), vec2(r.width(), 5.0));
    ui.painter().rect_filled(bar, 2.5, theme::EDGE);
    let mut full = bar;
    full.set_width(bar.width() * part.clamp(0.0, 1.0));
    ui.painter().rect_filled(full, 2.5, col);
}
