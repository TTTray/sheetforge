//! Simulate workspace: a 3D digital twin of the table running the real G-code.
//! A tiny software 3D renderer (flat-shaded convex faces, painter's sort) draws a parametric
//! table from the machine profile (frame, slats, tray, gantry, carriage, Z axis, torch holder,
//! torch), the sheet, the planned and burnt paths, the arc and sparks.

use crate::app::App;
use crate::theme;
use egui::{Color32, Pos2, Rect, RichText, Shape, Stroke, pos2, vec2};
use sheetforge_core::library::{FrameStyle, Machine, TorchHolder, TwinConfig};
use sheetforge_core::sim::{self, Pose, StepKind, Track, TwinParams, V3, v3};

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
}

struct Mesh {
    faces: Vec<Face>,
}

impl Mesh {
    fn new() -> Mesh {
        Mesh { faces: vec![] }
    }
    fn quad(&mut self, a: V3, b: V3, c: V3, d: V3, col: Color32) {
        self.faces.push(Face { pts: vec![a, b, c, d], col });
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
            self.quad(lo[k], lo[k2], hi[k2], hi[k], col);
        }
        self.faces.push(Face { pts: hi.clone(), col });
        self.faces.push(Face { pts: lo.into_iter().rev().collect(), col });
    }
    /// Round tube between two points (any direction).
    fn tube(&mut self, a: V3, b: V3, r: f64, n: usize, col: Color32) {
        let ax = norm(sub(b, a));
        let helper = if ax.z.abs() < 0.9 { v3(0.0, 0.0, 1.0) } else { v3(1.0, 0.0, 0.0) };
        let u = norm(cross(ax, helper));
        let w = cross(ax, u);
        let ring = |c: V3| -> Vec<V3> { (0..n).map(|k| {
            let t = k as f64 / n as f64 * std::f64::consts::TAU;
            add(c, add(mul(u, r * t.cos()), mul(w, r * t.sin())))
        }).collect() };
        let (lo, hi) = (ring(a), ring(b));
        for k in 0..n {
            let k2 = (k + 1) % n;
            self.quad(lo[k], lo[k2], hi[k2], hi[k], col);
        }
        self.faces.push(Face { pts: hi, col });
        self.faces.push(Face { pts: lo.into_iter().rev().collect(), col });
    }
}

const IN: f64 = 25.4;

