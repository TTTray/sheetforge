//! Constraint sketches.

use super::args::{Kind, choice, ids, int, len, num, param, size};
use super::{Call, Command, Effect::*, cmd, round};
use crate::doc::{Entity, Id, Prim};
use crate::geom::{BBox, Contour, V2, Xform};
use crate::sketch::{Constraint as K, Curve, Pattern, Sketch};
use serde_json::{Value, json};

const ID: super::Param = param("id", Kind::Id, "The sketch.").required();

const KINDS: &[&str] = &[
    "horizontal", "vertical", "parallel", "perpendicular", "equal", "tangent", "coincident", "point_on_curve", "midpoint", "distance", "hdistance", "vdistance", "length", "radius", "diameter", "angle", "concentric", "collinear",
    "point_line_distance", "line_distance", "symmetric", "construction", "fix",
];

pub static COMMANDS: &[Command] = &[
    cmd("sketch_from_shapes", Edits, "Turn shapes into one constraint sketch: lines and arcs share their end points, and horizontal, vertical and tangent constraints are added. Returns the sketch's id and what's in it.", &[ids("Which shapes.").required()], from_shapes),
    cmd("sketch_info", Reads, "A sketch's points, curves (line a b, arc c a b, circle c r), constraints with their index and value, and degrees of freedom.", &[ID], |c| info(c, c.a.id("id").unwrap_or_default())),
    cmd(
        "sketch_constrain",
        Edits,
        "Add a constraint. It's refused, and nothing changes, if it conflicts with the others. By kind: horizontal, vertical, length, radius, diameter, construction (curve; construction toggles reference lines that are never cut) · parallel, perpendicular, equal, tangent, concentric, collinear, line_distance, angle (curves a, b; angle in degrees at the shared corner) · coincident, distance, hdistance, vdistance (points a, b; coincident makes them one point, so later point numbers shift) · point_on_curve, midpoint, point_line_distance (point, curve) · symmetric (points a, b and curve = the mirror line) · fix (point).",
        &[ID, choice("kind", KINDS, "").required(), int("a", "First point or curve."), int("b", "Second point or curve."), int("point", ""), int("curve", ""), num("value", "For dimensions: a length in drawing units, or degrees for angle.")],
        constrain,
    ),
    cmd("sketch_edit", Edits, "Fillet, chamfer, mirror, offset, pattern, move or copy curves in a sketch. Copies in a mirror or pattern follow the original. Returns the curves' numbers.", &[ID, choice("op", EDITS, "").required()], sketch_edit).by_choice(
        "op",
        &[
            ("fillet", &[int("point", "The corner where two lines meet.").required(), size("radius", "").required()]),
            ("mirror", &[param("curves", Kind::Ints, "").required(), int("axis", "The line to mirror about.").required()]),
            ("offset", &[param("curves", Kind::Ints, "").required(), len("distance", "Positive = outward or left.").required()]),
            ("chamfer", &[int("point", "The corner where two lines meet.").required(), size("size", "How far back along the first line.").required(), size("size2", "Along the second line (default: the same).")]),
            ("pattern_circular", &[param("curves", Kind::Ints, "").required(), int("center", "The point to go round.").required(), int("count", "How many, the original included.").required(), num("angle", "Degrees to spread them over (default 360: evenly all round).")]),
            ("pattern_rectangular", &[param("curves", Kind::Ints, "").required(), int("columns", "").required(), len("dx", "From one column to the next.").required(), int("rows", ""), len("dy", "From one row to the next.")]),
            ("move", &[param("curves", Kind::Ints, "").required(), len("dx", ""), len("dy", ""), num("angle", "Degrees, about the curves' middle."), num("scale", "About the curves' middle."), param("copy", Kind::Bool, "Leave the original where it is.")]),
        ],
    ),
    cmd("sketch_set_dimension", Edits, "Change a dimension and solve again.", &[ID, int("index", "Which constraint, as numbered by sketch_info.").required(), num("value", "Drawing units, or degrees.").required()], set_dimension),
];

const EDITS: &[&str] = &["fillet", "mirror", "offset", "chamfer", "pattern_circular", "pattern_rectangular", "move"];

const CONFLICT: &str = "that conflicts with the other constraints, so it wasn't applied";

fn sketch_of(e: &mut Entity) -> Result<(&mut Sketch, &mut Vec<Contour>), String> {
    match &mut e.prim {
        Some(Prim::Sketch(sk)) => Ok((sk, &mut e.contours)),
        _ => Err("that shape isn't a sketch (make one with sketch_from_shapes)".into()),
    }
}

fn from_shapes(c: &mut Call) -> Result<Value, String> {
    let ids = c.ids()?;
    let ents = c.doc.picked(&ids);
    let cs: Vec<Contour> = ents.iter().flat_map(|e| e.contours.clone()).collect();
    let mut sk = Sketch::from_contours(&cs);
    sk.solve(None);
    let (layer, group) = (ents[0].layer, ents[0].group);
    c.doc.remove_entities(&ids);
    let id = c.doc.add_entity(layer, sk.contours(), Some(Prim::Sketch(sk)));
    c.doc.entity_mut(id).unwrap().group = group;
    Ok(json!({"id": id, "sketch": info(c, id)?}))
}

