//! Curve utilities: Bézier flattening and fitting lines + arcs back onto point chains, so imported
//! art turns into compact G2/G3 moves instead of thousands of tiny G1 segments.

use crate::geom::{Contour, V2, Vertex, v2};

pub fn flatten_quad(p0: V2, p1: V2, p2: V2, tol: f64, out: &mut Vec<V2>) {
    // Convert to cubic.
    let c1 = p0 + (p1 - p0) * (2.0 / 3.0);
    let c2 = p2 + (p1 - p2) * (2.0 / 3.0);
    flatten_cubic(p0, c1, c2, p2, tol, out);
}

pub fn flatten_cubic(p0: V2, p1: V2, p2: V2, p3: V2, tol: f64, out: &mut Vec<V2>) {
    // Estimate subdivisions from control polygon deviation (Wang's formula).
    let dd = |a: V2, b: V2, c: V2| (a - b * 2.0 + c).len();
    let m = dd(p0, p1, p2).max(dd(p1, p2, p3));
    let n = ((m * 0.75 / tol.max(1e-6)).sqrt().ceil() as usize).clamp(1, 512);
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let mt = 1.0 - t;
        let p = p0 * (mt * mt * mt) + p1 * (3.0 * mt * mt * t) + p2 * (3.0 * mt * t * t) + p3 * (t * t * t);
        out.push(p);
    }
}

