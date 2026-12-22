//! Turns the SolidCraft model of the plasma table into the file the Simulate tab draws.
//!
//!     cargo run --release -p machine-model -- "path/to/CrossFire_PRO_4x3.sc"
//!
//! SolidCraft's command line exports every configuration twice, with the axes in two places. What
//! moved how far says which axis carries a part; which configurations hold it says which option
//! shows it. Then each different part is slimmed down, triangles nobody can see from outside are
//! dropped, and the rest is written to `crates/sheetforge/assets/table.bin`.

mod glb;
mod mesh;

use glb::Xf;
use machine_model::*;
use mesh::{P, cross, dot, sub, unit};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Configurations read from the design: row name, size, torch, laptop stand, cable tube.
const ROWS: [(&str, usize, u8, bool, bool); 8] = [
    ("Machine Torch (Duramax)", 0, DURAMAX, false, true),
    ("Hand Torch (Standard)", 0, HAND, false, true),
    ("Table Only (No Torch)", 0, NO_TORCH, false, true),
    ("Machine Torch + Laptop Stand", 0, DURAMAX, true, true),
    ("Hand Torch + Laptop Stand", 0, HAND, true, true),
    ("Compact (No Cable Tube)", 0, HAND, false, false),
    ("PRO MAX 4x4 - Machine Torch (Duramax)", 1, DURAMAX, false, true),
    ("PRO MAX 4x4 - Hand Torch", 1, HAND, false, true),
];
/// Travel of each size, inches (the design's x_max, y_max, z_max columns).
const TRAVEL: [[f32; 3]; 2] = [[48.0, 33.45, 2.75], [48.0, 48.5, 2.75]];
/// Where the axes stand in the two exports, mm.
const POSE: P = [600.0, 400.0, 20.0];
const MOVE: P = [100.0, 70.0, 30.0];
/// Lead screw travel per turn, mm.
const LEAD: f64 = 12.7;
/// How closely SolidCraft follows curves, and how far slimming may move a surface, mm.
const CHORD: f64 = 0.2;
const SLIM: f64 = 0.15;
/// Smaller parts than this get no edge lines (they would only be dark blots), mm.
const LINES_FROM: f64 = 24.0;

fn fail(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Run `f` on every index below `n`, on a few threads.
fn spread<T: Send>(n: usize, threads: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new((0..n).map(|_| None).collect::<Vec<Option<T>>>());
    std::thread::scope(|s| {
        for _ in 0..threads.min(n) {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= n {
                        break;
                    }
                    let r = f(k);
                    out.lock().unwrap()[k] = Some(r);
                }
            });
        }
    });
    out.into_inner().unwrap().into_iter().flatten().collect()
}

fn export(design: &Path, dir: &Path, k: usize) -> Result<[glb::Glb; 2], String> {
    let mut steps = vec![serde_json::json!({"command": "config.activate", "params": {"row": ROWS[k].0, "reply": "short"}})];
    let files = [dir.join(format!("{k}a.glb")), dir.join(format!("{k}b.glb"))];
    for (f, on) in files.iter().zip([0.0, 1.0]) {
        for (a, j) in ["X Axis", "Y Axis", "Z Axis"].iter().enumerate() {
            steps.push(serde_json::json!({"command": "joint.drive", "params": {"joint": j, "value": POSE[a] + on * MOVE[a]}}));
        }
        steps.push(serde_json::json!({"command": "file.export", "params": {"path": f, "chord": CHORD}}));
    }
    let load = |f: &PathBuf| glb::read(&std::fs::read(f).map_err(fail)?);
    if files.iter().all(|f| f.exists()) {
        return Ok([load(&files[0])?, load(&files[1])?]);
    }
    let script = dir.join(format!("{k}.json"));
    std::fs::write(&script, serde_json::to_vec(&steps).map_err(fail)?).map_err(fail)?;
    let o = std::process::Command::new("solidcraft-cli").arg("run").arg(&script).arg("--in").arg(design).arg("--quiet").output().map_err(|e| format!("solidcraft-cli: {e}"))?;
    if !o.status.success() {
        return Err(format!("{}: {}", ROWS[k].0, String::from_utf8_lossy(&o.stderr)));
    }
    Ok([load(&files[0])?, load(&files[1])?])
}

fn place(x: &Xf, p: P) -> P {
    [0, 1, 2].map(|r| x[r][0] * p[0] + x[r][1] * p[1] + x[r][2] * p[2] + x[r][3])
}

