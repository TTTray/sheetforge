//! Job checks: what will actually be cut, and anything that would ruin the parts, the torch or
//! the table. One list shared by the app's Design check, the check before saving G-code and the
//! API, so they never disagree.

use crate::cam::{CutSide, Tool, Toolpath};
use crate::doc::{Document, Id};
use crate::geom::{BBox, Contour, V2, v2};
use crate::library::{self, Machine};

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
/// it matches, or when the entry's name doesn't say what it's for). Cheap: fine every frame.
pub fn chart_mismatch(doc: &Document, oi: usize, tools: &[Tool]) -> Option<Finding> {
    let op = doc.operations.get(oi)?;
    let u = doc.units;
    let len = |mm: f64| format!("{} {}", u.fmt(mm), u.suffix());
    let name = &op.name;
    let t = &op.tool;
    if !op.enabled || op.side == CutSide::OnLine || doc.sheet.thickness <= 0.0 {
        return None;
    }
    let (_, mat, th) = library::tool_spec(&t.name)?;
    if library::same_material(&mat, &doc.sheet.material) && library::same_thickness(th, doc.sheet.thickness) {
        return None;
    }
    let sheet = library::thickness_name(&doc.sheet.material, doc.sheet.thickness).unwrap_or_else(|| len(doc.sheet.thickness));
    let chart = library::thickness_name(&mat, th).unwrap_or_else(|| len(th));
    let mut f = Finding::new(
        Level::Warn,
        format!(
            "Operation \"{name}\" uses the cut chart for {chart} {}, but the sheet is {sheet} {}: wrong speed and amps (it may not cut through, or it will warp the sheet).",
            mat.to_lowercase(),
            doc.sheet.material.to_lowercase()
        ),
        vec![],
    );
    if let Some(better) = library::tool_for_sheet(tools, &t.name, &doc.sheet.material, doc.sheet.thickness) {
        f.fix = Some(Fix::UseChart { op: oi, tool: better.name.clone() });
    }
    Some(f)
}

