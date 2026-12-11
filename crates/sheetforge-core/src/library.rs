//! Built-in machine profiles and starter cut charts. Everything here can be overridden by the
//! user's own files in the config folder.

use crate::cam::Tool;
use crate::doc::Units;
use serde::{Deserialize, Serialize};

const IN: f64 = 25.4;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// A hand torch clamped in a holder.
    HandTorch,
    Custom,
}

impl TorchModel {
    pub const ALL: [TorchModel; 5] = [TorchModel::HyperthermMachine, TorchModel::HyperthermLock, TorchModel::PrimeWeldMachine, TorchModel::HandTorch, TorchModel::Custom];
    pub fn label(self) -> &'static str {
        match self {
            TorchModel::HyperthermMachine => "Hypertherm Duramax-type machine torch",
            TorchModel::HyperthermLock => "Hypertherm Duramax Lock-type machine torch",
            TorchModel::PrimeWeldMachine => "PrimeWeld CUT60-type machine torch",
            TorchModel::HandTorch => "Hand torch in a holder",
            TorchModel::Custom => "Custom",
        }
    }
    /// (body length, body diameter, nozzle/shield length) in mm. Approximate shapes for the
    /// simulation only.
    pub fn dims(self) -> Option<(f64, f64, f64)> {
        match self {
            TorchModel::HyperthermMachine => Some((380.0, 35.0, 30.0)),
            TorchModel::HyperthermLock => Some((300.0, 44.5, 32.0)),
            TorchModel::PrimeWeldMachine => Some((330.0, 32.0, 28.0)),
            TorchModel::HandTorch => Some((230.0, 40.0, 35.0)),
            TorchModel::Custom => None,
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
}

impl Default for TwinConfig {
    fn default() -> Self {
        let (l, d, n) = TorchModel::HyperthermMachine.dims().unwrap();
        TwinConfig {
            frame: FrameStyle::OpenFrame,
            frame_color: [38, 42, 50],
            gantry_color: [196, 30, 36],
            holder: TorchHolder::FloatingHead,
            torch: TorchModel::HyperthermMachine,
            torch_len: l,
            torch_dia: d,
            nozzle_len: n,
            slat_pitch: 4.0 * 25.4,
            water_tray: true,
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
    fn langmuir(name: &str, w: f64, h: f64, thc: bool) -> Machine {
        Machine {
            name: name.into(),
            bed_w: w * IN,
            bed_h: h * IN,
            post: "Langmuir FireControl".into(),
            units: Units::Inch,
            rapid: 400.0 * IN,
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
}

pub fn builtin_machines() -> Vec<Machine> {
    let mut v = vec![
        Machine::langmuir("Langmuir CrossFire PRO 48x30 (THC)", 48.0, 30.0, true),
        Machine::langmuir("Langmuir CrossFire PRO 4x4 (THC)", 48.0, 48.0, true),
        Machine::langmuir("Langmuir CrossFire XR (THC)", 52.0, 100.0, true),
        Machine::langmuir("Langmuir CrossFire + Z/THC", 24.0, 24.0, true),
    ];
    v[2].twin.frame = FrameStyle::FullTable;
    v[3].twin.frame = FrameStyle::Benchtop;
    let mut basic = Machine::langmuir("Langmuir CrossFire (no Z)", 24.0, 24.0, false);
    basic.has_z = false;
    basic.twin.frame = FrameStyle::Benchtop;
    basic.twin.holder = TorchHolder::RigidClamp;
    basic.notes = "No powered Z: tools should have IHS off (pierce/cut height 0).".into();
    v.push(basic);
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
    Tool {
        name: format!("{cutter} · {material} {}", r.name),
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
    }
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
    pub fn from_entities(name: &str, ents: &[crate::doc::Entity]) -> LibraryPart {
        let bb = ents.iter().fold(crate::geom::BBox::EMPTY, |b, e| b.union(&e.bbox()));
        let xf = crate::geom::Xform::translate(-bb.min);
        let contours = ents.iter().flat_map(|e| e.contours.iter().map(|c| c.transformed(&xf))).collect();
        LibraryPart { name: name.to_string(), contours, notes: String::new() }
    }
    pub fn size(&self) -> crate::geom::V2 {
        self.contours.iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox())).size()
    }
}

pub fn parts_dir(config: &std::path::Path) -> std::path::PathBuf {
    config.join("parts")
}

pub fn file_name_for(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c.to_ascii_lowercase() } else { '_' }).collect();
    format!("{s}.sfpart")
}

pub fn load_parts(config: &std::path::Path) -> Vec<LibraryPart> {
    let mut v: Vec<LibraryPart> = std::fs::read_dir(parts_dir(config))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "sfpart"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|s| serde_json::from_str::<LibraryPart>(&s).ok())
        .collect();
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}

pub fn save_part(config: &std::path::Path, part: &LibraryPart) -> Result<std::path::PathBuf, String> {
    let dir = parts_dir(config);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(file_name_for(&part.name));
    std::fs::write(&path, serde_json::to_string_pretty(part).unwrap()).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn delete_part(config: &std::path::Path, name: &str) -> Result<(), String> {
    std::fs::remove_file(parts_dir(config).join(file_name_for(name))).map_err(|e| e.to_string())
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

fn remnants_path(config: &std::path::Path) -> std::path::PathBuf {
    config.join("remnants.json")
}

pub fn load_remnants(config: &std::path::Path) -> Vec<Remnant> {
    std::fs::read_to_string(remnants_path(config)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save_remnants(config: &std::path::Path, list: &[Remnant]) -> Result<(), String> {
    std::fs::create_dir_all(config).map_err(|e| e.to_string())?;
    let s = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    std::fs::write(remnants_path(config), s).map_err(|e| e.to_string())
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
