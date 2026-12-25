//! The job: sheet, machine, nesting, cut operations, checks and G-code.

use super::args::{Args, Kind, Param, choice, flag, gap, ids, int, num, param, size, text};
use super::{Call, Command, Effect::*, by_name, cmd, report, round, write_out};
use crate::cam::{self, CutKind, CutOrder, CutSide, HoleAction, HoleRule, Lead, LeadKind, Operation, SizeUnit};
use crate::check::{Level, job_check};
use crate::doc::{Document, Id, Units};
use crate::job::{self, Setup};
use crate::library::{self, Remnant};
use crate::nest::{self, Gravity, NestOpts};
use crate::sim::StepKind;
use crate::tune::{How, Test, Tuning};
use serde_json::{Value, json};
use std::path::Path;

const UNITS: &[&str] = &["inch|in|inches", "mm|millimeters|millimetres"];
const SIDES: &[&str] = &["auto", "outside", "inside", "online|on_line|on"];
const LEADS: &[&str] = &["none", "line", "arc"];
const ORDERS: &[&str] = &["optimized|optimised", "nearest", "left_to_right|lefttoright", "bottom_to_top|bottomtotop"];
const SIZE_UNITS: &[&str] = &["Length", "Kerf", "Thickness"];
const TESTS: &[&str] = &["speed", "cut_height", "pierce_delay", "kerf"];
const ACTIONS: &[&str] = &["Normal", "Undersize", "BestEffort", "OnLine", "Mark", "Skip"];

const HOLE_RULE: &[Param] = &[
    text("name", ""),
    flag("enabled", "Default true."),
    num("limit", "Holes smaller than this are in the group.").required().above(0.0),
    choice("unit", SIZE_UNITS, "What limit counts in: drawing units (default), kerf widths or material thicknesses."),
    choice("action", ACTIONS, "").required(),
    num("feed_pct", "Percent of the normal feed (default 100).").at_least(1.0).at_most(200.0),
    flag("thc_off", ""),
    flag("center_pierce", "Pierce in the middle."),
    flag("lead_out", ""),
    flag("circles_only", "Round holes only."),
    size("undersize_d", "Undersize: the diameter to cut instead."),
];

