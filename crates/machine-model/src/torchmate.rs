//! Lincoln's Torchmate 4400 and 4800. Their designs have no configurations, and their axes are
//! moved by parameters: the bellows, cable chains and hoses are drawn anew for every position, so
//! no joint says how they go. The sizes here do (from the design's own sketches), and every
//! vertex of theirs has to land where SolidCraft puts it.

use crate::glb::{Glb, Placed, Prim, Xf};
use crate::mesh::{self, P};
use crate::{Design, Row, between, place, row};
use machine_model::*;
use std::collections::HashMap;

pub const AXES: [&str; 3] = ["Torch X", "Gantry Y", "Torch Z"];
/// The parameters that move them.
pub const PARAMS: [&str; 3] = ["XPos", "YPos", "ZPos"];

pub struct Torchmate {
    /// Front to back over everything, mm: which of the two it is.
    pub length: f64,
    /// Where the travel of each axis starts.
    pub start: P,
    chains: [Chain; 2],
}

/// A cable chain: links on a line, half a circle, and a line back over it.
struct Chain {
    link: &'static str,
    axis: usize,
    /// Which axes carry the whole chain.
    moves: [bool; 3],
    /// Its fixed end, and the middle of the loop with the axis at zero (along the axis).
    end: f64,
    turn: f64,
    /// Height of the loop's middle, and its radius.
    z: f64,
    radius: f64,
    /// 1 if it lies down as the axis counts up, -1 if as it counts down.
    way: f64,
    links: usize,
}

/// Links are this far apart, and this far from a link's end to its middle, mm. (A link turns once
/// its middle gets to the loop.)
const PITCH: f64 = 30.0;
const MIDDLE: f64 = 14.25;
/// The bellows run from the end plates to the carriage: half the gantry's inside, and half the
/// carriage, mm.
const INSIDE: f64 = 797.195;
const CARRIAGE: f64 = 48.26;
/// How far a part may be from where SolidCraft has it, mm.
const AGREE: f64 = 0.1;

/// Options: touchscreen, plasma cutter.
const ROWS: &[Row] = &[row("", 0, DURAMAX, [true, true])];