/// CrossFire PRO-style open frame, to the published size: 69.5″ × 54.2″ overall, 30.4″ to the
/// top of the gantry rails, 2″ square legs 62.5″ × 29″ outside to outside (for a 48″ × 30″ bed;
/// other bed sizes stretch it). Returns (frame, slats, sheet) layers.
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
    // Leg spacing grows with the bed: 62.5″ for 48″ wide, 29″ for 30″ deep.
    let lx = bw * 0.5 + 7.25 * IN; // outer half-width
    let ly = bh * 0.5 - 0.5 * IN; // outer half-depth
    let rail_top = 0.6 * IN; // top of the linear rails (slat tops are z = 0)
    let floor = rail_top - 30.4 * IN;
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let x = cx + sx * (lx - 1.0 * IN);
        let y = cy + sy * (ly - 1.0 * IN);
        // 2″ square leg on a levelling foot.
        s.cuboid(v3(x - 1.0 * IN, y - 1.0 * IN, floor + 1.4 * IN), v3(x + 1.0 * IN, y + 1.0 * IN, -4.0 * IN), frame);
        s.frustum(x, y, floor + 0.9 * IN, floor + 1.4 * IN, 0.35 * IN, 0.35 * IN, 10, alu);
        s.frustum(x, y, floor, floor + 0.9 * IN, 1.3 * IN, 0.9 * IN, 16, dark);
        // Corner gussets under the long rails.
        s.cuboid(v3(x - 0.15 * IN, y - 1.0 * IN, -9.0 * IN), v3(x + 0.15 * IN, y + 1.0 * IN, -4.0 * IN), frame);
    }
    // Long rails (front / back) on top of the legs.
    for sy in [-1.0, 1.0] {
        let y = cy + sy * (ly - 1.0 * IN);
        s.cuboid(v3(cx - lx - 1.5 * IN, y - 1.0 * IN, -7.0 * IN), v3(cx + lx + 1.5 * IN, y + 1.0 * IN, -4.0 * IN), frame);
    }
    // End beams the gantry rides on, longer than the legs are apart (they overhang).
    let ey = bh * 0.5 + 8.0 * IN; // half-length of the end beams
    for sx in [-1.0, 1.0] {
        let x = cx + sx * (lx + 0.5 * IN);
        s.cuboid(v3(x - 1.0 * IN, cy - ey, -3.0 * IN), v3(x + 1.0 * IN, cy + ey, 0.0), frame);
        // End caps.
        s.cuboid(v3(x - 1.1 * IN, cy - ey - 0.3 * IN, -3.1 * IN), v3(x + 1.1 * IN, cy - ey, 0.1 * IN), dark);
        s.cuboid(v3(x - 1.1 * IN, cy + ey, -3.1 * IN), v3(x + 1.1 * IN, cy + ey + 0.3 * IN, 0.1 * IN), dark);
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
        s.quad(v3(px0 + 8.0, py0 + 8.0, -1.0 * IN), v3(px1 - 8.0, py0 + 8.0, -1.0 * IN), v3(px1 - 8.0, py1 - 8.0, -1.0 * IN), v3(px0 + 8.0, py1 - 8.0, -1.0 * IN), Color32::from_rgb(38, 70, 92));
    }
    // Electronics box on the front-left leg.
    let (bx, by) = (cx - lx + 1.0 * IN, cy - ly);
    s.cuboid(v3(bx - 5.0 * IN, by - 4.6 * IN, -19.0 * IN), v3(bx + 4.0 * IN, by - 0.4 * IN, -5.5 * IN), Color32::from_rgb(58, 60, 66));
    for k in 0..4 {
        let z = -9.0 * IN - k as f64 * 2.4 * IN;
        s.cuboid(v3(bx + 2.2 * IN, by - 4.75 * IN, z), v3(bx + 3.6 * IN, by - 4.6 * IN, z + 1.4 * IN), dark);
    }
    s.cuboid(v3(bx - 4.0 * IN, by - 4.7 * IN, -8.6 * IN), v3(bx - 1.5 * IN, by - 4.6 * IN, -6.5 * IN), Color32::from_rgb(200, 204, 210));
    // Torch cable support arm at the back-left corner.
    let base = v3(cx - lx - 0.5 * IN, cy + ey - 2.0 * IN, 0.0);
    let bend = v3(base.x, base.y, 7.0 * IN);
    let tip = v3(cx - 8.0 * IN, cy + ey - 4.0 * IN, 27.0 * IN);
    s.tube(base, bend, 0.55 * IN, 10, alu);
    s.tube(bend, tip, 0.55 * IN, 10, alu);
    // Slats: thin plates running front to back, a centre support and slat holders.
    if t.slat_pitch > 1.0 {
        let n = (bw / t.slat_pitch).floor() as usize;
        let slat = Color32::from_rgb(104, 108, 114);
        for k in 0..=n {
            let x = k as f64 * t.slat_pitch + (bw - n as f64 * t.slat_pitch) * 0.5;
            sl.cuboid(v3(x - 0.06 * IN, -0.6 * IN, -1.25 * IN), v3(x + 0.06 * IN, bh + 0.6 * IN, 0.0), slat);
        }
        for y in [-0.9 * IN, bh + 0.4 * IN] {
            s.cuboid(v3(cx - lx + 2.0 * IN, y, -1.4 * IN), v3(cx + lx - 2.0 * IN, y + 0.5 * IN, -0.3 * IN), alu);
        }
        s.cuboid(v3(cx - 0.5 * IN, -1.0 * IN, -1.8 * IN), v3(cx + 0.5 * IN, bh + 1.0 * IN, -1.25 * IN), frame);
    }
    let (sw, shh, th) = sheet;
    sh.cuboid(v3(0.0, 0.0, 0.0), v3(sw, shh, th.max(0.5)), Color32::from_rgb(150, 158, 168));
    (s, sl, sh)
}