pub static COMMANDS: &[Command] = &[
    cmd("summary", Reads, "The document at a glance: units, sheet, machine, layers, shapes, operations, number of cuts, time and warnings.", &[], summary),
    cmd("new_document", Replaces, "Start a new empty drawing (keeps the machine, units, sheet and main cut operation).", &[], new_document),
    cmd("open_project", Replaces, "Open a .sfg project.", &[text("path", "Full path of the file."), text("json", "Or the project itself, as text.")], open_project),
    cmd("save_project", Reads, "Save the project as a .sfg file.", &[text("path", "").required()], |c| {
        let path = c.a.text("path").unwrap_or_default();
        write_out(Path::new(path), &["sfg", "json"], c.doc.save_json())?;
        Ok(json!({"written": path}))
    }),
    cmd(
        "set_sheet",
        Edits,
        "Set the sheet, the display units and how many sheets the job has (side by side; each gets its own G-code file).",
        &[choice("units", UNITS, "Lengths in this call and after are in these."), size("width", ""), size("height", ""), size("thickness", ""), text("material", "Mild steel, Stainless, Aluminum…"), int("sheets", "").at_least(1.0).at_most(100.0), flag("full_sheet", "true = forget the outline of a leftover piece.")],
        set_sheet,
    ),
    cmd("list_library", Reads, "List the machines, post-processors and cut-chart rows.", &[], list_library),
    cmd("set_machine", Edits, "Choose the machine.", &[text("name", "Its name, or enough of it to tell it from the others.").required()], set_machine),
    cmd(
        "nest",
        Edits,
        "Fit parts onto the sheet by their true shape, around anything already on it. Parts that don't fit are moved beside the sheet.",
        &[
            ids("The parts; left out = every shape."),
            gap("spacing", "Between parts."),
            gap("margin", "From the sheet's edge."),
            num("rotation_step", "Degrees between the angles it tries; 0 = don't turn parts.").at_least(0.0).at_most(360.0),
            int("copies", "How many of these parts in all (default 1).").at_least(1.0).at_most(10_000.0),
            flag("fill", "As many copies as fit on one sheet."),
            int("sheets", "How many sheets it may use (default 1).").at_least(1.0).at_most(100.0),
            choice("gravity", &["left", "bottom"], "Where parts gather: left leaves a strip on the right (default)."),
            flag("thorough", "false = quick, tries one order only."),
            flag("fill_holes", "Put small parts in the holes of big ones (default true)."),
        ],
        nest_parts,
    ),
    cmd("leftover", Reads, "Measure what's left of a sheet once its parts are cut.", &[int("sheet", "Which one (default 1, the first).").at_least(1.0), flag("strip", "true (default) = the biggest clean rectangle; false = an outline that follows the parts."), text("save", "Keep it in the list of leftovers under this name.")], leftover),
    cmd("list_remnants", Reads, "List the saved leftover pieces of sheet.", &[], list_remnants),
    cmd("use_remnant", Edits, "Make a saved leftover the sheet.", &[text("name", ""), int("index", "Or its number in list_remnants."), flag("delete", "Take it off the list instead.")], use_remnant),
    cmd("list_operations", Reads, "List the cut operations with all their settings, as set_operation takes them.", &[], |c| Ok((0..c.doc.operations.len()).map(|i| op_json(c, i)).collect())),
    cmd(
        "set_operation",
        Edits,
        "Change a cut operation, or add one when index is left out. Only what's given changes. Returns all its settings.",
        &[
            int("index", "Which one (0 = first); left out = add a new one."),
            text("name", ""),
            flag("enabled", ""),
            param("layers", Kind::Names, "Layers it cuts; empty = every layer that isn't reference."),
            choice("side", SIDES, "auto: outside of parts and inside of holes. online: on the line, for etching."),
            text("tool", "Cut-chart row (see list_library). Sets kerf, feed, amps, heights and delay; anything else given here goes on top."),
            gap("kerf", ""),
            size("feed", "Per minute."),
            num("amps", "").at_least(0.0),
            gap("pierce_height", ""),
            gap("cut_height", ""),
            num("pierce_delay", "Seconds.").at_least(0.0).at_most(60.0),
            size("plunge_rate", "From pierce to cut height, per minute."),
            num("end_delay", "Seconds before the torch goes off.").at_least(0.0).at_most(60.0),
            flag("thc", "Torch height control."),
            flag("ihs", "Touch off on the plate before each pierce."),
            choice("lead_in", LEADS, ""),
            gap("lead_in_length", ""),
            choice("lead_out", LEADS, ""),
            gap("lead_out_length", ""),
            gap("overcut", "Past the start point on closed cuts."),
            int("tabs", "Little uncut joints per part.").at_most(100.0),
            gap("tab_width", ""),
            gap("tab_max_size", "Tabs only on parts smaller than this; 0 = all."),
            flag("corner_lock", "Height control off through sharp corners and tight arcs."),
            num("corner_lock_angle", "Degrees.").at_least(1.0).at_most(179.0),
            gap("corner_lock_dist", ""),
            gap("corner_lock_radius", ""),
            flag("common_line", "Cut edges shared by parts one kerf apart only once."),
            choice("order", ORDERS, ""),
            gap("mark_height", "Torch height for drill marks."),
            num("mark_delay", "Seconds the torch burns a drill mark.").at_least(0.0).at_most(10.0),
            param("hole_rules", Kind::Items(HOLE_RULE), "Size groups for small holes, replacing the ones there."),
        ],
        set_operation,
    ),
    cmd("remove_operation", Edits, "Remove an operation.", &[int("index", "").required()], |c| {
        let i = op_index(c.doc, c.a.int("index").unwrap_or_default())?;
        c.doc.operations.remove(i);
        Ok(json!({"ok": true, "operations": c.doc.operations.iter().map(|o| &o.name).collect::<Vec<_>>()}))
    }),
    cmd("toolpath", Reads, "Work out the toolpath: cuts, pierces, lengths, time, warnings and what happens to each small hole.", &[], toolpath),
    cmd("design_check", Reads, "The check the app runs before saving G-code: cuts off the table or sheet, a cut chart that doesn't match the sheet, pierce and cut heights, feed typos, hidden or reference layers, open paths, details smaller than the kerf, copies, pieces that drop free. Each line starts with UNSAFE, warning or note.", &[], |c| Ok(json!(report::design_check(c.doc, c.lib)))),
    cmd(
        "post_gcode",
        Reads,
        "Write G-code for the drawing's machine. Runs design_check first and refuses if anything is unsafe; other findings come back as warnings. A job of several sheets gives a file for each.",
        &[text("path", "Where to write it; left out = only show it."), flag("dry_run", "Torch and height control stay off, to watch the motion."), int("max_lines", "How much of the program to show (default 40)."), flag("force", "Write it even though something is unsafe. Only when the user has said so.")],
        post_gcode,
    ),
    cmd("twin_check", Reads, "Run the posted program in the machine simulation: real torch height through touch-off, pierce and cut, torch and height control on and off. Returns run time, firings, the heights seen and any problems.", &[], twin_check),
    cmd(
        "test_cuts",
        Reads,
        "Write a small test-cut program that tunes the cut chart for the user's own cutter: a row of lines on a coupon, each with a slightly different speed, cut height or pierce delay, or a square and hole to measure for the kerf. Starts from the main operation's cut chart; the drawing isn't changed. Do them in that order. The user looks at the coupon and says which line is best; set that with set_operation. It has to be cut on scrap.",
        &[
            choice("test", TESTS, "").required(),
            num("from", "First line's value: speed or height in the drawing's units, delay in seconds. Left out = spread round the cut chart's value.").at_least(0.0),
            num("to", "Last line's value.").at_least(0.0),
            int("lines", "").at_least(2.0).at_most(15.0),
            flag("cut_free", "Cut the coupon out to turn it over (default true)."),
            text("path", "Where to write the program; left out = only describe the test."),
            flag("dry_run", "Torch off, to watch the motion."),
        ],
        test_cuts,
    ),
];

