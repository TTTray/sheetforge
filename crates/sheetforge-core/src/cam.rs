//! Plasma CAM: turn the document's contours into ordered cut paths with kerf compensation,
//! lead-ins/outs, overcut, small-hole handling and inside-first ordering.

use crate::doc::{Document, Id};
use crate::geom::{BBox, Contour, Seg, V2, offset_outward, point_in_poly, seg_intersections};
use crate::region::{self, BoxIndex};
use serde::{Deserialize, Serialize};

/// Cut parameters for one process (amperage, consumables, material thickness). Lengths in mm,
/// feeds in mm/min, times in seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tool {
    pub name: String,
    /// What the row is for: the plasma cutter, the metal and its thickness (mm). Blank or 0 =
    /// not said, and then the job check doesn't compare it with the sheet.
    // (Blank when a file doesn't have them, not the default row's: see `fill_from_name`.)
    #[serde(default)]
    pub cutter: String,
    #[serde(default)]
    pub material: String,
    #[serde(default)]
    pub thickness: f64,
    pub amps: f64,
    pub kerf: f64,
    pub feed: f64,
    pub pierce_height: f64,
    pub cut_height: f64,
    pub pierce_delay: f64,
    pub plunge_rate: f64,
    #[serde(default)]
    pub end_delay: f64,
    pub thc: bool,
    pub ihs: bool,
    #[serde(default)]
    pub air_psi: f64,
    #[serde(default)]
    pub notes: String,
}

impl Default for Tool {
    fn default() -> Self {
        crate::library::default_tool()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CutSide {
    /// Outer boundaries cut outside, holes cut inside (by nesting depth).
    #[default]
    Auto,
    Outside,
    Inside,
    /// Cut on the line, no kerf compensation (etching, marking, open paths).
    OnLine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LeadKind {
    None,
    Line,
    #[default]
    Arc,
}

/// Keep an operation's numbers in safe ranges (from files, the API or scripts): no zero or
/// negative feed, no negative kerf, no full-circle leads, nothing non-finite.
pub fn sanitize_operation(op: &mut Operation) {
    let fin = |x: f64, lo: f64, hi: f64, default: f64| if x.is_finite() { x.clamp(lo, hi) } else { default };
    let t = &mut op.tool;
    let d = Tool::default();
    t.thickness = fin(t.thickness, 0.0, 500.0, 0.0);
    t.kerf = fin(t.kerf, 0.0, 25.0, d.kerf);
    t.feed = if t.feed.is_finite() && t.feed > 0.0 { t.feed.min(100_000.0) } else { d.feed };
    t.plunge_rate = if t.plunge_rate.is_finite() && t.plunge_rate > 0.0 { t.plunge_rate.min(100_000.0) } else { d.plunge_rate };
    t.pierce_height = fin(t.pierce_height, 0.0, 100.0, d.pierce_height);
    t.cut_height = fin(t.cut_height, 0.0, 100.0, d.cut_height);
    t.pierce_delay = fin(t.pierce_delay, 0.0, 30.0, d.pierce_delay);
    t.end_delay = fin(t.end_delay, 0.0, 30.0, d.end_delay);
    t.amps = fin(t.amps, 0.0, 1000.0, d.amps);
    for l in [&mut op.lead_in, &mut op.lead_out] {
        l.length = fin(l.length, 0.0, 200.0, 0.0);
        // 0° or 360° would be a whole circle; negative wraps the wrong way.
        l.angle = fin(l.angle, 1.0, 180.0, 90.0);
    }
    op.overcut = fin(op.overcut, 0.0, 50.0, 0.0);
    op.tabs = op.tabs.min(64);
    op.tab_width = fin(op.tab_width, 0.0, 100.0, 1.0);
    op.tab_max_size = fin(op.tab_max_size, 0.0, 100_000.0, 0.0);
    op.corner_lock_angle = fin(op.corner_lock_angle, 1.0, 179.0, 30.0);
    op.corner_lock_dist = fin(op.corner_lock_dist, 0.0, 100.0, 6.35);
    op.corner_lock_radius = fin(op.corner_lock_radius, 0.0, 1000.0, 6.35);
    op.mark.delay = fin(op.mark.delay, 0.0, 5.0, 0.1);
    op.mark.height = fin(op.mark.height, 0.0, 100.0, 0.0);
    for r in &mut op.hole_rules {
        r.feed_pct = fin(r.feed_pct, 5.0, 100.0, 60.0);
        r.limit = fin(r.limit, 0.0, 100_000.0, 0.0);
        r.undersize_d = fin(r.undersize_d, 0.1, 1000.0, 3.175);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lead {
    pub kind: LeadKind,
    /// Line length, or arc radius (mm).
    pub length: f64,
    /// Line: angle from the path tangent. Arc: sweep. Degrees.
    pub angle: f64,
}

impl Lead {
    pub fn arc(r: f64) -> Lead {
        Lead { kind: LeadKind::Arc, length: r, angle: 90.0 }
    }
    pub fn none() -> Lead {
        Lead { kind: LeadKind::None, length: 0.0, angle: 90.0 }
    }
}

/// How drill marks are fired (for every hole group that marks).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarkOpts {
    /// Torch-on time, seconds.
    #[serde(rename = "mark_delay")]
    pub delay: f64,
    /// Torch height, mm (0 = the tool's pierce height). Closer makes a smaller, sharper dimple.
    #[serde(rename = "mark_height")]
    pub height: f64,
}

impl Default for MarkOpts {
    fn default() -> Self {
        MarkOpts { delay: 0.1, height: 0.0 }
    }
}

/// How a size group of holes is cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HoleAction {
    /// Full kerf compensation and leads, with this group's feed / THC settings.
    Normal,
    /// Compensate as much as fits (down to on-the-line), centre pierce, no lead-out.
    BestEffort,
    /// Cut the drawn line with no compensation.
    OnLine,
    /// Fire a spot at the centre (drill mark).
    Mark,
    Skip,
    /// Round holes only: cut a smaller hole at the same centre (a pilot to drill or ream to size).
    Undersize,
}

impl HoleAction {
    pub fn label(self) -> &'static str {
        match self {
            HoleAction::Normal => "Normal cut",
            HoleAction::BestEffort => "Best effort",
            HoleAction::OnLine => "On the line",
            HoleAction::Mark => "Drill mark",
            HoleAction::Skip => "Skip",
            HoleAction::Undersize => "Cut undersize",
        }
    }
}

/// What a size limit is measured in, so groups follow the cut chart and material.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SizeUnit {
    /// Millimetres (shown in the document's units).
    Length,
    /// Multiples of the kerf width.
    Kerf,
    /// Multiples of the material thickness.
    Thickness,
}

/// A size group of holes: every hole whose largest dimension is under the limit (and not under
/// the previous group's) gets this treatment. A hole exactly at the limit (a 1/2" hole against a
/// "under 1/2"" group) is not in the group.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleRule {
    pub name: String,
    pub enabled: bool,
    pub limit: f64,
    pub unit: SizeUnit,
    pub action: HoleAction,
    /// Feed as a percentage of the cut chart feed.
    pub feed_pct: f64,
    pub thc_off: bool,
    /// Pierce in the middle and run a straight lead to the edge.
    pub center_pierce: bool,
    pub lead_out: bool,
    /// Only applies to round holes (circles); other shapes fall through to the next group.
    #[serde(default)]
    pub circles_only: bool,
    /// Cut undersize: the finished diameter to cut instead (mm).
    #[serde(default = "default_undersize")]
    pub undersize_d: f64,
}

fn default_undersize() -> f64 {
    0.125 * 25.4
}

impl HoleRule {
    pub fn limit_mm(&self, kerf: f64, thickness: f64) -> f64 {
        match self.unit {
            SizeUnit::Length => self.limit,
            SizeUnit::Kerf => self.limit * kerf,
            SizeUnit::Thickness => self.limit * thickness.max(0.1),
        }
    }
}

/// Bring hole groups saved by an older version up to date: if they're still the old stock set,
/// add the round-hole pilot group. Groups someone customised are left alone.
pub fn upgrade_hole_rules(rules: &mut Vec<HoleRule>) {
    let old = ["Smaller than the kerf", "Under 2× kerf", "Under material thickness", "Small holes"];
    if rules.len() == old.len() && rules.iter().zip(old).all(|(r, n)| r.name == n) {
        *rules = default_hole_rules();
    }
}

