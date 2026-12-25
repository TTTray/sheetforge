//! Turns a SolidCraft model of a plasma table into the file the Simulate tab draws.
//!
//!     cargo run --release -p machine-model -- "path/to/CrossFire_PRO_4x3.sc"
//!     cargo run --release -p machine-model -- "path/to/CrossFire_XR_4x8.sc"
//!     cargo run --release -p machine-model -- "path/to/Torchmate_4400_4x4.sc"
//!     cargo run --release -p machine-model -- "path/to/Torchmate_4800_4x8.sc"
//!
//! SolidCraft's command line exports every configuration with the axes in four places. The
//! design's joints say what carries and turns each part, and the exports must agree with that;
//! which configurations hold a part says which option shows it (see `torchmate.rs` for how those
//! designs differ). Then each different part is slimmed
//! down, triangles nobody can see from outside are dropped, and the rest is written to
//! `crates/sheetforge/assets/`.

mod glb;
mod joints;
mod mesh;
mod torchmate;

use glb::Xf;
use joints::{Joints, Turn};
use machine_model::*;
use mesh::{P, cross, dot, unit};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use torchmate::Torchmate;

/// A configuration to read: its name in the design, and what is on the table.
struct Row {
    name: &'static str,
    size: usize,
    torch: u8,
    opts: [bool; 2],
}

const fn row(name: &'static str, size: usize, torch: u8, opts: [bool; 2]) -> Row {
    Row { name, size, torch, opts }
}

/// A design this program knows.
struct Design {
    file: &'static str,
    sizes: &'static [&'static str],
    /// The first row has everything a table normally has.
    rows: &'static [Row],
    /// Travel of each size, inches (the design's x_max, y_max, z_max columns).
    travel: &'static [P],
    /// Parts at the torch tip: the machine torch, and the hand torch if there is one.
    tips: [&'static str; 2],
    /// Where the axes stand in the exports, mm: the reference pose, one a little further on (to
    /// measure by), and one near each end of the travel (to check by).
    poses: [P; 4],
    torchmate: Option<Torchmate>,
}

const DESIGNS: [Design; 4] = [
    Design {
        file: "crossfire-pro.bin",
        sizes: &["PRO", "PRO MAX"],
        // Options: laptop stand, cable tube.
        rows: &[
            row("Machine Torch (Duramax)", 0, DURAMAX, [false, true]),
            row("Hand Torch (Standard)", 0, HAND, [false, true]),
            row("Table Only (No Torch)", 0, NO_TORCH, [false, true]),
            row("Machine Torch + Laptop Stand", 0, DURAMAX, [true, true]),
            row("Hand Torch + Laptop Stand", 0, HAND, [true, true]),
            row("Compact (No Cable Tube)", 0, HAND, [false, false]),
            row("PRO MAX 4x4 - Machine Torch (Duramax)", 1, DURAMAX, [false, true]),
            row("PRO MAX 4x4 - Hand Torch", 1, HAND, [false, true]),
        ],
        travel: &[[48.0, 33.45, 2.75], [48.0, 48.5, 2.75]],
        tips: ["Duramax Shield", "Torch Drag Shield and Nozzle"],
        poses: [[600.0, 400.0, 20.0], [700.0, 470.0, 50.0], [1130.0, 810.0, 64.0], [15.0, 10.0, 5.0]],
        torchmate: None,
    },
    Design {
        file: "crossfire-xr.bin",
        sizes: &["XR"],
        // Options: touchscreen, torch guard.
        rows: &[
            row("Machine Torch (Duramax) - Standard", 0, DURAMAX, [true, true]),
            row("Machine Torch - Z Guard Removed", 0, DURAMAX, [true, false]),
            row("Machine Torch - No Touchscreen", 0, DURAMAX, [false, true]),
            row("Table Only (No Torch)", 0, NO_TORCH, [true, true]),
        ],
        travel: &[[48.0, 96.0, 4.0]],
        tips: ["Duramax Shield"; 2],
        poses: [[600.0, 400.0, 20.0], [700.0, 470.0, 50.0], [1130.0, 2250.0, 90.0], [15.0, 10.0, 5.0]],
        torchmate: None,
    },
    torchmate::T4400,
    torchmate::T4800,
];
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

