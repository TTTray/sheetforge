//! Simulate workspace: a 3D digital twin of the table running the real G-code.
//!
//! A CrossFire PRO, PRO MAX or XR is drawn from a detailed model (`table_model`); other tables from
//! simple shapes sized by the machine profile. Both go to the graphics card (`gl3d`). Where that
//! isn't available, a tiny software renderer (flat-shaded faces, painter's sort) draws the simple
//! shapes instead.

use crate::app::App;
use crate::gl3d::{Frame, Lines, Renderer, Solid, Width};
use crate::{table_model, theme};
use egui::{Color32, Pos2, Rect, RichText, Shape, Stroke, pos2, vec2};
use sheetforge_core::library::{FrameStyle, Machine, TableModel, TorchHolder, TorchModel, TwinConfig};
use sheetforge_core::job::{self, Setup};
use sheetforge_core::sim::{Pose, StepKind, Track, V3, v3};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ViewPreset {
    Iso,
    Top,
    Front,
    Side,
}

/// Orbit camera around a target point (mm, Z up).
#[derive(Clone, Copy)]
pub struct Cam3 {
    pub yaw: f64,
    pub pitch: f64,
    pub dist: f64,
    pub target: V3,
    pub fov: f64,
}

impl Cam3 {
    fn eye(&self) -> V3 {
        let (cp, sp) = (self.pitch.cos(), self.pitch.sin());
        v3(self.target.x + self.dist * cp * self.yaw.sin(), self.target.y - self.dist * cp * self.yaw.cos(), self.target.z + self.dist * sp)
    }
    fn basis(&self) -> (V3, V3, V3, V3) {
        let e = self.eye();
        let f = norm(sub(self.target, e));
        let mut r = cross(f, v3(0.0, 0.0, 1.0));
        if len(r) < 1e-9 {
            r = v3(1.0, 0.0, 0.0);
        }
        let r = norm(r);
        let u = cross(r, f);
        (e, r, u, f)
    }

    /// Back off, starting close to the target, until these points fill `rect` but for a margin.
    fn stand_back(&mut self, pts: &[V3], rect: Rect) {
        self.dist = 400.0;
        let room = rect.shrink2(rect.size() * 0.04);
        for _ in 0..600 {
            let pr = Proj::new(self, rect);
            let at: Option<Vec<(Pos2, f64)>> = pts.iter().map(|q| pr.p(*q)).collect();
            let mut fits = false;
            if let Some(at) = at {
                let near = at.iter().map(|s| s.1).fold(f64::MAX, f64::min);
                let b = at.iter().fold(Rect::NOTHING, |b, s| b.union(Rect::from_min_max(s.0, s.0)));
                // Keep it in the middle of the picture, not of the space it takes up. (What is
                // nearest moves the most on the screen: going by that never goes too far.)
                let off = b.center() - rect.center();
                let k = near / pr.focal;
                self.target = add(self.target, add(mul(pr.r, off.x as f64 * k), mul(pr.u, -off.y as f64 * k)));
                fits = b.width() <= room.width() && b.height() <= room.height();
                if fits && off.length() < 0.01 * rect.width().min(rect.height()) {
                    break;
                }
            }
            if !fits {
                self.dist *= 1.025;
            }
        }
    }
}

impl Cam3 {
    /// The same view as [`Proj`], as a matrix for the graphics card (column by column).
    fn matrix(&self, aspect: f64) -> crate::gl3d::M4 {
        let (e, r, u, f) = self.basis();
        let k = 1.0 / (self.fov * 0.5).tan();
        let (near, far) = ((self.dist * 0.05).clamp(2.0, 400.0), self.dist + 12000.0);
        let (a, b) = ((far + near) / (far - near), -2.0 * far * near / (far - near));
        let row = |v: V3, s: f64| [v.x * s, v.y * s, v.z * s, -dot(v, e) * s];
        let (x, y, w) = (row(r, k / aspect), row(u, k), row(f, 1.0));
        let z = [w[0] * a, w[1] * a, w[2] * a, w[3] * a + b];
        std::array::from_fn(|i| [x, y, z, w][i % 4][i / 4] as f32)
    }
}

fn sub(a: V3, b: V3) -> V3 {
    v3(a.x - b.x, a.y - b.y, a.z - b.z)
}
fn add(a: V3, b: V3) -> V3 {
    v3(a.x + b.x, a.y + b.y, a.z + b.z)
}
fn mul(a: V3, s: f64) -> V3 {
    v3(a.x * s, a.y * s, a.z * s)
}
fn dot(a: V3, b: V3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}
fn cross(a: V3, b: V3) -> V3 {
    v3(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x)
}
fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn norm(a: V3) -> V3 {
    let l = len(a);
    if l < 1e-12 { a } else { mul(a, 1.0 / l) }
}

/// Projects world points into a screen rect.
struct Proj {
    e: V3,
    r: V3,
    u: V3,
    f: V3,
    focal: f64,
    c: Pos2,
}

impl Proj {
    fn new(cam: &Cam3, rect: Rect) -> Proj {
        let (e, r, u, f) = cam.basis();
        let focal = rect.height() as f64 * 0.5 / (cam.fov * 0.5).tan();
        Proj { e, r, u, f, focal, c: rect.center() }
    }
    /// Screen point and depth (None behind the camera).
    fn p(&self, w: V3) -> Option<(Pos2, f64)> {
        let d = sub(w, self.e);
        let z = dot(d, self.f);
        if z < 1.0 {
            return None;
        }
        let x = dot(d, self.r) * self.focal / z;
        let y = dot(d, self.u) * self.focal / z;
        Some((pos2(self.c.x + x as f32, self.c.y - y as f32), z))
    }
}

/// A flat polygon, wound counter-clockwise seen from outside.
struct Face {
    pts: Vec<V3>,
    col: Color32,
    /// Part of a round surface: no lines between its faces.
    round: bool,
}

struct Mesh {
    faces: Vec<Face>,
}

impl Mesh {
    fn new() -> Mesh {
        Mesh { faces: vec![] }
    }
    fn quad(&mut self, a: V3, b: V3, c: V3, d: V3, col: Color32) {
        self.faces.push(Face { pts: vec![a, b, c, d], col, round: false });
    }
    /// Axis-aligned box.
    fn cuboid(&mut self, lo: V3, hi: V3, col: Color32) {
        let (x0, y0, z0, x1, y1, z1) = (lo.x, lo.y, lo.z, hi.x, hi.y, hi.z);
        let p = |x, y, z| v3(x, y, z);
        self.quad(p(x0, y0, z1), p(x1, y0, z1), p(x1, y1, z1), p(x0, y1, z1), col); // top
        self.quad(p(x0, y1, z0), p(x1, y1, z0), p(x1, y0, z0), p(x0, y0, z0), col); // bottom
        self.quad(p(x0, y0, z0), p(x1, y0, z0), p(x1, y0, z1), p(x0, y0, z1), col); // front (−y)
        self.quad(p(x1, y1, z0), p(x0, y1, z0), p(x0, y1, z1), p(x1, y1, z1), col); // back
        self.quad(p(x0, y1, z0), p(x0, y0, z0), p(x0, y0, z1), p(x0, y1, z1), col); // left
        self.quad(p(x1, y0, z0), p(x1, y1, z0), p(x1, y1, z1), p(x1, y0, z1), col); // right
    }
    /// Vertical frustum (cylinder when r0 == r1) from z0 to z1 around (cx, cy).
    fn frustum(&mut self, cx: f64, cy: f64, z0: f64, z1: f64, r0: f64, r1: f64, n: usize, col: Color32) {
        let ring = |r: f64, z: f64| -> Vec<V3> { (0..n).map(|k| {
            let a = k as f64 / n as f64 * std::f64::consts::TAU;
            v3(cx + r * a.cos(), cy + r * a.sin(), z)
        }).collect() };
        let (lo, hi) = (ring(r0, z0), ring(r1, z1));
        for k in 0..n {
            let k2 = (k + 1) % n;
            self.faces.push(Face { pts: vec![lo[k], lo[k2], hi[k2], hi[k]], col, round: true });
        }
        self.faces.push(Face { pts: hi.clone(), col, round: false });
        self.faces.push(Face { pts: lo.into_iter().rev().collect(), col, round: false });
    }
    /// Hand the faces to the graphics-card renderer.
    fn send(&self, to: &mut Solid, metal: u8) {
        for f in self.faces.iter().filter(|f| f.pts.len() > 2) {
            let n = norm(cross(sub(f.pts[1], f.pts[0]), sub(f.pts[2], f.pts[0])));
            let pts: Vec<[f32; 3]> = f.pts.iter().map(|p| f3(*p)).collect();
            to.face(&pts, f3(n), [f.col.r(), f.col.g(), f.col.b()], metal, !f.round);
        }
    }
}

fn f3(v: V3) -> [f32; 3] {
    [v.x as f32, v.y as f32, v.z as f32]
}

const IN: f64 = 25.4;
const SHEET: Color32 = Color32::from_rgb(150, 158, 168);