const fn design(file: &'static str, name: &'static [&'static str], length: f64, y: [f64; 2], poses: [P; 4], chain: (f64, f64, usize)) -> Design {
    Design {
        file,
        sizes: name,
        rows: ROWS,
        travel: if y[1] > 1000.0 { &[[49.2, 97.2, 5.0]] } else { &[[49.2, 49.2, 5.0]] },
        tips: ["Torch nozzle"; 2],
        poses,
        torchmate: Some(Torchmate {
            length,
            start: [-558.8, y[0], -127.0],
            chains: [
                Chain { link: "Gantry:1/X chain link", axis: 0, moves: [false, true, false], end: 749.3, turn: -322.2485, z: 1174.17, radius: 49.53, way: -1.0, links: 51 },
                Chain { link: "Y Cable Carrier:1/Y chain link", axis: 1, moves: [false; 3], end: chain.0, turn: chain.1, z: 871.566, radius: 142.24, way: 1.0, links: chain.2 },
            ],
        }),
    }
}

// (The first pose has the torch all the way down: its hose is longest there, and further up the
// extra goes into the torch, where nobody sees it.)
pub const T4400: Design = design(
    "torchmate-4400.bin",
    &["Torchmate 4400"],
    1701.8,
    [-599.44, 650.24],
    [[-150.0, 200.0, -127.0], [-50.0, 270.0, -97.0], [680.0, 640.0, -5.0], [-550.0, -590.0, -120.0]],
    (-492.76, 570.3199, 62),
);
pub const T4800: Design = design(
    "torchmate-4800.bin",
    &["Torchmate 4800"],
    2895.6,
    [-1196.34, 1272.54],
    [[-150.0, -400.0, -127.0], [-50.0, -330.0, -97.0], [680.0, 1260.0, -5.0], [-550.0, -1190.0, -120.0]],
    (99.06, 881.4699, 63),
);

/// The app draws its own water.
pub fn left_out(path: &str) -> bool {
    path.starts_with("Water:")
}

/// Torch bits and option bits of a part.
pub fn options(path: &str) -> (u8, [u8; 2]) {
    let (home, name) = path.split_once(":1/").unwrap_or(("", path));
    let torch = match home {
        "Torch Lifter" => name.starts_with("Torch ") && !name.starts_with("Torch arm") && !name.starts_with("Torch clamp"),
        "Torch Carriage" => ["Torch lead", "Ohmic wire", "Lead strain relief"].contains(&name),
        _ => false,
    };
    let only = |on: bool| if on { ON } else { OFF | ON };
    (if torch { DURAMAX } else { DURAMAX | HAND | NO_TORCH | OTHER_TORCH }, [only(home.starts_with("HMI")), only(home == "FlexCut 80" || home == "Leads")])
}

/// Meshes by their size, to find one again.
pub type Shapes = HashMap<(usize, Vec<[u32; 3]>), Vec<(usize, Vec<P>)>>;

/// These designs hold every copy of a part in its own place: find the one it is a copy of.
/// Returns that mesh and how far off this copy is.
pub fn find(raw: &mut Vec<mesh::Mesh>, shapes: &mut Shapes, p: &Prim) -> (usize, P) {
    let lo = [0, 1, 2].map(|k| p.pos.iter().map(|v| v[k]).fold(f64::MAX, f64::min));
    let pos: Vec<P> = p.pos.iter().map(|v| mesh::sub(*v, lo)).collect();
    let like = shapes.entry((pos.len(), p.tri.clone())).or_default();
    let same = |q: &[P]| q.iter().zip(&pos).all(|(a, b)| (0..3).all(|k| (a[k] - b[k]).abs() < 0.01));
    if let Some((k, _)) = like.iter().find(|(_, q)| same(q)) {
        return (*k, lo);
    }
    raw.push(mesh::weld(&pos, &p.tri));
    like.push((raw.len() - 1, pos));
    (raw.len() - 1, lo)
}

fn part<'a>(g: &'a Glb, path: &str) -> Result<&'a Placed, String> {
    g.placed.iter().find(|p| p.path == path).ok_or_else(|| format!("no part called {path}"))
}

/// Every vertex of a part, where it stands.
fn corners(g: &Glb, p: &Placed) -> Vec<P> {
    g.meshes[p.mesh].iter().flat_map(|m| &m.pos).map(|v| place(&p.xf, *v)).collect()
}

fn times(a: &Xf, b: &Xf) -> Xf {
    [0, 1, 2].map(|i| [0, 1, 2, 3].map(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum::<f64>() + if j == 3 { a[i][3] } else { 0.0 }))
}

/// The farthest any vertex is from where it should be.
fn off(got: impl Iterator<Item = P>, want: &[P]) -> f64 {
    got.zip(want).map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f64::max)).fold(0.0, f64::max)
}