/// Every configuration at every pose. SolidCraft takes most of its time and memory to open the
/// design, so it is opened once.
fn export(from: &Path, joints: &Joints, design: &Design, dir: &Path) -> Result<Vec<[glb::Glb; 4]>, String> {
    let file = |k: usize, p: usize| dir.join(format!("{}-{k}{p}.glb", design.file.trim_end_matches(".bin")));
    let mut steps = vec![];
    for (k, r) in design.rows.iter().enumerate() {
        if design.torchmate.is_none() {
            steps.push(serde_json::json!({"command": "config.activate", "params": {"row": r.name, "reply": "short"}}));
        }
        for (p, pose) in design.poses.iter().enumerate() {
            for (k, value) in pose.iter().enumerate() {
                steps.push(match design.torchmate {
                    Some(_) => serde_json::json!({"command": "parameters.change", "params": {"name": torchmate::PARAMS[k], "expression": format!("{value} mm")}}),
                    None => serde_json::json!({"command": "joint.drive", "params": {"joint": joints.axes[k], "value": value}}),
                });
            }
            steps.push(serde_json::json!({"command": "file.export", "params": {"path": file(k, p), "chord": CHORD}}));
        }
    }
    if !(0..design.rows.len()).all(|k| (0..4).all(|p| file(k, p).exists())) {
        let script = dir.join("export.json");
        std::fs::write(&script, serde_json::to_vec(&steps).map_err(fail)?).map_err(fail)?;
        let o = std::process::Command::new("solidcraft-cli").arg("run").arg(&script).arg("--in").arg(from).arg("--quiet").output().map_err(|e| format!("solidcraft-cli: {e}"))?;
        if !o.status.success() {
            return Err(format!("solidcraft-cli: {}", String::from_utf8_lossy(&o.stderr)));
        }
    }
    let load = |k: usize, p: usize| glb::read(&std::fs::read(file(k, p)).map_err(fail)?);
    (0..design.rows.len()).map(|k| Ok([load(k, 0)?, load(k, 1)?, load(k, 2)?, load(k, 3)?])).collect()
}

fn place(x: &Xf, p: P) -> P {
    [0, 1, 2].map(|r| x[r][0] * p[0] + x[r][1] * p[1] + x[r][2] * p[2] + x[r][3])
}

/// `b` · `a`⁻¹: what took a part from one placement to the other. (Placements are rigid, so the
/// inverse of the turn is its transpose.)
fn between(a: &Xf, b: &Xf) -> Xf {
    [0, 1, 2].map(|i| {
        let r = [0, 1, 2].map(|j| (0..3).map(|k| b[i][k] * a[j][k]).sum::<f64>());
        [r[0], r[1], r[2], b[i][3] - (0..3).map(|k| r[k] * a[k][3]).sum::<f64>()]
    })
}