/// Everything to check before cutting. `tp` is the toolpath of this document; `tools` is the
/// cut-chart library (for spotting typos and sheet/chart mismatches).
pub fn job_check(doc: &Document, tp: &Toolpath, machine: Option<&Machine>, tools: &[Tool]) -> Vec<Finding> {
    let mut out: Vec<Finding> = vec![];
    let u = doc.units;
    let len = |mm: f64| format!("{} {}", u.fmt(mm), u.suffix());
    let feed = |mm_min: f64| format!("{:.0} {}", u.from_mm(mm_min), u.feed_suffix());

    // What gets cut, and by which operations.
    let mut cut_ids: Vec<Id> = vec![];
    let mut no_op: Vec<Id> = vec![];
    let mut reference: Vec<Id> = vec![];
    let mut hidden: Vec<(String, usize)> = vec![];
    let mut ops_of: std::collections::HashMap<Id, Vec<usize>> = Default::default();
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
        cut_ids.push(e.id);
        ops_of.insert(e.id, ops);
    }

    if !doc.operations.iter().any(|o| o.enabled) {
        out.push(Finding::new(Level::Block, "No cut operation is turned on, so nothing would be cut. Turn one on in the Operations tab.".into(), vec![]));
    } else if cut_ids.is_empty() && !doc.entities.is_empty() {
        out.push(Finding::new(
            Level::Block,
            format!("None of the {} shapes will be cut: they're on reference layers or on layers no operation cuts. Turn on ✂ for their layer (Objects ▸ Layers) or add the layer to an operation.", doc.entities.len()),
            doc.entities.iter().map(|e| e.id).collect(),
        ));
    }

    // Off the table: the torch would run into the end stops.
    if let Some(m) = machine {
        let off: Vec<Id> = doc.off_bed(m.bed_w, m.bed_h).into_iter().filter(|id| cut_ids.contains(id)).collect();
        if !off.is_empty() {
            out.push(Finding::new(
                Level::Block,
                format!("{} shape(s) are outside the table's cutting area ({} × {}): the torch would run into the end of its travel. Move them onto the sheet or use Nest (parts Nest couldn't fit wait below the sheet: delete them or add a sheet).", off.len(), len(m.bed_w), len(m.bed_h)),
                off,
            ));
        }
    }
    // Off the sheet: cutting air, and height control can dive off the edge.
    let sheets: Vec<BBox> = (0..doc.sheet_count.max(1))
        .map(|k| {
            let o = doc.sheet_origin(k);
            BBox::from_pts(o, o + v2(doc.sheet.w, doc.sheet.h))
        })
        .collect();
    let eps = 1e-3;
    let off_sheet: Vec<Id> = doc
        .entities
        .iter()
        .filter(|e| cut_ids.contains(&e.id))
        .filter(|e| {
            let bb = e.bbox();
            !bb.is_empty() && !sheets.iter().any(|s| bb.min.x >= s.min.x - eps && bb.min.y >= s.min.y - eps && bb.max.x <= s.max.x + eps && bb.max.y <= s.max.y + eps)
        })
        .map(|e| e.id)
        .collect();
    if !off_sheet.is_empty() {
        out.push(Finding::new(
            Level::Warn,
            format!("{} shape(s) hang off the sheet: the torch would cut air there and the height control can dive at the edge. Parts Nest couldn't fit are parked beside the sheet; delete them or add a sheet.", off_sheet.len()),
            off_sheet,
        ));
    }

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
    if !no_op.is_empty() && !cut_ids.is_empty() {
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
    for e in doc.entities.iter().filter(|e| cut_ids.contains(&e.id)) {
        let ops = &ops_of[&e.id];
        let on_line = ops.iter().all(|&i| doc.operations[i].side == CutSide::OnLine);
        let kerf = ops.iter().map(|&i| doc.operations[i].tool.kerf).fold(0.0, f64::max);
        for c in &e.contours {
            if !c.closed && !on_line && !(c.verts.len() > 2 && c.start().near(c.end(), 0.01)) {
                open.push(e.id);
            }
            let bb = c.bbox();
            let size = bb.w().min(bb.h());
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
    // Duplicates stacked on top of each other: cut twice.
    let cut_ents: Vec<&crate::doc::Entity> = doc.entities.iter().filter(|e| cut_ids.contains(&e.id)).collect();
    let mut dups = vec![];
    for (i, a) in cut_ents.iter().enumerate().take(3000) {
        for b in &cut_ents[i + 1..] {
            if a.contours.len() == b.contours.len()
                && a.contours.iter().zip(&b.contours).all(|(x, y)| x.verts.len() == y.verts.len() && x.bbox().min.near(y.bbox().min, 1e-3) && x.bbox().max.near(y.bbox().max, 1e-3) && (x.area() - y.area()).abs() < 1e-3)
            {
                dups.push(b.id);
            }
        }
    }
    dups.dedup();
    if !dups.is_empty() {
        out.push(Finding::new(Level::Warn, format!("{} duplicate shape(s) sit exactly on top of others: they'd be cut twice. Modify ▸ Combine ▸ Remove duplicates.", dups.len()), dups));
    }
    // Pieces that drop free inside cut-outs (letter centres).
    {
        let loops: Vec<(Id, &Contour, Vec<V2>)> = cut_ents.iter().flat_map(|e| e.contours.iter().filter(|c| c.closed).map(move |c| (e.id, c, c.flatten(0.2)))).collect();
        if loops.len() < 3000 {
            let mut islands = vec![];
            for (i, (id, c, _)) in loops.iter().enumerate() {
                let probe = c.start();
                let depth = loops
                    .iter()
                    .enumerate()
                    .filter(|(j, (_, o, poly))| *j != i && o.area().abs() > c.area().abs() && o.bbox().contains_box(&c.bbox()) && crate::geom::point_in_poly(poly, probe))
                    .count();
                if depth >= 2 && depth % 2 == 0 {
                    islands.push(*id);
                }
            }
            islands.dedup();
            if !islands.is_empty() {
                out.push(Finding::new(
                    Level::Info,
                    format!("{} piece(s) sit inside cut-outs and will drop free (letter centres like O, A, e?). Use Modify ▸ Bridges if they should stay.", islands.len()),
                    islands,
                ));
            }
        }
    }

    for w in &tp.warnings {
        out.push(Finding::new(Level::Warn, w.clone(), vec![]));
    }
    if !tp.adjusted.is_empty() {
        let ids: Vec<Id> = tp.adjusted.iter().map(|a| a.entity).collect();
        out.push(Finding::new(Level::Info, format!("{} small detail(s) get a special cut (pilot hole, drill mark or best effort). They're boxed in pink; the ⚑ list says what happens to each.", tp.adjusted.len()), ids));
    }
    out.sort_by(|a, b| b.level.cmp(&a.level));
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
        d.operations.push(crate::cam::Operation::default());
        let l = d.default_layer();
        for c in shapes {
            d.add_entity(l, vec![c], None);
        }
        d
    }

    fn machine() -> Machine {
        library::builtin_machines().into_iter().find(|m| m.has_z).unwrap()
    }

    #[test]
    fn checks_catch_the_dangerous_things() {
        let tools = library::builtin_tools();
        // A clean job: nothing blocks or warns.
        let d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        let tp = crate::cam::generate(&d);
        let f = job_check(&d, &tp, Some(&machine()), &tools);
        assert!(f.iter().all(|f| f.level == Level::Info), "{f:?}");

        // Off the table blocks.
        let d = doc_with(vec![Contour::rect(v2(3000.0, 25.0), v2(3100.0, 75.0))]);
        let tp = crate::cam::generate(&d);
        let f = job_check(&d, &tp, Some(&machine()), &tools);
        assert!(f.iter().any(|f| f.level == Level::Block && f.msg.contains("cutting area")), "{f:?}");

        // Pierce height below cut height blocks; a 10× feed typo warns.
        let mut d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        d.operations[0].tool.pierce_height = 0.5;
        d.operations[0].tool.feed *= 10.0;
        let tp = crate::cam::generate(&d);
        let f = job_check(&d, &tp, Some(&machine()), &tools);
        assert!(f.iter().any(|f| f.level == Level::Block && f.msg.contains("pierce height")), "{f:?}");
        assert!(f.iter().any(|f| f.level == Level::Warn && f.msg.contains("cut chart's")), "{f:?}");

        // 1/4" plate on the 16 ga chart: warned, with the right entry offered.
        let mut d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        d.sheet.thickness = 0.25 * 25.4;
        let tp = crate::cam::generate(&d);
        let f = job_check(&d, &tp, Some(&machine()), &tools);
        let m = f.iter().find(|f| f.msg.contains("cut chart for")).expect("mismatch found");
        assert_eq!(m.fix, Some(Fix::UseChart { op: 0, tool: "CUT60 · Mild steel 1/4\"".into() }));

        // Hidden layer still cut: warned. Reference layer: info only.
        let mut d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        let l = d.default_layer();
        d.layers.iter_mut().find(|x| x.id == l).unwrap().visible = false;
        let tp = crate::cam::generate(&d);
        let f = job_check(&d, &tp, Some(&machine()), &tools);
        assert!(f.iter().any(|f| f.level == Level::Warn && f.msg.contains("hidden")), "{f:?}");
        let mut d = doc_with(vec![Contour::rect(v2(25.0, 25.0), v2(125.0, 75.0))]);
        let r = d.layer_named("BEND_LINES");
        d.add_entity(r, vec![Contour::polyline(&[v2(30.0, 30.0), v2(30.0, 60.0)], false)], None);
        let tp = crate::cam::generate(&d);
        let f = job_check(&d, &tp, Some(&machine()), &tools);
        assert!(f.iter().all(|f| f.level == Level::Info), "{f:?}");
        assert!(f.iter().any(|f| f.msg.contains("reference layers")), "{f:?}");
    }
}
