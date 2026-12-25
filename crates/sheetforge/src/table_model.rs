//! The detailed table models (CrossFire PRO and PRO MAX in one, XR, and the two Torchmates):
//! loading them, choosing their parts and lining them up with the job. Made from the SolidCraft designs by the
//! `machine-model` crate.

use crate::gl3d::{M4, Table};
use machine_model::{DURAMAX, HAND, Model, NO_TORCH, OFF, ON, OTHER_TORCH};
use sheetforge_core::library::{Machine, TableModel, TorchModel};
use sheetforge_core::sim::{V3, v3};
use std::sync::OnceLock;

const FILES: [&[u8]; 4] = [
    include_bytes!("../assets/crossfire-pro.bin"),
    include_bytes!("../assets/crossfire-xr.bin"),
    include_bytes!("../assets/torchmate-4400.bin"),
    include_bytes!("../assets/torchmate-4800.bin"),
];

/// A model by its number ([`Table::model`]), unpacked the first time it is needed.
pub fn model(k: usize) -> &'static Model {
    static M: [OnceLock<Model>; FILES.len()] = [const { OnceLock::new() }; FILES.len()];
    M[k].get_or_init(|| Model::from_bytes(FILES[k]).unwrap_or_default())
}

/// Which model has this table, and as which of its sizes.
fn find(t: TableModel) -> (usize, usize) {
    match t {
        TableModel::CrossFirePro => (0, 0),
        TableModel::CrossFireProMax => (0, 1),
        TableModel::CrossFireXr => (1, 0),
        TableModel::Torchmate4400 => (2, 0),
        TableModel::Torchmate4800 => (3, 0),
    }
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
    m.table_model().filter(|t| m.twin.detailed && !model(find(*t).0).parts.is_empty())
}

/// Stand the table so that the job's zero is the front left of the cutting area and the slat
/// tops are z = 0, then drive its axes until the torch tip is at `tip`.
pub fn place(m: &Machine, tip: V3, moving: bool) -> Option<Placed> {
    let which = fits(m)?;
    let (n, k) = find(which);
    let md = model(n);
    let s = md.sizes.get(k)?;
    let f = |v: [f32; 3]| v.map(f64::from);
    let (pose, travel, own) = (f(md.pose), f(s.travel), f(s.tip[0]));
    // The bed is centred in the travel the model has.
    let spare = [(travel[0] - m.bed_w) * 0.5, (travel[1] - m.bed_h) * 0.5];
    let off = [pose[0] - own[0] - spare[0], pose[1] - own[1] - spare[1], -s.slat_top as f64];
    // (Only the PRO's design has a hand torch: elsewhere that is a plain shape in the clamps too.)
    let pro = n == 0;
    let torch = match m.twin.torch {
        TorchModel::NoTorch => NO_TORCH,
        TorchModel::HandTorch if pro => HAND,
        t if t == which.torch() => DURAMAX,
        _ => OTHER_TORCH,
    };
    let here = if torch == HAND { f(s.tip[1]) } else { own };
    // How far each axis is from where the model was taken.
    let d = [tip.x - off[0] - here[0], tip.y - off[1] - here[1], tip.z - off[2] - here[2]];
    let groups = md
        .groups
        .iter()
        .map(|g| {
            // (The cable chains go with the gantry.)
            if !moving && (g.moves[1] || g.roll.is_some()) {
                return None;
            }
            let r = g.moved(d);
            let mut o: M4 = [0.0; 16];
            for i in 0..3 {
                for j in 0..3 {
                    o[j * 4 + i] = r[i][j] as f32;
                }
                o[12 + i] = (r[i][3] + off[i]) as f32;
            }
            o[15] = 1.0;
            Some(o)
        })
        .collect();
    let opts = if pro {
        [m.twin.laptop_stand && k == 0, m.twin.cable_tube]
    } else {
        [m.twin.touchscreen, if which.is_torchmate() { m.twin.plasma_cutter } else { m.twin.torch_guard }]
    };
    let pan = s.pan.map(f);
    let water = |c: usize, e: f64| v3(pan[c][0] + off[0] + e, pan[c][1] + off[1] + e, -20.0);
    Some(Placed {
        table: Table { model: n, size: 1 << k, torch, opts: opts.map(|on| if on { ON } else { OFF }), groups },
        water: [water(0, 30.0), water(1, -30.0)],
        floor: off[2],
    })
}

