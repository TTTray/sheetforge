//! Mesh clean-up: weld, merge flat and straight runs, drop hidden triangles, smooth normals.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub type P = [f64; 3];

pub fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: P, b: P) -> P {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn unit(a: P) -> P {
    let l = dot(a, a).sqrt();
    if l < 1e-15 { [0.0; 3] } else { [a[0] / l, a[1] / l, a[2] / l] }
}

#[derive(Clone, Default)]
pub struct Mesh {
    pub v: Vec<P>,
    pub t: Vec<[u32; 3]>,
}

impl Mesh {
    /// Longest side of the box around it.
    pub fn size(&self) -> f64 {
        let (lo, hi) = self.bounds();
        (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max)
    }
    pub fn bounds(&self) -> (P, P) {
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for p in &self.v {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        (lo, hi)
    }
    pub fn normal(&self, t: [u32; 3]) -> P {
        let [a, b, c] = t.map(|i| self.v[i as usize]);
        cross(sub(b, a), sub(c, a))
    }
}

/// Join vertices that sit on each other (CAD exports split them at every face).
pub fn weld(v: &[P], t: &[[u32; 3]]) -> Mesh {
    let mut at: HashMap<[i64; 3], u32> = HashMap::new();
    let mut m = Mesh::default();
    let map: Vec<u32> = v
        .iter()
        .map(|p| {
            *at.entry(p.map(|c| (c * 2000.0).round() as i64)).or_insert_with(|| {
                m.v.push(*p);
                m.v.len() as u32 - 1
            })
        })
        .collect();
    m.t = t.iter().map(|t| t.map(|i| map[i as usize])).filter(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]).collect();
    m
}

#[derive(Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    fn plane(n: P, d: f64) -> Quadric {
        let [a, b, c] = n;
        Quadric([a * a, a * b, a * c, a * d, b * b, b * c, b * d, c * c, c * d, d * d])
    }
    fn add(&mut self, o: &Quadric) {
        for k in 0..10 {
            self.0[k] += o.0[k];
        }
    }
    /// Sum of squared distances from the planes gathered here.
    fn at(&self, [x, y, z]: P) -> f64 {
        let q = &self.0;
        (q[0] * x * x + 2.0 * q[1] * x * y + 2.0 * q[2] * x * z + 2.0 * q[3] * x + q[4] * y * y + 2.0 * q[5] * y * z + 2.0 * q[6] * y + q[7] * z * z + 2.0 * q[8] * z + q[9]).max(0.0)
    }
}