/// CrossFire PRO-style open frame. For a PRO's 48.25″ × 33.3″ of travel it comes to the published
/// 69.5″ × 54.2″ overall and 30.4″ high, on 2″ square legs 62¾″ × 29⅛″ outside to outside; other
/// bed sizes stretch it. Returns (frame, slats, sheet) layers.
fn pro_static(m: &Machine, sheet: (f64, f64, f64)) -> (Mesh, Mesh, Mesh) {
    let t = &m.twin;
    let (bw, bh) = (m.bed_w, m.bed_h);
    let (cx, cy) = (bw * 0.5, bh * 0.5);
    let frame = c3(t.frame_color);
    let alu = Color32::from_rgb(178, 184, 192);
    let dark = Color32::from_rgb(24, 25, 28);
    let mut s = Mesh::new();
    let mut sl = Mesh::new();
    let mut sh = Mesh::new();
    // Leg spacing grows with the bed: 62.75″ wide and 29.13″ deep on a PRO.
    let lx = bw * 0.5 + 7.25 * IN; // outer half-width
    let ly = (bh * 0.5 - 2.085 * IN).max(4.0 * IN); // outer half-depth
    let rail_top = 0.6 * IN; // top of the linear rails (slat tops are z = 0)
    let floor = rail_top - 30.4 * IN;
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let x = cx + sx * (lx - 1.0 * IN);
        let y = cy + sy * (ly - 1.0 * IN);
        // 2″ square leg on a levelling foot.
        s.cuboid(v3(x - 1.0 * IN, y - 1.0 * IN, floor + 1.4 * IN), v3(x + 1.0 * IN, y + 1.0 * IN, -4.0 * IN), frame);
        s.frustum(x, y, floor, floor + 1.4 * IN, 1.2 * IN, 0.9 * IN, 8, dark);
    }
    // Long rails (front / back) on top of the legs.
    for sy in [-1.0, 1.0] {
        let y = cy + sy * (ly - 1.0 * IN);
        s.cuboid(v3(cx - lx - 1.5 * IN, y - 1.0 * IN, -7.0 * IN), v3(cx + lx + 1.5 * IN, y + 1.0 * IN, -4.0 * IN), frame);
    }
    // End beams the gantry rides on, longer than the legs are apart (they overhang).
    let ey = bh * 0.5 + 10.45 * IN; // half-length of the end beams
    for sx in [-1.0, 1.0] {
        let x = cx + sx * (lx + 0.5 * IN);
        s.cuboid(v3(x - 1.0 * IN, cy - ey, -3.0 * IN), v3(x + 1.0 * IN, cy + ey, 0.0), frame);
        // Linear rail on top.
        s.cuboid(v3(x - 0.6 * IN, cy - ey + 0.5 * IN, 0.0), v3(x + 0.6 * IN, cy + ey - 0.5 * IN, rail_top), alu);
        // Posts from the end beams down to the long rails.
        for sy in [-1.0, 1.0] {
            let y = cy + sy * (ly - 1.0 * IN);
            s.cuboid(v3(x - 1.0 * IN, y - 1.0 * IN, -4.0 * IN), v3(x + 1.0 * IN, y + 1.0 * IN, -3.0 * IN), frame);
        }
    }
    // Water pan between the end beams.
    if t.water_tray {
        let (px0, px1, py0, py1) = (cx - lx + 2.0 * IN, cx + lx - 2.0 * IN, -1.5 * IN, bh + 1.5 * IN);
        s.cuboid(v3(px0, py0, -4.5 * IN), v3(px1, py1, -0.9 * IN), Color32::from_rgb(52, 56, 62));
        // Water just above the pan's top face (under it, the solid pan would hide it).
        let wz = -0.85 * IN;
        s.quad(v3(px0 + 8.0, py0 + 8.0, wz), v3(px1 - 8.0, py0 + 8.0, wz), v3(px1 - 8.0, py1 - 8.0, wz), v3(px0 + 8.0, py1 - 8.0, wz), Color32::from_rgb(38, 70, 92));
    }
    // Slats: thin plates running front to back, a centre support and slat holders.
    if t.slat_pitch > 1.0 {
        let n = (bw / t.slat_pitch).floor() as usize;
        let slat = Color32::from_rgb(104, 108, 114);
        for k in 0..=n {
            let x = k as f64 * t.slat_pitch + (bw - n as f64 * t.slat_pitch) * 0.5;
            sl.cuboid(v3(x - 0.06 * IN, -0.6 * IN, -1.25 * IN), v3(x + 0.06 * IN, bh + 0.6 * IN, 0.0), slat);
        }
        s.cuboid(v3(cx - 0.5 * IN, -IN, -1.8 * IN), v3(cx + 0.5 * IN, bh + 1.0 * IN, -1.25 * IN), frame);
    }
    let (sw, shh, th) = sheet;
    sh.cuboid(v3(0.0, 0.0, 0.0), v3(sw, shh, th.max(0.5)), Color32::from_rgb(150, 158, 168));
    (s, sl, sh)
}

/// PRO-style gantry: end plates with motors on the linear rails, a box beam, the carriage and
/// Z column on its front face with the motor on top, the torch slide and clamp.
fn pro_moving(m: &Machine, tip: V3, torch_on: bool) -> Mesh {
    let t = &m.twin;
    let (bw, _bh) = (m.bed_w, m.bed_h);
    let cx = bw * 0.5;
    let lx = bw * 0.5 + 7.25 * IN;
    let gantry = c3(t.gantry_color);
    let alu = Color32::from_rgb(178, 184, 192);
    let motor = Color32::from_rgb(22, 22, 24);
    let mut s = Mesh::new();
    let r = t.torch_dia * 0.5;
    // The torch sits in front of the Z column, which sits in front of the beam.
    let col_front = tip.y + r + 0.35 * IN;
    let col_back = col_front + 2.2 * IN;
    let beam_front = col_back + 0.6 * IN;
    let beam_back = beam_front + 2.5 * IN;
    let yb = (beam_front + beam_back) * 0.5;
    let (bz0, bz1) = (4.5 * IN, 8.5 * IN);
    // End plates and gantry motors.
    for sx in [-1.0, 1.0] {
        let x = cx + sx * (lx + 0.5 * IN);
        let xo = x + sx * 1.0 * IN;
        s.cuboid(v3(xo.min(xo + sx * 0.5 * IN), yb - 4.0 * IN, 0.2 * IN), v3(xo.max(xo + sx * 0.5 * IN), yb + 4.0 * IN, bz1 + 1.0 * IN), gantry);
        // NEMA 23 motor sticking out, with its silver end cap.
        let m0 = xo + sx * 0.5 * IN;
        let m1 = m0 + sx * 1.375 * IN;
        s.cuboid(v3(m0.min(m1), yb - 1.15 * IN, 2.0 * IN), v3(m0.max(m1), yb + 1.15 * IN, 4.3 * IN), motor);
    }
    // Beam.
    s.cuboid(v3(cx - lx - 1.5 * IN, beam_front, bz0), v3(cx + lx + 1.5 * IN, beam_back, bz1), gantry);
    // Carriage plate.
    s.cuboid(v3(tip.x - 2.6 * IN, col_back, bz0 - 1.0 * IN), v3(tip.x + 2.6 * IN, beam_front, bz1 + 1.2 * IN), alu);
    // Z column with its motor on top.
    let (cz0, cz1) = (bz0 - 2.0 * IN, bz1 + 9.0 * IN);
    s.cuboid(v3(tip.x - 1.3 * IN, col_front + 0.4 * IN, cz0), v3(tip.x + 1.3 * IN, col_back, cz1), alu);
    s.cuboid(v3(tip.x - 1.15 * IN, col_front + 0.4 * IN, cz1), v3(tip.x + 1.15 * IN, col_back - 0.05 * IN, cz1 + 2.6 * IN), motor);
    // Torch slide (moves with Z) and clamp.
    let body_bot = tip.z + t.nozzle_len;
    let body_top = body_bot + t.torch_len;
    let hz = body_bot + 1.5 * IN;
    s.cuboid(v3(tip.x - 1.0 * IN, col_front, hz), v3(tip.x + 1.0 * IN, col_front + 0.4 * IN, hz + 6.0 * IN), alu);
    let clamp = match t.holder {
        TorchHolder::Breakaway => Color32::from_rgb(200, 40, 40),
        _ => alu,
    };
    for zc in [hz + 0.3 * IN, hz + 4.2 * IN] {
        s.cuboid(v3(tip.x - r - 0.25 * IN, tip.y - r - 0.25 * IN, zc), v3(tip.x + r + 0.25 * IN, col_front, zc + 1.0 * IN), clamp);
    }
    if t.holder == TorchHolder::FloatingHead {
        // Float switch housing.
        s.cuboid(v3(tip.x - 0.6 * IN, col_front - 0.05 * IN, hz + 6.0 * IN), v3(tip.x + 0.6 * IN, col_front + 0.35 * IN, hz + 7.0 * IN), Color32::from_rgb(210, 160, 40));
    }
    if t.torch == TorchModel::NoTorch {
        return s;
    }
    // Torch body and consumables.
    s.frustum(tip.x, tip.y, body_bot, body_top, r, r, 10, Color32::from_rgb(30, 30, 32));
    s.frustum(tip.x, tip.y, tip.z, body_bot, r * 0.32, r * 0.8, 10, if torch_on { Color32::from_rgb(230, 170, 90) } else { Color32::from_rgb(196, 138, 72) });
    s
}

