//! The table models the Simulate tab draws, and their compact file format.
//!
//! One file is made from each SolidCraft design by this crate's program (see `main.rs`); the app
//! reads it back with [`Model::from_bytes`]. Lengths are millimetres, Z up, in the design's own
//! coordinates.

/// Which torch is on the table: one bit each in [`Instance::torch`]. This is the machine torch the
/// design was drawn with: the Duramax on the CrossFires, Lincoln's own on the Torchmates.
pub const DURAMAX: u8 = 1;
pub const HAND: u8 = 2;
pub const NO_TORCH: u8 = 4;
/// Another machine torch: the clamps without the design's own in them.
pub const OTHER_TORCH: u8 = 8;
/// Bits for an option that is off / on.
pub const OFF: u8 = 1;
pub const ON: u8 = 2;

/// One size of table in a design. (The CrossFire PRO's design has two: the PRO, then the PRO MAX.)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// X, Y and Z travel.
    pub travel: [f32; 3],
    /// Height of the slat tops.
    pub slat_top: f32,
    /// Inside corners of the water pan.
    pub pan: [[f32; 3]; 2],
    /// Torch tip with every axis at the reference pose: machine torch, hand torch.
    pub tip: [[f32; 3]; 2],
}

/// Turning parts (lead screws, couplers).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spin {
    pub at: [f32; 3],
    pub dir: [f32; 3],
    /// Radians per millimetre of the axis that drives it.
    pub rate: f32,
    /// 0 = X, 1 = Y, 2 = Z.
    pub driver: u8,
}

/// A link of a cable chain. The chain lies folded in two; its loop follows the axis at half
/// speed. A link rides along on the moving run, rolls around the loop, then lies still.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Roll {
    /// Middle of the loop at the reference pose.
    pub at: [f32; 3],
    pub dir: [f32; 3],
    /// Radians per millimetre of the axis, while it is on the loop: 1 / (2 × loop radius). Below
    /// zero for a chain that lies down as the axis counts down.
    pub rate: f32,
    /// How far the axis goes from the reference pose (counting the way the chain lies down) until
    /// this link lies still.
    pub lands: f32,
    /// 0 = X, 1 = Y.
    pub driver: u8,
}

impl Roll {
    /// How far the link's pivot is along the axis from the middle of the loop at the reference
    /// pose, and how far it still has to turn, with the axis `u` from there.
    fn at(&self, u: f64) -> (f64, f64) {
        let (lands, rate, way) = (self.lands as f64, self.rate.abs() as f64, self.rate.signum() as f64);
        let u = u * way;
        let lifts = lands - std::f64::consts::PI / rate;
        (way * if u < lifts { u - lifts / 2.0 } else { u.min(lands) / 2.0 }, ((lands - u) * rate).clamp(0.0, std::f64::consts::PI))
    }
}

/// Bellows: folds that spread out or close up as an axis moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stretch {
    /// The end that stays put, along X.
    pub from: f32,
    /// How much longer it gets per millimetre of the X axis, in lengths at the reference pose.
    pub rate: f32,
}

/// Parts that move together.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Group {
    /// Which axes carry it.
    pub moves: [bool; 3],
    pub spin: Option<Spin>,
    pub roll: Option<Roll>,
    pub stretch: Option<Stretch>,
}

