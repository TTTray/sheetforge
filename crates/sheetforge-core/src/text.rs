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
    /// Follow this curve instead (mm, world coordinates). The baseline runs along it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Contour>,
    /// Distance from the curve to the baseline (mm): + = left of the curve's direction.
    #[serde(default)]
    pub path_offset: f64,
    /// Run the other way along the curve (puts the text on the other side, reading back).
    #[serde(default)]
    pub path_flip: bool,
    /// Extra distance along the curve before the text starts (mm), after alignment.
    #[serde(default)]
    pub path_start: f64,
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
            path: None,
            path_offset: 0.0,
            path_flip: false,
            path_start: 0.0,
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

/// Fonts built into the web build (DejaVu, free license: fonts/DejaVu-LICENSE.txt).
#[cfg(target_arch = "wasm32")]
pub const BUNDLED_FONTS: [&[u8]; 4] = [
    include_bytes!("../fonts/DejaVuSans.ttf"),
    include_bytes!("../fonts/DejaVuSans-Bold.ttf"),
    include_bytes!("../fonts/DejaVuSerif.ttf"),
    include_bytes!("../fonts/DejaVuSerif-Bold.ttf"),
];

impl FontLib {
    pub fn load() -> FontLib {
        let mut db = fontdb::Database::new();
        #[cfg(not(target_arch = "wasm32"))]
        db.load_system_fonts();
        // A browser can't read the device's fonts: the web build carries its own.
        #[cfg(target_arch = "wasm32")]
        {
            for bytes in BUNDLED_FONTS {
                db.load_font_data(bytes.to_vec());
            }
            db.set_sans_serif_family("DejaVu Sans");
            db.set_serif_family("DejaVu Serif");
            db.set_monospace_family("DejaVu Sans");
        }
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
        if let Some(path) = &spec.path {
            return self.layout_on_path(spec, path);
        }
        self.layout_flat(spec)
    }

    /// Text following any curve: each glyph point (x along, y up) is mapped to the point x along
    /// the curve, y out from it, so letters bend smoothly with the curve. Lines are joined.
    pub fn layout_on_path(&self, spec: &TextSpec, path: &Contour) -> Vec<Contour> {
        let mut flat = TextSpec { path: None, arc_radius: 0.0, rotation: 0.0, pos: V2::ZERO, align: Align::Left, ..spec.clone() };
        flat.text = spec.text.replace('\n', " ");
        let glyphs = self.layout_flat_raw(&flat);
        let mut pts = path.flatten((spec.size * 0.003).max(0.01));
        if path.closed && pts.len() > 2 && pts[0].dist(*pts.last().unwrap()) > 1e-9 {
            pts.push(pts[0]);
        }
        // Closed shapes read the friendly way: clockwise, so the text stands outside and upright
        // over the top; flipped, counter-clockwise inside, upright along the bottom.
        // Open paths read left to right whichever way they were drawn (an arc drawn right to
        // left would put the text upside down); flipped, they hang underneath.
        let backwards = pts.len() >= 2 && pts[pts.len() - 1].x < pts[0].x - 1e-6;
        let reverse = if path.closed { path.is_ccw() != spec.path_flip } else { backwards != spec.path_flip };
        if reverse {
            pts.reverse();
        }
        if pts.len() < 2 {
            return vec![];
        }
        let mut cum = vec![0.0];
        for w in pts.windows(2) {
            cum.push(cum.last().unwrap() + w[0].dist(w[1]));
        }
        let total = *cum.last().unwrap();
        if total < 1e-9 {
            return vec![];
        }
        let width = glyphs.iter().flat_map(|g| g.iter()).flat_map(|poly| poly.iter()).map(|p| p.x).fold(0.0, f64::max);
        let s0 = if path.closed {
            // Anchor at the top of the shape (bottom when flipped) and align around it.
            let k = (0..pts.len()).max_by(|&a, &b| {
                let (ya, yb) = if spec.path_flip { (-pts[a].y, -pts[b].y) } else { (pts[a].y, pts[b].y) };
                ya.partial_cmp(&yb).unwrap()
            }).unwrap_or(0);
            cum[k] + match spec.align {
                Align::Left => 0.0,
                Align::Center => -width * 0.5,
                Align::Right => -width,
            }
        } else {
            match spec.align {
                Align::Left => 0.0,
                Align::Center => (total - width) * 0.5,
                Align::Right => total - width,
            }
        } + spec.path_start;
        let closed = path.closed;
        // Smooth normals: each vertex gets the average of its two segments' normals, blended
        // along each segment. With one normal per segment, letters standing off the curve
        // would kink at every joint (a few degrees, times their height).
        let nseg = pts.len() - 1;
        let seg_n: Vec<V2> = pts.windows(2).map(|w| (w[1] - w[0]).norm().perp()).collect();
        let vert_n: Vec<V2> = (0..pts.len())
            .map(|i| {
                let prev = if i > 0 { Some(seg_n[i - 1]) } else if closed { Some(seg_n[nseg - 1]) } else { None };
                let next = if i < nseg { Some(seg_n[i]) } else if closed { Some(seg_n[0]) } else { None };
                match (prev, next) {
                    (Some(a), Some(b)) => {
                        let m = a + b;
                        // A hairpin turn: keep the incoming normal rather than a zero vector.
                        if m.len() < 1e-6 { a } else { m.norm() }
                    }
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => v2(0.0, 1.0),
                }
            })
            .collect();
        // Point and left normal at distance s along the curve (wraps on closed curves; runs on
        // straight past the ends of open ones).
        let at = |s: f64| -> (V2, V2) {
            let s = if closed { s.rem_euclid(total) } else { s };
            let k = cum.partition_point(|c| *c <= s).clamp(1, pts.len() - 1);
            let (a, b) = (pts[k - 1], pts[k]);
            let seg = (cum[k] - cum[k - 1]).max(1e-12);
            let t = (s - cum[k - 1]) / seg;
            // Past the ends of an open curve the line runs on straight.
            let n = if !(0.0..=1.0).contains(&t) { seg_n[k - 1] } else { vert_n[k - 1].lerp(vert_n[k], t).norm() };
            (a + (b - a) * t, n)
        };
        let tol = (spec.size * 0.002).max(0.005);
        let step = (spec.size * 0.04).max(tol * 4.0);
        let mut out = vec![];
        for poly in glyphs {
            for g in poly {
                // Densify so straight glyph edges follow the curve.
                let mut dense = Vec::with_capacity(g.len() * 2);
                for i in 0..g.len() {
                    let a = g[i];
                    let b = g[(i + 1) % g.len()];
                    let n = ((a.dist(b) / step).ceil() as usize).clamp(1, 64);
                    for k in 0..n {
                        dense.push(a.lerp(b, k as f64 / n as f64));
                    }
                }
                let mapped: Vec<V2> = dense
                    .into_iter()
                    .map(|p| {
                        let (q, n) = at(s0 + p.x);
                        q + n * (p.y + spec.path_offset)
                    })
                    .collect();
                let c = fit_arcs(&mapped, true, tol);
                if c.verts.len() >= 2 {
                    out.push(c);
                }
            }
        }
        out
    }