fn info(c: &Call, id: Id) -> Result<Value, String> {
    let Some(Prim::Sketch(sk)) = &c.shape(id)?.prim else { return Err("that shape isn't a sketch (make one with sketch_from_shapes)".into()) };
    let r = |v: f64| c.out(v);
    let apart = |a: usize, b: usize| r(sk.points[a].p.dist(sk.points[b].p));
    Ok(json!({
        "points": sk.points.iter().enumerate().map(|(i, p)| json!({"i": i, "x": r(p.p.x), "y": r(p.p.y), "fixed": p.fixed})).collect::<Vec<_>>(),
        "curves": sk.curves.iter().enumerate().map(|(i, k)| match *k {
            Curve::Line { a, b } => json!({"i": i, "type": "line", "a": a, "b": b, "length": apart(a, b)}),
            Curve::Arc { c, a, b } => json!({"i": i, "type": "arc", "center": c, "a": a, "b": b, "radius": apart(a, c)}),
            Curve::Circle { c, r: rad } => json!({"i": i, "type": "circle", "center": c, "radius": r(rad)}),
            Curve::Ellipse { c, m, r: rad } => json!({"i": i, "type": "ellipse", "center": c, "major_end": m, "major_radius": apart(c, m), "minor_radius": r(rad)}),
            Curve::Spline { ref pts, closed } => json!({"i": i, "type": "spline", "points": pts, "closed": closed}),
        }).collect::<Vec<_>>(),
        "construction": sk.construction,
        "constraints": sk.constraints.iter().enumerate().map(|(i, k)| json!({"index": i, "kind": k.label(), "value": k.value().map(|v| if k.is_angle() { round(v) } else { r(v) })})).collect::<Vec<_>>(),
        "dof": sk.dof(),
    }))
}

fn constrain(c: &mut Call) -> Result<Value, String> {
    let kind = c.a.choice("kind", KINDS).unwrap_or_default();
    let (point, curve) = (c.a.int("point"), c.a.int("curve"));
    let (a, b) = (c.a.int("a"), c.a.int("b"));
    let need = |o: Option<usize>, what: &str| o.ok_or_else(|| format!("{kind} needs {what}"));
    let one = || need(a.or(point).or(curve), "a curve or point");
    // Two of a kind, given as a and b, or with one of them as "point" or "curve".
    let two = || Ok::<_, String>((one()?, need(b.or(if a.is_some() { point.or(curve) } else { None }), "a and b")?));
    let on = || Ok::<_, String>((need(point, "point")?, need(curve, "curve")?));
    let length = || c.a.len("value").ok_or_else(|| format!("{kind} needs value"));
    let k = match kind {
        "horizontal" => K::Horizontal(one()?),
        "vertical" => K::Vertical(one()?),
        "parallel" => two().map(|(a, b)| K::Parallel(a, b))?,
        "perpendicular" => two().map(|(a, b)| K::Perpendicular(a, b))?,
        "equal" => two().map(|(a, b)| K::Equal(a, b))?,
        "tangent" => two().map(|(a, b)| K::Tangent(a, b))?,
        "coincident" => two().map(|(a, b)| K::Coincident(a, b))?,
        "concentric" => two().map(|(a, b)| K::Concentric(a, b))?,
        "collinear" => two().map(|(a, b)| K::Collinear(a, b))?,
        "point_on_curve" => on().map(|(p, c)| K::PointOnCurve(p, c))?,
        "midpoint" => on().map(|(p, c)| K::Midpoint(p, c))?,
        "point_line_distance" => K::PointLineDistance(on()?.0, on()?.1, length()?),
        "distance" => K::Distance(two()?.0, two()?.1, length()?),
        "hdistance" => K::HDistance(two()?.0, two()?.1, length()?),
        "vdistance" => K::VDistance(two()?.0, two()?.1, length()?),
        "line_distance" => K::LineDistance(two()?.0, two()?.1, length()?),
        "length" => K::Length(one()?, length()?),
        "radius" => K::Radius(one()?, length()?),
        "diameter" => K::Diameter(one()?, length()?),
        "angle" => K::Angle(two()?.0, two()?.1, c.a.num("value").ok_or("angle needs value (degrees)")?),
        "symmetric" => K::Symmetric(need(a, "points a and b")?, need(b, "points a and b")?, need(curve, "curve (the mirror line)")?),
        _ => {
            // Not a constraint between things: a mark on one of them.
            let i = one()?;
            let id = c.a.id("id").unwrap_or_default();
            c.shape(id)?;
            let (sk, contours) = sketch_of(c.doc.entity_mut(id).unwrap())?;
            if kind == "fix" {
                sk.points.get_mut(i).ok_or("there's no such point (see sketch_info)")?.fixed = true;
            } else if i >= sk.curves.len() {
                return Err("there's no such curve (see sketch_info)".into());
            } else if let Some(at) = sk.construction.iter().position(|&x| x == i) {
                sk.construction.remove(at);
            } else {
                sk.construction.push(i);
            }
            let r = sk.solve(None);
            *contours = sk.contours();
            return Ok(json!({"dof": r.dof, "construction": sk.construction}));
        }
    };
    let id = c.a.id("id").unwrap_or_default();
    c.shape(id)?;
    let (sk, contours) = sketch_of(c.doc.entity_mut(id).unwrap())?;
    let (np, nc) = (sk.points.len(), sk.curves.len());
    let exists = match k {
        K::Coincident(x, y) | K::Distance(x, y, _) | K::HDistance(x, y, _) | K::VDistance(x, y, _) => x < np && y < np,
        K::PointOnCurve(x, y) | K::Midpoint(x, y) | K::PointLineDistance(x, y, _) => x < np && y < nc,
        K::Symmetric(x, y, c) => x < np && y < np && c < nc,
        _ => k.curves().iter().all(|&c| c < nc),
    };
    if !exists {
        return Err("there's no such point or curve (see sketch_info)".into());
    }
    sk.constraints.push(k);
    let mut r = sk.solve(None);
    if !r.converged {
        return Err(CONFLICT.into());
    }
    if let K::Coincident(x, y) = k {
        // They become one point, as in the app, so the outline stays closed.
        sk.constraints.pop();
        sk.merge_points(x, y)?;
        r = sk.solve(None);
        if !r.converged {
            return Err(CONFLICT.into());
        }
    }
    *contours = sk.contours();
    Ok(json!({"dof": r.dof, "fully_constrained": r.dof == 0}))
}