/// A straight machine torch of the size set in the machine profile.
fn plain_torch(s: &mut Mesh, t: &TwinConfig, tip: V3, n: usize) {
    let (r, bot) = (t.torch_dia * 0.5, tip.z + t.nozzle_len);
    s.frustum(tip.x, tip.y, bot, bot + t.torch_len, r, r, n, Color32::from_rgb(30, 30, 32));
    s.frustum(tip.x, tip.y, bot + t.torch_len, bot + t.torch_len + 60.0, r * 0.75, r * 0.45, n, Color32::from_rgb(24, 24, 26));
    s.frustum(tip.x, tip.y, tip.z, bot, r * 0.32, r * 0.8, n, Color32::from_rgb(196, 138, 72));
}

/// Draw meshes with flat shading, back-face culling and a far-to-near sort.
fn draw_meshes(p: &egui::Painter, pr: &Proj, meshes: &[&Mesh]) {
    let light = norm(v3(-0.4, -0.6, 1.0));
    let mut list: Vec<(f64, Vec<Pos2>, Color32)> = vec![];
    for m in meshes {
        for f in &m.faces {
            if f.pts.len() < 3 {
                continue;
            }
            let n = norm(cross(sub(f.pts[1], f.pts[0]), sub(f.pts[2], f.pts[0])));
            if dot(n, sub(pr.e, f.pts[0])) <= 0.0 {
                continue;
            }
            let mut pts = Vec::with_capacity(f.pts.len());
            let mut depth = 0.0;
            let mut ok = true;
            for q in &f.pts {
                match pr.p(*q) {
                    Some((s, z)) => {
                        pts.push(s);
                        depth += z;
                    }
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            let k = (0.5 + 0.5 * dot(n, light).max(0.0)) as f32;
            let c = f.col;
            let col = Color32::from_rgba_unmultiplied((c.r() as f32 * k) as u8, (c.g() as f32 * k) as u8, (c.b() as f32 * k) as u8, c.a());
            list.push((depth / f.pts.len() as f64, pts, col));
        }
    }
    list.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, pts, col) in list {
        // Outline only faces with some body: on a sliver (a face seen edge-on) the outline's
        // sharp corner joins shoot out as long spikes.
        let n = pts.len();
        let area: f32 = (0..n).map(|i| pts[i].x * pts[(i + 1) % n].y - pts[(i + 1) % n].x * pts[i].y).sum::<f32>().abs() * 0.5;
        let perim: f32 = (0..n).map(|i| pts[i].distance(pts[(i + 1) % n])).sum();
        let stroke = if area > 12.0 && area / (perim * perim).max(1e-3) > 0.02 {
            Stroke::new(0.6, Color32::from_rgba_unmultiplied((col.r() as f32 * 0.7) as u8, (col.g() as f32 * 0.7) as u8, (col.b() as f32 * 0.7) as u8, col.a()))
        } else {
            Stroke::NONE
        };
        p.add(Shape::convex_polygon(pts, col, stroke));
    }
}

fn c3(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// How far a simple table reaches past its cutting area at each side, and at front and back (mm).
/// From Langmuir's footprints: XR 62.4″ × 108″ around 48″ × 96″, CrossFire 44.2″ × 42.5″ around
/// 25″ × 23″ (and XL 44.2″ × 52.5″ around 25″ × 33″).
fn margins(f: FrameStyle) -> (f64, f64) {
    match f {
        FrameStyle::FullTable => (182.0, 152.0),
        FrameStyle::Benchtop => (244.0, 248.0),
        FrameStyle::OpenFrame => (110.0, 110.0),
        FrameStyle::Diy => (100.0, 100.0),
    }
}

/// The table that never moves, in layers drawn bottom-up: (frame + tray + rails, slats, sheet).
fn static_scene(m: &Machine, sheet: (f64, f64, f64), slats: bool) -> (Mesh, Mesh, Mesh) {
    if m.twin.frame == FrameStyle::OpenFrame {
        return pro_static(m, sheet);
    }
    let t: &TwinConfig = &m.twin;
    let (bw, bh) = (m.bed_w, m.bed_h);
    let mut s = Mesh::new();
    let mut sl = Mesh::new();
    let mut sh_mesh = Mesh::new();
    let frame = c3(t.frame_color);
    let steel = Color32::from_rgb(120, 126, 134);
    let (leg, leg_h, tray_d, rail) = match t.frame {
        FrameStyle::OpenFrame => (50.0, 760.0, 150.0, 50.0),
        FrameStyle::Benchtop => (40.0, 110.0, 90.0, 40.0),
        FrameStyle::FullTable => (90.0, 820.0, 220.0, 80.0),
        FrameStyle::Diy => (40.0, 700.0, 120.0, 40.0),
    };
    let (mx, my) = margins(t.frame);
    let (x0, y0, x1, y1) = (-mx, -my, bw + mx, bh + my);
    // Legs.
    for (lx, ly) in [(x0, y0), (x1 - leg, y0), (x0, y1 - leg), (x1 - leg, y1 - leg)] {
        s.cuboid(v3(lx, ly, -leg_h), v3(lx + leg, ly + leg, -60.0), frame);
    }
    if matches!(t.frame, FrameStyle::OpenFrame | FrameStyle::FullTable | FrameStyle::Diy) {
        // Lower stretchers.
        s.cuboid(v3(x0, y0, -leg_h + 120.0), v3(x1, y0 + leg * 0.6, -leg_h + 160.0), frame);
        s.cuboid(v3(x0, y1 - leg * 0.6, -leg_h + 120.0), v3(x1, y1, -leg_h + 160.0), frame);
    }
    // Water tray.
    if t.water_tray {
        // Around the cutting area, on two cross bars when the frame stands farther out.
        let tray = Color32::from_rgb(44, 52, 60);
        let (rx, ry) = ((mx - 10.0).min(70.0), (my - 10.0).min(70.0));
        s.cuboid(v3(-rx, -ry, -60.0 - tray_d), v3(bw + rx, bh + ry, -60.0), tray);
        if mx > 90.0 {
            for y in [bh * 0.2, bh * 0.8] {
                s.cuboid(v3(x0, y - 20.0, -60.0), v3(-rx, y + 20.0, -30.0), frame);
                s.cuboid(v3(bw + rx, y - 20.0, -60.0), v3(x1, y + 20.0, -30.0), frame);
            }
        }
        // Water surface just under the slats.
        let (wx, wy) = (rx - 4.0, ry - 4.0);
        s.quad(v3(-wx, -wy, -59.0), v3(bw + wx, -wy, -59.0), v3(bw + wx, bh + wy, -59.0), v3(-wx, bh + wy, -59.0), Color32::from_rgb(40, 78, 104));
    }
    // Top frame rails around the bed.
    s.cuboid(v3(x0, y0, -60.0), v3(x1, y0 + rail, -20.0), frame);
    s.cuboid(v3(x0, y1 - rail, -60.0), v3(x1, y1, -20.0), frame);
    s.cuboid(v3(x0, y0, -60.0), v3(x0 + rail, y1, -20.0), frame);
    s.cuboid(v3(x1 - rail, y0, -60.0), v3(x1, y1, -20.0), frame);
    // Y rails the gantry rides on.
    s.cuboid(v3(x0 + 8.0, y0, -20.0), v3(x0 + 38.0, y1, 10.0), steel);
    s.cuboid(v3(x1 - 38.0, y0, -20.0), v3(x1 - 8.0, y1, 10.0), steel);
    // Slats (tops at z = 0) running along Y.
    if slats && t.slat_pitch > 1.0 {
        let n = (bw / t.slat_pitch).floor() as usize;
        let slat = Color32::from_rgb(92, 96, 102);
        for k in 0..=n {
            let x = k as f64 * t.slat_pitch + (bw - n as f64 * t.slat_pitch) * 0.5;
            sl.cuboid(v3(x - 1.5, 0.0, -50.0), v3(x + 1.5, bh, 0.0), slat);
        }
    }
    // The sheet.
    let (sw, sh, th) = sheet;
    sh_mesh.cuboid(v3(0.0, 0.0, 0.0), v3(sw, sh, th.max(0.5)), Color32::from_rgb(150, 158, 168));
    (s, sl, sh_mesh)
}

/// The moving machine at torch position `tip` (x, y, z = tip height above the table).
fn moving_scene(m: &Machine, tip: V3, torch_on: bool) -> Mesh {
    if m.twin.frame == FrameStyle::OpenFrame {
        return pro_moving(m, tip, torch_on);
    }
    let t = &m.twin;
    let mut s = Mesh::new();
    let gantry = c3(t.gantry_color);
    let dark = Color32::from_rgb(34, 36, 40);
    let alu = Color32::from_rgb(170, 176, 184);
    let margin = margins(t.frame).0;
    let (x0, x1) = (-margin + 8.0, m.bed_w + margin - 8.0);
    let body_bot = tip.z + t.nozzle_len;
    let body_top = body_bot + t.torch_len;
    // The beam sits above the torch's highest point.
    let beam_z = (t.torch_len + t.nozzle_len + 60.0).max(220.0);
    let beam_y = tip.y + t.torch_dia * 0.5 + 70.0;
    // Gantry side plates and beam.
    for xs in [x0, x1 - 30.0] {
        s.cuboid(v3(xs, beam_y - 70.0, 10.0), v3(xs + 30.0, beam_y + 70.0, beam_z + 40.0), gantry);
    }
    s.cuboid(v3(x0, beam_y - 35.0, beam_z - 40.0), v3(x1, beam_y + 35.0, beam_z + 40.0), gantry);
    // Carriage on the beam.
    s.cuboid(v3(tip.x - 80.0, beam_y - 50.0, beam_z - 70.0), v3(tip.x + 80.0, beam_y - 34.0, beam_z + 60.0), dark);
    // Z axis plate (moves with the torch).
    let zplate_bot = (body_bot + t.torch_len * 0.25).min(beam_z - 120.0);
    s.cuboid(v3(tip.x - 45.0, beam_y - 62.0, zplate_bot), v3(tip.x + 45.0, beam_y - 50.0, zplate_bot + 220.0), alu);
    // Holder.
    let r = t.torch_dia * 0.5;
    let hz = (body_bot + t.torch_len * 0.35).max(body_bot + 20.0);
    match t.holder {
        TorchHolder::FloatingHead => {
            s.cuboid(v3(tip.x - r - 12.0, tip.y - r - 12.0, hz), v3(tip.x + r + 12.0, tip.y + r + 12.0, hz + 50.0), alu);
            s.cuboid(v3(tip.x - 20.0, tip.y + r + 12.0, hz + 10.0), v3(tip.x + 20.0, beam_y - 62.0, hz + 40.0), alu);
            // Float switch block.
            s.cuboid(v3(tip.x - 14.0, beam_y - 75.0, hz + 52.0), v3(tip.x + 14.0, beam_y - 62.0, hz + 78.0), Color32::from_rgb(210, 160, 40));
        }
        TorchHolder::RigidClamp => {
            s.cuboid(v3(tip.x - r - 8.0, tip.y - r - 8.0, hz), v3(tip.x + r + 8.0, tip.y + r + 8.0, hz + 70.0), dark);
            s.cuboid(v3(tip.x - 25.0, tip.y + r + 8.0, hz + 15.0), v3(tip.x + 25.0, beam_y - 62.0, hz + 55.0), dark);
        }
        TorchHolder::Breakaway => {
            s.frustum(tip.x, tip.y, hz, hz + 18.0, r + 22.0, r + 22.0, 20, Color32::from_rgb(200, 40, 40));
            s.frustum(tip.x, tip.y, hz + 20.0, hz + 40.0, r + 22.0, r + 22.0, 20, alu);
            s.cuboid(v3(tip.x - 20.0, tip.y + r + 10.0, hz + 22.0), v3(tip.x + 20.0, beam_y - 62.0, hz + 40.0), alu);
        }
    }
    if t.torch == TorchModel::NoTorch {
        return s;
    }
    // Torch body and nozzle / shield.
    s.frustum(tip.x, tip.y, body_bot, body_top, r, r, 18, Color32::from_rgb(28, 28, 30));
    s.frustum(tip.x, tip.y, tip.z, body_bot, r * 0.32, r * 0.78, 18, if torch_on { Color32::from_rgb(230, 170, 90) } else { Color32::from_rgb(196, 138, 72) });
    s
}

/// State of the Simulate workspace.
pub struct TwinState {
    pub cam: Cam3,
    pub view: ViewPreset,
    pub follow: bool,
    /// Frame the whole table when the view is next drawn.
    pub fit: bool,
    pub track: Option<Track>,
    /// What the track was built from (program text): rebuilt when it changes.
    pub source: String,
    pub sheet_index: usize,
    pub t: f64,
    pub playing: bool,
    pub speed: f64,
    pub show_rapids: bool,
    pub show_planned: bool,
    pub show_machine: bool,
    pub show_sparks: bool,
    pub error: Option<String>,
    pub last_frame: Option<f64>,
    pub scroll_to_line: bool,
    /// What the current track was built from: rebuilt only when one of these changes.
    pub built_from: Option<(sheetforge_core::Document, Machine, Option<sheetforge_core::post::Post>, usize)>,
    /// Paths cached per track (they never change while the program stays the same).
    pub planned: Vec<Vec<sheetforge_core::V2>>,
    pub rapids: Vec<(sheetforge_core::V2, sheetforge_core::V2)>,
    /// The table, slats and sheet as last built, and what from (they only change with the
    /// machine or the sheet).
    scene: Option<(Machine, (f64, f64, f64), std::rc::Rc<(Mesh, Mesh, Mesh)>)>,
    /// The graphics-card renderer (shared with egui's paint step).
    render: std::sync::Arc<std::sync::Mutex<Renderer>>,
}

impl Default for TwinState {
    fn default() -> Self {
        TwinState {
            cam: Cam3 { yaw: -0.6, pitch: 0.55, dist: 2600.0, target: v3(600.0, 380.0, 0.0), fov: 0.75 },
            view: ViewPreset::Iso,
            follow: false,
            fit: true,
            track: None,
            source: String::new(),
            sheet_index: 0,
            t: 0.0,
            playing: false,
            speed: 5.0,
            show_rapids: true,
            show_planned: true,
            show_machine: true,
            show_sparks: true,
            error: None,
            last_frame: None,
            scroll_to_line: true,
            built_from: None,
            planned: vec![],
            rapids: vec![],
            scene: None,
            render: Default::default(),
        }
    }
}

/// Pick the torch on the table.
pub fn torch_menu(ui: &mut egui::Ui, id: &str, width: f32, t: &mut TwinConfig) {
    let mut pick = t.torch;
    egui::ComboBox::from_id_salt(id).width(width).selected_text(t.torch.label()).truncate().show_ui(ui, |ui| {
        for tm in TorchModel::ALL {
            ui.selectable_value(&mut pick, tm, tm.label());
        }
    });
    if pick != t.torch {
        t.set_torch(pick);
    }
}

impl App {
    /// Post the program (the selected sheet) and run it through the twin when it changed.
    pub fn twin_refresh(&mut self) {
        // Cheap check first (a few µs): the drawing, the machine, its post and the sheet shown.
        // Posting and simulating only happen when one of them changed, never every frame.
        let m = self.machine();
        let post = self.lib.post_of(&m).ok().cloned();
        let key_same = self.twin.built_from.as_ref().is_some_and(|(d, mm, pp, k)| *d == self.doc && *mm == m && *pp == post && *k == self.twin.sheet_index);
        if key_same && (self.twin.track.is_some() || self.twin.error.is_some()) {
            return;
        }
        self.twin.built_from = Some((self.doc.clone(), m.clone(), post, self.twin.sheet_index));
        let made = self.programs(false).and_then(|p| Ok((p, Setup::of(&self.doc, &self.lib)?)));
        let (progs, setup) = match made {
            Ok(p) => p,
            Err(e) => {
                self.twin.track = None;
                self.twin.source.clear();
                self.twin.planned.clear();
                self.twin.rapids.clear();
                self.twin.error = Some(e);
                return;
            }
        };
        self.twin.error = None;
        let k = self.twin.sheet_index;
        // An empty sheet has no program: show the last one that does.
        let Some(prog) = progs.iter().find(|p| p.sheet == k).or(progs.last()) else { return };
        if prog.gcode == self.twin.source && self.twin.track.is_some() {
            return;
        }
        let tr = job::simulate(&self.doc, prog, setup);
        self.twin.planned = tr.burnt(tr.total);
        self.twin.rapids = tr.steps.iter().filter(|s| s.kind == StepKind::Rapid && s.a.xy().dist(s.b.xy()) > 1.0).map(|s| (s.a.xy(), s.b.xy())).collect();
        self.twin.t = self.twin.t.min(tr.total);
        self.twin.track = Some(tr);
        self.twin.source = prog.gcode.clone();
    }

    pub fn twin_set_view(&mut self, v: ViewPreset) {
        let c = &mut self.twin.cam;
        (c.yaw, c.pitch) = match v {
            ViewPreset::Iso => (-0.6, 0.55),
            ViewPreset::Top => (0.0, 1.5607),
            ViewPreset::Front => (0.0, 0.18),
            ViewPreset::Side => (-std::f64::consts::FRAC_PI_2, 0.2),
        };
        self.twin.view = v;
        self.twin.follow = false;
        // How far back to stand depends on the window: done when it is next drawn.
        self.twin.fit = true;
    }

    /// Stand back just far enough for the whole table to fit in `rect`.
    fn twin_fit(&mut self, rect: Rect) {
        let m = self.machine();
        let mut pts = table_model::outline(&m);
        if table_model::fits(&m).is_none() {
            let dims = (self.doc.sheet.w, self.doc.sheet.h, 1.0);
            pts.extend(self.twin_scene(&m, dims).0.faces.iter().flat_map(|f| &f.pts));
            pts.extend(moving_scene(&m, v3(m.bed_w * 0.5, m.bed_h * 0.5, 20.0), false).faces.iter().flat_map(|f| &f.pts));
        }
        let (mut lo, mut hi) = (v3(0.0, 0.0, 0.0), v3(m.bed_w, m.bed_h, 0.0));
        for p in &pts {
            lo = v3(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = v3(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
        self.twin.cam.target = mul(add(lo, hi), 0.5);
        self.twin.cam.stand_back(&pts, rect);
    }

    /// When the twin should show cut `k` (0-based): the start of the travel move to its pierce.
    fn twin_approach(tr: &Track, k: usize) -> Option<f64> {
        let t = *tr.cut_starts.get(k)?;
        Some(tr.steps.iter().rev().find(|s| s.t0 < t && s.kind == StepKind::Rapid && s.a.xy().dist(s.b.xy()) > 0.1).map(|s| s.t0).unwrap_or(t))
    }

    /// Jump to the next (dir = 1) or previous (dir = −1) cut from where the twin is now.
    pub fn twin_step_cut(&mut self, dir: i32) {
        let Some(tr) = &self.twin.track else { return };
        let now = self.twin.t;
        let times: Vec<f64> = (0..tr.cut_starts.len()).filter_map(|k| Self::twin_approach(tr, k)).collect();
        let target = if dir > 0 { times.iter().copied().find(|a| *a > now + 1e-3) } else { times.iter().copied().rev().find(|a| *a < now - 1e-3) };
        if let Some(t) = target {
            self.twin.t = t;
            self.twin.playing = false;
            self.twin.scroll_to_line = true;
        }
    }

    /// Ribbon buttons for the Simulate tab.
    pub fn twin_ribbon(&mut self, ui: &mut egui::Ui) {
        use crate::icons::{self, Icon};
        let playing = self.twin.playing;
        if icons::big_button(ui, if playing { Icon::Pause } else { Icon::Play }, if playing { "Pause" } else { "Play" }, playing, "Play / pause (Space)").clicked() {
            self.twin_toggle_play();
        }
        if icons::big_button(ui, Icon::Rotate, "Restart", false, "Back to the start (Home)").clicked() {
            self.twin.t = 0.0;
            self.twin.scroll_to_line = true;
        }
        // Watched it run and it looks right: save from here.
        if icons::primary_button(ui, Icon::Save, &self.save_label(), "Check the job and write the G-code file for your table").clicked() {
            self.save_gcode_dialog();
        }
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                if ui.button("⏮ Prev cut").clicked() {
                    self.twin_step_cut(-1);
                }
                if ui.button("Next cut ⏭").clicked() {
                    self.twin_step_cut(1);
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Speed").small().color(theme::TEXT_DIM));
                egui::ComboBox::from_id_salt("twinspeed").width(60.0).selected_text(format!("{}×", self.twin.speed)).show_ui(ui, |ui| {
                    for s in [0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 25.0, 100.0] {
                        ui.selectable_value(&mut self.twin.speed, s, format!("{s}×"));
                    }
                });
            });
        });
        ui.add_space(4.0);
        ui.separator();
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                for (v, n) in [(ViewPreset::Iso, "Iso"), (ViewPreset::Top, "Top"), (ViewPreset::Front, "Front"), (ViewPreset::Side, "Side")] {
                    if ui.selectable_label(self.twin.view == v && !self.twin.follow, n).clicked() {
                        self.twin_set_view(v);
                    }
                }
                if ui.selectable_label(self.twin.follow, "Follow torch").on_hover_text("Keep the torch in the middle of the view").clicked() {
                    self.twin.follow = !self.twin.follow;
                    if self.twin.follow {
                        self.twin.cam.dist = self.twin.cam.dist.min(900.0);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.twin.show_machine, "Machine");
                ui.checkbox(&mut self.twin.show_planned, "Planned cuts");
                ui.checkbox(&mut self.twin.show_rapids, "Rapids");
                ui.checkbox(&mut self.twin.show_sparks, "Sparks");
            });
        });
        ui.add_space(4.0);
        ui.separator();
        self.twin_table_options(ui);
        if self.doc.sheet_count > 1 {
            ui.vertical(|ui| {
                ui.label(RichText::new("Program").small().color(theme::TEXT_DIM));
                let n = self.doc.sheet_count;
                egui::ComboBox::from_id_salt("twinsheet").width(90.0).selected_text(format!("Sheet {}", self.twin.sheet_index + 1)).show_ui(ui, |ui| {
                    for k in 0..n {
                        if ui.selectable_value(&mut self.twin.sheet_index, k, format!("Sheet {}", k + 1)).clicked() {
                            self.twin.t = 0.0;
                        }
                    }
                });
            });
        }
        if icons::big_button(ui, Icon::Gear, "Twin setup", self.dialogs.machine_open, "Machine ▸ Digital twin: frame, torch holder and torch").clicked() {
            self.dialogs.machine_open = true;
        }
    }

    /// What is on the table: the options the detailed model has.
    fn twin_table_options(&mut self, ui: &mut egui::Ui) {
        let now = self.machine();
        let Some(which) = table_model::fits(&now) else { return };
        let Some(m) = self.lib.machines.iter_mut().find(|m| m.name == now.name) else { return };
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Torch").small().color(theme::TEXT_DIM));
                torch_menu(ui, "twintorch", 150.0, &mut m.twin);
            });
            ui.horizontal(|ui| {
                table_extras(ui, which, &mut m.twin);
            });
        });
        ui.add_space(4.0);
        ui.separator();
    }

    pub fn twin_toggle_play(&mut self) {
        let total = self.twin.track.as_ref().map(|t| t.total).unwrap_or(0.0);
        if !self.twin.playing && self.twin.t >= total - 1e-6 {
            self.twin.t = 0.0;
        }
        self.twin.playing = !self.twin.playing;
        self.twin.last_frame = None;
    }

    /// Timeline under the 3D view.
    pub fn twin_timeline(&mut self, ui: &mut egui::Ui) {
        let Some(tr) = &self.twin.track else {
            ui.label(RichText::new(self.twin.error.clone().unwrap_or_else(|| "Nothing to simulate".into())).color(theme::WARN));
            return;
        };
        let total = tr.total.max(1e-6);
        let pose = tr.pose(self.twin.t);
        let cuts = tr.cuts;
        let starts = tr.cut_starts.clone();
        ui.horizontal(|ui| {
            if ui.button(if self.twin.playing { "⏸" } else { "▶" }).clicked() {
                self.twin_toggle_play();
            }
            ui.label(format!("{} / {}", sheetforge_core::util::fmt_duration(self.twin.t), sheetforge_core::util::fmt_duration(total)));
            let w = (ui.available_width() - 170.0).max(120.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), egui::Sense::click_and_drag());
            let p = ui.painter();
            p.rect_filled(rect.shrink2(vec2(0.0, 7.0)), 4.0, theme::PANEL_LO);
            // Torch firings as ticks.
            for s in &starts {
                let x = rect.left() + (s / total) as f32 * rect.width();
                p.line_segment([pos2(x, rect.top() + 4.0), pos2(x, rect.bottom() - 4.0)], Stroke::new(1.0, theme::ORANGE.gamma_multiply(0.6)));
            }
            let x = rect.left() + (self.twin.t / total) as f32 * rect.width();
            p.rect_filled(Rect::from_min_max(rect.left_top() + vec2(0.0, 7.0), pos2(x, rect.bottom() - 7.0)), 4.0, theme::ACCENT.gamma_multiply(0.7));
            p.circle_filled(pos2(x, rect.center().y), 7.0, theme::ACCENT);
            if (resp.dragged() || resp.clicked())
                && let Some(h) = resp.interact_pointer_pos()
            {
                self.twin.t = (((h.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64) * total;
                self.twin.playing = false;
                self.twin.scroll_to_line = true;
            }
            ui.label(format!("cut {} / {}", pose.cut, cuts));
        });
    }

    /// Readouts and the program with the running line highlighted.
    pub fn twin_side_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Simulation");
        let m = self.machine();
        ui.label(RichText::new(format!("{} · {}", m.name, m.twin.torch.label())).small().color(theme::TEXT_DIM));
        let Some(tr) = &self.twin.track else {
            ui.add_space(8.0);
            ui.label(self.twin.error.clone().unwrap_or_else(|| "Add shapes and an operation to simulate the cut.".into()));
            return;
        };
        let pose = tr.pose(self.twin.t);
        let u = self.doc.units;
        let th = self.doc.sheet.thickness;
        let what = match (pose.kind, pose.torch) {
            (None, _) => "Done",
            (Some(StepKind::Probe), _) => "Probing (IHS)",
            (Some(StepKind::Dwell), true) => "Piercing",
            (Some(StepKind::Dwell), false) => "Pause",
            (Some(StepKind::Feed), true) => "Cutting",
            (Some(StepKind::Feed), false) => "Moving (torch off)",
            (Some(StepKind::Rapid), _) => "Rapid",
        };
        ui.add_space(6.0);
        egui::Grid::new("twinread").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
            ui.label("State");
            ui.label(RichText::new(what).strong().color(if pose.torch { theme::ORANGE } else { theme::TEXT }));
            ui.end_row();
            ui.label("X");
            ui.monospace(format!("{} {}", u.fmt(pose.pos.x), u.suffix()));
            ui.end_row();
            ui.label("Y");
            ui.monospace(format!("{} {}", u.fmt(pose.pos.y), u.suffix()));
            ui.end_row();
            ui.label("Torch height");
            ui.monospace(format!("{} {}", u.fmt((pose.pos.z - 0.0).max(0.0)), u.suffix())).on_hover_text(format!("Above the plate ({} thick)", u.fmt(th)));
            ui.end_row();
            ui.label("Feed");
            ui.monospace(if pose.feed > 0.0 { format!("{:.0} {}/min", u.from_mm(pose.feed), u.suffix()) } else { "rapid".into() });
            ui.end_row();
            ui.label("Torch");
            ui.label(RichText::new(if pose.torch { "ON" } else { "off" }).strong().color(if pose.torch { theme::ORANGE } else { theme::TEXT_DIM }));
            ui.end_row();
            ui.label("THC");
            let own = self.post().is_some_and(|p| p.controller_z);
            ui.label(RichText::new(if own { "by the controller" } else if pose.thc { "ON (H1)" } else { "off (H0)" }).color(if pose.thc { theme::OK } else { theme::TEXT_DIM }));
            ui.end_row();
        });
        for w in &tr.warnings {
            ui.label(RichText::new(format!("⚠ {w}")).color(theme::WARN).small());
        }
        ui.add_space(8.0);
        ui.label(RichText::new("PROGRAM").small().strong().color(theme::TEXT_DIM));
        let line = pose.line;
        let n = tr.lines.len();
        let row_h = 16.0;
        let mut jump: Option<usize> = None;
        let scroll_to = self.twin.playing || self.twin.scroll_to_line;
        // show_rows only builds the visible rows, so follow the running line by setting the
        // scroll position ourselves (row pitch = row height + item spacing).
        let pitch = row_h + ui.spacing().item_spacing.y;
        let view_h = ui.available_height();
        let mut area = egui::ScrollArea::vertical().id_salt("twinprog").auto_shrink([false, false]);
        if scroll_to {
            area = area.vertical_scroll_offset((line as f32 * pitch - view_h * 0.4).max(0.0));
        }
        area.show_rows(ui, row_h, n, |ui, range| {
            for i in range {
                let txt = format!("{:>5}  {}", i + 1, tr.lines[i]);
                let cur = i == line;
                let r = ui.add(
                    egui::Label::new(RichText::new(txt).monospace().size(11.5).color(if cur { theme::TEXT } else { theme::TEXT_DIM }).background_color(if cur { theme::ACCENT.gamma_multiply(0.35) } else { Color32::TRANSPARENT }))
                        .truncate()
                        .sense(egui::Sense::click()),
                );
                if r.clicked() {
                    jump = Some(i);
                }
            }
        });
        self.twin.scroll_to_line = false;
        if let Some(i) = jump
            && let Some(t) = self.twin.track.as_ref().and_then(|tr| tr.time_of_line(i))
        {
            self.twin.t = t;
            self.twin.playing = false;
        }
    }

    /// The simple shapes, for the table that never moves: rebuilt only when it changes.
    fn twin_scene(&mut self, m: &Machine, dims: (f64, f64, f64)) -> std::rc::Rc<(Mesh, Mesh, Mesh)> {
        if self.twin.scene.as_ref().is_none_or(|(sm, sd, _)| sm != m || *sd != dims) {
            self.twin.scene = Some((m.clone(), dims, std::rc::Rc::new(static_scene(m, dims, true))));
        }
        self.twin.scene.as_ref().map(|s| s.2.clone()).unwrap()
    }

    /// Everything in the 3D view, for the graphics card.
    fn twin_frame(&mut self, rect: Rect, m: &Machine, tip: V3, th: f64, pose: &Pose, now: f64) -> Frame {
        let cam = self.twin.cam;
        let dims = (self.doc.sheet.w, self.doc.sheet.h, th);
        let (mut solid, mut water, mut lines) = (Solid::default(), Solid::default(), Lines::default());
        let show = self.twin.show_machine;
        let placed = table_model::place(m, tip, show);
        let floor = if let Some(p) = &placed {
            if m.twin.water_tray {
                let [a, b] = p.water;
                let z = a.z as f32;
                water.face(&[[a.x as f32, a.y as f32, z], [b.x as f32, a.y as f32, z], [b.x as f32, b.y as f32, z], [a.x as f32, b.y as f32, z]], [0.0, 0.0, 1.0], [46, 92, 120], 60, false);
            }
            let mut s = Mesh::new();
            s.cuboid(v3(0.0, 0.0, 0.0), v3(dims.0, dims.1, th), SHEET);
            s.send(&mut solid, 150);
            // Another make of torch, in the model's clamps.
            if show && p.table.torch == machine_model::OTHER_TORCH {
                let mut s = Mesh::new();
                plain_torch(&mut s, &m.twin, tip, 32);
                s.send(&mut solid, 40);
            }
            p.floor
        } else {
            let scene = self.twin_scene(m, dims);
            scene.0.send(&mut solid, 60);
            scene.1.send(&mut solid, 120);
            scene.2.send(&mut solid, 150);
            if show {
                moving_scene(m, tip, pose.torch).send(&mut solid, 90);
            }
            scene.0.faces.iter().flat_map(|f| &f.pts).map(|p| p.z).fold(0.0, f64::min)
        };
        // The shop floor: a faint one-foot grid that fades out, so the legs stand on something.
        let mid = v3(m.bed_w * 0.5, m.bed_h * 0.5, floor);
        const N: i32 = 12;
        for k in -N..=N {
            for q in -N..N {
                let (u, v0, v1) = (k as f64 * 304.8, q as f64 * 304.8, (q + 1) as f64 * 304.8);
                let far = (u * u + (v0 + 152.4).powi(2)).sqrt() / (N as f64 * 304.8);
                let c = (34.0 * (1.0 - far).max(0.0)) as u8;
                if c > 0 {
                    for (a, b) in [((u, v0), (u, v1)), ((v0, u), (v1, u))] {
                        lines.add(f3(v3(mid.x + a.0, mid.y + a.1, floor)), f3(v3(mid.x + b.0, mid.y + b.1, floor)), [c, c, c, 0], Width { px: 1.0, mm: 0.0 }, false);
                    }
                }
            }
        }
        // Paths on the sheet surface.
        let zs = th + 0.3;
        let col = |c: Color32| c.to_array();
        let mut path = |pts: &[sheetforge_core::V2], c: Color32, w: Width| {
            for q in pts.windows(2) {
                lines.add(f3(v3(q[0].x, q[0].y, zs)), f3(v3(q[1].x, q[1].y, zs)), col(c), w, false);
            }
        };
        if let Some(tr) = &self.twin.track {
            if self.twin.show_planned {
                self.twin.planned.iter().for_each(|p| path(p, theme::ACCENT.gamma_multiply(0.6), Width { px: 1.2, mm: 0.0 }));
            }
            if self.twin.show_rapids {
                for (a, b) in &self.twin.rapids {
                    // Dashes about 5 points long at this distance.
                    let dash = (self.twin.cam.dist * 0.007).max(2.0);
                    let n = ((a.dist(*b) / dash / 2.0).ceil() as usize).clamp(1, 400);
                    for k in 0..n {
                        let at = |t: f64| *a + (*b - *a) * (t / n as f64);
                        path(&[at(k as f64), at(k as f64 + 0.5)], theme::TEXT_DIM.gamma_multiply(0.55), Width { px: 1.0, mm: 0.0 });
                    }
                }
            }
            // Burnt so far: a dark kerf, at its real width when close enough to see it, with a hot
            // orange tail near the torch.
            for p in tr.burnt(self.twin.t) {
                path(&p, Color32::from_rgb(14, 14, 16), Width { px: 1.4, mm: 1.5 });
            }
            path(&self.twin_tail(tr, pose), Color32::from_rgb(255, 140, 40), Width { px: 2.6, mm: 1.6 });
        }
        // Arc and sparks.
        let mut arc = [0.0; 4];
        if pose.torch && pose.pos.z < 15.0 {
            let flick = (now * 37.0).sin() * 0.15 + 1.0;
            let c = v3(tip.x, tip.y, zs + 0.5);
            arc = [c.x as f32, c.y as f32, (c.z + 8.0) as f32, flick as f32];
            for (w, k) in [(80.0, [96, 46, 14, 40]), (30.0, [220, 165, 105, 90]), (11.0, [255, 255, 255, 255])] {
                lines.add(f3(c), f3(c), k, Width { px: w as f32 * 0.35, mm: (w * flick) as f32 }, true);
            }
            lines.add(f3(tip), f3(c), [200, 230, 255, 0], Width { px: 2.5, mm: 2.0 }, false);
            if self.twin.show_sparks && pose.kind == Some(StepKind::Feed) {
                // Most sparks blow out of the bottom of the cut into the water; some skip along
                // the top of the plate.
                let seed = (now * 60.0).floor();
                for k in 0..40 {
                    let h = hash(seed + k as f64 * 13.37);
                    let h2 = hash(seed * 1.7 + k as f64 * 7.1);
                    let (s, co) = (h * std::f64::consts::TAU).sin_cos();
                    let reach = 30.0 + h2 * 140.0;
                    let c = if h2 > 0.5 { [255, 196, 84, 255] } else { [250, 122, 34, 255] };
                    let (a, b) = if k < 22 {
                        (v3(tip.x, tip.y, -2.0), v3(tip.x + co * reach * 0.6, tip.y + s * reach * 0.6, -30.0 - h2 * 120.0))
                    } else {
                        let from = 8.0 + h2 * 50.0;
                        (v3(tip.x + co * from, tip.y + s * from, th + 3.0 + h * 9.0), v3(tip.x + co * (from + reach * 0.35), tip.y + s * (from + reach * 0.35), th + 2.0))
                    };
                    lines.add(f3(a), f3(b), c, Width { px: 1.3, mm: 0.7 }, false);
                }
            }
        }
        Frame {
            view_proj: cam.matrix(rect.width() as f64 / rect.height().max(1.0) as f64),
            eye: f3(cam.eye()),
            focal: (0.5 / (cam.fov * 0.5).tan()) as f32,
            arc,
            sheet: [dims.0 as f32, dims.1 as f32],
            table: placed.map(|p| p.table),
            solid,
            water,
            lines,
        }
    }

    /// The last inch cut, while the arc is moving: still glowing.
    fn twin_tail(&self, tr: &Track, pose: &Pose) -> Vec<sheetforge_core::V2> {
        if !pose.torch || pose.kind != Some(StepKind::Feed) {
            return vec![];
        }
        let k = pose.step;
        tr.steps[k.saturating_sub(6)..=k]
            .iter()
            .filter(|s| s.torch && s.kind == StepKind::Feed)
            .flat_map(|s| {
                let f_end = if s.t0 + s.dur <= self.twin.t { 1.0 } else { ((self.twin.t - s.t0) / s.dur.max(1e-9)).clamp(0.0, 1.0) };
                (0..=8).map(move |q| s.at(f_end * q as f64 / 8.0).xy())
            })
            .filter(|q| q.dist(pose.pos.xy()) < 25.0)
            .collect()
    }

    /// The 3D view without a graphics card: simple shapes, drawn far to near.
    fn twin_simple(&mut self, p: &egui::Painter, rect: Rect, m: &Machine, tip: V3, th: f64, pose: &Pose, now: f64) {
        let pr = Proj::new(&self.twin.cam, rect);
        // 1. The table and the sheet.
        let scene = self.twin_scene(m, (self.doc.sheet.w, self.doc.sheet.h, th));
        let (frame, slats, sheet) = &*scene;
        // Bottom-up layers: everything in a higher layer sits on top of the one below.
        draw_meshes(p, &pr, &[frame]);
        draw_meshes(p, &pr, &[slats]);
        draw_meshes(p, &pr, &[sheet]);
        // 2. Paths on the sheet surface.
        let zs = th + 0.3;
        let line3 = |pts: &[sheetforge_core::V2]| -> Vec<Pos2> { pts.iter().filter_map(|q| pr.p(v3(q.x, q.y, zs)).map(|x| x.0)).collect() };
        if let Some(tr) = &self.twin.track {
            if self.twin.show_planned {
                // Everything the torch will cut, faint (cached when the program was built).
                for path in &self.twin.planned {
                    p.add(Shape::line(line3(path), Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.45))));
                }
            }
            if self.twin.show_rapids {
                for (a, b) in &self.twin.rapids {
                    if let (Some(a), Some(b)) = (pr.p(v3(a.x, a.y, zs)), pr.p(v3(b.x, b.y, zs))) {
                        p.add(Shape::dashed_line(&[a.0, b.0], Stroke::new(0.8, theme::TEXT_DIM.gamma_multiply(0.5)), 5.0, 5.0));
                    }
                }
            }
            // Burnt so far: a dark kerf with a hot orange tail near the torch.
            for path in tr.burnt(self.twin.t) {
                let pts = line3(&path);
                p.add(Shape::line(pts, Stroke::new(2.2, Color32::from_rgb(18, 18, 20))));
            }
            let tail = line3(&self.twin_tail(tr, pose));
            if tail.len() > 1 {
                p.add(Shape::line(tail, Stroke::new(2.6, Color32::from_rgb(255, 140, 40))));
            }
        }
        // 3. The machine.
        if self.twin.show_machine {
            let moving = moving_scene(m, tip, pose.torch);
            draw_meshes(p, &pr, &[&moving]);
        }
        // 4. Arc and sparks.
        if pose.torch && pose.pos.z < 15.0 {
            if let Some((c, _)) = pr.p(v3(tip.x, tip.y, th)) {
                let flick = (now * 37.0).sin() as f32 * 0.15 + 1.0;
                p.circle_filled(c, 16.0 * flick, Color32::from_rgba_unmultiplied(255, 150, 60, 50));
                p.circle_filled(c, 8.0 * flick, Color32::from_rgba_unmultiplied(255, 220, 160, 140));
                p.circle_filled(c, 3.5, Color32::WHITE);
                // The arc itself.
                if let Some((a, _)) = pr.p(tip) {
                    p.line_segment([a, c], Stroke::new(2.5, Color32::from_rgb(200, 230, 255)));
                }
            }
            if self.twin.show_sparks && pose.kind == Some(StepKind::Feed) {
                // Sparks blow out of the bottom of the cut, under the sheet.
                let seed = (now * 60.0).floor();
                for k in 0..26 {
                    let h = hash(seed + k as f64 * 13.37);
                    let h2 = hash(seed * 1.7 + k as f64 * 7.1);
                    let ang = h * std::f64::consts::TAU;
                    let reach = 30.0 + h2 * 140.0;
                    let a = v3(tip.x, tip.y, -2.0);
                    let b = v3(tip.x + ang.cos() * reach * 0.6, tip.y + ang.sin() * reach * 0.6, -30.0 - h2 * 120.0);
                    if let (Some(pa), Some(pb)) = (pr.p(a), pr.p(b)) {
                        let col = if h2 > 0.5 { Color32::from_rgb(255, 200, 90) } else { Color32::from_rgb(255, 130, 40) };
                        p.line_segment([pa.0, pb.0], Stroke::new(1.3, col));
                    }
                }
            }
        }
    }

    /// The 3D view.
    pub fn twin_view(&mut self, ui: &mut egui::Ui) {
        self.twin_refresh();
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let p = ui.painter_at(rect);
        if std::mem::take(&mut self.twin.fit) {
            self.twin_fit(rect);
        }
        p.rect_filled(rect, 0.0, theme::hex(0x1b1f26));
        // Camera input. Touch: one finger orbits, two fingers pinch to zoom and slide to pan.
        let multi = ui.input(|i| i.multi_touch()).filter(|m| rect.contains(m.center_pos));
        if let Some(mt) = multi {
            let d = mt.translation_delta;
            let (_, r, u, _) = self.twin.cam.basis();
            let k = self.twin.cam.dist * 0.0012;
            self.twin.cam.target = add(self.twin.cam.target, add(mul(r, -d.x as f64 * k), mul(u, d.y as f64 * k)));
            self.twin.cam.dist = (self.twin.cam.dist / mt.zoom_delta.max(0.01) as f64).clamp(80.0, 60000.0);
            self.twin.follow = false;
        }
        if multi.is_none() && resp.dragged_by(egui::PointerButton::Primary) && !ui.input(|i| i.modifiers.shift) {
            let d = resp.drag_delta();
            self.twin.cam.yaw -= d.x as f64 * 0.008;
            self.twin.cam.pitch = (self.twin.cam.pitch + d.y as f64 * 0.006).clamp(0.05, std::f64::consts::FRAC_PI_2 - 1e-4);
            self.twin.view = ViewPreset::Iso;
        }
        if resp.dragged_by(egui::PointerButton::Secondary) || resp.dragged_by(egui::PointerButton::Middle) || (resp.dragged_by(egui::PointerButton::Primary) && ui.input(|i| i.modifiers.shift)) {
            let d = resp.drag_delta();
            let (_, r, u, _) = self.twin.cam.basis();
            let k = self.twin.cam.dist * 0.0012;
            let mv = add(mul(r, -d.x as f64 * k), mul(u, d.y as f64 * k));
            self.twin.cam.target = add(self.twin.cam.target, mv);
            self.twin.follow = false;
        }
        if resp.hovered() && multi.is_none() {
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let f = (-(scroll as f64) * 0.0015).exp() / zoom as f64;
            self.twin.cam.dist = (self.twin.cam.dist * f).clamp(80.0, 60000.0);
        }
        let typing = ui.ctx().egui_wants_keyboard_input();
        if !typing && resp.hovered() && ui.input(|i| i.key_pressed(egui::Key::Space)) {
            self.twin_toggle_play();
        }
        if !typing && ui.input(|i| i.key_pressed(egui::Key::Home)) {
            self.twin.t = 0.0;
        }
        // Clock.
        let now = ui.input(|i| i.time);
        if self.twin.playing {
            if let Some(last) = self.twin.last_frame {
                self.twin.t += (now - last) * self.twin.speed;
            }
            self.twin.last_frame = Some(now);
            let total = self.twin.track.as_ref().map(|t| t.total).unwrap_or(0.0);
            if self.twin.t >= total {
                self.twin.t = total;
                self.twin.playing = false;
            }
            // 30 frames a second is smooth for a moving torch and half the work of 60.
            ui.ctx().request_repaint_after(crate::app::ANIM_FRAME);
        } else {
            self.twin.last_frame = None;
        }
        let m = self.machine();
        let th = self.doc.sheet.thickness.max(0.5);
        let pose: Pose = self.twin.track.as_ref().map(|t| t.pose(self.twin.t)).unwrap_or_default();
        let tip = v3(pose.pos.x, pose.pos.y, th + pose.pos.z);
        if self.twin.follow {
            self.twin.cam.target = v3(tip.x, tip.y, th);
        }
        // SHEETFORGE_SIMPLE_3D=1 draws without the graphics card, to look into driver trouble.
        if self.twin.render.lock().is_ok_and(|r| r.failed.is_none()) && std::env::var_os("SHEETFORGE_SIMPLE_3D").is_none() {
            let frame = self.twin_frame(rect, &m, tip, th, &pose, now);
            let render = self.twin.render.clone();
            let ctx = ui.ctx().clone();
            p.add(egui::PaintCallback {
                rect,
                callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                    if let Ok(mut r) = render.lock() {
                        r.paint(&info, painter, &frame, table_model::model(frame.table.as_ref().map_or(0, |t| t.model)));
                        if r.failed.is_some() {
                            ctx.request_repaint();
                        }
                    }
                })),
            });
        } else {
            self.twin_simple(&p, rect, &m, tip, th, &pose, now);
        }
        // Overlay: state badge and hint, on a dark patch so they read over a bright sheet too.
        let label = |at: Pos2, align: egui::Align2, text: &str, size: f32, col: Color32| {
            let g = p.layout_no_wrap(text.to_owned(), egui::FontId::proportional(size), col);
            let r = align.anchor_size(at, g.size());
            p.rect_filled(r.expand2(vec2(6.0, 3.0)), 5.0, Color32::from_black_alpha(110));
            p.galley(r.min, g, col);
        };
        let badge = match (pose.kind, pose.torch) {
            (None, _) => "DONE",
            (Some(StepKind::Probe), _) => "IHS PROBE",
            (Some(StepKind::Dwell), true) => "PIERCE",
            (Some(StepKind::Feed), true) => "CUTTING",
            (Some(StepKind::Rapid), _) => "RAPID",
            _ => "",
        };
        if !badge.is_empty() {
            let pos = rect.left_top() + vec2(14.0, 12.0);
            label(pos, egui::Align2::LEFT_TOP, badge, 15.0, if pose.torch { theme::ORANGE } else { theme::TEXT });
        }
        let touch = self.ix.touch || ui.input(|i| i.has_touch_screen());
        let hint = if touch { "Drag: orbit · two fingers: pan · pinch: zoom" } else { "Drag: orbit · Shift/right-drag: pan · Scroll: zoom · Space: play/pause" };
        label(rect.left_bottom() + vec2(14.0, -12.0), egui::Align2::LEFT_BOTTOM, hint, 11.0, theme::TEXT_DIM);
    }
}

