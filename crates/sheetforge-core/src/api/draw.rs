//! Drawing and editing shapes.

use super::args::{Kind, Param, choice, flag, gap, ids, int, len, num, param, size, text};
use super::{Call, Command, Effect::*, cmd};
use crate::cam::{Lead, LeadKind};
use crate::doc::{Id, Prim};
use crate::edit;
use crate::geom::{BoolOp, Contour, Xform, v2};
use crate::nodes::{self, ProblemKind};
use crate::text::{Align, TextSpec};
use serde_json::{Value, json};

const ALL: Param = ids("Which shapes; left out = every shape.");
const THESE: Param = ids("Which shapes.").required();
pub const LAYER: Param = text("layer", "Layer to put it on (made if there's none of that name).");
const X: Param = len("x", "").required();
const Y: Param = len("y", "").required();
const TURN: Param = num("rotation", "Degrees.");

const TYPES: &[&str] = &["rect|rectangle", "circle", "line", "polygon", "star", "slot", "ellipse", "arc", "polyline", "text"];
const ALIGN: &[&str] = &["left", "center|centre", "right"];
const PROBLEMS: &[&str] = &["loop", "doubled", "tiny", "spike", "speck", "gap"];

pub static COMMANDS: &[Command] = &[
    cmd("list_shapes", Reads, "List shapes with id, layer, kind, bounding box and how many closed and open outlines each has.", &[int("limit", "How many to list (default 200).").at_least(1.0)], list_shapes),
    cmd("add_shape", Edits, "Draw a shape; returns its id. Each type takes its own parameters.", &[choice("type", TYPES, "").required(), LAYER], add_shape).by_choice(
        "type",
        &[
            ("rect", &[X, Y, size("w", "").required(), size("h", "").required(), gap("radius", "Corner radius.")]),
            ("circle", &[X, Y, size("d", "Diameter.").required()]),
            ("line", &[len("x1", "").required(), len("y1", "").required(), len("x2", "").required(), len("y2", "").required()]),
            ("polygon", &[X, Y, size("r", "Radius to the corners.").required(), int("sides", "Default 6.").at_least(3.0).at_most(200.0), TURN]),
            ("star", &[X, Y, size("r", "Radius to the tips.").required(), num("inner_ratio", "Inner radius as a part of r (default 0.45).").above(0.0).at_most(1.0), int("points", "How many tips (default 5).").at_least(3.0).at_most(200.0), TURN]),
            ("slot", &[len("x1", "").required(), len("y1", "").required(), len("x2", "").required(), len("y2", "").required(), size("width", "").required()]),
            ("ellipse", &[X, Y, size("rx", "").required(), size("ry", "").required(), TURN]),
            ("arc", &[X, Y, size("r", "").required(), num("start", "Start angle, degrees."), num("sweep", "Degrees, positive = counter-clockwise (default 90).").at_least(-360.0).at_most(360.0)]),
            ("polyline", &[param("points", Kind::Points, "[[x, y], …], at least two.").required(), flag("closed", "Default true.")]),
            (
                "text",
                &[
                    text("text", "").required(),
                    X,
                    Y,
                    size("size", "Capital letter height (default 1 inch)."),
                    text("font", ""),
                    flag("bold", ""),
                    choice("align", ALIGN, ""),
                    len("arc_radius", "Bend the text round a circle centred at x, y; negative = along the bottom."),
                ],
            ),
        ],
    ),
    cmd(
        "transform",
        Edits,
        "Move, turn, scale or mirror shapes. Turning, scaling and mirroring are about the middle of the selection. Done in the order listed.",
        &[ALL, param("translate", Kind::Point, "Move by [dx, dy]."), param("move_to", Kind::Point, "Put the lower left corner of the bounding box at [x, y]."), num("rotate", "Degrees counter-clockwise."), num("scale", "1 = as it is.").above(0.0), choice("mirror", &["x", "y"], "x = left to right, y = top to bottom.")],
        transform,
    ),
    cmd("delete", Edits, "Delete shapes. To delete every shape, pass all: true instead of ids.", &[ids("Which shapes."), flag("all", "")], delete),
    cmd("duplicate", Edits, "Copy shapes. Returns the new ids.", &[THESE, param("offset", Kind::Point, "Where the copy goes from the original, [dx, dy] (default half an inch right).")], duplicate),
    cmd(
        "array",
        Edits,
        "Copies in a grid of cols × rows (the original is the first).",
        &[ALL, int("cols", "").required().at_least(1.0).at_most(500.0), int("rows", "Default 1.").at_least(1.0).at_most(500.0), gap("gap", "Between their bounding boxes (default 1/4 inch)."), flag("common_line", "Space them one kerf apart and turn on common-line cutting, so shared edges are cut once.")],
        array,
    ),
    cmd("join", Edits, "Join open paths whose ends touch into longer paths and closed loops.", &[ALL, gap("tolerance", "Biggest gap to close (default 0.1 mm).")], join),
    cmd("trim", Edits, "Trim at a point: removes the piece of the nearest line or arc back to where other shapes cross it.", &[X, Y], trim),
    cmd("boolean", Edits, "Union, subtract or intersect closed shapes, holes and all. The first id is the one the others are taken from.", &[THESE, choice("op", &["union", "subtract", "intersect"], "").required()], boolean),
    cmd("weld", Edits, "Merge overlapping shapes (script text, layered art) into one clean set of outlines, so overlaps aren't cut through.", &[ALL], weld),
    cmd("offset", Edits, "New outlines a distance away. A shape grows as a piece of metal: its outside moves out, holes in it get smaller.", &[THESE, len("distance", "Positive = grow.").required(), flag("keep", "Keep the originals (default true).")], offset),
    cmd("backing_plate", Edits, "A solid plate around art: the outlines moved out and merged. Turns letters or a silhouette into one connected piece.", &[ALL, size("distance", "How far past the art.").required(), LAYER], backing_plate),
    cmd("add_bridges", Edits, "Stencil bridges, so pieces inside cut-outs (letter centres) stay attached.", &[THESE, size("width", "Default 2.5 mm."), flag("vertical", "Bridges run up and down instead of across.")], add_bridges),
    cmd("fillet", Edits, "Round (or chamfer) the sharp corners between straight edges.", &[ALL, size("radius", "").required(), flag("chamfer", "Cut the corners straight instead.")], fillet),
    cmd("simplify", Edits, "Re-fit dense paths (traced or downloaded art) into fewer lines and arcs.", &[ALL, size("tolerance", "How far the new path may stray (default 0.1 mm).")], simplify),
    cmd("find_problems", Reads, "Look for bits that will cut badly: little loops, big self-crossings, doubled nodes, tiny jogs, spikes, specks and small gaps. Lists each with its shape, place and size.", &[ids("Which shapes; left out = everything visible.")], find_problems),
    cmd("fix_problems", Edits, "Fix what find_problems found. Big crossings may be on purpose, so they're only reported. Text is left alone.", &[ids("Which shapes; left out = everything visible."), choice("kind", PROBLEMS, "Only this kind.")], fix_problems),
    cmd("remove_duplicates", Edits, "Delete shapes that sit exactly on top of another on the same layer (common in downloaded DXFs).", &[ALL], remove_duplicates),
    cmd(
        "set_lead",
        Edits,
        "Give shapes their own lead-in instead of the operation's, or choose where their cut starts.",
        &[THESE, choice("kind", &["arc", "line", "none", "default"], "default = back to the operation's."), size("length", "Arc radius or line length."), param("start", Kind::Either(&Kind::Point, &Kind::Bool), "[x, y] = start at the nearest point on the outline; false = forget chosen starts.")],
        set_lead,
    ),
];

