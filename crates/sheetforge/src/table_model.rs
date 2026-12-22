//! The detailed CrossFire PRO / PRO MAX model: loading it, choosing its parts and lining it up
//! with the job. Made from the SolidCraft design by the `machine-model` crate.

use crate::gl3d::{M4, Table};
use machine_model::{DURAMAX, HAND, Model, NO_TORCH, OFF, ON, OTHER_TORCH, PRO, PRO_MAX};
use sheetforge_core::library::{Machine, TableModel, TorchModel};
use sheetforge_core::sim::{V3, v3};
use std::sync::OnceLock;

/// The model, unpacked the first time it is needed.
pub fn model() -> &'static Model {
    static M: OnceLock<Model> = OnceLock::new();
    M.get_or_init(|| Model::from_bytes(include_bytes!("../assets/table.bin")).unwrap_or_default())
}

/// The model placed for one torch position.
pub struct Placed {
    pub table: Table,
    /// Water surface: two corners.
    pub water: [V3; 2],
    /// Height of the shop floor.
    pub floor: f64,
}

/// Does this machine use the detailed model?
pub fn fits(m: &Machine) -> Option<TableModel> {
    m.table_model().filter(|_| m.twin.detailed && !model().parts.is_empty())
}

/// Stand the table so that the job's zero is the front left of the cutting area and the slat
/// tops are z = 0, then drive its axes until the torch tip is at `tip`.
pub fn place(m: &Machine, tip: V3, moving: bool) -> Option<Placed> {
    let which = fits(m)?;
    let md = model();
    let k = (which == TableModel::CrossFireProMax) as usize;
    let s = &md.sizes[k];
    let f = |v: [f32; 3]| v.map(f64::from);
    let (pose, travel, duramax) = (f(md.pose), f(s.travel), f(s.tip[0]));
    // The bed is centred in the travel the model has.
    let spare = [(travel[0] - m.bed_w) * 0.5, (travel[1] - m.bed_h) * 0.5];
    let off = [pose[0] - duramax[0] - spare[0], pose[1] - duramax[1] - spare[1], -s.slat_top as f64];
    let here = if m.twin.torch == TorchModel::HandTorch { f(s.tip[1]) } else { duramax };
    // How far each axis is from where the model was taken.
    let d = [tip.x - off[0] - here[0], tip.y - off[1] - here[1], tip.z - off[2] - here[2]];
    let groups = md
        .groups
        .iter()
        .map(|g| {
            if !moving && g.moves[1] {
                return None;
            }
            let t = [0, 1, 2].map(|a| off[a] + if g.moves[a] { d[a] } else { 0.0 });
            let mut r = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            let mut c = [0.0; 3];
            if let Some(sp) = &g.spin {
                // Turn about the screw's own line: p → at + R (p − at).
                let (n, at) = (f(sp.dir), f(sp.at));
                let (sn, cs) = (sp.rate as f64 * d[sp.driver as usize]).sin_cos();
                for i in 0..3 {
                    for j in 0..3 {
                        r[i][j] = n[i] * n[j] * (1.0 - cs) + if i == j { cs } else { 0.0 };
                    }
                }
                for (i, j, a, sg) in [(0, 1, 2, -1.0), (0, 2, 1, 1.0), (1, 0, 2, 1.0), (1, 2, 0, -1.0), (2, 0, 1, -1.0), (2, 1, 0, 1.0)] {
                    r[i][j] += sg * n[a] * sn;
                }
                c = [0, 1, 2].map(|i| at[i] - (0..3).map(|j| r[i][j] * at[j]).sum::<f64>());
            }
            let mut o: M4 = [0.0; 16];
            for i in 0..3 {
                for j in 0..3 {
                    o[j * 4 + i] = r[i][j] as f32;
                }
                o[12 + i] = (t[i] + c[i]) as f32;
            }
            o[15] = 1.0;
            Some(o)
        })
        .collect();
    let torch = match m.twin.torch {
        TorchModel::HyperthermMachine => DURAMAX,
        TorchModel::HandTorch => HAND,
        TorchModel::NoTorch => NO_TORCH,
        TorchModel::HyperthermLock | TorchModel::PrimeWeldMachine | TorchModel::Custom => OTHER_TORCH,
    };
    let bit = |on: bool| if on { ON } else { OFF };
    let pan = s.pan.map(f);
    let water = |c: usize, e: f64| v3(pan[c][0] + off[0] + e, pan[c][1] + off[1] + e, -20.0);
    Some(Placed {
        table: Table { size: if k == 0 { PRO } else { PRO_MAX }, torch, laptop: bit(m.twin.laptop_stand && k == 0), tube: bit(m.twin.cable_tube), groups },
        water: [water(0, 30.0), water(1, -30.0)],
        floor: off[2],
    })
}

