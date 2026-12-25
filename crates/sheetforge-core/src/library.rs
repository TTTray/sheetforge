//! Built-in machine profiles and starter cut charts, and the [`Library`] that holds them together
//! with the user's own from the config folder.

use crate::cam::Tool;
use crate::doc::Units;
use crate::post::Post;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const IN: f64 = 25.4;

/// Missing fields (a file from an older version, or hand-edited) take the defaults instead
/// of the whole list failing to load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Machine {
    pub name: String,
    /// Usable cutting area, mm.
    pub bed_w: f64,
    pub bed_h: f64,
    /// Post-processor name.
    pub post: String,
    /// G-code output units.
    pub units: Units,
    /// Rapid speed for time estimates, mm/min.
    pub rapid: f64,
    /// Seconds an IHS touch-off takes (estimate).
    pub ihs_time: f64,
    pub has_z: bool,
    pub has_thc: bool,
    pub safe_z: f64,
    pub probe_fast_dist: f64,
    pub probe_fast_feed: f64,
    pub probe_slow_dist: f64,
    pub probe_slow_feed: f64,
    /// Floating-head switch travel / material springback compensation, mm.
    pub switch_offset: f64,
    #[serde(default)]
    pub notes: String,
    /// What the 3D simulation (digital twin) looks like: frame, torch holder, torch.
    #[serde(default)]
    pub twin: TwinConfig,
}

/// Frame style of the simulated table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FrameStyle {
    /// Open steel frame on legs with a water tray (CrossFire PRO-style).
    #[default]
    OpenFrame,
    /// Short frame that sits on a bench or cart (original CrossFire-style).
    Benchtop,
    /// Heavy full-size table with a tall gantry (XR / production-style).
    FullTable,
    /// Home-built: tube frame, gantry on two rails.
    Diy,
}

impl FrameStyle {
    pub const ALL: [FrameStyle; 4] = [FrameStyle::OpenFrame, FrameStyle::Benchtop, FrameStyle::FullTable, FrameStyle::Diy];
    pub fn label(self) -> &'static str {
        match self {
            FrameStyle::OpenFrame => "Open frame on legs (CrossFire PRO style)",
            FrameStyle::Benchtop => "Benchtop (CrossFire style)",
            FrameStyle::FullTable => "Full-size table (XR / production style)",
            FrameStyle::Diy => "Home-built gantry",
        }
    }
}

/// How the torch is held on the Z axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TorchHolder {
    /// Floating head with an IHS touch switch (Langmuir Z-axis style).
    #[default]
    FloatingHead,
    /// Rigid clamp, no float.
    RigidClamp,
    /// Magnetic breakaway mount (knocks loose on a collision).
    Breakaway,
}

impl TorchHolder {
    pub const ALL: [TorchHolder; 3] = [TorchHolder::FloatingHead, TorchHolder::RigidClamp, TorchHolder::Breakaway];
    pub fn label(self) -> &'static str {
        match self {
            TorchHolder::FloatingHead => "Floating head with IHS switch",
            TorchHolder::RigidClamp => "Rigid clamp",
            TorchHolder::Breakaway => "Magnetic breakaway",
        }
    }
}

/// Machine torch shape presets (sizes in mm). Pick Custom to type your own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TorchModel {
    /// Hypertherm Duramax-type straight machine torch.
    #[default]
    HyperthermMachine,
    /// Hypertherm Duramax Lock-type machine torch (shorter, wider body).
    HyperthermLock,
    /// PrimeWeld CUT60-type straight machine torch.
    PrimeWeldMachine,
    /// The machine torch on Lincoln's Torchmate tables (LC100M / LC125M).
    LincolnMachine,
    /// A hand torch clamped in a holder.
    HandTorch,
    Custom,
    /// Just the table.
    NoTorch,
}

impl TorchModel {
    pub const ALL: [TorchModel; 7] = [TorchModel::HyperthermMachine, TorchModel::HyperthermLock, TorchModel::PrimeWeldMachine, TorchModel::LincolnMachine, TorchModel::HandTorch, TorchModel::Custom, TorchModel::NoTorch];
    pub fn label(self) -> &'static str {
        match self {
            TorchModel::HyperthermMachine => "Hypertherm Duramax-type machine torch",
            TorchModel::HyperthermLock => "Hypertherm Duramax Lock-type machine torch",
            TorchModel::PrimeWeldMachine => "PrimeWeld CUT60-type machine torch",
            TorchModel::LincolnMachine => "Lincoln Torchmate machine torch",
            TorchModel::HandTorch => "Hand torch in a holder",
            TorchModel::Custom => "Custom",
            TorchModel::NoTorch => "No torch",
        }
    }
    /// (body length, body diameter, nozzle/shield length) in mm. Approximate shapes for the
    /// simulation only.
    pub fn dims(self) -> Option<(f64, f64, f64)> {
        match self {
            TorchModel::HyperthermMachine => Some((380.0, 35.0, 30.0)),
            TorchModel::HyperthermLock => Some((300.0, 44.5, 32.0)),
            TorchModel::PrimeWeldMachine => Some((330.0, 32.0, 28.0)),
            TorchModel::LincolnMachine => Some((265.0, 35.0, 43.0)),
            TorchModel::HandTorch => Some((230.0, 40.0, 35.0)),
            TorchModel::Custom | TorchModel::NoTorch => None,
        }
    }
}

/// The simulated table: frame, holder and torch, with editable sizes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TwinConfig {
    pub frame: FrameStyle,
    pub frame_color: [u8; 3],
    pub gantry_color: [u8; 3],
    pub holder: TorchHolder,
    pub torch: TorchModel,
    /// Torch body length / diameter and nozzle length, mm.
    pub torch_len: f64,
    pub torch_dia: f64,
    pub nozzle_len: f64,
    /// Slat spacing, mm (0 = no slats drawn).
    pub slat_pitch: f64,
    pub water_tray: bool,
    /// Draw the detailed model when the table is one there is a model of.
    #[serde(default = "yes")]
    pub detailed: bool,
    /// Extras on the detailed model.
    #[serde(default = "yes")]
    pub cable_tube: bool,
    #[serde(default)]
    pub laptop_stand: bool,
    #[serde(default = "yes")]
    pub touchscreen: bool,
    /// The XR's cover around the torch.
    #[serde(default = "yes")]
    pub torch_guard: bool,
    /// The Torchmate's plasma cutter and its leads.
    #[serde(default = "yes")]
    pub plasma_cutter: bool,
}