fn list_shapes(c: &mut Call) -> Result<Value, String> {
    let list: Vec<Value> = c
        .doc
        .entities
        .iter()
        .take(c.a.int("limit").unwrap_or(200))
        .map(|e| {
            let closed = e.contours.iter().filter(|c| c.closed).count();
            json!({"id": e.id, "layer": c.doc.layer(e.layer).map(|l| &l.name), "kind": e.kind_name(), "group": e.group, "bbox": c.bbox(&e.bbox()), "closed": closed, "open": e.contours.len() - closed})
        })
        .collect();
    Ok(json!({"total": c.doc.entities.len(), "shapes": list}))
}

fn add_shape(c: &mut Call) -> Result<Value, String> {
    let a = c.a;
    let at = a.xy("x", "y");
    let l = |k: &str| a.len(k).unwrap_or(0.0);
    let turn = |or: f64| a.num("rotation").unwrap_or(or).to_radians();
    let prim = match a.choice("type", TYPES).unwrap_or_default() {
        "rect" => Prim::Rect { a: at, b: at + v2(l("w"), l("h")), radius: l("radius") },
        "circle" => Prim::Circle { c: at, r: l("d") / 2.0 },
        "line" => Prim::Line { a: a.xy("x1", "y1"), b: a.xy("x2", "y2") },
        "polygon" => Prim::Polygon { c: at, r: l("r"), sides: a.int("sides").unwrap_or(6), rot: turn(0.0) },
        "star" => Prim::Star { c: at, r_out: l("r"), r_in: l("r") * a.num("inner_ratio").unwrap_or(0.45), points: a.int("points").unwrap_or(5), rot: turn(90.0) },
        "slot" => Prim::Slot { a: a.xy("x1", "y1"), b: a.xy("x2", "y2"), r: l("width") / 2.0 },
        "ellipse" => Prim::Ellipse { c: at, rx: l("rx"), ry: l("ry"), rot: turn(0.0) },
        "arc" => Prim::Arc { c: at, r: l("r"), start: a.num("start").unwrap_or(0.0).to_radians(), sweep: a.num("sweep").unwrap_or(90.0).to_radians() },
        "text" => {
            let mut t = TextSpec { text: a.text("text").unwrap_or_default().into(), size: a.len("size").unwrap_or(25.4), pos: at, arc_radius: l("arc_radius"), ..Default::default() };
            t.align = align(c).unwrap_or(if t.arc_radius != 0.0 { Align::Center } else { Align::Left });
            style(c, &mut t);
            c.fonts()?;
            Prim::Text(t)
        }
        _ => {
            let pts = a.points("points").unwrap_or_default();
            let closed = a.flag("closed").unwrap_or(true);
            if pts.len() < 2 || !pts.iter().any(|p| p.dist(pts[0]) > 1e-6) {
                return Err("polyline needs at least two different points".into());
            }
            let layer = c.layer();
            let id = c.doc.add_entity(layer, vec![Contour::polyline(&pts, closed)], None);
            return Ok(json!({"id": id, "bbox": c.bbox(&c.doc.bbox_of(&[id]))}));
        }
    };
    let cs = prim.build(c.fonts);
    if c.doc.bbox().union(&cs.iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()))).is_empty() || cs.iter().all(|c| c.length() < 1e-6) {
        return Err(if matches!(prim, Prim::Text(_)) { "no font could draw that text" } else { "that shape has no size" }.into());
    }
    let layer = c.layer();
    let id = c.doc.add_entity(layer, cs, Some(prim));
    Ok(json!({"id": id, "bbox": c.bbox(&c.doc.bbox_of(&[id]))}))
}