    /// Glyph outlines of one line, baseline at y = 0 starting at x = 0, grouped per glyph.
    fn layout_flat_raw(&self, spec: &TextSpec) -> Vec<Vec<Vec<V2>>> {
        let Some(id) = self.query(spec) else { return vec![] };
        let mut out: Vec<Vec<Vec<V2>>> = vec![];
        self.db.with_face_data(id, |data, index| {
            let Ok(face) = ttf_parser::Face::parse(data, index) else { return };
            let cap = face.capital_height().filter(|c| *c > 0).unwrap_or((face.units_per_em() as f32 * 0.7) as i16) as f64;
            let scale = spec.size / cap;
            let tol = (spec.size * 0.002).max(0.005);
            let mut x = 0.0;
            let mut prev: Option<ttf_parser::GlyphId> = None;
            for ch in spec.text.chars() {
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
                let mut b = Builder { tol, scale, cur: vec![], out: vec![], last: V2::ZERO };
                face.outline_glyph(gid, &mut b);
                b.finish();
                let glyph: Vec<Vec<V2>> = b.out.into_iter().map(|poly| poly.into_iter().map(|p| v2(p.x + x, p.y)).collect()).collect();
                if !glyph.is_empty() {
                    out.push(glyph);
                }
                x += face.glyph_hor_advance(gid).unwrap_or(0) as f64 * scale + spec.spacing;
                prev = Some(gid);
            }
        });
        out
    }

    fn layout_flat(&self, spec: &TextSpec) -> Vec<Contour> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_follows_a_curve() {
        let lib = FontLib::load();
        if lib.families().is_empty() {
            return; // no fonts on this machine
        }
        // Along a straight line it matches plain text.
        let line = Contour::polyline(&[v2(0.0, 0.0), v2(500.0, 0.0)], false);
        let spec = TextSpec { text: "HELLO".into(), size: 20.0, path: Some(line), ..Default::default() };
        let on = lib.layout(&spec);
        let flat = lib.layout(&TextSpec { path: None, ..spec.clone() });
        let bb = |cs: &[Contour]| cs.iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
        let (a, b) = (bb(&on), bb(&flat));
        assert!((a.w() - b.w()).abs() < 0.5 && (a.h() - b.h()).abs() < 0.5, "{a:?} vs {b:?}");
        // A line drawn right to left still reads left to right, standing on top of it.
        let back = Contour::polyline(&[v2(500.0, 0.0), v2(0.0, 0.0)], false);
        let c = bb(&lib.layout(&TextSpec { path: Some(back), ..spec.clone() }));
        assert!((c.min.x - a.min.x).abs() < 0.5 && (c.min.y - a.min.y).abs() < 0.5 && c.min.y > -1.0, "{c:?} vs {a:?}");
        // Around a circle the letters stand outside it (r … r + cap), centred on the top.
        let r = 100.0;
        let circle = Contour::circle(v2(0.0, 0.0), r);
        let spec = TextSpec { text: "AROUND".into(), size: 20.0, path: Some(circle), align: Align::Center, ..Default::default() };
        let cs = lib.layout(&spec);
        assert!(!cs.is_empty());
        let top = cs.iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
        assert!(top.center().x.abs() < 15.0 && top.min.y > 0.0, "centred over the top: {top:?}");
        for c in &cs {
            for p in c.flatten(0.5) {
                let d = p.len();
                assert!(d > r - 6.0 && d < r + 26.0, "point at radius {d}");
            }
        }
        // Flipped: inside the circle.
        let cs = lib.layout(&TextSpec { path_flip: true, ..spec.clone() });
        for c in &cs {
            for p in c.flatten(0.5) {
                assert!(p.len() < r + 6.0, "flipped text should sit inside: {}", p.len());
            }
        }
        // The curve moves with the text.
        let mut prim = crate::doc::Prim::Text(spec);
        assert!(prim.transform(&Xform::translate(v2(50.0, 0.0))));
        if let crate::doc::Prim::Text(t) = &prim {
            assert!(t.path.as_ref().unwrap().bbox().center().near(v2(50.0, 0.0), 1e-6));
        }
    }
}