fn yes() -> bool {
    true
}

impl Default for TwinConfig {
    fn default() -> Self {
        let (l, d, n) = TorchModel::HyperthermMachine.dims().unwrap();
        TwinConfig {
            frame: FrameStyle::OpenFrame,
            frame_color: [34, 36, 40],
            gantry_color: [30, 32, 36],
            holder: TorchHolder::FloatingHead,
            torch: TorchModel::HyperthermMachine,
            torch_len: l,
            torch_dia: d,
            nozzle_len: n,
            slat_pitch: 2.0 * 25.4,
            water_tray: true,
            detailed: true,
            cable_tube: true,
            laptop_stand: false,
            touchscreen: true,
            torch_guard: true,
            plasma_cutter: true,
        }
    }
}

/// Tables there is a detailed model of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableModel {
    CrossFirePro,
    CrossFireProMax,
    CrossFireXr,
    Torchmate4400,
    Torchmate4800,
}

impl TableModel {
    pub fn label(self) -> &'static str {
        match self {
            TableModel::CrossFirePro => "CrossFire PRO",
            TableModel::CrossFireProMax => "CrossFire PRO MAX",
            TableModel::CrossFireXr => "CrossFire XR",
            TableModel::Torchmate4400 => "Torchmate 4400",
            TableModel::Torchmate4800 => "Torchmate 4800",
        }
    }
    pub fn is_torchmate(self) -> bool {
        matches!(self, TableModel::Torchmate4400 | TableModel::Torchmate4800)
    }
    /// The machine torch it is drawn with. (Others are plain shapes in its clamps.)
    pub fn torch(self) -> TorchModel {
        if self.is_torchmate() { TorchModel::LincolnMachine } else { TorchModel::HyperthermMachine }
    }
}

impl Machine {
    /// The detailed model this table can be drawn with: an open frame, 4 ft wide, and as deep as
    /// a PRO (33 in of travel) or a PRO MAX (48 in); or a full-size 4 × 8 ft table run by
    /// FireControl, which only runs Langmuir's: an XR. A full-size 4 × 4 or 4 × 8 table with
    /// Lincoln's controller is a Torchmate. (Other makes look different.)
    pub fn table_model(&self) -> Option<TableModel> {
        let (w, h) = (self.bed_w / IN, self.bed_h / IN);
        if !(44.0..=50.0).contains(&w) {
            None
        } else if self.twin.frame == FrameStyle::FullTable {
            let is = |post: &str, name: &str| self.post.contains(post) || self.name.contains(name);
            if is("Torchmate", "Torchmate") {
                if (44.0..=52.0).contains(&h) {
                    Some(TableModel::Torchmate4400)
                } else {
                    (90.0..=100.0).contains(&h).then_some(TableModel::Torchmate4800)
                }
            } else {
                (is("FireControl", "XR") && (90.0..=98.0).contains(&h)).then_some(TableModel::CrossFireXr)
            }
        } else if self.twin.frame != FrameStyle::OpenFrame {
            None
        } else if (24.0..=36.0).contains(&h) {
            Some(TableModel::CrossFirePro)
        } else if (44.0..=50.0).contains(&h) {
            Some(TableModel::CrossFireProMax)
        } else {
            None
        }
    }
}

impl TwinConfig {
    /// Switch torch preset and take its sizes.
    pub fn set_torch(&mut self, t: TorchModel) {
        self.torch = t;
        if let Some((l, d, n)) = t.dims() {
            self.torch_len = l;
            self.torch_dia = d;
            self.nozzle_len = n;
        }
    }
}

impl Machine {
    /// `w` × `h` is the travel in inches, `rapid` the top rapid speed in inches a minute.
    fn langmuir(name: &str, w: f64, h: f64, rapid: f64, thc: bool) -> Machine {
        Machine {
            name: name.into(),
            bed_w: w * IN,
            bed_h: h * IN,
            post: "Langmuir FireControl".into(),
            units: Units::Inch,
            rapid: rapid * IN,
            ihs_time: 2.5,
            has_z: true,
            has_thc: thc,
            safe_z: 1.0 * IN,
            probe_fast_dist: 5.0 * IN,
            probe_fast_feed: 100.0 * IN,
            probe_slow_dist: 0.5 * IN,
            probe_slow_feed: 20.0 * IN,
            switch_offset: 0.02 * IN,
            notes: String::new(),
            twin: TwinConfig::default(),
        }
    }

    /// Lincoln's Torchmates, `h` mm deep. The Accumove controller does the touch-off, heights and
    /// arc voltage by itself, so the heights and probing here are only for the simulation.
    fn torchmate(name: &str, h: f64) -> Machine {
        let mut m = Machine {
            bed_w: 1250.0,
            bed_h: h,
            post: "Lincoln Torchmate (Accumove)".into(),
            notes: "Pierce height, cut height, pierce delay and arc voltage come from the Torchmate's own screen. When it asks \"Is Kerf Compensated?\", answer Yes. Check that it shows the feed rate in inches (or mm) per minute: the controller can also be set to read it as a percentage. Not tried on a real machine yet: do a dry run, then test on scrap.".into(),
            ..Machine::langmuir(name, 0.0, 0.0, 500.0, true)
        };
        m.twin = TwinConfig { frame: FrameStyle::FullTable, frame_color: [44, 46, 49], gantry_color: [190, 20, 40], holder: TorchHolder::Breakaway, ..Default::default() };
        m.twin.set_torch(TorchModel::LincolnMachine);
        m
    }
}

impl Machine {
    /// The sheet a new drawing starts with: the size sheets are sold in when the cutting area is
    /// just over that, or else the cutting area in whole inches on an inch table (nobody buys a
    /// 48.25 × 33.3 in sheet).
    pub fn start_sheet(&self) -> (f64, f64) {
        let sold = |v: f64| [48.0, 60.0, 96.0, 120.0].into_iter().find(|s| (0.0..3.0).contains(&(v - s)));
        let f = |v: f64| if self.units == Units::Inch && v >= IN { sold(v / IN + 1e-6).unwrap_or((v / IN + 1e-6).floor()) * IN } else { v };
        (f(self.bed_w), f(self.bed_h))
    }
    /// Seconds a touch-off takes, for time estimates (none without a powered Z).
    pub fn touch_off_time(&self) -> f64 {
        if self.has_z { self.ihs_time } else { 0.0 }
    }
}

