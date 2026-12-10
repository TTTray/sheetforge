//! Text to cut paths using system fonts (fontdb + ttf-parser).

use crate::curves::{fit_arcs, flatten_cubic, flatten_quad};
use crate::geom::{Contour, V2, Xform, v2};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextSpec {
    pub text: String,
    pub family: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    /// Cap height in mm (height of capital letters, what people measure on a sign).
    pub size: f64,
    /// Baseline anchor point.
    pub pos: V2,
    pub rotation: f64,
    /// Extra letter spacing in mm.
    #[serde(default)]
    pub spacing: f64,
    #[serde(default = "one")]
    pub line_spacing: f64,
    #[serde(default)]
    pub align: Align,
    /// Bend the text around a circle of this radius (mm). Positive = text over the top reading
    /// clockwise, negative = under the bottom. 0 = straight. When bent, `pos` is the circle centre.
    #[serde(default)]
    pub arc_radius: f64,
}

fn one() -> f64 {
    1.0
}

impl Default for TextSpec {
    fn default() -> Self {
        TextSpec {
            text: "SheetForge".into(),
            family: "Sans".into(),
            bold: true,
            italic: false,
            size: 25.4,
            pos: V2::ZERO,
            rotation: 0.0,
            spacing: 0.0,
            line_spacing: 1.0,
            align: Align::Left,
            arc_radius: 0.0,
        }
    }
}

pub struct FontLib {
    db: fontdb::Database,
    families: Vec<String>,
}

impl Default for FontLib {
    fn default() -> Self {
        FontLib::load()
    }
}

struct Builder {
    tol: f64,
    scale: f64,
    cur: Vec<V2>,
    out: Vec<Vec<V2>>,
    last: V2,
}

impl Builder {
    fn p(&self, x: f32, y: f32) -> V2 {
        v2(x as f64 * self.scale, y as f64 * self.scale)
    }
    fn finish(&mut self) {
        if self.cur.len() > 2 {
            self.out.push(std::mem::take(&mut self.cur));
        } else {
            self.cur.clear();
        }
    }
}

impl ttf_parser::OutlineBuilder for Builder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.finish();
        let p = self.p(x, y);
        self.cur.push(p);
        self.last = p;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.cur.push(p);
        self.last = p;
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (c, p) = (self.p(x1, y1), self.p(x, y));
        flatten_quad(self.last, c, p, self.tol, &mut self.cur);
        self.last = p;
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (c1, c2, p) = (self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        flatten_cubic(self.last, c1, c2, p, self.tol, &mut self.cur);
        self.last = p;
    }
    fn close(&mut self) {
        self.finish();
    }
}

impl FontLib {
    pub fn load() -> FontLib {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let mut families: Vec<String> = db.faces().flat_map(|f| f.families.iter().map(|(n, _)| n.clone())).collect();
        families.sort();
        families.dedup();
        FontLib { db, families }
    }
    pub fn families(&self) -> &[String] {
        &self.families
    }
    pub fn fontdb(&self) -> &fontdb::Database {
        &self.db
    }
    pub fn into_shared_db(self) -> Arc<fontdb::Database> {
        Arc::new(self.db)
    }

