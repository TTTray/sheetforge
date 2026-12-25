//! The document: layers, entities (drawn or imported shapes), the sheet, and cutting operations.

use crate::cam::Operation;
use crate::geom::{BBox, Contour, V2, Xform, v2};
use serde::{Deserialize, Serialize};

pub type Id = u64;

/// A value whose copies share it until one of them is changed. The undo list keeps hundreds of
/// whole drawings, and "has anything changed?" is asked every frame: with this a copy of the
/// drawing costs a pointer per shape, and comparing two copies skips every shape they share.
/// Reads and writes like the value itself.
pub struct Shared<T>(std::sync::Arc<T>);

impl<T> Shared<T> {
    pub fn new(v: T) -> Shared<T> {
        Shared(std::sync::Arc::new(v))
    }
    /// The very same value (not merely an equal one): nothing has touched it since the copy.
    pub fn same(&self, o: &Shared<T>) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &o.0)
    }
}
impl<T> From<T> for Shared<T> {
    fn from(v: T) -> Shared<T> {
        Shared::new(v)
    }
}
impl<T> Clone for Shared<T> {
    fn clone(&self) -> Shared<T> {
        Shared(self.0.clone())
    }
}
impl<T> std::ops::Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}
impl<T: Clone> std::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        std::sync::Arc::make_mut(&mut self.0)
    }
}
impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, o: &Shared<T>) -> bool {
        self.same(o) || self.0 == o.0
    }
}
impl<T: std::fmt::Debug> std::fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Shared<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Shared<T>, D::Error> {
        T::deserialize(d).map(Shared::new)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Units {
    #[default]
    Inch,
    Mm,
}

impl Units {
    /// Millimetres per display unit.
    pub fn scale(self) -> f64 {
        match self {
            Units::Inch => 25.4,
            Units::Mm => 1.0,
        }
    }
    pub fn to_mm(self, v: f64) -> f64 {
        v * self.scale()
    }
    pub fn from_mm(self, v: f64) -> f64 {
        v / self.scale()
    }
    pub fn suffix(self) -> &'static str {
        match self {
            Units::Inch => "in",
            Units::Mm => "mm",
        }
    }
    pub fn feed_suffix(self) -> &'static str {
        match self {
            Units::Inch => "ipm",
            Units::Mm => "mm/min",
        }
    }
    pub fn decimals(self) -> usize {
        match self {
            Units::Inch => 4,
            Units::Mm => 2,
        }
    }
    pub fn fmt(self, mm: f64) -> String {
        format!("{:.*}", self.decimals(), self.from_mm(mm))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Layer {
    pub id: Id,
    pub name: String,
    pub color: [u8; 3],
    pub visible: bool,
    pub locked: bool,
    /// False for reference layers (bend lines, notes, centre lines): shown, never cut unless an
    /// operation names the layer explicitly.
    #[serde(default = "yes")]
    pub cut: bool,
}

fn yes() -> bool {
    true
}

/// Layer names CAD programs use for things that must not be cut: bend lines, notes,
/// centre/construction lines, dimensions, title blocks. (SolidCraft and Fusion flat patterns
/// put bend lines on BEND_UP / BEND_DOWN / BEND / BEND_EXTENT layers.)
pub fn is_reference_layer_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    if n.contains("FORM_UP") || n.contains("FORM_DOWN") {
        return true;
    }
    const KEYS: [&str; 12] = ["BEND", "NOTE", "HARDWARE", "CENTER", "CENTRE", "CONSTRUCTION", "DIM", "ANNOT", "TITLE", "EXTENT", "TANGENT", "DEFPOINTS"];
    // Whole words (or a key plus a usual ending): "Dimensions", "CENTER_LINES", "BendLines" are
    // reference layers; "DIMPLE", "Centerpiece" and "TITLE_PLATE"-style part names are not.
    const ENDINGS: [&str; 12] = ["", "S", "LINE", "LINES", "ENSION", "ENSIONS", "ATION", "ATIONS", "BLOCK", "BLOCKS", "MARK", "MARKS"];
    n.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .any(|t| {
            let t = t.trim_end_matches(|c: char| c.is_ascii_digit());
            KEYS.iter().any(|k| t.strip_prefix(k).is_some_and(|rest| ENDINGS.contains(&rest)))
        })
}

