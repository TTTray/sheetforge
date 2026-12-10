//! Raster images to cut paths, beyond a quick trace:
//!
//! * **Quality** presets upscale and smooth the picture before tracing (slower, but curves come
//!   out clean instead of following the pixel staircase), then re-fit arcs at a chosen tolerance.
//! * **Outline**: filled shapes (what plasma cuts out), via vtracer.
//! * **Posterize**: several darkness levels, one layer each — for stacked multi-layer art.
//! * **Centerline**: single-line paths down the middle of strokes (Zhang–Suen thinning), for
//!   etching line art or cutting with a single kerf.
//! * **Edges**: Sobel edge detection then centerlines — line drawings from photos.

use crate::curves::{fit_arcs, simplify};
use crate::geom::{Contour, V2, Xform, v2};
use crate::import::{ImportOpts, Imported, import_svg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceMode {
    Outline,
    Posterize,
    Centerline,
    Edges,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceQuality {
    /// As is (quick look).
    Fast,
    /// 2× upscale + light smoothing.
    Fine,
    /// 3× upscale + smoothing + stronger curve fitting (slowest, smoothest).
    Max,
}

impl TraceQuality {
    fn scale(self) -> f64 {
        match self {
            TraceQuality::Fast => 1.0,
            TraceQuality::Fine => 2.0,
            TraceQuality::Max => 3.0,
        }
    }
    fn blur(self) -> f32 {
        match self {
            TraceQuality::Fast => 0.0,
            TraceQuality::Fine => 1.0,
            TraceQuality::Max => 1.6,
        }
    }
}

/// A grayscale working image: 0 = black … 255 = white, row-major, top row first.
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

/// Composite onto white, convert to gray, optionally invert, then upscale and blur per quality.
/// Upscaling is capped so the longest side stays under `max_side` pixels.
pub fn prepare(img: &image::RgbaImage, invert: bool, quality: TraceQuality, max_side: u32) -> Gray {
    let (w0, h0) = img.dimensions();
    let mut gray = image::GrayImage::new(w0, h0);
    for (x, y, p) in img.enumerate_pixels() {
        let [r, g, b, a] = p.0;
        let af = a as f32 / 255.0;
        let l = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
        let mut v = l * af + 255.0 * (1.0 - af);
        if invert {
            v = 255.0 - v;
        }
        gray.put_pixel(x, y, image::Luma([v.round().clamp(0.0, 255.0) as u8]));
    }
    let longest = w0.max(h0).max(1) as f64;
    let s = quality.scale().min(max_side as f64 / longest).max(0.1);
    let (w, h) = (((w0 as f64) * s).round().max(1.0) as u32, ((h0 as f64) * s).round().max(1.0) as u32);
    let mut work = if (s - 1.0).abs() > 1e-9 { image::imageops::resize(&gray, w, h, image::imageops::FilterType::CatmullRom) } else { gray };
    let sigma = quality.blur() * s.max(1.0) as f32 * 0.5;
    if sigma > 0.05 {
        work = image::imageops::blur(&work, sigma);
    }
    Gray { w: work.width() as usize, h: work.height() as usize, px: work.pixels().map(|p| p.0[0] as f32).collect() }
}

fn to_color(g: &Gray) -> vtracer::ColorImage {
    let mut pixels = Vec::with_capacity(g.w * g.h * 4);
    for &v in &g.px {
        let b = v.round().clamp(0.0, 255.0) as u8;
        pixels.extend_from_slice(&[b, b, b, 255]);
    }
    vtracer::ColorImage { pixels, width: g.w, height: g.h }
}

/// Filled outlines of everything darker than `threshold` (pixel units, y up, origin bottom-left).
pub fn outline_px(g: &Gray, threshold: u8, speckle: usize, corner: i32, adaptive: bool) -> Result<Vec<Contour>, String> {
    let mut cfg = vtracer::Config::from_preset(vtracer::Preset::Bw);
    cfg.binary_threshold = threshold;
    cfg.binary_adaptive = adaptive;
    cfg.filter_speckle = speckle.max(1);
    cfg.corner_threshold = corner;
    cfg.mode = vtracer::FitMode::Spline;
    let svg = cfg.build().map_err(|e| format!("trace: {e:?}"))?.to_svg(&to_color(g)).map_err(|e| format!("trace: {e:?}"))?;
    let imp = import_svg(svg.as_bytes(), None, &ImportOpts { tol: 0.005, ..Default::default() })?;
    // SVG import used 96 dpi (mm); turn back into pixels.
    let k = 96.0 / 25.4;
    let mut out = vec![];
    for (_, cs) in imp.layers {
        for c in cs {
            let c = c.transformed(&Xform::scale(k, k));
            let b = c.bbox();
            // Drop the background rectangle vtracer emits around the whole canvas.
            if b.w() > g.w as f64 * 0.995 && b.h() > g.h as f64 * 0.995 {
                continue;
            }
            out.push(c);
        }
    }
    Ok(out)
}

/// Binary mask: 1 where darker than threshold.
pub fn mask(g: &Gray, threshold: u8) -> Vec<u8> {
    g.px.iter().map(|&v| (v < threshold as f32) as u8).collect()
}

/// Sobel edge mask: 1 where the edge strength is above `sensitivity`-derived cutoff (0..100).
pub fn edge_mask(g: &Gray, sensitivity: u8) -> Vec<u8> {
    let (w, h) = (g.w, g.h);
    let at = |x: usize, y: usize| g.px[y * w + x];
    let mut mag = vec![0.0f32; w * h];
    let mut maxm = 1e-6f32;
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let gx = -at(x - 1, y - 1) - 2.0 * at(x - 1, y) - at(x - 1, y + 1) + at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1);
            let gy = -at(x - 1, y - 1) - 2.0 * at(x, y - 1) - at(x + 1, y - 1) + at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1);
            let m = (gx * gx + gy * gy).sqrt();
            mag[y * w + x] = m;
            maxm = maxm.max(m);
        }
    }
    let cut = maxm * (0.05 + 0.6 * (1.0 - sensitivity.min(100) as f32 / 100.0));
    mag.iter().map(|&m| (m > cut) as u8).collect()
}