fn summary(c: &mut Call) -> Result<Value, String> {
    let doc = &*c.doc;
    let tp = cam::generate(doc);
    let machine = c.lib.machine_of(doc);
    let mut shapes: std::collections::HashMap<Id, usize> = Default::default();
    for e in &doc.entities {
        *shapes.entry(e.layer).or_default() += 1;
    }
    let mut r = json!({
        "units": if doc.units == Units::Inch { "inch" } else { "mm" },
        "sheet": {"w": c.out(doc.sheet.w), "h": c.out(doc.sheet.h), "material": doc.sheet.material, "thickness": c.out(doc.sheet.thickness)},
        "sheets": doc.sheet_count,
        "machine": doc.machine,
        "layers": doc.layers.iter().map(|l| json!({"name": l.name, "cut": l.cut, "shapes": shapes.get(&l.id).copied().unwrap_or(0)})).collect::<Vec<_>>(),
        "shapes": doc.entities.len(),
        "bbox": c.bbox(&doc.bbox()),
        "operations": doc.operations.iter().map(|o| &o.name).collect::<Vec<_>>(),
        "cuts": tp.cuts.len(),
        "warnings": tp.warning_texts(),
        "notes": tp.notes,
    });
    match machine {
        Ok(m) => r["estimated_seconds"] = json!(tp.stats(doc, m.rapid, m.touch_off_time()).seconds.round()),
        Err(e) => r["machine_problem"] = json!(e),
    }
    Ok(r)
}

fn new_document(c: &mut Call) -> Result<Value, String> {
    *c.doc = c.doc.fresh();
    Ok(json!({"ok": true}))
}

fn open_project(c: &mut Call) -> Result<Value, String> {
    let text = match (c.a.text("json"), c.a.text("path")) {
        (Some(j), None) => j.to_string(),
        (None, Some(p)) => crate::util::read_text(Path::new(p)).map_err(|e| format!("{p}: {e}"))?,
        _ => return Err("give path (or json)".into()),
    };
    *c.doc = Document::load_json(&text)?;
    let mut r = json!({"shapes": c.doc.entities.len(), "machine": c.doc.machine});
    if let Err(e) = c.lib.machine_of(c.doc) {
        r["machine_problem"] = json!(e);
    }
    Ok(r)
}