/// Parametric description of a drawn shape, kept so the properties panel can edit it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Prim {
    Line { a: V2, b: V2 },
    Rect { a: V2, b: V2, radius: f64 },
    Circle { c: V2, r: f64 },
    Arc { c: V2, r: f64, start: f64, sweep: f64 },
    Polygon { c: V2, r: f64, sides: usize, rot: f64 },
    Star { c: V2, r_out: f64, r_in: f64, points: usize, rot: f64 },
    Slot { a: V2, b: V2, r: f64 },
    Ellipse { c: V2, rx: f64, ry: f64, rot: f64 },
    Text(crate::text::TextSpec),
    Sketch(crate::sketch::Sketch),
}

impl Prim {
    pub fn name(&self) -> &'static str {
        match self {
            Prim::Line { .. } => "Line",
            Prim::Rect { .. } => "Rectangle",
            Prim::Circle { .. } => "Circle",
            Prim::Arc { .. } => "Arc",
            Prim::Polygon { .. } => "Polygon",
            Prim::Star { .. } => "Star",
            Prim::Slot { .. } => "Slot",
            Prim::Ellipse { .. } => "Ellipse",
            Prim::Text(_) => "Text",
            Prim::Sketch(_) => "Sketch",
        }
    }
    /// Build the contours of this primitive. Text needs the font library.
    pub fn build(&self, fonts: Option<&crate::text::FontLib>) -> Vec<Contour> {
        match self {
            Prim::Line { a, b } => vec![Contour::line(*a, *b)],
            Prim::Rect { a, b, radius } => vec![Contour::rounded_rect(*a, *b, *radius)],
            Prim::Circle { c, r } => vec![Contour::circle(*c, *r)],
            Prim::Arc { c, r, start, sweep } => vec![Contour::arc(*c, *r, *start, *sweep)],
            Prim::Polygon { c, r, sides, rot } => vec![Contour::polygon(*c, *r, *sides, *rot)],
            Prim::Star { c, r_out, r_in, points, rot } => vec![Contour::star(*c, *r_out, *r_in, *points, *rot)],
            Prim::Slot { a, b, r } => vec![Contour::slot(*a, *b, *r)],
            Prim::Ellipse { c, rx, ry, rot } => vec![Contour::ellipse(*c, *rx, *ry, *rot)],
            Prim::Text(t) => fonts.map(|f| f.layout(t)).unwrap_or_default(),
            Prim::Sketch(s) => s.contours(),
        }
    }
    /// Apply a transform to the parameters. Returns false if the primitive can't represent it.
    pub fn transform(&mut self, xf: &Xform) -> bool {
        let sim = xf.is_similarity();
        let s = xf.uniform_scale();
        let rot = v2(xf.a, xf.b).angle();
        let mirror = xf.det() < 0.0;
        let axis_aligned = (xf.b.abs() < 1e-12 && xf.c.abs() < 1e-12) || (xf.a.abs() < 1e-12 && xf.d.abs() < 1e-12);
        match self {
            Prim::Line { a, b } => {
                *a = xf.apply(*a);
                *b = xf.apply(*b);
                true
            }
            Prim::Rect { a, b, radius } => {
                if !axis_aligned || (!sim && *radius > 0.0) {
                    return false;
                }
                // Lower left and upper right again, so a turned one hasn't a negative width.
                let (p, q) = (xf.apply(*a), xf.apply(*b));
                *a = v2(p.x.min(q.x), p.y.min(q.y));
                *b = v2(p.x.max(q.x), p.y.max(q.y));
                *radius *= s;
                true
            }
            Prim::Circle { c, r } => {
                if !sim {
                    return false;
                }
                *c = xf.apply(*c);
                *r *= s;
                true
            }
            Prim::Slot { a, b, r } => {
                if !sim {
                    return false;
                }
                *a = xf.apply(*a);
                *b = xf.apply(*b);
                *r *= s;
                true
            }
            Prim::Polygon { c, r, rot: pr, .. } => {
                if !sim || mirror {
                    return false;
                }
                *c = xf.apply(*c);
                *r *= s;
                *pr += rot;
                true
            }
            Prim::Star { c, r_out, r_in, rot: pr, .. } => {
                if !sim || mirror {
                    return false;
                }
                *c = xf.apply(*c);
                *r_out *= s;
                *r_in *= s;
                *pr += rot;
                true
            }
            Prim::Arc { c, r, start, sweep } => {
                if !sim || mirror {
                    return false;
                }
                *c = xf.apply(*c);
                *r *= s;
                *start += rot;
                let _ = sweep;
                true
            }
            Prim::Ellipse { c, rx, ry, rot: er } => {
                if !sim || mirror {
                    return false;
                }
                *c = xf.apply(*c);
                *rx *= s;
                *ry *= s;
                *er += rot;
                true
            }
            Prim::Sketch(sk) => {
                if !sim || mirror {
                    return false;
                }
                sk.transform(xf);
                true
            }
            Prim::Text(t) => {
                if !sim || mirror {
                    return false;
                }
                t.pos = xf.apply(t.pos);
                t.size *= s;
                t.path_offset *= s;
                t.path_start *= s;
                if let Some(pth) = &mut t.path {
                    // Text on a curve moves with its curve (rotation is the curve's job).
                    *pth = pth.transformed(xf);
                } else {
                    t.rotation += rot;
                }
                true
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entity {
    pub id: Id,
    pub layer: Id,
    #[serde(default)]
    pub group: Option<Id>,
    pub contours: Vec<Contour>,
    #[serde(default)]
    pub prim: Option<Prim>,
    /// User-picked cut start points (the CAM starts the nearest contour there).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub start_hints: Vec<V2>,
    /// This shape's own lead-in (overrides the operation's), e.g. none on a tight part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_in: Option<crate::cam::Lead>,
}

impl Entity {
    pub fn bbox(&self) -> BBox {
        self.contours.iter().fold(BBox::EMPTY, |b, c| b.union(&c.bbox()))
    }
    pub fn kind_name(&self) -> String {
        match &self.prim {
            Some(p) => p.name().to_string(),
            None => {
                if self.contours.len() == 1 {
                    if self.contours[0].closed { "Closed path".into() } else { "Open path".into() }
                } else {
                    format!("{} paths", self.contours.len())
                }
            }
        }
    }
    pub fn transform(&mut self, xf: &Xform, fonts: Option<&crate::text::FontLib>) {
        for h in &mut self.start_hints {
            *h = xf.apply(*h);
        }
        if let Some(p) = &mut self.prim {
            if p.transform(xf) {
                let built = p.build(fonts);
                if !built.is_empty() {
                    self.contours = built;
                    return;
                }
            } else {
                self.prim = None;
            }
        }
        for c in &mut self.contours {
            c.transform(xf);
        }
    }
    pub fn distance(&self, p: V2) -> f64 {
        self.contours.iter().map(|c| c.distance(p)).fold(f64::INFINITY, f64::min)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Sheet {
    /// Width/height of the material, mm.
    pub w: f64,
    pub h: f64,
    pub material: String,
    /// Thickness in mm (informational; picks the cut-chart preset).
    pub thickness: f64,
    /// A non-rectangular sheet (a remnant), sheet-local mm. None = the w × h rectangle.
    #[serde(default)]
    pub outline: Option<Contour>,
}

/// Gap between sheets laid out side by side for multi-sheet jobs (mm).
pub const SHEET_GAP: f64 = 2.0 * 25.4;

impl Default for Sheet {
    fn default() -> Self {
        Sheet { w: 48.0 * 25.4, h: 33.0 * 25.4, material: "Mild steel".into(), thickness: 0.0598 * 25.4, outline: None }
    }
}

/// A picture shown behind the drawing to trace over by hand (not cut, not exported).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Underlay {
    pub path: String,
    /// Bottom-left corner, mm.
    pub pos: V2,
    /// Width, mm (height follows the picture).
    pub width: f64,
    pub opacity: f32,
    pub visible: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Group {
    pub id: Id,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Document {
    pub version: u32,
    pub units: Units,
    pub sheet: Sheet,
    pub layers: Vec<Layer>,
    pub entities: Vec<Shared<Entity>>,
    #[serde(default)]
    pub groups: Vec<Group>,
    pub operations: Vec<Operation>,
    /// Name of the machine profile used for posting.
    #[serde(default)]
    pub machine: String,
    pub next_id: Id,
    #[serde(default)]
    pub underlay: Option<Underlay>,
    /// Sheets in this job, laid out left to right with SHEET_GAP between them.
    #[serde(default = "one_sheet")]
    pub sheet_count: usize,
    /// Named sizes that formulas can use.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<crate::formula::Param>,
}

fn one_sheet() -> usize {
    1
}

pub const LAYER_COLORS: [[u8; 3]; 10] = [
    [136, 192, 208],
    [235, 203, 139],
    [163, 190, 140],
    [208, 135, 112],
    [180, 142, 173],
    [129, 161, 193],
    [191, 97, 106],
    [143, 188, 187],
    [216, 222, 233],
    [94, 129, 172],
];

impl Default for Document {
    fn default() -> Self {
        let mut d = Document {
            version: 1,
            units: Units::Inch,
            sheet: Sheet::default(),
            layers: vec![],
            entities: vec![],
            groups: vec![],
            operations: vec![],
            machine: String::new(),
            next_id: 1,
            underlay: None,
            sheet_count: 1,
            params: vec![],
        };
        d.add_layer("Cut");
        d
    }
}

impl Document {
    /// Bottom-left corner of sheet `k` (0-based) on the canvas.
    pub fn sheet_origin(&self, k: usize) -> V2 {
        v2(k as f64 * (self.sheet.w + SHEET_GAP), 0.0)
    }
    /// Shapes that would run past the machine's bed. Each sheet is written as its own program,
    /// moved to the machine origin, so a shape is measured from its own sheet's corner (the sheet
    /// its centre is on, else the last sheet, which is where the program would put it).
    pub fn off_bed(&self, bed_w: f64, bed_h: f64) -> Vec<Id> {
        let bed = BBox::from_pts(V2::ZERO, v2(bed_w, bed_h));
        self.entities
            .iter()
            .filter(|e| {
                let bb = e.bbox();
                if bb.is_empty() {
                    return false;
                }
                let k = self.nearest_sheet(bb.center());
                let o = self.sheet_origin(k);
                let local = BBox { min: bb.min - o, max: bb.max - o };
                !bed.contains_box(&local)
            })
            .map(|e| e.id)
            .collect()
    }
    /// The sheet a point belongs to for cutting: the one it's on, or else the one whose column
    /// it's in (clamped to the job's sheets). The same rule everywhere a shape is given a sheet.
    pub fn nearest_sheet(&self, p: V2) -> usize {
        let n = self.sheet_count.max(1);
        let pitch = self.sheet.w + SHEET_GAP;
        let k = ((p.x + SHEET_GAP / 2.0) / pitch).floor();
        if k.is_finite() && k > 0.0 { (k as usize).min(n - 1) } else { 0 }
    }
    /// Which sheet a point lies on (None between/outside sheets).
    pub fn sheet_at(&self, p: V2) -> Option<usize> {
        if p.y < -SHEET_GAP / 2.0 || p.y > self.sheet.h + SHEET_GAP / 2.0 {
            return None;
        }
        let pitch = self.sheet.w + SHEET_GAP;
        let k = ((p.x + SHEET_GAP / 2.0) / pitch).floor();
        if k < 0.0 { None } else { Some(k as usize) }
    }

    /// Give every entity, layer and group a fresh small id (keeping what refers to what).
    fn renumber(&mut self) {
        let mut map: std::collections::HashMap<Id, Id> = Default::default();
        let mut n: Id = 1;
        let mut fresh = |old: Id, map: &mut std::collections::HashMap<Id, Id>| {
            let id = n;
            n += 1;
            map.insert(old, id);
            id
        };
        for l in &mut self.layers {
            l.id = fresh(l.id, &mut map);
        }
        for g in &mut self.groups {
            g.id = fresh(g.id, &mut map);
        }
        let layer_map = map.clone();
        for e in &mut self.entities {
            e.id = fresh(e.id, &mut map);
            e.layer = layer_map.get(&e.layer).copied().unwrap_or(e.layer);
            e.group = e.group.and_then(|g| layer_map.get(&g).copied());
        }
        for op in &mut self.operations {
            op.layers = op.layers.iter().filter_map(|l| layer_map.get(l).copied()).collect();
        }
        self.next_id = n;
    }

    pub fn new_id(&mut self) -> Id {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }
    pub fn add_layer(&mut self, name: &str) -> Id {
        let id = self.new_id();
        let color = LAYER_COLORS[self.layers.len() % LAYER_COLORS.len()];
        let cut = !is_reference_layer_name(name);
        let color = if cut { color } else { [120, 128, 140] };
        self.layers.push(Layer { id, name: name.to_string(), color, visible: true, locked: false, cut });
        id
    }
    pub fn layer(&self, id: Id) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }
    pub fn layer_mut(&mut self, id: Id) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }
    /// Find a layer by name or create it.
    pub fn layer_named(&mut self, name: &str) -> Id {
        if let Some(l) = self.layers.iter().find(|l| l.name.eq_ignore_ascii_case(name)) {
            return l.id;
        }
        self.add_layer(name)
    }
    pub fn default_layer(&mut self) -> Id {
        if self.layers.is_empty() {
            self.add_layer("Cut");
        }
        self.layers[0].id
    }
    pub fn add_entity(&mut self, layer: Id, mut contours: Vec<Contour>, prim: Option<Prim>) -> Id {
        // Never store a point that isn't a real number: it would end up as Xnan in the G-code and
        // as null in the project file, which then can't be opened again.
        contours.retain(contour_ok);
        let id = self.new_id();
        self.entities.push(Entity { id, layer, group: None, contours, prim, start_hints: vec![], lead_in: None }.into());
        id
    }
    pub fn add_group(&mut self, name: &str) -> Id {
        let id = self.new_id();
        self.groups.push(Group { id, name: name.into() });
        id
    }
    pub fn entity(&self, id: Id) -> Option<&Entity> {
        self.entities.iter().find(|e| e.id == id).map(|e| &**e)
    }
    pub fn entity_mut(&mut self, id: Id) -> Option<&mut Entity> {
        self.entities.iter_mut().find(|e| e.id == id).map(|e| &mut **e)
    }
    pub fn bbox(&self) -> BBox {
        self.entities.iter().fold(BBox::EMPTY, |b, e| b.union(&e.bbox()))
    }
    pub fn bbox_of(&self, ids: &[Id]) -> BBox {
        let set = IdSet::new(ids);
        self.entities.iter().filter(|e| set.has(e.id)).fold(BBox::EMPTY, |b, e| b.union(&e.bbox()))
    }
    pub fn remove_entities(&mut self, ids: &[Id]) {
        let set = IdSet::new(ids);
        self.entities.retain(|e| !set.has(e.id));
    }
    pub fn transform_entities(&mut self, ids: &[Id], xf: &Xform, fonts: Option<&crate::text::FontLib>) {
        let set = IdSet::new(ids);
        for e in self.entities.iter_mut().filter(|e| set.has(e.id)) {
            e.transform(xf, fonts);
        }
    }
    pub fn duplicate(&mut self, ids: &[Id], offset: V2) -> Vec<Id> {
        let set = IdSet::new(ids);
        let src: Vec<Shared<Entity>> = self.entities.iter().filter(|e| set.has(e.id)).cloned().collect();
        let mut out = vec![];
        let mut group_map: Vec<(Id, Id)> = vec![];
        for mut e in src {
            e.id = self.new_id();
            if let Some(g) = e.group {
                let ng = match group_map.iter().find(|(o, _)| *o == g) {
                    Some((_, n)) => *n,
                    None => {
                        let name = self.groups.iter().find(|x| x.id == g).map(|x| x.name.clone()).unwrap_or_default();
                        let n = self.add_group(&format!("{name} copy"));
                        group_map.push((g, n));
                        n
                    }
                };
                e.group = Some(ng);
            }
            e.transform(&Xform::translate(offset), None);
            out.push(e.id);
            self.entities.push(e);
        }
        out
    }
    /// Expand a selection so that grouped entities are all selected together.
    pub fn expand_groups(&self, ids: &[Id]) -> Vec<Id> {
        let set = IdSet::new(ids);
        let groups: std::collections::HashSet<Id> = self.entities.iter().filter(|e| set.has(e.id)).filter_map(|e| e.group).collect();
        self.entities
            .iter()
            .filter(|e| set.has(e.id) || e.group.is_some_and(|g| groups.contains(&g)))
            .map(|e| e.id)
            .collect()
    }
    /// The shapes with these ids, in the drawing's order.
    pub fn picked(&self, ids: &[Id]) -> Vec<Shared<Entity>> {
        let set = IdSet::new(ids);
        self.entities.iter().filter(|e| set.has(e.id)).cloned().collect()
    }

    /// An empty drawing for the same machine, sheet and units, with the operation that cuts the
    /// parts out (not an etch that happens to be first).
    pub fn fresh(&self) -> Document {
        let mut op = self.main_cut_op().cloned().unwrap_or_default();
        // The old drawing's layers aren't in the new one: naming one would cut nothing.
        op.layers.clear();
        op.enabled = true;
        let mut d = Document { units: self.units, machine: self.machine.clone(), sheet: self.sheet.clone(), operations: vec![op], ..Default::default() };
        d.upgrade();
        d
    }

    /// The operation that cuts the parts out: the first one on that isn't an etch, else the
    /// first there is. Its kerf and leads are "the" kerf and leads wherever a tool needs one.
    pub fn main_cut_op(&self) -> Option<&Operation> {
        use crate::cam::CutSide::OnLine;
        let ops = &self.operations;
        ops.iter().find(|o| o.enabled && o.side != OnLine).or(ops.iter().find(|o| o.side != OnLine)).or(ops.first())
    }
    /// The main operation's kerf, mm.
    pub fn main_kerf(&self) -> f64 {
        self.main_cut_op().map_or(1.5, |o| o.tool.kerf)
    }

    /// Remove shapes that sit exactly on top of an earlier one on the same layer, and outlines
    /// repeated inside one shape (common in downloaded DXFs). A copy on another layer stays: it
    /// may be there to be etched as well as cut. Returns how many were removed.
    pub fn remove_duplicates(&mut self, ids: &[Id]) -> usize {
        let set = IdSet::new(ids);
        let mut layers: std::collections::BTreeMap<Id, Vec<(usize, usize)>> = Default::default();
        for (i, e) in self.entities.iter().enumerate().filter(|(_, e)| set.has(e.id)) {
            layers.entry(e.layer).or_default().extend((0..e.contours.len()).map(|k| (i, k)));
        }
        let mut gone = vec![];
        let mut repeats: Vec<(usize, usize)> = vec![];
        for list in layers.values() {
            let cs: Vec<&Contour> = list.iter().map(|&(i, k)| &self.entities[i].contours[k]).collect();
            let copy_of = crate::region::duplicates(&cs);
            let mut k = 0;
            while k < list.len() {
                let i = list[k].0;
                let n = self.entities[i].contours.len();
                let of = |j: usize| copy_of[j].map(|c| list[c].0);
                if (k..k + n).all(|j| of(j).is_some_and(|x| x != i)) {
                    gone.push(self.entities[i].id);
                } else {
                    repeats.extend((k..k + n).filter(|&j| of(j) == Some(i)).map(|j| list[j]));
                }
                k += n;
            }
        }
        for &(i, k) in repeats.iter().rev() {
            let e = &mut *self.entities[i];
            e.contours.remove(k);
            e.prim = None;
        }
        self.remove_entities(&gone);
        gone.len() + repeats.len()
    }

    pub fn save_json(&self) -> String {
        // A bad number anywhere (NaN, infinity) would be written as null and the file could never
        // be opened again: save a cleaned copy instead.
        if self.entities.iter().any(|e| !e.contours.iter().all(contour_ok)) || self.sheet.outline.as_ref().is_some_and(|o| !contour_ok(o)) {
            let mut d = self.clone();
            d.sanitize();
            return serde_json::to_string_pretty(&d).unwrap_or_default();
        }
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
    pub fn load_json(s: &str) -> Result<Document, String> {
        let mut d: Document = match serde_json::from_str(s) {
            Ok(d) => d,
            Err(e) => {
                // A file damaged by an older version (bad numbers saved as null): drop the shapes
                // that can't be read and keep the rest.
                let mut v: serde_json::Value = serde_json::from_str(s).map_err(|_| e.to_string())?;
                scrub_nulls(&mut v);
                serde_json::from_value(v).map_err(|_| e.to_string())?
            }
        };
        d.upgrade();
        Ok(d)
    }
    /// Update settings saved by older versions.
    pub fn upgrade(&mut self) {
        self.machine = crate::library::current_name(&self.machine).to_string();
        for op in &mut self.operations {
            crate::cam::upgrade_hole_rules(&mut op.hole_rules);
            op.tool.fill_from_name();
        }
        self.sanitize();
    }

    /// Make settings and geometry from a file safe to use: a project from someone else (or a
    /// damaged one) must not hang the app, crash it, or post nonsense G-code.
    pub fn sanitize(&mut self) {
        let fin = |x: f64, lo: f64, hi: f64, default: f64| if x.is_finite() { x.clamp(lo, hi) } else { default };
        // Sketches whose curves or constraints point at points that aren't there (a damaged or
        // hand-made file) would crash the solver: keep the shape, drop the sketch.
        for e in &mut self.entities {
            if let Some(Prim::Sketch(sk)) = &e.prim
                && !sk.indices_ok()
            {
                e.prim = None;
            }
        }
        self.sheet_count = self.sheet_count.clamp(1, 100);
        self.sheet.w = fin(self.sheet.w, 1.0, 100_000.0, 48.0 * 25.4);
        self.sheet.h = fin(self.sheet.h, 1.0, 100_000.0, 30.0 * 25.4);
        self.sheet.thickness = fin(self.sheet.thickness, 0.0, 500.0, 1.5);
        for op in &mut self.operations {
            crate::cam::sanitize_operation(op);
        }
        // Shapes with impossible coordinates (NaN, infinity, light-years away) are dropped.
        let ok = contour_ok;
        for e in &mut self.entities {
            e.contours.retain(&ok);
        }
        self.entities.retain(|e| !e.contours.is_empty() || e.prim.is_some());
        // New ids must not collide with ones already in the file (a hand-edited or damaged file
        // can have next_id behind them).
        // Ids beyond 2^53 can't round-trip through JSON numbers everywhere, and u64::MAX would wrap
        // around to collide with real ids: renumber anything that big.
        const BIG: Id = 1 << 52;
        if self.entities.iter().any(|e| e.id >= BIG) || self.layers.iter().any(|l| l.id >= BIG) || self.groups.iter().any(|g| g.id >= BIG) {
            self.renumber();
        }
        let max_id = self.entities.iter().map(|e| e.id).chain(self.layers.iter().map(|l| l.id)).chain(self.groups.iter().map(|g| g.id)).max().unwrap_or(0);
        self.next_id = self.next_id.max(max_id + 1).min(BIG);
        if let Some(o) = &self.sheet.outline
            && !ok(o)
        {
            self.sheet.outline = None;
        }
    }
}

/// Fast "is this id in the list": a plain scan for a few ids, a hash set for many (a selection
/// of thousands of halftone dots made every frame crawl).
pub struct IdSet<'a> {
    few: &'a [Id],
    many: Option<std::collections::HashSet<Id>>,
}

impl<'a> IdSet<'a> {
    pub fn new(ids: &'a [Id]) -> IdSet<'a> {
        IdSet { few: ids, many: (ids.len() > 16).then(|| ids.iter().copied().collect()) }
    }
    pub fn has(&self, id: Id) -> bool {
        match &self.many {
            Some(m) => m.contains(&id),
            None => self.few.contains(&id),
        }
    }
}

/// Every point a real number within reach (not NaN, infinity or light-years away).
pub fn contour_ok(c: &Contour) -> bool {
    c.verts.iter().all(|v| v.p.x.is_finite() && v.p.y.is_finite() && v.b.is_finite() && v.p.x.abs() < 1e7 && v.p.y.abs() < 1e7)
}

/// Drop what a damaged project file stored as null where a number belongs: contours with a null
/// coordinate, sketches with one; sheet numbers fall back to defaults in `sanitize`.
fn scrub_nulls(v: &mut serde_json::Value) {
    use serde_json::Value;
    fn has_null(v: &Value) -> bool {
        match v {
            Value::Null => true,
            Value::Array(a) => a.iter().any(has_null),
            Value::Object(o) => o.values().any(has_null),
            _ => false,
        }
    }
    if let Some(ents) = v.get_mut("entities").and_then(|e| e.as_array_mut()) {
        for e in ents.iter_mut() {
            if let Some(cs) = e.get_mut("contours").and_then(|c| c.as_array_mut()) {
                cs.retain(|c| !c.get("verts").is_some_and(has_null));
            }
            if let Some(p) = e.get_mut("prim")
                && has_null(p)
            {
                *p = Value::Null;
            }
            for k in ["start_hints", "lead_in"] {
                if let Some(x) = e.get_mut(k)
                    && has_null(x)
                    && !x.is_null()
                {
                    *x = if k == "start_hints" { Value::Array(vec![]) } else { Value::Null };
                }
            }
        }
    }
    if let Some(sheet) = v.get_mut("sheet").and_then(|s| s.as_object_mut()) {
        for (k, default) in [("w", 48.0 * 25.4), ("h", 30.0 * 25.4), ("thickness", 1.5)] {
            if sheet.get(k).is_some_and(|x| x.is_null()) {
                sheet.insert(k.into(), Value::from(default));
            }
        }
        if sheet.get("outline").is_some_and(has_null) {
            sheet.insert("outline".into(), Value::Null);
        }
    }
}

#[cfg(test)]
mod off_bed_tests {
    #[test]
    fn reference_layer_names_are_words() {
        for n in ["BEND_UP", "Bend Lines", "BendLines", "CENTER_LINES", "Centerline", "Dimensions", "DIM", "DIM2", "Notes", "TITLE_BLOCK", "TitleBlock", "ANNOTATIONS", "DEFPOINTS", "FORM_DOWN", "construction"] {
            assert!(is_reference_layer_name(n), "{n}");
        }
        for n in ["0", "Cut", "DIMPLE", "Centerpiece", "Outline", "Parts", "Notched", "Bender bracket", "Holes"] {
            assert!(!is_reference_layer_name(n), "{n}");
        }
    }

    use super::*;

    #[test]
    fn bad_numbers_never_make_a_file_unopenable() {
        let mut d = Document::default();
        let l = d.default_layer();
        let good = d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(10.0, 10.0))], None);
        // Added directly: NaN contours are refused.
        let bad = d.add_entity(l, vec![Contour::polyline(&[v2(0.0, 0.0), v2(f64::NAN, 1.0)], false)], None);
        assert!(d.entity(bad).unwrap().contours.is_empty());
        // Smuggled in afterwards: the saved file still opens, without the bad shape.
        d.entity_mut(good).unwrap().contours.push(Contour::polyline(&[v2(0.0, 0.0), v2(f64::INFINITY, 1.0)], false));
        let back = Document::load_json(&d.save_json()).expect("opens");
        assert_eq!(back.entity(good).unwrap().contours.len(), 1);
        // A file an older version already wrote with null coordinates opens too.
        let mut v: serde_json::Value = serde_json::from_str(&Document::default().save_json()).unwrap();
        v["entities"] = serde_json::json!([{"id": 5, "layer": 1, "group": null, "contours": [{"verts": [{"p": {"x": null, "y": 0.0}, "b": 0.0}], "closed": false}], "prim": null}]);
        v["sheet"]["thickness"] = serde_json::Value::Null;
        let d = Document::load_json(&v.to_string()).expect("damaged file opens");
        assert!((d.sheet.thickness - 1.5).abs() < 1e-9);
        // Ids at the very top of the range are renumbered instead of wrapping around.
        let mut d = Document::default();
        let l = d.default_layer();
        let a = d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(1.0, 1.0))], None);
        d.entity_mut(a).unwrap().id = u64::MAX;
        d.next_id = u64::MAX;
        d.sanitize();
        let b = d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(1.0, 1.0))], None);
        let ids: Vec<Id> = d.entities.iter().map(|e| e.id).collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        assert!(ids.iter().all(|&i| i < 1 << 52), "{ids:?} {b}");
        let dl = d.default_layer();
        assert_eq!(d.entities[0].layer, dl);
    }

    #[test]
    fn parts_on_later_sheets_are_on_the_bed() {
        let mut d = Document::default();
        d.sheet.w = 600.0;
        d.sheet.h = 600.0;
        d.sheet_count = 2;
        let l = d.default_layer();
        let o = d.sheet_origin(1);
        let on2 = d.add_entity(l, vec![Contour::rect(o + v2(10.0, 10.0), o + v2(100.0, 100.0))], None);
        // Bed is 1219 x 762: sheet 2 starts past 600 mm on the canvas but is cut at the origin.
        assert!(d.off_bed(1219.0, 762.0).is_empty());
        // A part too big for the bed is still caught, on any sheet.
        let big = d.add_entity(l, vec![Contour::rect(o + v2(0.0, 0.0), o + v2(100.0, 800.0))], None);
        assert_eq!(d.off_bed(1219.0, 762.0), vec![big]);
        let _ = on2;
    }

    #[test]
    fn duplicates_and_ids() {
        let mut d = Document::default();
        let l = d.default_layer();
        let pts = |m: f64| -> Vec<V2> { [(0.0, 0.0), (10.0, 0.0), (10.0, 2.0), (2.0, 2.0), (2.0, 8.0), (0.0, 8.0)].iter().map(|&(x, y)| v2(if m < 0.0 { 10.0 - x } else { x }, y)).collect() };
        let a = d.add_entity(l, vec![Contour::polyline(&pts(1.0), true)], None);
        let b = d.add_entity(l, vec![Contour::polyline(&pts(-1.0), true)], None);
        // A real copy, drawn the other way round.
        let mut rev = pts(1.0);
        rev.reverse();
        let c = d.add_entity(l, vec![Contour::polyline(&rev, true)], None);
        assert_eq!(d.remove_duplicates(&[a, b, c]), 1);
        assert!(d.entity(a).is_some() && d.entity(b).is_some() && d.entity(c).is_none());
        // A file whose next_id is behind its shapes gets it moved past them.
        d.next_id = 1;
        d.sanitize();
        let n = d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(1.0, 1.0))], None);
        assert!(n > b && d.entities.iter().filter(|e| e.id == n).count() == 1);
    }

}