impl Default for Machine {
    fn default() -> Self {
        builtin_machines().remove(0)
    }
}

/// Read a JSON list entry by entry, so one that can't be read (an older or newer version wrote
/// it, or a typo) loses itself and not everything: (entries, how many were unreadable).
fn parse_list<T: serde::de::DeserializeOwned>(text: &str) -> Result<(Vec<T>, usize), String> {
    let v: Vec<serde_json::Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let n = v.len();
    let ok: Vec<T> = v.into_iter().filter_map(|x| serde_json::from_value(x).ok()).collect();
    let bad = n - ok.len();
    Ok((ok, bad))
}

/// Load a list file. Whatever can't be read is copied to `<name>.bak` first, because the next
/// save writes the file again without it.
fn read_list<T: serde::de::DeserializeOwned>(path: &Path, fallback: fn() -> Vec<T>, problems: &mut Vec<String>) -> Vec<T> {
    let Ok(text) = std::fs::read_to_string(path) else { return fallback() };
    let bak = path.with_extension("json.bak");
    match parse_list::<T>(&text) {
        Ok((v, 0)) => v,
        Ok((v, bad)) => {
            let _ = std::fs::copy(path, &bak);
            problems.push(format!("{bad} of the entries in {} couldn't be read. The original file is kept as {}.", path.display(), bak.display()));
            v
        }
        Err(e) => {
            let _ = std::fs::copy(path, &bak);
            problems.push(format!("{} couldn't be read ({e}), so the built-in list is used. The original file is kept as {}.", path.display(), bak.display()));
            fallback()
        }
    }
}