/// Tick boxes for what else is on a detailed table.
pub fn table_extras(ui: &mut egui::Ui, which: TableModel, t: &mut TwinConfig) {
    if which == TableModel::CrossFireXr {
        ui.checkbox(&mut t.torch_guard, "Torch guard").on_hover_text("The cover around the torch. Untick it to watch the torch and the Z axis");
        ui.checkbox(&mut t.touchscreen, "Touchscreen");
    } else if which.is_torchmate() {
        ui.checkbox(&mut t.touchscreen, "Touchscreen");
        ui.checkbox(&mut t.plasma_cutter, "Plasma cutter").on_hover_text("Lincoln's FlexCut 80 under the table, and its leads");
    } else {
        ui.checkbox(&mut t.cable_tube, "Cable tube");
    }
    if which == TableModel::CrossFirePro {
        ui.checkbox(&mut t.laptop_stand, "Laptop stand");
    }
}

fn hash(x: f64) -> f64 {
    let s = (x * 12.9898).sin() * 43758.5453;
    s - s.floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The simple tables come out at Langmuir's published footprints (inches, within an inch).
    #[test]
    fn simple_tables_have_the_published_footprints() {
        for (name, w, d) in [("PRO 4x3", 69.5, 54.2), ("PRO MAX", 69.0, 69.5), ("XR", 62.4, 108.0), ("CrossFire (no Z)", 44.2, 42.5), ("XL", 44.2, 52.5)] {
            let mut m = sheetforge_core::library::builtin_machines().into_iter().find(|m| m.name.contains(name)).unwrap();
            m.twin.detailed = false;
            let s = static_scene(&m, (100.0, 100.0, 1.0), true);
            let mv = moving_scene(&m, v3(m.bed_w * 0.5, m.bed_h * 0.5, 20.0), false);
            let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
            for p in s.0.faces.iter().chain(&mv.faces).flat_map(|f| &f.pts) {
                for (k, v) in [p.x, p.y].into_iter().enumerate() {
                    (lo[k], hi[k]) = (lo[k].min(v), hi[k].max(v));
                }
            }
            let (gw, gd) = ((hi[0] - lo[0]) / IN, (hi[1] - lo[1]) / IN);
            assert!((gw - w).abs() < 0.8 && (gd - d).abs() < 0.8, "{name}: {gw:.1} × {gd:.1}, published {w} × {d}");
        }
    }

    /// Every table is in the picture from every side, in the middle, and not tiny.
    #[test]
    fn every_table_fits_the_view() {
        for m in sheetforge_core::library::builtin_machines().iter().filter(|m| table_model::fits(m).is_some()) {
            let pts = table_model::outline(m);
            for (w, h) in [(1180.0, 720.0), (400.0, 600.0), (700.0, 260.0)] {
                let rect = Rect::from_min_size(pos2(10.0, 90.0), vec2(w, h));
                for (yaw, pitch) in [(-0.6, 0.55), (0.0, 1.5607), (0.0, 0.18), (-std::f64::consts::FRAC_PI_2, 0.2)] {
                    let mut c = Cam3 { yaw, pitch, dist: 1.0, target: v3(m.bed_w * 0.5, m.bed_h * 0.5, 0.0), fov: 0.75 };
                    c.stand_back(&pts, rect);
                    let pr = Proj::new(&c, rect);
                    let b = Rect::from_points(&pts.iter().map(|p| pr.p(*p).unwrap().0).collect::<Vec<_>>());
                    let what = format!("{} in {w} × {h} from {yaw:.1}, {pitch:.1}: {b:?}", m.name);
                    assert!(rect.contains_rect(b), "{what}");
                    assert!((b.center() - rect.center()).length() < 0.03 * h.min(w), "{what}");
                    assert!(b.width() > 0.8 * w || b.height() > 0.8 * h, "{what}");
                }
            }
        }
    }

    /// The matrix the graphics card gets puts points where the simple renderer (and the clicks
    /// and labels drawn over the picture) put them.
    #[test]
    fn both_cameras_agree() {
        let rect = Rect::from_min_size(pos2(40.0, 100.0), vec2(900.0, 640.0));
        for (yaw, pitch, dist) in [(-0.6, 0.55, 2560.0), (0.0, 1.5607, 4000.0), (2.2, 0.06, 500.0)] {
            let cam = Cam3 { yaw, pitch, dist, target: v3(600.0, 380.0, -200.0), fov: 0.75 };
            let (m, pr) = (cam.matrix(rect.aspect_ratio() as f64), Proj::new(&cam, rect));
            let mut last = None;
            for p in [v3(600.0, 380.0, -200.0), v3(650.0, 300.0, -150.0), v3(560.0, 420.0, -260.0)] {
                let (s, z) = pr.p(p).unwrap();
                let c: Vec<f64> = (0..4).map(|r| m[r] as f64 * p.x + m[4 + r] as f64 * p.y + m[8 + r] as f64 * p.z + m[12 + r] as f64).collect();
                assert!((c[3] - z).abs() < 0.01 * z);
                let x = rect.center().x as f64 + c[0] / c[3] * rect.width() as f64 * 0.5;
                let y = rect.center().y as f64 - c[1] / c[3] * rect.height() as f64 * 0.5;
                assert!((x - s.x as f64).abs() < 0.1 && (y - s.y as f64).abs() < 0.1, "{x} {y} vs {s:?}");
                // Inside the visible depth, and farther points are deeper.
                let d = c[2] / c[3];
                assert!(d.abs() < 1.0);
                if let Some((lz, ld)) = last {
                    assert_eq!(z > lz, d > ld);
                }
                last = Some((z, d));
            }
        }
    }
}
