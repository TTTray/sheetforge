//! Job checks: what will actually be cut, and anything that would ruin the parts, the torch or
//! the table. One list shared by the app's Design check, the check before saving G-code and the
//! API, so they never disagree.

use crate::cam::{AdjustKind, CutSide, Tool, Toolpath};
use crate::doc::{Document, Entity, Id};
use crate::geom::{BBox, Contour, v2};
use crate::library::{self, Library, Machine};
use crate::region;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Good to know; nothing wrong.
    Info,
    /// Probably a mistake: saving asks first.
    Warn,
    /// Would hit the table or wreck the torch: no G-code until it's fixed.
    Block,
}

/// A one-click fix the app can offer next to a finding.
#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    /// Switch operation `op` to the cut-chart entry named `tool`.
    UseChart { op: usize, tool: String },
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub level: Level,
    pub msg: String,
    /// The shapes it's about (for "Show me").
    pub ids: Vec<Id>,
    pub fix: Option<Fix>,
}

impl Finding {
    fn new(level: Level, msg: String, ids: Vec<Id>) -> Finding {
        Finding { level, msg, ids, fix: None }
    }
}

/// The enabled operations that cut shape `e` (same rule as the CAM: all-layer operations skip
/// reference layers; naming a layer cuts it anyway).
pub fn ops_cutting(doc: &Document, layer: Id) -> Vec<usize> {
    let layer_cut = doc.layer(layer).is_none_or(|l| l.cut);
    doc.operations
        .iter()
        .enumerate()
        .filter(|(_, o)| o.enabled && if o.layers.is_empty() { layer_cut } else { o.layers.contains(&layer) })
        .map(|(i, _)| i)
        .collect()
}

/// Operation `oi`'s cut chart is for another material or thickness than the sheet (None when
/// it matches, or when the row doesn't say what it's for). Cheap: fine every frame.
pub fn chart_mismatch(doc: &Document, oi: usize, tools: &[Tool]) -> Option<Finding> {
    let op = doc.operations.get(oi)?;
    let u = doc.units;
    let len = |mm: f64| format!("{} {}", u.fmt(mm), u.suffix());
    let name = &op.name;
    let t = &op.tool;
    if !op.enabled || op.side == CutSide::OnLine || doc.sheet.thickness <= 0.0 {
        return None;
    }
    if !t.has_spec() || (library::same_material(&t.material, &doc.sheet.material) && library::same_thickness(t.thickness, doc.sheet.thickness)) {
        return None;
    }
    let sheet = library::thickness_name(&doc.sheet.material, doc.sheet.thickness).unwrap_or_else(|| len(doc.sheet.thickness));
    let chart = library::thickness_name(&t.material, t.thickness).unwrap_or_else(|| len(t.thickness));
    let mut f = Finding::new(
        Level::Warn,
        format!(
            "Operation \"{name}\" uses the cut chart for {chart} {}, but the sheet is {sheet} {}: wrong speed and amps (it may not cut through, or it will warp the sheet).",
            t.material.to_lowercase(),
            doc.sheet.material.to_lowercase()
        ),
        vec![],
    );
    if let Some(better) = library::tool_for_sheet(tools, t, &doc.sheet.material, doc.sheet.thickness) {
        f.fix = Some(Fix::UseChart { op: oi, tool: better.name.clone() });
    }
    Some(f)
}