fn write_json<T: Serialize + ?Sized>(path: &Path, v: &T) -> Result<(), String> {
    let s = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    crate::util::write_atomic(path, s.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Everything kept between jobs: machines, posts, cut charts, saved parts and leftover sheets.
/// The app, the MCP server and the tests all use this one, so they agree on what's in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    /// The config folder. None = it's only kept in memory (tests; the browser version, which
    /// keeps the whole library in the browser's own storage).
    #[serde(skip)]
    pub dir: Option<PathBuf>,
    pub machines: Vec<Machine>,
    pub posts: Vec<Post>,
    pub tools: Vec<Tool>,
    pub parts: Vec<LibraryPart>,
    pub remnants: Vec<Remnant>,
    /// Names of the built-in machines this library has had. A new version's new ones are added
    /// once; the ones the user deleted don't come back.
    #[serde(default)]
    pub offered: Vec<String>,
    /// What couldn't be read while loading, for the user to see.
    #[serde(skip)]
    pub problems: Vec<String>,
}

impl Library {
    /// Only what comes with SheetForge.
    pub fn builtin() -> Library {
        Library { machines: builtin_machines(), posts: crate::post::builtin_posts(), tools: builtin_tools(), offered: builtin_names(), ..Default::default() }
    }

    pub fn load(dir: &Path) -> Library {
        let mut problems = vec![];
        let mut posts = crate::post::builtin_posts();
        for (path, text) in post_files(dir) {
            match Post::from_toml(&text) {
                Ok(p) => {
                    posts.retain(|q| q.name != p.name);
                    posts.push(p);
                }
                Err(e) => problems.push(format!("The post-processor {} couldn't be read: {e}", path.display())),
            }
        }
        let mut machines = read_list(&dir.join("machines.json"), builtin_machines, &mut problems);
        if machines.is_empty() {
            machines = builtin_machines();
        }
        let offered = std::fs::read_to_string(offered_path(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let mut tools = read_list(&dir.join("tools.json"), builtin_tools, &mut problems);
        if tools.is_empty() {
            tools = builtin_tools();
        }
        tools.iter_mut().for_each(Tool::fill_from_name);
        let remnants = read_list(&remnants_path(dir), Vec::new, &mut problems);
        let mut lib = Library { dir: Some(dir.to_path_buf()), machines, posts, tools, parts: load_parts(dir), remnants, offered, problems };
        lib.catch_up();
        lib
    }

    /// Bring a library saved by an earlier version up to date: corrected and new built-in
    /// machines, and new built-in posts.
    pub fn catch_up(&mut self) {
        correct_machines(&mut self.machines);
        for m in builtin_machines() {
            let had = if self.offered.is_empty() { !m.name.contains("Torchmate") } else { self.offered.contains(&m.name) };
            if !had && !self.machines.iter().any(|x| x.name == m.name) {
                self.machines.push(m);
            }
        }
        self.offered = builtin_names();
        for p in crate::post::builtin_posts() {
            if !self.posts.iter().any(|q| q.name == p.name) {
                self.posts.push(p);
            }
        }
    }

    /// The machine this drawing is set up for. Never some other one: a program for the wrong
    /// table can have the wrong size, the wrong heights and the wrong commands in it.
    pub fn machine_of(&self, doc: &crate::doc::Document) -> Result<&Machine, String> {
        self.machines.iter().find(|m| m.name == doc.machine).ok_or_else(|| {
            if doc.machine.is_empty() {
                "No machine is chosen. Pick yours in the Machine window.".to_string()
            } else {
                format!("This drawing is set up for the machine \"{}\", which isn't in your machine list. Pick your machine in the Machine window.", doc.machine)
            }
        })
    }

    pub fn post_of(&self, m: &Machine) -> Result<&Post, String> {
        self.posts.iter().find(|p| p.name == m.post).ok_or_else(|| format!("The machine \"{}\" uses the post-processor \"{}\", which isn't in your list. Pick another one in the Machine window.", m.name, m.post))
    }

    pub fn save_machines(&self) -> Result<(), String> {
        self.dir.as_ref().map_or(Ok(()), |d| {
            write_json(&d.join("machines.json"), &self.machines)?;
            write_json(&offered_path(d), &self.offered)
        })
    }

    pub fn save_tools(&self) -> Result<(), String> {
        self.dir.as_ref().map_or(Ok(()), |d| write_json(&d.join("tools.json"), &self.tools))
    }

    /// Save a post and put it in the list (replacing the one with its name).
    pub fn save_post(&mut self, p: &Post) -> Result<(), String> {
        if p.name.trim().is_empty() {
            return Err("give the post-processor a name".into());
        }
        if let Some(dir) = &self.dir {
            std::fs::create_dir_all(dir.join("posts")).map_err(|e| e.to_string())?;
            let path = post_file(dir, &p.name).unwrap_or_else(|| {
                let stem: String = p.name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
                crate::util::free_name(&dir.join("posts"), &stem, "toml")
            });
            crate::util::write_atomic(&path, p.to_toml().as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        match self.posts.iter_mut().find(|q| q.name == p.name) {
            Some(q) => *q = p.clone(),
            None => self.posts.push(p.clone()),
        }
        Ok(())
    }

    /// Delete a saved post. A built-in one goes back to how it came.
    pub fn delete_post(&mut self, name: &str) -> Result<(), String> {
        if let Some(f) = self.dir.as_ref().and_then(|d| post_file(d, name)) {
            std::fs::remove_file(&f).map_err(|e| format!("{}: {e}", f.display()))?;
        }
        match (self.posts.iter().position(|p| p.name == name), crate::post::builtin_posts().into_iter().find(|p| p.name == name)) {
            (Some(i), Some(b)) => self.posts[i] = b,
            (Some(i), None) => {
                self.posts.remove(i);
            }
            _ => {}
        }
        Ok(())
    }

    /// Save a part (replacing the one with its name). Returns where it went.
    pub fn save_part(&mut self, part: &LibraryPart) -> Result<String, String> {
        if let Some(dir) = &self.dir {
            let path = save_part(dir, part)?;
            self.parts = load_parts(dir);
            return Ok(path.display().to_string());
        }
        self.parts.retain(|p| p.name != part.name);
        self.parts.push(part.clone());
        self.parts.sort_by_key(|p| p.name.to_lowercase());
        Ok(part.name.clone())
    }

    pub fn delete_part(&mut self, name: &str) -> Result<(), String> {
        if let Some(dir) = &self.dir {
            delete_part(dir, name)?;
        }
        self.parts.retain(|p| p.name != name);
        Ok(())
    }

    /// Change the leftovers. The file is read again first: the app and an assistant working
    /// without it can both have it open.
    fn edit_remnants(&mut self, f: impl FnOnce(&mut Vec<Remnant>)) -> Result<(), String> {
        if let Some(dir) = &self.dir {
            self.remnants = load_remnants(dir);
        }
        let before = self.remnants.clone();
        f(&mut self.remnants);
        let saved = self.dir.as_ref().map_or(Ok(()), |d| save_remnants(d, &self.remnants));
        if saved.is_err() {
            self.remnants = before;
        }
        saved
    }

    pub fn add_remnant(&mut self, r: Remnant) -> Result<(), String> {
        self.edit_remnants(|l| l.push(r))
    }

    /// Take a leftover off the list (it's been used or thrown out).
    pub fn remove_remnant(&mut self, r: &Remnant) -> Result<(), String> {
        self.edit_remnants(|l| {
            if let Some(i) = l.iter().position(|x| x == r) {
                l.remove(i);
            }
        })
    }
}

fn offered_path(dir: &Path) -> PathBuf {
    dir.join("known-machines.json")
}

fn builtin_names() -> Vec<String> {
    builtin_machines().into_iter().map(|m| m.name).collect()
}

fn post_files(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir.join("posts")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
    v.sort();
    v.into_iter().filter_map(|p| std::fs::read_to_string(&p).ok().map(|t| (p, t))).collect()
}

fn post_file(dir: &Path, name: &str) -> Option<PathBuf> {
    post_files(dir).into_iter().find(|(_, t)| Post::from_toml(t).is_ok_and(|p| p.name == name)).map(|(p, _)| p)
}

const PRO: &str = "Langmuir CrossFire PRO 4x3 (THC)";
const PRO_MAX: &str = "Langmuir CrossFire PRO MAX 4x4 (THC)";
const XR: &str = "Langmuir CrossFire XR (THC)";
const TORCHMATE_4400: &str = "Lincoln Torchmate 4400 (4x4)";
const TORCHMATE_4800: &str = "Lincoln Torchmate 4800 (4x8)";
const CROSSFIRE_Z: &str = "Langmuir CrossFire + Z/THC";
const CROSSFIRE: &str = "Langmuir CrossFire (no Z)";
const CROSSFIRE_XL: &str = "Langmuir CrossFire XL (no Z)";

/// What earlier versions called these tables and the wrong sizes (inches) they gave them; they
/// also had every rapid at 400 in/min.
const OLD: [(&str, &str, f64, f64); 5] = [
    ("Langmuir CrossFire PRO 48x30 (THC)", PRO, 48.0, 30.0),
    ("Langmuir CrossFire PRO 4x4 (THC)", PRO_MAX, 48.0, 48.0),
    (XR, XR, 52.0, 100.0),
    (CROSSFIRE_Z, CROSSFIRE_Z, 24.0, 24.0),
    (CROSSFIRE, CROSSFIRE, 24.0, 24.0),
];

/// The present name of a built-in machine (old drawings and settings hold the old one).
pub fn current_name(name: &str) -> &str {
    OLD.iter().find(|o| o.0 == name).map_or(name, |o| o.1)
}

/// Correct built-in machines saved by an earlier version: the name, and the size and rapid speed
/// where they are still the wrong ones we shipped. Anything the user typed in stays.
pub fn correct_machines(list: &mut [Machine]) {
    let fixed = builtin_machines();
    for m in list {
        let Some((_, name, w, h)) = OLD.iter().find(|o| o.0 == m.name) else { continue };
        let Some(b) = fixed.iter().find(|b| b.name == *name) else { continue };
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        m.name = b.name.clone();
        if near(m.bed_w, w * IN) && near(m.bed_h, h * IN) {
            (m.bed_w, m.bed_h) = (b.bed_w, b.bed_h);
        }
        if near(m.rapid, 400.0 * IN) {
            m.rapid = b.rapid;
        }
    }
}

pub fn builtin_machines() -> Vec<Machine> {
    let mut v = vec![
        Machine::langmuir(PRO, 48.25, 33.3, 300.0, true),
        Machine::langmuir(PRO_MAX, 48.0, 48.0, 300.0, true),
        Machine::langmuir(XR, 48.05, 96.05, 400.0, true),
        Machine::langmuir(CROSSFIRE_Z, 25.0, 23.0, 300.0, true),
    ];
    v[2].twin.frame = FrameStyle::FullTable;
    v[3].twin.frame = FrameStyle::Benchtop;
    for (name, h) in [(CROSSFIRE, 23.0), (CROSSFIRE_XL, 33.0)] {
        let mut basic = Machine::langmuir(name, 25.0, h, 300.0, false);
        basic.has_z = false;
        basic.twin.frame = FrameStyle::Benchtop;
        basic.twin.holder = TorchHolder::RigidClamp;
        basic.notes = "No powered Z: tools should have IHS off (pierce/cut height 0).".into();
        v.push(basic);
    }
    // Lincoln's largest cutting range: 1250 × 1250 and 1250 × 2500 mm.
    v.extend([Machine::torchmate(TORCHMATE_4400, 1250.0), Machine::torchmate(TORCHMATE_4800, 2500.0)]);
    v.push(Machine {
        name: "LinuxCNC QtPlasmaC table".into(),
        bed_w: 1220.0,
        bed_h: 2440.0,
        post: "LinuxCNC QtPlasmaC".into(),
        units: Units::Mm,
        rapid: 15000.0,
        ihs_time: 2.0,
        has_z: true,
        has_thc: true,
        safe_z: 25.0,
        probe_fast_dist: 100.0,
        probe_fast_feed: 2500.0,
        probe_slow_dist: 10.0,
        probe_slow_feed: 500.0,
        switch_offset: 0.5,
        notes: "Probing and THC are handled by QtPlasmaC.".into(),
        twin: TwinConfig { frame: FrameStyle::FullTable, gantry_color: [70, 110, 160], ..Default::default() },
    });
    v.push(Machine {
        name: "Home-built GRBL table (no Z)".into(),
        bed_w: 1220.0,
        bed_h: 1220.0,
        post: "GRBL (no Z, M3/M5 torch)".into(),
        units: Units::Mm,
        rapid: 8000.0,
        ihs_time: 0.0,
        has_z: false,
        has_thc: false,
        safe_z: 0.0,
        probe_fast_dist: 0.0,
        probe_fast_feed: 0.0,
        probe_slow_dist: 0.0,
        probe_slow_feed: 0.0,
        switch_offset: 0.0,
        notes: String::new(),
        twin: TwinConfig { frame: FrameStyle::Diy, holder: TorchHolder::RigidClamp, gantry_color: [90, 96, 108], ..Default::default() },
    });
    v
}

/// One row in a cut chart. Inch units on purpose: that's how the charts are printed.
struct Row {
    name: &'static str,
    amps: f64,
    feed_ipm: f64,
    kerf_in: f64,
    delay_s: f64,
    pierce_in: f64,
    cut_in: f64,
}

fn tool(r: &Row, cutter: &str, material: &str) -> Tool {
    let mut t = Tool {
        name: format!("{cutter} · {material} {}", r.name),
        cutter: String::new(),
        material: String::new(),
        thickness: 0.0,
        amps: r.amps,
        kerf: r.kerf_in * IN,
        feed: r.feed_ipm * IN,
        pierce_height: r.pierce_in * IN,
        cut_height: r.cut_in * IN,
        pierce_delay: r.delay_s,
        plunge_rate: 50.0 * IN,
        end_delay: 0.0,
        thc: true,
        ihs: true,
        air_psi: 0.0,
        notes: "Starting point only — verify against your cutter's cut chart and test on scrap.".into(),
    };
    t.fill_from_name();
    t
}

/// Starter cut charts (approximate): PrimeWeld CUT60 and generic 45 A air plasma.
pub fn builtin_tools() -> Vec<Tool> {
    let ms45 = [
        Row { name: "24 ga", amps: 25.0, feed_ipm: 300.0, kerf_in: 0.045, delay_s: 0.1, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "18 ga", amps: 30.0, feed_ipm: 250.0, kerf_in: 0.050, delay_s: 0.2, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "16 ga", amps: 35.0, feed_ipm: 220.0, kerf_in: 0.055, delay_s: 0.3, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "14 ga", amps: 40.0, feed_ipm: 180.0, kerf_in: 0.060, delay_s: 0.3, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "11 ga (1/8\")", amps: 45.0, feed_ipm: 120.0, kerf_in: 0.065, delay_s: 0.4, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "3/16\"", amps: 45.0, feed_ipm: 80.0, kerf_in: 0.068, delay_s: 0.5, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "1/4\"", amps: 45.0, feed_ipm: 55.0, kerf_in: 0.070, delay_s: 0.6, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "3/8\"", amps: 45.0, feed_ipm: 30.0, kerf_in: 0.075, delay_s: 0.9, pierce_in: 0.18, cut_in: 0.06 },
    ];
    let al45 = [
        Row { name: "1/16\"", amps: 40.0, feed_ipm: 250.0, kerf_in: 0.060, delay_s: 0.2, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "1/8\"", amps: 45.0, feed_ipm: 140.0, kerf_in: 0.065, delay_s: 0.3, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "1/4\"", amps: 45.0, feed_ipm: 65.0, kerf_in: 0.075, delay_s: 0.5, pierce_in: 0.15, cut_in: 0.06 },
    ];
    // PrimeWeld CUT60 (60 A, pilot arc) with a Hypertherm-style torch, mild steel.
    let cut60 = [
        Row { name: "18 ga", amps: 30.0, feed_ipm: 250.0, kerf_in: 0.050, delay_s: 0.1, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "16 ga", amps: 40.0, feed_ipm: 220.0, kerf_in: 0.055, delay_s: 0.2, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "14 ga", amps: 45.0, feed_ipm: 180.0, kerf_in: 0.060, delay_s: 0.3, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "11 ga (1/8\")", amps: 55.0, feed_ipm: 140.0, kerf_in: 0.065, delay_s: 0.4, pierce_in: 0.15, cut_in: 0.06 },
        Row { name: "3/16\"", amps: 60.0, feed_ipm: 100.0, kerf_in: 0.070, delay_s: 0.5, pierce_in: 0.16, cut_in: 0.06 },
        Row { name: "1/4\"", amps: 60.0, feed_ipm: 75.0, kerf_in: 0.075, delay_s: 0.6, pierce_in: 0.18, cut_in: 0.06 },
        Row { name: "3/8\"", amps: 60.0, feed_ipm: 45.0, kerf_in: 0.080, delay_s: 0.8, pierce_in: 0.2, cut_in: 0.07 },
        Row { name: "1/2\"", amps: 60.0, feed_ipm: 28.0, kerf_in: 0.085, delay_s: 1.0, pierce_in: 0.2, cut_in: 0.07 },
    ];
    let mut v: Vec<Tool> = cut60.iter().map(|r| tool(r, "CUT60", "Mild steel")).collect();
    v.extend(cut60[..6].iter().map(|r| tool(r, "CUT60", "Aluminum")).map(|mut t| {
        t.feed *= 1.2;
        t
    }));
    v.extend(cut60[..6].iter().map(|r| tool(r, "CUT60", "Stainless")).map(|mut t| {
        t.feed *= 0.8;
        t
    }));
    v.extend(ms45.iter().map(|r| tool(r, "45A", "Mild steel")));
    v.extend(al45.iter().map(|r| tool(r, "45A", "Aluminum")));
    v.extend(ms45[..5].iter().map(|r| tool(r, "45A", "Stainless")).map(|mut t| {
        t.feed *= 0.85;
        t
    }));
    v.push(Tool {
        name: "Etch / mark (low amp, on line)".into(),
        cutter: String::new(),
        material: String::new(),
        thickness: 0.0,
        amps: 15.0,
        kerf: 0.03 * IN,
        feed: 400.0 * IN,
        pierce_height: 0.12 * IN,
        cut_height: 0.06 * IN,
        pierce_delay: 0.0,
        plunge_rate: 50.0 * IN,
        end_delay: 0.0,
        thc: false,
        ihs: true,
        air_psi: 0.0,
        notes: "Turn the cutter amps down. Use with an 'On line' operation.".into(),
    });
    v
}

/// Sheet-metal gauge to thickness in inches. Steel, stainless and aluminium gauges differ.
pub fn gauge_in(material: &str, gauge: u32) -> Option<f64> {
    let m = material.to_ascii_lowercase();
    let table: &[(u32, f64)] = if m.contains("alum") {
        &[(24, 0.0201), (22, 0.0253), (20, 0.0320), (18, 0.0403), (16, 0.0508), (14, 0.0641), (12, 0.0808), (11, 0.0907), (10, 0.1019)]
    } else if m.contains("stainless") {
        &[(24, 0.025), (22, 0.0313), (20, 0.0375), (18, 0.05), (16, 0.0625), (14, 0.0781), (12, 0.1094), (11, 0.125), (10, 0.1406)]
    } else {
        &[(24, 0.0239), (22, 0.0299), (20, 0.0359), (18, 0.0478), (16, 0.0598), (14, 0.0747), (12, 0.1046), (11, 0.1196), (10, 0.1345)]
    };
    table.iter().find(|(g, _)| *g == gauge).map(|(_, t)| *t)
}

/// A short name for a sheet thickness: "16 ga", "3/16\"" or "6 mm" (None when it's none of
/// the common sizes).
pub fn thickness_name(material: &str, mm: f64) -> Option<String> {
    for g in [24, 22, 20, 18, 16, 14, 12, 11, 10] {
        if let Some(t) = gauge_in(material, g)
            && (t * IN - mm).abs() < 0.02 * mm.max(0.1)
        {
            return Some(format!("{g} ga"));
        }
    }
    for (name, t) in [("1/8\"", 0.125), ("3/16\"", 0.1875), ("1/4\"", 0.25), ("5/16\"", 0.3125), ("3/8\"", 0.375), ("1/2\"", 0.5), ("5/8\"", 0.625), ("3/4\"", 0.75), ("1\"", 1.0)] {
        if (t * IN - mm).abs() < 0.01 * mm.max(0.1) {
            return Some(name.into());
        }
    }
    None
}

impl Tool {
    /// Charts saved before rows had their own material and thickness carry them in the name
    /// ("CUT60 · Mild steel 16 ga"): read them from there, once. Anything already set stays.
    pub fn fill_from_name(&mut self) {
        if self.material.is_empty()
            && self.thickness <= 0.0
            && let Some((cutter, material, thickness)) = spec_in_name(&self.name)
        {
            (self.cutter, self.material, self.thickness) = (cutter, material, thickness);
        }
    }

    /// Does this row say which metal and thickness it's for?
    pub fn has_spec(&self) -> bool {
        !self.material.is_empty() && self.thickness > 0.0
    }
}

/// (cutter, material, thickness in mm) from a name like "45A · Aluminum 1/8\"".
fn spec_in_name(name: &str) -> Option<(String, String, f64)> {
    let (cutter, rest) = name.split_once(" · ")?;
    let materials = ["Mild steel", "Stainless", "Aluminum", "Galvanized", "Brass", "Copper"];
    let mat = materials.iter().find(|m| rest.to_ascii_lowercase().starts_with(&m.to_ascii_lowercase()))?;
    let size = rest[mat.len()..].trim();
    // "11 ga (1/8")": the gauge wins.
    let size = size.split(" (").next().unwrap_or(size).trim();
    let t_in = if let Some(g) = size.strip_suffix("ga").map(str::trim) {
        gauge_in(mat, g.parse().ok()?)?
    } else {
        let v = size.trim_end_matches('"').trim();
        match v.split_once('/') {
            Some((a, b)) => {
                let (a, b): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
                if b == 0.0 {
                    return None;
                }
                a / b
            }
            None => v.parse().ok()?,
        }
    };
    Some((cutter.trim().to_string(), mat.to_string(), t_in * IN))
}

/// Same metal for cut-chart purposes (galvanised cuts like mild steel).
pub fn same_material(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.to_ascii_lowercase();
        if s.contains("galv") || s.contains("mild") || s == "steel" { "mild steel".to_string() } else if s.contains("alum") { "aluminum".to_string() } else { s }
    };
    norm(a) == norm(b)
}

/// Close enough in thickness for one cut-chart row to do (16 ga steel vs 16 ga stainless).
pub fn same_thickness(a_mm: f64, b_mm: f64) -> bool {
    (a_mm - b_mm).abs() <= 0.12 * a_mm.max(b_mm).max(0.1)
}

/// The cut-chart row for this sheet on the same cutter as `current` (closest thickness).
pub fn tool_for_sheet<'a>(tools: &'a [Tool], current: &Tool, material: &str, thickness_mm: f64) -> Option<&'a Tool> {
    if !current.has_spec() {
        return None;
    }
    tools
        .iter()
        .filter(|t| t.has_spec() && t.cutter == current.cutter && same_material(&t.material, material) && same_thickness(t.thickness, thickness_mm))
        .min_by(|a, b| (a.thickness - thickness_mm).abs().total_cmp(&(b.thickness - thickness_mm).abs()))
}

pub fn default_tool() -> Tool {
    builtin_tools().into_iter().nth(1).unwrap()
}


/// A saved reusable part: shapes (mm, origin at their bounding-box corner) plus a name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibraryPart {
    pub name: String,
    pub contours: Vec<crate::geom::Contour>,
    #[serde(default)]
    pub notes: String,
}

impl LibraryPart {
    pub fn from_entities(name: &str, ents: &[crate::doc::Shared<crate::doc::Entity>]) -> LibraryPart {
        let bb = ents.iter().fold(crate::geom::BBox::EMPTY, |b, e| b.union(&e.bbox()));
        let xf = crate::geom::Xform::translate(-bb.min);
        let contours = ents.iter().flat_map(|e| e.contours.iter().map(|c| c.transformed(&xf))).collect();
        LibraryPart { name: name.to_string(), contours, notes: String::new() }
    }
    pub fn size(&self) -> crate::geom::V2 {
        self.contours.iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox())).size()
    }
}