/// PRO-style gantry: end plates with motors on the linear rails, a box beam, the carriage and
/// Z column on its front face with the motor on top, the torch slide and clamp.
fn pro_moving(m: &Machine, tip: V3, torch_on: bool) -> (Mesh, V3) {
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
        // Bearing block on the rail.
        s.cuboid(v3(x - 0.8 * IN, yb - 2.0 * IN, 0.6 * IN), v3(x + 0.8 * IN, yb + 2.0 * IN, 1.4 * IN), alu);
        // NEMA 23 motor sticking out, with its silver end cap.
        let m0 = xo + sx * 0.5 * IN;
        let m1 = m0 + sx * 3.0 * IN;
        s.cuboid(v3(m0.min(m1), yb - 1.15 * IN, 2.0 * IN), v3(m0.max(m1), yb + 1.15 * IN, 4.3 * IN), motor);
        let m2 = m1 + sx * 0.4 * IN;
        s.cuboid(v3(m1.min(m2), yb - 1.15 * IN, 2.0 * IN), v3(m1.max(m2), yb + 1.15 * IN, 4.3 * IN), alu);
    }
    // Beam.
    s.cuboid(v3(cx - lx - 1.5 * IN, beam_front, bz0), v3(cx + lx + 1.5 * IN, beam_back, bz1), gantry);
    // Carriage plate.
    s.cuboid(v3(tip.x - 2.6 * IN, col_back, bz0 - 1.0 * IN), v3(tip.x + 2.6 * IN, beam_front, bz1 + 1.2 * IN), alu);
    // Z column with its motor on top.
    let (cz0, cz1) = (bz0 - 2.0 * IN, bz1 + 9.0 * IN);
    s.cuboid(v3(tip.x - 1.3 * IN, col_front + 0.4 * IN, cz0), v3(tip.x + 1.3 * IN, col_back, cz1), alu);
    s.cuboid(v3(tip.x - 1.15 * IN, col_front + 0.4 * IN, cz1), v3(tip.x + 1.15 * IN, col_back - 0.05 * IN, cz1 + 2.6 * IN), motor);
    s.frustum(tip.x, (col_front + col_back) * 0.5 + 0.2 * IN, cz1 + 2.6 * IN, cz1 + 3.0 * IN, 0.9 * IN, 0.9 * IN, 14, alu);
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
        // Clamp knob.
        s.tube(v3(tip.x + r + 0.25 * IN, tip.y, zc + 0.5 * IN), v3(tip.x + r + 1.2 * IN, tip.y, zc + 0.5 * IN), 0.22 * IN, 8, motor);
        s.frustum(tip.x + r + 1.45 * IN, tip.y, zc + 0.1 * IN, zc + 0.9 * IN, 0.45 * IN, 0.45 * IN, 10, motor);
    }
    if t.holder == TorchHolder::FloatingHead {
        // Float switch housing.
        s.cuboid(v3(tip.x - 0.6 * IN, col_front - 0.05 * IN, hz + 6.0 * IN), v3(tip.x + 0.6 * IN, col_front + 0.35 * IN, hz + 7.0 * IN), Color32::from_rgb(210, 160, 40));
    }
    // Torch body and consumables.
    s.frustum(tip.x, tip.y, body_bot, body_top, r, r, 18, Color32::from_rgb(30, 30, 32));
    s.frustum(tip.x, tip.y, tip.z, body_bot, r * 0.32, r * 0.8, 18, if torch_on { Color32::from_rgb(230, 170, 90) } else { Color32::from_rgb(196, 138, 72) });
    (s, v3(tip.x, tip.y, body_top))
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
    list.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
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
    let (margin, leg, leg_h, tray_d, rail) = match t.frame {
        FrameStyle::OpenFrame => (110.0, 50.0, 760.0, 150.0, 50.0),
        FrameStyle::Benchtop => (90.0, 40.0, 110.0, 90.0, 40.0),
        FrameStyle::FullTable => (160.0, 90.0, 820.0, 220.0, 80.0),
        FrameStyle::Diy => (100.0, 40.0, 700.0, 120.0, 40.0),
    };
    let (x0, y0, x1, y1) = (-margin, -margin, bw + margin, bh + margin);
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
        let tray = Color32::from_rgb(44, 52, 60);
        s.cuboid(v3(x0 + 10.0, y0 + 10.0, -60.0 - tray_d), v3(x1 - 10.0, y1 - 10.0, -60.0), tray);
        // Water surface just under the slats.
        s.quad(v3(x0 + 14.0, y0 + 14.0, -64.0), v3(x1 - 14.0, y0 + 14.0, -64.0), v3(x1 - 14.0, y1 - 14.0, -64.0), v3(x0 + 14.0, y1 - 14.0, -64.0), Color32::from_rgb(40, 78, 104));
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
        return pro_moving(m, tip, torch_on).0;
    }
    let t = &m.twin;
    let mut s = Mesh::new();
    let gantry = c3(t.gantry_color);
    let dark = Color32::from_rgb(34, 36, 40);
    let alu = Color32::from_rgb(170, 176, 184);
    let margin = match t.frame {
        FrameStyle::FullTable => 160.0,
        FrameStyle::Benchtop => 90.0,
        FrameStyle::OpenFrame => 110.0,
        FrameStyle::Diy => 100.0,
    };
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
}