/// Points around the whole machine, to frame it (without the cable tube, which reaches far up).
pub fn outline(m: &Machine) -> Vec<V3> {
    let Some(p) = place(m, v3(m.bed_w * 0.5, m.bed_h * 0.5, 20.0), true) else { return vec![] };
    let t = &p.table;
    let mut out = vec![];
    for i in model().parts.iter().filter(|i| i.sizes & t.size != 0 && i.torch & t.torch != 0 && i.laptop & t.laptop != 0 && i.tube & OFF != 0) {
        let (Some(g), q) = (t.groups[i.group as usize], &model().meshes[i.mesh as usize]) else { continue };
        let hi = [0, 1, 2].map(|a| q.lo[a] + q.step * q.pos.iter().map(|c| c[a]).max().unwrap_or(0) as f32);
        for k in 0..8 {
            let l = [0, 1, 2].map(|a| if k >> a & 1 == 0 { q.lo[a] } else { hi[a] });
            let w = i.xf.map(|r| r[0] * l[0] + r[1] * l[1] + r[2] * l[2] + r[3]);
            let [x, y, z] = [0, 1, 2].map(|a| (g[a] * w[0] + g[4 + a] * w[1] + g[8 + a] * w[2] + g[12 + a]) as f64);
            out.push(v3(x, y, z));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheetforge_core::library::builtin_machines;

    /// Corners of every part the table shows, where the renderer puts them.
    fn corners(m: &Machine, tip: V3, pick: impl Fn(&machine_model::Instance) -> bool) -> Vec<[f64; 3]> {
        let (md, p) = (model(), place(m, tip, true).unwrap());
        let mut out = vec![];
        for i in &md.parts {
            let t = &p.table;
            if i.sizes & t.size == 0 || i.torch & t.torch == 0 || i.laptop & t.laptop == 0 || i.tube & t.tube == 0 || !pick(i) {
                continue;
            }
            let g = t.groups[i.group as usize].unwrap();
            let q = &md.meshes[i.mesh as usize];
            for c in &q.pos {
                let l = [0, 1, 2].map(|a| q.lo[a] + q.step * c[a] as f32);
                let w = i.xf.map(|r| r[0] * l[0] + r[1] * l[1] + r[2] * l[2] + r[3]);
                out.push([0, 1, 2].map(|a| (g[a] * w[0] + g[4 + a] * w[1] + g[8 + a] * w[2] + g[12 + a]) as f64));
            }
        }
        out
    }

    #[test]
    fn the_torch_tip_is_where_the_program_says() {
        let all = builtin_machines();
        for name in ["PRO 4x3", "PRO MAX 4x4"] {
            let mut m = all.iter().find(|m| m.name.contains(name)).unwrap().clone();
            assert!(fits(&m).is_some(), "{name} has a detailed model");
            for torch in [TorchModel::HyperthermMachine, TorchModel::HandTorch] {
                m.twin.torch = torch;
                for tip in [v3(0.0, 0.0, 4.5), v3(m.bed_w, m.bed_h, 30.0), v3(333.0, 222.0, 6.0)] {
                    // The lowest point of everything that rides on the Z axis is the tip.
                    let z = corners(&m, tip, |i| model().groups[i.group as usize].moves[2]);
                    let low = z.iter().map(|p| p[2]).fold(f64::MAX, f64::min);
                    assert!((low - tip.z).abs() < 0.3, "{name} {torch:?}: tip at {low}, wanted {}", tip.z);
                    let near: Vec<_> = z.iter().filter(|p| p[2] < low + 1.0).collect();
                    let mid = |a: usize| (near.iter().map(|p| p[a]).fold(f64::MAX, f64::min) + near.iter().map(|p| p[a]).fold(f64::MIN, f64::max)) / 2.0;
                    assert!((mid(0) - tip.x).abs() < 0.6 && (mid(1) - tip.y).abs() < 0.6, "{name} {torch:?}: over {:.1}, {:.1}", mid(0), mid(1));
                }
            }
        }
    }

    #[test]
    fn options_change_what_is_shown() {
        let mut m = builtin_machines().remove(0);
        let count = |m: &Machine| corners(m, v3(0.0, 0.0, 5.0), |_| true).len();
        let full = count(&m);
        m.twin.cable_tube = false;
        let no_tube = count(&m);
        m.twin.laptop_stand = true;
        let stand = count(&m);
        m.twin.torch = TorchModel::NoTorch;
        let bare = count(&m);
        assert!(no_tube < full && stand > no_tube && bare < stand, "{full} {no_tube} {stand} {bare}");
        // Another make of torch keeps the clamps but not the Duramax.
        m.twin.torch = TorchModel::PrimeWeldMachine;
        let clamps = count(&m);
        m.twin.torch = TorchModel::HyperthermMachine;
        assert!(clamps < count(&m));
    }

    #[test]
    fn other_tables_keep_the_simple_shapes() {
        for m in builtin_machines() {
            let pro = m.name.contains("CrossFire PRO");
            assert_eq!(fits(&m).is_some(), pro, "{}", m.name);
        }
    }

    #[test]
    fn turning_parts_stay_on_their_line() {
        let m = builtin_machines().remove(0);
        let a = place(&m, v3(100.0, 100.0, 5.0), true).unwrap();
        let b = place(&m, v3(103.0, 105.0, 5.0), true).unwrap();
        let mut n = 0;
        for (k, g) in model().groups.iter().enumerate() {
            let Some(s) = &g.spin else { continue };
            n += 1;
            let at = |p: &Placed| {
                let g = p.table.groups[k].unwrap();
                [0, 1, 2].map(|i| g[i] * s.at[0] + g[4 + i] * s.at[1] + g[8 + i] * s.at[2] + g[12 + i])
            };
            let (p, q) = (at(&a), at(&b));
            let want = if g.moves[1] { 5.0 } else { 0.0 };
            assert!((q[0] - p[0]).abs() < 0.05 && (q[1] - p[1] - want).abs() < 0.05 && (q[2] - p[2]).abs() < 0.05, "group {k}: {p:?} → {q:?}");
            assert_ne!(a.table.groups[k], b.table.groups[k]);
        }
        assert!(n >= 3, "the lead screws turn");
    }
}
