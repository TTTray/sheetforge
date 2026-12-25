//! How the design's joints move its parts, read from the document inside the `.sc` file.

use crate::mesh::P;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// Something that turns as an axis moves.
#[derive(Clone, Debug)]
pub enum Turn {
    /// A screw, nut or pulley: radians per mm of the axis.
    Spin { driver: usize, rate: f64 },
    /// A link of a cable chain: the loop's radius, its middle with every axis at zero, the line
    /// it turns about (the way it turns as the axis counts up), and the axis position at which
    /// the link lies still.
    Roll { driver: usize, radius: f64, lands: f64, centre: P, dir: P },
}

/// What carries a part.
#[derive(Clone, Debug, Default)]
pub struct How {
    pub moves: [bool; 3],
    pub turn: Option<Turn>,
}

pub struct Joints {
    /// The joints that drive the table, in X, Y, Z order.
    pub axes: [&'static str; 3],
    doc: Value,
    /// (component it is placed in, name) → occurrence.
    placed: HashMap<(u64, String), u64>,
    /// Occurrence → component, the component it is placed in.
    of: HashMap<u64, (u64, u64)>,
    /// Occurrence → the joint that holds it.
    held: HashMap<u64, usize>,
}

fn point(v: &Value) -> Option<P> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
}

impl Joints {
    pub fn read(design: &Path) -> Result<Joints, String> {
        let o = std::process::Command::new("unzip").arg("-p").arg(design).arg("document.json").output().map_err(|e| format!("unzip: {e}"))?;
        let doc: Value = serde_json::from_slice(&o.stdout).map_err(|e| format!("{}: {e}", design.display()))?;
        let id = |v: &Value| v.as_u64().unwrap_or(0);
        let (mut placed, mut of) = (HashMap::new(), HashMap::new());
        for o in doc["occurrences"].as_array().ok_or("no parts in the design")? {
            let name = o["name"].as_str().unwrap_or("").replace('/', "-");
            placed.insert((id(&o["parent"]), name), id(&o["id"]));
            of.insert(id(&o["id"]), (id(&o["component"]), id(&o["parent"])));
        }
        let held = doc["assembly"]["joints"].as_array().ok_or("no joints in the design")?.iter().enumerate().map(|(k, j)| (id(&j["b"]["occurrence"]), k)).collect();
        Ok(Joints { axes: ["X Axis", "Y Axis", "Z Axis"], doc, placed, of, held })
    }

    /// Names of the design's configurations.
    pub fn rows(&self) -> Vec<&str> {
        self.doc["configs"]["rows"].as_array().into_iter().flatten().filter_map(|r| r["name"].as_str()).collect()
    }

    /// A size the design has as a parameter, mm.
    pub fn param(&self, name: &str) -> Option<f64> {
        self.doc["params"].as_array()?.iter().find(|p| p["name"] == name)?["expr"].as_str()?.trim_end_matches(" mm").parse().ok()
    }

    /// The axes that drive a joint, through any gears and belts between: (axis, how far it goes
    /// per mm of the axis, which of the joint's own values).
    fn driven(&self, joint: &Value, depth: usize) -> Vec<(usize, f64, u64)> {
        let joints = &self.doc["assembly"]["joints"];
        let links = self.doc["assembly"]["links"].as_array().into_iter().flatten().filter(|l| l["b"] == *joint);
        links
            .filter_map(|l| {
                let (ratio, value) = (l["ratio"].as_f64()?, l["ib"].as_u64()?);
                let by = joints.as_array()?.iter().find(|q| q["id"] == l["a"])?["name"].as_str()?;
                match self.axes.iter().position(|a| *a == by) {
                    Some(k) => Some((k, ratio, value)),
                    None if depth < 8 => self.driven(&l["a"], depth + 1).first().map(|(k, r, _)| (*k, r * ratio, value)),
                    None => None,
                }
            })
            .collect()
    }

    /// What carries the part at this path (names from the root down, as in the exports).
    pub fn of(&self, path: &str) -> Result<How, String> {
        let (mut comp, mut last) = (0, None);
        for name in path.split('/') {
            // The export adds the body's own name at the end.
            let Some(o) = self.placed.get(&(comp, name.to_string())) else { break };
            (comp, last) = (self.of[o].0, Some(*o));
        }
        self.carried(last.ok_or_else(|| format!("{path}: not in the design"))?, 0)
    }

    fn carried(&self, occ: u64, depth: usize) -> Result<How, String> {
        if depth > 64 {
            return Err("the design's joints go round in a circle".into());
        }
        let joints = &self.doc["assembly"]["joints"];
        let Some(j) = self.held.get(&occ).map(|k| &joints[*k]) else {
            // Nothing holds it by itself: it goes with the assembly it is in.
            let up = self.of.get(&occ).map_or(0, |o| o.1);
            // (By number, so it doesn't matter in which order the file lists them.)
            let host = self.of.iter().filter(|(_, o)| up != 0 && o.0 == up).map(|(k, _)| *k).min();
            return host.map_or(Ok(How::default()), |h| self.carried(h, depth + 1));
        };
        let name = j["name"].as_str().unwrap_or("");
        let mut how = self.carried(j["a"]["occurrence"].as_u64().unwrap_or(0), depth + 1)?;
        let links = self.driven(&j["id"], 0);
        let limit = |v: &Value, k: usize| v["limits"][k][1].as_f64();
        match j["kind"].as_str().unwrap_or("") {
            "rigid" => {}
            "slider" if self.axes.contains(&name) => how.moves[self.axes.iter().position(|a| *a == name).unwrap()] = true,
            "revolute" => {
                if let Some((driver, rate, _)) = links.first() {
                    if how.turn.is_some() {
                        return Err(format!("{name}: turns on something that turns"));
                    }
                    how.turn = Some(Turn::Spin { driver: *driver, rate: *rate });
                }
            }
            // The slider under a chain link; the link's own joint reads it.
            "slider" => {}
            "pin_slot" => {
                let (driver, rate, _) = links.iter().find(|l| l.2 == 0).copied().ok_or_else(|| format!("{name}: turned by no axis"))?;
                let under = self.held.get(&j["a"]["occurrence"].as_u64().unwrap_or(0)).map(|k| &joints[*k]).ok_or_else(|| format!("{name}: on nothing"))?;
                let snap = &j["a"]["snap"];
                let (Some(mut centre), Some(z), Some(half), Some(ride)) = (point(&snap["origin"]), point(&snap["z"]), limit(under, 0), limit(j, 1)) else {
                    return Err(format!("{name}: not a chain link's joint"));
                };
                // A link further up the chain is placed that much behind the loop.
                centre[driver] += ride;
                how.turn = Some(Turn::Roll { driver, radius: 0.5 / rate.abs(), lands: half * 2.0, centre, dir: z.map(|v| v * rate.signum()) });
            }
            k => return Err(format!("{name}: a {k} joint isn't supported")),
        }
        Ok(how)
    }
}