/// Everything to check before cutting. `tp` is the toolpath of this document.
pub fn job_check(doc: &Document, tp: &Toolpath, lib: &Library) -> Vec<Finding> {
    let mut out: Vec<Finding> = vec![];
    let tools = &lib.tools;
    let u = doc.units;
    let len = |mm: f64| format!("{} {}", u.fmt(mm), u.suffix());
    let feed = |mm_min: f64| format!("{:.0} {}", u.from_mm(mm_min), u.feed_suffix());

    // Which table, and how to talk to it. Without either there's no program to write.
    let machine: Option<&Machine> = match lib.machine_of(doc) {
        Ok(m) => {
            match lib.post_of(m) {
                Err(e) => out.push(Finding::new(Level::Block, e, vec![])),
                Ok(p) => {
                    let bad = p.problems();
                    if !bad.is_empty() {
                        out.push(Finding::new(Level::Block, format!("The post-processor \"{}\" has mistakes in it: {}. Fix them in the Posts window.", p.name, bad.join("; ")), vec![]));
                    }
                }
            }
            Some(m)
        }
        Err(e) => {
            out.push(Finding::new(Level::Block, e, vec![]));
            None
        }
    };

    // What gets cut, and by which operations.
    let mut cut: Vec<&Entity> = vec![];
    let mut no_op: Vec<Id> = vec![];
    let mut reference: Vec<Id> = vec![];
    let mut hidden: Vec<(String, usize)> = vec![];
    let mut ops_of: HashMap<Id, Vec<usize>> = HashMap::new();
    for e in &doc.entities {
        if e.contours.is_empty() {
            continue;
        }
        let ops = ops_cutting(doc, e.layer);
        let layer = doc.layer(e.layer);
        if ops.is_empty() {
            if layer.is_none_or(|l| l.cut) {
                no_op.push(e.id);
            } else {
                reference.push(e.id);
            }
            continue;
        }
        if let Some(l) = layer
            && !l.visible
        {
            match hidden.iter_mut().find(|h| h.0 == l.name) {
                Some(h) => h.1 += 1,
                None => hidden.push((l.name.clone(), 1)),
            }
        }
        cut.push(e);
        ops_of.insert(e.id, ops);
    }

    if !doc.operations.iter().any(|o| o.enabled) {
        out.push(Finding::new(Level::Block, "No cut operation is turned on, so nothing would be cut. Turn one on in the Operations tab.".into(), vec![]));
    } else if cut.is_empty() && !doc.entities.is_empty() {
        out.push(Finding::new(
            Level::Block,
            format!("None of the {} shapes will be cut: they're on reference layers or on layers no operation cuts. Turn on ✂ for their layer (Objects ▸ Layers) or add the layer to an operation.", doc.entities.len()),
            doc.entities.iter().map(|e| e.id).collect(),
        ));
    }

    // Off the table: the torch would run into the end stops.
    let mut told: HashSet<Id> = HashSet::new();
    if let Some(m) = machine {
        let off: Vec<Id> = doc.off_bed(m.bed_w, m.bed_h).into_iter().filter(|id| ops_of.contains_key(id)).collect();
        if !off.is_empty() {
            told.extend(&off);
            out.push(Finding::new(
                Level::Block,
                format!("{} shape(s) are outside the table's cutting area ({} × {}): the torch would run into the end of its travel. Move them onto the sheet or use Nest (parts Nest couldn't fit wait below the sheet: delete them or add a sheet).", off.len(), len(m.bed_w), len(m.bed_h)),
                off,
            ));
        }
    }
    // Off the sheet: cutting air, and height control can dive off the edge.
    let sheet = BBox::from_pts(v2(0.0, 0.0), v2(doc.sheet.w, doc.sheet.h));
    let on_sheet = |bb: &BBox| {
        let o = doc.sheet_origin(doc.nearest_sheet(bb.center()));
        sheet.expand(1e-3).contains_box(&BBox { min: bb.min - o, max: bb.max - o })
    };
    let off_sheet: Vec<Id> = cut.iter().filter(|e| !e.bbox().is_empty() && !on_sheet(&e.bbox())).map(|e| e.id).collect();
    if !off_sheet.is_empty() {
        told.extend(&off_sheet);
        out.push(Finding::new(
            Level::Warn,
            format!("{} shape(s) hang off the sheet: the torch would cut air there and the height control can dive at the edge. Parts Nest couldn't fit are parked beside the sheet; delete them or add a sheet.", off_sheet.len()),
            off_sheet,
        ));
    }
    out.extend(path_past_the_edge(doc, tp, machine, &told));

    // Each operation's settings.
    let has_z = machine.is_none_or(|m| m.has_z);
    for (oi, op) in doc.operations.iter().enumerate() {
        if !op.enabled || !ops_of.values().any(|v| v.contains(&oi)) {
            continue;
        }
        let t = &op.tool;
        let name = &op.name;
        if !(t.feed > 0.0) {
            out.push(Finding::new(Level::Block, format!("Operation \"{name}\": the feed rate is 0, so the machine would never move. Set the speed from the cut chart."), vec![]));
        }
        if has_z && t.ihs {
            if t.cut_height <= 0.0 || t.pierce_height <= 0.0 {
                out.push(Finding::new(Level::Warn, format!("Operation \"{name}\": pierce or cut height is 0, so no touch-off or torch height moves will be written."), vec![]));
            } else if t.pierce_height <= t.cut_height {
                out.push(Finding::new(
                    Level::Block,
                    format!("Operation \"{name}\": pierce height ({}) must be higher than cut height ({}), or molten metal blows straight back into the nozzle.", len(t.pierce_height), len(t.cut_height)),
                    vec![],
                ));
            }
        }
        if op.side != CutSide::OnLine && (t.kerf < 0.25 || t.kerf > 5.0) {
            out.push(Finding::new(
                Level::Warn,
                format!("Operation \"{name}\": kerf {} looks wrong (plasma kerf is usually {}–{}). Typed in the wrong units?", len(t.kerf), len(0.75), len(2.5)),
                vec![],
            ));
        }
        if let Some(chart) = tools.iter().find(|c| c.name == t.name)
            && chart.feed > 0.0
            && t.feed > 0.0
        {
            let r = t.feed / chart.feed;
            if !(0.5..=2.0).contains(&r) {
                out.push(Finding::new(
                    Level::Warn,
                    format!("Operation \"{name}\": feed {} is {:.1}× the cut chart's {}. A typo?", feed(t.feed), r, feed(chart.feed)),
                    vec![],
                ));
            }
        }
        if let Some(m) = machine
            && m.rapid > 0.0
            && t.feed > m.rapid
        {
            out.push(Finding::new(Level::Warn, format!("Operation \"{name}\": feed {} is faster than the machine's rapid speed ({}). A typo?", feed(t.feed), feed(m.rapid)), vec![]));
        }
        if let Some(f) = chart_mismatch(doc, oi, tools) {
            out.push(f);
        }
    }

    for (name, n) in &hidden {
        out.push(Finding::new(Level::Warn, format!("Layer \"{name}\" is hidden, but its {n} shape(s) WILL be cut. Turn off ✂ for the layer if they shouldn't be."), vec![]));
    }
    if !no_op.is_empty() && !cut.is_empty() {
        out.push(Finding::new(Level::Warn, format!("{} shape(s) aren't on a layer any operation cuts, so they won't be cut.", no_op.len()), no_op));
    }
    if !reference.is_empty() {
        out.push(Finding::new(Level::Info, format!("{} shape(s) on reference layers (bend lines, notes…) won't be cut.", reference.len()), reference));
    }

    // Shape problems, on what will be cut.
    let thick = doc.sheet.thickness;
    let mut open = vec![];
    let mut sub_kerf = vec![];
    let mut tiny_holes = vec![];
    // Details the hole groups already deal with (a pilot hole, a drill mark) are listed below.
    let place = |id: Id, b: &BBox| (id, [b.min.x, b.min.y, b.max.x, b.max.y].map(|v| (v * 1000.0).round() as i64));
    let handled: HashSet<_> = tp.adjusted.iter().filter(|a| !matches!(a.kind, AdjustKind::Skipped | AdjustKind::NarrowGap | AdjustKind::NarrowNeck | AdjustKind::ClosedGap)).map(|a| place(a.entity, &a.bbox)).collect();
    for e in &cut {
        let ops = &ops_of[&e.id];
        let on_line = ops.iter().all(|&i| doc.operations[i].side == CutSide::OnLine);
        let kerf = ops.iter().map(|&i| doc.operations[i].tool.kerf).fold(0.0, f64::max);
        for c in &e.contours {
            if !c.closed && !on_line && !(c.verts.len() > 2 && c.start().near(c.end(), 0.01)) {
                open.push(e.id);
            }
            let bb = c.bbox();
            let size = bb.w().min(bb.h());
            if handled.contains(&place(e.id, &bb)) {
                continue;
            }
            if c.closed && !on_line && size < kerf * 1.2 {
                sub_kerf.push(e.id);
            } else if c.closed && size < thick.max(0.1) {
                tiny_holes.push(e.id);
            }
        }
    }
    open.dedup();
    sub_kerf.dedup();
    tiny_holes.dedup();
    if !open.is_empty() {
        out.push(Finding::new(
            Level::Warn,
            format!("{} open path(s) will be cut on the line with no kerf allowance (and holes inside a broken outline come out a kerf too big). If they should be closed outlines, use Modify ▸ Combine ▸ Join open paths.", open.len()),
            open,
        ));
    }
    if !sub_kerf.is_empty() {
        out.push(Finding::new(Level::Warn, format!("{} shape(s) are smaller than about the kerf: they'll come out as a blob or vanish.", sub_kerf.len()), sub_kerf));
    }
    if !tiny_holes.is_empty() {
        out.push(Finding::new(
            Level::Info,
            format!("{} detail(s) are smaller than the material thickness: plasma holes that small come out tapered or undersize. Consider drilling them.", tiny_holes.len()),
            tiny_holes,
        ));
    }
    // Pieces that drop free inside cut-outs (letter centres). Copies drawn on top of each other
    // are the toolpath's own warning: it cuts them once.
    let loops: Vec<(Id, &Contour)> = cut.iter().flat_map(|e| e.contours.iter().filter(|c| c.closed).map(move |c| (e.id, c))).collect();
    let outlines: Vec<&Contour> = loops.iter().map(|l| l.1).collect();
    let copy = region::duplicates(&outlines);
    let single: Vec<usize> = (0..loops.len()).filter(|&i| copy[i].is_none()).collect();
    let nest = region::nesting(&single.iter().map(|&i| outlines[i]).collect::<Vec<_>>());
    let mut islands: Vec<Id> = single.iter().zip(&nest.depth).filter(|(_, d)| **d >= 2 && **d % 2 == 0).map(|(&i, _)| loops[i].0).collect();
    islands.dedup();
    if !islands.is_empty() {
        out.push(Finding::new(
            Level::Info,
            format!("{} piece(s) sit inside cut-outs and will drop free (letter centres like O, A, e?). Use Modify ▸ Bridges if they should stay.", islands.len()),
            islands,
        ));
    }

    for w in &tp.warnings {
        out.push(Finding::new(Level::Warn, w.msg.clone(), w.ids.clone()));
    }
    if !tp.adjusted.is_empty() {
        let ids: Vec<Id> = tp.adjusted.iter().map(|a| a.entity).collect();
        out.push(Finding::new(Level::Info, format!("{} small detail(s) get a special cut (pilot hole, drill mark or best effort). They're boxed in pink; the ⚑ list says what happens to each.", tp.adjusted.len()), ids));
    }
    out.sort_by_key(|f| std::cmp::Reverse(f.level));
    out
}