/// Fold vertices onto a neighbour while the surface moves less than `eps`: flat faces and
/// straight tubes come down to a handful of triangles, and corners stay where they are.
pub fn simplify(m: &Mesh, eps: f64) -> Mesh {
    let n = m.v.len();
    let mut tri = m.t.clone();
    let mut faces: Vec<Vec<u32>> = vec![vec![]; n];
    let mut q = vec![Quadric::default(); n];
    let mut edge: HashMap<(u32, u32), u32> = HashMap::new();
    for (k, t) in tri.iter().enumerate() {
        let nn = unit(m.normal(*t));
        let pl = Quadric::plane(nn, -dot(nn, m.v[t[0] as usize]));
        for c in 0..3 {
            faces[t[c] as usize].push(k as u32);
            q[t[c] as usize].add(&pl);
            let (a, b) = (t[c], t[(c + 1) % 3]);
            *edge.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    // Vertices on an open or tangled edge stay put.
    let mut fixed = vec![false; n];
    for ((a, b), c) in &edge {
        if *c != 2 {
            fixed[*a as usize] = true;
            fixed[*b as usize] = true;
        }
    }
    let mut dead = vec![false; tri.len()];
    let mut stamp = vec![0u32; n];
    let lim = eps * eps;
    let key = |c: f64| (c * 1e12) as u64;
    let cost = |q: &Quadric, u: u32, v: u32| {
        let d = sub(m.v[u as usize], m.v[v as usize]);
        let e = q.at(m.v[v as usize]);
        // Among moves that cost nothing, take the short ones first.
        (e, e + 1e-7 * dot(d, d).sqrt())
    };
    let mut heap = BinaryHeap::new();
    for (a, b) in edge.keys() {
        for (u, v) in [(*a, *b), (*b, *a)] {
            let (e, k) = cost(&q[u as usize], u, v);
            if !fixed[u as usize] && e <= lim {
                heap.push(Reverse((key(k), u, v, 0u32, 0u32)));
            }
        }
    }
    let around = |v: u32, faces: &[Vec<u32>], tri: &[[u32; 3]], dead: &[bool]| -> Vec<u32> {
        let mut o: Vec<u32> = faces[v as usize].iter().filter(|f| !dead[**f as usize]).flat_map(|f| tri[*f as usize]).filter(|x| *x != v).collect();
        o.sort_unstable();
        o.dedup();
        o
    };
    while let Some(Reverse((_, u, v, su, sv))) = heap.pop() {
        if stamp[u as usize] != su || stamp[v as usize] != sv {
            continue;
        }
        let (nu, nv) = (around(u, &faces, &tri, &dead), around(v, &faces, &tri, &dead));
        if nu.iter().filter(|x| nv.binary_search(x).is_ok()).count() != 2 || nu.binary_search(&v).is_err() {
            continue;
        }
        // No triangle may flip over or collapse to a line.
        let ok = faces[u as usize].iter().filter(|f| !dead[**f as usize]).all(|f| {
            let t = tri[*f as usize];
            if t.contains(&v) {
                return true;
            }
            let old = m.normal(t);
            let new = m.normal(t.map(|x| if x == u { v } else { x }));
            let (lo, ln) = (dot(old, old).sqrt(), dot(new, new).sqrt());
            ln > 1e-7 && (lo < 1e-9 || dot(old, new) > 0.9 * lo * ln)
        });
        if !ok {
            continue;
        }
        for f in std::mem::take(&mut faces[u as usize]) {
            if dead[f as usize] {
                continue;
            }
            let t = &mut tri[f as usize];
            if t.contains(&v) {
                dead[f as usize] = true;
            } else {
                *t = t.map(|x| if x == u { v } else { x });
                faces[v as usize].push(f);
            }
        }
        let qu = q[u as usize];
        q[v as usize].add(&qu);
        stamp[u as usize] = u32::MAX;
        faces[v as usize].retain(|f| !dead[*f as usize]);
        stamp[v as usize] += 1;
        for w in around(v, &faces, &tri, &dead) {
            for (a, b) in [(v, w), (w, v)] {
                let (e, k) = cost(&q[a as usize], a, b);
                if !fixed[a as usize] && e <= lim {
                    heap.push(Reverse((key(k), a, b, stamp[a as usize], stamp[b as usize])));
                }
            }
        }
    }
    let kept: Vec<[u32; 3]> = tri.iter().zip(&dead).filter(|(_, d)| !**d).map(|(t, _)| *t).collect();
    compact(m, &kept)
}

/// The same mesh with only these triangles and the vertices they use.
fn compact(m: &Mesh, t: &[[u32; 3]]) -> Mesh {
    let mut map = vec![u32::MAX; m.v.len()];
    let mut o = Mesh::default();
    for t in t {
        o.t.push(t.map(|i| {
            if map[i as usize] == u32::MAX {
                map[i as usize] = o.v.len() as u32;
                o.v.push(m.v[i as usize]);
            }
            map[i as usize]
        }));
    }
    o
}

/// Ready to draw: a normal per corner, and the sharp edges as lines.
#[derive(Default)]
pub struct Drawn {
    pub v: Vec<P>,
    pub n: Vec<[i8; 2]>,
    pub t: Vec<[u32; 3]>,
    pub e: Vec<[u32; 2]>,
}

/// Octahedral normal in two bytes.
fn oct(n: P) -> [i8; 2] {
    let s = n[0].abs() + n[1].abs() + n[2].abs();
    if s < 1e-12 {
        return [0, 0];
    }
    let (mut x, mut y) = (n[0] / s, n[1] / s);
    if n[2] < 0.0 {
        (x, y) = ((1.0 - y.abs()) * x.signum(), (1.0 - x.abs()) * y.signum());
    }
    [(x * 127.0).round() as i8, (y * 127.0).round() as i8]
}

/// Keep the triangles marked in `seen`; shade smooth across anything gentler than 35°.
pub fn finish(m: &Mesh, seen: &[bool], lines: bool) -> Drawn {
    let cos = 35f64.to_radians().cos();
    let nn: Vec<P> = m.t.iter().map(|t| unit(m.normal(*t))).collect();
    let mut at: Vec<Vec<(u32, f64)>> = vec![vec![]; m.v.len()];
    for (k, t) in m.t.iter().enumerate() {
        for c in 0..3 {
            let p = m.v[t[c] as usize];
            let (a, b) = (unit(sub(m.v[t[(c + 1) % 3] as usize], p)), unit(sub(m.v[t[(c + 2) % 3] as usize], p)));
            at[t[c] as usize].push((k as u32, dot(a, b).clamp(-1.0, 1.0).acos()));
        }
    }
    let mut o = Drawn::default();
    let mut have: HashMap<(u32, [i8; 2]), u32> = HashMap::new();
    let mut any: HashMap<u32, u32> = HashMap::new();
    for (k, t) in m.t.iter().enumerate().filter(|(k, _)| seen[*k]) {
        o.t.push(t.map(|i| {
            let mut s = [0.0; 3];
            for (f, w) in &at[i as usize] {
                let g = nn[*f as usize];
                if dot(g, nn[k]) > cos {
                    for c in 0..3 {
                        s[c] += g[c] * w;
                    }
                }
            }
            let key = (i, oct(unit(s)));
            *have.entry(key).or_insert_with(|| {
                o.v.push(m.v[i as usize]);
                o.n.push(key.1);
                any.insert(i, o.v.len() as u32 - 1);
                o.v.len() as u32 - 1
            })
        }));
    }
    if lines {
        let mut side: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for (k, t) in m.t.iter().enumerate() {
            for c in 0..3 {
                let (a, b) = (t[c], t[(c + 1) % 3]);
                side.entry((a.min(b), a.max(b))).or_default().push(k as u32);
            }
        }
        for ((a, b), f) in side {
            if f.iter().any(|k| seen[*k as usize]) && (f.len() != 2 || dot(nn[f[0] as usize], nn[f[1] as usize]) < cos) {
                o.e.push([any[&a], any[&b]]);
            }
        }
        o.e.sort_unstable();
    }
    o
}