impl Default for TwinState {
    fn default() -> Self {
        TwinState {
            cam: Cam3 { yaw: -0.6, pitch: 0.55, dist: 2600.0, target: v3(600.0, 380.0, 0.0), fov: 0.75 },
            view: ViewPreset::Iso,
            follow: false,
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
        }
    }
}

impl App {
    /// Post the program (the selected sheet) and run it through the twin when it changed.
    pub fn twin_refresh(&mut self) {
        let progs = match self.post_sheets() {
            Ok(p) => p,
            Err(e) => {
                self.twin.track = None;
                self.twin.source.clear();
                self.twin.error = Some(e);
                return;
            }
        };
        self.twin.error = None;
        let k = self.twin.sheet_index.min(progs.len().saturating_sub(1));
        let Some((_, g)) = progs.get(k) else { return };
        if *g == self.twin.source && self.twin.track.is_some() {
            return;
        }
        let m = self.machine();
        let p = TwinParams { rapid_xy: m.rapid.max(100.0), rapid_z: (m.rapid * 0.25).max(600.0), float_travel: m.switch_offset.max(0.0), start_height: if m.has_z { m.safe_z.max(25.4) } else { 1.5 } };
        // (No powered Z: the torch is set by hand at cutting height, ~1.5 mm.)
        self.twin.track = Some(sim::simulate(g, &p));
        self.twin.source = g.clone();
        let total = self.twin.track.as_ref().map(|t| t.total).unwrap_or(0.0);
        self.twin.t = self.twin.t.min(total);
    }