/// Zhang–Suen thinning, in place. Border pixels are cleared first.
pub fn thin(b: &mut [u8], w: usize, h: usize) {
    if w < 3 || h < 3 {
        return;
    }
    for x in 0..w {
        b[x] = 0;
        b[(h - 1) * w + x] = 0;
    }
    for y in 0..h {
        b[y * w] = 0;
        b[y * w + w - 1] = 0;
    }
    let mut kill = vec![];
    loop {
        let mut changed = false;
        for pass in 0..2 {
            kill.clear();
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let i = y * w + x;
                    if b[i] == 0 {
                        continue;
                    }
                    let p = [b[i - w], b[i - w + 1], b[i + 1], b[i + w + 1], b[i + w], b[i + w - 1], b[i - 1], b[i - w - 1]];
                    let n: u8 = p.iter().sum();
                    if !(2..=6).contains(&n) {
                        continue;
                    }
                    let a = (0..8).filter(|&k| p[k] == 0 && p[(k + 1) % 8] == 1).count();
                    if a != 1 {
                        continue;
                    }
                    let (p2, p4, p6, p8) = (p[0], p[2], p[4], p[6]);
                    let ok = if pass == 0 { p2 * p4 * p6 == 0 && p4 * p6 * p8 == 0 } else { p2 * p4 * p8 == 0 && p2 * p6 * p8 == 0 };
                    if ok {
                        kill.push(i);
                    }
                }
            }
            if !kill.is_empty() {
                changed = true;
                for &i in &kill {
                    b[i] = 0;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Follow a one-pixel-wide skeleton into polylines (pixel centres, y up).
///
/// Pixels are classified by their crossing number (0→1 transitions around them), not by how
/// many neighbours they have: a thinned diagonal is a staircase whose pixels have three
/// neighbours but are still plain path pixels.
pub fn skeleton_paths(b: &[u8], w: usize, h: usize, min_len: usize) -> Vec<(Vec<V2>, bool)> {
    let on = |x: isize, y: isize| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && b[y as usize * w + x as usize] != 0;
    // Clockwise ring starting north.
    const RING: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    let cn = |i: usize| -> u8 {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        let r: Vec<bool> = RING.iter().map(|(dx, dy)| on(x + dx, y + dy)).collect();
        (0..8).filter(|&k| !r[k] && r[(k + 1) % 8]).count() as u8
    };
    let nbrs = |i: usize| -> Vec<usize> {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        // Orthogonal neighbours first: walking prefers them, so staircases aren't skipped.
        [(1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)]
            .iter()
            .filter(|(dx, dy)| on(x + dx, y + dy))
            .map(|(dx, dy)| (y + dy) as usize * w + (x + dx) as usize)
            .collect()
    };
    let adjacent = |a: usize, c: usize| {
        let (ax, ay, cx, cy) = ((a % w) as isize, (a / w) as isize, (c % w) as isize, (c / w) as isize);
        (ax - cx).abs() <= 1 && (ay - cy).abs() <= 1
    };
    let node: Vec<bool> = (0..w * h).map(|i| b[i] != 0 && cn(i) != 2).collect();
    let mut used = vec![false; w * h];
    let to_pt = |i: usize| v2((i % w) as f64 + 0.5, (h - 1 - i / w) as f64 + 0.5);
    let mut out: Vec<(Vec<usize>, bool)> = vec![];
    // One walk: from `start` into `first`, along path pixels until a node or a dead end.
    let walk = |start: usize, first: usize, used: &mut Vec<bool>| -> Vec<usize> {
        let mut path = vec![start, first];
        let (mut prev, mut cur) = (start, first);
        loop {
            if node[cur] || used[cur] {
                break;
            }
            used[cur] = true;
            let cands: Vec<usize> = nbrs(cur).into_iter().filter(|&n| n != prev && n != start || (n == start && path.len() > 3)).collect();
            // Skip pixels that also touch where we came from (the staircase corner), unless
            // that's all there is.
            let next = cands
                .iter()
                .copied()
                .find(|&n| !used[n] && !adjacent(n, prev))
                .or_else(|| cands.iter().copied().find(|&n| node[n] && n != prev))
                .or_else(|| cands.iter().copied().find(|&n| !used[n]));
            match next {
                Some(n) => {
                    path.push(n);
                    prev = cur;
                    cur = n;
                }
                None => break,
            }
        }
        path
    };
    for i in 0..w * h {
        if !node[i] {
            continue;
        }
        for n in nbrs(i) {
            if !node[n] && used[n] {
                continue;
            }
            if node[n] && n < i {
                continue; // node–node link: once
            }
            let p = walk(i, n, &mut used);
            if p.len() >= min_len.max(2) {
                out.push((p, false));
            }
        }
    }
    // Remaining pure loops (no end points or junctions).
    for i in 0..w * h {
        if b[i] == 0 || node[i] || used[i] {
            continue;
        }
        let Some(n) = nbrs(i).into_iter().next() else { continue };
        let mut p = walk(i, n, &mut used);
        used[i] = true;
        if p.last() == Some(&i) {
            p.pop();
        }
        if p.len() >= min_len.max(3) {
            out.push((p, true));
        }
    }
    out.into_iter().map(|(p, c)| (p.into_iter().map(to_pt).collect(), c)).collect()
}

fn path_len(p: &[V2]) -> f64 {
    p.windows(2).map(|w| w[0].dist(w[1])).sum()
}

/// Clean up a raw skeleton: drop short spurs that stick out of junctions (thinning noise) and
/// tiny isolated bits, then chain pieces that meet end to end into long paths (fewer pierces).
fn prune_and_join(paths: Vec<(Vec<V2>, bool)>, min_len: f64, tol: f64) -> Vec<(Vec<V2>, bool)> {
    let (closed, mut open): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.1);
    for _ in 0..2 {
        let ends: Vec<V2> = open.iter().flat_map(|(p, _)| [p[0], *p.last().unwrap()]).collect();
        let touches = |q: V2| ends.iter().filter(|e| e.near(q, tol)).count();
        open.retain(|(p, _)| {
            let l = path_len(p);
            let (a, b) = (touches(p[0]), touches(*p.last().unwrap()));
            let free_a = a <= 1;
            let free_b = b <= 1;
            if free_a && free_b {
                return l >= min_len; // isolated: keep unless it's a speck
            }
            // A spur: one free end, one end at a junction, and short.
            !((free_a || free_b) && l < min_len * 2.5)
        });
    }
    // Chain open pieces into longer paths.
    let pieces: Vec<Contour> = open.into_iter().map(|(p, _)| Contour::polyline(&p, false)).collect();
    let mut out: Vec<(Vec<V2>, bool)> = crate::import::chain(pieces, tol)
        .into_iter()
        .map(|c| {
            let mut pts: Vec<V2> = c.verts.iter().map(|v| v.p).collect();
            if c.closed {
                pts.dedup_by(|a, b| a.near(*b, 1e-9));
            }
            (pts, c.closed)
        })
        .filter(|(p, _)| p.len() >= 2)
        .collect();
    out.extend(closed.into_iter().filter(|(p, _)| path_len(p) >= min_len));
    out
}

/// Light moving-average smoothing that keeps the end points.
fn smooth_pts(pts: &[V2], closed: bool, passes: usize) -> Vec<V2> {
    let mut p = pts.to_vec();
    let n = p.len();
    if n < 3 {
        return p;
    }
    for _ in 0..passes {
        let q = p.clone();
        for i in 0..n {
            if !closed && (i == 0 || i == n - 1) {
                continue;
            }
            let a = q[(i + n - 1) % n];
            let c = q[(i + 1) % n];
            p[i] = (a + q[i] * 2.0 + c) * 0.25;
        }
    }
    p
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterOpts {
    pub mode: TraceMode,
    pub quality: TraceQuality,
    pub threshold: u8,
    pub invert: bool,
    pub adaptive: bool,
    pub speckle: usize,
    pub corner: i32,
    /// Output width, mm.
    pub width_mm: f64,
    /// Re-fit tolerance, mm (0 = none). Bigger = smoother, fewer moves.
    pub smooth: f64,
    /// Posterize levels (2..6).
    pub levels: usize,
    /// Edge sensitivity 0..100.
    pub edge: u8,
}

impl Default for RasterOpts {
    fn default() -> Self {
        RasterOpts {
            mode: TraceMode::Outline,
            quality: TraceQuality::Fine,
            threshold: 128,
            invert: false,
            adaptive: false,
            speckle: 8,
            corner: 60,
            width_mm: 12.0 * 25.4,
            smooth: 0.1,
            levels: 3,
            edge: 50,
        }
    }
}

/// Trace an image per `o`. Output in mm, bottom-left at the origin, one layer per tone/mode.
pub fn trace(img: &image::RgbaImage, o: &RasterOpts) -> Result<Imported, String> {
    let g = prepare(img, o.invert, o.quality, 4000);
    let mm_per_px = o.width_mm / g.w as f64;
    let to_mm = Xform::scale(mm_per_px, mm_per_px);
    let speck = ((o.speckle as f64) * o.quality.scale()).round() as usize;
    let finish = |c: Contour| -> Contour {
        let c = c.transformed(&to_mm);
        if o.smooth > 0.0 { simplify(&c, o.smooth) } else { c }
    };
    let mut out = Imported::default();
    match o.mode {
        TraceMode::Outline => {
            let cs = outline_px(&g, o.threshold, speck, o.corner, o.adaptive)?;
            out.layers.push(("Traced".into(), cs.into_iter().map(finish).filter(|c| c.verts.len() >= 2).collect()));
        }
        TraceMode::Posterize => {
            let n = o.levels.clamp(2, 8);
            for k in 1..n {
                // Darkest tone first: tone k covers everything darker than its threshold.
                let t = (255.0 * k as f64 / n as f64).round() as u8;
                let cs = outline_px(&g, t, speck, o.corner, false)?;
                out.layers.push((format!("Tone {k}"), cs.into_iter().map(finish).filter(|c| c.verts.len() >= 2).collect()));
            }
        }
        TraceMode::Centerline | TraceMode::Edges => {
            let mut m = if o.mode == TraceMode::Edges { edge_mask(&g, o.edge) } else { mask(&g, o.threshold) };
            thin(&mut m, g.w, g.h);
            let min_len = speck.max(3);
            let paths = skeleton_paths(&m, g.w, g.h, 2);
            let paths = prune_and_join(paths, min_len as f64, 1.9);
            let tol_px = (o.smooth.max(0.05) / mm_per_px).max(0.6);
            let mut cs = vec![];
            for (pts, closed) in paths {
                let sm = smooth_pts(&pts, closed, 2);
                let c = fit_arcs(&sm, closed, tol_px);
                if c.verts.len() >= 2 {
                    cs.push(c.transformed(&to_mm));
                }
            }
            let layer = if o.mode == TraceMode::Edges { "Edges" } else { "Centerline" };
            out.layers.push((layer.into(), cs));
        }
    }
    let n = out.count();
    out.warnings.push(format!("{n} paths"));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disc_image() -> image::RgbaImage {
        let mut img = image::RgbaImage::from_pixel(120, 120, image::Rgba([255, 255, 255, 255]));
        for (x, y, p) in img.enumerate_pixels_mut() {
            let (dx, dy) = (x as f64 - 60.0, y as f64 - 60.0);
            if dx * dx + dy * dy < 40.0 * 40.0 {
                *p = image::Rgba([0, 0, 0, 255]);
            }
        }
        img
    }

    #[test]
    fn outline_quality_smoother() {
        let img = disc_image();
        for q in [TraceQuality::Fast, TraceQuality::Fine, TraceQuality::Max] {
            let r = trace(&img, &RasterOpts { quality: q, width_mm: 120.0, ..Default::default() }).unwrap();
            let cs = &r.layers[0].1;
            assert_eq!(cs.len(), 1, "{q:?}");
            let area = cs[0].area().abs();
            let want = std::f64::consts::PI * 40.0 * 40.0;
            assert!((area - want).abs() / want < 0.03, "{q:?}: {area} vs {want}");
        }
    }

    #[test]
    fn centerline_of_a_line() {
        // A thick horizontal bar becomes one centerline about as long as the bar.
        let mut img = image::RgbaImage::from_pixel(200, 60, image::Rgba([255, 255, 255, 255]));
        for (x, y, p) in img.enumerate_pixels_mut() {
            if (20..180).contains(&x) && (24..36).contains(&y) {
                *p = image::Rgba([0, 0, 0, 255]);
            }
        }
        let r = trace(&img, &RasterOpts { mode: TraceMode::Centerline, quality: TraceQuality::Fast, width_mm: 200.0, ..Default::default() }).unwrap();
        let cs = &r.layers[0].1;
        let longest = cs.iter().map(|c| c.length()).fold(0.0, f64::max);
        assert!(longest > 130.0 && longest < 170.0, "{longest} ({} paths)", cs.len());
        assert!(cs.len() <= 2, "a single bar should give one path, got {}", cs.len());
    }

    #[test]
    fn posterize_layers() {
        let mut img = image::RgbaImage::from_pixel(90, 30, image::Rgba([255, 255, 255, 255]));
        for (x, _, p) in img.enumerate_pixels_mut() {
            let v = if x < 30 { 20 } else if x < 60 { 140 } else { 255 };
            *p = image::Rgba([v, v, v, 255]);
        }
        let r = trace(&img, &RasterOpts { mode: TraceMode::Posterize, levels: 3, quality: TraceQuality::Fast, width_mm: 90.0, ..Default::default() }).unwrap();
        assert_eq!(r.layers.len(), 2);
        let w0 = r.layers[0].1.iter().map(|c| c.bbox().w()).fold(0.0, f64::max);
        let w1 = r.layers[1].1.iter().map(|c| c.bbox().w()).fold(0.0, f64::max);
        assert!(w0 < w1, "darker tone is smaller: {w0} vs {w1}");
    }

    #[test]
    fn edges_of_a_disc() {
        let r = trace(&disc_image(), &RasterOpts { mode: TraceMode::Edges, quality: TraceQuality::Fast, width_mm: 120.0, ..Default::default() }).unwrap();
        let total: f64 = r.layers[0].1.iter().map(|c| c.length()).sum();
        let circ = std::f64::consts::TAU * 40.0;
        assert!(total > circ * 0.7 && total < circ * 2.6, "{total} vs {circ}");
    }
}