pub(super) fn align(c: &Call) -> Option<Align> {
    c.a.choice("align", ALIGN).map(|a| match a {
        "center" => Align::Center,
        "right" => Align::Right,
        _ => Align::Left,
    })
}

pub(super) fn style(c: &Call, t: &mut TextSpec) {
    if let Some(f) = c.a.text("font") {
        t.family = f.into();
    }
    if let Some(b) = c.a.flag("bold") {
        t.bold = b;
    }
}

fn transform(c: &mut Call) -> Result<Value, String> {
    let ids = c.ids()?;
    let a = c.a;
    if !["translate", "move_to", "rotate", "scale", "mirror"].iter().any(|k| a.has(k)) {
        return Err("say what to do: translate, move_to, rotate, scale or mirror".into());
    }
    let bb = c.doc.bbox_of(&ids);
    let mut xf = Xform::IDENTITY;
    if let Some(t) = a.point("translate") {
        xf = xf.then(&Xform::translate(t));
    }
    if let Some(m) = a.point("move_to") {
        xf = Xform::translate(m - bb.min);
    }
    let mid = xf.apply(bb.center());
    if let Some(r) = a.num("rotate") {
        xf = xf.then(&Xform::about(mid, Xform::rotate(r.to_radians())));
    }
    if let Some(s) = a.num("scale") {
        xf = xf.then(&Xform::about(mid, Xform::scale(s, s)));
    }
    match a.text("mirror") {
        Some(m) if m.eq_ignore_ascii_case("x") => xf = xf.then(&Xform::about(mid, Xform::scale(-1.0, 1.0))),
        Some(_) => xf = xf.then(&Xform::about(mid, Xform::scale(1.0, -1.0))),
        None => {}
    }
    c.doc.transform_entities(&ids, &xf, c.fonts);
    Ok(json!({"bbox": c.bbox(&c.doc.bbox_of(&ids))}))
}