/// What carries a part, from its placement at the two poses.
fn group_of(path: &str, a: &Xf, b: &Xf) -> Result<Group, String> {
    // d = b · a⁻¹ (placements are rigid, so the inverse of the turn is its transpose).
    let r: [[f64; 3]; 3] = [0, 1, 2].map(|i| [0, 1, 2].map(|j| (0..3).map(|k| b[i][k] * a[j][k]).sum()));
    let t: P = [0, 1, 2].map(|i| b[i][3] - (0..3).map(|k| r[i][k] * a[k][3]).sum::<f64>());
    let trace = r[0][0] + r[1][1] + r[2][2];
    if trace > 3.0 - 1e-5 {
        let moves = [0, 1, 2].map(|k| (t[k] - MOVE[k]).abs() < 0.05);
        if (0..3).any(|k| !moves[k] && t[k].abs() > 0.05) {
            return Err(format!("{path}: moved by {t:?}, not with an axis"));
        }
        return Ok(Group { moves, spin: None });
    }
    let on_gantry = path.starts_with("Gantry");
    let t = if on_gantry { sub(t, [0.0, MOVE[1], 0.0]) } else { t };
    let s = [r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]];
    let mut dir = unit(s);
    let mut ang = (dot(s, s).sqrt() / 2.0).atan2((trace - 1.0) / 2.0);
    if dir.iter().sum::<f64>() < 0.0 {
        dir = dir.map(|v| -v);
        ang = -ang;
    }
    let c = cross(dir, t);
    let cot = 1.0 / (ang / 2.0).tan();
    let at = [0, 1, 2].map(|k| ((t[k] + cot * c[k]) / 2.0) as f32);
    let driver = if on_gantry { 0 } else { 1 };
    let turn = MOVE[driver] / LEAD * std::f64::consts::TAU;
    let off = |s: f64| ((s * turn - ang + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI).abs();
    let sign = if off(1.0) < off(-1.0) { 1.0 } else { -1.0 };
    if off(sign) > 0.02 {
        return Err(format!("{path}: turned {:.1}°, not one turn per {LEAD} mm ({a:?} → {b:?})", ang.to_degrees()));
    }
    Ok(Group { moves: [false, on_gantry, false], spin: Some(Spin { at, dir: dir.map(|v| v as f32), rate: (sign * std::f64::consts::TAU / LEAD) as f32, driver: driver as u8 }) })
}

struct Part {
    name: String,
    mesh: usize,
    mat: [u8; 5],
    group: usize,
    xf: Xf,
    /// Bit per row of `ROWS` that shows it.
    rows: u32,
    size: usize,
}

/// (torch, laptop, tube) bits for a part of the PRO, from the rows that hold it.
fn options(rows: u32) -> (u8, u8, u8) {
    let has = |k: usize| rows >> k & 1 != 0;
    let mut torch = 0;
    for k in 0..3 {
        if has(k) {
            torch |= ROWS[k].2;
        }
    }
    if torch == 0 {
        // Only with the laptop stand, or only without the cable tube.
        torch = if has(3) == has(4) { DURAMAX | HAND | NO_TORCH } else if has(3) { DURAMAX } else { HAND };
    }
    let pick = |pairs: &[(usize, usize)]| {
        let m = pairs.iter().fold(0, |m, (off, on)| m | if has(*off) { OFF } else { 0 } | if has(*on) { ON } else { 0 });
        if m == 0 { OFF | ON } else { m }
    };
    (torch, pick(&[(0, 3), (1, 4)]), pick(&[(5, 1)]))
}