fn set_sheet(c: &mut Call) -> Result<Value, String> {
    if let Some(u) = c.a.choice("units", UNITS) {
        c.doc.units = if u == "mm" { Units::Mm } else { Units::Inch };
    }
    let a = c.a.in_units(c.doc.units);
    let s = &mut c.doc.sheet;
    let resized = a.has("width") || a.has("height");
    s.w = a.len("width").unwrap_or(s.w);
    s.h = a.len("height").unwrap_or(s.h);
    s.thickness = a.len("thickness").unwrap_or(s.thickness);
    if let Some(m) = a.text("material") {
        s.material = m.into();
    }
    if a.on("full_sheet") || resized {
        // The outline of a leftover belongs to the size it was measured at.
        s.outline = None;
    }
    c.doc.sheet_count = a.int("sheets").unwrap_or(c.doc.sheet_count);
    c.doc.sanitize();
    let s = &c.doc.sheet;
    Ok(json!({"w": c.out(s.w), "h": c.out(s.h), "thickness": c.out(s.thickness), "material": s.material, "units": if c.doc.units == Units::Mm { "mm" } else { "inch" }, "sheets": c.doc.sheet_count, "remnant": s.outline.is_some()}))
}

fn list_library(c: &mut Call) -> Result<Value, String> {
    let l = &*c.lib;
    Ok(json!({
        "machines": l.machines.iter().map(|m| json!({"name": m.name, "post": m.post, "bed": [c.out(m.bed_w), c.out(m.bed_h)], "has_z": m.has_z, "thc": m.has_thc})).collect::<Vec<_>>(),
        "posts": l.posts.iter().map(|p| &p.name).collect::<Vec<_>>(),
        "cut_chart": l.tools.iter().map(|t| {
            let mut v = json!({"name": t.name, "amps": t.amps, "kerf": c.out(t.kerf), "feed": c.out(t.feed)});
            if t.has_spec() {
                v["material"] = json!(t.material);
                v["thickness"] = json!(c.out(t.thickness));
            }
            v
        }).collect::<Vec<_>>(),
        "problems": l.problems,
    }))
}

fn set_machine(c: &mut Call) -> Result<Value, String> {
    let want = library::current_name(c.a.text("name").unwrap_or_default());
    c.doc.machine = by_name(&c.lib.machines, |m| &m.name, want, "machine")?.name.clone();
    Ok(json!({"machine": c.doc.machine}))
}

fn nest_parts(c: &mut Call) -> Result<Value, String> {
    let ids = c.ids()?;
    let a = c.a;
    let d = NestOpts::default();
    let o = NestOpts {
        spacing: a.len("spacing").unwrap_or(d.spacing),
        margin: a.len("margin").unwrap_or(d.margin),
        rotation_step: a.num("rotation_step").unwrap_or(d.rotation_step),
        gravity: match a.choice("gravity", &["left", "bottom"]) {
            Some("bottom") => Gravity::Bottom,
            Some(_) => Gravity::Left,
            None => d.gravity,
        },
        thorough: a.flag("thorough").unwrap_or(d.thorough),
        fill_holes: a.flag("fill_holes").unwrap_or(d.fill_holes),
        ..d
    };
    let kerf = c.doc.main_kerf();
    let (copies, fill, sheets) = (a.int("copies").unwrap_or(1), a.on("fill"), a.int("sheets").unwrap_or(1));
    let pct = |u: f64| (u * 1000.0).round() / 10.0;
    if fill && (copies > 1 || sheets > 1) {
        return Err("fill puts as many as fit on one sheet: leave out copies and sheets".into());
    }
    if sheets > 1 {
        let (r, all) = nest::nest_copies_sheets(c.doc, &ids, kerf, &o, copies, sheets);
        return Ok(json!({"placed": r.placed(), "per_sheet": r.per_sheet, "unplaced": r.unplaced.len(), "utilisation_pct": r.utilisation.iter().map(|u| pct(*u)).collect::<Vec<_>>(), "sheets": c.doc.sheet_count, "ids": all, "summary": r.summary()}));
    }
    let (r, ids) = if copies > 1 || fill {
        nest::nest_copies(c.doc, &ids, kerf, &o, copies, fill)
    } else {
        let r = nest::nest(c.doc, &ids, kerf, &o);
        for (ents, xf) in &r.placed {
            c.doc.transform_entities(ents, xf, c.fonts);
        }
        nest::park_unplaced(c.doc, &r.unplaced);
        (r, ids)
    };
    let mut out = json!({"placed": r.placed.len(), "unplaced": r.unplaced.len(), "utilisation_pct": pct(r.utilisation), "ids": ids});
    if !r.unplaced.is_empty() {
        out["note"] = json!("parts that didn't fit were moved beside the sheet");
    }
    Ok(out)
}