fn parts_dir(config: &Path) -> PathBuf {
    config.join("parts")
}

fn load_parts(config: &Path) -> Vec<LibraryPart> {
    let mut v: Vec<LibraryPart> = std::fs::read_dir(parts_dir(config))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "sfpart"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|s| serde_json::from_str::<LibraryPart>(&s).ok())
        .collect();
    v.sort_by_key(|p| p.name.to_lowercase());
    v
}

/// The file that holds the part named exactly `name`, if there is one (file names are a
/// simplified form of the name, so "Bracket A" and "bracket_a" could share one).
fn part_file(config: &Path, name: &str) -> Option<PathBuf> {
    let rd = std::fs::read_dir(parts_dir(config)).ok()?;
    rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "sfpart")).find(|p| {
        std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<LibraryPart>(&t).ok()).is_some_and(|lp| lp.name == name)
    })
}

fn save_part(config: &Path, part: &LibraryPart) -> Result<PathBuf, String> {
    if part.name.trim().is_empty() {
        return Err("give the part a name".into());
    }
    let dir = parts_dir(config);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // The same name: replace that part. Otherwise a file name nobody else uses (never
    // overwrite a different part whose name simplifies to the same file name).
    let path = match part_file(config, &part.name) {
        Some(p) => p,
        None => {
            let stem: String = part.name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c.to_ascii_lowercase() } else { '_' }).collect();
            crate::util::free_name(&dir, &stem, "sfpart")
        }
    };
    crate::util::write_atomic(&path, serde_json::to_string_pretty(part).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())?;
    Ok(path)
}