/// The parts a table shows.
fn shown(t: &Table) -> impl Iterator<Item = &'static machine_model::Instance> {
    model(t.model).parts.iter().filter(|i| i.sizes & t.size != 0 && i.torch & t.torch != 0 && i.opts[0] & t.opts[0] != 0 && i.opts[1] & t.opts[1] != 0 && t.groups[i.group as usize].is_some())
}

/// Points around the whole machine with the torch at either end of its travel, to frame it
/// (without the cable tube, which reaches far up).
pub fn outline(m: &Machine) -> Vec<V3> {
    let mut m = m.clone();
    m.twin.cable_tube = false;
    let mut out = vec![];
    for tip in [v3(0.0, 0.0, 20.0), v3(m.bed_w, m.bed_h, 20.0)] {
        let Some(p) = place(&m, tip, true) else { return vec![] };
        for i in shown(&p.table) {
            let (Some(g), q) = (p.table.groups[i.group as usize], &model(p.table.model).meshes[i.mesh as usize]) else { continue };
            let hi = [0, 1, 2].map(|a| q.lo[a] + q.step * q.pos.iter().map(|c| c[a]).max().unwrap_or(0) as f32);
            for k in 0..8 {
                let l = [0, 1, 2].map(|a| if k >> a & 1 == 0 { q.lo[a] } else { hi[a] });
                let w = i.xf.map(|r| r[0] * l[0] + r[1] * l[1] + r[2] * l[2] + r[3]);
                let [x, y, z] = [0, 1, 2].map(|a| (g[a] * w[0] + g[4 + a] * w[1] + g[8 + a] * w[2] + g[12 + a]) as f64);
                out.push(v3(x, y, z));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheetforge_core::library::builtin_machines;

    fn machine(name: &str) -> Machine {
        builtin_machines().into_iter().find(|m| m.name.contains(name)).unwrap()
    }

    /// A table drawn from a model, with the corners of every part where the renderer puts them.
    fn corners(m: &Machine, tip: V3, pick: impl Fn(&machine_model::Group) -> bool) -> Vec<[f64; 3]> {
        let p = place(m, tip, true).unwrap();
        let md = model(p.table.model);
        let mut out = vec![];
        for i in shown(&p.table).filter(|i| pick(&md.groups[i.group as usize])) {
            let g = p.table.groups[i.group as usize].unwrap();
            let q = &md.meshes[i.mesh as usize];
            for c in &q.pos {
                let l = [0, 1, 2].map(|a| q.lo[a] + q.step * c[a] as f32);
                let w = i.xf.map(|r| r[0] * l[0] + r[1] * l[1] + r[2] * l[2] + r[3]);
                out.push([0, 1, 2].map(|a| (g[a] * w[0] + g[4 + a] * w[1] + g[8 + a] * w[2] + g[12 + a]) as f64));
            }
        }
        out
    }

    fn span(p: &[[f64; 3]], a: usize) -> (f64, f64) {
        (p.iter().map(|p| p[a]).fold(f64::MAX, f64::min), p.iter().map(|p| p[a]).fold(f64::MIN, f64::max))
    }

    #[test]
    fn the_torch_tip_is_where_the_program_says() {
        for (name, torches) in [("PRO 4x3", 2), ("PRO MAX 4x4", 2), ("XR", 1), ("Torchmate 4400", 1), ("Torchmate 4800", 1)] {
            let mut m = machine(name);
            assert!(fits(&m).is_some(), "{name} has a detailed model");
            // (The XR's guard comes down next to the tip.)
            m.twin.torch_guard = false;
            for torch in [fits(&m).unwrap().torch(), TorchModel::HandTorch].into_iter().take(torches) {
                m.twin.torch = torch;
                for tip in [v3(0.0, 0.0, 4.5), v3(m.bed_w, m.bed_h, 30.0), v3(333.0, 222.0, 6.0)] {
                    // The lowest point of everything that rides on the Z axis is the tip.
                    let z = corners(&m, tip, |g| g.moves[2]);
                    let low = span(&z, 2).0;
                    assert!((low - tip.z).abs() < 0.3, "{name} {torch:?}: tip at {low}, wanted {}", tip.z);
                    let near: Vec<_> = z.into_iter().filter(|p| p[2] < low + 1.0).collect();
                    let mid = |a: usize| (span(&near, a).0 + span(&near, a).1) / 2.0;
                    assert!((mid(0) - tip.x).abs() < 0.6 && (mid(1) - tip.y).abs() < 0.6, "{name} {torch:?}: over {:.1}, {:.1}", mid(0), mid(1));
                }
            }
        }
    }

    #[test]
    fn options_change_what_is_shown() {
        let count = |m: &Machine| corners(m, v3(0.0, 0.0, 5.0), |_| true).len();
        let mut m = machine("PRO 4x3");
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

        let mut m = machine("XR");
        let full = count(&m);
        m.twin.torch_guard = false;
        let open = count(&m);
        m.twin.touchscreen = false;
        let plain = count(&m);
        m.twin.torch = TorchModel::NoTorch;
        let bare = count(&m);
        assert!(open < full && plain < open && bare < plain, "{full} {open} {plain} {bare}");
        // The PRO's options are not the XR's.
        m.twin.cable_tube = false;
        m.twin.laptop_stand = true;
        assert_eq!(count(&m), bare);
        // There is no hand torch in the XR's model: a plain one goes in its clamps.
        m.twin.torch = TorchModel::HandTorch;
        assert_eq!(place(&m, v3(0.0, 0.0, 5.0), true).unwrap().table.torch, OTHER_TORCH);

        for name in ["Torchmate 4400", "Torchmate 4800"] {
            let mut m = machine(name);
            let full = count(&m);
            m.twin.plasma_cutter = false;
            let table = count(&m);
            m.twin.touchscreen = false;
            let plain = count(&m);
            m.twin.torch = TorchModel::NoTorch;
            let bare = count(&m);
            assert!(table < full && plain < table && bare < plain, "{name}: {full} {table} {plain} {bare}");
            // Its own torch is Lincoln's: a Duramax goes in its clamps as a plain shape.
            m.twin.torch = TorchModel::HyperthermMachine;
            assert_eq!(place(&m, v3(0.0, 0.0, 5.0), true).unwrap().table.torch, OTHER_TORCH);
            assert_eq!(count(&m), bare);
        }
    }

    #[test]
    fn other_tables_keep_the_simple_shapes() {
        for m in builtin_machines() {
            let has = ["CrossFire PRO", "XR", "Torchmate"].iter().any(|n| m.name.contains(n));
            assert_eq!(fits(&m).is_some(), has, "{}", m.name);
        }
        // An XR under another name is still one; another make of the same size is not.
        let mut m = machine("XR");
        m.name = "Shop table".into();
        assert_eq!(fits(&m), Some(TableModel::CrossFireXr));
        m.post = "LinuxCNC QtPlasmaC".into();
        assert_eq!(fits(&m), None);
        // The same for the Torchmates.
        for (name, model) in [("Torchmate 4400", TableModel::Torchmate4400), ("Torchmate 4800", TableModel::Torchmate4800)] {
            let mut m = machine(name);
            m.name = "Shop table".into();
            assert_eq!(fits(&m), Some(model));
        }
    }

    #[test]
    fn turning_parts_stay_on_their_line() {
        for (name, want) in [("PRO 4x3", 5), ("XR", 7), ("Torchmate 4400", 6), ("Torchmate 4800", 6)] {
            let m = machine(name);
            let a = place(&m, v3(100.0, 100.0, 5.0), true).unwrap();
            let b = place(&m, v3(103.0, 105.0, 6.0), true).unwrap();
            let mut n = 0;
            for (k, g) in model(a.table.model).groups.iter().enumerate() {
                let Some(s) = &g.spin else { continue };
                n += 1;
                let at = |p: &Placed| {
                    let g = p.table.groups[k].unwrap();
                    [0, 1, 2].map(|i| g[i] * s.at[0] + g[4 + i] * s.at[1] + g[8 + i] * s.at[2] + g[12 + i])
                };
                let (p, q) = (at(&a), at(&b));
                for i in 0..3 {
                    let want = if g.moves[i] { [3.0, 5.0, 1.0][i] } else { 0.0 };
                    assert!((q[i] - p[i] - want).abs() < 0.05, "{name} group {k}: {p:?} → {q:?}");
                }
                assert_ne!(a.table.groups[k], b.table.groups[k]);
            }
            assert!(n >= want, "{name}: {n} parts turn");
        }
    }

    /// The cable chains stay in one piece, end to end, wherever the torch is.
    #[test]
    fn cable_chains_stay_together() {
        for (name, pitch) in [("XR", 40.0..52.0), ("Torchmate 4400", 28.0..30.5), ("Torchmate 4800", 28.0..30.5)] {
            let m = machine(name);
            for tip in [v3(0.0, 0.0, 5.0), v3(m.bed_w, 0.0, 5.0), v3(610.0, 1300.0, 5.0), v3(0.0, m.bed_h, 5.0), v3(m.bed_w, m.bed_h, 5.0)] {
                let p = place(&m, tip, true).unwrap();
                let md = model(p.table.model);
                // The middle of every link, by which axis its chain follows.
                for driver in [0u8, 1] {
                    let mut links: Vec<(f32, [f64; 3])> = vec![];
                    for (k, g) in md.groups.iter().enumerate() {
                        let Some(r) = g.roll.filter(|r| r.driver == driver) else { continue };
                        let i = md.parts.iter().find(|i| i.group as usize == k).unwrap();
                        let (q, t) = (&md.meshes[i.mesh as usize], p.table.groups[k].unwrap());
                        let mid = [0, 1, 2].map(|a| q.lo[a] + q.step * 0.5 * q.pos.iter().map(|c| c[a]).max().unwrap() as f32);
                        let w = i.xf.map(|r| r[0] * mid[0] + r[1] * mid[1] + r[2] * mid[2] + r[3]);
                        links.push((r.lands, [0, 1, 2].map(|a| (t[a] * w[0] + t[4 + a] * w[1] + t[8 + a] * w[2] + t[12 + a]) as f64)));
                    }
                    links.sort_by(|a, b| a.0.total_cmp(&b.0));
                    assert!(links.len() > 15, "{} links on axis {driver}", links.len());
                    for w in links.windows(2) {
                        let d = (0..3).map(|a| (w[0].1[a] - w[1].1[a]).powi(2)).sum::<f64>().sqrt();
                        assert!(pitch.contains(&d), "{name}, torch at {tip:?}, axis {driver}: links {d:.1} mm apart");
                    }
                }
            }
        }
    }

    /// The Torchmate's bellows reach from the gantry's ends to the carriage, wherever it is.
    #[test]
    fn bellows_follow_the_carriage() {
        for name in ["Torchmate 4400", "Torchmate 4800"] {
            let m = machine(name);
            let mut ends = vec![];
            for x in [0.0, 400.0, m.bed_w] {
                let tip = v3(x, 500.0, 5.0);
                let folds = corners(&m, tip, |g| g.stretch.is_some());
                let carriage = corners(&m, tip, |g| g.moves == [true, true, false] && g.spin.is_none());
                let (lo, hi) = span(&carriage, 0);
                let left = span(&folds.iter().filter(|p| p[0] < (lo + hi) / 2.0).copied().collect::<Vec<_>>(), 0);
                let right = span(&folds.iter().filter(|p| p[0] > (lo + hi) / 2.0).copied().collect::<Vec<_>>(), 0);
                // They end just behind the edges of the carriage, and never shrink to nothing.
                assert!(left.1 > lo - 2.0 && right.0 < hi + 2.0 && right.0 - left.1 > 60.0, "{name} at {x}: {left:?} {lo}..{hi} {right:?}");
                assert!(left.1 - left.0 > 40.0 && right.1 - right.0 > 40.0, "{name} at {x}: {left:?} {right:?}");
                ends.push((left.0, right.1));
            }
            assert!(ends.iter().all(|e| (e.0 - ends[0].0).abs() < 0.1 && (e.1 - ends[0].1).abs() < 0.1), "{name}: {ends:?}");
        }
    }

    /// The models against the sizes Langmuir and Lincoln give, inches.
    #[test]
    fn models_have_the_published_sizes() {
        const IN: f64 = 25.4;
        for (name, table_top, size) in [("PRO 4x3", 30.75, None), ("XR", 36.0, None), ("Torchmate 4400", 36.6, Some([74.0, 67.0])), ("Torchmate 4800", 36.6, Some([74.0, 114.0]))] {
            let mut m = machine(name);
            // (Lincoln measures without the screen on its arm.)
            m.twin.touchscreen = size.is_none();
            let p = place(&m, v3(100.0, 100.0, 5.0), true).unwrap();
            assert!((-p.floor / IN - table_top).abs() < 0.3, "{name}: slats {:.2} in off the floor", -p.floor / IN);
            // The torch reaches every corner of the cutting area with the slats under it.
            let still = corners(&m, v3(0.0, 0.0, 5.0), |g| g.moves == [false; 3] && g.spin.is_none() && g.roll.is_none());
            for (a, bed) in [m.bed_w, m.bed_h].into_iter().enumerate() {
                let (lo, hi) = span(&still, a);
                assert!(lo < 0.0 && hi > bed, "{name}: {lo:.0} to {hi:.0} around {bed:.0}");
                if let Some(s) = size {
                    assert!(((hi - lo) / IN - s[a]).abs() < 0.3, "{name}: {:.2} in, published {}", (hi - lo) / IN, s[a]);
                }
            }
        }
    }
}