fn set_dimension(c: &mut Call) -> Result<Value, String> {
    let id = c.a.id("id").unwrap_or_default();
    c.shape(id)?;
    let (value, mm) = (c.a.num("value").unwrap_or_default(), c.a.len("value").unwrap_or_default());
    let (sk, contours) = sketch_of(c.doc.entity_mut(id).unwrap())?;
    let k = sk.constraints.get_mut(c.a.int("index").unwrap_or_default()).ok_or("there's no such constraint (see sketch_info)")?;
    if k.value().is_none() {
        return Err(format!("\"{}\" isn't a dimension: it has no value to change", k.label()));
    }
    k.set_value(if k.is_angle() { value } else { mm });
    let r = sk.solve(None);
    if !r.converged {
        return Err(CONFLICT.into());
    }
    *contours = sk.contours();
    Ok(json!({"dof": r.dof, "fully_constrained": r.dof == 0}))
}

fn sketch_edit(c: &mut Call) -> Result<Value, String> {
    let id = c.a.id("id").unwrap_or_default();
    c.shape(id)?;
    let (sk, contours) = sketch_of(c.doc.entity_mut(id).unwrap())?;
    let curves = c.a.ints("curves");
    let known = |i: usize| if i < sk.points.len() { Ok(i) } else { Err("there's no such point (see sketch_info)".to_string()) };
    let many = |n: &str| c.a.int(n).unwrap_or(1).max(1);
    let shift = V2 { x: c.a.len("dx").unwrap_or(0.0), y: c.a.len("dy").unwrap_or(0.0) };
    let new = match c.a.choice("op", EDITS) {
        Some("chamfer") => {
            let d = c.a.len("size").unwrap_or_default();
            vec![sk.chamfer_point(known(c.a.int("point").unwrap_or_default())?, d, c.a.len("size2").unwrap_or(d))?]
        }
        Some("pattern_circular") => {
            let o = known(c.a.int("center").unwrap_or_default())?;
            sk.add_pattern(&curves, Some(o), Pattern { id: 0, turn: true, n: [many("count"), 1], step: [V2::ZERO; 2], total: c.a.num("angle").unwrap_or(360.0) })?
        }
        Some("pattern_rectangular") => {
            let step = [V2 { x: shift.x, y: 0.0 }, V2 { x: 0.0, y: shift.y }];
            sk.add_pattern(&curves, None, Pattern { id: 0, turn: false, n: [many("columns"), many("rows")], step, total: 0.0 })?
        }
        Some("move") => {
            let bb = sk.contours_of(&curves).iter().fold(BBox::EMPTY, |b, c| b.union(&c.bbox()));
            let s = c.a.num("scale").unwrap_or(1.0);
            if bb.is_empty() || s <= 0.0 {
                return Err("pick curves that are there, and a scale above 0".into());
            }
            let xf = Xform::about(bb.center(), Xform::scale(s, s).then(&Xform::rotate(c.a.num("angle").unwrap_or(0.0).to_radians()))).then(&Xform::translate(shift));
            sk.move_picked(&curves, &[], &xf, c.a.flag("copy").unwrap_or(false))?
        }
        Some("fillet") => vec![sk.fillet_point(c.a.int("point").unwrap_or_default(), c.a.len("radius").unwrap_or_default())?],
        Some("mirror") => sk.mirror(&curves, c.a.int("axis").unwrap_or_default())?,
        _ => sk.offset_curves(&curves, c.a.len("distance").unwrap_or_default())?,
    };
    let r = sk.solve(None);
    *contours = sk.contours();
    Ok(json!({"new_curves": new, "dof": r.dof, "converged": r.converged}))
}