pub fn default_hole_rules() -> Vec<HoleRule> {
    let r = |name: &str, limit: f64, unit: SizeUnit, action: HoleAction, feed_pct: f64| HoleRule {
        name: name.into(),
        enabled: true,
        limit,
        unit,
        action,
        feed_pct,
        thc_off: true,
        center_pierce: true,
        lead_out: false,
        circles_only: false,
        undersize_d: default_undersize(),
    };
    vec![
        r("Smaller than the kerf", 1.0, SizeUnit::Kerf, HoleAction::Mark, 100.0),
        r("Under 2× kerf", 2.0, SizeUnit::Kerf, HoleAction::BestEffort, 40.0),
        r("Under material thickness", 1.0, SizeUnit::Thickness, HoleAction::BestEffort, 50.0),
        // Plasma can't hold size on small round holes: cut a 1/8" pilot and drill to size.
        HoleRule { circles_only: true, ..r("Round holes under 1/2\" (pilot)", 0.5 * 25.4, SizeUnit::Length, HoleAction::Undersize, 60.0) },
        r("Small holes", 1.5 * 25.4, SizeUnit::Length, HoleAction::Normal, 60.0),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StartMode {
    /// Corner if the shape has a sharp one, otherwise nearest to the previous cut.
    #[default]
    Auto,
    Nearest,
    Corner,
    /// Middle of the longest straight edge.
    LongestEdge,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    pub name: String,
    pub enabled: bool,
    /// Layers this operation cuts. Empty = all layers.
    pub layers: Vec<Id>,
    pub side: CutSide,
    pub tool: Tool,
    pub lead_in: Lead,
    pub lead_out: Lead,
    /// Overcut past the start point on closed loops (mm).
    pub overcut: f64,
    /// Called "hole" in project files, from when it held more.
    #[serde(rename = "hole", default)]
    pub mark: MarkOpts,
    /// Size groups for holes, checked smallest first. None = every hole is cut like any other.
    #[serde(default = "default_hole_rules")]
    pub hole_rules: Vec<HoleRule>,
    pub start: StartMode,
    /// Reverse the natural cut direction (CW outside / CCW holes). For CCW-swirl torches.
    #[serde(default)]
    pub reverse: bool,
    /// Micro-joint tabs per outer part (0 = none).
    #[serde(default)]
    pub tabs: u32,
    #[serde(default = "default_tab_width")]
    pub tab_width: f64,
    #[serde(default)]
    pub order: CutOrder,
    /// Common-line cutting: where a part's outline runs along an edge that an earlier part
    /// already cut (parts spaced exactly one kerf apart), that stretch is skipped and the rest
    /// is cut as pieces that start in the existing kerf.
    #[serde(default)]
    pub common_line: bool,
    /// Micro-joints only on parts smaller than this (largest side, mm). 0 = every part.
    #[serde(default)]
    pub tab_max_size: f64,
    /// Corner lock: turn torch height control off through sharp corners and tight arcs (the
    /// machine slows there, arc voltage rises and the torch would dive), back on after.
    #[serde(default)]
    pub corner_lock: bool,
    /// Corners turning more than this (degrees) count as sharp.
    #[serde(default = "default_lock_angle")]
    pub corner_lock_angle: f64,
    /// How far before and after a corner THC stays off (mm).
    #[serde(default = "default_lock_dist")]
    pub corner_lock_dist: f64,
    /// Arcs tighter than this radius are locked as a whole (mm).
    #[serde(default = "default_lock_radius")]
    pub corner_lock_radius: f64,
    /// Pause the program before this operation for the operator to do this (a tuning test on a
    /// table whose controller keeps the pierce delay and heights). Empty = carry straight on.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stop_first: String,
}

fn default_lock_angle() -> f64 {
    30.0
}
fn default_lock_dist() -> f64 {
    0.25 * 25.4
}
fn default_lock_radius() -> f64 {
    0.25 * 25.4
}

fn default_tab_width() -> f64 {
    0.06 * 25.4
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CutOrder {
    /// Shortest travel: nearest neighbour improved with 2-opt.
    #[default]
    Optimized,
    Nearest,
    LeftToRight,
    BottomToTop,
}

impl Default for Operation {
    fn default() -> Self {
        Operation {
            name: "Plasma cut".into(),
            enabled: true,
            layers: vec![],
            side: CutSide::Auto,
            tool: Tool::default(),
            lead_in: Lead::arc(0.15 * 25.4),
            lead_out: Lead { kind: LeadKind::Line, length: 0.06 * 25.4, angle: 90.0 },
            overcut: 0.03 * 25.4,
            mark: MarkOpts::default(),
            hole_rules: default_hole_rules(),
            start: StartMode::Auto,
            reverse: false,
            tabs: 0,
            tab_width: default_tab_width(),
            order: CutOrder::Optimized,
            common_line: false,
            tab_max_size: 0.0,
            corner_lock: false,
            corner_lock_angle: default_lock_angle(),
            corner_lock_dist: default_lock_dist(),
            corner_lock_radius: default_lock_radius(),
            stop_first: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Move {
    Line { to: V2 },
    /// Arc to `to` around centre `c`.
    Arc { to: V2, c: V2, ccw: bool },
}

impl Move {
    pub fn to(&self) -> V2 {
        match *self {
            Move::Line { to } | Move::Arc { to, .. } => to,
        }
    }
    pub fn seg(&self, from: V2) -> Seg {
        match *self {
            Move::Line { to } => Seg::Line { a: from, b: to },
            Move::Arc { to, c, ccw } => {
                let r = (from - c).len();
                let start = (from - c).angle();
                let end = (to - c).angle();
                let mut sweep = end - start;
                if (to - from).len() < 1e-7 {
                    // Ends on its own start: a sliver left by slicing or rounding, not a circle.
                    // Wrapping it to ±360° would cut a full circle through the part.
                    return Seg::Arc { a: from, b: to, c, r, start, sweep: 0.0 };
                }
                if ccw {
                    while sweep <= 1e-12 {
                        sweep += std::f64::consts::TAU;
                    }
                } else {
                    while sweep >= -1e-12 {
                        sweep -= std::f64::consts::TAU;
                    }
                }
                Seg::Arc { a: from, b: to, c, r, start, sweep }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CutKind {
    Outer,
    Hole,
    Open,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    pub op: usize,
    pub entity: Id,
    pub kind: CutKind,
    pub pierce: V2,
    pub moves: Vec<Move>,
    /// Index in `moves` where the real profile starts (after the lead-in).
    pub profile_start: usize,
    /// Index in `moves` where the lead-out/overcut starts.
    pub profile_end: usize,
    pub feed: f64,
    pub thc: bool,
    pub small_hole: bool,
    /// A spot mark: pierce only, no motion.
    #[serde(default)]
    pub mark: bool,
    /// Second or later piece of a part split by tabs (the torch went off over the tab). Posts
    /// pierce again here unless they define their own `restart` block.
    #[serde(default)]
    pub restart: bool,
    /// The next cut is a restart of this part (pause the torch, don't retract).
    #[serde(default)]
    pub pause_after: bool,
    /// Starts in an existing kerf (common-line piece): no pierce delay needed.
    #[serde(default)]
    pub edge_start: bool,
    /// Move index ranges [start, end) cut with torch height control locked (corner lock).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thc_lock: Vec<(usize, usize)>,
}

impl Cut {
    /// Seconds the torch stands still at the start: touch-off, then the pierce (or the mark).
    /// A cut carrying on after a tab pierces again in full; a common-line piece starts in the
    /// slot already cut, so it needs neither.
    pub fn wait(&self, op: &Operation, touch_off: f64) -> f64 {
        let burn = if self.mark { op.mark.delay } else if self.edge_start { 0.0 } else { op.tool.pierce_delay };
        burn + if op.tool.ihs && !self.edge_start { touch_off } else { 0.0 }
    }

    pub fn segs(&self) -> Vec<Seg> {
        let mut out = Vec::with_capacity(self.moves.len());
        let mut p = self.pierce;
        for m in &self.moves {
            out.push(m.seg(p));
            p = m.to();
        }
        out
    }
    pub fn end(&self) -> V2 {
        self.moves.last().map(|m| m.to()).unwrap_or(self.pierce)
    }
    pub fn length(&self) -> f64 {
        self.segs().iter().map(|s| s.length()).sum()
    }
}

/// Something about the paths that needs a look, and the shapes it's about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Warning {
    pub msg: String,
    pub ids: Vec<Id>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Toolpath {
    pub cuts: Vec<Cut>,
    pub warnings: Vec<Warning>,
    /// Cuts that were changed from a normal cut so the detail survives (or was dropped).
    #[serde(default)]
    pub adjusted: Vec<Adjustment>,
    /// How many holes each size group handled: (group name, action, feed %, count).
    #[serde(default)]
    pub groups: Vec<(String, HoleAction, f64, usize)>,
    /// Good-to-know information (not problems).
    #[serde(default)]
    pub notes: Vec<String>,
    /// Every hole that fell into a size group, for the hole preview.
    #[serde(default)]
    pub holes: Vec<HoleInfo>,
}

/// A small hole and what will happen to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleInfo {
    pub entity: Id,
    /// Centre (round holes) or bbox centre.
    pub at: V2,
    /// Largest dimension (diameter for round holes), mm.
    pub size: f64,
    pub round: bool,
    pub group: String,
    pub action: HoleAction,
    /// For undersize cuts: the diameter actually cut (mm).
    pub cut_d: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum AdjustKind {
    /// Kerf compensation reduced to this percent of normal so the hole could still be cut.
    ReducedComp(u8),
    /// Cut on the drawn line (no compensation): comes out about one kerf oversize.
    OnLine,
    /// Only a drill mark was fired.
    Marked,
    /// Not cut at all.
    Skipped,
    /// A gap whose mouth is narrower than the kerf: its inside is cut, the mouth stays joined.
    NarrowGap,
    /// An opening that pinches narrower than the kerf: cut as separate openings, the neck between
    /// them stays metal.
    NarrowNeck,
    /// A gap (or a thin arm of a hole) narrower than the kerf all the way: the torch can't get in,
    /// so it isn't cut.
    ClosedGap,
    /// A round hole cut smaller on purpose (pilot), per its size group.
    Undersize,
}

impl AdjustKind {
    pub fn describe(&self) -> String {
        match self {
            AdjustKind::ReducedComp(p) => format!("cut with {p}% kerf compensation (slightly oversize)"),
            AdjustKind::OnLine => "cut on the line (about one kerf oversize)".into(),
            AdjustKind::Marked => "drill mark only".into(),
            AdjustKind::Skipped => "skipped".into(),
            AdjustKind::NarrowGap => "gap narrower than the kerf at its mouth: inside cut, mouth left joined".into(),
            AdjustKind::NarrowNeck => "opening pinches narrower than the kerf: cut in separate parts, the neck stays joined".into(),
            AdjustKind::ClosedGap => "a gap here is narrower than the kerf, so it isn't cut".into(),
            AdjustKind::Undersize => "cut undersize (pilot hole: drill or ream to size)".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Adjustment {
    pub op: usize,
    pub entity: Id,
    pub at: V2,
    /// Largest dimension of the drawn feature (mm).
    pub size: f64,
    pub kind: AdjustKind,
    /// The size group that handled it ("" when it was an automatic fallback).
    pub group: String,
    #[serde(default)]
    pub bbox: BBox,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub pierces: usize,
    pub cut_length: f64,
    pub rapid_length: f64,
    pub seconds: f64,
}

impl Toolpath {
    fn warn(&mut self, msg: String, mut ids: Vec<Id>) {
        let mut seen = std::collections::HashSet::new();
        ids.retain(|i| seen.insert(*i));
        self.warnings.push(Warning { msg, ids });
    }
    pub fn warning_texts(&self) -> Vec<&str> {
        self.warnings.iter().map(|w| w.msg.as_str()).collect()
    }

    /// Which sheet each shape belongs to (by its centre).
    fn sheets(doc: &Document) -> std::collections::HashMap<Id, usize> {
        doc.entities.iter().map(|e| (e.id, doc.nearest_sheet(e.bbox().center()))).collect()
    }

    /// Keep all cuts of one sheet together (sheet 1 first), without changing the order within a
    /// sheet. Tab restarts stay with their part because they're the same shape.
    pub fn group_by_sheet(&mut self, doc: &Document) {
        if doc.sheet_count > 1 {
            let sheets = Toolpath::sheets(doc);
            self.cuts.sort_by_key(|c| sheets.get(&c.entity).copied().unwrap_or_else(|| doc.nearest_sheet(c.pierce)));
        }
    }

    /// One toolpath per sheet, moved to that sheet's own origin (each becomes its own program).
    pub fn split_sheets(&self, doc: &Document) -> Vec<Toolpath> {
        let n = doc.sheet_count.max(1);
        let mut out: Vec<Toolpath> = (0..n).map(|_| Toolpath { warnings: self.warnings.clone(), groups: self.groups.clone(), notes: self.notes.clone(), ..Default::default() }).collect();
        let sheets = Toolpath::sheets(doc);
        for c in &self.cuts {
            let k = sheets.get(&c.entity).copied().unwrap_or_else(|| doc.nearest_sheet(c.pierce));
            let d = -doc.sheet_origin(k);
            let mut c = c.clone();
            c.pierce += d;
            for m in &mut c.moves {
                *m = match *m {
                    Move::Line { to } => Move::Line { to: to + d },
                    Move::Arc { to, c, ccw } => Move::Arc { to: to + d, c: c + d, ccw },
                };
            }
            out[k].cuts.push(c);
        }
        for a in &self.adjusted {
            let k = doc.nearest_sheet(a.at);
            let d = -doc.sheet_origin(k);
            let mut a = a.clone();
            a.at += d;
            a.bbox = BBox { min: a.bbox.min + d, max: a.bbox.max + d };
            out[k].adjusted.push(a);
        }
        out
    }

    pub fn stats(&self, doc: &Document, rapid_mm_min: f64, ihs_seconds: f64) -> Stats {
        let mut s = Stats::default();
        let mut pos = V2::ZERO;
        for c in &self.cuts {
            let r = pos.dist(c.pierce);
            s.rapid_length += r;
            s.seconds += r / rapid_mm_min.max(1.0) * 60.0;
            let l = c.length();
            s.cut_length += l;
            s.seconds += l / c.feed.max(1.0) * 60.0;
            if let Some(op) = doc.operations.get(c.op) {
                s.seconds += c.wait(op, ihs_seconds) + op.tool.end_delay;
            }
            s.pierces += 1;
            pos = c.end();
        }
        s
    }
}

struct Item {
    /// Its place in the list (a pilot or pocket made from a shape keeps the shape's).
    at: usize,
    entity: Id,
    contour: Contour,
    poly: Vec<V2>,
    bbox: BBox,
    area: f64,
    parent: Option<usize>,
    depth: usize,
    children: Vec<usize>,
    hint: Option<V2>,
    /// The shape's own lead-in, if set.
    lead: Option<Lead>,
}

/// "12.50, 4.25 in": a position in the drawing's units, for messages.
fn at_text(u: crate::doc::Units, p: V2) -> String {
    let d = if u == crate::doc::Units::Inch { 2 } else { 1 };
    format!("{:.*}, {:.*} {}", d, u.from_mm(p.x), d, u.from_mm(p.y), u.suffix())
}

/// Generate the full toolpath for every enabled operation.
pub fn generate(doc: &Document) -> Toolpath {
    let mut tp = Toolpath::default();
    let mut cursor = V2::ZERO;
    for (oi, op) in doc.operations.iter().enumerate() {
        if !op.enabled {
            continue;
        }
        generate_op(doc, oi, op, &mut cursor, &mut tp);
    }
    tp.group_by_sheet(doc);
    tp
}

fn generate_op(doc: &Document, oi: usize, op: &Operation, cursor: &mut V2, tp: &mut Toolpath) {
    let first = tp.cuts.len();
    generate_op_cuts(doc, oi, op, cursor, tp);
    if op.common_line && op.tabs == 0 {
        let (spans, saved) = common_line(&mut tp.cuts, first, op.tool.kerf);
        if spans > 0 {
            let u = doc.units;
            tp.notes.push(format!("{}: common-line cut {spans} shared edge(s) once, {} {} less cutting", op.name, u.fmt(saved), u.suffix()));
        }
    }
    if op.corner_lock && op.tool.thc {
        let mut n = 0;
        for c in &mut tp.cuts[first..] {
            n += corner_lock(c, op.corner_lock_angle, op.corner_lock_dist, op.corner_lock_radius);
        }
        if n > 0 {
            tp.notes.push(format!("{}: THC locked through {n} sharp corner(s) / tight arc(s)", op.name));
        }
    }
}

/// Split a cut's moves so THC is locked within `dist` of each sharp corner and over tight arcs.
/// Returns how many corners/arcs were locked.
fn corner_lock(cut: &mut Cut, angle_deg: f64, dist: f64, min_r: f64) -> usize {
    if !cut.thc || cut.mark || cut.moves.is_empty() || cut.profile_end <= cut.profile_start {
        return 0;
    }
    let segs = cut.segs();
    let mut cum = vec![0.0];
    for sg in &segs {
        cum.push(cum.last().unwrap() + sg.length());
    }
    let (p0, p1) = (cum[cut.profile_start], cum[cut.profile_end.min(segs.len())]);
    let lim = angle_deg.to_radians();
    let mut zones: Vec<(f64, f64)> = vec![];
    let mut count = 0;
    for i in cut.profile_start..cut.profile_end.min(segs.len()) {
        if i > cut.profile_start {
            let t0 = segs[i - 1].tangent(1.0);
            let t1 = segs[i].tangent(0.0);
            if t0.cross(t1).atan2(t0.dot(t1)).abs() > lim {
                zones.push((cum[i] - dist, cum[i] + dist));
                count += 1;
            }
        }
        if let Seg::Arc { r, .. } = segs[i]
            && r < min_r
        {
            zones.push((cum[i] - dist, cum[i + 1] + dist));
            count += 1;
        }
    }
    // A closed outline also turns where it meets its own start: lock on both sides of that.
    let (first, last) = (cut.profile_start, cut.profile_end.min(segs.len()) - 1);
    if last > first && segs[last].end().near(segs[first].start(), 1e-6) {
        let t0 = segs[last].tangent(1.0);
        let t1 = segs[first].tangent(0.0);
        if t0.cross(t1).atan2(t0.dot(t1)).abs() > lim {
            zones.push((p1 - dist, p1 + dist));
            zones.push((p0 - dist, p0 + dist));
            count += 1;
        }
    }
    if zones.is_empty() {
        return 0;
    }
    zones.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = vec![];
    for (a, b) in zones {
        let (a, b) = (a.max(p0), b.min(p1));
        if b - a < 1e-6 {
            continue;
        }
        match merged.last_mut() {
            Some(m) if a <= m.1 + 1e-6 => m.1 = m.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    // Rebuild the moves, splitting at zone edges, and note which pieces are locked.
    let locked_at = |s: f64| merged.iter().any(|z| s > z.0 + 1e-9 && s < z.1 - 1e-9);
    let mut moves = vec![];
    let mut flags = vec![];
    let (mut ps, mut pe) = (cut.profile_start, cut.profile_end);
    for (i, sg) in segs.iter().enumerate() {
        if i == cut.profile_start {
            ps = moves.len();
        }
        if i == cut.profile_end {
            pe = moves.len();
        }
        let (s0, s1) = (cum[i], cum[i + 1]);
        let mut cuts_at: Vec<f64> = merged.iter().flat_map(|z| [z.0, z.1]).filter(|&x| x > s0 + 1e-6 && x < s1 - 1e-6).collect();
        cuts_at.sort_by(|a, b| a.total_cmp(b));
        let mut rest = *sg;
        let mut from = s0;
        for x in cuts_at {
            let len = rest.length();
            let t = (x - from) / len.max(1e-12);
            let (b1, b2) = rest.split_bulges(t);
            let m = rest.at(t);
            let first = Seg::new(rest.start(), m, b1);
            flags.push(locked_at((from + x) * 0.5));
            moves.push(seg_move(&first));
            rest = Seg::new(m, rest.end(), b2);
            from = x;
        }
        flags.push(locked_at((from + s1) * 0.5));
        moves.push(seg_move(&rest));
    }
    if cut.profile_end >= segs.len() {
        pe = moves.len();
    }
    let mut ranges = vec![];
    let mut k = 0;
    while k < flags.len() {
        if flags[k] {
            let st = k;
            while k < flags.len() && flags[k] {
                k += 1;
            }
            ranges.push((st, k));
        } else {
            k += 1;
        }
    }
    // A lock that runs to the end of the outline stays on through the overcut and lead-out:
    // they go back over the start corner, and THC switching on there would dive the torch.
    let total = moves.len();
    for r in &mut ranges {
        if r.1 >= pe && r.1 < total {
            r.1 = total;
        }
    }
    cut.moves = moves;
    cut.profile_start = ps;
    cut.profile_end = pe;
    cut.thc_lock = ranges;
    count
}

/// Remove outline stretches that an earlier cut already ran along (both directions count).
/// Returns (shared stretches removed, length saved).
fn common_line(cuts: &mut Vec<Cut>, from: usize, kerf: f64) -> (usize, f64) {
    let tol = (kerf * 0.05).clamp(0.01, 0.1);
    let min_piece = (kerf * 2.0).max(1.0);
    let mut done: Vec<(V2, V2)> = vec![];
    let mut out: Vec<Cut> = cuts.drain(from..).collect();
    let mut result: Vec<Cut> = vec![];
    let (mut spans, mut saved) = (0usize, 0.0);
    for cut in out.drain(..) {
        if cut.kind != CutKind::Outer || cut.mark || cut.restart || cut.pause_after {
            result.push(cut);
            continue;
        }
        let segs = cut.segs();
        let profile: Vec<Seg> = segs[cut.profile_start..cut.profile_end.min(segs.len())].to_vec();
        // Covered parameter ranges per profile segment.
        let mut covered: Vec<Vec<(f64, f64)>> = vec![vec![]; profile.len()];
        let mut any = false;
        for (i, sg) in profile.iter().enumerate() {
            let Seg::Line { a, b } = *sg else { continue };
            let d = b - a;
            let len = d.len();
            if len < tol {
                continue;
            }
            let dir = d * (1.0 / len);
            for &(p, q) in &done {
                let e = q - p;
                let el = e.len();
                if el < tol || (dir.cross(e) / el).abs() > 1e-3 {
                    continue;
                }
                if dir.cross(p - a).abs() > tol || dir.cross(q - a).abs() > tol {
                    continue;
                }
                let tp_ = dir.dot(p - a) / len;
                let tq = dir.dot(q - a) / len;
                let (t0, t1) = (tp_.min(tq).max(0.0), tp_.max(tq).min(1.0));
                if (t1 - t0) * len > tol * 4.0 {
                    covered[i].push((t0, t1));
                    any = true;
                }
            }
        }
        for sg in &profile {
            if let Seg::Line { a, b } = *sg {
                done.push((a, b));
            }
        }
        // Merge overlapping ranges (an edge can be covered by more than one earlier line).
        for cov in covered.iter_mut() {
            cov.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut merged: Vec<(f64, f64)> = vec![];
            for &(a0, a1) in cov.iter() {
                match merged.last_mut() {
                    Some(m) if a0 <= m.1 + 1e-9 => m.1 = m.1.max(a1),
                    _ => merged.push((a0, a1)),
                }
            }
            *cov = merged;
        }
        if !any {
            result.push(cut);
            continue;
        }
        // Walk the outline collecting the uncovered stretches.
        let mut pieces: Vec<Vec<Seg>> = vec![];
        let mut cur: Vec<Seg> = vec![];
        let mut starts_open = true; // does the first piece start at the outline's start?
        let mut in_cov = false;
        for (i, sg) in profile.iter().enumerate() {
            let cov = std::mem::take(&mut covered[i]);
            if cov.is_empty() {
                cur.push(*sg);
                in_cov = false;
                continue;
            }
            let Seg::Line { a, b } = *sg else { unreachable!() };
            let at = |t: f64| a + (b - a) * t;
            let mut t = 0.0;
            for (c0, c1) in cov {
                if c0 > t + 1e-9 {
                    cur.push(Seg::Line { a: at(t), b: at(c0) });
                    in_cov = false;
                }
                if !cur.is_empty() {
                    pieces.push(std::mem::take(&mut cur));
                } else if pieces.is_empty() {
                    starts_open = false;
                }
                if !in_cov {
                    spans += 1;
                }
                in_cov = true;
                saved += (c1 - c0.max(t)) * (b - a).len();
                t = c1;
            }
            if t < 1.0 - 1e-9 {
                cur.push(Seg::Line { a: at(t), b });
                in_cov = false;
            }
        }
        if in_cov && !starts_open {
            // The outline began part-way along a shared edge: that's one edge, not two.
            spans -= 1;
        }
        if !cur.is_empty() {
            // The outline is a loop: the tail joins the first piece if that one began at the start.
            if starts_open && !pieces.is_empty() {
                let mut head = pieces.remove(0);
                cur.append(&mut head);
            }
            pieces.push(cur);
        }
        for piece in pieces {
            let len: f64 = piece.iter().map(|s| s.length()).sum();
            if len < min_piece {
                saved += len;
                continue;
            }
            let moves: Vec<Move> = piece
                .iter()
                .map(|s| match *s {
                    Seg::Line { b, .. } => Move::Line { to: b },
                    Seg::Arc { b, c, sweep, .. } => Move::Arc { to: b, c, ccw: sweep > 0.0 },
                })
                .collect();
            let n = moves.len();
            result.push(Cut { pierce: piece[0].start(), moves, profile_start: 0, profile_end: n, edge_start: true, ..cut.clone() });
        }
    }
    cuts.extend(result);
    (spans, saved)
}

/// Does a closed polygon cross itself? (Checked for shapes up to a few thousand points.)
fn self_crosses(poly: &[V2]) -> bool {
    let mut pts: Vec<V2> = poly.to_vec();
    if pts.len() > 2 && pts[0].near(*pts.last().unwrap(), 1e-9) {
        pts.pop();
    }
    let n = pts.len();
    if !(4..=3000).contains(&n) {
        return false;
    }
    let cross = |o: V2, a: V2, b: V2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let bbs: Vec<BBox> = (0..n).map(|i| BBox::from_pts(pts[i], pts[(i + 1) % n])).collect();
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue; // neighbours through the closing point
            }
            if !bbs[i].intersects(&bbs[j]) {
                continue;
            }
            let (c, d) = (pts[j], pts[(j + 1) % n]);
            let (d1, d2, d3, d4) = (cross(c, d, a), cross(c, d, b), cross(a, b, c), cross(a, b, d));
            // Proper crossing only (touching at a point isn't reported).
            if ((d1 > 1e-9 && d2 < -1e-9) || (d1 < -1e-9 && d2 > 1e-9)) && ((d3 > 1e-9 && d4 < -1e-9) || (d3 < -1e-9 && d4 > 1e-9)) {
                return true;
            }
        }
    }
    false
}

fn generate_op_cuts(doc: &Document, oi: usize, op: &Operation, cursor: &mut V2, tp: &mut Toolpath) {
    let mut items: Vec<Item> = vec![];
    // Open paths, and whether the user chose which end each starts from.
    let mut opens: Vec<(Id, Contour, bool)> = vec![];
    for e in &doc.entities {
        // All-layers operations skip reference layers (bend lines, notes…); naming a layer
        // explicitly cuts it anyway.
        let layer_cut = doc.layer(e.layer).is_none_or(|l| l.cut);
        if (op.layers.is_empty() && !layer_cut) || (!op.layers.is_empty() && !op.layers.contains(&e.layer)) {
            continue;
        }
        for c in &e.contours {
            let mut c = c.clone();
            c.cleanup(1e-5);
            if c.verts.len() < 2 && !(c.closed && c.verts.len() == 2) {
                continue;
            }
            if !c.closed && c.verts.len() > 2 && c.start().near(c.end(), 0.01) {
                c.verts.pop();
                c.closed = true;
            }
            let hint = e.start_hints.iter().map(|h| (*h, c.distance(*h))).filter(|(_, d)| *d < 6.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
            // Closed shapes cut on the line still go through the inside/outside tree, so holes
            // are cut before the part around them falls free; only the kerf offset is zero.
            if !c.closed {
                if let Some(h) = hint
                    && c.end().dist(h) < c.start().dist(h)
                {
                    c.reverse();
                }
                opens.push((e.id, c, hint.is_some()));
                continue;
            }
            let poly = c.flatten(0.05);
            let bbox = c.bbox();
            let area = c.area().abs();
            if area < 1e-6 {
                // A figure-8 / bow-tie loop has no area: say so instead of dropping it silently.
                if bbox.w() > 0.1 && bbox.h() > 0.1 {
                    tp.warn(format!("A shape near {} crosses itself (figure 8) and wasn't cut: redraw it or use Modify ▸ Combine ▸ Weld overlaps", at_text(doc.units, bbox.center())), vec![e.id]);
                }
                continue;
            }
            if self_crosses(&poly) {
                tp.warn(format!("A shape near {} crosses itself: only part of it may be cut correctly. Redraw it or use Modify ▸ Combine ▸ Weld overlaps to clean it up", at_text(doc.units, bbox.center())), vec![e.id]);
            }
            items.push(Item { at: 0, entity: e.id, contour: c, poly, bbox, area, parent: None, depth: 0, children: vec![], hint, lead: e.lead_in });
        }
    }

    // The same outline twice (common in downloaded DXFs) would be cut twice, once as a hole:
    // keep one and say so.
    let mut copies: Vec<Id> = vec![];
    let copy_of = region::duplicates(&items.iter().map(|i| &i.contour).collect::<Vec<_>>());
    let mut k = 0;
    items.retain(|it| {
        k += 1;
        copy_of[k - 1].is_none() || {
            copies.push(it.entity);
            false
        }
    });
    let copy_of = region::duplicates(&opens.iter().map(|o| &o.1).collect::<Vec<_>>());
    let mut k = 0;
    opens.retain(|o| {
        k += 1;
        copy_of[k - 1].is_none() || {
            copies.push(o.0);
            false
        }
    });
    if !copies.is_empty() {
        tp.warn(format!("{} path(s) sat exactly on top of another and are cut once. Modify ▸ Combine ▸ Remove duplicates removes the extra copies.", copies.len()), copies);
    }

    // What's inside what. Largest first, so parts come before what's in them.
    items.sort_by(|a, b| b.area.total_cmp(&a.area));
    let nest = region::nesting(&items.iter().map(|i| &i.contour).collect::<Vec<_>>());
    for i in 0..items.len() {
        items[i].at = i;
        items[i].parent = nest.parent[i];
        items[i].depth = nest.depth[i];
        if let Some(p) = nest.parent[i] {
            items[p].children.push(i);
        }
    }

    // Parts cut by another operation (holes given their own layer and speed, say): a hole is
    // still a hole of the part around it, wherever that part is cut.
    let mut others: Vec<Contour> = vec![];
    {
        // (the first operation that cuts it, …)
        let mut around_loops: Vec<(usize, Vec<V2>, BBox, f64)> = vec![];
        let mut first_op = vec![];
        for e in &doc.entities {
            let ops = crate::check::ops_cutting(doc, e.layer);
            // (Etched lines aren't parts.)
            let Some(&oj) = ops.iter().find(|&&oj| doc.operations[oj].side != CutSide::OnLine) else { continue };
            if ops.contains(&oi) {
                continue;
            }
            for c in e.contours.iter().filter(|c| c.closed && c.verts.len() >= 2 && c.area().abs() > 1e-6) {
                others.push(c.clone());
                first_op.push(oj);
            }
        }
        // One drawn twice is still one part, or its holes would count as parts.
        let copy_of = region::duplicates(&others);
        for (k, c) in others.iter().enumerate().filter(|(k, _)| copy_of[*k].is_none()) {
            around_loops.push((first_op[k], c.flatten(0.1), c.bbox(), c.area().abs()));
        }
        if !around_loops.is_empty() {
            let mut late = vec![];
            let ix = BoxIndex::new(around_loops.iter().map(|x| x.2).collect());
            for it in items.iter_mut() {
                let probe = it.contour.seg(0).at(0.5);
                let around: Vec<usize> = ix.at(probe).into_iter().map(|k| &around_loops[k]).filter(|(_, poly, bb, a)| *a > it.area && bb.contains_box(&it.bbox) && point_in_poly(poly, probe)).map(|x| x.0).collect();
                it.depth += around.len();
                if around.len() % 2 == 1 && around.iter().any(|&oj| oj < oi) {
                    late.push(it.entity);
                }
            }
            if !late.is_empty() {
                tp.warn(format!(
                    "{} hole(s) in operation \"{}\" are in parts an earlier operation cuts free first: move \"{}\" above it in the Operations list so the holes are cut while the part is still held.",
                    late.len(), op.name, op.name
                ), late);
            }
        }
    }

    // Separate parts that overlap would both be cut, each through the other.
    {
        let roots: Vec<usize> = (0..items.len()).filter(|&i| items[i].parent.is_none()).collect();
        let ix = BoxIndex::new(roots.iter().map(|&i| items[i].bbox).collect());
        let mut overlaps = 0;
        let mut which = vec![];
        for (k, &i) in roots.iter().enumerate() {
            for j in ix.touching(&items[i].bbox).into_iter().filter(|&n| n > k).map(|n| roots[n]) {
                let step = |n: usize| (n / 64).max(1);
                let hit = items[j].poly.iter().step_by(step(items[j].poly.len())).any(|p| point_in_poly(&items[i].poly, *p))
                    || items[i].poly.iter().step_by(step(items[i].poly.len())).any(|p| point_in_poly(&items[j].poly, *p));
                if hit {
                    overlaps += 1;
                    which.extend([items[i].entity, items[j].entity]);
                }
            }
        }
        if overlaps > 0 {
            tp.warn(format!("{overlaps} pair(s) of parts overlap and will cut into each other: move them apart, nest, or Modify ▸ Combine ▸ Union them into one part"), which);
        }
    }

    let ix = BoxIndex::new(items.iter().map(|i| i.bbox).collect());
    let others_ix = BoxIndex::new(others.iter().map(|c| c.bbox()).collect());
    let ctx = Ctx { op, oi, items: &items, ix, others, others_ix, thickness: doc.sheet.thickness, units: doc.units, no_lead: Default::default() };

    // Open paths first (etching / marking happens before parts can move).
    let mut open_left: Vec<usize> = (0..opens.len()).collect();
    while !open_left.is_empty() {
        let (k, _) = open_left
            .iter()
            .enumerate()
            .map(|(k, &i)| {
                let (_, c, fixed) = &opens[i];
                let to_start = c.start().dist(*cursor);
                let d = if *fixed { to_start } else { to_start.min(c.end().dist(*cursor)) };
                (k, d)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        let i = open_left.swap_remove(k);
        let (id, c, fixed) = &opens[i];
        let mut c = c.clone();
        if !fixed && c.end().dist(*cursor) < c.start().dist(*cursor) {
            c.reverse();
        }
        if let Some(cut) = ctx.open_cut(*id, c, cursor) {
            *cursor = cut.end();
            tp.cuts.push(cut);
        }
    }

    // Parts: top-level contours ordered nearest-neighbour; each part cuts its holes (and anything
    // inside those holes) first.
    let mut roots: Vec<usize> = (0..items.len()).filter(|&i| items[i].parent.is_none()).collect();
    match op.order {
        CutOrder::Nearest => {
            while !roots.is_empty() {
                let k = nearest(&items, &roots, *cursor);
                let i = roots.swap_remove(k);
                ctx.cut_part(&items, i, cursor, tp);
            }
        }
        order => {
            let ordered = order_roots(&items, roots, *cursor, order);
            for i in ordered {
                ctx.cut_part(&items, i, cursor, tp);
            }
        }
    }
    let bare = ctx.no_lead.take();
    if !bare.is_empty() {
        tp.warn(format!("{} cut(s) had no room for a lead-in and pierce right on the outline (a pierce mark on the part): leave more space round them", bare.len()), bare);
    }
}

fn order_roots(items: &[Item], mut roots: Vec<usize>, start: V2, order: CutOrder) -> Vec<usize> {
    let c = |i: usize| items[i].bbox.center();
    match order {
        CutOrder::LeftToRight => {
            roots.sort_by(|&a, &b| items[a].bbox.min.x.total_cmp(&items[b].bbox.min.x).then(items[a].bbox.min.y.total_cmp(&items[b].bbox.min.y)));
            roots
        }
        CutOrder::BottomToTop => {
            roots.sort_by(|&a, &b| items[a].bbox.min.y.total_cmp(&items[b].bbox.min.y).then(items[a].bbox.min.x.total_cmp(&items[b].bbox.min.x)));
            roots
        }
        _ => {
            // Nearest neighbour on part centres, then 2-opt.
            let mut route = vec![];
            let mut pos = start;
            let mut left = roots;
            while !left.is_empty() {
                let (k, _) = left.iter().enumerate().map(|(k, &i)| (k, c(i).dist(pos))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                let i = left.swap_remove(k);
                pos = c(i);
                route.push(i);
            }
            let n = route.len();
            if n < 4 {
                return route;
            }
            let pt = |k: usize, route: &[usize]| if k == 0 { start } else { c(route[k - 1]) };
            // A fixed amount of trying, so thousands of loose parts don't freeze the window.
            let mut tries = 20_000_000usize;
            for _pass in 0..30 {
                let mut improved = false;
                for i in 1..n {
                    if tries < n {
                        return route;
                    }
                    tries -= n - i;
                    for j in i + 1..=n {
                        // Reverse route[i-1..j-1] (open path from `start`).
                        let a = pt(i - 1, &route);
                        let b = c(route[i - 1]);
                        let cc = c(route[j - 1]);
                        let d = if j < n { Some(c(route[j])) } else { None };
                        let before = a.dist(b) + d.map_or(0.0, |d| cc.dist(d));
                        let after = a.dist(cc) + d.map_or(0.0, |d| b.dist(d));
                        if after + 1e-9 < before {
                            route[i - 1..j].reverse();
                            improved = true;
                        }
                    }
                }
                if !improved {
                    break;
                }
            }
            route
        }
    }
}

/// Cut a closed outer profile into pieces separated by `tabs` uncut micro-joints. Every piece
/// after the first starts with a short straight lead-in from the scrap side (`lead` long), so
/// its pierce crater isn't on the part's edge. `fits` says whether such a lead (pierce, end) is
/// clear of everything else on the sheet.
fn split_tabs(cut: Cut, tabs: u32, width: f64, lead: f64, fits: impl Fn(V2, V2) -> bool) -> Vec<Cut> {
    let segs = cut.segs();
    let profile: Vec<Seg> = segs[cut.profile_start..cut.profile_end].to_vec();
    // The whole outline, to tell the part side from the scrap side.
    let ring: Vec<V2> = profile.iter().flat_map(|s| {
        let n = if matches!(s, Seg::Arc { .. }) { 16 } else { 1 };
        (0..n).map(move |k| s.at(k as f64 / n as f64))
    }).collect();
    let total: f64 = profile.iter().map(|s| s.length()).sum();
    let n = tabs as f64;
    if total < width * n * 4.0 || width <= 0.0 {
        return vec![cut];
    }
    // Gap centres evenly spaced, offset half a pitch so none sits on the lead-in.
    let gaps: Vec<(f64, f64)> = (0..tabs).map(|k| {
        let c = total * (k as f64 + 0.5) / n;
        (c - width / 2.0, c + width / 2.0)
    }).collect();
    let mut keep = vec![];
    let mut a = 0.0;
    for (g0, g1) in &gaps {
        keep.push((a, *g0));
        a = *g1;
    }
    keep.push((a, total));
    let mut out = vec![];
    let last = keep.len() - 1;
    for (k, (a, b)) in keep.into_iter().enumerate() {
        let piece = slice_segs(&profile, a, b);
        if piece.is_empty() {
            continue;
        }
        let mut moves: Vec<Move> = vec![];
        let (pierce, profile_start) = if k == 0 {
            moves.extend_from_slice(&cut.moves[..cut.profile_start]);
            (cut.pierce, cut.profile_start)
        } else {
            let s0 = piece[0].start();
            let t = piece[0].tangent(0.0);
            // Square off the outline, on whichever side isn't the part.
            let n = t.perp();
            let out = if point_in_poly(&ring, s0 + n * lead.max(0.5) * 0.5) { -n } else { n };
            let from = [1.0, 0.75, 0.5].map(|f| s0 + out * (lead * f)).into_iter().find(|&p| lead > 1e-6 && !point_in_poly(&ring, p) && fits(p, s0));
            if let Some(p) = from {
                moves.push(Move::Line { to: s0 });
                (p, 1)
            } else {
                (s0, 0)
            }
        };
        moves.extend(piece.iter().map(seg_move));
        let profile_end = moves.len();
        if k == last {
            moves.extend_from_slice(&cut.moves[cut.profile_end..]);
        }
        out.push(Cut {
            pierce,
            moves,
            profile_start,
            profile_end,
            restart: k > 0,
            pause_after: k < last,
            ..cut.clone()
        });
    }
    out
}

/// Sub-path of `segs` between arc lengths a and b.
fn slice_segs(segs: &[Seg], a: f64, b: f64) -> Vec<Seg> {
    let mut out = vec![];
    let mut s0 = 0.0;
    for seg in segs {
        let l = seg.length();
        let s1 = s0 + l;
        if s1 > a + 1e-9 && s0 < b - 1e-9 && l > 1e-12 {
            let t0 = ((a - s0) / l).clamp(0.0, 1.0);
            let t1 = ((b - s0) / l).clamp(0.0, 1.0);
            let sub = match *seg {
                Seg::Line { a: p, b: q } => Seg::Line { a: p.lerp(q, t0), b: p.lerp(q, t1) },
                Seg::Arc { c, r, start, sweep, .. } => {
                    let st = start + sweep * t0;
                    let sw = sweep * (t1 - t0);
                    Seg::Arc { a: c + V2::from_angle(st) * r, b: c + V2::from_angle(st + sw) * r, c, r, start: st, sweep: sw }
                }
            };
            out.push(sub);
        }
        s0 = s1;
    }
    out
}

fn nearest(items: &[Item], list: &[usize], cursor: V2) -> usize {
    let mut best = 0;
    let mut bd = f64::INFINITY;
    for (k, &i) in list.iter().enumerate() {
        // Cheap bbox distance first, then exact.
        let bb = &items[i].bbox;
        let dx = (bb.min.x - cursor.x).max(cursor.x - bb.max.x).max(0.0);
        let dy = (bb.min.y - cursor.y).max(cursor.y - bb.max.y).max(0.0);
        let lower = dx.hypot(dy);
        if lower > bd {
            continue;
        }
        let d = items[i].contour.distance(cursor);
        if d < bd {
            bd = d;
            best = k;
        }
    }
    best
}

struct Ctx<'a> {
    op: &'a Operation,
    oi: usize,
    items: &'a [Item],
    thickness: f64,
    /// Cuts where no lead-in fitted, so the torch pierces right on the outline.
    no_lead: std::cell::RefCell<Vec<Id>>,
    /// Finds the items near a point.
    ix: BoxIndex,
    /// Outlines that only other operations cut, to keep leads off them.
    others: Vec<Contour>,
    others_ix: BoxIndex,
    units: crate::doc::Units,
}

/// Per-cut handling resolved from the hole size groups.
#[derive(Clone, Debug)]
struct Treat {
    group: String,
    action: HoleAction,
    feed_pct: f64,
    thc_off: bool,
    center_pierce: bool,
    lead_out: bool,
    small: bool,
    undersize_d: f64,
}

impl Treat {
    fn normal() -> Treat {
        Treat { group: String::new(), action: HoleAction::Normal, feed_pct: 100.0, thc_off: false, center_pierce: false, lead_out: true, small: false, undersize_d: 0.0 }
    }
}

impl Ctx<'_> {
    /// Which side of travel the scrap is on: left normally, right when the direction is reversed.
    fn side(&self) -> f64 {
        if self.op.reverse { -1.0 } else { 1.0 }
    }

    fn kind_of(&self, depth: usize) -> CutKind {
        match self.op.side {
            CutSide::Outside => CutKind::Outer,
            CutSide::Inside => CutKind::Hole,
            CutSide::OnLine | CutSide::Auto => {
                if depth.is_multiple_of(2) {
                    CutKind::Outer
                } else {
                    CutKind::Hole
                }
            }
        }
    }

    fn cut_part(&self, items: &[Item], i: usize, cursor: &mut V2, tp: &mut Toolpath) {
        // Children of i are at depth+1 (holes when i is an outer). Their children (islands) must be
        // cut before the hole that frees them.
        let mut kids = items[i].children.clone();
        while !kids.is_empty() {
            let k = nearest(items, &kids, *cursor);
            let h = kids.swap_remove(k);
            self.cut_part(items, h, cursor, tp);
        }
        let kind = self.kind_of(items[i].depth);
        self.closed_cut(&items[i], kind, cursor, tp);
    }

    /// The size group (if any) for a hole of this size.
    fn treat_for(&self, kind: CutKind, size: f64, round: bool) -> Treat {
        let op = self.op;
        // Etching on the line never turns a marked circle into a pilot hole or a drill mark.
        if kind != CutKind::Hole || op.side == CutSide::OnLine {
            return Treat::normal();
        }
        {
            let kerf = op.tool.kerf;
            let mut rules: Vec<&HoleRule> = op.hole_rules.iter().filter(|r| r.enabled).collect();
            rules.sort_by(|a, b| a.limit_mm(kerf, self.thickness).total_cmp(&b.limit_mm(kerf, self.thickness)));
            if let Some(r) = rules.into_iter().find(|r| size < r.limit_mm(kerf, self.thickness) - 1e-3 && (round || !r.circles_only)) {
                return Treat {
                    group: r.name.clone(),
                    action: r.action,
                    feed_pct: r.feed_pct,
                    thc_off: r.thc_off,
                    center_pierce: r.center_pierce,
                    lead_out: r.lead_out,
                    small: true,
                    undersize_d: r.undersize_d,
                };
            }
        }
        Treat::normal()
    }

    fn closed_cut(&self, item: &Item, kind: CutKind, cursor: &mut V2, tp: &mut Toolpath) {
        let op = self.op;
        // On the line: no kerf offset (etching, or a drawing that already allows for the kerf).
        let half = if op.side == CutSide::OnLine { 0.0 } else { op.tool.kerf * 0.5 };
        let size = item.bbox.w().max(item.bbox.h());
        let circle = if kind == CutKind::Hole { circle_of(&item.contour) } else { None };
        let mut treat = self.treat_for(kind, size, circle.is_some());
        if treat.small {
            match tp.groups.iter_mut().find(|g| g.0 == treat.group) {
                Some(g) => g.3 += 1,
                None => tp.groups.push((treat.group.clone(), treat.action, treat.feed_pct, 1)),
            }
        }
        if kind == CutKind::Hole && treat.small {
            let target = if treat.action == HoleAction::Undersize { circle.map(|(_, r)| treat.undersize_d.min(r * 2.0)) } else { None };
            tp.holes.push(HoleInfo { entity: item.entity, at: circle.map(|c| c.0).unwrap_or(item.bbox.center()), size, round: circle.is_some(), group: treat.group.clone(), action: treat.action, cut_d: target });
        }
        // Undersize: cut the smaller circle instead, at the same centre.
        let drawn = item.bbox;
        let undersized;
        let item = if treat.action == HoleAction::Undersize
            && let Some((c, r)) = circle
        {
            let tr = treat.undersize_d * 0.5;
            treat.action = HoleAction::Normal;
            treat.center_pierce = true;
            treat.lead_out = false;
            if tr < r - 1e-6 {
                if tr - half < half * 0.5 {
                    // Smaller than the torch can trace: a pierce hole (reported as a drill mark).
                    treat.action = HoleAction::Mark;
                } else {
                    tp.adjusted.push(Adjustment { op: self.oi, entity: item.entity, at: c, size, kind: AdjustKind::Undersize, group: treat.group.clone(), bbox: item.bbox });
                }
                let cc = Contour::circle(c, tr);
                undersized = Item { at: item.at, entity: item.entity, poly: cc.flatten(0.05), bbox: cc.bbox(), area: cc.area().abs(), contour: cc, parent: item.parent, depth: item.depth, children: vec![], hint: None, lead: None };
                &undersized
            } else {
                item
            }
        } else {
            if treat.action == HoleAction::Undersize {
                treat.action = HoleAction::Normal; // not round: never reached (circles_only), but be safe
            }
            item
        };
        let adjust = |tp: &mut Toolpath, kind_adj: AdjustKind, group: &str| {
            tp.adjusted.push(Adjustment { op: self.oi, entity: item.entity, at: drawn.center(), size, kind: kind_adj, group: group.to_string(), bbox: drawn });
        };
        // A whole part smaller than the kerf (a speck left by tracing or an SVG export) can't be
        // cut out: the torch would burn it away, and the compensated loop plus leads draws a
        // little hook on whatever it sits on. Leave it, and say so.
        if kind == CutKind::Outer && item.bbox.w().max(item.bbox.h()) < op.tool.kerf {
            adjust(tp, AdjustKind::Skipped, "Specks smaller than the kerf");
            return;
        }
        match treat.action {
            HoleAction::Skip => {
                adjust(tp, AdjustKind::Skipped, &treat.group);
                return;
            }
            HoleAction::Mark => {
                let c = item.contour.centroid();
                let c = if point_in_poly(&item.poly, c) { c } else { item.bbox.center() };
                tp.cuts.push(Cut { op: self.oi, entity: item.entity, kind, pierce: c, moves: vec![], profile_start: 0, profile_end: 0, feed: op.tool.feed, thc: false, small_hole: true, mark: true, restart: false, pause_after: false, edge_start: false, thc_lock: vec![] });
                adjust(tp, AdjustKind::Marked, &treat.group);
                *cursor = c;
                return;
            }
            _ => {}
        }
        // Kerf compensation, falling back step by step when the feature is too small for it.
        let comp_for = |f: f64| -> Vec<Contour> {
            match kind {
                CutKind::Outer => offset_outward(&item.contour, half * f),
                CutKind::Hole => {
                    if f <= 0.0 {
                        vec![item.contour.clone()]
                    } else {
                        offset_outward(&item.contour, -half * f)
                    }
                }
                CutKind::Open => vec![item.contour.clone()],
            }
        };
        let mut factor = if treat.action == HoleAction::OnLine { 0.0 } else { 1.0 };
        let mut comp = comp_for(factor);
        if comp.is_empty() && kind == CutKind::Hole {
            // Never silently drop a detail: shrink compensation until it fits.
            for f in [0.75, 0.5, 0.25, 0.0] {
                comp = comp_for(f);
                if !comp.is_empty() {
                    factor = f;
                    break;
                }
            }
            if treat.action == HoleAction::Normal {
                // Automatic fallback: treat it like a best-effort tiny hole.
                treat = Treat { group: if treat.group.is_empty() { "Automatic (too small for kerf)".into() } else { treat.group.clone() }, action: HoleAction::BestEffort, feed_pct: treat.feed_pct.min(50.0), thc_off: true, center_pierce: true, lead_out: false, small: true, undersize_d: 0.0 };
            }
        }
        if comp.is_empty() {
            let u = self.units;
            tp.warn(format!("A shape ({} × {} {} near {}) could not be cut", u.fmt(item.bbox.w()), u.fmt(item.bbox.h()), u.suffix(), at_text(u, item.bbox.center())), vec![item.entity]);
            adjust(tp, AdjustKind::Skipped, &treat.group);
            return;
        }
        if kind == CutKind::Hole {
            if factor <= 0.0 {
                adjust(tp, AdjustKind::OnLine, &treat.group);
            } else if factor < 1.0 {
                adjust(tp, AdjustKind::ReducedComp((factor * 100.0).round() as u8), &treat.group);
            }
        }
        // How far the path keeps from the drawn outline: so must the leads.
        let clear = half * factor;
        if factor >= 1.0 && half > 0.0 {
            for bbox in uncut_gaps(&item.contour, &comp, op.tool.kerf) {
                tp.adjusted.push(Adjustment { op: self.oi, entity: item.entity, at: bbox.center(), size: bbox.w().max(bbox.h()), kind: AdjustKind::ClosedGap, group: "Narrow gaps".into(), bbox });
            }
        }
        // Growing an outline can leave extra loops: pockets inside gaps whose mouth is narrower
        // than the kerf. They're scrap-side loops, so cut them like holes (lead inside the
        // pocket), before the outline, and report them.
        let mut paths: Vec<(Contour, CutKind)> = comp.into_iter().filter(|c| c.closed && c.verts.len() >= 2).map(|c| (c, kind)).collect();
        if kind == CutKind::Hole && paths.len() > 1 {
            adjust(tp, AdjustKind::NarrowNeck, "Narrow gaps");
        }
        if kind == CutKind::Outer && paths.len() > 1 {
            let main = (0..paths.len()).max_by(|&a, &b| paths[a].0.area().abs().total_cmp(&paths[b].0.area().abs())).unwrap();
            let m = paths.remove(main);
            for (c, k) in paths.iter_mut() {
                *k = CutKind::Hole;
                let bb = c.bbox();
                tp.adjusted.push(Adjustment { op: self.oi, entity: item.entity, at: bb.center(), size: bb.w().max(bb.h()), kind: AdjustKind::NarrowGap, group: "Narrow gaps".into(), bbox: bb });
            }
            paths.push(m);
        }
        for (mut path, pkind) in paths {
            if pkind != kind {
                // A pocket: its own little hole.
                let poly = path.flatten(0.05);
                let pocket = Item { at: item.at, entity: item.entity, contour: path.clone(), poly, bbox: path.bbox(), area: path.area().abs(), parent: None, depth: 1, children: vec![], hint: None, lead: None };
                let want_ccw = !op.reverse;
                if path.is_ccw() != want_ccw {
                    path.reverse();
                }
                self.choose_start(&mut path, *cursor);
                let pocket_treat = Treat { lead_out: false, ..treat.clone() };
                let cut = self.build_closed(item.entity, CutKind::Hole, path, &pocket, &pocket_treat, false, 0.0);
                *cursor = cut.end();
                tp.cuts.push(cut);
                continue;
            }
            // Natural direction: CW for outer (part on the right), CCW for holes.
            let want_ccw = (kind == CutKind::Hole) != op.reverse;
            if path.is_ccw() != want_ccw {
                path.reverse();
            }
            let round = is_round(&path);
            let centre = item.contour.centroid();
            let centre_ok = treat.center_pierce && point_in_poly(&item.poly, centre) && !self.on_child(item, centre);
            if let Some(h) = item.hint {
                if let Some((sg, t, _)) = path.closest(h) {
                    path.set_start(sg, t);
                }
            } else if centre_ok && !round {
                // Straight lead from the middle: start at the edge point nearest the centre.
                if let Some((sg, t, _)) = path.closest(centre) {
                    path.set_start(sg, t);
                }
            } else {
                self.choose_start(&mut path, *cursor);
            }
            if item.hint.is_none() && kind != CutKind::Open && !centre_ok {
                self.fit_start(&mut path, item, *cursor, kind, clear);
            }
            let cut = self.build_closed(item.entity, kind, path, item, &treat, centre_ok, clear);
            let small_enough = op.tab_max_size <= 0.0 || item.bbox.w().max(item.bbox.h()) <= op.tab_max_size;
            let pieces = if kind == CutKind::Outer && op.tabs > 0 && small_enough { split_tabs(cut, op.tabs, op.tab_width, (op.tool.kerf * 1.5).max(1.5), |p, to| self.pierce_ok(item, p, kind, clear, p.dist(to), false) && self.lead_clear(&Seg::Line { a: p, b: to }, kind, item, clear)) } else { vec![cut] };
            for cut in pieces {
                *cursor = cut.end();
                tp.cuts.push(cut);
            }
        }
    }

    fn choose_start(&self, path: &mut Contour, cursor: V2) {
        let mode = self.op.start;
        let n = path.seg_count();
        if n == 0 {
            return;
        }
        let corner = || -> Option<usize> {
            // Sharpest tangent discontinuity, preferring the one nearest the cursor among sharp ones.
            let mut best: Option<(usize, f64)> = None;
            for i in 0..n {
                let prev = path.seg((i + n - 1) % n);
                let next = path.seg(i);
                let t0 = prev.tangent(1.0);
                let t1 = next.tangent(0.0);
                let signed = t0.cross(t1).atan2(t0.dot(t1));
                let turn = signed.abs();
                // Only corners that open into the scrap (turning away from the scrap side):
                // there the lead has room. Inside corners would pinch it.
                if turn > 0.5 && signed * self.side() < 0.0 {
                    let score = path.verts[i].p.dist(cursor) - turn * 1.0;
                    if best.is_none_or(|b| score < b.1) {
                        best = Some((i, score));
                    }
                }
            }
            best.map(|b| b.0)
        };
        match mode {
            StartMode::Auto | StartMode::Corner => {
                if let Some(i) = corner() {
                    path.set_start(i, 0.0);
                    return;
                }
                if mode == StartMode::Corner {
                    return;
                }
                if let Some((s, t, _)) = path.closest(cursor) {
                    path.set_start(s, t);
                }
            }
            StartMode::Nearest => {
                if let Some((s, t, _)) = path.closest(cursor) {
                    path.set_start(s, t);
                }
            }
            StartMode::LongestEdge => {
                let mut best = (0usize, -1.0);
                for i in 0..n {
                    let s = path.seg(i);
                    if matches!(s, Seg::Line { .. }) && s.length() > best.1 {
                        best = (i, s.length());
                    }
                }
                if best.1 > 0.0 {
                    path.set_start(best.0, 0.5);
                }
            }
        }
    }

    /// Is `p` within `margin` of another outline (not, for a part, its own holes, nor, for a hole,
    /// the part it's in)? A lead or pierce that close would cut into the neighbour, or into what's
    /// left standing in the hole.
    fn near_other(&self, me: &Item, p: V2, margin: f64, kind: CutKind) -> bool {
        let descends = |mut j: usize| -> bool {
            while let Some(q) = self.items[j].parent {
                if q == me.at {
                    return true;
                }
                j = q;
            }
            false
        };
        self.ix.any(&BBox { min: p, max: p }.expand(margin), |j| {
            j != me.at && !(kind == CutKind::Hole && Some(j) == me.parent) && (kind == CutKind::Hole || !descends(j)) && self.items[j].contour.distance(p) < margin
        }) || self.others_ix.any(&BBox { min: p, max: p }.expand(margin), |j| self.others[j].distance(p) < margin)
    }

    /// Does a lead move stay in scrap, `clear` off the drawn outline (as far as the path itself
    /// keeps)? Samples it (excluding the end that touches the profile).
    fn lead_clear(&self, seg: &Seg, kind: CutKind, item: &Item, clear: f64) -> bool {
        // The lead's own kerf must stay off neighbouring parts.
        let half_kerf = self.op.tool.kerf * 0.5;
        for k in 1..16 {
            let t = k as f64 / 16.0;
            let q = seg.at(t);
            // Within a hair of the outline is fine (the lead joins the path there, and the
            // outline was flattened to 0.05 mm for the inside test). Any further onto the part
            // side would gouge it.
            let off = item.contour.distance(q);
            if kind != CutKind::Open && off < clear - 0.06 {
                return false;
            }
            let near_edge = off < 0.1;
            let ok = match kind {
                CutKind::Hole => (point_in_poly(&item.poly, q) && !self.on_child(item, q)) || near_edge,
                CutKind::Outer => (!point_in_poly(&item.poly, q) || near_edge) && !self.inside_other(item, q),
                CutKind::Open => true,
            };
            if !ok || (kind != CutKind::Open && self.near_other(item, q, half_kerf, kind)) {
                return false;
            }
        }
        true
    }

    /// Can the torch pierce here for a lead `len` long? The pierce blows a crater about a kerf
    /// across: `roomy` keeps all of it off the part and its neighbours, otherwise it's enough
    /// that the cut itself would be.
    fn pierce_ok(&self, item: &Item, p: V2, kind: CutKind, clear: f64, len: f64, roomy: bool) -> bool {
        let kerf = self.op.tool.kerf.max(0.1);
        let (own, other) = if roomy { (kerf * 0.95, kerf) } else { ((clear - 0.06).max((kerf * 0.5).min(len * 0.3)), kerf * 0.5) };
        if kind == CutKind::Open {
            return true;
        }
        let in_scrap = match kind {
            CutKind::Hole => point_in_poly(&item.poly, p) && !self.on_child(item, p),
            _ => !point_in_poly(&item.poly, p) && !self.inside_other(item, p),
        };
        in_scrap && item.contour.distance(p) >= own && !self.near_other(item, p, other, kind)
    }

    /// Is this point on something inside the hole (a part nested in it, an island)?
    fn on_child(&self, hole: &Item, p: V2) -> bool {
        hole.children.iter().any(|&c| self.items[c].bbox.contains(p) && point_in_poly(&self.items[c].poly, p))
    }

    /// Would this point land on another part's material (a neighbour nested close by)?
    fn inside_other(&self, me: &Item, p: V2) -> bool {
        // Depth parity says what's material: inside an even-depth loop and not inside its holes.
        let mut depth_hit: Option<usize> = None;
        for j in self.ix.at(p) {
            let it = &self.items[j];
            if j == me.at {
                continue;
            }
            if point_in_poly(&it.poly, p) {
                depth_hit = Some(depth_hit.map_or(it.depth, |d: usize| d.max(it.depth)));
            }
        }
        // Material if the deepest loop containing p is an outer (even depth), unless that loop is
        // the one we're cutting around (then p is in our own scrap ring, which is fine).
        matches!(depth_hit, Some(d) if d % 2 == 0)
    }

    /// Inside narrow holes (letter strokes, slots) the lead-in must not pierce near the edge:
    /// move the start to where a full-length lead fits, preferring spots near the cursor.
    /// Move the start to where the lead-in fits (full length if anywhere, else shorter): a hole's
    /// pierce inside the hole, an outline's out in the scrap, either way clear of its own walls.
    /// Without this an outline starts nearest the last cut, which can be deep in a narrow tear.
    fn fit_start(&self, path: &mut Contour, item: &Item, cursor: V2, kind: CutKind, clear: f64) {
        let lead = item.lead.unwrap_or(self.op.lead_in);
        if lead.kind == LeadKind::None || lead.length <= 1e-6 {
            return;
        }
        let kerf = self.op.tool.kerf.max(0.1);
        let fits = |s: V2, t: V2, len: f64, roomy: bool| -> bool {
            let (pierce, m) = lead_in_geom(lead.kind, len, lead.angle, s, t, self.side());
            self.pierce_ok(item, pierce, kind, clear, len, roomy) && self.lead_clear(&m.seg(pierce), kind, item, clear)
        };
        if fits(path.start(), path.seg(0).tangent(0.0), lead.length, true) {
            return;
        }
        // Places to start, nearest first.
        let mut spots: Vec<(usize, f64, f64)> = vec![];
        for i in 0..path.seg_count() {
            let seg = path.seg(i);
            let steps = ((seg.length() / (lead.length * 0.5).max(0.5)).ceil() as usize).clamp(1, 12);
            spots.extend((0..steps).map(|k| (k as f64 + 0.5) / steps as f64).map(|t| (i, t, seg.at(t).dist(cursor))));
        }
        // (An outline of thousands of short pieces doesn't need every one tried.)
        let every = spots.len().div_ceil(500).max(1);
        let mut spots: Vec<_> = spots.into_iter().step_by(every).collect();
        spots.sort_by(|a, b| a.2.total_cmp(&b.2));
        // The whole lead if it fits anywhere, else a shorter one, down to about a kerf; then the
        // same again with less room round the pierce.
        for roomy in [true, false] {
            for frac in [1.0, 0.75, 0.5, 0.35, 0.25] {
                let len = lead.length * frac;
                if frac < 1.0 && len < kerf * 0.99 {
                    break;
                }
                let spot = spots.iter().find(|(i, t, _)| {
                    let seg = path.seg(*i);
                    fits(seg.at(*t), seg.tangent(*t), len, roomy)
                });
                if let Some(&(i, t, _)) = spot {
                    path.set_start(i, t);
                    return;
                }
            }
        }
    }

    fn build_closed(&self, entity: Id, kind: CutKind, path: Contour, item: &Item, treat: &Treat, centre_ok: bool, clear: f64) -> Cut {
        let op = self.op;
        let small = treat.small;
        let s = path.start();
        let first = path.seg(0);
        let t_in = first.tangent(0.0);
        let mut moves: Vec<Move> = vec![];
        let feed = op.tool.feed * treat.feed_pct / 100.0;
        let thc = op.tool.thc && !treat.thc_off;

        // --- lead-in
        let mut pierce = s;
        let lead_in = item.lead.unwrap_or(op.lead_in);
        let centre = item.contour.centroid();
        let mut done = false;
        let kerf = op.tool.kerf.max(0.1);
        // A straight line from the centre of a hole to its edge, if it stays inside the hole (a C
        // or L shaped hole can have metal in the way).
        let centre_line_ok = |c: V2| kind == CutKind::Hole && point_in_poly(&item.poly, c) && !self.on_child(item, c) && self.lead_clear(&Seg::new(c, s, 0.0), kind, item, clear);
        if kind == CutKind::Hole && centre_ok && centre.dist(s) > 1e-6 && centre_line_ok(centre) {
            pierce = centre;
            moves.push(Move::Line { to: s });
            done = true;
        }
        if !done && lead_in.kind != LeadKind::None && lead_in.length > 1e-6 {
            // As long as fits, down to about a kerf (any shorter and the pierce is on the line),
            // with room round the pierce if there is any.
            'fit: for roomy in [true, false] {
                for frac in [1.0, 0.75, 0.5, 0.35, 0.25, 0.125, 0.06] {
                    let len = lead_in.length * frac;
                    if frac < 1.0 && len < kerf * 0.99 {
                        break;
                    }
                    let (p, m) = lead_in_geom(lead_in.kind, len, lead_in.angle, s, t_in, self.side());
                    if self.pierce_ok(item, p, kind, clear, len, roomy) && self.lead_clear(&m.seg(p), kind, item, clear) {
                        pierce = p;
                        moves.push(m);
                        done = true;
                        break 'fit;
                    }
                }
            }
            if !done && centre.dist(s) > 1e-6 && centre_line_ok(centre) {
                pierce = centre;
                moves.push(Move::Line { to: s });
                done = true;
            }
            if !done {
                self.no_lead.borrow_mut().push(entity);
            }
        }
        let profile_start = moves.len();
        for seg in path.segs() {
            moves.push(seg_move(&seg));
        }
        let profile_end = moves.len();

        // --- overcut: follow the path again from the start (never more than a quarter of it).
        let mut end = s;
        let mut t_out = path.seg(path.seg_count() - 1).tangent(1.0);
        let overcut = op.overcut.min(path.length() * 0.25);
        if overcut > 1e-6 {
            let mut left = overcut;
            for seg in path.segs() {
                let l = seg.length();
                if l <= 1e-9 {
                    continue;
                }
                if l >= left {
                    let t = left / l;
                    let (b1, _) = seg.split_bulges(t);
                    let sub = Seg::new(seg.start(), seg.at(t), b1);
                    moves.push(seg_move(&sub));
                    end = seg.at(t);
                    t_out = seg.tangent(t);
                    break;
                }
                moves.push(seg_move(&seg));
                end = seg.end();
                t_out = seg.tangent(1.0);
                left -= l;
            }
        }
        // --- lead-out (groups can turn it off: in small holes the slug is gone, nothing to protect).
        let lo = op.lead_out;
        if lo.kind != LeadKind::None && lo.length > 1e-6 && treat.lead_out {
            let mut len = lo.length;
            for _ in 0..4 {
                let (q, m) = lead_out_geom(lo.kind, len, lo.angle, end, t_out, self.side());
                let ok = self.lead_clear(&m.seg(end), kind, item, clear) && (kind == CutKind::Open || item.contour.distance(q) >= clear - 0.06 && !self.near_other(item, q, op.tool.kerf * 0.5, kind))
                    && match kind {
                        CutKind::Hole => point_in_poly(&item.poly, q) && !self.on_child(item, q),
                        _ => !point_in_poly(&item.poly, q) && !self.inside_other(item, q),
                    };
                if ok {
                    moves.push(m);
                    break;
                }
                len *= 0.5;
            }
        }
        Cut { op: self.oi, entity, kind, pierce, moves, profile_start, profile_end, feed, thc, small_hole: small, mark: false, restart: false, pause_after: false, edge_start: false, thc_lock: vec![] }
    }

    fn open_cut(&self, entity: Id, c: Contour, _cursor: &mut V2) -> Option<Cut> {
        if c.seg_count() == 0 {
            return None;
        }
        let op = self.op;
        let mut moves = vec![];
        let pierce = c.start();
        for seg in c.segs() {
            moves.push(seg_move(&seg));
        }
        let n = moves.len();
        Some(Cut { op: self.oi, entity, kind: CutKind::Open, pierce, moves, profile_start: 0, profile_end: n, feed: op.tool.feed, thc: op.tool.thc, small_hole: false, mark: false, restart: false, pause_after: false, edge_start: false, thc_lock: vec![] })
    }
}

/// The stretches of a drawn outline that the cut never gets near: down slots (or, for a hole, out
/// in arms) narrower than the kerf. Sharp points don't count, the torch always rounds those.
fn uncut_gaps(drawn: &Contour, cut: &[Contour], kerf: f64) -> Vec<BBox> {
    let index = |s: &[Seg]| BoxIndex::new(s.iter().map(|s| s.bbox()).collect());
    let walls: Vec<Seg> = drawn.segs().collect();
    let path: Vec<Seg> = cut.iter().flat_map(|c| c.segs()).collect();
    let (walls_ix, path_ix) = (index(&walls), index(&path));
    let kerf = kerf.max(0.1);
    let near = |p: V2, r: f64| path_ix.any(&BBox { min: p, max: p }.expand(r), |j| path[j].closest(p).1 < r);
    // How wide the gap is here, straight across to the other wall.
    let width = |p: V2, across: V2| -> f64 {
        let reach = kerf * 1.2;
        let ray = |d: V2| {
            let ray = Seg::Line { a: p + d * 1e-4, b: p + d * reach };
            walls_ix.touching(&ray.bbox()).into_iter().flat_map(|j| seg_intersections(&ray, &walls[j])).map(|t| t.0 * reach).fold(f64::INFINITY, f64::min)
        };
        ray(across).min(ray(-across))
    };
    // Neighbouring places the torch misses make up one gap.
    struct Run {
        bbox: BBox,
        len: f64,
        deepest: (f64, f64),
        widest: f64,
        open: bool,
    }
    let mut runs: Vec<Run> = vec![];
    let mut starts_missed = false;
    for (i, s) in walls.iter().enumerate() {
        let n = ((s.length() / (kerf * 0.25)).ceil() as usize).clamp(1, 1000);
        for k in 0..n {
            let t = (k as f64 + 0.5) / n as f64;
            let p = s.at(t);
            if near(p, kerf * 2.0) {
                if let Some(r) = runs.last_mut() {
                    r.open = false;
                }
                continue;
            }
            starts_missed |= i == 0 && k == 0;
            let mut depth = kerf * 2.0;
            while depth < 1e4 && !near(p, depth * 1.1) {
                depth *= 1.1;
            }
            if !runs.last().is_some_and(|r| r.open) {
                runs.push(Run { bbox: BBox::EMPTY, len: 0.0, deepest: (0.0, 0.0), widest: 0.0, open: true });
            }
            let r = runs.last_mut().unwrap();
            r.bbox.add(p);
            r.len += s.length() / n as f64;
            let w = width(p, s.tangent(t).perp());
            if w.is_finite() {
                r.widest = r.widest.max(w);
                if depth > r.deepest.0 {
                    r.deepest = (depth, w);
                }
            }
        }
    }
    // The outline is a loop: a gap may run through its start.
    if starts_missed && runs.len() > 1 && runs.last().is_some_and(|r| r.open) {
        let tail = runs.pop().unwrap();
        let head = &mut runs[0];
        head.bbox = head.bbox.union(&tail.bbox);
        head.len += tail.len;
        head.widest = head.widest.max(tail.widest);
        if tail.deepest.0 > head.deepest.0 {
            head.deepest = tail.deepest;
        }
    }
    // A slot is about as wide at its far end as at its mouth; a point closes up.
    runs.into_iter().filter(|r| r.len > kerf && r.widest > 0.0 && r.deepest.1 > r.widest * 0.5).map(|r| r.bbox).collect()
}

fn seg_move(s: &Seg) -> Move {
    match *s {
        Seg::Line { b, .. } => Move::Line { to: b },
        Seg::Arc { b, c, sweep, .. } => Move::Arc { to: b, c, ccw: sweep > 0.0 },
    }
}

/// Lead-in that ends at `s` travelling along `t`, coming from the scrap side: left of travel
/// for `side = 1`, right for `side = -1` (reversed cut direction).
fn lead_in_geom(kind: LeadKind, len: f64, angle_deg: f64, s: V2, t: V2, side: f64) -> (V2, Move) {
    let n = t.perp() * side;
    let a = angle_deg.to_radians();
    match kind {
        LeadKind::Arc => {
            let c = s + n * len;
            let p = c + (s - c).rot(-a * side);
            (p, Move::Arc { to: s, c, ccw: side > 0.0 })
        }
        _ => {
            let p = s - t * (len * a.cos()) + n * (len * a.sin());
            (p, Move::Line { to: s })
        }
    }
}

fn lead_out_geom(kind: LeadKind, len: f64, angle_deg: f64, e: V2, t: V2, side: f64) -> (V2, Move) {
    let n = t.perp() * side;
    let a = angle_deg.to_radians();
    match kind {
        LeadKind::Arc => {
            let c = e + n * len;
            let q = c + (e - c).rot(a * side);
            (q, Move::Arc { to: q, c, ccw: side > 0.0 })
        }
        _ => {
            let q = e + t * (len * a.cos()) + n * (len * a.sin());
            (q, Move::Line { to: q })
        }
    }
}

/// The circle a closed contour is, if it is one: true arcs around one centre, or a polygon
/// whose points all sit on a circle (DXF/SVG circles flattened to many short lines).
pub fn circle_of(c: &Contour) -> Option<(V2, f64)> {
    if !c.closed || c.verts.len() < 2 {
        return None;
    }
    if is_round(c) {
        let bb = c.bbox();
        return Some((bb.center(), (bb.w() + bb.h()) * 0.25));
    }
    if c.verts.len() < 12 || c.verts.iter().any(|v| v.b.abs() > 1e-9) {
        return None;
    }
    let bb = c.bbox();
    let ctr = bb.center();
    let r = (bb.w() + bb.h()) * 0.25;
    if r <= 0.0 || (bb.w() - bb.h()).abs() > r * 0.04 {
        return None;
    }
    c.verts.iter().all(|v| (v.p.dist(ctr) - r).abs() < r * 0.03).then_some((ctr, r))
}

fn is_round(c: &Contour) -> bool {
    if c.verts.is_empty() {
        return false;
    }
    let mut center: Option<(V2, f64)> = None;
    for s in c.segs() {
        match s {
            Seg::Arc { c: cc, r, .. } => match center {
                None => center = Some((cc, r)),
                Some((c0, r0)) => {
                    if !c0.near(cc, 1e-3) || (r0 - r).abs() > 1e-3 {
                        return false;
                    }
                }
            },
            Seg::Line { a, b } => {
                if a.dist(b) > 1e-4 {
                    return false;
                }
            }
        }
    }
    center.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::v2;

    fn doc_with(contours: Vec<Contour>) -> Document {
        let mut d = Document::default();
        let l = d.default_layer();
        for c in contours {
            d.add_entity(l, vec![c], None);
        }
        d.operations.push(Operation::default());
        d
    }

    #[test]
    fn plate_with_hole_cuts_hole_first() {
        let d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0)), Contour::circle(v2(50.0, 50.0), 10.0)]);
        let tp = generate(&d);
        assert_eq!(tp.cuts.len(), 2);
        assert_eq!(tp.cuts[0].kind, CutKind::Hole);
        assert_eq!(tp.cuts[1].kind, CutKind::Outer);
        // Hole path shrinks by half kerf.
        let k = d.operations[0].tool.kerf;
        let hole = &tp.cuts[0];
        let r = hole.moves[hole.profile_start].to().dist(v2(50.0, 50.0));
        assert!((r - (10.0 - k / 2.0)).abs() < 1e-6, "r={r}");
        // Small round hole pierces at its centre.
        assert!(hole.pierce.near(v2(50.0, 50.0), 1e-6));
        // Outer is clockwise: grows by half kerf.
        let outer = &tp.cuts[1];
        let bb = outer.segs()[outer.profile_start..outer.profile_end].iter().fold(BBox::EMPTY, |b, s| b.union(&s.bbox()));
        assert!((bb.w() - (100.0 + k)).abs() < 1e-6);
        // Pierce is outside the part.
        assert!(!Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0)).contains(outer.pierce));
    }

    #[test]
    fn open_lines_start_at_the_end_you_pick() {
        let mut d = Document::default();
        let l = d.default_layer();
        for x in [20.0, 40.0, 60.0] {
            d.add_entity(l, vec![Contour::polyline(&[v2(x, 10.0), v2(x, 90.0)], false)], None);
        }
        d.operations.push(Operation { side: CutSide::OnLine, ..Default::default() });
        // Left alone, every other line runs back down: the shortest way.
        let ends = |d: &Document| generate(d).cuts.iter().map(|c| (c.pierce.y, c.end().y)).collect::<Vec<_>>();
        assert_eq!(ends(&d), [(10.0, 90.0), (90.0, 10.0), (10.0, 90.0)]);
        // A start point holds, whichever way the line was drawn.
        for e in &mut d.entities {
            let x = e.bbox().min.x;
            e.start_hints.push(v2(x, 88.0));
        }
        assert_eq!(ends(&d), [(90.0, 10.0); 3]);
    }

    #[test]
    fn reversed_direction_keeps_leads_in_scrap() {
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0)), Contour::rect(v2(30.0, 30.0), v2(70.0, 70.0))]);
        d.operations[0].reverse = true;
        d.operations[0].hole_rules.clear();
        let tp = generate(&d);
        let outer = Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0));
        let hole = Contour::rect(v2(30.0, 30.0), v2(70.0, 70.0));
        for c in &tp.cuts {
            let material = |p: V2| outer.contains(p) && !hole.contains(p);
            assert!(!material(c.pierce), "pierce on material: {:?} ({:?})", c.pierce, c.kind);
            let last = c.end();
            assert!(!material(last) || outer.distance(last) < 0.5 || hole.distance(last) < 0.5, "lead-out ends on material: {last:?}");
        }
        // Outer goes CCW when reversed.
        let o = tp.cuts.iter().find(|c| c.kind == CutKind::Outer).unwrap();
        let segs = o.segs();
        let area: f64 = segs[o.profile_start..o.profile_end].iter().map(|s| s.start().cross(s.end()) * 0.5).sum();
        assert!(area > 0.0);
    }

    #[test]
    fn start_hint_respected() {
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))]);
        d.entities[0].start_hints.push(v2(60.0, 50.0));
        let tp = generate(&d);
        let c = &tp.cuts[0];
        let start = c.moves[c.profile_start - 1].to();
        assert!(start.dist(v2(60.0, 50.0)) < 2.0, "{start:?}");
    }

    #[test]
    fn leads_avoid_inside_corners() {
        // An L-shaped plate: leads must stay entirely outside it.
        let l = Contour::polyline(&[v2(0.0, 0.0), v2(100.0, 0.0), v2(100.0, 30.0), v2(30.0, 30.0), v2(30.0, 100.0), v2(0.0, 100.0)], true);
        let d = doc_with(vec![l.clone()]);
        let tp = generate(&d);
        let c = &tp.cuts[0];
        let segs = c.segs();
        for s in segs[..c.profile_start].iter().chain(segs[c.profile_end..].iter()) {
            for k in 0..=10 {
                let q = s.at(k as f64 / 10.0);
                assert!(!l.contains(q) || l.distance(q) < 1.0, "lead point {q:?} inside the part");
            }
        }
    }

    #[test]
    fn reference_layers_not_cut() {
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))]);
        let bend = d.layer_named("BEND_UP");
        assert!(!d.layer(bend).unwrap().cut);
        d.add_entity(bend, vec![Contour::line(v2(50.0, 0.0), v2(50.0, 50.0))], None);
        let tp = generate(&d);
        assert_eq!(tp.cuts.len(), 1, "bend line must not be cut");
        // Naming the layer in the operation cuts it on purpose (e.g. an etch op).
        d.operations[0].layers = vec![bend];
        assert_eq!(generate(&d).cuts.len(), 1);
        assert_eq!(generate(&d).cuts[0].kind, CutKind::Open);
    }

    #[test]
    fn tabs_split_outer() {
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0))]);
        d.operations[0].tabs = 3;
        d.operations[0].tab_width = 2.0;
        let tp = generate(&d);
        assert_eq!(tp.cuts.len(), 4);
        assert!(!tp.cuts[0].restart && tp.cuts[0].pause_after);
        assert!(tp.cuts[3].restart && !tp.cuts[3].pause_after);
        // Restarts pierce in the scrap, off the outline, and run in with a short lead.
        let part = Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0));
        for c in &tp.cuts[1..] {
            assert_eq!(c.profile_start, 1);
            assert!(!part.contains(c.pierce) && part.distance(c.pierce) > d.operations[0].tool.kerf, "restart pierce {:?}", c.pierce);
        }
        let cut: f64 = tp.cuts.iter().map(|c| c.segs()[c.profile_start..c.profile_end].iter().map(|s| s.length()).sum::<f64>()).sum();
        let k = d.operations[0].tool.kerf;
        // Outward offset rounds the corners: 4 sides + a full circle of radius k/2.
        let perim = 400.0 + std::f64::consts::PI * k;
        assert!((cut - (perim - 6.0)).abs() < 1e-6, "{cut} vs {}", perim - 6.0);
    }

    #[test]
    fn optimized_order_not_worse() {
        let mut cs = vec![];
        for i in 0..6 {
            for j in 0..6 {
                let x = ((i * 37 + j * 11) % 6) as f64 * 40.0;
                let y = ((j * 23 + i * 7) % 6) as f64 * 40.0;
                cs.push(Contour::rect(v2(x, y), v2(x + 20.0, y + 20.0)));
            }
        }
        let mut d = doc_with(cs);
        let rapids = |d: &Document| generate(d).stats(d, 10000.0, 0.0).rapid_length;
        d.operations[0].order = CutOrder::Nearest;
        let nn = rapids(&d);
        d.operations[0].order = CutOrder::Optimized;
        let opt = rapids(&d);
        assert!(opt <= nn * 1.05, "opt {opt} nn {nn}");
    }

    #[test]
    fn tiny_holes_marked() {
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0)), Contour::circle(v2(50.0, 50.0), 1.5), Contour::circle(v2(20.0, 20.0), 10.0)]);
        let mark = HoleRule { name: "Mark".into(), limit: 5.0, unit: SizeUnit::Length, action: HoleAction::Mark, ..default_hole_rules()[0].clone() };
        d.operations[0].hole_rules = vec![HoleRule { enabled: true, ..mark }];
        let tp = generate(&d);
        assert_eq!(tp.cuts.len(), 3);
        assert_eq!(tp.cuts.iter().filter(|c| c.mark).count(), 1);
        let m = tp.cuts.iter().find(|c| c.mark).unwrap();
        assert!(m.pierce.near(v2(50.0, 50.0), 1e-6) && m.moves.is_empty());
    }

    #[test]
    fn hole_groups_and_best_effort() {
        let k = Tool::default().kerf; // ~1.4 mm
        let plate = Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0));
        let dot = Contour::circle(v2(20.0, 20.0), k * 0.4); // smaller than the kerf → mark
        let small = Contour::circle(v2(40.0, 20.0), k * 0.8); // under 2× kerf → best effort
        let normal = Contour::circle(v2(60.0, 60.0), 8.0);
        let d = doc_with(vec![plate, dot, small, normal]);
        let tp = generate(&d);
        assert_eq!(tp.cuts.iter().filter(|c| c.mark).count(), 1);
        assert_eq!(tp.cuts.len(), 4, "plate + mark + best-effort + normal");
        assert!(tp.adjusted.iter().any(|a| a.kind == AdjustKind::Marked));
        // The best-effort hole is cut slowly with THC off.
        let be = tp.cuts.iter().find(|c| !c.mark && c.kind == CutKind::Hole && c.pierce.near(v2(40.0, 20.0), 1e-6)).unwrap();
        assert!(be.feed < Tool::default().feed * 0.5 && !be.thc);
    }

    #[test]
    fn sub_kerf_hole_never_silently_skipped() {
        let k = Tool::default().kerf;
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(50.0, 50.0)), Contour::circle(v2(25.0, 25.0), k * 0.45)]);
        d.operations[0].hole_rules.clear();
        d.operations[0].hole_rules.clear();
        let tp = generate(&d);
        assert_eq!(tp.cuts.len(), 2, "hole must still be cut");
        assert_eq!(tp.adjusted.len(), 1);
        assert!(matches!(tp.adjusted[0].kind, AdjustKind::ReducedComp(_) | AdjustKind::OnLine));
    }

    #[test]
    fn outer_lead_avoids_neighbour() {
        // Two plates 3 mm apart: lead-ins must not pierce into the neighbour.
        let d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(50.0, 50.0)), Contour::rect(v2(53.0, 0.0), v2(103.0, 50.0))]);
        let tp = generate(&d);
        let a = Contour::rect(v2(0.0, 0.0), v2(50.0, 50.0));
        let b = Contour::rect(v2(53.0, 0.0), v2(103.0, 50.0));
        for c in &tp.cuts {
            assert!(!a.contains(c.pierce) && !b.contains(c.pierce), "pierce {:?}", c.pierce);
            // And the crater stays a kerf clear of the other plate, not just outside it.
            let other = if a.distance(c.pierce) < b.distance(c.pierce) { &b } else { &a };
            let kerf = d.operations[0].tool.kerf;
            assert!(other.distance(c.pierce) >= kerf * 0.99, "pierce {:?} only {:.2} mm from the neighbour", c.pierce, other.distance(c.pierce));
        }
    }

    #[test]
    fn holes_on_their_own_layer_are_still_holes() {
        // Outline on one layer, holes on another with their own operation (slower).
        let mut d = Document::default();
        let outer_l = d.default_layer();
        let holes_l = d.layer_named("Holes");
        d.add_entity(outer_l, vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0))], None);
        d.add_entity(holes_l, vec![Contour::circle(v2(50.0, 50.0), 15.0)], None);
        let mut holes_op = Operation { name: "Holes".into(), layers: vec![holes_l], ..Default::default() };
        holes_op.tool.feed *= 0.6;
        let outer_op = Operation { name: "Outline".into(), layers: vec![outer_l], ..Default::default() };
        d.operations = vec![holes_op, outer_op];
        let tp = generate(&d);
        let hole = tp.cuts.iter().find(|c| c.op == 0).unwrap();
        assert_eq!(hole.kind, CutKind::Hole, "cut as a hole (inside the line), not a part");
        let r = hole.segs()[hole.profile_start..hole.profile_end].iter().map(|s| s.start().dist(v2(50.0, 50.0))).fold(0.0, f64::max);
        assert!(r < 15.0, "kerf inside the hole, path radius {r}");
        assert!(tp.warnings.iter().all(|w| !w.msg.contains("cuts free first")), "{:?}", tp.warnings);
        // The other order: warned.
        d.operations.reverse();
        let tp = generate(&d);
        assert!(tp.warnings.iter().any(|w| w.msg.contains("cuts free first")), "{:?}", tp.warnings);
    }

    #[test]
    fn on_the_line_cuts_holes_first_without_offset() {
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0)), Contour::circle(v2(50.0, 50.0), 15.0)]);
        d.operations[0].side = CutSide::OnLine;
        let tp = generate(&d);
        let kinds: Vec<CutKind> = tp.cuts.iter().map(|c| c.kind).collect();
        assert_eq!(kinds, vec![CutKind::Hole, CutKind::Outer]);
        let hole = &tp.cuts[0];
        let r = hole.segs()[hole.profile_start..hole.profile_end].iter().map(|s| s.start().dist(v2(50.0, 50.0))).fold(0.0, f64::max);
        assert!((r - 15.0).abs() < 1e-6, "on the drawn line: {r}");
    }

    #[test]
    fn c_shaped_hole_never_gets_a_straight_lead_through_metal() {
        // A small C-shaped hole: the centroid sits in the metal tongue, so a centre pierce with a
        // straight run to the edge would cut through it.
        let c = Contour::polyline(&[v2(40.0, 40.0), v2(52.0, 40.0), v2(52.0, 43.0), v2(43.0, 43.0), v2(43.0, 49.0), v2(52.0, 49.0), v2(52.0, 52.0), v2(40.0, 52.0)], true);
        let d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0)), c.clone()]);
        let tp = generate(&d);
        let hole = tp.cuts.iter().find(|x| x.kind == CutKind::Hole).expect("hole cut");
        let poly = c.flatten(0.05);
        for m in &hole.moves[..hole.profile_start] {
            let seg = m.seg(hole.pierce);
            for k in 0..=10 {
                let q = seg.at(k as f64 / 10.0);
                assert!(point_in_poly(&poly, q) || c.distance(q) < 0.1, "lead leaves the hole at {q:?}");
            }
        }
    }

    #[test]
    fn island_inside_hole_cut_before_hole() {
        let d = doc_with(vec![
            Contour::rect(v2(0.0, 0.0), v2(200.0, 200.0)),
            Contour::rect(v2(50.0, 50.0), v2(150.0, 150.0)),
            Contour::circle(v2(100.0, 100.0), 20.0),
        ]);
        let tp = generate(&d);
        let kinds: Vec<CutKind> = tp.cuts.iter().map(|c| c.kind).collect();
        assert_eq!(kinds, vec![CutKind::Outer, CutKind::Hole, CutKind::Outer]);
    }

    #[test]
    fn common_line_cuts_shared_edges_once() {
        let mut d = Document::default();
        let l = d.default_layer();
        let mut op = Operation::default();
        let k = op.tool.kerf;
        // 2×2 grid of 50 mm squares, exactly one kerf apart.
        for (cx, cy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let x = cx as f64 * (50.0 + k);
            let y = cy as f64 * (50.0 + k);
            d.add_entity(l, vec![Contour::rect(V2 { x, y }, V2 { x: x + 50.0, y: y + 50.0 })], None);
        }
        d.operations.push(op.clone());
        let plain = generate(&d);
        op.common_line = true;
        d.operations[0] = op;
        let cl = generate(&d);
        let len = |t: &Toolpath| t.cuts.iter().map(|c| c.length()).sum::<f64>();
        // Four shared edges of 50 mm each: about 200 mm less cutting (minus lead-ins dropped).
        let saved = len(&plain) - len(&cl);
        assert!(saved > 180.0 && saved < 260.0, "saved {saved}");

        assert!(cl.notes.iter().any(|w| w.contains("4 shared edge")), "{:?}", cl.notes);
        assert!(cl.cuts.iter().filter(|c| c.edge_start).count() >= 3);
        // The first part is still cut whole, with its lead-in.
        assert!(!cl.cuts[0].edge_start && cl.cuts[0].profile_start > 0);
        // Every edge piece starts on a line an earlier cut ran along.
        for c in cl.cuts.iter().filter(|c| c.edge_start) {
            let start = c.pierce;
            let on_earlier = cl.cuts.iter().take_while(|o| !std::ptr::eq(*o, c)).any(|o| o.segs().iter().any(|s| s.closest(start).1 < 0.05));
            assert!(on_earlier, "piece at {start:?} doesn't start in a kerf");
        }
    }

    #[test]
    fn speck_smaller_than_kerf_is_reported_not_cut() {
        // A traced flag left a 0.01 mm closed speck on its own edge: it was cut first as a tiny
        // loop with a lead-in arc (a little "P" hooked onto the outline).
        let mut d = Document::default();
        let l = d.default_layer();
        let sq = |x: f64, y: f64, s: f64| Contour::polyline(&[V2 { x, y }, V2 { x: x + s, y }, V2 { x: x + s, y: y + s }, V2 { x, y: y + s }], true);
        d.add_entity(l, vec![sq(0.0, 0.0, 100.0)], None);
        let speck = d.add_entity(l, vec![sq(30.0, -0.005, 0.01)], None);
        d.operations.push(Operation::default());
        let tp = generate(&d);
        assert_eq!(tp.cuts.len(), 1, "only the real part is cut");
        assert!(tp.cuts.iter().all(|c| c.entity != speck));
        let a = tp.adjusted.iter().find(|a| a.entity == speck).expect("the speck is reported");
        assert_eq!(a.kind, AdjustKind::Skipped);
    }

    #[test]
    fn outline_never_starts_deep_in_a_narrow_tear() {
        // A tattered flag: a tear a bit wider than the kerf runs into the part, and the cut before
        // the outline (a hole) ends right by the bottom of the tear. The outline used to start
        // there, piercing in the tight slot with its lead squashed to a stub.
        let mut d = Document::default();
        let l = d.default_layer();
        let op = Operation::default();
        let k = op.tool.kerf;
        let w = k * 1.25; // half the tear's width: the tear is 2.5 × kerf
        let pts = [
            V2 { x: 0.0, y: 0.0 },
            V2 { x: 100.0, y: 0.0 },
            V2 { x: 100.0, y: 100.0 },
            V2 { x: 50.0 + w, y: 100.0 },
            V2 { x: 50.0 + w, y: 70.0 },
            V2 { x: 50.0 - w, y: 70.0 },
            V2 { x: 50.0 - w, y: 100.0 },
            V2 { x: 0.0, y: 100.0 },
        ];
        d.add_entity(l, vec![Contour::polyline(&pts, true)], None);
        d.add_entity(l, vec![Contour::circle(V2 { x: 50.0, y: 60.0 }, 5.0)], None);
        d.operations.push(op.clone());
        let tp = generate(&d);
        let outer = tp.cuts.iter().find(|c| c.kind == CutKind::Outer).expect("outline cut");
        let p = outer.pierce;
        assert!(p.x < 0.0 || p.x > 100.0 || p.y < 0.0 || p.y > 100.0, "outline pierce in the scrap, not down the tear: {p:?}");
        let start = outer.moves[outer.profile_start - 1].to();
        assert!(p.dist(start) > op.lead_in.length * 0.5, "a real lead, not a stub: {p:?} → {start:?}");
    }

    #[test]
    fn narrow_mouth_gap_cut_as_pocket() {
        let mut d = Document::default();
        let l = d.default_layer();
        let op = Operation::default();
        let k = op.tool.kerf;
        let m = k * 0.3; // half the mouth: mouth is 0.6 × kerf
        let pts = [
            V2 { x: 0.0, y: 0.0 },
            V2 { x: 100.0, y: 0.0 },
            V2 { x: 100.0, y: 100.0 },
            V2 { x: 50.0 + m, y: 100.0 },
            V2 { x: 50.0 + m, y: 95.0 },
            V2 { x: 55.0, y: 95.0 },
            V2 { x: 55.0, y: 85.0 },
            V2 { x: 45.0, y: 85.0 },
            V2 { x: 45.0, y: 95.0 },
            V2 { x: 50.0 - m, y: 95.0 },
            V2 { x: 50.0 - m, y: 100.0 },
            V2 { x: 0.0, y: 100.0 },
        ];
        d.add_entity(l, vec![Contour::polyline(&pts, true)], None);
        d.operations.push(op);
        let tp = generate(&d);
        let outers: Vec<&Cut> = tp.cuts.iter().filter(|c| c.kind == CutKind::Outer).collect();
        let pockets: Vec<&Cut> = tp.cuts.iter().filter(|c| c.kind == CutKind::Hole).collect();
        assert_eq!(outers.len(), 1, "one outline");
        assert_eq!(pockets.len(), 1, "one pocket in the cavity");
        // Pocket first, and its pierce sits in the cavity (scrap), not in the part.
        assert_eq!(tp.cuts[0].kind, CutKind::Hole);
        let p = pockets[0].pierce;
        assert!(p.x > 45.0 && p.x < 55.0 && p.y > 85.0 && p.y < 95.0, "{p:?}");
        assert!(tp.adjusted.iter().any(|a| a.kind == AdjustKind::NarrowGap));
        // The pocket path stays half a kerf off the cavity walls.
        let bb = pockets[0].segs()[pockets[0].profile_start..pockets[0].profile_end].iter().fold(BBox::EMPTY, |b, s| b.union(&s.bbox()));
        assert!((bb.min.x - (45.0 + k / 2.0)).abs() < 0.05 && (bb.max.x - (55.0 - k / 2.0)).abs() < 0.05, "{bb:?}");
    }

    /// Two rooms joined by a neck the torch can't get through: both are cut, and it says so.
    #[test]
    fn an_opening_split_at_a_narrow_neck_is_reported() {
        let mut d = Document::default();
        let l = d.default_layer();
        d.operations.push(Operation::default());
        let n = d.operations[0].tool.kerf * 0.3;
        d.add_entity(l, vec![Contour::rect(V2 { x: 0.0, y: 0.0 }, V2 { x: 200.0, y: 100.0 })], None);
        let pts = [(30.0, 30.0), (80.0, 30.0), (80.0, 50.0 - n), (120.0, 50.0 - n), (120.0, 30.0), (170.0, 30.0), (170.0, 70.0), (120.0, 70.0), (120.0, 50.0 + n), (80.0, 50.0 + n), (80.0, 70.0), (30.0, 70.0)];
        let id = d.add_entity(l, vec![Contour::polyline(&pts.map(|(x, y)| V2 { x, y }), true)], None);
        let tp = generate(&d);
        assert_eq!(tp.cuts.iter().filter(|c| c.kind == CutKind::Hole).count(), 2);
        assert!(tp.adjusted.iter().any(|a| a.kind == AdjustKind::NarrowNeck && a.entity == id), "{:?}", tp.adjusted);
    }

    #[test]
    fn small_round_holes_cut_undersize() {
        let i = 25.4;
        let plate = Contour::rect(V2 { x: 0.0, y: 0.0 }, V2 { x: 6.0 * i, y: 3.0 * i });
        let round = Contour::circle(V2 { x: 1.0 * i, y: 1.5 * i }, 0.1875 * i); // 3/8"
        // A 3/8" circle drawn as a 48-sided polygon (how many DXFs arrive).
        let poly: Vec<V2> = (0..48).map(|k| {
            let a = k as f64 / 48.0 * std::f64::consts::TAU;
            V2 { x: 2.5 * i + 0.1875 * i * a.cos(), y: 1.5 * i + 0.1875 * i * a.sin() }
        }).collect();
        let square = Contour::rect(V2 { x: 3.8 * i, y: 1.3 * i }, V2 { x: 4.175 * i, y: 1.675 * i }); // 3/8" square
        let big = Contour::circle(V2 { x: 5.2 * i, y: 1.5 * i }, 0.375 * i); // 3/4"
        let mut d = Document::default();
        let l = d.default_layer();
        for c in [plate, round, Contour::polyline(&poly, true), square, big] {
            d.add_entity(l, vec![c], None);
        }
        d.operations.push(Operation::default());
        let tp = generate(&d);
        let pilots: Vec<&HoleInfo> = tp.holes.iter().filter(|h| h.action == HoleAction::Undersize).collect();
        assert_eq!(pilots.len(), 2, "both 3/8 round holes (arc and polygon), not the square: {:?}", tp.holes);
        assert_eq!(tp.adjusted.iter().filter(|a| a.kind == AdjustKind::Undersize).count(), 2);
        // The pilot cut path is a 1/8" hole: path radius = 1/16" - half kerf.
        let k = d.operations[0].tool.kerf;
        let want = 0.0625 * i - k / 2.0;
        let near = |x: f64| tp.cuts.iter().find(|c| c.kind == CutKind::Hole && (c.pierce.x - x).abs() < 0.3 * i).unwrap();
        let c = near(1.0 * i);
        let r = c.segs()[c.profile_start..c.profile_end].iter().map(|s| s.start().dist(V2 { x: 1.0 * i, y: 1.5 * i })).fold(0.0, f64::max);
        assert!((r - want).abs() < 0.05, "pilot path radius {r} vs {want}");
        // The square and the 3/4" hole are cut normally.
        assert!(tp.holes.iter().any(|h| !h.round && h.action == HoleAction::Normal));
        assert!(!tp.holes.iter().any(|h| h.size > 0.7 * i && h.action == HoleAction::Undersize));
    }

    #[test]
    fn corner_lock_turns_thc_off_at_corners() {
        let mut d = Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![Contour::rect(V2 { x: 0.0, y: 0.0 }, V2 { x: 200.0, y: 100.0 })], None);
        let mut op = Operation::default();
        op.corner_lock = true;
        op.tool.thc = true;
        d.operations.push(op);
        let tp = generate(&d);
        let c = &tp.cuts[0];
        // Four corners → locked ranges, each about 2 × 6.35 mm long, H0/H1 in the program.
        let segs = c.segs();
        let locked: f64 = c.thc_lock.iter().map(|r| segs[r.0..r.1].iter().map(|s| s.length()).sum::<f64>()).sum();
        assert!(c.thc_lock.len() >= 3, "{:?}", c.thc_lock);
        assert!(locked > 40.0 && locked < 70.0, "locked {locked}");
        // The path itself is unchanged (same length).
        let mut plain = d.clone();
        plain.operations[0].corner_lock = false;
        let l0 = generate(&plain).cuts[0].length();
        assert!((l0 - c.length()).abs() < 1e-6);
        let m = crate::library::builtin_machines().remove(0);
        let post = crate::post::builtin_posts().into_iter().find(|p| p.name.contains("FireControl")).unwrap();
        let g = post.run(&crate::post::PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "t" }).unwrap();
        let h0 = g.lines().filter(|l| l.trim() == "H0").count();
        let h1 = g.lines().filter(|l| l.trim() == "H1").count();
        assert!(h0 >= 4 && h1 >= 4, "H0 {h0} H1 {h1}\n{g}");
    }

    #[test]
    fn per_shape_lead_override() {
        let mut d = Document::default();
        let l = d.default_layer();
        let a = d.add_entity(l, vec![Contour::rect(V2 { x: 0.0, y: 0.0 }, V2 { x: 50.0, y: 50.0 })], None);
        d.add_entity(l, vec![Contour::rect(V2 { x: 100.0, y: 0.0 }, V2 { x: 150.0, y: 50.0 })], None);
        d.operations.push(Operation::default());
        d.entity_mut(a).unwrap().lead_in = Some(Lead { kind: LeadKind::None, length: 0.0, angle: 0.0 });
        let tp = generate(&d);
        let ca = tp.cuts.iter().find(|c| c.entity == a).unwrap();
        let cb = tp.cuts.iter().find(|c| c.entity != a).unwrap();
        assert_eq!(ca.profile_start, 0, "no lead on the overridden shape");
        assert!(cb.profile_start > 0, "the other keeps the operation's lead");
    }

    #[test]
    fn ordinary_parts_get_full_leads() {
        // Tight lead checks must not cost normal parts their leads.
        for kind in ["Flange", "Gusset", "Bracket", "Gear", "Sprocket", "Mandala", "Bolt circle"] {
            let mut d = Document::default();
            let l = d.default_layer();
            let p = crate::generators::defaults(kind);
            let cs = crate::generators::generate(kind, &p, v2(100.0, 100.0));
            assert!(!cs.is_empty(), "{kind} made nothing");
            d.add_entity(l, cs, None);
            d.operations.push(Operation::default());
            let tp = generate(&d);
            assert!(!tp.warnings.iter().any(|w| w.msg.contains("lead")), "{kind}: {:?}", tp.warnings);
        }
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(200.0, 120.0)), Contour::circle(v2(50.0, 60.0), 12.0), Contour::rect(v2(100.0, 40.0), v2(160.0, 80.0))]);
        d.operations[0].tool.kerf = 1.5;
        let tp = generate(&d);
        assert!(tp.cuts.iter().all(|c| c.profile_start > 0), "every cut has a lead-in");
        assert!(!tp.warnings.iter().any(|w| w.msg.contains("lead")), "{:?}", tp.warnings);
    }

    /// The torch burns half a kerf either side of its path: how far that reaches into metal that
    /// should stay, at worst, over every cut and pierce (and where).
    fn worst_bite(d: &Document, tp: &Toolpath) -> (f64, String) {
        let all: Vec<&Contour> = d.entities.iter().flat_map(|e| &e.contours).filter(|c| c.closed).collect();
        let polys: Vec<Vec<V2>> = all.iter().map(|c| c.flatten(0.002)).collect();
        let into_scrap = |q: V2| {
            let near = all.iter().map(|c| c.distance(q)).fold(f64::INFINITY, f64::min);
            if polys.iter().filter(|p| point_in_poly(p, q)).count() % 2 == 1 { -near } else { near }
        };
        let mut worst = (0.0, String::new());
        for (i, c) in tp.cuts.iter().enumerate().filter(|(_, c)| c.kind != CutKind::Open) {
            let half = d.operations[c.op].tool.kerf * 0.5;
            for (k, s) in c.segs().iter().enumerate() {
                for t in 0..=40 {
                    let q = s.at(t as f64 / 40.0);
                    let bite = half - into_scrap(q);
                    if bite > worst.0 {
                        let part = if k < c.profile_start { "lead-in" } else if k < c.profile_end { "outline" } else { "tail" };
                        worst = (bite, format!("cut {i} ({:?}) {part} at {:.2}, {:.2}", c.kind, q.x, q.y));
                    }
                }
            }
        }
        worst
    }

    #[test]
    fn leads_stay_off_the_walls_of_tight_holes() {
        for w in [3.0, 4.0, 5.0, 6.0, 8.0, 11.0] {
            for (li, lo) in [(Lead::arc(3.81), 1.5), (Lead { kind: LeadKind::Line, length: 6.0, angle: 60.0 }, 2.5), (Lead::arc(2.0), 4.0)] {
                for start in [StartMode::Auto, StartMode::Nearest, StartMode::LongestEdge] {
                    let slot = Contour::rounded_rect(v2(30.0, 30.0), v2(30.0 + w, 52.0), 1.0);
                    let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0)), slot]);
                    let op = &mut d.operations[0];
                    op.hole_rules.clear();
                    (op.tool.kerf, op.lead_in, op.lead_out, op.start) = (1.6, li, Lead { kind: LeadKind::Line, length: lo, angle: 90.0 }, start);
                    let (bite, at) = worst_bite(&d, &generate(&d));
                    assert!(bite < 0.07, "{w} mm slot, lead-in {li:?}, lead-out {lo}, {start:?}: {bite:.2} mm into the part, {at}");
                }
            }
        }
    }

    #[test]
    fn leads_stay_off_an_island_in_the_hole() {
        // A ring to cut, 7 mm wide: the leads have to fit between the hole's wall and the island.
        for lo in [1.5, 3.0, 5.0] {
            let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0)), Contour::circle(v2(50.0, 50.0), 27.0), Contour::circle(v2(50.0, 50.0), 20.0)]);
            d.operations[0].tool.kerf = 1.6;
            d.operations[0].lead_out = Lead { kind: LeadKind::Line, length: lo, angle: 90.0 };
            d.operations[0].lead_in = Lead { kind: LeadKind::Line, length: 5.0, angle: 90.0 };
            let (bite, at) = worst_bite(&d, &generate(&d));
            assert!(bite < 0.07, "lead-out {lo}: {bite:.2} mm into the part, {at}");
        }
    }

    #[test]
    fn a_restart_after_a_tab_stays_off_the_next_part() {
        // Plates 3.2 mm apart: a full lead square off one lands on the other.
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(50.0, 50.0)), Contour::rect(v2(53.2, 0.0), v2(103.2, 50.0)), Contour::rect(v2(0.0, 53.2), v2(50.0, 103.2))]);
        d.operations[0].tool.kerf = 1.6;
        d.operations[0].tabs = 4;
        let tp = generate(&d);
        assert!(tp.cuts.iter().filter(|c| c.restart).count() >= 9);
        let (bite, at) = worst_bite(&d, &tp);
        assert!(bite < 0.07, "{bite:.2} mm into a part, {at}");
    }

    #[test]
    fn a_hole_stays_a_hole_when_two_operations_cut_round_it() {
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0))]);
        let holes = d.add_layer("Holes");
        let outline = d.layers[0].id;
        d.add_entity(holes, vec![Contour::rect(v2(30.0, 30.0), v2(70.0, 70.0))], None);
        d.operations = vec![
            Operation { name: "Holes".into(), layers: vec![holes], ..Default::default() },
            Operation { name: "Outline".into(), layers: vec![outline], ..Default::default() },
            Operation { name: "Second pass".into(), layers: vec![outline], ..Default::default() },
        ];
        let tp = generate(&d);
        assert_eq!(tp.cuts[0].kind, CutKind::Hole);
        assert!(Contour::rect(v2(30.0, 30.0), v2(70.0, 70.0)).contains(tp.cuts[0].pierce));
        // Nor does the outline being there twice make it one.
        d.operations.pop();
        d.add_entity(outline, vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0))], None);
        assert_eq!(generate(&d).cuts[0].kind, CutKind::Hole);
    }

    #[test]
    fn leads_stay_off_parts_another_operation_cuts() {
        let mut d = doc_with(vec![Contour::rect(v2(0.0, 0.0), v2(50.0, 50.0))]);
        let other = d.add_layer("Thin parts");
        let first = d.layers[0].id;
        for (a, b) in [(v2(53.0, 0.0), v2(100.0, 50.0)), (v2(0.0, 53.0), v2(50.0, 100.0))] {
            d.add_entity(other, vec![Contour::rect(a, b)], None);
        }
        d.operations = vec![Operation { layers: vec![first], ..Default::default() }, Operation { layers: vec![other], ..Default::default() }];
        for start in [StartMode::Corner, StartMode::LongestEdge] {
            for op in &mut d.operations {
                (op.start, op.tool.kerf) = (start, 1.6);
            }
            let (bite, at) = worst_bite(&d, &generate(&d));
            assert!(bite < 0.07, "{start:?}: {bite:.2} mm into a part, {at}");
        }
    }

    #[test]
    fn a_slot_too_narrow_to_cut_is_reported() {
        // 1 mm wide and 20 deep, with a 1.6 mm kerf: the torch goes straight past its mouth.
        let slotted = Contour::polyline(&[v2(0.0, 0.0), v2(60.0, 0.0), v2(60.0, 40.0), v2(31.0, 40.0), v2(31.0, 20.0), v2(30.0, 20.0), v2(30.0, 40.0), v2(0.0, 40.0)], true);
        let mut d = doc_with(vec![slotted]);
        d.operations[0].tool.kerf = 1.6;
        let id = d.entities[0].id;
        let tp = generate(&d);
        let gap: Vec<_> = tp.adjusted.iter().filter(|a| a.kind == AdjustKind::ClosedGap).collect();
        assert_eq!(gap.len(), 1, "{:?}", tp.adjusted);
        assert!(gap[0].entity == id && gap[0].bbox.contains(v2(30.5, 25.0)) && gap[0].bbox.w() < 1.1, "{:?}", gap[0]);
        // Each one, wherever the outline starts.
        let comb = |first: usize| {
            let mut v = vec![v2(0.0, 40.0), v2(0.0, 0.0), v2(80.0, 0.0), v2(80.0, 40.0)];
            for x in [60.0, 40.0, 20.0] {
                v.extend([v2(x + 1.0, 40.0), v2(x + 0.9, 15.0), v2(x, 15.0), v2(x, 40.0)]);
            }
            v.rotate_left(first);
            Contour::polyline(&v, true)
        };
        for first in 0..16 {
            let mut d = doc_with(vec![comb(first)]);
            d.operations[0].tool.kerf = 1.6;
            let tp = generate(&d);
            assert_eq!(tp.adjusted.iter().filter(|a| a.kind == AdjustKind::ClosedGap).count(), 3, "from corner {first}: {:?}", tp.adjusted);
        }
        // Points, however sharp, and gaps the torch fits down are nothing to report.
        let mut d = doc_with(vec![
            Contour::star(v2(50.0, 50.0), 40.0, 8.0, 12, 0.0),
            Contour::polyline(&[v2(100.0, 0.0), v2(160.0, 0.0), v2(160.0, 40.0), v2(132.0, 40.0), v2(130.0, 10.0), v2(128.0, 40.0), v2(100.0, 40.0)], true),
            Contour::polyline(&[v2(200.0, 0.0), v2(260.0, 0.0), v2(260.0, 40.0), v2(232.0, 40.0), v2(232.0, 10.0), v2(230.0, 10.0), v2(230.0, 40.0), v2(200.0, 40.0)], true),
        ]);
        d.operations[0].tool.kerf = 1.6;
        let tp = generate(&d);
        assert!(tp.adjusted.is_empty(), "{:?}", tp.adjusted);
    }
}