fn leftover(c: &mut Call) -> Result<Value, String> {
    let k = c.a.int("sheet").unwrap_or(1) - 1;
    if k >= c.doc.sheet_count.max(1) {
        return Err(format!("the job has {} sheet(s)", c.doc.sheet_count.max(1)));
    }
    let strip = c.a.flag("strip").unwrap_or(true);
    let (o, area) = nest::leftover(c.doc, k, c.doc.main_kerf() + 0.25 * 25.4, strip).ok_or("nothing worth keeping is left of that sheet")?;
    let mut out = json!({"area": c.area(area), "pct_of_sheet": (area / (c.doc.sheet.w * c.doc.sheet.h) * 1000.0).round() / 10.0, "bbox": c.bbox(&o.bbox()), "points": o.verts.len()});
    if let Some(name) = c.a.text("save") {
        c.lib.add_remnant(library::remnant_from(&c.doc.sheet, &o, strip, name))?;
        out["saved"] = json!(name);
    }
    Ok(out)
}

fn list_remnants(c: &mut Call) -> Result<Value, String> {
    let one = |(i, r): (usize, &Remnant)| json!({"index": i, "name": r.name, "material": r.material, "thickness": c.out(r.thickness), "w": c.out(r.w), "h": c.out(r.h), "shaped": r.outline.is_some(), "area": c.area(r.area()), "date": r.date});
    Ok(c.lib.remnants.iter().enumerate().map(one).collect())
}

fn use_remnant(c: &mut Call) -> Result<Value, String> {
    let r = match (c.a.text("name"), c.a.int("index")) {
        (Some(n), None) => by_name(&c.lib.remnants, |r| &r.name, n, "leftover")?.clone(),
        (None, Some(i)) => c.lib.remnants.get(i).cloned().ok_or("there's no leftover with that number (see list_remnants)")?,
        _ => return Err("give name or index (see list_remnants)".into()),
    };
    if c.a.on("delete") {
        c.lib.remove_remnant(&r)?;
        return Ok(json!({"deleted": r.name}));
    }
    c.doc.sheet.use_remnant(&r);
    c.doc.sheet_count = 1;
    Ok(json!({"sheet": r.name, "w": c.out(r.w), "h": c.out(r.h), "shaped": r.outline.is_some()}))
}

fn op_index(doc: &Document, i: usize) -> Result<usize, String> {
    if i < doc.operations.len() { Ok(i) } else { Err(format!("there's no operation {i}: there are {} (the first is 0)", doc.operations.len())) }
}

fn lead_name(l: &Lead) -> &'static str {
    match l.kind {
        LeadKind::None => "none",
        LeadKind::Line => "line",
        LeadKind::Arc => "arc",
    }
}

fn op_json(c: &Call, i: usize) -> Value {
    let o = &c.doc.operations[i];
    let r = |mm: f64| c.out(mm);
    let rule = |h: &HoleRule| {
        json!({
            "name": h.name, "enabled": h.enabled, "limit": if h.unit == SizeUnit::Length { r(h.limit) } else { round(h.limit) }, "unit": format!("{:?}", h.unit), "action": format!("{:?}", h.action),
            "feed_pct": h.feed_pct, "thc_off": h.thc_off, "center_pierce": h.center_pierce, "lead_out": h.lead_out, "circles_only": h.circles_only, "undersize_d": r(h.undersize_d),
        })
    };
    json!({
        "index": i, "name": o.name, "enabled": o.enabled,
        "layers": o.layers.iter().filter_map(|l| c.doc.layer(*l).map(|x| &x.name)).collect::<Vec<_>>(),
        "side": match o.side { CutSide::Auto => "auto", CutSide::Outside => "outside", CutSide::Inside => "inside", CutSide::OnLine => "online" },
        "tool": o.tool.name, "kerf": r(o.tool.kerf), "feed": r(o.tool.feed), "amps": o.tool.amps,
        "pierce_height": r(o.tool.pierce_height), "cut_height": r(o.tool.cut_height), "pierce_delay": o.tool.pierce_delay, "plunge_rate": r(o.tool.plunge_rate), "end_delay": o.tool.end_delay,
        "thc": o.tool.thc, "ihs": o.tool.ihs,
        "lead_in": lead_name(&o.lead_in), "lead_in_length": r(o.lead_in.length), "lead_out": lead_name(&o.lead_out), "lead_out_length": r(o.lead_out.length), "overcut": r(o.overcut),
        "tabs": o.tabs, "tab_width": r(o.tab_width), "tab_max_size": r(o.tab_max_size),
        "corner_lock": o.corner_lock, "corner_lock_angle": o.corner_lock_angle, "corner_lock_dist": r(o.corner_lock_dist), "corner_lock_radius": r(o.corner_lock_radius),
        "common_line": o.common_line,
        "order": match o.order { CutOrder::Optimized => "optimized", CutOrder::Nearest => "nearest", CutOrder::LeftToRight => "left_to_right", CutOrder::BottomToTop => "bottom_to_top" },
        "mark_height": r(o.mark.height), "mark_delay": o.mark.delay,
        "hole_rules": o.hole_rules.iter().map(rule).collect::<Vec<_>>(),
    })
}