fn delete_part(config: &Path, name: &str) -> Result<(), String> {
    let path = part_file(config, name).ok_or_else(|| format!("no saved part named \"{name}\""))?;
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

/// A piece of leftover sheet kept for later jobs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Remnant {
    pub name: String,
    pub material: String,
    /// mm
    pub thickness: f64,
    /// Size of the sheet the remnant sits on (mm). For a strip that's the strip itself.
    pub w: f64,
    pub h: f64,
    /// The usable outline in sheet coordinates (None = the whole w × h rectangle).
    #[serde(default)]
    pub outline: Option<crate::geom::Contour>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub date: String,
}

impl Remnant {
    pub fn area(&self) -> f64 {
        self.outline.as_ref().map(|c| c.area().abs()).unwrap_or(self.w * self.h)
    }
}

fn remnants_path(config: &Path) -> PathBuf {
    config.join("remnants.json")
}

fn load_remnants(config: &Path) -> Vec<Remnant> {
    read_list(&remnants_path(config), Vec::new, &mut vec![])
}

fn save_remnants(config: &Path, list: &[Remnant]) -> Result<(), String> {
    write_json(&remnants_path(config), list)
}

/// Turn a leftover outline (sheet-local) into a remnant. A strip is re-based to its own corner.
pub fn remnant_from(sheet: &crate::doc::Sheet, outline: &crate::geom::Contour, strip: bool, name: &str) -> Remnant {
    let bb = outline.bbox();
    if strip {
        Remnant { name: name.into(), material: sheet.material.clone(), thickness: sheet.thickness, w: bb.w(), h: bb.h(), outline: None, note: String::new(), date: crate::util::now_string() }
    } else {
        Remnant { name: name.into(), material: sheet.material.clone(), thickness: sheet.thickness, w: sheet.w, h: sheet.h, outline: Some(outline.clone()), note: "Put it back on the table where it was cut".into(), date: crate::util::now_string() }
    }
}

