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
            // Everything vtracer's black-and-white mode returns is dark area (it never adds a
            // background rectangle), so a shape filling the whole picture, like a sign's border
            // frame cropped tight, is real and stays.
            out.push(c.transformed(&Xform::scale(k, k)));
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
    /// `width_mm` is the width of the traced artwork (true) or of the whole picture (false).
    pub fit_width: bool,
    /// Outline mode: keep only the biggest piece and its holes; drop loose bits (background
    /// specks, mortar lines) and islands that would fall out when cut.
    pub main_only: bool,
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
            fit_width: true,
            main_only: false,
        }
    }
}

/// Sort closed loops into pieces: which loop is inside which (by area, then containment).
/// Returns each loop's parent (the smallest loop containing it).
fn loop_parents(cs: &[Contour]) -> Vec<Option<usize>> {
    let polys: Vec<Vec<V2>> = cs.iter().map(|c| c.flatten(0.5)).collect();
    let bbs: Vec<crate::geom::BBox> = cs.iter().map(|c| c.bbox()).collect();
    let areas: Vec<f64> = cs.iter().map(|c| if c.closed { c.area().abs() } else { 0.0 }).collect();
    let mut order: Vec<usize> = (0..cs.len()).collect();
    order.sort_by(|&a, &b| areas[b].total_cmp(&areas[a]));
    let mut parent = vec![None; cs.len()];
    for (k, &i) in order.iter().enumerate() {
        let probe = match polys[i].first() {
            Some(p) => *p,
            None => continue,
        };
        // Smallest earlier (bigger) closed loop that contains it.
        for &j in order[..k].iter().rev() {
            if cs[j].closed && bbs[j].contains_box(&bbs[i]) && crate::geom::point_in_poly(&polys[j], probe) {
                parent[i] = Some(j);
                break;
            }
        }
    }
    parent
}

/// Loose bits and islands around the biggest piece: (main loop, loose pieces, islands).
fn piece_report(cs: &[Contour], parent: &[Option<usize>]) -> Option<(usize, usize, usize)> {
    let depth = |mut i: usize| {
        let mut d = 0;
        while let Some(p) = parent[i] {
            i = p;
            d += 1;
        }
        d
    };
    let main = (0..cs.len()).filter(|&i| parent[i].is_none() && cs[i].closed).max_by(|&a, &b| cs[a].area().abs().total_cmp(&cs[b].area().abs()))?;
    let loose = (0..cs.len()).filter(|&i| i != main && parent[i].is_none()).count();
    let islands = (0..cs.len()).filter(|&i| depth(i) % 2 == 0 && depth(i) >= 2).count();
    Some((main, loose, islands))
}