/// Cuts whose shape is fine but whose torch path isn't: outlines are cut half a kerf outside the
/// line and the lead-in starts further out still, so a part in the very corner of the sheet sends
/// the torch past it. `told` are shapes already reported for being off the sheet or table.
fn path_past_the_edge(doc: &Document, tp: &Toolpath, machine: Option<&Machine>, told: &HashSet<Id>) -> Vec<Finding> {
    let len = |mm: f64| format!("{} {}", doc.units.fmt(mm), doc.units.suffix());
    const EPS: f64 = 0.01;
    let mut out = vec![];
    let mut past_table: Vec<Id> = vec![];
    let mut past_sheet: Vec<Id> = vec![];
    let (mut over_table, mut over_sheet, mut behind) = (0.0f64, 0.0f64, 0.0f64);
    let mut reach: HashMap<usize, (BBox, Vec<Id>)> = HashMap::new();
    for c in &tp.cuts {
        let mut bb = BBox::from_pts(c.pierce, c.pierce);
        for s in c.segs() {
            bb = bb.union(&s.bbox());
        }
        // The sheet the program puts this cut on: its shape's.
        let k = doc.entity(c.entity).map(|e| doc.nearest_sheet(e.bbox().center())).unwrap_or(0);
        let o = doc.sheet_origin(k);
        let bb = BBox { min: bb.min - o, max: bb.max - o };
        let r = reach.entry(k).or_insert((BBox::EMPTY, vec![]));
        r.0 = r.0.union(&bb);
        r.1.push(c.entity);
        if told.contains(&c.entity) {
            continue;
        }
        if let Some(m) = machine {
            let over = (bb.max.x - m.bed_w).max(bb.max.y - m.bed_h);
            if over > EPS {
                over_table = over_table.max(over);
                past_table.push(c.entity);
                continue;
            }
        }
        let back = (-bb.min.x).max(-bb.min.y);
        let over = back.max(bb.max.x - doc.sheet.w).max(bb.max.y - doc.sheet.h);
        if over > EPS {
            over_sheet = over_sheet.max(over);
            behind = behind.max(back);
            past_sheet.push(c.entity);
        }
    }
    past_table.dedup();
    past_sheet.dedup();
    if let Some(m) = machine
        && !past_table.is_empty()
    {
        out.push(Finding::new(
            Level::Block,
            format!("The torch path of {} shape(s) runs {} past the end of the table ({} × {}): the shape fits, but the kerf and lead-in are outside it. Move them in by that much, or put the lead-in somewhere else.", past_table.len(), len(over_table), len(m.bed_w), len(m.bed_h)),
            past_table,
        ));
    } else if let Some(m) = machine
        && let Some((_, (bb, ids))) = reach.into_iter().find(|(_, (bb, ids))| !ids.iter().any(|i| told.contains(i)) && (bb.w() > m.bed_w + EPS || bb.h() > m.bed_h + EPS))
    {
        // Each end is only just over, but together it's more than the machine can travel.
        out.push(Finding::new(
            Level::Block,
            format!("With kerf and lead-ins this job needs {} × {} of travel, and the table only has {} × {}. Move the parts closer together or put the lead-ins inside.", len(bb.w()), len(bb.h()), len(m.bed_w), len(m.bed_h)),
            ids,
        ));
    }
    if !past_sheet.is_empty() {
        let zero = if behind > EPS { format!(" Zeroed in the table's corner, the torch would also run {} into the end stop.", len(behind)) } else { String::new() };
        out.push(Finding::new(
            Level::Warn,
            format!("The torch path of {} shape(s) runs up to {} off the edge of the sheet (kerf and lead-in): it would pierce or cut air there.{zero} Move them in from the edge.", past_sheet.len(), len(over_sheet)),
            past_sheet,
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Contour;

    fn doc_with(shapes: Vec<Contour>) -> Document {
        let mut d = Document::default();
        d.sheet.w = 48.0 * 25.4;
        d.sheet.h = 30.0 * 25.4;
        d.sheet.thickness = 0.0598 * 25.4;
        d.machine = library::builtin_machines().into_iter().find(|m| m.has_z).unwrap().name;
        d.operations.push(crate::cam::Operation::default());
        let l = d.default_layer();
        for c in shapes {
            d.add_entity(l, vec![c], None);
        }
        d
    }

    fn check(d: &Document) -> Vec<Finding> {
        job_check(d, &crate::cam::generate(d), &Library::builtin())
    }

    #[test]
    fn checks_catch_the_dangerous_things() {
        // A clean job: nothing blocks or warns.
        let d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        let f = check(&d);
        assert!(f.iter().all(|f| f.level == Level::Info), "{f:?}");

        // Off the table blocks.
        let d = doc_with(vec![Contour::rect(v2(3000.0, 25.0), v2(3100.0, 75.0))]);
        let f = check(&d);
        assert!(f.iter().any(|f| f.level == Level::Block && f.msg.contains("cutting area")), "{f:?}");

        // Pierce height below cut height blocks; a 10× feed typo warns.
        let mut d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        d.operations[0].tool.pierce_height = 0.5;
        d.operations[0].tool.feed *= 10.0;
        let f = check(&d);
        assert!(f.iter().any(|f| f.level == Level::Block && f.msg.contains("pierce height")), "{f:?}");
        assert!(f.iter().any(|f| f.level == Level::Warn && f.msg.contains("cut chart's")), "{f:?}");

        // 1/4" plate on the 16 ga chart: warned, with the right entry offered.
        let mut d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        d.sheet.thickness = 0.25 * 25.4;
        let f = check(&d);
        let m = f.iter().find(|f| f.msg.contains("cut chart for")).expect("mismatch found");
        assert_eq!(m.fix, Some(Fix::UseChart { op: 0, tool: "CUT60 · Mild steel 1/4\"".into() }));

        // Hidden layer still cut: warned. Reference layer: info only.
        let mut d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        let l = d.default_layer();
        d.layers.iter_mut().find(|x| x.id == l).unwrap().visible = false;
        let f = check(&d);
        assert!(f.iter().any(|f| f.level == Level::Warn && f.msg.contains("hidden")), "{f:?}");
        let mut d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        let r = d.layer_named("BEND_LINES");
        d.add_entity(r, vec![Contour::polyline(&[v2(30.0, 30.0), v2(30.0, 60.0)], false)], None);
        let f = check(&d);
        assert!(f.iter().all(|f| f.level == Level::Info), "{f:?}");
        assert!(f.iter().any(|f| f.msg.contains("reference layers")), "{f:?}");
    }

    #[test]
    fn the_whole_torch_path_has_to_fit_not_just_the_shape() {
        let m = library::builtin_machines().into_iter().find(|m| m.has_z).unwrap();
        let blocks = |d: &Document| check(d).into_iter().filter(|f| f.level == Level::Block).map(|f| f.msg).collect::<Vec<_>>();
        // Right up to the far edge of the table: the outside cut is past it.
        let mut d = doc_with(vec![Contour::rect(v2(m.bed_w - 60.0, 50.0), v2(m.bed_w - 0.1, 100.0))]);
        (d.sheet.w, d.sheet.h) = (m.bed_w, m.bed_h);
        assert!(blocks(&d).iter().any(|b| b.contains("past the end of the table")), "{:?}", blocks(&d));
        // The same part an inch further in is fine.
        let d = doc_with(vec![Contour::rect(v2(m.bed_w - 90.0, 50.0), v2(m.bed_w - 30.0, 100.0))]);
        assert!(blocks(&d).is_empty(), "{:?}", blocks(&d));
        // In the corner of the second sheet: measured from that sheet, not the first.
        let mut d = doc_with(vec![]);
        d.sheet_count = 2;
        let o = d.sheet_origin(1);
        let l = d.default_layer();
        let id = d.add_entity(l, vec![Contour::rect(o, o + v2(50.0, 50.0))], None);
        let f = check(&d);
        let w = f.iter().find(|f| f.msg.contains("off the edge of the sheet")).expect("lead-in off the sheet");
        assert_eq!((w.level, w.ids.clone()), (Level::Warn, vec![id]));
        assert!(w.msg.contains("end stop"), "{}", w.msg);
    }

    #[test]
    fn a_missing_machine_or_post_stops_the_job() {
        let mut d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        let tp = crate::cam::generate(&d);
        let mut lib = Library::builtin();
        lib.posts.retain(|p| !p.name.contains("FireControl"));
        assert!(job_check(&d, &tp, &lib).iter().any(|f| f.level == Level::Block && f.msg.contains("post-processor")));
        d.machine = "Dad's table".into();
        assert!(check(&d).iter().any(|f| f.level == Level::Block && f.msg.contains("Dad's table")));
    }
}