impl Group {
    /// Where the group goes (rows of a 3×4 placement, laid over the reference pose) when the axes
    /// are `d` millimetres from there.
    pub fn moved(&self, d: [f64; 3]) -> [[f64; 4]; 3] {
        let mut t = [0, 1, 2].map(|a| if self.moves[a] { d[a] } else { 0.0 });
        if let Some(s) = &self.stretch {
            // (Never quite flat, however far past its end the axis is asked to go.)
            let k = (1.0 + s.rate as f64 * d[0]).max(0.01);
            return [[k, 0.0, 0.0, t[0] + s.from as f64 * (1.0 - k)], [0.0, 1.0, 0.0, t[1]], [0.0, 0.0, 1.0, t[2]]];
        }
        let (dir, at, ang) = if let Some(s) = &self.spin {
            (s.dir, s.at.map(f64::from), s.rate as f64 * d[s.driver as usize])
        } else if let Some(r) = &self.roll {
            let ((from, a0), (to, a1)) = (r.at(0.0), r.at(d[r.driver as usize]));
            let mut at = r.at.map(f64::from);
            at[r.driver as usize] += from;
            t[r.driver as usize] += to - from;
            (r.dir, at, a0 - a1)
        } else {
            ([0.0; 3], [0.0; 3], 0.0)
        };
        // Turn about the line through `at`: p → at + R (p − at) + t.
        let (n, (sn, cs)) = (dir.map(f64::from), ang.sin_cos());
        let r = [[cs, -n[2] * sn, n[1] * sn], [n[2] * sn, cs, -n[0] * sn], [-n[1] * sn, n[0] * sn, cs]];
        [0, 1, 2].map(|i| {
            let r = [0, 1, 2].map(|j| r[i][j] + n[i] * n[j] * (1.0 - cs));
            [r[0], r[1], r[2], t[i] + at[i] - (0..3).map(|j| r[j] * at[j]).sum::<f64>()]
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub lo: [f32; 3],
    pub step: f32,
    /// Position = `lo` + `step` × this.
    pub pos: Vec<[u16; 3]>,
    /// Octahedral normals.
    pub normal: Vec<[i8; 2]>,
    pub tri: Vec<[u32; 3]>,
    pub edge: Vec<[u32; 2]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Instance {
    pub mesh: u32,
    /// sRGB colour, metalness, roughness.
    pub mat: [u8; 5],
    pub group: u8,
    /// One bit for each of the model's sizes that has it.
    pub sizes: u8,
    pub torch: u8,
    /// `OFF` and `ON` bits of the design's two options. PRO: laptop stand, cable tube. XR:
    /// touchscreen, torch guard. Torchmate: touchscreen, plasma cutter.
    pub opts: [u8; 2],
    /// Rows of the 3×4 placement at the reference pose.
    pub xf: [[f32; 4]; 3],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub sizes: Vec<Size>,
    /// Joint values the placements were taken at.
    pub pose: [f32; 3],
    pub groups: Vec<Group>,
    pub meshes: Vec<Mesh>,
    pub parts: Vec<Instance>,
}

const MAGIC: &[u8; 4] = b"SFM2";

struct Out(Vec<u8>);

impl Out {
    fn f(&mut self, v: &[f32]) {
        v.iter().for_each(|x| self.0.extend(x.to_le_bytes()));
    }
    fn u(&mut self, mut v: u32) {
        while v >= 128 {
            self.0.push(v as u8 | 128);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    fn i(&mut self, v: i32) {
        self.u(((v << 1) ^ (v >> 31)) as u32);
    }
}

struct In<'a>(&'a [u8]);

impl In<'_> {
    fn b(&mut self) -> Result<u8, String> {
        let (a, r) = self.0.split_first().ok_or("model file cut short")?;
        self.0 = r;
        Ok(*a)
    }
    fn f<const N: usize>(&mut self) -> Result<[f32; N], String> {
        let mut o = [0.0; N];
        for v in &mut o {
            *v = f32::from_le_bytes([self.b()?, self.b()?, self.b()?, self.b()?]);
        }
        Ok(o)
    }
    fn u(&mut self) -> Result<u32, String> {
        let mut v = 0u32;
        for s in (0..35).step_by(7) {
            let b = self.b()?;
            v |= ((b & 127) as u32) << s;
            if b < 128 {
                return Ok(v);
            }
        }
        Err("bad number in the model file".into())
    }
    fn i(&mut self) -> Result<i32, String> {
        let v = self.u()?;
        Ok((v >> 1) as i32 ^ -((v & 1) as i32))
    }
    /// A count, checked against what is left so a damaged file can't ask for gigabytes.
    fn n(&mut self) -> Result<usize, String> {
        let n = self.u()? as usize;
        if n > self.0.len() { Err("bad count in the model file".into()) } else { Ok(n) }
    }
}

impl Model {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = Out(vec![]);
        o.u(self.sizes.len() as u32);
        for s in &self.sizes {
            o.f(&s.travel);
            o.f(&[s.slat_top]);
            s.pan.iter().chain(&s.tip).for_each(|p| o.f(p));
        }
        o.f(&self.pose);
        o.u(self.groups.len() as u32);
        for g in &self.groups {
            o.0.push(g.moves.iter().enumerate().map(|(k, m)| (*m as u8) << k).sum::<u8>() | (g.spin.is_some() as u8) << 3 | (g.roll.is_some() as u8) << 4 | (g.stretch.is_some() as u8) << 5);
            if let Some(s) = &g.spin {
                o.f(&s.at);
                o.f(&s.dir);
                o.f(&[s.rate]);
                o.0.push(s.driver);
            }
            if let Some(r) = &g.roll {
                o.f(&r.at);
                o.f(&r.dir);
                o.f(&[r.rate, r.lands]);
                o.0.push(r.driver);
            }
            if let Some(s) = &g.stretch {
                o.f(&[s.from, s.rate]);
            }
        }
        o.u(self.meshes.len() as u32);
        for m in &self.meshes {
            o.u(m.pos.len() as u32);
            o.u(m.tri.len() as u32);
            o.u(m.edge.len() as u32);
            o.f(&m.lo);
            o.f(&[m.step]);
            for k in 0..3 {
                let mut last = 0i32;
                for p in &m.pos {
                    o.i(p[k] as i32 - last);
                    last = p[k] as i32;
                }
            }
            for k in 0..2 {
                m.normal.iter().for_each(|n| o.0.push(n[k] as u8));
            }
            let mut last = 0i32;
            for i in m.tri.iter().flatten().chain(m.edge.iter().flatten()) {
                o.i(*i as i32 - last);
                last = *i as i32;
            }
        }
        o.u(self.parts.len() as u32);
        for p in &self.parts {
            o.u(p.mesh);
            o.0.extend(p.mat);
            o.0.extend([p.group, p.sizes, p.torch, p.opts[0], p.opts[1]]);
            p.xf.iter().for_each(|r| o.f(r));
        }
        let mut f = MAGIC.to_vec();
        f.extend(miniz_oxide::deflate::compress_to_vec(&o.0, 10));
        f
    }

    pub fn from_bytes(b: &[u8]) -> Result<Model, String> {
        let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(b.strip_prefix(MAGIC).ok_or("not a table model")?, 64 << 20).map_err(|e| e.to_string())?;
        let mut r = In(&raw);
        let mut m = Model::default();
        for _ in 0..r.n()? {
            m.sizes.push(Size { travel: r.f()?, slat_top: r.f::<1>()?[0], pan: [r.f()?, r.f()?], tip: [r.f()?, r.f()?] });
        }
        m.pose = r.f()?;
        for _ in 0..r.n()? {
            let k = r.b()?;
            let spin = if k & 8 != 0 { Some(Spin { at: r.f()?, dir: r.f()?, rate: r.f::<1>()?[0], driver: r.b()? }) } else { None };
            let roll = if k & 16 != 0 { Some(Roll { at: r.f()?, dir: r.f()?, rate: r.f::<1>()?[0], lands: r.f::<1>()?[0], driver: r.b()? }) } else { None };
            let stretch = if k & 32 != 0 { r.f().map(|[from, rate]| Some(Stretch { from, rate }))? } else { None };
            if spin.is_some_and(|s| s.driver > 2) || roll.is_some_and(|r| r.driver > 2) {
                return Err("bad axis in the model file".into());
            }
            m.groups.push(Group { moves: [k & 1 != 0, k & 2 != 0, k & 4 != 0], spin, roll, stretch });
        }
        for _ in 0..r.n()? {
            let (nv, nt, ne) = (r.n()?, r.n()?, r.n()?);
            let mut q = Mesh { lo: r.f()?, step: r.f::<1>()?[0], pos: vec![[0; 3]; nv], normal: vec![[0; 2]; nv], tri: vec![[0; 3]; nt], edge: vec![[0; 2]; ne] };
            for k in 0..3 {
                let mut last = 0i32;
                for p in &mut q.pos {
                    last = last.wrapping_add(r.i()?);
                    p[k] = last as u16;
                }
            }
            for k in 0..2 {
                for n in &mut q.normal {
                    n[k] = r.b()? as i8;
                }
            }
            let mut last = 0i32;
            for i in q.tri.iter_mut().flatten().chain(q.edge.iter_mut().flatten()) {
                last = last.wrapping_add(r.i()?);
                if last < 0 || last as usize >= nv {
                    return Err("bad corner in the model file".into());
                }
                *i = last as u32;
            }
            m.meshes.push(q);
        }
        for _ in 0..r.n()? {
            let mesh = r.u()?;
            let mut b = [0; 10];
            for x in &mut b {
                *x = r.b()?;
            }
            let p = Instance { mesh, mat: [b[0], b[1], b[2], b[3], b[4]], group: b[5], sizes: b[6], torch: b[7], opts: [b[8], b[9]], xf: [r.f()?, r.f()?, r.f()?] };
            if p.mesh as usize >= m.meshes.len() || p.group as usize >= m.groups.len() {
                return Err("bad part in the model file".into());
            }
            m.parts.push(p);
        }
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_and_read_back_the_same() {
        let m = Model {
            sizes: vec![Size { travel: [1219.2, 849.6, 69.9], slat_top: 781.0, ..Default::default() }, Size::default()],
            pose: [600.0, 400.0, 20.0],
            groups: vec![
                Group::default(),
                Group { moves: [true, true, false], spin: Some(Spin { at: [1.0, 2.0, 3.0], dir: [1.0, 0.0, 0.0], rate: -0.49, driver: 1 }), ..Default::default() },
                Group { moves: [false, true, false], roll: Some(Roll { at: [4.0, 5.0, 6.0], dir: [0.0, 1.0, 0.0], rate: 0.007, lands: 300.0, driver: 0 }), ..Default::default() },
                Group { moves: [false, true, false], stretch: Some(Stretch { from: -797.0, rate: 0.0017 }), ..Default::default() },
            ],
            meshes: vec![Mesh {
                lo: [-1.0, 0.0, 5.0],
                step: 0.02,
                pos: vec![[0, 65535, 3], [9, 0, 300], [65535, 7, 0]],
                normal: vec![[127, -127], [0, 0], [-1, 5]],
                tri: vec![[2, 0, 1]],
                edge: vec![[0, 2]],
            }],
            parts: vec![Instance { mesh: 0, mat: [1, 2, 3, 4, 5], group: 1, sizes: 3, torch: 15, opts: [3, 2], xf: [[1.0, 0.0, 0.0, 9.0]; 3] }],
        };
        let b = m.to_bytes();
        assert_eq!(Model::from_bytes(&b).unwrap(), m);
        // A damaged file is refused, not a crash.
        for k in 0..b.len() {
            let _ = Model::from_bytes(&b[..k]);
        }
        assert!(Model::from_bytes(b"nonsense").is_err());
    }

    /// A chain link stays the same length from its neighbours all the way: riding, rolling, lying.
    #[test]
    fn a_chain_keeps_its_links_together() {
        const R: f64 = 200.0;
        // Links 50 mm apart along the chain; the axis along Y, the loop at its far end or (a
        // chain that lies down as the axis counts down) at its near end.
        for way in [1.0, -1.0] {
            let link = |k: usize| {
                let lands = 100.0 + k as f32 * 100.0;
                Group { roll: Some(Roll { at: [0.0; 3], dir: [-way as f32, 0.0, 0.0], rate: (way * 0.5 / R) as f32, lands, driver: 1 }), ..Default::default() }
            };
            let place = |g: &Group, u: f64| {
                // The link's pin at the reference pose: on the loop, by how much it has left to turn.
                let (y, a) = g.roll.unwrap().at(0.0);
                let p = [0.0, y + way * R * a.sin(), -R * a.cos()];
                let m = g.moved([0.0, way * u, 0.0]);
                [0, 1, 2].map(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
            };
            for step in 0..40 {
                let u = step as f64 * 50.0 - 300.0;
                for k in 0..30 {
                    let (a, b) = (place(&link(k), u), place(&link(k + 1), u));
                    let d = (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt();
                    assert!((49.0..50.01).contains(&d), "axis {u}, link {k}: {d:.2} mm from the next, {a:?} {b:?}");
                }
            }
            // It lies still once it has landed, and rides at full speed before it lifts off.
            let (a, b) = (place(&link(0), 150.0), place(&link(0), 900.0));
            assert!((0..3).all(|i| (a[i] - b[i]).abs() < 1e-6));
            let (a, b) = (place(&link(30), 0.0), place(&link(30), 60.0));
            assert!((b[1] - a[1] - way * 60.0).abs() < 1e-6);
        }
    }

    #[test]
    fn bellows_stay_fixed_at_one_end_and_follow_at_the_other() {
        // From 800 back to 200 at the reference pose.
        let g = Group { moves: [false, true, false], stretch: Some(Stretch { from: 800.0, rate: -1.0 / 600.0 }), ..Default::default() };
        for u in [-300.0, 0.0, 250.0] {
            let m = g.moved([u, 40.0, 9.0]);
            let x = |x: f64| m[0][0] * x + m[0][3];
            assert!((x(800.0) - 800.0).abs() < 1e-3 && (x(200.0) - 200.0 - u).abs() < 1e-3, "{u}: {} {}", x(800.0), x(200.0));
            assert_eq!([m[1][3], m[2][3]], [40.0, 0.0]);
        }
    }
}