    fn query(&self, spec: &TextSpec) -> Option<fontdb::ID> {
        let fam = match spec.family.as_str() {
            "Sans" | "" => fontdb::Family::SansSerif,
            "Serif" => fontdb::Family::Serif,
            "Mono" | "Monospace" => fontdb::Family::Monospace,
            other => fontdb::Family::Name(other),
        };
        let q = fontdb::Query {
            families: &[fam, fontdb::Family::SansSerif],
            weight: if spec.bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL },
            style: if spec.italic { fontdb::Style::Italic } else { fontdb::Style::Normal },
            stretch: fontdb::Stretch::Normal,
        };
        self.db.query(&q).or_else(|| self.db.faces().next().map(|f| f.id))
    }

    /// Lay out text into closed contours (mm, world coordinates).
    pub fn layout(&self, spec: &TextSpec) -> Vec<Contour> {
        let Some(id) = self.query(spec) else { return vec![] };
        let mut result: Vec<Contour> = vec![];
        self.db.with_face_data(id, |data, index| {
            let Ok(face) = ttf_parser::Face::parse(data, index) else { return };
            let cap = face.capital_height().filter(|c| *c > 0).unwrap_or((face.units_per_em() as f32 * 0.7) as i16) as f64;
            let scale = spec.size / cap;
            let line_h = (face.height() as f64 + face.line_gap() as f64) * scale * spec.line_spacing;
            let tol = (spec.size * 0.002).max(0.005);
            let mut lines: Vec<(Vec<Vec<V2>>, f64)> = vec![];
            for line in spec.text.split('\n') {
                let mut x = 0.0;
                let mut glyphs: Vec<Vec<V2>> = vec![];
                let mut prev: Option<ttf_parser::GlyphId> = None;
                for ch in line.chars() {
                    let Some(gid) = face.glyph_index(ch) else {
                        x += spec.size * 0.5;
                        continue;
                    };
                    if let (Some(p), Some(kern)) = (prev, face.tables().kern) {
                        for st in kern.subtables {
                            if st.horizontal
                                && let Some(k) = st.glyphs_kerning(p, gid)
                            {
                                x += k as f64 * scale;
                                break;
                            }
                        }
                    }
                    let mut b = Builder { tol: tol / scale * scale, scale, cur: vec![], out: vec![], last: V2::ZERO };
                    face.outline_glyph(gid, &mut b);
                    b.finish();
                    for mut poly in b.out {
                        for p in &mut poly {
                            p.x += x;
                        }
                        glyphs.push(poly);
                    }
                    x += face.glyph_hor_advance(gid).unwrap_or(0) as f64 * scale + spec.spacing;
                    prev = Some(gid);
                }
                lines.push((glyphs, x - spec.spacing));
            }
            let rot = Xform::rotate(spec.rotation);
            for (li, (glyphs, width)) in lines.into_iter().enumerate() {
                let dx = match spec.align {
                    Align::Left => 0.0,
                    Align::Center => -width / 2.0,
                    Align::Right => -width,
                };
                let dy = -(li as f64) * line_h;
                let r = spec.arc_radius;
                // Densify so bent straight edges become smooth curves.
                let bend = |poly: Vec<V2>| -> Vec<V2> {
                    if r.abs() < 1e-9 {
                        return poly;
                    }
                    let step = (r.abs() * 0.02).max(tol * 4.0);
                    let mut out = Vec::with_capacity(poly.len() * 2);
                    for i in 0..poly.len() {
                        let a = poly[i];
                        let b = poly[(i + 1) % poly.len()];
                        let n = ((a.dist(b) / step).ceil() as usize).clamp(1, 64);
                        for k in 0..n {
                            out.push(a.lerp(b, k as f64 / n as f64));
                        }
                    }
                    out
                };
                for poly in glyphs {
                    let pts: Vec<V2> = bend(poly)
                        .into_iter()
                        .map(|p| {
                            let (x, y) = (p.x + dx, p.y + dy);
                            if r.abs() < 1e-9 {
                                return spec.pos + rot.apply_vec(v2(x, y));
                            }
                            let (theta, rho) = if r > 0.0 {
                                (std::f64::consts::FRAC_PI_2 - x / r, r + y)
                            } else {
                                (-std::f64::consts::FRAC_PI_2 + x / r.abs(), r.abs() + spec.size - y)
                            };
                            spec.pos + rot.apply_vec(V2::from_angle(theta) * rho)
                        })
                        .collect();
                    let c = fit_arcs(&pts, true, tol);
                    if c.verts.len() >= 2 {
                        result.push(c);
                    }
                }
            }
        });
        result
    }
}