    pub fn twin_set_view(&mut self, v: ViewPreset) {
        let m = self.machine();
        let (bw, bh) = (m.bed_w, m.bed_h);
        let size = bw.max(bh);
        let c = &mut self.twin.cam;
        c.target = v3(bw * 0.5, bh * 0.5, 0.0);
        let (yaw, pitch, d) = match v {
            ViewPreset::Iso => (-0.6, 0.55, size * 2.1),
            ViewPreset::Top => (0.0, 1.5607, size * 1.75),
            ViewPreset::Front => (0.0, 0.18, size * 2.0),
            ViewPreset::Side => (-std::f64::consts::FRAC_PI_2, 0.2, size * 2.0),
        };
        c.yaw = yaw;
        c.pitch = pitch;
        c.dist = d;
        self.twin.view = v;
        self.twin.follow = false;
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
        if icons::big_button(ui, Icon::Undo, "Restart", false, "Back to the start (Home)").clicked() {
            self.twin.t = 0.0;
            self.twin.scroll_to_line = true;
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
            ui.label(RichText::new(if pose.thc { "ON (H1)" } else { "off (H0)" }).color(if pose.thc { theme::OK } else { theme::TEXT_DIM }));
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

    /// The 3D view.
    pub fn twin_view(&mut self, ui: &mut egui::Ui) {
        self.twin_refresh();
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let p = ui.painter_at(rect);
        // Background gradient-free: two flat bands (floor / wall feel).
        p.rect_filled(rect, 0.0, theme::hex(0x1b1f26));
        // Camera input.
        if resp.dragged_by(egui::PointerButton::Primary) && !ui.input(|i| i.modifiers.shift) {
            let d = resp.drag_delta();
            self.twin.cam.yaw -= d.x as f64 * 0.008;
            self.twin.cam.pitch = (self.twin.cam.pitch + d.y as f64 * 0.006).clamp(0.05, 1.5707);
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
        if resp.hovered() {
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let f = (-(scroll as f64) * 0.0015).exp() / zoom as f64;
            self.twin.cam.dist = (self.twin.cam.dist * f).clamp(80.0, 60000.0);
        }
        if resp.hovered() && ui.input(|i| i.key_pressed(egui::Key::Space)) {
            self.twin_toggle_play();
        }
        if ui.input(|i| i.key_pressed(egui::Key::Home)) {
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
            ui.ctx().request_repaint();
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
        let pr = Proj::new(&self.twin.cam, rect);
        // 1. The table and the sheet.
        let (frame, slats, sheet) = static_scene(&m, (self.doc.sheet.w, self.doc.sheet.h, th), true);
        // Bottom-up layers: everything in a higher layer sits on top of the one below.
        draw_meshes(&p, &pr, &[&frame]);
        draw_meshes(&p, &pr, &[&slats]);
        draw_meshes(&p, &pr, &[&sheet]);
        // 2. Paths on the sheet surface.
        let zs = th + 0.3;
        let line3 = |pts: &[sheetforge_core::V2]| -> Vec<Pos2> { pts.iter().filter_map(|q| pr.p(v3(q.x, q.y, zs)).map(|x| x.0)).collect() };
        if let Some(tr) = &self.twin.track {
            if self.twin.show_planned {
                // Everything the torch will cut, faint.
                for path in tr.burnt(tr.total) {
                    p.add(Shape::line(line3(&path), Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.45))));
                }
            }
            if self.twin.show_rapids {
                for s in tr.steps.iter().filter(|s| s.kind == StepKind::Rapid && s.a.xy().dist(s.b.xy()) > 1.0) {
                    if let (Some(a), Some(b)) = (pr.p(v3(s.a.x, s.a.y, zs)), pr.p(v3(s.b.x, s.b.y, zs))) {
                        p.add(Shape::dashed_line(&[a.0, b.0], Stroke::new(0.8, theme::TEXT_DIM.gamma_multiply(0.5)), 5.0, 5.0));
                    }
                }
            }
            // Burnt so far: a dark kerf with a hot orange tail near the torch.
            for path in tr.burnt(self.twin.t) {
                let pts = line3(&path);
                p.add(Shape::line(pts, Stroke::new(2.2, Color32::from_rgb(18, 18, 20))));
            }
            if pose.torch && pose.kind == Some(StepKind::Feed) {
                let k = pose.step;
                let tail: Vec<Pos2> = tr.steps[k.saturating_sub(6)..=k]
                    .iter()
                    .filter(|s| s.torch && s.kind == StepKind::Feed)
                    .flat_map(|s| {
                        let f_end = if s.t0 + s.dur <= self.twin.t { 1.0 } else { ((self.twin.t - s.t0) / s.dur.max(1e-9)).clamp(0.0, 1.0) };
                        (0..=8).map(move |q| s.at(f_end * q as f64 / 8.0))
                    })
                    .filter(|q| q.xy().dist(pose.pos.xy()) < 25.0)
                    .filter_map(|q| pr.p(v3(q.x, q.y, zs)).map(|x| x.0))
                    .collect();
                if tail.len() > 1 {
                    p.add(Shape::line(tail, Stroke::new(2.6, Color32::from_rgb(255, 140, 40))));
                }
            }
        }
        // 3. The machine.
        if self.twin.show_machine {
            let moving = moving_scene(&m, tip, pose.torch);
            draw_meshes(&p, &pr, &[&moving]);
            if m.twin.frame == FrameStyle::OpenFrame {
                // Torch lead hanging from the support arm to the top of the torch.
                let (_, top) = pro_moving(&m, tip, false);
                let arm = v3(m.bed_w * 0.5 - 8.0 * IN, m.bed_h * 0.5 + m.bed_h * 0.5 + 8.0 * IN - 4.0 * IN, 27.0 * IN);
                let pts: Vec<Pos2> = (0..=16)
                    .filter_map(|k| {
                        let f = k as f64 / 16.0;
                        let mut q = arm.lerp(top, f);
                        q.z -= (f * (1.0 - f)) * 4.0 * 6.0 * IN; // sag
                        pr.p(q).map(|x| x.0)
                    })
                    .collect();
                p.add(Shape::line(pts, Stroke::new(4.0, Color32::from_rgb(16, 16, 18))));
            }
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
        // Overlay: state badge.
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
            p.text(pos, egui::Align2::LEFT_TOP, badge, egui::FontId::proportional(15.0), if pose.torch { theme::ORANGE } else { theme::TEXT_DIM });
        }
        p.text(rect.left_bottom() + vec2(12.0, -10.0), egui::Align2::LEFT_BOTTOM, "Drag: orbit · Shift/right-drag: pan · Scroll: zoom · Space: play/pause", egui::FontId::proportional(11.0), theme::TEXT_DIM);
    }
}

fn hash(x: f64) -> f64 {
    let s = (x * 12.9898).sin() * 43758.5453;
    s - s.floor()
}