fn circle_through(a: V2, b: V2, c: V2) -> Option<(V2, f64)> {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if d.abs() < 1e-12 {
        return None;
    }
    let a2 = a.len2();
    let b2 = b.len2();
    let c2 = c.len2();
    let ux = (a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d;
    let uy = (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d;
    let center = v2(ux, uy);
    Some((center, center.dist(a)))
}

fn line_fits(pts: &[V2], i: usize, j: usize, tol: f64) -> bool {
    let a = pts[i];
    let b = pts[j];
    let d = b - a;
    let l = d.len();
    if l < 1e-12 {
        return pts[i..=j].iter().all(|p| p.dist(a) <= tol);
    }
    let n = d * (1.0 / l);
    for p in &pts[i + 1..j] {
        let rel = *p - a;
        let along = rel.dot(n);
        if along < -tol || along > l + tol {
            return false;
        }
        if rel.cross(n).abs() > tol {
            return false;
        }
    }
    true
}

/// Try to fit an arc to pts[i..=j]. Returns its bulge.
fn arc_fits(pts: &[V2], i: usize, j: usize, tol: f64) -> Option<f64> {
    if j < i + 2 {
        return None;
    }
    let a = pts[i];
    let b = pts[j];
    let m = pts[(i + j) / 2];
    let (c, r) = circle_through(a, m, b)?;
    if r > 1e5 || r < tol {
        return None;
    }
    // Determine orientation from the sweep through the points.
    let mut prev = (a - c).angle();
    let mut total = 0.0;
    for p in &pts[i + 1..=j] {
        if ((*p - c).len() - r).abs() > tol {
            return None;
        }
        let ang = (*p - c).angle();
        let mut d = ang - prev;
        while d > std::f64::consts::PI {
            d -= std::f64::consts::TAU;
        }
        while d < -std::f64::consts::PI {
            d += std::f64::consts::TAU;
        }
        if total != 0.0 && (d < 0.0) != (total < 0.0) && d.abs() > 1e-9 {
            return None;
        }
        // Points must be reasonably spaced; a big jump means we are skipping geometry.
        if d.abs() > 0.5 {
            return None;
        }
        total += d;
        prev = ang;
    }
    if total.abs() > std::f64::consts::PI * 1.5 || total.abs() < 1e-6 {
        return None;
    }
    // Check midpoints between samples stay on the arc (they are on the polyline chords).
    for k in i..j {
        let mp = (pts[k] + pts[k + 1]) * 0.5;
        if ((mp - c).len() - r).abs() > tol * 3.0 {
            return None;
        }
    }
    Some((total / 4.0).tan())
}

/// Fit lines and arcs to a chain of points. `closed` means the last point connects to the first
/// (the first point must not be repeated at the end).
pub fn fit_arcs(input: &[V2], closed: bool, tol: f64) -> Contour {
    let mut pts: Vec<V2> = Vec::with_capacity(input.len() + 1);
    for &p in input {
        if pts.last().is_none_or(|l: &V2| !l.near(p, 1e-9)) {
            pts.push(p);
        }
    }
    if closed && pts.len() > 1 && pts[0].near(*pts.last().unwrap(), 1e-9) {
        pts.pop();
    }
    if closed && !pts.is_empty() {
        pts.push(pts[0]);
    }
    let n = pts.len();
    if n < 3 {
        let mut c = Contour::polyline(&pts, closed);
        if closed && c.verts.len() > 1 {
            c.verts.pop();
        }
        return c;
    }
    let mut verts: Vec<Vertex> = Vec::new();
    let mut i = 0;
    const MAX_RUN: usize = 400;
    while i < n - 1 {
        // Longest line run.
        let mut jl = i + 1;
        while jl + 1 < n && jl + 1 - i <= MAX_RUN && line_fits(&pts, i, jl + 1, tol) {
            jl += 1;
        }
        // Longest arc run.
        let mut ja = i;
        let mut bulge = 0.0;
        let mut j = i + 2;
        while j < n && j - i <= MAX_RUN {
            match arc_fits(&pts, i, j, tol) {
                Some(b) => {
                    ja = j;
                    bulge = b;
                    j += 1;
                }
                None => {
                    if j > ja + 3 {
                        break;
                    }
                    j += 1;
                }
            }
        }
        if ja > jl + 1 {
            verts.push(Vertex { p: pts[i], b: bulge });
            i = ja;
        } else {
            verts.push(Vertex { p: pts[i], b: 0.0 });
            i = jl;
        }
    }
    if !closed {
        verts.push(Vertex { p: pts[n - 1], b: 0.0 });
    }
    let mut c = Contour::new(verts, closed);
    c.cleanup(1e-9);
    c
}

/// A smooth curve, given as closely spaced points on it, as arcs that flow into each other
/// (pairs of arcs sharing a direction where they meet). It passes exactly through `through`, and
/// stays within `tol` of the rest. `closed`: the last point runs on to the first. `ends`: the
/// directions of an open curve's two ends, where they're known.
pub fn smooth_arcs(pts: &[V2], closed: bool, through: &[V2], ends: [Option<V2>; 2], tol: f64) -> Contour {
    use crate::nodes::{biarc_joint, circle_tangent, half_tan};
    let mut p = pts.to_vec();
    p.dedup_by(|a, b| a.near(*b, 1e-9));
    if closed && p.len() > 2 && p[0].near(p[p.len() - 1], 1e-9) {
        p.pop();
    }
    let n = p.len();
    if n < 3 {
        return Contour::polyline(&p, false);
    }
    let mid = |i: usize| circle_tangent(p[(i + n - 1) % n], p[i], p[(i + 1) % n]).unwrap_or_else(|| (p[(i + 1) % n] - p[(i + n - 1) % n]).norm());
    // At an open end the direction mirrors the next one over the first step.
    let end = |i: usize, j: usize| {
        let (u, t) = ((p[j] - p[i]).norm(), mid(j));
        u * (2.0 * t.dot(u)) - t
    };
    let tan: Vec<V2> = (0..n).map(|i| if !closed && i == 0 { ends[0].map_or_else(|| end(0, 1), |t| t.norm()) } else if !closed && i == n - 1 { ends[1].map_or_else(|| -end(n - 1, n - 2), |t| t.norm()) } else { mid(i) }).collect();
    let stop: Vec<bool> = p.iter().map(|q| through.iter().any(|t| t.near(*q, 1e-7))).collect();
    let last = if closed { n } else { n - 1 };
    // One pair of arcs from sample i to sample j, if everything between stays close.
    let pair = |i: usize, j: usize| -> Option<[Vertex; 2]> {
        let (a, b, ta, tb) = (p[i], p[j % n], tan[i], tan[j % n]);
        let m = biarc_joint(a, ta, b, tb)?;
        let out = [Vertex { p: a, b: half_tan(ta, m - a) }, Vertex { p: m, b: half_tan(b - m, tb) }];
        if out.iter().any(|v| !v.b.is_finite() || v.b.abs() > 1.0) {
            return None;
        }
        let run = Contour::new(vec![out[0], out[1], Vertex { p: b, b: 0.0 }], false);
        (i + 1..j).all(|k| run.distance(p[k]) <= tol).then_some(out)
    };
    let mut verts: Vec<Vertex> = vec![];
    let mut i = 0;
    while i < last {
        let far = (i + 1..=last).find(|&j| j == last || stop[j % n]).unwrap_or(last);
        // The longest run that fits, by halves.
        let (mut j, mut best) = (i + 1, pair(i, i + 1));
        let (mut lo, mut hi) = (i + 1, far);
        while lo < hi {
            let m = (lo + hi).div_ceil(2);
            match pair(i, m) {
                Some(b) => {
                    (j, best) = (m, Some(b));
                    lo = m;
                }
                None => hi = m - 1,
            }
        }
        match best {
            Some(b) => verts.extend(b),
            None => verts.push(Vertex { p: p[i], b: 0.0 }),
        }
        i = j;
    }
    if !closed {
        verts.push(Vertex { p: p[n - 1], b: 0.0 });
    }
    let mut c = Contour::new(verts, closed);
    c.cleanup(1e-9);
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Contour;

    #[test]
    fn fit_circle_points() {
        let pts: Vec<V2> = (0..64).map(|i| V2::from_angle(i as f64 / 64.0 * std::f64::consts::TAU) * 10.0).collect();
        let c = fit_arcs(&pts, true, 0.01);
        assert!(c.verts.len() <= 4, "got {} verts", c.verts.len());
        let true_area = std::f64::consts::PI * 100.0;
        assert!((c.area() - true_area).abs() / true_area < 0.01, "area {}", c.area());
    }

    #[test]
    fn fit_rect_points() {
        let r = Contour::rect(v2(0.0, 0.0), v2(10.0, 5.0));
        let pts = r.flatten(0.1);
        let mut dense = vec![];
        for w in pts.windows(2) {
            for k in 0..10 {
                dense.push(w[0].lerp(w[1], k as f64 / 10.0));
            }
        }
        let c = fit_arcs(&dense, true, 0.01);
        assert_eq!(c.verts.len(), 4);
    }
}

/// Round (or chamfer) one corner (vertex index `vi`) between two straight segments.
pub fn fillet_vertex(c: &Contour, vi: usize, r: f64, chamfer: bool) -> Contour {
    let n = c.verts.len();
    if n < 3 || r <= 0.0 || vi >= n || (!c.closed && (vi == 0 || vi == n - 1)) {
        return c.clone();
    }
    let prev = c.verts[(vi + n - 1) % n];
    let v = c.verts[vi];
    let next = c.verts[(vi + 1) % n];
    if prev.b != 0.0 || v.b != 0.0 {
        return c.clone();
    }
    let d0 = (v.p - prev.p).norm();
    let d1 = (next.p - v.p).norm();
    let turn = d0.cross(d1).atan2(d0.dot(d1));
    if turn.abs() < 0.02 || turn.abs() > std::f64::consts::PI - 0.02 {
        return c.clone();
    }
    let t = (r * (turn.abs() / 2.0).tan()).min(v.p.dist(prev.p) / 2.0).min(v.p.dist(next.p) / 2.0);
    let mut out = c.clone();
    out.verts[vi] = Vertex { p: v.p - d0 * t, b: if chamfer { 0.0 } else { (turn / 4.0).tan() } };
    out.verts.insert(vi + 1, Vertex { p: v.p + d1 * t, b: 0.0 });
    out
}

/// Round (or chamfer) every sharp line-line corner of a contour.
///
/// Also returns how many corners were rounded, and how many of those got a smaller radius
/// because the edges beside them are too short for the full one.
pub fn fillet_corners(c: &Contour, r: f64, chamfer: bool) -> (Contour, usize, usize) {
    let n = c.verts.len();
    let (mut rounded, mut smaller) = (0, 0);
    if n < 3 || r <= 0.0 {
        return (c.clone(), 0, 0);
    }
    let mut out: Vec<Vertex> = Vec::with_capacity(n * 2);
    for i in 0..n {
        let v = c.verts[i];
        let is_end = !c.closed && (i == 0 || i == n - 1);
        let prev_i = (i + n - 1) % n;
        let prev = c.verts[prev_i];
        let next = c.verts[(i + 1) % n];
        if is_end || prev.b != 0.0 || v.b != 0.0 {
            out.push(v);
            continue;
        }
        let d0 = (v.p - prev.p).norm();
        let d1 = (next.p - v.p).norm();
        let turn = d0.cross(d1).atan2(d0.dot(d1));
        if turn.abs() < 0.02 || turn.abs() > std::f64::consts::PI - 0.02 {
            out.push(v);
            continue;
        }
        let half = (turn.abs() / 2.0).tan();
        let mut t = r * half;
        let lim = (v.p.dist(prev.p) / 2.0).min(v.p.dist(next.p) / 2.0);
        if t > lim {
            t = lim;
        }
        if t < 1e-6 {
            out.push(v);
            continue;
        }
        rounded += 1;
        smaller += (t < r * half - 1e-9) as usize;
        let p_in = v.p - d0 * t;
        let p_out = v.p + d1 * t;
        out.push(Vertex { p: p_in, b: if chamfer { 0.0 } else { (turn / 4.0).tan() } });
        out.push(Vertex { p: p_out, b: 0.0 });
    }
    let mut res = Contour::new(out, c.closed);
    res.cleanup(1e-9);
    (res, rounded, smaller)
}

/// Re-fit a contour with fewer lines/arcs within `tol` (cleans up traced or dense imported art).
pub fn simplify(c: &Contour, tol: f64) -> Contour {
    let pts = c.flatten((tol * 0.25).max(1e-4));
    let pts = if c.closed && pts.len() > 1 { pts[..pts.len() - 1].to_vec() } else { pts };
    let out = fit_arcs(&pts, c.closed, tol);
    if out.verts.len() < 2 { c.clone() } else { out }
}

#[cfg(test)]
mod more_tests {
    use super::*;
    use crate::geom::v2;

    #[test]
    fn fillet_square() {
        let sq = Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0));
        let f = fillet_corners(&sq, 2.0, false).0;
        assert_eq!(f.verts.len(), 8);
        let want = 100.0 - (4.0 - std::f64::consts::PI) * 4.0;
        assert!((f.area() - want).abs() < 1e-9, "{}", f.area());
        let ch = fillet_corners(&sq, 2.0, true).0;
        assert!((ch.area() - (100.0 - 4.0 * 2.0)).abs() < 1e-9);
    }
}