impl crate::doc::Sheet {
    /// Load a remnant as the sheet.
    pub fn use_remnant(&mut self, r: &Remnant) {
        self.w = r.w;
        self.h = r.h;
        self.material = r.material.clone();
        self.thickness = r.thickness;
        self.outline = r.outline.clone();
    }
}

#[cfg(test)]
mod machine_tests {
    use super::*;

    /// Langmuir's published cutting envelopes and FireControl's limits, so a typo can't creep in.
    #[test]
    fn langmuir_tables_have_their_real_sizes() {
        let all = builtin_machines();
        for (name, w, h, rapid) in [(PRO, 48.25, 33.3, 300.0), (PRO_MAX, 48.0, 48.0, 300.0), (XR, 48.05, 96.05, 400.0), (CROSSFIRE_Z, 25.0, 23.0, 300.0), (CROSSFIRE, 25.0, 23.0, 300.0), (CROSSFIRE_XL, 25.0, 33.0, 300.0)] {
            let m = all.iter().find(|m| m.name == name).unwrap();
            assert!((m.bed_w / IN - w).abs() < 1e-9 && (m.bed_h / IN - h).abs() < 1e-9 && (m.rapid / IN - rapid).abs() < 1e-9, "{name}");
        }
        assert_eq!(all[0].name, PRO, "the default table");
        let (w, h) = all[0].start_sheet();
        assert!((w / IN - 48.0).abs() < 1e-9 && (h / IN - 33.0).abs() < 1e-9);
        // Lincoln's spec sheet: 1250 mm wide, 1250 and 2500 mm deep, 500 in/min.
        for (name, h, sheet) in [(TORCHMATE_4400, 1250.0, 48.0), (TORCHMATE_4800, 2500.0, 96.0)] {
            let m = all.iter().find(|m| m.name == name).unwrap();
            assert_eq!((m.bed_w, m.bed_h, m.rapid / IN), (1250.0, h, 500.0), "{name}");
            let (w, h) = m.start_sheet();
            assert!((w / IN - 48.0).abs() < 1e-9 && (h / IN - sheet).abs() < 1e-9, "{name}: {w} × {h}");
        }
        let mm = all.iter().find(|m| m.units == Units::Mm).unwrap();
        assert_eq!(mm.start_sheet(), (mm.bed_w, mm.bed_h));
    }

