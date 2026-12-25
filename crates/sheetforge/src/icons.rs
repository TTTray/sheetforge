//! Vector icons painted directly with egui shapes (no image assets, crisp at any scale).

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // a few icons are drawn but not placed on the ribbon yet
pub enum Icon {
    New,
    Undo,
    Redo,
    Move,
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
    Open,
    Save,
    Import,
    Image,
    Rotate,
    Mirror,
    Array,
    Offset,
    Union,
    Subtract,
    Intersect,
    Toolpath,
    Play,
    Pause,
    Gcode,
    Nest,
    Gear,
    Check,
    Fit,
    Machine,
    Bridge,
    Explode,
    Join,
    Trash,
    PanelLeft,
    PanelRight,
    BoxSelect,
    /// Three sliders: settings.
    Sliders,
    Nodes,
    Scissors,
    Inspect,
    Pencil,
    Dimension,
    Extend,
    Break,
    Fillet,
    Spline,
    Dashed,
    ConHorizontal,
    ConVertical,
    ConParallel,
    ConPerp,
    ConTangent,
    ConEqual,
    ConCoincident,
    ConMidpoint,
    ConSymmetric,
    ConConcentric,
    ConCollinear,
    ConFix,
    ConHv,
    AutoConstrain,
    LineMid,
    RectSide,
    RectCentre,
    RectEdge,
    RectRound,
    Circle2,
    Circle3,
    CircleTan2,
    CircleTan3,
    ArcCentre,
    ArcTangent,
    SlotOverall,
    SlotCentre,
    SlotArc,
    SlotArcCentre,
    PolyOut,
    PolyEdge,
    Point,
    XLine,
    XLineH,
    XLineV,
    Centerline,
    Circular,
    Rows,
    Chamfer,
    Scale,
    Project,
    Report,
    Fx,
    Cross,
    LookAt,
    Eye,
}

/// How an icon is coloured: by what kind of tool it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    Plain,
    /// Draws or changes sketch lines.
    Green,
    /// Constraints.
    Red,
    /// Construction lines.
    Orange,
    /// Existing lines (grey) with what changes in green.
    Mixed,
    Blue,
}

/// Paint an icon in its kind's colours, shapes filled in.
pub fn tinted(p: &Painter, r: Rect, icon: Icon, tint: Tint, enabled: bool) {
    let dim = |c: Color32| if enabled { c } else { c.gamma_multiply(0.4) };
    let line = dim(match tint {
        Tint::Plain => crate::theme::TEXT,
        Tint::Green => Color32::from_rgb(33, 160, 86),
        Tint::Mixed => Color32::from_rgb(141, 163, 195),
        Tint::Red => Color32::from_rgb(214, 116, 104),
        Tint::Orange => Color32::from_rgb(205, 122, 24),
        Tint::Blue => Color32::from_rgb(92, 160, 240),
    });
    let m = r.shrink(r.width() * 0.16);
    let at = |x: f32, y: f32| pos2(m.min.x + x * m.width(), m.min.y + y * m.width());
    if tint == Tint::Green {
        let fill = dim(Color32::from_rgb(122, 183, 146));
        let w = m.width();
        match icon {
            Icon::Rect | Icon::RectCentre | Icon::RectEdge => {
                p.rect_filled(Rect::from_min_max(at(0.02, 0.17), at(0.98, 0.83)), 1.0, fill);
            }
            Icon::RectRound => {
                p.rect_filled(Rect::from_min_max(at(0.02, 0.17), at(0.98, 0.83)), w * 0.2, fill);
            }
            Icon::RectSide => {
                p.add(Shape::convex_polygon(vec![at(0.0, 0.58), at(0.68, 0.06), at(1.0, 0.42), at(0.32, 0.94)], fill, Stroke::NONE));
            }
            Icon::Circle | Icon::Circle2 | Icon::Circle3 => {
                p.circle_filled(m.center(), w * 0.46, fill);
            }
            Icon::Polygon | Icon::PolyOut | Icon::PolyEdge => {
                let pts = (0..6).map(|k| m.center() + egui::Vec2::angled(TAU * (k as f32 + 0.5) / 6.0) * w * 0.48).collect();
                p.add(Shape::convex_polygon(pts, fill, Stroke::NONE));
            }
            Icon::Ellipse => {
                p.add(egui::epaint::EllipseShape::filled(m.center(), vec2(w * 0.5, w * 0.3), fill));
            }
            Icon::Slot | Icon::SlotOverall | Icon::SlotCentre => {
                p.rect_filled(Rect::from_min_max(at(0.0, 0.26), at(1.0, 0.74)), w * 0.24, fill);
            }
            _ => {}
        }
    }
    paint(p, r, icon, line);
}