fn set_operation(c: &mut Call) -> Result<Value, String> {
    let a = c.a;
    let i = match a.int("index") {
        Some(i) => op_index(c.doc, i)?,
        None => {
            c.doc.operations.push(Operation::default());
            c.doc.operations.len() - 1
        }
    };
    let layers: Option<Vec<Id>> = a.names("layers").map(|v| v.into_iter().map(|n| c.doc.layer_named(n)).collect());
    let op = &mut c.doc.operations[i];
    if let Some(l) = layers {
        op.layers = l;
    }
    if let Some(t) = a.text("tool") {
        // The operation's own row, which may no longer be in the library, is always known.
        if !op.tool.name.eq_ignore_ascii_case(t) || c.lib.tools.iter().any(|x| x.name.eq_ignore_ascii_case(t)) {
            op.tool = by_name(&c.lib.tools, |t| &t.name, t, "cut-chart row")?.clone();
        }
    }
    let lens = [
        ("kerf", &mut op.tool.kerf),
        ("feed", &mut op.tool.feed),
        ("pierce_height", &mut op.tool.pierce_height),
        ("cut_height", &mut op.tool.cut_height),
        ("plunge_rate", &mut op.tool.plunge_rate),
        ("lead_in_length", &mut op.lead_in.length),
        ("lead_out_length", &mut op.lead_out.length),
        ("overcut", &mut op.overcut),
        ("tab_width", &mut op.tab_width),
        ("tab_max_size", &mut op.tab_max_size),
        ("corner_lock_dist", &mut op.corner_lock_dist),
        ("corner_lock_radius", &mut op.corner_lock_radius),
        ("mark_height", &mut op.mark.height),
    ];
    for (k, v) in lens {
        *v = a.len(k).unwrap_or(*v);
    }
    for (k, v) in [("amps", &mut op.tool.amps), ("pierce_delay", &mut op.tool.pierce_delay), ("end_delay", &mut op.tool.end_delay), ("corner_lock_angle", &mut op.corner_lock_angle), ("mark_delay", &mut op.mark.delay)] {
        *v = a.num(k).unwrap_or(*v);
    }
    for (k, v) in [("enabled", &mut op.enabled), ("thc", &mut op.tool.thc), ("ihs", &mut op.tool.ihs), ("corner_lock", &mut op.corner_lock), ("common_line", &mut op.common_line)] {
        *v = a.flag(k).unwrap_or(*v);
    }
    for (k, v) in [("lead_in", &mut op.lead_in.kind), ("lead_out", &mut op.lead_out.kind)] {
        *v = match a.choice(k, LEADS) {
            Some("none") => LeadKind::None,
            Some("line") => LeadKind::Line,
            Some(_) => LeadKind::Arc,
            None => *v,
        };
    }
    if let Some(n) = a.text("name") {
        op.name = n.into();
    }
    if let Some(n) = a.int("tabs") {
        op.tabs = n as u32;
    }
    if let Some(s) = a.choice("side", SIDES) {
        op.side = match s {
            "outside" => CutSide::Outside,
            "inside" => CutSide::Inside,
            "online" => CutSide::OnLine,
            _ => CutSide::Auto,
        };
    }
    if let Some(o) = a.choice("order", ORDERS) {
        op.order = match o {
            "nearest" => CutOrder::Nearest,
            "left_to_right" => CutOrder::LeftToRight,
            "bottom_to_top" => CutOrder::BottomToTop,
            _ => CutOrder::Optimized,
        };
    }
    if let Some(rules) = a.items("hole_rules") {
        op.hole_rules = rules.iter().map(hole_rule).collect();
    }
    cam::sanitize_operation(op);
    Ok(op_json(c, i))
}