    #[test]
    fn new_machines_reach_a_saved_library_once() {
        let dir = std::env::temp_dir().join(format!("sf-machines-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let torchmates = |l: &Library| l.machines.iter().filter(|m| m.name.contains("Torchmate")).count();
        // As the version before the Torchmates saved it, with one machine deleted.
        let mut old = builtin_machines();
        old.retain(|m| !m.name.contains("Torchmate") && m.name != CROSSFIRE_XL);
        write_json(&dir.join("machines.json"), &old).unwrap();
        let mut lib = Library::load(&dir);
        assert_eq!((torchmates(&lib), lib.machines.len()), (2, old.len() + 2), "both, and the deleted one stays away");
        assert_eq!(lib.machines[..old.len()], old);
        // Delete one: it doesn't come back.
        lib.machines.retain(|m| m.name != TORCHMATE_4800);
        lib.save_machines().unwrap();
        assert_eq!(torchmates(&Library::load(&dir)), 1);
        let _ = std::fs::remove_dir_all(&dir);
        // The browser keeps the whole library in one piece; an old one has no list, and no post.
        let mut web = Library { machines: old, offered: vec![], ..Library::builtin() };
        web.posts.retain(|p| !p.name.contains("Torchmate"));
        web.catch_up();
        assert_eq!(torchmates(&web), 2);
        for m in web.machines.iter() {
            web.post_of(m).unwrap();
        }
    }

    #[test]
    fn saved_machines_are_corrected_but_not_the_users_own_numbers() {
        let mut old = builtin_machines();
        old.truncate(2);
        (old[0].name, old[0].bed_w, old[0].bed_h, old[0].rapid) = (OLD[0].0.into(), 48.0 * IN, 30.0 * IN, 400.0 * IN);
        (old[1].name, old[1].bed_h, old[1].rapid) = (OLD[1].0.into(), 47.5 * IN, 250.0 * IN);
        let mut mine = old[0].clone();
        mine.name = "My table".into();
        old.push(mine.clone());
        correct_machines(&mut old);
        assert_eq!((old[0].name.as_str(), old[0].bed_w, old[0].bed_h, old[0].rapid), (PRO, 48.25 * IN, 33.3 * IN, 300.0 * IN));
        assert_eq!((old[1].name.as_str(), old[1].bed_h, old[1].rapid), (PRO_MAX, 47.5 * IN, 250.0 * IN));
        assert_eq!(old[2], mine);
        // Doing it again changes nothing, and every old name leads to a table that exists.
        let once = old.clone();
        correct_machines(&mut old);
        assert_eq!(old, once);
        assert!(OLD.iter().all(|o| builtin_machines().iter().any(|m| m.name == current_name(o.0))));
    }
}

#[cfg(test)]
mod chart_tests {
    use super::*;

    #[test]
    fn a_row_knows_its_material_and_thickness() {
        let (c, m, t) = spec_in_name("CUT60 · Mild steel 16 ga").unwrap();
        assert_eq!((c.as_str(), m.as_str()), ("CUT60", "Mild steel"));
        assert!((t - 0.0598 * IN).abs() < 1e-6);
        let (_, _, t) = spec_in_name("CUT60 · Mild steel 11 ga (1/8\")").unwrap();
        assert!((t - 0.1196 * IN).abs() < 1e-6);
        let (_, m, t) = spec_in_name("45A · Aluminum 1/4\"").unwrap();
        assert_eq!(m, "Aluminum");
        assert!((t - 6.35).abs() < 1e-6);
        assert!(spec_in_name("Etch / mark (low amp, on line)").is_none());
        assert!(spec_in_name("My fast setting").is_none());
        // Every built-in row except the etch entry is understood.
        let tools = builtin_tools();
        assert_eq!(tools.iter().filter(|t| !t.has_spec()).count(), 1);
        let now = tools.iter().find(|t| t.name == "CUT60 · Mild steel 16 ga").unwrap();
        // Renaming a row doesn't change what it's for.
        let now = &Tool { name: "My 16 ga".into(), ..now.clone() };
        // 14 ga mild steel on the CUT60 chart.
        let t = tool_for_sheet(&tools, now, "Mild steel", 0.0747 * IN).unwrap();
        assert_eq!(t.name, "CUT60 · Mild steel 14 ga");
        let t = tool_for_sheet(&tools, now, "Galvanized", 0.25 * IN).unwrap();
        assert_eq!(t.name, "CUT60 · Mild steel 1/4\"");
        assert!(tool_for_sheet(&tools, now, "Brass", 0.0598 * IN).is_none());
        assert_eq!(thickness_name("Mild steel", 0.0598 * IN).as_deref(), Some("16 ga"));
        assert_eq!(thickness_name("Mild steel", 0.25 * IN).as_deref(), Some("1/4\""));
        assert_eq!(thickness_name("Mild steel", 2.0), None);
    }
}

#[cfg(test)]
mod part_file_tests {
    use super::*;

    #[test]
    fn similar_part_names_never_overwrite_each_other() {
        let dir = std::env::temp_dir().join(format!("sf-parts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = LibraryPart { name: "Bracket A".into(), contours: vec![crate::geom::Contour::rect(crate::geom::v2(0.0, 0.0), crate::geom::v2(1.0, 1.0))], notes: String::new() };
        let mut b = a.clone();
        b.name = "bracket_a".into();
        save_part(&dir, &a).unwrap();
        save_part(&dir, &b).unwrap();
        let names: Vec<String> = load_parts(&dir).into_iter().map(|p| p.name).collect();
        assert!(names.contains(&"Bracket A".to_string()) && names.contains(&"bracket_a".to_string()), "{names:?}");
        delete_part(&dir, "bracket_a").unwrap();
        let names: Vec<String> = load_parts(&dir).into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["Bracket A".to_string()]);
        assert!(save_part(&dir, &LibraryPart { name: "  ".into(), ..a }).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