/// Mark the triangles (per mesh) and the parts that show from outside, seen from many directions.
fn cull(parts: &[Part], opts: &[(u8, u8, u8)], groups: &[Group], meshes: &[mesh::Mesh]) -> (Vec<Vec<bool>>, Vec<bool>) {
    const VIEWS: usize = 96;
    const RES: usize = 2600;
    let mut jobs: Vec<([bool; 3], usize)> = parts.iter().map(|p| (groups[p.group].moves, p.size)).collect();
    jobs.sort_unstable();
    jobs.dedup();
    let seen: Vec<Mutex<Vec<bool>>> = meshes.iter().map(|m| Mutex::new(vec![false; m.t.len()])).collect();
    let shown = Mutex::new(vec![false; parts.len()]);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(1, 8);
    spread(jobs.len() * VIEWS, threads, |job| {
        let ((moves, size), view) = (jobs[job / VIEWS], job % VIEWS);
        // Directions spread evenly over the sphere, from straight above to a little below level.
        let z = 1.0 - 1.5 * (view as f64 + 0.5) / VIEWS as f64;
        let a = view as f64 * 2.399963 + job as f64 * 0.01;
        let s = (1.0 - z * z).sqrt();
        let d: P = [s * a.cos(), s * a.sin(), z];
        let r = unit(if z > 0.999 { [1.0, 0.0, 0.0] } else { cross([0.0, 0.0, 1.0], d) });
        let u = cross(d, r);
        let mine: Vec<usize> = (0..parts.len()).filter(|k| groups[parts[*k].group].moves == moves && parts[*k].size == size).collect();
        let pts: Vec<Vec<P>> = mine.iter().map(|k| meshes[parts[*k].mesh].v.iter().map(|p| place(&parts[*k].xf, *p)).map(|w| [dot(w, r), dot(w, u), dot(w, d)]).collect()).collect();
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in pts.iter().flatten() {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let k = (RES - 2) as f64 / (hi[0] - lo[0]).max(hi[1] - lo[1]);
        type Buf = (Vec<f32>, Vec<(u32, u32)>);
        let draw = |b: &mut Buf, i: usize| {
            for (ti, t) in meshes[parts[mine[i]].mesh].t.iter().enumerate() {
                let q = t.map(|v| {
                    let p = pts[i][v as usize];
                    [(p[0] - lo[0]) * k + 0.5, (p[1] - lo[1]) * k + 0.5, p[2]]
                });
                let area = (q[1][0] - q[0][0]) * (q[2][1] - q[0][1]) - (q[1][1] - q[0][1]) * (q[2][0] - q[0][0]);
                if area <= 1e-9 {
                    continue;
                }
                let span = |c: usize| (q.iter().map(|p| p[c]).fold(f64::MAX, f64::min).ceil().max(0.0) as usize, (q.iter().map(|p| p[c]).fold(0.0, f64::max).floor() as usize).min(RES - 1));
                let ((x0, x1), (y0, y1)) = (span(0), span(1));
                for y in y0..=y1.min(RES - 1) {
                    for x in x0..=x1 {
                        let e = |a: [f64; 3], b: [f64; 3]| (b[0] - a[0]) * (y as f64 - a[1]) - (b[1] - a[1]) * (x as f64 - a[0]);
                        let (w0, w1, w2) = (e(q[1], q[2]), e(q[2], q[0]), e(q[0], q[1]));
                        if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                            let z = ((w0 * q[0][2] + w1 * q[1][2] + w2 * q[2][2]) / area) as f32;
                            let c = y * RES + x;
                            if z > b.0[c] {
                                b.0[c] = z;
                                b.1[c] = (i as u32, ti as u32);
                            }
                        }
                    }
                }
            }
        };
        let note = |b: &Buf, only: Option<&HashSet<u32>>| {
            let hit: HashSet<(u32, u32)> = b.1.iter().filter(|(i, _)| *i != u32::MAX && only.is_none_or(|o| o.contains(i))).copied().collect();
            for (i, t) in hit {
                shown.lock().unwrap()[mine[i as usize]] = true;
                seen[parts[mine[i as usize]].mesh].lock().unwrap()[t as usize] = true;
            }
        };
        // Parts that are always there may hide others; optional ones only hide their own set.
        let full = |k: usize| {
            let o = opts[k];
            o.0 & 7 == 7 && o.1 == 3 && o.2 == 3
        };
        let mut base: Buf = (vec![f32::MIN; RES * RES], vec![(u32::MAX, 0); RES * RES]);
        (0..mine.len()).filter(|i| full(mine[*i])).for_each(|i| draw(&mut base, i));
        note(&base, None);
        let mut sets: BTreeMap<(u8, u8, u8), Vec<usize>> = BTreeMap::new();
        (0..mine.len()).filter(|i| !full(mine[*i])).for_each(|i| sets.entry(opts[mine[i]]).or_default().push(i));
        for v in sets.values() {
            let mut b = base.clone();
            v.iter().for_each(|i| draw(&mut b, *i));
            note(&b, Some(&v.iter().map(|i| *i as u32).collect()));
        }
    });
    // Tiny triangles can fall between the pixels: keep the neighbours of what was seen.
    let seen = seen
        .into_iter()
        .zip(meshes)
        .map(|(s, m)| {
            let s = s.into_inner().unwrap();
            let near: HashSet<u32> = m.t.iter().zip(&s).filter(|(_, s)| **s).flat_map(|(t, _)| *t).collect();
            m.t.iter().zip(&s).map(|(t, s)| *s || t.iter().filter(|v| near.contains(v)).count() >= 2).collect()
        })
        .collect();
    (seen, shown.into_inner().unwrap())
}

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let design = args.next().ok_or("usage: machine-model <design.sc> [table.bin]")?;
    let out = args.next().unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../sheetforge/assets/table.bin"));
    // MODEL_EXPORTS keeps SolidCraft's exports in a folder, to try other settings without redoing them.
    let keep = std::env::var_os("MODEL_EXPORTS").map(PathBuf::from);
    let dir = keep.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("machine-model-{}", std::process::id())));
    std::fs::create_dir_all(&dir).map_err(fail)?;
    println!("exporting {} configurations…", ROWS.len());
    let read = spread(ROWS.len(), 3, |k| export(&design, &dir, k));
    if keep.is_none() {
        std::fs::remove_dir_all(&dir).ok();
    }

    // Collect the different meshes, groups and parts over all configurations.
    let mut raw: Vec<mesh::Mesh> = vec![];
    let mut mesh_at: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut groups: Vec<Group> = vec![];
    let mut parts: Vec<Part> = vec![];
    let mut part_at: HashMap<(usize, usize, [u8; 5], usize, [[i64; 4]; 3]), usize> = HashMap::new();
    for (row, g) in read.into_iter().enumerate() {
        let [a, b] = g?;
        if a.placed.len() != b.placed.len() {
            return Err("the two poses hold different parts".into());
        }
        let ids: Vec<Vec<usize>> = a
            .meshes
            .iter()
            .map(|m| {
                m.iter()
                    .map(|p| {
                        let mut key: Vec<u8> = p.pos.iter().flatten().flat_map(|c| ((c * 100.0).round() as i32).to_le_bytes()).collect();
                        key.extend(p.tri.iter().flatten().flat_map(|i| i.to_le_bytes()));
                        *mesh_at.entry(key).or_insert_with(|| {
                            raw.push(mesh::weld(&p.pos, &p.tri));
                            raw.len() - 1
                        })
                    })
                    .collect()
            })
            .collect();
        for (pa, pb) in a.placed.iter().zip(&b.placed) {
            if pa.path != pb.path {
                return Err(format!("{} is missing from the second pose", pa.path));
            }
            let g = group_of(&pa.path, &pa.xf, &pb.xf)?;
            let near = |x: &[f32; 3], y: &[f32; 3], e: f32| (0..3).all(|k| (x[k] - y[k]).abs() < e);
            let same = |h: &Group| {
                h.moves == g.moves
                    && match (&h.spin, &g.spin) {
                        (None, None) => true,
                        (Some(a), Some(b)) => near(&a.dir, &b.dir, 1e-3) && a.driver == b.driver && near(&a.at, &b.at, 0.2),
                        _ => false,
                    }
            };
            let gi = groups.iter().position(same).unwrap_or_else(|| {
                groups.push(g);
                groups.len() - 1
            });
            let name = pa.path.rsplit('/').next().unwrap_or("").to_string();
            for (pi, prim) in a.meshes[pa.mesh].iter().enumerate() {
                let key = (ROWS[row].1, ids[pa.mesh][pi], prim.mat, gi, pa.xf.map(|r| r.map(|v| (v * 50.0).round() as i64)));
                let k = *part_at.entry(key).or_insert_with(|| {
                    parts.push(Part { name: name.clone(), mesh: ids[pa.mesh][pi], mat: prim.mat, group: gi, xf: pa.xf, rows: 0, size: ROWS[row].1 });
                    parts.len() - 1
                });
                parts[k].rows |= 1 << row;
            }
        }
    }
    println!("{} parts, {} different, {} triangles", parts.len(), raw.len(), raw.iter().map(|m| m.t.len()).sum::<usize>());

    // Options. The PRO MAX has fewer configurations: a part it shares by name follows the PRO.
    let mut by_name: HashMap<String, (u8, u8)> = HashMap::new();
    let mut opts: Vec<(u8, u8, u8)> = parts.iter().map(|p| if p.size == 0 { options(p.rows) } else { (0, 3, 3) }).collect();
    for (p, o) in parts.iter().zip(&opts).filter(|(p, _)| p.size == 0) {
        let e = by_name.entry(p.name.clone()).or_default();
        *e = (e.0 | o.0, e.1 | o.2);
    }
    for (p, o) in parts.iter().zip(&mut opts) {
        if p.size == 1 {
            let (d, h) = (p.rows >> 6 & 1 != 0, p.rows >> 7 & 1 != 0);
            let t = if d && h { 7 } else if d { DURAMAX } else { HAND };
            let n = by_name.get(&p.name).copied().unwrap_or((7, 3));
            // The torch bits must agree with where it was seen.
            *o = (if n.0 & 3 == t & 3 { n.0 } else { t }, 3, n.1);
        }
        if o.0 & DURAMAX != 0 && !p.name.starts_with("Duramax") {
            o.0 |= OTHER_TORCH;
        }
    }

    // Measurements the app needs to line the table up with the job.
    let bounds = |size: usize, pick: &dyn Fn(&str) -> bool| -> Result<(P, P), String> {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for p in parts.iter().filter(|p| p.size == size && pick(&p.name)) {
            for q in &raw[p.mesh].v {
                let w = place(&p.xf, *q);
                for k in 0..3 {
                    lo[k] = lo[k].min(w[k]);
                    hi[k] = hi[k].max(w[k]);
                }
            }
        }
        if lo[0] > hi[0] { Err("a part this program looks for by name is missing".into()) } else { Ok((lo, hi)) }
    };
    let mut sizes = [Size::default(); 2];
    for (k, s) in sizes.iter_mut().enumerate() {
        let tip = |n: &str| bounds(k, &|m| m == n).map(|(lo, hi)| [(lo[0] + hi[0]) as f32 * 0.5, (lo[1] + hi[1]) as f32 * 0.5, lo[2] as f32]);
        let pan = bounds(k, &|m| m.ends_with("Water Table Half"))?;
        *s = Size {
            travel: TRAVEL[k].map(|v| v * 25.4),
            slat_top: bounds(k, &|m| m == "Slat" || m == "PRO MAX Slat")?.1[2] as f32,
            pan: [pan.0.map(|v| v as f32), pan.1.map(|v| v as f32)],
            tip: [tip("Duramax Shield")?, tip("Torch Drag Shield and Nozzle")?],
        };
        println!("size {k}: {s:?}");
    }

    let slim = spread(raw.len(), 8, |k| mesh::simplify(&raw[k], SLIM.min(raw[k].size() * 0.01)));
    println!("slimmed to {} triangles", slim.iter().map(|m| m.t.len()).sum::<usize>());
    let (seen, shown) = cull(&parts, &opts, &groups, &slim);
    let mut model = Model { sizes, pose: POSE.map(|v| v as f32), groups, ..Default::default() };
    let mut new_id = vec![None; slim.len()];
    for (k, (m, s)) in slim.iter().zip(&seen).enumerate() {
        let d = mesh::finish(m, s, m.size() >= LINES_FROM);
        if d.t.is_empty() {
            continue;
        }
        let (lo, _) = m.bounds();
        let step = (m.size() / 65535.0).max(0.01);
        new_id[k] = Some(model.meshes.len() as u32);
        model.meshes.push(Mesh {
            lo: lo.map(|v| v as f32),
            step: step as f32,
            pos: d.v.iter().map(|p| [0, 1, 2].map(|c| ((p[c] - lo[c]) / step).round().clamp(0.0, 65535.0) as u16)).collect(),
            normal: d.n,
            tri: d.t,
            edge: d.e,
        });
    }
    for ((p, o), _) in parts.iter().zip(&opts).zip(&shown).filter(|(_, s)| **s) {
        if let Some(m) = new_id[p.mesh] {
            let i = Instance { mesh: m, mat: p.mat, group: p.group as u8, sizes: 1 << p.size, torch: o.0, laptop: o.1, tube: o.2, xf: p.xf.map(|r| r.map(|v| v as f32)) };
            // The same part on both sizes is stored once.
            match model.parts.iter_mut().find(|q| Instance { sizes: 0, ..**q } == Instance { sizes: 0, ..i }) {
                Some(q) => q.sizes |= i.sizes,
                None => model.parts.push(i),
            }
        }
    }
    for (n, sz) in [("PRO", PRO), ("PRO MAX", PRO_MAX)] {
        let v: Vec<&Instance> = model.parts.iter().filter(|p| p.sizes & sz != 0 && p.torch & DURAMAX != 0 && p.laptop & OFF != 0 && p.tube & ON != 0).collect();
        println!(
            "{n} with the machine torch: {} parts, {} triangles, {} edge lines",
            v.len(),
            v.iter().map(|p| model.meshes[p.mesh as usize].tri.len()).sum::<usize>(),
            v.iter().map(|p| model.meshes[p.mesh as usize].edge.len()).sum::<usize>()
        );
    }
    let b = model.to_bytes();
    if Model::from_bytes(&b)? != model {
        return Err("the file doesn't read back the same".into());
    }
    std::fs::create_dir_all(out.parent().unwrap()).map_err(fail)?;
    std::fs::write(&out, &b).map_err(fail)?;
    println!("{} groups, {} different parts kept → {} ({} KB)", model.groups.len(), model.meshes.len(), out.display(), b.len() / 1024);
    Ok(())
}