fn hole_rule(a: &Args) -> HoleRule {
    let unit = match a.choice("unit", SIZE_UNITS) {
        Some("Kerf") => SizeUnit::Kerf,
        Some("Thickness") => SizeUnit::Thickness,
        _ => SizeUnit::Length,
    };
    let action = match a.choice("action", ACTIONS) {
        Some("Undersize") => HoleAction::Undersize,
        Some("BestEffort") => HoleAction::BestEffort,
        Some("OnLine") => HoleAction::OnLine,
        Some("Mark") => HoleAction::Mark,
        Some("Skip") => HoleAction::Skip,
        _ => HoleAction::Normal,
    };
    HoleRule {
        name: a.text("name").unwrap_or("Small holes").into(),
        enabled: a.flag("enabled").unwrap_or(true),
        limit: if unit == SizeUnit::Length { a.len("limit") } else { a.num("limit") }.unwrap_or(0.0),
        unit,
        action,
        feed_pct: a.num("feed_pct").unwrap_or(100.0),
        thc_off: a.on("thc_off"),
        center_pierce: a.on("center_pierce"),
        lead_out: a.on("lead_out"),
        // Only a round hole has a smaller diameter to cut.
        circles_only: a.on("circles_only") || action == HoleAction::Undersize,
        undersize_d: a.len("undersize_d").unwrap_or(0.125 * 25.4),
    }
}

fn toolpath(c: &mut Call) -> Result<Value, String> {
    let m = c.lib.machine_of(c.doc)?;
    let tp = cam::generate(c.doc);
    let st = tp.stats(c.doc, m.rapid, m.touch_off_time());
    let count = |k: CutKind| tp.cuts.iter().filter(|c| c.kind == k).count();
    Ok(json!({
        "cuts": tp.cuts.len(), "pierces": st.pierces, "outer": count(CutKind::Outer), "holes": count(CutKind::Hole), "open": count(CutKind::Open),
        "cut_length": c.out(st.cut_length), "rapid_length": c.out(st.rapid_length), "estimated_time": crate::util::fmt_duration(st.seconds),
        "warnings": tp.warnings.iter().map(|w| if w.ids.is_empty() { json!(w.msg) } else { json!({"what": w.msg, "ids": w.ids}) }).collect::<Vec<_>>(),
        "notes": tp.notes,
        "adjusted": tp.adjusted.iter().map(|a| json!({"id": a.entity, "what": a.kind.describe(), "size": c.out(a.size), "group": a.group})).collect::<Vec<_>>(),
        "small_holes": tp.holes.iter().map(|h| json!({"id": h.entity, "size": c.out(h.size), "round": h.round, "group": h.group, "action": h.action.label(), "cut_d": h.cut_d.map(|d| c.out(d))})).collect::<Vec<_>>(),
        "hole_groups": tp.groups.iter().map(|g| json!({"group": g.0, "action": g.1.label(), "feed_pct": g.2, "holes": g.3})).collect::<Vec<_>>(),
    }))
}

/// A test-cut program for tuning a cutter: its own small job, not part of the drawing.
fn test_cuts(c: &mut Call) -> Result<Value, String> {
    let u = c.doc.units;
    let m = c.lib.machine_of(c.doc)?;
    let t = match c.a.choice("test", TESTS) {
        Some("cut_height") => Test::Height,
        Some("pierce_delay") => Test::Delay,
        Some("kerf") => Test::Kerf,
        _ => Test::Speed,
    };
    let tool = c.doc.main_cut_op().map(|o| o.tool.clone()).unwrap_or_default();
    let mut tu = Tuning::new(tool, m, u);
    tu.cut_free = c.a.flag("cut_free").unwrap_or(true);
    if let Some(l) = tu.ladder_mut(t) {
        let v = |k: &str| if t == Test::Delay { c.a.num(k) } else { c.a.len(k) };
        l.first = v("from").unwrap_or(l.first);
        l.last = v("to").unwrap_or(l.last);
        l.count = c.a.int("lines").unwrap_or(l.count);
    }
    let job = tu.job(t, c.lib, &c.doc.machine, u)?;
    let path = c.a.text("path").map(Path::new);
    let g = job.program(c.lib, path.and_then(|p| p.file_stem()).and_then(|s| s.to_str()).unwrap_or(t.slug()), c.a.on("dry_run"))?;
    if let Some(p) = path {
        write_out(p, &gcode_exts(&c.lib.post_of(m)?.extension), &g)?;
    }
    let scrap = tu.scrap(t, u);
    Ok(json!({
        "test": t.label(), "cut_chart": tu.tool.name, "lines": job.values.iter().map(|v| t.show(*v, u)).collect::<Vec<_>>(),
        "scrap": [c.out(scrap.x), c.out(scrap.y)], "stops_before_each_line": job.how == How::Stops, "written": path,
        "at_the_table": tu.steps(t, c.lib, &c.doc.machine, u),
        "look_for": t.signs().map(|(what, looks)| format!("{what}: {looks}")), "then": t.choose(),
    }))
}