/// Trace an image per `o`. Output in mm, one layer per tone/mode.
pub fn trace(img: &image::RgbaImage, o: &RasterOpts) -> Result<Imported, String> {
    let g = prepare(img, o.invert, o.quality, 4000);
    // The scale actually used: big pictures are capped at 4000 px, so the quality's nominal
    // scale would over-filter them (dots and small holes vanish).
    let real = g.w as f64 / img.width().max(1) as f64;
    let speck = ((o.speckle as f64) * real).round().max(1.0) as usize;
    let mut out = Imported::default();
    // 1. Trace in picture pixels.
    let mut px_layers: Vec<(String, Vec<Contour>)> = vec![];
    let mut skeleton: Vec<(Vec<V2>, bool)> = vec![];
    match o.mode {
        TraceMode::Outline => {
            let mut cs = outline_px(&g, o.threshold, speck, o.corner, o.adaptive)?;
            let parent = loop_parents(&cs);
            if let Some((main, loose, islands)) = piece_report(&cs, &parent) {
                if o.main_only {
                    // Keep the main outline and the holes directly in it.
                    let keep: Vec<bool> = (0..cs.len()).map(|i| i == main || parent[i] == Some(main)).collect();
                    let mut k = keep.iter();
                    cs.retain(|_| *k.next().unwrap());
                    if loose + islands > 0 {
                        out.warnings.push(format!("Main piece only: dropped {loose} loose bit(s) and {islands} island(s)"));
                    }
                } else if loose + islands > 0 {
                    out.warnings.push(format!(
                        "{loose} loose bit(s) outside the main piece and {islands} island(s) inside holes (they'd fall out). Tick \"Main piece only\" to drop them."
                    ));
                }
            }
            px_layers.push(("Traced".into(), cs));
        }
        TraceMode::Posterize => {
            let n = o.levels.clamp(2, 8);
            for k in 1..n {
                // Darkest tone first: tone k covers everything darker than its threshold.
                let t = (255.0 * k as f64 / n as f64).round() as u8;
                px_layers.push((format!("Tone {k}"), outline_px(&g, t, speck, o.corner, false)?));
            }
        }
        TraceMode::Centerline | TraceMode::Edges => {
            let mut m = if o.mode == TraceMode::Edges { edge_mask(&g, o.edge) } else { mask(&g, o.threshold) };
            thin(&mut m, g.w, g.h);
            let min_len = speck.max(3);
            let paths = skeleton_paths(&m, g.w, g.h, 2);
            skeleton = prune_and_join(paths, min_len as f64, 1.9);
        }
    }
    // 2. Scale: the artwork (or the whole picture) comes out `width_mm` wide.
    let mut bb = crate::geom::BBox::EMPTY;
    for (_, cs) in &px_layers {
        for c in cs {
            bb = bb.union(&c.bbox());
        }
    }
    for (pts, _) in &skeleton {
        for p in pts {
            bb.add(*p);
        }
    }
    let span = if o.fit_width && !bb.is_empty() && bb.w() > 1.0 { bb.w() } else { g.w as f64 };
    let mm_per_px = o.width_mm / span;
    let to_mm = Xform::scale(mm_per_px, mm_per_px);
    out.image_mm = Some(v2(g.w as f64 * mm_per_px, g.h as f64 * mm_per_px));
    for (name, cs) in px_layers {
        let cs: Vec<Contour> = cs
            .into_iter()
            .map(|c| {
                let c = c.transformed(&to_mm);
                if o.smooth > 0.0 { simplify(&c, o.smooth) } else { c }
            })
            .filter(|c| c.verts.len() >= 2)
            .collect();
        out.layers.push((name, cs));
    }
    if matches!(o.mode, TraceMode::Centerline | TraceMode::Edges) {
        let tol_px = (o.smooth.max(0.05) / mm_per_px).max(0.6);
        let mut cs = vec![];
        for (pts, closed) in skeleton {
            let sm = smooth_pts(&pts, closed, 2);
            let c = fit_arcs(&sm, closed, tol_px);
            if c.verts.len() >= 2 {
                cs.push(c.transformed(&to_mm));
            }
        }
        let layer = if o.mode == TraceMode::Edges { "Edges" } else { "Centerline" };
        out.layers.push((layer.into(), cs));
    }
    let n = out.count();
    out.warnings.insert(0, format!("{n} paths"));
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
            let r = trace(&img, &RasterOpts { quality: q, width_mm: 120.0, fit_width: false, ..Default::default() }).unwrap();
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
        let r = trace(&img, &RasterOpts { mode: TraceMode::Centerline, quality: TraceQuality::Fast, width_mm: 200.0, fit_width: false, ..Default::default() }).unwrap();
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
        let r = trace(&disc_image(), &RasterOpts { mode: TraceMode::Edges, quality: TraceQuality::Fast, width_mm: 120.0, fit_width: false, ..Default::default() }).unwrap();
        let total: f64 = r.layers[0].1.iter().map(|c| c.length()).sum();
        let circ = std::f64::consts::TAU * 40.0;
        assert!(total > circ * 0.7 && total < circ * 2.6, "{total} vs {circ}");
    }

    #[test]
    fn artwork_width_and_main_piece() {
        // A ring (disc with a hole), a dot inside the hole, and a speck off to the side.
        let mut img = image::RgbaImage::from_pixel(200, 120, image::Rgba([255, 255, 255, 255]));
        for (x, y, p) in img.enumerate_pixels_mut() {
            let (dx, dy) = (x as f64 - 60.0, y as f64 - 60.0);
            let r = (dx * dx + dy * dy).sqrt();
            let ring = r < 40.0 && r > 20.0;
            let dot = r < 8.0;
            let speck = (160..172).contains(&x) && (20..32).contains(&y);
            if ring || dot || speck {
                *p = image::Rgba([0, 0, 0, 255]);
            }
        }
        let base = RasterOpts { quality: TraceQuality::Fast, width_mm: 300.0, speckle: 4, ..Default::default() };
        let r = trace(&img, &base).unwrap();
        let cs = &r.layers[0].1;
        assert_eq!(cs.len(), 4, "ring outer, ring hole, dot, speck");
        // Artwork (ring to speck) is 300 mm wide, not the picture.
        let bb = cs.iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
        assert!((bb.w() - 300.0).abs() < 1.0, "{}", bb.w());
        assert!(r.warnings.iter().any(|w| w.contains("1 loose") && w.contains("1 island")), "{:?}", r.warnings);
        let r = trace(&img, &RasterOpts { main_only: true, ..base }).unwrap();
        let cs = &r.layers[0].1;
        assert_eq!(cs.len(), 2, "just the ring and its hole");
        let bb = cs.iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
        assert!((bb.w() - 300.0).abs() < 1.0, "the main piece alone is now 300 wide: {}", bb.w());
        let im = r.image_mm.unwrap();
        assert!(im.x > 600.0, "whole picture in mm for the preview: {im:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// Straightening phone photos
// ---------------------------------------------------------------------------------------------

/// Solve the 3×3 homography taking `src[i]` to `dst[i]` (four point pairs).
fn homography(src: &[V2; 4], dst: &[V2; 4]) -> Option<[f64; 9]> {
    // h = [a b c d e f g h], with H33 = 1.
    let mut m = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let (x, y, u, v) = (src[i].x, src[i].y, dst[i].x, dst[i].y);
        m[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        m[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    // Gaussian elimination with partial pivoting.
    for col in 0..8 {
        let piv = (col..8).max_by(|&a, &b| m[a][col].abs().total_cmp(&m[b][col].abs()))?;
        if m[piv][col].abs() < 1e-12 {
            return None;
        }
        m.swap(col, piv);
        for r in 0..8 {
            if r != col {
                let f = m[r][col] / m[col][col];
                for k in col..9 {
                    m[r][k] -= f * m[col][k];
                }
            }
        }
    }
    let mut h = [0.0; 9];
    for i in 0..8 {
        h[i] = m[i][8] / m[i][i];
    }
    h[8] = 1.0;
    Some(h)
}

/// Pull the quadrilateral `corners` (picture pixels: top-left, top-right, bottom-right,
/// bottom-left) out of a photo taken at an angle, as a flat `out_w` × `out_h` picture.
pub fn warp_perspective(img: &image::RgbaImage, corners: [V2; 4], out_w: u32, out_h: u32) -> Result<image::RgbaImage, String> {
    let (ow, oh) = (out_w.clamp(8, 8000), out_h.clamp(8, 8000));
    let dst = [v2(0.0, 0.0), v2(ow as f64, 0.0), v2(ow as f64, oh as f64), v2(0.0, oh as f64)];
    // Map output pixels back into the photo.
    let h = homography(&dst, &corners).ok_or("those four corners don't make a usable shape")?;
    let (iw, ih) = (img.width() as i64, img.height() as i64);
    if iw == 0 || ih == 0 {
        return Err("the photo is empty (0 pixels)".into());
    }
    let px = |x: i64, y: i64| -> [f64; 4] {
        let p = img.get_pixel(x.clamp(0, iw - 1) as u32, y.clamp(0, ih - 1) as u32).0;
        [p[0] as f64, p[1] as f64, p[2] as f64, p[3] as f64]
    };
    let mut out = image::RgbaImage::new(ow, oh);
    for oy in 0..oh {
        for ox in 0..ow {
            let (x, y) = (ox as f64 + 0.5, oy as f64 + 0.5);
            let w = h[6] * x + h[7] * y + h[8];
            let sx = (h[0] * x + h[1] * y + h[2]) / w - 0.5;
            let sy = (h[3] * x + h[4] * y + h[5]) / w - 0.5;
            // On or past the horizon of the mapping: nothing in the photo lands here.
            if !sx.is_finite() || !sy.is_finite() || sx.abs() > 1e7 || sy.abs() > 1e7 {
                out.put_pixel(ox, oy, image::Rgba([255, 255, 255, 255]));
                continue;
            }
            let (x0, y0) = (sx.floor() as i64, sy.floor() as i64);
            let (fx, fy) = (sx - x0 as f64, sy - y0 as f64);
            let (a, b, c, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
            let mut o = [0u8; 4];
            for k in 0..4 {
                let top = a[k] + (b[k] - a[k]) * fx;
                let bot = c[k] + (d[k] - c[k]) * fx;
                o[k] = (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u8;
            }
            out.put_pixel(ox, oy, image::Rgba(o));
        }
    }
    Ok(out)
}

/// Output size for a straightened picture: keeps the photo's resolution along the longer
/// measured edge and the paper's true proportions. `paper` is (width, height) in any unit.
pub fn straightened_size(corners: &[V2; 4], paper: (f64, f64)) -> (u32, u32) {
    let top = corners[0].dist(corners[1]);
    let bottom = corners[3].dist(corners[2]);
    let left = corners[0].dist(corners[3]);
    let right = corners[1].dist(corners[2]);
    let (pw, ph) = paper;
    // Pixels per paper unit, from whichever direction has more of them.
    let ppu = (top.max(bottom) / pw).max(left.max(right) / ph).clamp(0.5, 1e4);
    // At most 6000 px on the long side: shrink both sides together so the paper keeps its shape.
    let ppu = ppu.min(6000.0 / pw.max(ph).max(1e-9));
    let w = (pw * ppu).round().clamp(8.0, 6000.0);
    let h = (ph * ppu).round().clamp(8.0, 6000.0);
    (w as u32, h as u32)
}

/// True width/height of the rectangle photographed as `corners` (TL, TR, BR, BL, picture
/// pixels), allowing for perspective (Zhang & He's whiteboard method: principal point at the
/// picture centre, square pixels). Falls back to edge lengths when the photo is square-on.
pub fn estimate_aspect(corners: &[V2; 4], img_w: u32, img_h: u32) -> f64 {
    let (u0, v0) = (img_w as f64 * 0.5, img_h as f64 * 0.5);
    let h = |p: V2| [p.x - u0, p.y - v0, 1.0];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // Zhang's numbering: m1 TL, m2 TR, m3 BL, m4 BR.
    let (m1, m2, m3, m4) = (h(corners[0]), h(corners[1]), h(corners[3]), h(corners[2]));
    let fallback = || {
        let across = corners[0].dist(corners[1]) + corners[3].dist(corners[2]);
        let down = corners[0].dist(corners[3]) + corners[1].dist(corners[2]);
        across / down.max(1e-9)
    };
    let c14 = cross(m1, m4);
    let (d2, d3) = (dot(cross(m2, m4), m3), dot(cross(m3, m4), m2));
    if d2.abs() < 1e-12 || d3.abs() < 1e-12 {
        return fallback();
    }
    let k2 = dot(c14, m3) / d2;
    let k3 = dot(c14, m2) / d3;
    let n2 = [k2 * m2[0] - m1[0], k2 * m2[1] - m1[1], k2 * m2[2] - m1[2]];
    let n3 = [k3 * m3[0] - m1[0], k3 * m3[1] - m1[1], k3 * m3[2] - m1[2]];
    let zz = n2[2] * n3[2];
    let plain = ((n2[0] * n2[0] + n2[1] * n2[1]) / (n3[0] * n3[0] + n3[1] * n3[1]).max(1e-12)).sqrt();
    // Nearly no perspective: edges are parallel and their lengths tell the truth.
    if zz.abs() < 1e-9 {
        return plain;
    }
    let f2 = -(n2[0] * n3[0] + n2[1] * n3[1]) / zz;
    if !(f2 > 0.0) || !f2.is_finite() {
        return fallback();
    }
    let num = n2[0] * n2[0] / f2 + n2[1] * n2[1] / f2 + n2[2] * n2[2];
    let den = n3[0] * n3[0] / f2 + n3[1] * n3[1] / f2 + n3[2] * n3[2];
    let r = (num / den.max(1e-12)).sqrt();
    if r.is_finite() && r > 0.05 && r < 20.0 { r } else { fallback() }
}

/// Turn standard paper (portrait width, height) to whichever way it lies in the photo.
pub fn orient_paper(corners: &[V2; 4], img_w: u32, img_h: u32, paper: (f64, f64)) -> (f64, f64) {
    let a = estimate_aspect(corners, img_w, img_h);
    let (w, h) = (paper.0.min(paper.1), paper.0.max(paper.1));
    // Compare in log space: closer to portrait or to landscape?
    if (a.ln() - (w / h).ln()).abs() <= (a.ln() - (h / w).ln()).abs() { (w, h) } else { (h, w) }
}

/// Put four corners in order: top-left, top-right, bottom-right, bottom-left (picture pixels,
/// y down).
pub fn order_corners(pts: &[V2]) -> Option<[V2; 4]> {
    if pts.len() != 4 {
        return None;
    }
    let c = pts.iter().fold(V2::ZERO, |a, p| a + *p) * 0.25;
    let mut v: Vec<V2> = pts.to_vec();
    // Clockwise on screen (y down) from the top-left.
    v.sort_by(|a, b| (a.y - c.y).atan2(a.x - c.x).total_cmp(&(b.y - c.y).atan2(b.x - c.x)));
    // atan2 order starts at the left (-π): rotate so the corner with the smallest x+y leads.
    let start = (0..4).min_by(|&i, &j| (v[i].x + v[i].y).total_cmp(&(v[j].x + v[j].y)))?;
    v.rotate_left(start);
    Some([v[0], v[1], v[2], v[3]])
}

/// Find a sheet of paper in a photo: the biggest bright blob, and its four corners (picture
/// pixels, ordered top-left, top-right, bottom-right, bottom-left).
pub fn find_paper(img: &image::RgbaImage) -> Option<[V2; 4]> {
    let (iw, ih) = (img.width(), img.height());
    if iw < 8 || ih < 8 {
        return None;
    }
    // Work small.
    let s = (400.0 / iw.max(ih) as f64).min(1.0);
    let (w, h) = (((iw as f64 * s).round() as usize).max(4), ((ih as f64 * s).round() as usize).max(4));
    let mut g = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel(((x as f64 + 0.5) / s).min(iw as f64 - 1.0) as u32, ((y as f64 + 0.5) / s).min(ih as f64 - 1.0) as u32).0;
            g[y * w + x] = ((p[0] as u32 * 30 + p[1] as u32 * 59 + p[2] as u32 * 11) / 100) as u8;
        }
    }
    // Otsu threshold.
    let mut hist = [0usize; 256];
    for &v in &g {
        hist[v as usize] += 1;
    }
    let total = g.len() as f64;
    let sum_all: f64 = (0..256).map(|i| i as f64 * hist[i] as f64).sum();
    let (mut wb, mut sb, mut best, mut thr) = (0.0, 0.0, -1.0, 128u8);
    for t in 0..256 {
        wb += hist[t] as f64;
        if wb == 0.0 {
            continue;
        }
        let wf = total - wb;
        if wf == 0.0 {
            break;
        }
        sb += t as f64 * hist[t] as f64;
        let (mb, mf) = (sb / wb, (sum_all - sb) / wf);
        let between = wb * wf * (mb - mf) * (mb - mf);
        if between > best {
            best = between;
            thr = t as u8;
        }
    }
    // Biggest bright connected blob.
    let mut label = vec![0u32; w * h];
    let (mut best_n, mut best_l, mut next) = (0usize, 0u32, 1u32);
    let mut stack = vec![];
    for i in 0..w * h {
        if g[i] <= thr || label[i] != 0 {
            continue;
        }
        let mut n = 0;
        label[i] = next;
        stack.push(i);
        while let Some(k) = stack.pop() {
            n += 1;
            let (x, y) = (k % w, k / w);
            let mut visit = |j: usize| {
                if g[j] > thr && label[j] == 0 {
                    label[j] = next;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(k - 1);
            }
            if x + 1 < w {
                visit(k + 1);
            }
            if y > 0 {
                visit(k - w);
            }
            if y + 1 < h {
                visit(k + w);
            }
        }
        if n > best_n {
            best_n = n;
            best_l = next;
        }
        next += 1;
    }
    // Too small, or the whole picture (no paper edge to find).
    if best_n < w * h / 20 || best_n > w * h * 97 / 100 {
        return None;
    }
    // Corners: extremes along the two diagonals.
    let (mut tl, mut tr, mut br, mut bl) = ((f64::MAX, V2::ZERO), (f64::MIN, V2::ZERO), (f64::MIN, V2::ZERO), (f64::MAX, V2::ZERO));
    for y in 0..h {
        for x in 0..w {
            if label[y * w + x] != best_l {
                continue;
            }
            let p = v2(x as f64 + 0.5, y as f64 + 0.5);
            if p.x + p.y < tl.0 {
                tl = (p.x + p.y, p);
            }
            if p.x - p.y > tr.0 {
                tr = (p.x - p.y, p);
            }
            if p.x + p.y > br.0 {
                br = (p.x + p.y, p);
            }
            if p.x - p.y < bl.0 {
                bl = (p.x - p.y, p);
            }
        }
    }
    let back = |p: V2| p * (1.0 / s);
    let q = [back(tl.1), back(tr.1), back(br.1), back(bl.1)];
    // A real quadrilateral, not a sliver.
    let area = 0.5 * ((q[0].x * q[1].y - q[1].x * q[0].y) + (q[1].x * q[2].y - q[2].x * q[1].y) + (q[2].x * q[3].y - q[3].x * q[2].y) + (q[3].x * q[0].y - q[0].x * q[3].y)).abs();
    (area > (iw as f64 * ih as f64) * 0.04).then_some(q)
}

#[cfg(test)]
mod straighten_tests {
    #[test]
    fn a_frame_touching_the_picture_edges_is_kept() {
        let (w, h) = (200usize, 120usize);
        let frame = Gray { w, h, px: (0..w * h).map(|k| { let (x, y) = (k % w, k / w); if x < 10 || y < 10 || x >= 190 || y >= 110 { 0.0 } else { 255.0 } }).collect() };
        let cs = outline_px(&frame, 128, 4, 60, false).unwrap();
        // The outside of the frame and its window: a ring, not just a hole.
        assert_eq!(cs.len(), 2, "{:?}", cs.iter().map(|c| c.bbox()).collect::<Vec<_>>());
        let dot = Gray { w, h, px: (0..w * h).map(|k| { let (x, y) = ((k % w) as i64, (k / w) as i64); if (x - 100).pow(2) + (y - 60).pow(2) < 100 { 0.0 } else { 255.0 } }).collect() };
        assert_eq!(outline_px(&dot, 128, 4, 60, false).unwrap().len(), 1, "no background rectangle");
    }

    use super::*;

    #[test]
    fn warp_undoes_a_perspective_photo() {
        // A white page with a black square in the middle, photographed at an angle.
        let page = |x: f64, y: f64| -> u8 { if (0.4..0.6).contains(&x) && (0.4..0.6).contains(&y) { 0 } else { 255 } };
        let corners = [v2(120.0, 60.0), v2(520.0, 100.0), v2(560.0, 440.0), v2(80.0, 400.0)];
        let h = homography(&[v2(0.0, 0.0), v2(1.0, 0.0), v2(1.0, 1.0), v2(0.0, 1.0)], &corners).unwrap();
        let hi = homography(&corners, &[v2(0.0, 0.0), v2(1.0, 0.0), v2(1.0, 1.0), v2(0.0, 1.0)]).unwrap();
        let _ = h;
        let mut img = image::RgbaImage::from_pixel(640, 480, image::Rgba([40, 40, 40, 255]));
        for y in 0..480 {
            for x in 0..640 {
                let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
                let w = hi[6] * fx + hi[7] * fy + hi[8];
                let (u, v) = ((hi[0] * fx + hi[1] * fy + hi[2]) / w, (hi[3] * fx + hi[4] * fy + hi[5]) / w);
                if (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v) {
                    let g = page(u, v);
                    img.put_pixel(x, y, image::Rgba([g, g, g, 255]));
                }
            }
        }
        // Auto-detect the page and straighten it.
        let found = find_paper(&img).expect("finds the page");
        for (a, b) in found.iter().zip(corners.iter()) {
            assert!(a.dist(*b) < 6.0, "corner {a:?} vs {b:?}");
        }
        let flat = warp_perspective(&img, found, 200, 200).unwrap();
        // The square is back in the middle, square and upright.
        let dark = |x: u32, y: u32| flat.get_pixel(x, y).0[0] < 128;
        assert!(dark(100, 100));
        assert!(!dark(60, 100) && !dark(140, 100) && !dark(100, 60) && !dark(100, 140));
        assert!(dark(85, 85) && dark(115, 115) && dark(85, 115) && dark(115, 85));
        // Ordering helper.
        let shuffled = [corners[2], corners[0], corners[3], corners[1]];
        assert_eq!(order_corners(&shuffled).unwrap(), corners);
        // Square-on photo of a landscape page: the edge lengths say landscape.
        let flat_on = [v2(100.0, 100.0), v2(540.0, 100.0), v2(540.0, 440.0), v2(100.0, 440.0)];
        assert_eq!(orient_paper(&flat_on, 640, 480, (8.5, 11.0)), (11.0, 8.5));
        let (w, h) = straightened_size(&corners, (8.5, 11.0));
        assert!((w as f64 / h as f64 - 8.5 / 11.0).abs() < 0.01);
    }
}