fn delete(c: &mut Call) -> Result<Value, String> {
    // Deleting everything has to be asked for in so many words.
    if c.a.has("ids") == c.a.on("all") {
        return Err("say which shapes: ids [..], or all: true to delete every shape".into());
    }
    let ids = c.ids()?;
    c.doc.remove_entities(&ids);
    Ok(json!({"deleted": ids.len()}))
}

fn duplicate(c: &mut Call) -> Result<Value, String> {
    let ids = c.ids()?;
    let new = c.doc.duplicate(&ids, c.a.point("offset").unwrap_or(v2(12.7, 0.0)));
    Ok(c.made(&new))
}

fn array(c: &mut Call) -> Result<Value, String> {
    let ids = c.ids()?;
    let shared = c.a.on("common_line");
    let gap = if shared { c.doc.main_kerf() } else { c.a.len("gap").unwrap_or(0.25 * 25.4) };
    let new = edit::array(c.doc, &ids, c.a.int("cols").unwrap_or(1), c.a.int("rows").unwrap_or(1), v2(gap, gap))?;
    if shared {
        for op in c.doc.operations.iter_mut().filter(|o| o.tabs == 0) {
            op.common_line = true;
        }
    }
    let mut r = c.made(&new);
    r["gap"] = json!(c.out(gap));
    Ok(r)
}

fn join(c: &mut Call) -> Result<Value, String> {
    let j = edit::join(c.doc, &c.ids()?, c.a.len("tolerance").unwrap_or(0.1))?;
    Ok(json!({"ids": j.ids, "open_before": j.open_before, "closed_loops_made": j.closed}))
}

fn trim(c: &mut Call) -> Result<Value, String> {
    let left = edit::trim(c.doc, c.a.xy("x", "y"), 5.0)?;
    Ok(json!({"pieces_left": left}))
}

fn boolean(c: &mut Call) -> Result<Value, String> {
    let op = match c.a.choice("op", &["union", "subtract", "intersect"]) {
        Some("union") => BoolOp::Union,
        Some("subtract") => BoolOp::Subtract,
        _ => BoolOp::Intersect,
    };
    let id = edit::boolean(c.doc, &c.ids()?, op)?;
    Ok(json!({"id": id, "bbox": c.bbox(&c.doc.bbox_of(&[id])), "outlines": c.shape(id)?.contours.len()}))
}

fn weld(c: &mut Call) -> Result<Value, String> {
    let (id, n) = edit::weld(c.doc, &c.ids()?)?;
    Ok(json!({"id": id, "contours": n}))
}

fn offset(c: &mut Call) -> Result<Value, String> {
    let new = edit::offset(c.doc, &c.ids()?, c.a.len("distance").unwrap_or(0.0), c.a.flag("keep").unwrap_or(true))?;
    Ok(c.made(&new))
}

fn backing_plate(c: &mut Call) -> Result<Value, String> {
    let ids = c.ids()?;
    let layer = c.layer();
    let new = edit::backing_plate(c.doc, &ids, c.a.len("distance").unwrap_or(0.0), layer)?;
    Ok(c.made(&new))
}

fn add_bridges(c: &mut Call) -> Result<Value, String> {
    let id = edit::bridges(c.doc, &c.ids()?, c.a.len("width").unwrap_or(2.5), c.a.on("vertical"))?;
    Ok(json!({"id": id}))
}

fn fillet(c: &mut Call) -> Result<Value, String> {
    let ids = c.ids()?;
    let (n, smaller) = edit::corners(c.doc, &ids, c.a.len("radius").unwrap_or(0.0), c.a.on("chamfer"))?;
    Ok(json!({"shapes": ids.len(), "corners": n, "made_smaller_to_fit": smaller}))
}