pub fn paint(p: &Painter, r: Rect, icon: Icon, c: Color32) {
    let s = Stroke::new(1.6, c);
    let thin = Stroke::new(1.2, c);
    let m = r.shrink(r.width() * 0.16);
    let ctr = m.center();
    let w = m.width();
    let at = |x: f32, y: f32| pos2(m.min.x + x * w, m.min.y + y * w);
    let circle_pts = |c: Pos2, rad: f32, a0: f32, a1: f32, n: usize| -> Vec<Pos2> {
        (0..=n).map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            c + vec2(a.cos(), -a.sin()) * rad
        }).collect()
    };
    match icon {
        Icon::Trash => {
            p.line_segment([at(0.12, 0.2), at(0.88, 0.2)], s);
            p.line_segment([at(0.38, 0.2), at(0.42, 0.06)], thin);
            p.line_segment([at(0.42, 0.06), at(0.58, 0.06)], thin);
            p.line_segment([at(0.58, 0.06), at(0.62, 0.2)], thin);
            p.add(Shape::closed_line(vec![at(0.2, 0.2), at(0.27, 0.95), at(0.73, 0.95), at(0.8, 0.2)], s));
            for x in [0.4, 0.6] {
                p.line_segment([at(x, 0.35), at(x, 0.8)], thin);
            }
        }
        Icon::PanelLeft | Icon::PanelRight => {
            p.rect_stroke(Rect::from_min_max(at(0.05, 0.12), at(0.95, 0.88)), 2.0, s, egui::StrokeKind::Middle);
            let (a, b) = if icon == Icon::PanelLeft { (0.05, 0.38) } else { (0.62, 0.95) };
            p.rect_filled(Rect::from_min_max(at(a, 0.12), at(b, 0.88)), 1.0, c.gamma_multiply(0.45));
            for k in 0..3 {
                let y = 0.3 + k as f32 * 0.17;
                p.line_segment([at(a + 0.06, y), at(b - 0.06, y)], thin);
            }
        }
        Icon::BoxSelect => {
            let r = Rect::from_min_max(at(0.08, 0.15), at(0.92, 0.85));
            let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            for w2 in pts.windows(2) {
                let n = 4;
                for k in 0..n {
                    let t0 = k as f32 / n as f32;
                    let t1 = t0 + 0.5 / n as f32;
                    p.line_segment([w2[0].lerp(w2[1], t0), w2[0].lerp(w2[1], t1)], s);
                }
            }
            p.rect_filled(Rect::from_center_size(ctr, vec2(w * 0.3, w * 0.25)), 1.0, c.gamma_multiply(0.6));
        }
        Icon::Select => {
            let pts = vec![at(0.2, 0.05), at(0.2, 0.85), at(0.42, 0.65), at(0.58, 0.98), at(0.7, 0.92), at(0.55, 0.6), at(0.85, 0.6)];
            p.add(Shape::convex_polygon(pts.clone(), c.gamma_multiply(0.25), Stroke::NONE));
            p.add(Shape::closed_line(pts, thin));
        }
        Icon::Pan => {
            p.line_segment([at(0.5, 0.05), at(0.5, 0.95)], s);
            p.line_segment([at(0.05, 0.5), at(0.95, 0.5)], s);
            for (a, b, d) in [((0.5, 0.05), (0.38, 0.18), (0.62, 0.18)), ((0.5, 0.95), (0.38, 0.82), (0.62, 0.82)), ((0.05, 0.5), (0.18, 0.38), (0.18, 0.62)), ((0.95, 0.5), (0.82, 0.38), (0.82, 0.62))] {
                p.line_segment([at(a.0, a.1), at(b.0, b.1)], s);
                p.line_segment([at(a.0, a.1), at(d.0, d.1)], s);
            }
        }
        Icon::Line => {
            p.line_segment([at(0.1, 0.9), at(0.9, 0.1)], s);
            p.circle_filled(at(0.1, 0.9), 2.2, c);
            p.circle_filled(at(0.9, 0.1), 2.2, c);
        }
        Icon::Polyline => {
            let pts = vec![at(0.05, 0.85), at(0.3, 0.2), at(0.6, 0.7), at(0.95, 0.15)];
            for q in &pts {
                p.circle_filled(*q, 1.8, c);
            }
            p.add(Shape::line(pts, s));
        }
        Icon::Rect => {
            p.rect_stroke(Rect::from_min_max(at(0.05, 0.2), at(0.95, 0.8)), 1.0, s, egui::StrokeKind::Middle);
        }
        Icon::Circle => {
            p.circle_stroke(ctr, w * 0.45, s);
            p.circle_filled(ctr, 1.6, c);
        }
        Icon::Arc => {
            p.add(Shape::line(circle_pts(at(0.5, 0.75), w * 0.45, 0.0, PI, 20), s));
            p.circle_filled(at(0.5, 0.75), 1.6, c);
        }
        Icon::Polygon => {
            let pts: Vec<Pos2> = (0..6).map(|i| ctr + vec2((i as f32 * TAU / 6.0).cos(), (i as f32 * TAU / 6.0).sin()) * w * 0.47).collect();
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Star => {
            let pts: Vec<Pos2> = (0..10)
                .map(|i| {
                    let a = -PI / 2.0 + i as f32 * TAU / 10.0;
                    let rr = if i % 2 == 0 { 0.5 } else { 0.22 };
                    ctr + vec2(a.cos(), a.sin()) * w * rr
                })
                .collect();
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Slot => {
            let mut pts = circle_pts(at(0.28, 0.5), w * 0.22, PI / 2.0, 1.5 * PI, 12);
            pts.extend(circle_pts(at(0.72, 0.5), w * 0.22, -PI / 2.0, PI / 2.0, 12));
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Ellipse => {
            let pts: Vec<Pos2> = (0..40).map(|i| {
                let a = i as f32 * TAU / 40.0;
                ctr + vec2(a.cos() * w * 0.48, a.sin() * w * 0.3)
            }).collect();
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Text => {
            p.line_segment([at(0.12, 0.12), at(0.88, 0.12)], Stroke::new(2.4, c));
            p.line_segment([at(0.5, 0.12), at(0.5, 0.92)], Stroke::new(2.4, c));
        }
        Icon::Measure => {
            let a = at(0.05, 0.7);
            let b = at(0.95, 0.3);
            p.line_segment([a, b], s);
            let n = (b - a).normalized().rot90() * w * 0.12;
            p.line_segment([a - n, a + n], s);
            p.line_segment([b - n, b + n], s);
        }
        Icon::New => {
            let pts = vec![at(0.2, 0.05), at(0.62, 0.05), at(0.82, 0.25), at(0.82, 0.95), at(0.2, 0.95)];
            p.add(Shape::closed_line(pts, s));
            p.line_segment([at(0.62, 0.05), at(0.62, 0.25)], thin);
            p.line_segment([at(0.62, 0.25), at(0.82, 0.25)], thin);
        }
        Icon::Open => {
            let pts = vec![at(0.05, 0.2), at(0.38, 0.2), at(0.48, 0.32), at(0.95, 0.32), at(0.95, 0.88), at(0.05, 0.88)];
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Save => {
            p.rect_stroke(Rect::from_min_max(at(0.08, 0.08), at(0.92, 0.92)), 2.0, s, egui::StrokeKind::Middle);
            p.rect_stroke(Rect::from_min_max(at(0.28, 0.08), at(0.72, 0.36)), 0.0, thin, egui::StrokeKind::Middle);
            p.rect_stroke(Rect::from_min_max(at(0.22, 0.56), at(0.78, 0.92)), 0.0, thin, egui::StrokeKind::Middle);
        }
        Icon::Import => {
            p.line_segment([at(0.5, 0.05), at(0.5, 0.62)], s);
            p.line_segment([at(0.3, 0.42), at(0.5, 0.62)], s);
            p.line_segment([at(0.7, 0.42), at(0.5, 0.62)], s);
            p.add(Shape::line(vec![at(0.08, 0.6), at(0.08, 0.92), at(0.92, 0.92), at(0.92, 0.6)], s));
        }
        Icon::Image => {
            p.rect_stroke(Rect::from_min_max(at(0.05, 0.12), at(0.95, 0.88)), 2.0, s, egui::StrokeKind::Middle);
            p.add(Shape::line(vec![at(0.1, 0.82), at(0.38, 0.45), at(0.58, 0.68), at(0.72, 0.52), at(0.9, 0.82)], thin));
            p.circle_stroke(at(0.72, 0.32), w * 0.08, thin);
        }
        Icon::Undo | Icon::Redo => {
            let flip = if icon == Icon::Redo { -1.0 } else { 1.0 };
            let f = |x: f32, y: f32| at(0.5 + (x - 0.5) * flip, y);
            let pts: Vec<Pos2> = circle_pts(at(0.5, 0.58), w * 0.34, PI * 0.95, -PI * 0.15, 16)
                .into_iter()
                .map(|q| pos2(ctr.x + (q.x - ctr.x) * flip, q.y))
                .collect();
            p.add(Shape::line(pts, s));
            p.line_segment([f(0.16, 0.55), f(0.06, 0.32)], s);
            p.line_segment([f(0.16, 0.55), f(0.38, 0.48)], s);
        }
        Icon::Move => {
            paint(p, r, Icon::Pan, c);
        }
        Icon::Rotate => {
            p.add(Shape::line(circle_pts(ctr, w * 0.4, PI * 0.6, PI * 2.2, 24), s));
            let tip = ctr + vec2((PI * 0.6).cos(), -(PI * 0.6).sin()) * w * 0.4;
            p.line_segment([tip, tip + vec2(w * 0.2, -w * 0.02)], s);
            p.line_segment([tip, tip + vec2(w * 0.05, w * 0.2)], s);
        }
        Icon::Mirror => {
            p.add(Shape::closed_line(vec![at(0.05, 0.85), at(0.42, 0.15), at(0.42, 0.85)], s));
            p.add(Shape::closed_line(vec![at(0.95, 0.85), at(0.58, 0.15), at(0.58, 0.85)], thin));
            p.add(Shape::dashed_line(&[at(0.5, 0.0), at(0.5, 1.0)], thin, 2.0, 2.0));
        }
        Icon::Array => {
            for i in 0..3 {
                for j in 0..3 {
                    p.rect_stroke(Rect::from_center_size(at(0.18 + i as f32 * 0.32, 0.18 + j as f32 * 0.32), vec2(w * 0.2, w * 0.2)), 1.0, thin, egui::StrokeKind::Middle);
                }
            }
        }
        Icon::Offset => {
            p.rect_stroke(Rect::from_min_max(at(0.3, 0.3), at(0.7, 0.7)), 1.0, s, egui::StrokeKind::Middle);
            p.rect_stroke(Rect::from_min_max(at(0.05, 0.05), at(0.95, 0.95)), 6.0, thin, egui::StrokeKind::Middle);
        }
        Icon::Union | Icon::Subtract | Icon::Intersect => {
            let a = at(0.38, 0.5);
            let b = at(0.62, 0.5);
            let rr = w * 0.33;
            let fill = c.gamma_multiply(0.35);
            match icon {
                Icon::Union => {
                    p.circle_filled(a, rr, fill);
                    p.circle_filled(b, rr, fill);
                }
                Icon::Subtract => {
                    p.circle_filled(a, rr, fill);
                    p.circle_filled(b, rr, crate::theme::PANEL);
                }
                _ => {}
            }
            p.circle_stroke(a, rr, s);
            p.circle_stroke(b, rr, thin);
        }
        Icon::Toolpath => {
            p.add(Shape::line(vec![at(0.05, 0.9), at(0.05, 0.1), at(0.5, 0.1), at(0.5, 0.9), at(0.95, 0.9), at(0.95, 0.1)], s));
        }
        Icon::Play => {
            p.add(Shape::convex_polygon(vec![at(0.22, 0.1), at(0.88, 0.5), at(0.22, 0.9)], c, Stroke::NONE));
        }
        Icon::Pause => {
            p.rect_filled(Rect::from_min_max(at(0.2, 0.12), at(0.4, 0.88)), 1.0, c);
            p.rect_filled(Rect::from_min_max(at(0.6, 0.12), at(0.8, 0.88)), 1.0, c);
        }
        Icon::Gcode => {
            p.text(ctr, egui::Align2::CENTER_CENTER, "G", egui::FontId::monospace(w * 0.85), c);
        }
        Icon::Nest => {
            p.rect_stroke(Rect::from_min_max(at(0.0, 0.0), at(1.0, 1.0)), 1.0, thin, egui::StrokeKind::Middle);
            p.circle_stroke(at(0.27, 0.27), w * 0.2, s);
            p.rect_stroke(Rect::from_min_max(at(0.55, 0.08), at(0.92, 0.6)), 0.0, s, egui::StrokeKind::Middle);
            p.add(Shape::closed_line(vec![at(0.08, 0.92), at(0.45, 0.92), at(0.08, 0.55)], s));
        }
        Icon::Gear => {
            let n = 8;
            let mut pts = vec![];
            for i in 0..n * 4 {
                let a = i as f32 * TAU / (n * 4) as f32;
                let rr = if (i / 2) % 2 == 0 { 0.5 } else { 0.36 };
                pts.push(ctr + vec2(a.cos(), a.sin()) * w * rr);
            }
            p.add(Shape::closed_line(pts, s));
            p.circle_stroke(ctr, w * 0.14, thin);
        }
        Icon::Check => {
            p.add(Shape::line(vec![at(0.1, 0.55), at(0.4, 0.85), at(0.92, 0.15)], Stroke::new(2.2, c)));
        }
        Icon::Fit => {
            for (a, b, d) in [((0.0, 0.0), (0.3, 0.0), (0.0, 0.3)), ((1.0, 0.0), (0.7, 0.0), (1.0, 0.3)), ((0.0, 1.0), (0.3, 1.0), (0.0, 0.7)), ((1.0, 1.0), (0.7, 1.0), (1.0, 0.7))] {
                p.line_segment([at(a.0, a.1), at(b.0, b.1)], s);
                p.line_segment([at(a.0, a.1), at(d.0, d.1)], s);
            }
            p.rect_stroke(Rect::from_min_max(at(0.32, 0.32), at(0.68, 0.68)), 0.0, thin, egui::StrokeKind::Middle);
        }
        Icon::Sliders => {
            for (k, x) in [0.3f32, 0.7, 0.5].iter().enumerate() {
                let y = 0.2 + k as f32 * 0.3;
                p.line_segment([at(0.05, y), at(0.95, y)], s);
                p.circle_filled(at(*x, y), w * 0.09, c);
            }
        }
        Icon::Machine => {
            p.rect_stroke(Rect::from_min_max(at(0.0, 0.55), at(1.0, 0.75)), 0.0, s, egui::StrokeKind::Middle);
            p.line_segment([at(0.1, 0.75), at(0.1, 1.0)], s);
            p.line_segment([at(0.9, 0.75), at(0.9, 1.0)], s);
            p.rect_stroke(Rect::from_min_max(at(0.38, 0.05), at(0.62, 0.35)), 1.0, s, egui::StrokeKind::Middle);
            p.line_segment([at(0.5, 0.35), at(0.5, 0.5)], Stroke::new(2.0, crate::theme::ORANGE));
        }
        Icon::Nodes => {
            let pts = [at(0.05, 0.85), at(0.3, 0.2), at(0.95, 0.35)];
            p.add(Shape::line(vec![pts[0], pts[1], pts[2]], s));
            for q in pts {
                p.rect_filled(Rect::from_center_size(q, vec2(w * 0.24, w * 0.24)), 1.0, crate::theme::PANEL);
                p.rect_stroke(Rect::from_center_size(q, vec2(w * 0.22, w * 0.22)), 1.0, s, egui::StrokeKind::Middle);
            }
        }
        Icon::Scissors => {
            p.line_segment([at(0.28, 0.72), at(0.85, 0.02)], s);
            p.line_segment([at(0.72, 0.72), at(0.15, 0.02)], s);
            p.circle_stroke(at(0.2, 0.84), w * 0.14, s);
            p.circle_stroke(at(0.8, 0.84), w * 0.14, s);
        }
        Icon::Inspect => {
            p.circle_stroke(at(0.42, 0.42), w * 0.36, s);
            p.line_segment([at(0.68, 0.68), at(1.0, 1.0)], Stroke::new(2.4, c));
            p.line_segment([at(0.42, 0.22), at(0.42, 0.46)], Stroke::new(1.8, crate::theme::ORANGE));
            p.circle_filled(at(0.42, 0.6), w * 0.05, crate::theme::ORANGE);
        }
        Icon::Pencil => {
            p.add(Shape::closed_line(vec![at(0.02, 0.98), at(0.1, 0.68), at(0.76, 0.02), at(0.98, 0.24), at(0.32, 0.9)], s));
            p.line_segment([at(0.62, 0.16), at(0.84, 0.38)], thin);
        }
        Icon::Dimension => {
            p.line_segment([at(0.0, 0.05), at(0.0, 0.6)], thin);
            p.line_segment([at(1.0, 0.05), at(1.0, 0.6)], thin);
            p.line_segment([at(0.0, 0.32), at(1.0, 0.32)], s);
            for (x, d) in [(0.0, 0.18), (1.0, -0.18)] {
                p.line_segment([at(x, 0.32), at(x + d, 0.2)], s);
                p.line_segment([at(x, 0.32), at(x + d, 0.44)], s);
            }
            p.line_segment([at(0.0, 0.9), at(1.0, 0.9)], Stroke::new(2.4, c));
        }
        Icon::Extend => {
            p.line_segment([at(0.0, 0.5), at(0.45, 0.5)], Stroke::new(2.4, c));
            p.extend(Shape::dashed_line(&[at(0.45, 0.5), at(0.9, 0.5)], thin, 2.5, 2.0));
            p.line_segment([at(0.95, 0.05), at(0.95, 0.95)], s);
        }
        Icon::Break => {
            p.line_segment([at(0.0, 0.5), at(0.36, 0.5)], s);
            p.line_segment([at(0.64, 0.5), at(1.0, 0.5)], s);
            p.line_segment([at(0.44, 0.75), at(0.56, 0.25)], thin);
            for x in [0.36, 0.64] {
                p.circle_filled(at(x, 0.5), w * 0.08, c);
            }
        }
        Icon::Fillet => {
            let mut pts = vec![at(0.05, 1.0)];
            pts.extend(circle_pts(at(0.55, 0.55), w * 0.5, PI, PI / 2.0, 10));
            pts.push(at(1.0, 0.05));
            p.add(Shape::line(pts, s));
            p.extend(Shape::dashed_line(&[at(0.05, 0.5), at(0.05, 0.05), at(0.5, 0.05)], thin, 2.5, 2.0));
        }
        Icon::Spline => {
            let pts: Vec<Pos2> = (0..=16).map(|i| i as f32 / 16.0).map(|t| at(t, 0.5 - 0.38 * (t * TAU).sin())).collect();
            p.add(Shape::line(pts, s));
            for (x, y) in [(0.0, 0.5), (0.25, 0.12), (0.75, 0.88), (1.0, 0.5)] {
                p.circle_filled(at(x, y), w * 0.08, c);
            }
        }
        Icon::Dashed => {
            p.extend(Shape::dashed_line(&[at(0.0, 0.9), at(1.0, 0.1)], s, 4.0, 3.0));
        }
        // A level / plumb line between two dots: still readable at symbol size.
        Icon::ConHorizontal => {
            p.line_segment([at(0.08, 0.5), at(0.92, 0.5)], Stroke::new(1.8, c));
            p.circle_filled(at(0.08, 0.5), w * 0.13, c);
            p.circle_filled(at(0.92, 0.5), w * 0.13, c);
        }
        Icon::ConVertical => {
            p.line_segment([at(0.5, 0.08), at(0.5, 0.92)], Stroke::new(1.8, c));
            p.circle_filled(at(0.5, 0.08), w * 0.13, c);
            p.circle_filled(at(0.5, 0.92), w * 0.13, c);
        }
        Icon::ConParallel => {
            p.line_segment([at(0.05, 0.75), at(0.6, 0.05)], s);
            p.line_segment([at(0.4, 0.95), at(0.95, 0.25)], s);
        }
        Icon::ConPerp => {
            p.line_segment([at(0.05, 0.9), at(0.95, 0.9)], s);
            p.line_segment([at(0.5, 0.05), at(0.5, 0.9)], s);
            p.add(Shape::line(vec![at(0.5, 0.65), at(0.74, 0.65), at(0.74, 0.9)], thin));
        }
        Icon::ConTangent => {
            p.circle_stroke(at(0.5, 0.62), w * 0.36, s);
            p.line_segment([at(0.0, 0.25), at(1.0, 0.25)], s);
        }
        Icon::ConEqual => {
            p.line_segment([at(0.15, 0.35), at(0.85, 0.35)], Stroke::new(2.4, c));
            p.line_segment([at(0.15, 0.65), at(0.85, 0.65)], Stroke::new(2.4, c));
        }
        Icon::ConCoincident => {
            p.add(Shape::line(vec![at(0.05, 0.15), at(0.5, 0.6), at(0.98, 0.35)], s));
            p.circle_filled(at(0.5, 0.6), w * 0.13, crate::theme::ORANGE);
        }
        Icon::ConMidpoint => {
            p.line_segment([at(0.0, 0.7), at(1.0, 0.7)], s);
            p.add(Shape::closed_line(vec![at(0.5, 0.62), at(0.34, 0.3), at(0.66, 0.3)], s));
        }
        Icon::ConSymmetric => {
            p.extend(Shape::dashed_line(&[at(0.5, 0.0), at(0.5, 1.0)], thin, 3.0, 2.0));
            p.add(Shape::line(vec![at(0.32, 0.2), at(0.05, 0.5), at(0.32, 0.8)], s));
            p.add(Shape::line(vec![at(0.68, 0.2), at(0.95, 0.5), at(0.68, 0.8)], s));
        }
        Icon::ConConcentric => {
            p.circle_stroke(ctr, w * 0.46, s);
            p.circle_stroke(ctr, w * 0.22, s);
            p.circle_filled(ctr, w * 0.05, c);
        }
        Icon::ConCollinear => {
            p.line_segment([at(0.0, 0.9), at(0.38, 0.55)], Stroke::new(2.2, c));
            p.line_segment([at(0.62, 0.35), at(1.0, 0.0)], Stroke::new(2.2, c));
            p.extend(Shape::dashed_line(&[at(0.38, 0.55), at(0.62, 0.35)], thin, 2.0, 2.0));
        }
        Icon::ConFix => {
            p.rect_stroke(Rect::from_min_max(at(0.18, 0.45), at(0.82, 0.95)), 2.0, s, egui::StrokeKind::Middle);
            p.add(Shape::line(circle_pts(at(0.5, 0.45), w * 0.22, 0.0, PI, 10), s));
        }
        Icon::ConHv => {
            p.line_segment([at(0.12, 0.05), at(0.12, 0.88)], s);
            p.line_segment([at(0.35, 0.88), at(0.98, 0.88)], s);
        }
        Icon::AutoConstrain => {
            p.rect_stroke(Rect::from_min_max(at(0.0, 0.12), at(1.0, 0.88)), 2.0, s, egui::StrokeKind::Middle);
            p.line_segment([at(0.2, 0.42), at(0.8, 0.42)], thin);
            p.line_segment([at(0.2, 0.62), at(0.8, 0.62)], thin);
        }
        Icon::LineMid => {
            p.line_segment([at(0.02, 0.98), at(0.98, 0.02)], s);
            p.circle_filled(ctr, 2.6, c);
        }
        Icon::RectSide => {
            p.add(Shape::closed_line(vec![at(0.0, 0.58), at(0.68, 0.06), at(1.0, 0.42), at(0.32, 0.94)], s));
        }
        Icon::RectCentre | Icon::RectEdge | Icon::RectRound => {
            p.rect_stroke(Rect::from_min_max(at(0.02, 0.17), at(0.98, 0.83)), if icon == Icon::RectRound { w * 0.2 } else { 1.0 }, s, egui::StrokeKind::Middle);
            if icon != Icon::RectRound {
                p.circle_filled(if icon == Icon::RectCentre { ctr } else { at(0.02, 0.5) }, 2.6, c);
            }
        }
        Icon::Circle2 | Icon::Circle3 => {
            p.circle_stroke(ctr, w * 0.46, s);
            let on: &[f32] = if icon == Icon::Circle2 { &[0.0, PI] } else { &[PI / 2.0, PI * 7.0 / 6.0, PI * 11.0 / 6.0] };
            for a in on {
                p.circle_filled(ctr + vec2(a.cos(), -a.sin()) * w * 0.46, 2.6, c);
            }
        }
        Icon::CircleTan2 | Icon::CircleTan3 => {
            p.circle_stroke(at(0.52, 0.56), w * 0.3, s);
            p.line_segment([at(0.0, 0.9), at(1.0, 0.9)], thin);
            p.line_segment([at(0.0, 0.95), at(0.5, 0.0)], thin);
            if icon == Icon::CircleTan3 {
                p.line_segment([at(1.0, 0.95), at(0.5, 0.0)], thin);
            }
        }
        Icon::ArcCentre => {
            p.add(Shape::line(circle_pts(at(0.2, 0.85), w * 0.72, -0.1, PI / 2.0 + 0.1, 14), s));
            p.circle_filled(at(0.2, 0.85), 2.4, c);
        }
        Icon::ArcTangent => {
            p.line_segment([at(0.0, 0.9), at(0.45, 0.9)], thin);
            p.add(Shape::line(circle_pts(at(0.45, 0.42), w * 0.48, -PI / 2.0, PI / 3.0, 14), s));
        }
        Icon::SlotOverall | Icon::SlotCentre => {
            p.rect_stroke(Rect::from_min_max(at(0.0, 0.26), at(1.0, 0.74)), w * 0.24, s, egui::StrokeKind::Middle);
            if icon == Icon::SlotCentre {
                p.circle_filled(ctr, 2.4, c);
            } else {
                p.circle_filled(at(0.0, 0.5), 2.4, c);
                p.circle_filled(at(1.0, 0.5), 2.4, c);
            }
        }
        Icon::SlotArc | Icon::SlotArcCentre => {
            let o = at(0.5, 1.05);
            for r in [0.98, 0.6] {
                p.add(Shape::line(circle_pts(o, w * r, PI * 0.24, PI * 0.76, 16), s));
            }
            for a in [PI * 0.24, PI * 0.76] {
                let q = o + vec2(a.cos(), -a.sin()) * w * 0.79;
                let out = if a < 1.5 { a - PI / 2.0 } else { a + PI / 2.0 };
                p.add(Shape::line(circle_pts(q, w * 0.19, out - PI / 2.0, out + PI / 2.0, 8), s));
            }
            if icon == Icon::SlotArcCentre {
                p.circle_filled(at(0.5, 0.95), 2.4, c);
            }
        }
        Icon::PolyOut | Icon::PolyEdge => {
            let pts: Vec<Pos2> = (0..6).map(|k| ctr + egui::Vec2::angled(TAU * (k as f32 + 0.5) / 6.0) * w * 0.48).collect();
            if icon == Icon::PolyEdge {
                p.line_segment([pts[0], pts[1]], Stroke::new(3.4, c));
            } else {
                p.circle_stroke(ctr, w * 0.4, thin);
            }
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Point => {
            p.circle_filled(ctr, w * 0.13, c);
            p.line_segment([at(0.5, 0.1), at(0.5, 0.9)], thin);
            p.line_segment([at(0.1, 0.5), at(0.9, 0.5)], thin);
        }
        Icon::XLine => {
            p.extend(Shape::dashed_line(&[at(0.0, 1.0), at(1.0, 0.0)], s, 5.0, 2.5));
        }
        Icon::XLineH => {
            p.extend(Shape::dashed_line(&[at(0.0, 0.5), at(1.0, 0.5)], s, 5.0, 2.5));
        }
        Icon::XLineV => {
            p.extend(Shape::dashed_line(&[at(0.5, 0.0), at(0.5, 1.0)], s, 5.0, 2.5));
        }
        Icon::Centerline => {
            for (a, b) in [(0.0, 0.34), (0.44, 0.56), (0.66, 1.0)] {
                p.line_segment([at(a, 1.0 - a), at(b, 1.0 - b)], s);
            }
        }
        Icon::Circular => {
            for k in 0..6 {
                p.circle(ctr + egui::Vec2::angled(TAU * k as f32 / 6.0) * w * 0.4, w * 0.12, if k == 5 { c } else { c.gamma_multiply(0.35) }, thin);
            }
        }
        Icon::Rows => {
            for (x, y) in [(0.14, 0.24), (0.5, 0.24), (0.86, 0.24), (0.14, 0.76), (0.5, 0.76), (0.86, 0.76)] {
                p.rect(Rect::from_center_size(at(x, y), vec2(w * 0.24, w * 0.24)), 1.0, if x < 0.2 && y > 0.5 { c } else { c.gamma_multiply(0.35) }, thin, egui::StrokeKind::Middle);
            }
        }
        Icon::Chamfer => {
            p.add(Shape::line(vec![at(0.08, 0.98), at(0.08, 0.5), at(0.5, 0.08), at(0.98, 0.08)], s));
        }
        Icon::Scale => {
            p.rect_stroke(Rect::from_min_max(at(0.0, 0.5), at(0.5, 1.0)), 1.0, s, egui::StrokeKind::Middle);
            p.rect_stroke(Rect::from_min_max(at(0.0, 0.05), at(0.95, 1.0)), 1.0, thin, egui::StrokeKind::Middle);
            p.line_segment([at(0.55, 0.45), at(0.8, 0.2)], s);
        }
        Icon::Project => {
            p.add(Shape::closed_line(vec![at(0.0, 0.8), at(0.35, 0.6), at(1.0, 0.75), at(0.62, 0.98)], s));
            p.line_segment([at(0.5, 0.0), at(0.5, 0.52)], thin);
            p.add(Shape::line(vec![at(0.36, 0.38), at(0.5, 0.54), at(0.64, 0.38)], thin));
        }
        Icon::Report => {
            p.circle_stroke(at(0.42, 0.42), w * 0.34, s);
            p.line_segment([at(0.68, 0.68), at(1.0, 1.0)], Stroke::new(2.4, c));
        }
        Icon::Fx => {
            p.text(at(0.5, 0.48), egui::Align2::CENTER_CENTER, "fx", egui::FontId::proportional(w * 0.95), c);
        }
        Icon::Cross => {
            p.line_segment([at(0.15, 0.15), at(0.85, 0.85)], s);
            p.line_segment([at(0.85, 0.15), at(0.15, 0.85)], s);
        }
        Icon::LookAt => {
            p.rect_stroke(Rect::from_min_max(at(0.38, 0.05), at(0.95, 0.95)), 1.5, s, egui::StrokeKind::Middle);
            p.line_segment([at(0.0, 0.5), at(0.66, 0.5)], s);
            p.add(Shape::line(vec![at(0.48, 0.32), at(0.66, 0.5), at(0.48, 0.68)], s));
        }
        Icon::Eye => {
            p.add(Shape::line((0..=12).map(|i| { let t = i as f32 / 12.0; at(t, 0.5 - 0.3 * (PI * t).sin()) }).collect(), thin));
            p.add(Shape::line((0..=12).map(|i| { let t = i as f32 / 12.0; at(t, 0.5 + 0.3 * (PI * t).sin()) }).collect(), thin));
            p.circle_filled(ctr, w * 0.14, c);
        }
        Icon::Bridge => {
            p.circle_stroke(ctr, w * 0.42, s);
            p.circle_stroke(ctr, w * 0.2, s);
            p.rect_filled(Rect::from_center_size(ctr, vec2(w * 0.95, w * 0.12)), 0.0, c);
        }
        Icon::Explode => {
            for k in 0..8 {
                let a = k as f32 * TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([ctr + d * w * 0.18, ctr + d * w * 0.48], s);
            }
        }
        Icon::Join => {
            p.add(Shape::line(vec![at(0.05, 0.8), at(0.4, 0.5)], s));
            p.add(Shape::line(vec![at(0.6, 0.5), at(0.95, 0.2)], s));
            p.circle_stroke(at(0.5, 0.5), w * 0.1, thin);
        }
    }
}

/// Small icon-only button.
pub fn small_button(ui: &mut egui::Ui, icon: Icon, selected: bool, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(27.0, 24.0), egui::Sense::click());
    let hovered = resp.hovered() && ui.is_enabled();
    ui.painter().rect_filled(rect, 4.0, if selected { crate::theme::ACCENT_DIM } else if hovered { crate::theme::HOVER_BG } else { Color32::TRANSPARENT });
    let col = if !ui.is_enabled() { crate::theme::TEXT_DIM.gamma_multiply(0.5) } else if selected || hovered { Color32::WHITE } else { crate::theme::TEXT };
    paint(ui.painter(), Rect::from_center_size(rect.center(), vec2(19.0, 19.0)), icon, col);
    resp.on_hover_text(tip)
}

/// The main action of a toolbar (Save .nc): green, so it stands out without looking like a
/// switch that's on.
pub fn primary_button(ui: &mut egui::Ui, icon: Icon, label: &str, tip: &str) -> egui::Response {
    let r = crate::sc_ui::tool(ui, icon, Tint::Green, label, false, tip);
    ui.painter().rect_stroke(r.rect.shrink(0.5), 5.0, Stroke::new(1.2, crate::theme::SK_LINE), egui::StrokeKind::Inside);
    r
}

/// Icon over a label, for the ribbon and the touch bar.
pub fn big_button(ui: &mut egui::Ui, icon: Icon, label: &str, selected: bool, tip: &str) -> egui::Response {
    crate::sc_ui::tool(ui, icon, Tint::Plain, label, selected, tip)
}