impl Torchmate {
    /// Parts that no joint explains: how they move, and the mesh to draw and where.
    pub fn special(&self, path: &str, poses: &[P; 4], at: [&Glb; 4]) -> Result<Option<(Group, usize, Xf)>, String> {
        let far = |p: usize| mesh::sub(poses[p], poses[0]);
        let me = part(at[0], path)?;
        let want = || -> Result<Vec<Vec<P>>, String> { at.iter().map(|g| Ok(corners(g, part(g, path)?))).collect() };
        if let Some(c) = self.chains.iter().find(|c| path.starts_with(c.link)) {
            let (want, first) = (want()?, part(at[0], c.link)?);
            let drawn = corners(at[0], first);
            if want.iter().any(|w| w.len() != drawn.len()) {
                return Err(format!("{path}: isn't the same shape as the other links"));
            }
            // Which link of the chain is it? The one that is always where this one is.
            let best = (0..c.links)
                .map(|k| {
                    let (g, xf) = c.link(k, poses[0]);
                    let o = (0..4).map(|p| off(drawn.iter().map(|v| place(&times(&g.moved(far(p)), &xf), *v)), &want[p])).fold(0.0, f64::max);
                    (o, g, xf)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .ok_or("a chain without links")?;
            if best.0 > AGREE {
                return Err(format!("{path}: {:.2} mm from where any link of its chain would be", best.0));
            }
            return Ok(Some((best.1, first.mesh, times(&best.2, &first.xf))));
        }
        if path.starts_with("Gantry:1/Bellows ") {
            let left = path.starts_with("Gantry:1/Bellows L");
            let side = if left { -1.0 } else { 1.0 };
            let long = INSIDE - side * poses[0][0] - CARRIAGE;
            let g = Group { moves: [false, true, false], stretch: Some(Stretch { from: (side * INSIDE) as f32, rate: (-side / long) as f32 }), ..Default::default() };
            let want = want()?;
            let o = (1..4).map(|p| off(want[0].iter().map(|v| place(&g.moved(far(p)), *v)), &want[p])).fold(0.0, f64::max);
            return if o > AGREE || want.iter().any(|w| w.len() != want[0].len()) { Err(format!("{path}: {o:.2} mm from where SolidCraft has it")) } else { Ok(Some((g, me.mesh, me.xf))) };
        }
        if ["Torch Carriage:1/Torch lead", "Torch Carriage:1/Ohmic wire"].contains(&path) {
            // Goes with the carriage; only its lower end follows the torch.
            let g = Group { moves: [true, true, false], ..Default::default() };
            let ends = |v: &[P]| {
                let (lo, hi) = mesh::Mesh { v: v.to_vec(), t: vec![] }.bounds();
                [lo[0], lo[1], hi[0], hi[1], hi[2]]
            };
            let want = want()?;
            let e0 = ends(&want[0]);
            for (p, w) in want.iter().enumerate() {
                let (e, d) = (ends(w), far(p));
                let o = [d[0], d[1], d[0], d[1], 0.0].iter().enumerate().map(|(k, d)| (e0[k] + d - e[k]).abs()).fold(0.0, f64::max);
                if o > AGREE {
                    return Err(format!("{path}: {o:.2} mm from where SolidCraft has it"));
                }
            }
            return Ok(Some((g, me.mesh, me.xf)));
        }
        Ok(None)
    }
}

impl Chain {
    /// How link `k` moves, and what takes the first link to its place in the reference pose.
    fn link(&self, k: usize, pose: P) -> (Group, Xf) {
        let along = k as f64 * PITCH;
        // It lies still once the run from the fixed end to the loop is as long as that.
        let lands = 2.0 * (along + MIDDLE - self.way * (self.turn - self.end)) - self.way * pose[self.axis];
        let mut at = [0.0, 0.0, self.z as f32];
        at[self.axis] = (self.turn + pose[self.axis] / 2.0) as f32;
        let mut dir = [0.0; 3];
        dir[1 - self.axis] = if self.axis == 0 { self.way as f32 } else { -self.way as f32 };
        let roll = Roll { at, dir, rate: (self.way * 0.5 / self.radius) as f32, lands: lands as f32, driver: self.axis as u8 };
        let g = Group { moves: self.moves, roll: Some(roll), ..Default::default() };
        let mut there = [0.0; 3];
        // (A little past it, so rounding can't leave it a hair short.)
        there[self.axis] = self.way * (lands + 1.0);
        // Back from where it lies still, that far along from the first link.
        const HERE: Xf = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let mut still = HERE;
        still[self.axis][3] = self.way * along;
        (g, times(&between(&g.moved(there), &HERE), &still))
    }
}