/// What moves a part: the design's joints say how, its placements at the poses say about which
/// line, and have to agree. `sense` is which way each axis goes in the world.
fn group_of(path: &str, joints: &Joints, poses: &[P; 4], sense: P, at: [&Xf; 4]) -> Result<Group, String> {
    let how = joints.of(path)?;
    let far = |p: usize| [0, 1, 2].map(|k| (poses[p][k] - poses[0][k]) * sense[k]);
    let (near, moves) = (between(at[0], at[1]), how.moves);
    let tries: Vec<Group> = match &how.turn {
        None => vec![Group { moves, ..Default::default() }],
        Some(Turn::Spin { driver, rate }) => {
            // The line it turns about, from the turn between the first two poses.
            let r = &near;
            let t = [0, 1, 2].map(|k| r[k][3] - if moves[k] { far(1)[k] } else { 0.0 });
            let s = [r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]];
            let (mut dir, mut ang) = (unit(s), (dot(s, s).sqrt() / 2.0).atan2((r[0][0] + r[1][1] + r[2][2] - 1.0) / 2.0));
            if dir.iter().sum::<f64>() < 0.0 {
                (dir, ang) = (dir.map(|v| -v), -ang);
            }
            let (c, cot) = (cross(dir, t), 1.0 / (ang / 2.0).tan());
            let at = [0, 1, 2].map(|k| ((t[k] + cot * c[k]) / 2.0) as f32);
            let dir = dir.map(|v| v as f32);
            [*rate, -rate].map(|r| Group { moves, spin: Some(Spin { at, dir, rate: r as f32, driver: *driver as u8 }), ..Default::default() }).to_vec()
        }
        Some(Turn::Roll { driver, radius, lands, centre, dir }) => {
            // The joint holds the loop's middle with every axis at zero.
            let mut c = *centre;
            for k in 0..3 {
                c[k] += poses[0][k] * sense[k] * if k == *driver { 0.5 } else { moves[k] as u8 as f64 };
            }
            let roll = Roll { at: c.map(|v| v as f32), dir: dir.map(|v| v as f32), rate: (0.5 / radius) as f32, lands: (lands - poses[0][*driver]) as f32, driver: *driver as u8 };
            if sense[*driver] < 0.0 {
                return Err(format!("{path}: a chain on an axis that runs backwards isn't supported"));
            }
            vec![Group { moves, roll: Some(roll), ..Default::default() }]
        }
    };
    // How far a group is from where the exports have the part, mm at a hand's width from its middle.
    let off = |g: &Group| {
        [1, 2, 3].map(|p| {
            let (want, got) = (between(at[0], at[p]), g.moved(far(p)));
            let shift = |c: &[f64; 4], x: &Xf| (0..3).map(|k| c[k] * x[k][3]).sum::<f64>() + c[3];
            let turn = (0..3).flat_map(|i| (0..3).map(move |j| (i, j))).map(|(i, j)| (want[i][j] - got[i][j]).abs()).fold(0.0, f64::max) * 100.0;
            (0..3).map(|i| (shift(&want[i], at[0]) - shift(&got[i], at[0])).abs()).fold(turn, f64::max)
        })
    };
    let g = tries.into_iter().min_by(|a, b| off(a).into_iter().fold(0.0, f64::max).total_cmp(&off(b).into_iter().fold(0.0, f64::max))).unwrap();
    let o = off(&g);
    if o.iter().any(|o| *o > 0.1) { Err(format!("{path}: its joints put it {o:.2?} mm from where SolidCraft does ({g:?})")) } else { Ok(g) }
}

struct Part {
    path: String,
    mesh: usize,
    mat: [u8; 5],
    group: usize,
    xf: Xf,
    /// Bit per row of the design that shows it.
    rows: u32,
    size: usize,
}

impl Part {
    fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }
}

/// Torch bits and option bits of a part, from the rows that hold it (one bit each).
fn options(all: &[Row], held: u32, size: usize) -> (u8, [u8; 2]) {
    let has = |k: usize| held >> k & 1 != 0;
    let rows: Vec<(usize, &Row)> = all.iter().enumerate().filter(|(_, r)| r.size == size).collect();
    // Torches: compare rows with the same options, the ones that show the most torches first.
    let mut kinds: Vec<Vec<&(usize, &Row)>> = vec![];
    for r in &rows {
        match kinds.iter_mut().find(|k| k[0].1.opts == r.1.opts) {
            Some(k) => k.push(r),
            None => kinds.push(vec![r]),
        }
    }
    kinds.sort_by_key(|k| std::cmp::Reverse(k.len()));
    let torch = kinds.iter().find(|k| k.iter().any(|r| has(r.0))).map_or(0, |k| if k.iter().all(|r| has(r.0)) { DURAMAX | HAND | NO_TORCH } else { k.iter().filter(|r| has(r.0)).fold(0, |m, r| m | r.1.torch) });
    // Options: compare rows that differ in nothing else.
    let opts = [0, 1].map(|o| {
        let mut m = 0;
        for (a, off) in rows.iter().filter(|(_, r)| !r.opts[o]) {
            for (b, _) in rows.iter().filter(|(_, r)| r.opts[o] && r.opts[1 - o] == off.opts[1 - o] && r.torch == off.torch) {
                m |= if has(*a) { OFF } else { 0 } | if has(*b) { ON } else { 0 };
            }
        }
        if m == 0 { OFF | ON } else { m }
    });
    (torch, opts)
}