/// G-code file types a post may write: its own extension and the usual ones.
fn gcode_exts(own: &str) -> Vec<&str> {
    let mut v = vec!["nc", "tap", "ngc", "gcode", "cnc"];
    if !own.is_empty() && !v.iter().any(|x| x.eq_ignore_ascii_case(own)) {
        v.push(own);
    }
    v
}

fn post_gcode(c: &mut Call) -> Result<Value, String> {
    let doc = &*c.doc;
    let tp = cam::generate(doc);
    let path = c.a.text("path").map(Path::new);
    let name = path.and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "program".into());
    let post = Setup::of(doc, c.lib)?.post;
    // The same checks as the app's "Before you save".
    let found = job_check(doc, &tp, c.lib);
    let at = |l: Level| found.iter().filter(|f| f.level == l).map(|f| f.msg.as_str()).collect::<Vec<_>>();
    let unsafe_ = at(Level::Block);
    if !unsafe_.is_empty() && !c.a.on("force") {
        return Err(format!("not written, this program would be unsafe: {} (fix it, or pass force: true only if the user is sure)", unsafe_.join(" · ")));
    }
    let progs = job::programs(doc, &tp, c.lib, &name, c.a.on("dry_run"))?;
    let max = c.a.int("max_lines").unwrap_or(40);
    let mut files = vec![];
    for p in &progs {
        let written = match path {
            Some(chosen) => {
                let to = job::program_path(chosen, p.sheet, doc.sheet_count, &post.extension);
                write_out(&to, &gcode_exts(&post.extension), &p.gcode)?;
                Some(to.display().to_string())
            }
            None => None,
        };
        let lines: Vec<&str> = p.gcode.lines().collect();
        files.push(json!({"sheet": p.sheet + 1, "cuts": p.toolpath.cuts.len(), "lines": lines.len(), "written": written, "head": lines[..max.min(lines.len())].join("\n"), "tail": lines[lines.len().saturating_sub(5)..].join("\n")}));
    }
    let mut warnings = unsafe_;
    warnings.extend(at(Level::Warn));
    // One sheet: the file itself. More: a list.
    let mut r = if doc.sheet_count > 1 { json!({"sheets": files}) } else { files.remove(0) };
    r["post"] = json!(post.name);
    r["warnings"] = json!(warnings);
    Ok(r)
}

fn twin_check(c: &mut Call) -> Result<Value, String> {
    let doc = &*c.doc;
    let tp = cam::generate(doc);
    let setup = Setup::of(doc, c.lib)?;
    let range = |v: Vec<f64>| if v.is_empty() { Value::Null } else { json!([c.out(v.iter().copied().fold(f64::INFINITY, f64::min)), c.out(v.iter().copied().fold(0.0, f64::max))]) };
    let progs = job::programs(doc, &tp, c.lib, "check", false)?;
    let check = |p: &job::Program| {
        let tr = job::simulate(doc, p, setup);
        json!({
            "sheet": p.sheet + 1,
            "seconds": (tr.total * 10.0).round() / 10.0,
            "firings": tr.cuts,
            "probes": tr.steps.iter().filter(|s| s.kind == StepKind::Probe).count(),
            "pierce_height": range(tr.steps.iter().filter(|s| s.kind == StepKind::Dwell && s.torch).map(|s| s.a.z.max(0.0)).collect()),
            "cut_height": range(tr.steps.iter().filter(|s| s.kind == StepKind::Feed && s.torch && s.xy_len() > 0.5).map(|s| s.a.z.max(0.0)).collect()),
            "problems": tr.warnings,
        })
    };
    Ok(progs.iter().map(check).collect())
}