fn simplify(c: &mut Call) -> Result<Value, String> {
    let (before, after) = edit::simplify(c.doc, &c.ids()?, c.a.len("tolerance").unwrap_or(0.1));
    Ok(json!({"vertices_before": before, "vertices_after": after}))
}

fn problem_ids(c: &Call) -> Result<Option<Vec<Id>>, String> {
    if c.a.has("ids") { c.ids().map(Some) } else { Ok(None) }
}

fn find_problems(c: &mut Call) -> Result<Value, String> {
    let left = nodes::find_problems(c.doc, problem_ids(c)?.as_deref(), &Default::default());
    let list: Vec<Value> = left.iter().take(200).map(|q| json!({"kind": q.kind.label(), "shape": q.entity, "x": c.out(q.at.x), "y": c.out(q.at.y), "size": c.out(q.size), "fix": q.kind.fix_label(), "safe_to_fix": q.kind.auto()})).collect();
    Ok(json!({"count": left.len(), "problems": list}))
}

fn fix_problems(c: &mut Call) -> Result<Value, String> {
    let kind = c.a.choice("kind", PROBLEMS).map(|k| match k {
        "loop" => ProblemKind::Loop,
        "doubled" => ProblemKind::Doubled,
        "tiny" => ProblemKind::Tiny,
        "spike" => ProblemKind::Spike,
        "speck" => ProblemKind::Speck,
        _ => ProblemKind::Gap,
    });
    let ids = problem_ids(c)?;
    let fixed = nodes::fix_all(c.doc, ids.as_deref(), &Default::default(), kind);
    // A shape that was only a speck is gone now.
    let ids = ids.map(|v| v.into_iter().filter(|i| c.doc.entity(*i).is_some()).collect::<Vec<_>>());
    let left = nodes::find_problems(c.doc, ids.as_deref(), &Default::default());
    let list: Vec<Value> = left.iter().take(200).map(|q| json!({"kind": q.kind.label(), "shape": q.entity, "x": c.out(q.at.x), "y": c.out(q.at.y), "size": c.out(q.size), "fix": q.kind.fix_label(), "safe_to_fix": q.kind.auto()})).collect();
    Ok(json!({"fixed": fixed, "count": left.len(), "problems": list}))
}

fn remove_duplicates(c: &mut Call) -> Result<Value, String> {
    let ids = c.ids()?;
    Ok(json!({"removed": c.doc.remove_duplicates(&ids)}))
}

fn set_lead(c: &mut Call) -> Result<Value, String> {
    let ids = c.ids()?;
    let a = c.a;
    if !["kind", "length", "start"].iter().any(|k| a.has(k)) {
        return Err("say what to change: kind, length or start".into());
    }
    let usual = c.doc.main_cut_op().map_or(Lead::arc(0.15 * 25.4), |o| o.lead_in);
    let kind = a.choice("kind", &["arc", "line", "none", "default"]);
    for id in &ids {
        let Some(e) = c.doc.entity_mut(*id) else { continue };
        let now = e.lead_in.unwrap_or(usual);
        let length = a.len("length").unwrap_or(if now.length > 0.0 { now.length } else { usual.length });
        match kind {
            Some("arc") => e.lead_in = Some(Lead { kind: LeadKind::Arc, length, angle: 90.0 }),
            Some("line") => e.lead_in = Some(Lead { kind: LeadKind::Line, length, angle: 90.0 }),
            Some("none") => e.lead_in = Some(Lead { kind: LeadKind::None, length: 0.0, angle: 0.0 }),
            Some(_) => e.lead_in = None,
            None if a.has("length") => e.lead_in = Some(Lead { length, ..now }),
            None => {}
        }
        if a.flag("start") == Some(false) {
            e.start_hints.clear();
        }
        if let Some(w) = a.point("start")
            && let Some(o) = e.contours.iter().min_by(|a, b| a.distance(w).total_cmp(&b.distance(w))).cloned()
            && let Some((sg, t, _)) = o.closest(w)
        {
            e.start_hints.retain(|h| o.distance(*h) > 6.0);
            e.start_hints.push(o.seg(sg).at(t));
        }
    }
    if a.flag("start") == Some(true) {
        return Err("start is a point [x, y], or false to forget the chosen starts".into());
    }
    Ok(json!({"ok": true, "shapes": ids.len()}))
}