/// Mark the triangles (per mesh) and the parts that show from outside, seen from many directions.
fn cull(parts: &[Part], opts: &[(u8, [u8; 2])], groups: &[Group], meshes: &[mesh::Mesh]) -> (Vec<Vec<bool>>, Vec<bool>) {
    const VIEWS: usize = 96;
    const RES: usize = 2600;
    // What moves together hides only what moves with it. (The links of a chain go by themselves.)
    let class = |p: &Part| ((groups[p.group].moves, groups[p.group].roll.is_some()), p.size);
    let mut jobs: Vec<(([bool; 3], bool), usize)> = parts.iter().map(class).collect();
    jobs.sort_unstable();
    jobs.dedup();
    let seen: Vec<Mutex<Vec<bool>>> = meshes.iter().map(|m| Mutex::new(vec![false; m.t.len()])).collect();
    let shown = Mutex::new(vec![false; parts.len()]);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(1, 8);
    spread(jobs.len() * VIEWS, threads, |job| {
        let (kind, view) = (jobs[job / VIEWS], job % VIEWS);
        // Directions spread evenly over the sphere, from straight above to a little below level.
        let z = 1.0 - 1.5 * (view as f64 + 0.5) / VIEWS as f64;
        let a = view as f64 * 2.399963 + job as f64 * 0.01;
        let s = (1.0 - z * z).sqrt();
        let d: P = [s * a.cos(), s * a.sin(), z];
        let r = unit(if z > 0.999 { [1.0, 0.0, 0.0] } else { cross([0.0, 0.0, 1.0], d) });
        let u = cross(d, r);
        let mine: Vec<usize> = (0..parts.len()).filter(|k| class(&parts[*k]) == kind).collect();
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
            o.0 & 7 == 7 && o.1 == [OFF | ON; 2]
        };
        let mut base: Buf = (vec![f32::MIN; RES * RES], vec![(u32::MAX, 0); RES * RES]);
        (0..mine.len()).filter(|i| full(mine[*i])).for_each(|i| draw(&mut base, i));
        note(&base, None);
        let mut sets: BTreeMap<(u8, [u8; 2]), Vec<usize>> = BTreeMap::new();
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
    let from = args.next().ok_or("usage: machine-model <design.sc> [out.bin]")?;
    let mut joints = Joints::read(&from)?;
    let known = |d: &&Design| match &d.torchmate {
        Some(t) => joints.param("OverallL") == Some(t.length),
        None => d.rows.iter().all(|r| joints.rows().contains(&r.name)),
    };
    let design = DESIGNS.iter().find(known).ok_or("this isn't a design of a table I know")?;
    if design.torchmate.is_some() {
        joints.axes = torchmate::AXES;
    }
    let out = args.next().unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../sheetforge/assets").join(design.file));
    // MODEL_EXPORTS keeps SolidCraft's exports in a folder, to try other settings without redoing them.
    let keep = std::env::var_os("MODEL_EXPORTS").map(PathBuf::from);
    let dir = keep.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("machine-model-{}", std::process::id())));
    std::fs::create_dir_all(&dir).map_err(fail)?;
    println!("exporting {} configurations…", design.rows.len());
    let read = export(&from, &joints, design, &dir);
    if keep.is_none() {
        std::fs::remove_dir_all(&dir).ok();
    }
    let read = read?;

    // Collect the different meshes, groups and parts over all configurations.
    let mut raw: Vec<mesh::Mesh> = vec![];
    let mut mesh_at: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut shapes: torchmate::Shapes = HashMap::new();
    let mut groups: Vec<Group> = vec![];
    let mut parts: Vec<Part> = vec![];
    let mut part_at: HashMap<(usize, usize, [u8; 5], usize, [[i64; 4]; 3]), usize> = HashMap::new();
    // Which way each axis goes in the world, from the torch: Z counts up on one table, down on another.
    let [a, b, ..] = &read[0];
    let tip = |g: &glb::Glb| g.placed.iter().find(|p| p.path.ends_with(design.tips[0])).map(|p| p.xf).ok_or("no torch in the first configuration");
    let d = between(&tip(a)?, &tip(b)?);
    let sense: P = [0, 1, 2].map(|k| (d[k][3] / (design.poses[1][k] - design.poses[0][k])).round());
    if sense.iter().any(|s| s.abs() != 1.0) {
        return Err(format!("the torch doesn't follow the axes: {d:?}"));
    }
    println!("axes run {sense:?}");
    for (row, [a, b, c, d]) in read.into_iter().enumerate() {
        if [&b, &c, &d].iter().any(|g| g.placed.len() != a.placed.len()) {
            return Err("the poses hold different parts".into());
        }
        // Each mesh of the export: which of ours it is, and how far from where ours was drawn.
        let ids: Vec<Vec<(usize, P)>> = a
            .meshes
            .iter()
            .map(|m| {
                m.iter()
                    .map(|p| {
                        if design.torchmate.is_some() {
                            return torchmate::find(&mut raw, &mut shapes, p);
                        }
                        let mut key: Vec<u8> = p.pos.iter().flatten().flat_map(|c| ((c * 100.0).round() as i32).to_le_bytes()).collect();
                        key.extend(p.tri.iter().flatten().flat_map(|i| i.to_le_bytes()));
                        let k = *mesh_at.entry(key).or_insert_with(|| {
                            raw.push(mesh::weld(&p.pos, &p.tri));
                            raw.len() - 1
                        });
                        (k, [0.0; 3])
                    })
                    .collect()
            })
            .collect();
        for (((pa, pb), pc), pd) in a.placed.iter().zip(&b.placed).zip(&c.placed).zip(&d.placed) {
            if [pb, pc, pd].iter().any(|p| p.path != pa.path) {
                return Err(format!("{} is missing from a pose", pa.path));
            }
            if design.torchmate.is_some() && torchmate::left_out(&pa.path) {
                continue;
            }
            // A Torchmate's bellows, chains and hoses are drawn anew for every position.
            let odd = match &design.torchmate {
                Some(t) => t.special(&pa.path, &design.poses, [&a, &b, &c, &d])?,
                None => None,
            };
            let (g, mesh, xf) = match odd {
                Some(o) => o,
                None => (group_of(&pa.path, &joints, &design.poses, sense, [&pa.xf, &pb.xf, &pc.xf, &pd.xf])?, pa.mesh, pa.xf),
            };
            let near = |x: &[f32; 3], y: &[f32; 3], e: f32| (0..3).all(|k| (x[k] - y[k]).abs() < e);
            let same = |h: &Group| {
                h.moves == g.moves
                    && h.roll == g.roll
                    && h.stretch == g.stretch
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
            for (pi, prim) in a.meshes[mesh].iter().enumerate() {
                let (id, from) = ids[mesh][pi];
                let mut xf = xf;
                let at = place(&xf, from);
                (0..3).for_each(|k| xf[k][3] = at[k]);
                let key = (design.rows[row].size, id, prim.mat, gi, xf.map(|r| r.map(|v| (v * 50.0).round() as i64)));
                let k = *part_at.entry(key).or_insert_with(|| {
                    parts.push(Part { path: pa.path.clone(), mesh: id, mat: prim.mat, group: gi, xf, rows: 0, size: design.rows[row].size });
                    parts.len() - 1
                });
                parts[k].rows |= 1 << row;
            }
        }
    }
    if groups.len() > 256 {
        return Err(format!("{} groups of parts, and the file has room for 256", groups.len()));
    }
    println!("{} parts, {} different, {} triangles", parts.len(), raw.len(), raw.iter().map(|m| m.t.len()).sum::<usize>());

    // Options. The PRO MAX has fewer configurations: a part it shares by name follows the PRO.
    let mut opts: Vec<(u8, [u8; 2])> = parts.iter().map(|p| if design.torchmate.is_some() { torchmate::options(&p.path) } else { options(design.rows, p.rows, p.size) }).collect();
    let mut by_name: HashMap<&str, (u8, u8)> = HashMap::new();
    for (p, o) in parts.iter().zip(&opts).filter(|(p, _)| p.size == 0) {
        let e = by_name.entry(p.name()).or_default();
        *e = (e.0 | o.0, e.1 | o.1[1]);
    }
    for (p, o) in parts.iter().zip(&mut opts) {
        if p.size > 0 {
            let n = by_name.get(p.name()).copied().unwrap_or((7, OFF | ON));
            // The torch bits must agree with where it was seen.
            *o = (if n.0 & 3 == o.0 & 3 { n.0 } else { o.0 }, [OFF | ON, n.1]);
        }
        if o.0 & DURAMAX != 0 && design.torchmate.is_none() && !p.name().starts_with("Duramax") {
            o.0 |= OTHER_TORCH;
        }
    }

    // Measurements the app needs to line the table up with the job.
    let bounds = |size: usize, pick: &dyn Fn(&str) -> bool| -> Result<(P, P), String> {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for p in parts.iter().filter(|p| p.size == size && pick(p.name())) {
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
    let mut sizes = vec![Size::default(); design.sizes.len()];
    for (k, s) in sizes.iter_mut().enumerate() {
        let tip = |n: &str| bounds(k, &|m| m == n).map(|(lo, hi)| [(lo[0] + hi[0]) as f32 * 0.5, (lo[1] + hi[1]) as f32 * 0.5, lo[2] as f32]);
        let pan = bounds(k, &|m| m == "Water pan" || m.contains("Water Table") && ["Half", "Tray"].iter().any(|e| m.ends_with(e)))?;
        *s = Size {
            travel: design.travel[k].map(|v| (v * 25.4) as f32),
            slat_top: bounds(k, &|m| m == "Slat" || m == "PRO MAX Slat")?.1[2] as f32,
            pan: [pan.0.map(|v| v as f32), pan.1.map(|v| v as f32)],
            tip: [tip(design.tips[0])?, tip(design.tips[1])?],
        };
        println!("{}: {s:?}", design.sizes[k]);
    }

    let slim = spread(raw.len(), 8, |k| mesh::simplify(&raw[k], SLIM.min(raw[k].size() * 0.01)));
    println!("slimmed to {} triangles", slim.iter().map(|m| m.t.len()).sum::<usize>());
    let (seen, shown) = cull(&parts, &opts, &groups, &slim);
    // (Counted from the start of the travel, which is zero on the CrossFires.)
    let start = design.torchmate.as_ref().map_or([0.0; 3], |t| t.start);
    let mut model = Model { sizes, pose: [0, 1, 2].map(|k| (design.poses[0][k] - start[k]) as f32), groups, ..Default::default() };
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
            let i = Instance { mesh: m, mat: p.mat, group: p.group as u8, sizes: 1 << p.size, torch: o.0, opts: o.1, xf: p.xf.map(|r| r.map(|v| v as f32)) };
            // The same part on both sizes is stored once.
            match model.parts.iter_mut().find(|q| Instance { sizes: 0, ..**q } == Instance { sizes: 0, ..i }) {
                Some(q) => q.sizes |= i.sizes,
                None => model.parts.push(i),
            }
        }
    }
    let usual = design.rows[0].opts.map(|on| if on { ON } else { OFF });
    for (k, n) in design.sizes.iter().enumerate() {
        let v: Vec<&Instance> = model.parts.iter().filter(|p| p.sizes >> k & 1 != 0 && p.torch & DURAMAX != 0 && (0..2).all(|o| p.opts[o] & usual[o] != 0)).collect();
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
