//! Just enough of a binary glTF reader for SolidCraft's exports.

use serde_json::Value;

/// A rigid placement, millimetres, Z up: rows of a 3×4 matrix.
pub type Xf = [[f64; 4]; 3];

pub struct Prim {
    pub pos: Vec<[f64; 3]>,
    pub tri: Vec<[u32; 3]>,
    /// sRGB colour, then metalness and roughness (0–255).
    pub mat: [u8; 5],
}

pub struct Placed {
    /// Names from the root down, without the file's own name.
    pub path: String,
    pub mesh: usize,
    pub xf: Xf,
}

pub struct Glb {
    pub meshes: Vec<Vec<Prim>>,
    pub placed: Vec<Placed>,
}

fn mul(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut o = [[0.0; 4]; 4];
    for (r, row) in o.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    o
}

fn nums(v: &Value) -> Vec<f64> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default()
}

fn local(n: &Value) -> [[f64; 4]; 4] {
    let mut m = [[0.0; 4]; 4];
    let q = nums(&n["matrix"]);
    if q.len() == 16 {
        for r in 0..4 {
            for c in 0..4 {
                m[r][c] = q[c * 4 + r];
            }
        }
        return m;
    }
    let (r, t, s) = (nums(&n["rotation"]), nums(&n["translation"]), nums(&n["scale"]));
    let [x, y, z, w] = if r.len() == 4 { [r[0], r[1], r[2], r[3]] } else { [0.0, 0.0, 0.0, 1.0] };
    let rot = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ];
    for a in 0..3 {
        for b in 0..3 {
            m[a][b] = rot[a][b] * s.get(b).copied().unwrap_or(1.0);
        }
        m[a][3] = t.get(a).copied().unwrap_or(0.0);
    }
    m[3][3] = 1.0;
    m
}

fn srgb(l: f64) -> u8 {
    let c = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub fn read(bytes: &[u8]) -> Result<Glb, String> {
    let u32at = |o: usize| bytes.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize).ok_or("file cut short");
    if bytes.get(..4) != Some(b"glTF") {
        return Err("not a GLB file".into());
    }
    let n = u32at(12)?;
    let j: Value = serde_json::from_slice(bytes.get(20..20 + n).ok_or("file cut short")?).map_err(|e| e.to_string())?;
    let bin = bytes.get(20 + n + 8..).ok_or("no geometry in the file")?;
    let span = |acc: usize, width: usize| -> Result<(&[u8], usize), String> {
        let a = &j["accessors"][acc];
        let v = &j["bufferViews"][a["bufferView"].as_u64().ok_or("accessor without data")? as usize];
        if v["byteStride"].as_u64().is_some_and(|s| s as usize != width) {
            return Err("interleaved data isn't supported".into());
        }
        let o = v["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let c = a["count"].as_u64().unwrap_or(0) as usize;
        Ok((bin.get(o..o + c * width).ok_or("file cut short")?, c))
    };
    let mut meshes = vec![];
    for m in j["meshes"].as_array().ok_or("no meshes")? {
        let mut prims = vec![];
        for p in m["primitives"].as_array().into_iter().flatten() {
            let (b, _) = span(p["attributes"]["POSITION"].as_u64().ok_or("no positions")? as usize, 12)?;
            let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as f64;
            let pos: Vec<[f64; 3]> = (0..b.len() / 12).map(|k| [f(k * 12), f(k * 12 + 4), f(k * 12 + 8)]).collect();
            let ia = p["indices"].as_u64().ok_or("no indices")? as usize;
            let idx: Vec<u32> = if j["accessors"][ia]["componentType"] == 5125 {
                span(ia, 4)?.0.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect()
            } else {
                span(ia, 2)?.0.chunks_exact(2).map(|c| u16::from_le_bytes(c.try_into().unwrap()) as u32).collect()
            };
            let pbr = &j["materials"][p["material"].as_u64().unwrap_or(0) as usize]["pbrMetallicRoughness"];
            let c = nums(&pbr["baseColorFactor"]);
            let c = |k: usize| srgb(c.get(k).copied().unwrap_or(0.5));
            let q = |k: &str, d: f64| (pbr[k].as_f64().unwrap_or(d) * 255.0).round() as u8;
            prims.push(Prim { pos, tri: idx.as_chunks::<3>().0.to_vec(), mat: [c(0), c(1), c(2), q("metallicFactor", 0.0), q("roughnessFactor", 0.6)] });
        }
        meshes.push(prims);
    }
    let mut placed = vec![];
    let mut id = [[0.0; 4]; 4];
    for (k, r) in id.iter_mut().enumerate() {
        r[k] = 1.0;
    }
    let mut stack: Vec<(usize, [[f64; 4]; 4], String)> =
        j["scenes"][0]["nodes"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|r| (r as usize, id, String::new())).collect();
    while let Some((k, up, path)) = stack.pop() {
        let n = &j["nodes"][k];
        let w = mul(&up, &local(n));
        // (Part names hold slashes too: 3/8-16.)
        let path = format!("{path}/{}", n["name"].as_str().unwrap_or("").replace('/', "-"));
        if let Some(m) = n["mesh"].as_u64() {
            // Metres, Y up → millimetres, Z up: (x, y, z) → (x, −z, y). (The parts themselves are
            // in millimetres, under a root that scales by a thousandth.)
            let row = |r: usize, s: f64| [0, 1, 2, 3].map(|c| w[r][c] * s * 1000.0);
            placed.push(Placed { path: path.split('/').skip(2).collect::<Vec<_>>().join("/"), mesh: m as usize, xf: [row(0, 1.0), row(2, -1.0), row(1, 1.0)] });
        }
        for c in n["children"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
            stack.push((c as usize, w, path.clone()));
        }
    }
    placed.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Glb { meshes, placed })
}
