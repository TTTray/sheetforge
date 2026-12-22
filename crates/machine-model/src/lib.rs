//! The table model the Simulate tab draws, and its compact file format.
//!
//! The file is made from the SolidCraft design by this crate's program (see `main.rs`); the app
//! reads it back with [`Model::from_bytes`]. Lengths are millimetres, Z up, in the design's own
//! coordinates.

/// Which torch is on the table: one bit each in [`Instance::torch`].
pub const DURAMAX: u8 = 1;
pub const HAND: u8 = 2;
pub const NO_TORCH: u8 = 4;
/// Another machine torch: the clamps without the Duramax in them.
pub const OTHER_TORCH: u8 = 8;
/// Bits for an option that is off / on.
pub const OFF: u8 = 1;
pub const ON: u8 = 2;
/// Bits in [`Instance::sizes`].
pub const PRO: u8 = 1;
pub const PRO_MAX: u8 = 2;

/// One size of the table: 0 = CrossFire PRO, 1 = PRO MAX.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// X, Y and Z travel.
    pub travel: [f32; 3],
    /// Height of the slat tops.
    pub slat_top: f32,
    /// Inside corners of the water pan.
    pub pan: [[f32; 3]; 2],
    /// Torch tip with every axis at the reference pose: Duramax, hand torch.
    pub tip: [[f32; 3]; 2],
}

/// Turning parts (lead screws, couplers).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spin {
    pub at: [f32; 3],
    pub dir: [f32; 3],
    /// Radians per millimetre of the axis that drives it.
    pub rate: f32,
    /// 0 = X, 1 = Y.
    pub driver: u8,
}

/// Parts that move together.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Group {
    /// Which axes carry it.
    pub moves: [bool; 3],
    pub spin: Option<Spin>,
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
    pub sizes: u8,
    pub torch: u8,
    pub laptop: u8,
    pub tube: u8,
    /// Rows of the 3×4 placement at the reference pose.
    pub xf: [[f32; 4]; 3],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub sizes: [Size; 2],
    /// Joint values the placements were taken at.
    pub pose: [f32; 3],
    pub groups: Vec<Group>,
    pub meshes: Vec<Mesh>,
    pub parts: Vec<Instance>,
}

const MAGIC: &[u8; 4] = b"SFM1";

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
        for s in &self.sizes {
            o.f(&s.travel);
            o.f(&[s.slat_top]);
            s.pan.iter().chain(&s.tip).for_each(|p| o.f(p));
        }
        o.f(&self.pose);
        o.u(self.groups.len() as u32);
        for g in &self.groups {
            o.0.push(g.moves.iter().enumerate().map(|(k, m)| (*m as u8) << k).sum::<u8>() | (g.spin.is_some() as u8) << 3);
            if let Some(s) = &g.spin {
                o.f(&s.at);
                o.f(&s.dir);
                o.f(&[s.rate]);
                o.0.push(s.driver);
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
            o.0.extend([p.group, p.sizes, p.torch, p.laptop, p.tube]);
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
        for s in &mut m.sizes {
            *s = Size { travel: r.f()?, slat_top: r.f::<1>()?[0], pan: [r.f()?, r.f()?], tip: [r.f()?, r.f()?] };
        }
        m.pose = r.f()?;
        for _ in 0..r.n()? {
            let k = r.b()?;
            let spin = if k & 8 != 0 { Some(Spin { at: r.f()?, dir: r.f()?, rate: r.f::<1>()?[0], driver: r.b()? }) } else { None };
            m.groups.push(Group { moves: [k & 1 != 0, k & 2 != 0, k & 4 != 0], spin });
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
            let p = Instance { mesh, mat: [b[0], b[1], b[2], b[3], b[4]], group: b[5], sizes: b[6], torch: b[7], laptop: b[8], tube: b[9], xf: [r.f()?, r.f()?, r.f()?] };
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
            sizes: [Size { travel: [1219.2, 849.6, 69.9], slat_top: 781.0, ..Default::default() }, Size::default()],
            pose: [600.0, 400.0, 20.0],
            groups: vec![Group::default(), Group { moves: [true, true, false], spin: Some(Spin { at: [1.0, 2.0, 3.0], dir: [1.0, 0.0, 0.0], rate: -0.49, driver: 1 }) }],
            meshes: vec![Mesh {
                lo: [-1.0, 0.0, 5.0],
                step: 0.02,
                pos: vec![[0, 65535, 3], [9, 0, 300], [65535, 7, 0]],
                normal: vec![[127, -127], [0, 0], [-1, 5]],
                tri: vec![[2, 0, 1]],
                edge: vec![[0, 2]],
            }],
            parts: vec![Instance { mesh: 0, mat: [1, 2, 3, 4, 5], group: 1, sizes: 3, torch: 15, laptop: 3, tube: 2, xf: [[1.0, 0.0, 0.0, 9.0]; 3] }],
        };
        let b = m.to_bytes();
        assert_eq!(Model::from_bytes(&b).unwrap(), m);
        // A damaged file is refused, not a crash.
        for k in 0..b.len() {
            let _ = Model::from_bytes(&b[..k]);
        }
        assert!(Model::from_bytes(b"nonsense").is_err());
    }
}
